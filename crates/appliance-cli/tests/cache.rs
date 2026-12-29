use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
    sync::atomic::{AtomicU64, Ordering},
};
const VERSION: &str = env!("CARGO_PKG_VERSION");
static NEXT: AtomicU64 = AtomicU64::new(0);
struct Folder(PathBuf);
impl Folder {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "appliance-cache-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}
impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn command(root: &Path, cache: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_appliance"));
    command
        .current_dir(root)
        .env_remove("APPLIANCE_BACKEND")
        .env_remove("APPLIANCE_REGISTRY")
        .env("APPLIANCE_CACHE_DIR", cache);
    command
}
fn ok(output: Output) -> Output {
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    output
}
fn fixture(root: &Path) -> PathBuf {
    let source = root.join("source");
    for dir in [
        "src",
        "crates/appliance-sdk/src",
        "scripts/build",
        "tools",
        "config",
        "examples/user-appliance/src/bin",
        ".cargo",
        "dist",
    ] {
        fs::create_dir_all(source.join(dir)).unwrap();
    }
    for (name, text) in [
        (
            "Cargo.toml",
            "[package]\nname = \"backend\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        ),
        ("Cargo.lock", "# fixture\n"),
        ("rust-toolchain.toml", "# checkout only\n"),
        ("scripts/build/build-initramfs.sh", "#!/bin/sh\nexit 0\n"),
        (
            "crates/appliance-sdk/Cargo.toml",
            "[package]\nname = \"appliance-sdk\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        ),
        ("crates/appliance-sdk/src/lib.rs", "// fixture\n"),
        (
            "examples/user-appliance/src/bin/build-spec.rs",
            "fn main() { /* hello-appliance */ }\n",
        ),
        (
            "examples/user-appliance/src/bin/appliance-hello.rs",
            "fn main() {}\n",
        ),
    ] {
        fs::write(source.join(name), text.replace("0.1.0", VERSION)).unwrap();
    }
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(
        source.join("scripts/build/build-initramfs.sh"),
        fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    source
}
fn package(root: &Path, source: &Path, output: &Path) {
    ok(command(root, &root.join("publisher-cache"))
        .env("APPLIANCE_BACKEND", source)
        .args(["backend", "pack"])
        .arg(output)
        .output()
        .unwrap());
}
#[test]
fn default_https_registry_downloads_without_checkout_and_reuses_cache_offline() {
    use std::os::unix::fs::PermissionsExt;
    let root = Folder::new();
    let source = fixture(&root.0);
    let archive = root.0.join("backend.tar.gz");
    package(&root.0, &source, &archive);
    let hash = fs::read_to_string(root.0.join("backend.sha256")).unwrap();
    fs::remove_dir_all(&source).unwrap();
    let bin = root.0.join("bin");
    fs::create_dir(&bin).unwrap();
    let curl = bin.join("curl");
    fs::write(
        &curl,
        r#"#!/bin/sh
for argument do
  if [ "$prev" = --dump-header ]; then headers=$argument; fi
  prev=$argument
  url=$argument
done
printf '%s\n' "$url" >> "$FAKE_DOWNLOAD_LOG"
test ! -f "$FAKE_ARCHIVES/offline" || exit 7
case "$url" in
 "$FAKE_REGISTRY/backend.sha256") cat "$FAKE_ARCHIVES/backend.sha256" ;;
 "$FAKE_REGISTRY/backend.tar.gz")
    printf 'HTTP/2 302\r\nContent-Length: 0\r\n\r\nHTTP/2 200\r\ncontent-length: %s\r\n\r\n' "$(wc -c < "$FAKE_ARCHIVES/backend.tar.gz")" > "$headers"
    cat "$FAKE_ARCHIVES/backend.tar.gz" ;;
 *) echo 'Unexpected download URL' >&2; exit 1 ;;
esac
"#,
    )
    .unwrap();
    fs::set_permissions(&curl, fs::Permissions::from_mode(0o755)).unwrap();
    let registry = include_str!("../src/default-registry.txt")
        .trim()
        .replace("{version}", env!("CARGO_PKG_VERSION"));
    let log = root.0.join("downloads.log");
    let cache = root.0.join("consumer-cache");
    let call = |cwd: &Path, args: &[&str]| {
        command(cwd, &cache)
            .env(
                "PATH",
                format!("{}:{}", bin.display(), std::env::var("PATH").unwrap()),
            )
            .env("FAKE_REGISTRY", &registry)
            .env("FAKE_ARCHIVES", &root.0)
            .env("FAKE_DOWNLOAD_LOG", &log)
            .args(args)
            .output()
            .unwrap()
    };
    let fresh = call(&root.0, &["new", "standalone"]);
    let text = String::from_utf8_lossy(&fresh.stdout);
    for label in [
        "100%", "/s", "ETA 0s", "SHA-256", "Verified", "Unpack", "Cached",
    ] {
        assert!(text.contains(label), "{text}");
    }
    assert!(!text.contains(['\r', '\x1b']));
    ok(fresh);
    assert!(root.0.join("standalone/src/bin/build-spec.rs").is_file());
    assert!(
        root.0
            .join("standalone/src/bin/appliance-hello.rs")
            .is_file()
    );
    let sdk = root
        .0
        .join("standalone/.appliance/sdk")
        .canonicalize()
        .unwrap();
    assert!(!sdk.join("../../rust-toolchain.toml").exists());
    let expected_downloads = format!("{registry}/backend.sha256\n{registry}/backend.tar.gz\n");
    assert_eq!(fs::read_to_string(&log).unwrap(), expected_downloads);
    let moved = root.0.join("portable-project");
    fs::rename(root.0.join("standalone"), &moved).unwrap();
    fs::remove_file(moved.join(".appliance/sdk")).unwrap();
    fs::write(root.0.join("offline"), "").unwrap();
    ok(call(&moved, &["prepare"]));
    let cached = call(&root.0, &["new", "another-project"]);
    let text = String::from_utf8_lossy(&cached.stdout);
    assert!(text.contains("Hit for backend") && !text.contains("Download"));
    ok(cached);
    assert_eq!(fs::read_to_string(&log).unwrap(), expected_downloads);
    let manifest = fs::read_to_string(moved.join("appliance.toml")).unwrap();
    assert!(manifest.contains(&format!("backend = \"cache:{VERSION}\"")));
    assert!(manifest.contains(hash.trim()));
    assert!(
        moved
            .join(".appliance/sdk")
            .canonicalize()
            .unwrap()
            .starts_with(cache.canonicalize().unwrap())
    );
}
#[test]
fn registry_projects_are_pinned_portable_and_restore_their_sdk() {
    let root = Folder::new();
    let source = fixture(&root.0);
    let registry = root.0.join("registry");
    fs::create_dir_all(registry.join(VERSION)).unwrap();
    let archive = registry.join(VERSION).join("backend.tar.gz");
    package(&root.0, &source, &archive);
    let hash = fs::read_to_string(registry.join(VERSION).join("backend.sha256")).unwrap();
    let cache = root.0.join("consumer-cache");
    ok(command(&root.0, &cache)
        .env("APPLIANCE_REGISTRY", &registry)
        .args(["new", "sample"])
        .output()
        .unwrap());
    let project = root.0.join("sample");
    let manifest = fs::read_to_string(project.join("appliance.toml")).unwrap();
    assert!(manifest.contains(&format!("backend = \"cache:{VERSION}\"")));
    assert!(manifest.contains(hash.trim()));
    assert!(!manifest.contains(source.to_str().unwrap()));
    assert!(
        fs::read_to_string(project.join("Cargo.toml"))
            .unwrap()
            .contains("path = \".appliance/sdk\"")
    );
    assert!(project.join(".appliance/sdk/Cargo.toml").is_file());
    let moved = root.0.join("moved");
    fs::rename(&project, &moved).unwrap();
    fs::remove_dir_all(&source).unwrap();
    fs::remove_dir_all(moved.join(".appliance")).unwrap();
    ok(command(&moved, &cache)
        .env("APPLIANCE_REGISTRY", root.0.join("offline"))
        .arg("prepare")
        .output()
        .unwrap());
    assert!(moved.join(".appliance/sdk/src/lib.rs").is_file());
    fs::remove_dir_all(&cache).unwrap();
    ok(command(&moved, &cache)
        .env("APPLIANCE_REGISTRY", &registry)
        .arg("prepare")
        .output()
        .unwrap());
    assert!(moved.join(".appliance/sdk/Cargo.toml").is_file());
    assert_eq!(
        manifest,
        fs::read_to_string(moved.join("appliance.toml")).unwrap()
    );
    fs::remove_dir_all(&cache).unwrap();
    fs::write(
        registry.join(VERSION).join("backend.sha256"),
        "0".repeat(64),
    )
    .unwrap();
    let failed = command(&moved, &cache)
        .env("APPLIANCE_REGISTRY", &registry)
        .arg("prepare")
        .output()
        .unwrap();
    assert!(!failed.status.success());
    assert!(String::from_utf8_lossy(&failed.stderr).contains("project's backend pin"));
    assert_eq!(
        manifest,
        fs::read_to_string(moved.join("appliance.toml")).unwrap()
    );
}
#[test]
fn packages_are_deterministic_and_wrong_hash_is_rejected() {
    let root = Folder::new();
    let source = fixture(&root.0);
    fs::create_dir(source.join("python")).unwrap();
    let helper = "python/appliance_build.py";
    fs::write(source.join(helper), "# Python SDK fixture\n").unwrap();
    let first = root.0.join("first.tar.gz");
    let second = root.0.join("second.tar.gz");
    package(&root.0, &source, &first);
    package(&root.0, &source, &second);
    assert_eq!(fs::read(&first).unwrap(), fs::read(&second).unwrap());
    let cache = root.0.join("cache");
    let result = command(&root.0, &cache)
        .args(["backend", "install"])
        .arg(&first)
        .args(["--sha256", &"0".repeat(64)])
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert!(!cache.join("backends").exists());
    ok(command(&root.0, &cache)
        .args(["backend", "install"])
        .arg(&first)
        .output()
        .unwrap());
    let hash = fs::read_to_string(root.0.join("first.sha256")).unwrap();
    let installed = cache.join("backends").join(VERSION).join(hash.trim());
    assert_eq!(
        fs::read(installed.join(helper)).unwrap(),
        fs::read(source.join(helper)).unwrap()
    );
    let list = ok(command(&root.0, &cache)
        .args(["backend", "list"])
        .output()
        .unwrap());
    assert!(String::from_utf8_lossy(&list.stdout).contains("(default)"));
}
#[test]
fn unsafe_archive_entries_never_install_a_backend() {
    let root = Folder::new();
    let archive = root.0.join("unsafe.tar.gz");
    for kind in [
        "traversal",
        "symlink",
        "hardlink",
        "absolute",
        "duplicate",
        "oversized",
    ] {
        let script = r#"import io,sys,tarfile
p,kind,escape=sys.argv[1:]
with tarfile.open(p,'w:gz') as t:
 if kind=='symlink' or kind=='hardlink':
  m=tarfile.TarInfo('link');m.type=tarfile.SYMTYPE if kind=='symlink' else tarfile.LNKTYPE;m.linkname=escape;t.addfile(m)
 elif kind=='oversized':
  m=tarfile.TarInfo('huge');m.size=64*1024*1024+1;t.fileobj.write(m.tobuf());t.offset+=512
 else:
  name='../escape' if kind=='traversal' else escape if kind=='absolute' else 'duplicate'
  for _ in range(2 if kind=='duplicate' else 1):
   m=tarfile.TarInfo(name);m.size=1;t.addfile(m,io.BytesIO(b'x'))
"#;
        assert!(
            Command::new("python3")
                .args(["-c", script])
                .arg(&archive)
                .arg(kind)
                .arg(root.0.join("escaped"))
                .status()
                .unwrap()
                .success()
        );
        let cache = root.0.join(format!("cache-{kind}"));
        let result = command(&root.0, &cache)
            .args(["backend", "install"])
            .arg(&archive)
            .output()
            .unwrap();
        assert!(!result.status.success(), "{kind}");
        assert!(!cache.join("backends").exists());
        assert!(!root.0.join("escaped").exists());
    }
}
