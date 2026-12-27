use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
    sync::atomic::{AtomicU64, Ordering},
};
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
        fs::write(source.join(name), text).unwrap();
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
fn registry_projects_are_pinned_portable_and_restore_their_sdk() {
    let root = Folder::new();
    let source = fixture(&root.0);
    let registry = root.0.join("registry");
    fs::create_dir_all(registry.join("0.1.0")).unwrap();
    let archive = registry.join("0.1.0/backend.tar.gz");
    package(&root.0, &source, &archive);
    let hash = fs::read_to_string(registry.join("0.1.0/backend.sha256")).unwrap();
    let cache = root.0.join("consumer-cache");
    ok(command(&root.0, &cache)
        .env("APPLIANCE_REGISTRY", &registry)
        .args(["new", "sample"])
        .output()
        .unwrap());
    let project = root.0.join("sample");
    let manifest = fs::read_to_string(project.join("appliance.toml")).unwrap();
    assert!(manifest.contains("backend = \"cache:0.1.0\""));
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
    fs::write(registry.join("0.1.0/backend.sha256"), "0".repeat(64)).unwrap();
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
