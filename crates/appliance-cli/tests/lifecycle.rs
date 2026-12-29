use std::{
    fs,
    os::unix::{fs::PermissionsExt, fs::symlink},
    path::{Path, PathBuf},
    process::{Command, Output},
};

struct Project(PathBuf);

impl Project {
    fn new() -> Self {
        let id = fs::read_to_string("/proc/sys/kernel/random/uuid").unwrap();
        let root = std::env::temp_dir().join(format!("appliance-lifecycle-{}", id.trim()));
        fs::create_dir_all(root.join("backend/crates")).unwrap();
        fs::create_dir_all(root.join("backend/scripts/build")).unwrap();
        fs::create_dir_all(root.join("backend/dist")).unwrap();
        fs::create_dir(root.join("tools")).unwrap();
        symlink(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../appliance-sdk")
                .canonicalize()
                .unwrap(),
            root.join("backend/crates/appliance-sdk"),
        )
        .unwrap();
        fs::write(
            root.join("backend/BACKEND_VERSION"),
            env!("CARGO_PKG_VERSION"),
        )
        .unwrap();
        fs::write(root.join("kernel"), "inert kernel fixture").unwrap();
        // One minimal executable header for validating smoke-test fixtures.
        let mut elf = [0; 120];
        elf[..6].copy_from_slice(b"\x7fELF\x02\x01");
        elf[16] = 2;
        elf[18] = 62;
        elf[32] = 64;
        elf[54] = 56;
        elf[56] = 1;
        fs::write(root.join("elf"), elf).unwrap();
        let project = Self(root);
        project.executable("backend/dist/busybox-minimal",
            "#!/bin/sh\nprintf '%s\\n' sh setsid cttyhack ip ifconfig route udhcpc sync poweroff reboot mount umount ls cat echo printf login\n");
        project.executable(
            "backend/scripts/build/build-initramfs.sh",
            r#"#!/bin/sh
set -eu
project="$(dirname "$0")/../../.."
root="$APPLIANCE_OUTPUT_DIR/rootfs"
mkdir -p "$root/bin" "$root/usr/bin" "$root/etc/appliance"
cp "$project/elf" "$root/init"
cp "$project/elf" "$root/bin/busybox"
chmod +x "$root/init" "$root/bin/busybox"
ln -s ../init "$root/bin/appliance-net"
for command in $APPLIANCE_APPLETS; do
    ln -s busybox "$root/bin/$command"
done
"$APPLIANCE_ROOTFS_HOOK" "$root"
if [ -n "${APPLIANCE_GUEST_LIFECYCLE_MANIFEST:-}" ]; then
    mkdir -p "$root/usr/lib/appliance"
    cp "$APPLIANCE_GUEST_LIFECYCLE_MANIFEST" "$root/usr/lib/appliance/guest-lifecycle.json"
fi
if [ -n "${APPLIANCE_RUNTIME_PERMISSIONS:-}" ] && [ ! -e "$project/ignore-policy" ]; then
    mkdir -p "$root/usr/lib/appliance"
    install -m 0444 "$APPLIANCE_RUNTIME_PERMISSIONS" "$root/usr/lib/appliance/runtime-permissions.json"
fi
cp "$root/etc/appliance/network.conf" "$APPLIANCE_OUTPUT_DIR/initramfs.cpio.gz"
"#,
        );
        project.executable(
            "tools/grub-mkrescue",
            "#!/bin/sh\ncp \"$3/boot/initramfs.cpio.gz\" \"$2\"\n",
        );
        project.executable(
            "tools/xorriso",
            "#!/bin/sh\nprintf 'El Torito boot img : 1 BIOS\\n'\n",
        );
        for tool in ["mcopy", "mformat"] {
            project.executable(&format!("tools/{tool}"), "#!/bin/sh\nexit 0\n");
        }
        project
    }

    fn executable(&self, path: &str, text: &str) {
        let file = self.0.join(path);
        fs::write(&file, text).unwrap();
        fs::set_permissions(file, fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn manifest(&self, extra: &str) {
        fs::write(
            self.0.join("appliance.toml"),
            format!(
                r#"
format = 2
name = "fixture"
backend = "backend"
platform = "{}" # Inline comments use standard TOML.
target = "x86_64-unknown-linux-musl"
kernel = "kernel"
profile = "minimal"
memory = 128
cpus = 1
command-set = "minimal"
required-commands = [
    "sh",
]
{extra}
"#,
                env!("CARGO_PKG_VERSION")
            ),
        )
        .unwrap();
    }

    fn build(&self) -> Output {
        let path = std::env::join_paths(
            std::iter::once(self.0.join("tools"))
                .chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
        )
        .unwrap();
        Command::new(env!("CARGO_BIN_EXE_appliance"))
            .arg("build")
            .current_dir(&self.0)
            .env("PATH", path)
            .env_remove("BUSYBOX")
            .env("LIFECYCLE_TEST_SECRET", "test-token")
            .output()
            .unwrap()
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn success(output: Output) {
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

fn failure(output: Output, diagnostic: &str) {
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains(diagnostic), "{stderr}");
}

const SPEC: &str = r#"
[spec]
version = 1
[[spec.network]]
mode = "static"
name = "eth0"
address = "192.0.2.10/24"
gateway = "192.0.2.1"
dns = ["192.0.2.53"]
"#;

#[test]
fn build_passes_policy_to_backend_and_requires_installation_before_publish() {
    let project = Project::new();
    let policy = br#"{"version":1,"subjects":[]}"#;
    fs::write(project.0.join("policy.json"), policy).unwrap();
    project.manifest(&format!("runtime-permissions = \"policy.json\"\n{SPEC}"));

    success(project.build());
    let output = project.0.join(".appliance");
    let installed = output.join("rootfs/usr/lib/appliance/runtime-permissions.json");
    assert_eq!(fs::read(&installed).unwrap(), policy);
    assert_eq!(
        fs::metadata(installed).unwrap().permissions().mode() & 0o777,
        0o444
    );
    let image = fs::read(output.join("image.iso")).unwrap();

    fs::write(project.0.join("ignore-policy"), "").unwrap();
    failure(
        project.build(),
        "backend did not install the requested runtime permissions",
    );
    assert_eq!(fs::read(output.join("image.iso")).unwrap(), image);

    fs::remove_file(project.0.join("policy.json")).unwrap();
    symlink("/etc/passwd", project.0.join("policy.json")).unwrap();
    failure(project.build(), "path escapes");
}

#[test]
fn build_runs_scoped_hooks_and_preserves_a_successful_image_on_post_build_failure() {
    let project = Project::new();
    project.executable(
        "prepare-assets",
        r#"#!/bin/sh
set -eu
test -z "${LIFECYCLE_TEST_SECRET:-}"
printf 'payload\n' > "$APPLIANCE_BUILD_DIR/payload"
"#,
    );
    let hooks = r#"
[[pre_build]]
id = "assets"
command = ["./prepare-assets"]
timeout = 5

[[pre_build]]
id = "check-assets"
after = ["assets"]
command = ["sh", "-ec", 'test -f "$APPLIANCE_BUILD_DIR/payload"']
timeout = 5

[[post_build]]
id = "verify"
command = ["sh", "-ec", 'test -s "$APPLIANCE_IMAGE_ISO"']
timeout = 5
"#;
    let files = r#"
[[spec.files]]
source = "build:payload"
destination = "/opt/example/payload"
mode = 0o644

[first_boot]
version = 1
jobs = [{id = "seed", service = "seed"}]

[reconcile]
version = 1
resources = [{id = "frontend-network", kind = "network", name = "eth0"}]
"#;
    project.manifest(&format!("{hooks}{SPEC}{files}"));
    success(project.build());
    let output = project.0.join(".appliance");
    let image = fs::read(output.join("image.iso")).unwrap();
    let manifest = fs::read(output.join("build-manifest.toml")).unwrap();
    let checksum = fs::read(output.join("image.sha256")).unwrap();
    assert!(String::from_utf8_lossy(&image).contains("192.0.2.10/24"));
    assert_eq!(
        fs::read(output.join("rootfs/opt/example/payload")).unwrap(),
        b"payload\n"
    );
    assert!(
        fs::read_to_string(output.join("guest-lifecycle.toml"))
            .unwrap()
            .contains("frontend-network")
    );
    let guest: serde_json::Value = serde_json::from_slice(
        &fs::read(output.join("rootfs/usr/lib/appliance/guest-lifecycle.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(guest["version"], 1);
    assert_eq!(guest["first_boot"]["jobs"][0]["id"], "seed");
    assert_eq!(guest["reconcile"]["resources"][0]["name"], "eth0");
    assert!(!output.join("rootfs/usr/bin/python3").exists());

    let tamper = hooks.replace("test -s", "printf tamper >");
    project.manifest(&format!("{tamper}{SPEC}{files}"));
    failure(project.build(), "post_build changed or removed image.iso");
    assert_eq!(fs::read(output.join("image.iso")).unwrap(), image);
    assert_eq!(
        fs::read(output.join("build-manifest.toml")).unwrap(),
        manifest
    );
    assert_eq!(fs::read(output.join("image.sha256")).unwrap(), checksum);
    assert!(!fs::read_dir(output).unwrap().any(|e| {
        e.unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".build-")
    }));
}

#[test]
fn rejects_bad_manifests_before_hooks_and_limits_the_hook_process_group() {
    let project = Project::new();
    project.manifest(&format!(
        r#"
[[pre_build]]
id = "early"
command = ["touch", "ran"]
after = ["later"]
timeout = 1
{SPEC}
"#
    ));
    failure(project.build(), "distinct earlier steps");
    assert!(!project.0.join("ran").exists());
    project.manifest(&format!(
        r#"
[[pre_build]]
id = "deadline"
command = ["sh", "-c", "(sleep 2; touch escaped) & wait"]
timeout = 1
{SPEC}
"#
    ));
    failure(project.build(), "pre_build.deadline: timed out after 1s");
    std::thread::sleep(std::time::Duration::from_secs(2));
    assert!(!project.0.join("escaped").exists());
    assert!(!project.0.join(".appliance/image.iso").exists());
}

#[test]
fn python_provider_uses_the_same_rust_sdk_validation_and_guest_network_config() {
    let project = Project::new();
    project.manifest(SPEC);
    success(project.build());
    let output = project.0.join(".appliance");
    let iso = fs::read(output.join("image.iso")).unwrap();
    let sdk = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../python/appliance_build.py");
    fs::copy(sdk, project.0.join("appliance_build.py")).unwrap();
    fs::write(
        project.0.join("spec.py"),
        r#"
from appliance_build import BuildSpec, StaticIPv4
BuildSpec(network=[StaticIPv4("eth0", "192.0.2.10/24", "192.0.2.1", ["192.0.2.53"])]).emit()
"#,
    )
    .unwrap();
    let python = "[python]\nscript = 'spec.py'\ntimeout = 5\n";
    project.manifest(python);
    success(project.build());
    assert_eq!(fs::read(output.join("image.iso")).unwrap(), iso);
    assert!(!output.join("rootfs/usr/bin/python3").exists());
    project.manifest(&format!("{python}{SPEC}"));
    failure(project.build(), "provider collision");
    let generator = project.0.join("spec.py");
    let source = fs::read_to_string(&generator)
        .unwrap()
        .replace("192.0.2.10/24", "192.0.2.10/123");
    fs::write(generator, source).unwrap();
    project.manifest(python);
    failure(project.build(), "IPv4 prefix");
    assert_eq!(fs::read(output.join("image.iso")).unwrap(), iso);
}

#[test]
fn guest_python_build_stages_only_a_verified_musl_inventory() {
    use std::process::Command;

    let project = Project::new();
    let compile = |args: &[&str]| {
        success(
            Command::new("cc")
                .current_dir(&project.0)
                .args(args)
                .output()
                .unwrap(),
        );
    };
    fs::write(project.0.join("entry.c"), "void _start(void) {}").unwrap();
    compile(&[
        "-nostdlib",
        "-pie",
        "-Wl,--dynamic-linker=/lib/ld-musl-x86_64.so.1",
        "-o",
        "python",
        "entry.c",
    ]);
    compile(&[
        "-nostdlib",
        "-shared",
        "-Wl,-soname,libmissing.so",
        "-o",
        "libmissing.so",
        "entry.c",
    ]);
    compile(&[
        "-nostdlib",
        "-shared",
        "-Wl,--no-as-needed",
        "-L.",
        "-lmissing",
        "-o",
        "extension.so",
        "entry.c",
    ]);
    fs::write(project.0.join("main.py"), "print('hello')\n").unwrap();

    let file = |source: &str, destination: &str| {
        let output = Command::new("sha256sum")
            .current_dir(&project.0)
            .arg(source)
            .output()
            .unwrap();
        assert!(output.status.success());
        let hash = std::str::from_utf8(&output.stdout)
            .unwrap()
            .split_whitespace()
            .next()
            .unwrap();
        format!("{{ source = {source:?}, destination = {destination:?}, sha256 = {hash:?} }}")
    };
    let interpreter = file("python", "/opt/appliance-python/bin/python3");
    let loader = file("libmissing.so", "/lib/ld-musl-x86_64.so.1");
    let app = file("main.py", "/opt/appliance-python/app/main.py");
    let extension = file("extension.so", "/opt/appliance-python/lib/extension.so");
    let declaration = format!(
        "{SPEC}\n[spec.guest_python]\nuid = 65534\ngid = 65534\nentrypoint = '/opt/appliance-python/app/main.py'\ninterpreter = {interpreter}"
    );
    project.manifest(&format!("{declaration}\nfiles = [{loader}, {app}]"));
    success(project.build());
    let root = project.0.join(".appliance/rootfs");
    assert_eq!(
        fs::read_to_string(root.join("opt/appliance-python/app/main.py")).unwrap(),
        "print('hello')\n"
    );
    let services = fs::read_to_string(root.join("etc/appliance/services.conf")).unwrap();
    assert!(services.contains("guest-python restart /opt/appliance-python/bin/python3 -B -s /opt/appliance-python/app/main.py"), "{services}");
    let options = fs::read_to_string(root.join("etc/appliance/service-options.conf")).unwrap();
    assert!(
        options
            .lines()
            .any(|line| line == "guest-python identity 65534 65534"),
        "{options}"
    );

    project.manifest(&format!(
        "{declaration}\nfiles = [{loader}, {app}, {extension}]"
    ));
    failure(project.build(), "missing guest library libmissing.so");
    project.manifest(&format!("{declaration}\nfiles = [{loader}, {app}]"));
    fs::write(project.0.join("main.py"), "tampered").unwrap();
    failure(project.build(), "guest Python inventory mismatch");

    let static_interpreter = file("elf", "/opt/appliance-python/bin/python3");
    let declaration = declaration.replace(&interpreter, &static_interpreter);
    let app = file("main.py", "/opt/appliance-python/app/main.py");
    project.manifest(&format!("{declaration}\nfiles = [{loader}, {app}]"));
    failure(
        project.build(),
        "requires a dynamically linked x86_64 musl interpreter",
    );
}
