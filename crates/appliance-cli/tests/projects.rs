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
        let p = std::env::temp_dir().join(format!(
            "appliance-cli-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&p).unwrap();
        Self(p)
    }
}
impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn cli(root: &Folder, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_appliance"))
        .current_dir(&root.0)
        .env(
            "APPLIANCE_BACKEND",
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../.."),
        )
        .args(args)
        .output()
        .unwrap()
}
#[test]
fn templates_are_standalone_and_existing_files_are_preserved() {
    let root = Folder::new();
    for (template, profile) in [
        ("minimal", "minimal"),
        ("router", "network"),
        ("firewall", "firewall"),
    ] {
        let out = cli(&root, &["new", template, "--template", template]);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let project = root.0.join(template);
        let manifest = fs::read_to_string(project.join("appliance.toml")).unwrap();
        assert!(manifest.contains(&format!("profile = \"{profile}\"")));
        assert!(
            fs::read_to_string(project.join("Cargo.toml"))
                .unwrap()
                .contains("[workspace]")
        );
        let guidance = project.join("AGENTS.md");
        let text = fs::read_to_string(&guidance).unwrap();
        assert!(text.contains("https://agents.md/"));
        assert!(text.contains("`system.rs`"));
        assert!(text.contains("`cargo test`"));
        assert!(!text.contains("{{layout}}"));
        fs::write(&guidance, "# Project-specific guidance\n").unwrap();
        assert!(!cli(&root, &["new", template]).status.success());
        assert_eq!(
            fs::read_to_string(guidance).unwrap(),
            "# Project-specific guidance\n"
        );
        assert_eq!(
            manifest,
            fs::read_to_string(project.join("appliance.toml")).unwrap()
        );
    }
    assert!(!cli(&root, &["new", "../bad"]).status.success());
}
#[test]
fn legacy_project_guidance_matches_its_layout() {
    let root = Folder::new();
    let backend = root.0.join("backend");
    fs::create_dir_all(backend.join("scripts/build")).unwrap();
    fs::write(backend.join("scripts/build/build-initramfs.sh"), "").unwrap();
    fs::write(backend.join("BACKEND_VERSION"), env!("CARGO_PKG_VERSION")).unwrap();
    let examples = backend.join("examples/user-appliance/src/bin");
    fs::create_dir_all(&examples).unwrap();
    for file in ["build-spec.rs", "appliance-hello.rs"] {
        fs::write(examples.join(file), "fn main() {}\n").unwrap();
    }

    let out = Command::new(env!("CARGO_BIN_EXE_appliance"))
        .current_dir(&root.0)
        .env("APPLIANCE_BACKEND", &backend)
        .args(["new", "legacy"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let project = root.0.join("legacy");
    let guidance = fs::read_to_string(project.join("AGENTS.md")).unwrap();
    assert!(guidance.contains("`src/bin/build-spec.rs`"));
    assert!(guidance.contains("`binaries`"));
    assert!(!guidance.contains("`system.rs`"));
    assert!(!guidance.contains("appliance add"));
}

#[test]
fn incompatible_manifests_fail_before_building() {
    let root = Folder::new();
    assert!(cli(&root, &["new", "sample"]).status.success());
    let project = root.0.join("sample");
    let manifest = project.join("appliance.toml");
    let original = fs::read_to_string(&manifest).unwrap();
    for replacement in [
        original.replace("format = 1", "format = 99"),
        format!("{original}\nname = \"duplicate\"\n"),
        format!("{original}\nunknown = \"value\"\n"),
        format!("{original}\nbinaries = \"duplicate-declaration\"\n"),
        original.replace("adapters = \"1\"", "adapters = \"9\""),
    ] {
        fs::write(&manifest, replacement).unwrap();
        let result = Command::new(env!("CARGO_BIN_EXE_appliance"))
            .current_dir(&project)
            .arg("build")
            .output()
            .unwrap();
        assert!(!result.status.success());
        assert!(!project.join(".appliance/rootfs").exists());
    }
}
#[test]
fn local_releases_detect_corruption_and_restore_images() {
    let root = Folder::new();
    assert!(cli(&root, &["new", "sample"]).status.success());
    let project = root.0.join("sample");
    let out = project.join(".appliance");
    fs::create_dir_all(&out).unwrap();
    fs::write(out.join("image.iso"), b"first image").unwrap();
    fs::copy(
        project.join("appliance.toml"),
        out.join("build-manifest.toml"),
    )
    .unwrap();
    let call = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_appliance"))
            .current_dir(&project)
            .args(args)
            .output()
            .unwrap()
    };
    assert!(call(&["release", "baseline"]).status.success());
    fs::write(out.join("image.iso"), b"changed").unwrap();
    assert!(call(&["activate", "baseline"]).status.success());
    assert_eq!(fs::read(out.join("image.iso")).unwrap(), b"first image");
    fs::write(out.join("releases/baseline/image.iso"), b"corrupted").unwrap();
    assert!(!call(&["activate", "baseline"]).status.success());
    assert_eq!(fs::read(out.join("image.iso")).unwrap(), b"first image");
}
#[test]
fn virtualbox_recreation_preserves_data_and_configures_lan() {
    use std::os::unix::fs::PermissionsExt;
    let root = Folder::new();
    assert!(
        cli(&root, &["new", "firewall-test", "--template", "firewall"])
            .status
            .success()
    );
    let project = root.0.join("firewall-test");
    let output = project.join(".appliance");
    fs::create_dir_all(&output).unwrap();
    fs::write(output.join("image.iso"), b"test image").unwrap();
    fs::write(output.join("data.vdi"), b"persistent data").unwrap();
    let bin = root.0.join("bin");
    fs::create_dir(&bin).unwrap();
    let script = bin.join("VBoxManage");
    fs::write(
        &script,
        r#"#!/bin/sh
printf '%s\n' "$*" >> "$FAKE_VBOX_LOG"
case "$1" in
 showvminfo)
  test -f "$FAKE_VBOX_BASE/.registered" || exit 1
  printf 'VMState="poweroff"\nCfgFile="%s/%s/%s.vbox"\n' "$FAKE_VBOX_BASE" "$2" "$2"
  ;;
 createvm)
  mkdir -p "$FAKE_VBOX_BASE/$3"
  touch "$FAKE_VBOX_BASE/.registered" "$FAKE_VBOX_BASE/$3/$3.vbox"
  ;;
 unregistervm)
  if [ -f "$FAKE_VBOX_BASE/.unregister-error" ]; then
   cat "$FAKE_VBOX_BASE/.unregister-error" >&2
   exit 1
  fi
  if [ -f "$FAKE_VBOX_BASE/.lock-attempts" ]; then
   attempts=$(cat "$FAKE_VBOX_BASE/.lock-attempts")
   if [ "$attempts" -gt 0 ]; then
    printf '%s' "$((attempts - 1))" > "$FAKE_VBOX_BASE/.lock-attempts"
    echo 'VBoxManage: error: VBOX_E_INVALID_OBJECT_STATE (0x80bb0007)' >&2
    exit 1
   fi
  fi
  rm "$FAKE_VBOX_BASE/.registered"
  ;;
esac
"#,
    )
    .unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    let log = root.0.join("vbox.log");
    let call = || {
        Command::new(env!("CARGO_BIN_EXE_appliance"))
            .current_dir(&project)
            .args(["run", "--recreate"])
            .env(
                "PATH",
                format!("{}:{}", bin.display(), std::env::var("PATH").unwrap()),
            )
            .env("FAKE_VBOX_BASE", output.join("virtualbox"))
            .env("FAKE_VBOX_LOG", &log)
            .output()
            .unwrap()
    };
    for iteration in 0..2 {
        if iteration == 1 {
            fs::write(output.join("virtualbox/.lock-attempts"), "2").unwrap();
        }
        let result = call();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        if iteration == 1 {
            assert!(String::from_utf8_lossy(&result.stdout).contains("Waiting for VirtualBox"));
        }
    }
    assert_eq!(
        fs::read(output.join("data.vdi")).unwrap(),
        b"persistent data"
    );
    let transcript = fs::read_to_string(&log).unwrap();
    assert!(transcript.contains("unregistervm firewall-test"));
    assert_eq!(
        transcript
            .lines()
            .filter(|line| *line == "unregistervm firewall-test")
            .count(),
        3
    );
    assert!(transcript.contains("--nic2 intnet --intnet2 firewall-test-lan2"));
    assert_eq!(
        transcript
            .lines()
            .filter(|l| l.starts_with("createvm "))
            .count(),
        2
    );
    // Unrelated errors must not be retried or remove the registered VM/files.
    fs::write(
        output.join("virtualbox/.unregister-error"),
        "VBoxManage: error: E_ACCESSDENIED\n",
    )
    .unwrap();
    fs::write(&log, "").unwrap();
    let result = call();
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("E_ACCESSDENIED"));
    assert!(output.join("virtualbox/.registered").is_file());
    assert!(
        output
            .join("virtualbox/firewall-test/firewall-test.vbox")
            .is_file()
    );
    assert_eq!(
        fs::read(output.join("data.vdi")).unwrap(),
        b"persistent data"
    );
    let transcript = fs::read_to_string(&log).unwrap();
    assert_eq!(
        transcript
            .lines()
            .filter(|line| *line == "unregistervm firewall-test")
            .count(),
        1
    );
    assert!(!transcript.lines().any(|line| line.starts_with("createvm ")));
}
#[test]
fn signed_releases_require_a_valid_signature() {
    if Command::new("openssl").arg("version").output().is_err() {
        return;
    }
    let root = Folder::new();
    assert!(cli(&root, &["new", "signed-test"]).status.success());
    let project = root.0.join("signed-test");
    let out = project.join(".appliance");
    fs::create_dir_all(&out).unwrap();
    fs::write(out.join("image.iso"), b"signed payload").unwrap();
    fs::copy(
        project.join("appliance.toml"),
        out.join("build-manifest.toml"),
    )
    .unwrap();
    let key = root.0.join("private.pem");
    let public = root.0.join("public.pem");
    assert!(
        Command::new("openssl")
            .args(["genpkey", "-algorithm", "Ed25519", "-out"])
            .arg(&key)
            .status()
            .unwrap()
            .success()
    );
    assert!(
        Command::new("openssl")
            .args(["pkey", "-in"])
            .arg(&key)
            .args(["-pubout", "-out"])
            .arg(&public)
            .status()
            .unwrap()
            .success()
    );
    let call = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_appliance"))
            .current_dir(&project)
            .args(args)
            .output()
            .unwrap()
    };
    assert!(
        call(&["release", "signed", "--sign-key", key.to_str().unwrap()])
            .status
            .success()
    );
    assert!(
        call(&[
            "activate",
            "signed",
            "--verify-key",
            public.to_str().unwrap()
        ])
        .status
        .success()
    );
    fs::write(
        out.join("releases/signed/release.sig"),
        b"invalid signature",
    )
    .unwrap();
    fs::write(out.join("image.iso"), b"keep current").unwrap();
    assert!(
        !call(&[
            "activate",
            "signed",
            "--verify-key",
            public.to_str().unwrap()
        ])
        .status
        .success()
    );
    assert_eq!(fs::read(out.join("image.iso")).unwrap(), b"keep current");
}
#[test]
fn doctor_scopes_dependencies_and_prefers_native_tools() {
    use std::os::unix::fs::PermissionsExt;
    let root = Folder::new();
    assert!(cli(&root, &["new", "doctor-test"]).status.success());
    let bin = root.0.join("bin");
    fs::create_dir(&bin).unwrap();
    let shell = Command::new("sh")
        .args(["-c", "command -v sh"])
        .output()
        .unwrap();
    let shell = String::from_utf8(shell.stdout).unwrap();
    std::os::unix::fs::symlink(shell.trim(), bin.join("sh")).unwrap();
    for tool in [
        "cargo",
        "bash",
        "cc",
        "rustc",
        "python3",
        "sha256sum",
        "VBoxManage",
        "mke2fs",
        "tar",
        "nix-shell",
        "rustup",
    ] {
        let path = bin.join(tool);
        fs::write(&path, "#!/bin/sh\nprintf 'x86_64-unknown-linux-musl\\n'\n").unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    }
    for tool in ["rustc", "cargo"] {
        fs::write(bin.join(tool), format!("#!/bin/sh\necho {tool} 1.88.0\n")).unwrap();
    }
    let busybox = bin.join("busybox");
    fs::write(&busybox, "#!/bin/sh\nprintf '%s\\n' sh setsid cttyhack ip ifconfig route udhcpc sync poweroff reboot mount umount ls cat echo printf ping\n").unwrap();
    fs::set_permissions(&busybox, fs::Permissions::from_mode(0o755)).unwrap();
    let probe = |args: &[&str], nix: &str| {
        Command::new(env!("CARGO_BIN_EXE_appliance"))
            .current_dir(root.0.join("doctor-test"))
            .env("BUSYBOX", &busybox)
            .env("APPLIANCE_USE_NIX", nix)
            .env_remove("APPLIANCE_IMAGE_SHELL")
            .env_remove("QEMU")
            .env("CI", "true")
            .env("PATH", &bin)
            .args(args)
            .output()
            .unwrap()
    };
    let call = |a: &[&str]| probe(a, "1");
    let output = call(&["doctor"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(text.contains("grub-mkrescue (Nix fallback)"));
    assert!(text.contains("xorriso (Nix fallback)"));
    for group in ["Host", "Toolchain", "Image tools", "Backend", "VM provider"] {
        assert!(text.contains(group));
    }
    assert!(!text.contains('\x1b'));
    let missing = probe(&["doctor", "--build"], "0");
    assert!(!missing.status.success());
    assert!(String::from_utf8_lossy(&missing.stdout).contains("MISSING"));
    assert!(!String::from_utf8_lossy(&missing.stdout).contains("Nix fallback"));
    assert!(!call(&["doctor", "--provider", "qemu"]).status.success());
    for name in ["grub2-mkrescue", "mcopy", "mformat", "xorriso"] {
        fs::copy(bin.join("cargo"), bin.join(name)).unwrap();
    }
    let native = call(&["doctor", "--format", "both"]);
    let report = String::from_utf8_lossy(&native.stdout);
    assert!(
        native.status.success()
            && report.contains("grub2-mkrescue")
            && !report.contains("fallback")
    );
    fs::remove_file(bin.join("nix-shell")).unwrap();
    fs::remove_file(bin.join("VBoxManage")).unwrap();
    assert!(call(&["doctor", "--format", "iso"]).status.success());
    assert!(!call(&["doctor", "--format", "ova"]).status.success());
    fs::copy(bin.join("cargo"), bin.join("VBoxManage")).unwrap();
    let output = call(&["doctor", "--run"]);
    assert!(output.status.success());
    assert!(!String::from_utf8_lossy(&output.stdout).contains("grub-mkrescue"));
}
#[test]
fn stop_waits_for_shutdown_and_can_force_a_nonresponding_guest() {
    use std::os::unix::fs::PermissionsExt;
    let root = Folder::new();
    assert!(cli(&root, &["new", "stop-test"]).status.success());
    let project = root.0.join("stop-test");
    let base = project.join(".appliance/virtualbox/stop-test");
    fs::create_dir_all(&base).unwrap();
    let cfg = base.join("stop-test.vbox");
    fs::write(&cfg, "").unwrap();
    let state = root.0.join("state");
    fs::write(&state, "running").unwrap();
    let log = root.0.join("log");
    let bin = root.0.join("bin");
    fs::create_dir(&bin).unwrap();
    let executable = bin.join("VBoxManage");
    fs::write(&executable,r#"#!/bin/sh
printf '%s\n' "$*" >> "$FAKE_LOG"
case "$1" in
 showvminfo) printf 'CfgFile="%s"\nVMState="%s"\n' "$FAKE_CFG" "$(cat "$FAKE_STATE")" ;;
 controlvm)
  if [ "$3" = poweroff ]; then printf poweroff > "$FAKE_STATE"; fi
  if [ "$3" = acpipowerbutton ] && [ "$FAKE_RESPOND" = yes ]; then printf poweroff > "$FAKE_STATE"; fi
  ;;
esac
"#).unwrap();
    fs::set_permissions(&executable, fs::Permissions::from_mode(0o755)).unwrap();
    let call = |args: &[&str], respond: &str| {
        Command::new(env!("CARGO_BIN_EXE_appliance"))
            .current_dir(&project)
            .env(
                "PATH",
                format!("{}:{}", bin.display(), std::env::var("PATH").unwrap()),
            )
            .env("FAKE_LOG", &log)
            .env("FAKE_CFG", &cfg)
            .env("FAKE_STATE", &state)
            .env("FAKE_RESPOND", respond)
            .args(args)
            .output()
            .unwrap()
    };
    assert!(call(&["stop", "--timeout", "0"], "no").status.success());
    assert_eq!(fs::read_to_string(&state).unwrap(), "poweroff");
    let first = fs::read_to_string(&log).unwrap();
    assert!(first.contains("acpipowerbutton"));
    assert!(first.contains("controlvm stop-test poweroff"));
    fs::write(&state, "running").unwrap();
    fs::write(&log, "").unwrap();
    assert!(call(&["stop"], "yes").status.success());
    assert!(
        !fs::read_to_string(&log)
            .unwrap()
            .contains("controlvm stop-test poweroff")
    );
    fs::write(&state, "running").unwrap();
    fs::write(&log, "").unwrap();
    assert!(call(&["stop", "--force"], "no").status.success());
    assert!(
        !fs::read_to_string(&log)
            .unwrap()
            .contains("acpipowerbutton")
    );
}

#[test]
fn export_preserves_existing_files_and_requires_current_build() {
    let root = Folder::new();
    assert!(cli(&root, &["new", "sample"]).status.success());
    let project = root.0.join("sample");
    let out = project.join(".appliance");
    let call = |file: &str| {
        Command::new(env!("CARGO_BIN_EXE_appliance"))
            .current_dir(&project)
            .args(["export", file])
            .output()
            .unwrap()
            .status
            .success()
    };
    assert!(!call("fresh.iso"));
    fs::write(out.join("image.iso"), b"boot").unwrap();
    fs::copy(
        project.join("appliance.toml"),
        out.join("build-manifest.toml"),
    )
    .unwrap();
    assert!(!call("missing-checksum.iso"));
    let digest = Command::new("sha256sum")
        .arg(out.join("image.iso"))
        .output()
        .unwrap();
    fs::write(out.join("image.sha256"), digest.stdout).unwrap();
    assert!(call("fresh.iso"));
    fs::write(out.join("image.iso"), b"next").unwrap();
    assert!(!call("damaged.iso"));
    assert!(!call("fresh.iso"));
    assert_eq!(fs::read(project.join("fresh.iso")).unwrap(), b"boot");
    assert!(!call("foo.zip"));
    fs::write(project.join("old.ova"), b"keep").unwrap();
    assert!(!call("old.ova"));
    assert_eq!(fs::read(project.join("old.ova")).unwrap(), b"keep");
    fs::write(out.join("build-manifest.toml"), b"stale").unwrap();
    assert!(!call("stale.iso"));
}

#[test]
fn help_is_plain_and_build_rejects_unsupported_formats_before_lookup() {
    let root = Folder::new();
    let help = cli(&root, &["--help"]);
    let text = String::from_utf8_lossy(&help.stdout);
    assert!(
        help.status.success() && text.contains("--format iso|ova|both") && !text.contains('\x1b')
    );
    let bad = cli(&root, &["build", "--format", "vmdk"]);
    assert!(!bad.status.success());
    assert!(String::from_utf8_lossy(&bad.stderr).contains("--format requires"));
}

#[test]
fn commands_report_selected_links_and_reject_an_unavailable_applet() {
    use std::os::unix::fs::PermissionsExt;
    let root = Folder::new();
    assert!(cli(&root, &["new", "profiles"]).status.success());
    let project = root.0.join("profiles");
    let bb = root.0.join("busybox");
    fs::write(&bb,"#!/bin/sh\nprintf '%s\\n' sh setsid cttyhack ip ifconfig route udhcpc sync poweroff reboot mount umount ls cat echo printf ping vi\n").unwrap();
    fs::set_permissions(&bb, fs::Permissions::from_mode(0o755)).unwrap();
    let list = || {
        Command::new(env!("CARGO_BIN_EXE_appliance"))
            .current_dir(&project)
            .env("BUSYBOX", &bb)
            .arg("commands")
            .output()
            .unwrap()
    };
    let path = project.join("appliance.toml");
    let text = fs::read_to_string(&path)
        .unwrap()
        .replace("standard", "custom");
    fs::write(&path, format!("{text}busybox-applets = \"ping\"\n")).unwrap();
    let output = list();
    assert!(output.status.success());
    let summary = String::from_utf8(output.stdout).unwrap();
    assert!(
        summary
            .lines()
            .any(|l| l.contains("Linked") && l.contains("ping") && !l.contains("vi"))
    );
    assert!(
        summary
            .lines()
            .any(|l| l.contains("Unlinked") && l.contains("vi"))
    );
    fs::write(&path, format!("{text}busybox-exclude = \"vi\"\n")).unwrap();
    let rejected = list();
    assert!(!rejected.status.success());
    assert!(
        String::from_utf8_lossy(&rejected.stderr).contains("still compiles excluded applet vi")
    );
    fs::write(&path, format!("{text}busybox-exclude = \"sh\"\n")).unwrap();
    assert!(String::from_utf8_lossy(&list().stderr).contains("essential guest applet sh"));
    fs::write(path, format!("{text}busybox-applets = \"nonexistent\"\n")).unwrap();
    assert!(!list().status.success());
}

#[test]
fn typed_project_scaffolds_components_without_editing_registrations() {
    let root = Folder::new();
    let out = cli(
        &root,
        &[
            "new",
            "--name",
            "compact",
            "--directory",
            "custom",
            "--sdk",
            "rust",
            "--non-interactive",
        ],
    );
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let project = root.0.join("custom");
    let entries: std::collections::BTreeSet<_> = fs::read_dir(&project)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(
        entries,
        [
            ".appliance",
            ".gitignore",
            "AGENTS.md",
            "Cargo.toml",
            "appliance.toml",
            "system.rs"
        ]
        .into_iter()
        .map(String::from)
        .collect()
    );
    let manifest = fs::read(project.join("appliance.toml")).unwrap();
    let cargo = fs::read(project.join("Cargo.toml")).unwrap();
    let spec = fs::read(project.join("system.rs")).unwrap();
    assert!(String::from_utf8_lossy(&manifest).contains("sdk = \"rust\""));
    assert!(String::from_utf8_lossy(&spec).contains("appliance_sdk::build::run(system)"));

    let add = |cwd: &Path, args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_appliance"))
            .current_dir(cwd)
            .arg("add")
            .args(args)
            .output()
            .unwrap()
    };
    let command = add(&project, &["command", "sample"]);
    assert!(command.status.success());
    let output = String::from_utf8(command.stdout).unwrap();
    assert!(output.contains("path = \"commands/sample.rs\""));
    assert!(output.contains("CommandSpec::rust_binary(\"sample\", \"sample\")"));
    assert!(!project.join("services").exists());
    let sample = project.join("commands/sample.rs");
    fs::write(&sample, "// user content\n").unwrap();
    for args in [
        vec!["command", "sample"],
        vec!["command", "sample", "--layout", "module"],
        vec!["service", "sample"],
        vec!["command", "../sample"],
    ] {
        assert!(!add(&project, &args).status.success(), "{args:?}");
    }
    assert_eq!(fs::read_to_string(sample).unwrap(), "// user content\n");

    let service = add(
        &project.join("commands"),
        &["service", "worker", "--layout", "module"],
    );
    assert!(service.status.success());
    let output = String::from_utf8(service.stdout).unwrap();
    assert!(output.contains("path = \"services/worker/main.rs\""));
    assert!(output.contains("ServiceSpec::restart(\"worker\", \"/usr/bin/worker\")"));
    assert!(project.join("services/worker/implementation.rs").is_file());
    assert_eq!(fs::read(project.join("Cargo.toml")).unwrap(), cargo);
    assert_eq!(fs::read(project.join("system.rs")).unwrap(), spec);
    assert_eq!(fs::read(project.join("appliance.toml")).unwrap(), manifest);

    assert!(cli(&root, &["new", "--non-interactive"]).status.success());
    assert!(root.0.join("my-appliance/system.rs").is_file());
    assert!(!cli(&root, &["new", "--sdk", "python"]).status.success());
}

#[test]
fn run_and_stop_reject_bad_arguments_before_loading_a_project() {
    let root = Folder::new();
    for (args, error) in [
        (
            &["run", "--provider"][..],
            "--provider requires virtualbox or qemu",
        ),
        (&["run", "--enroll"], "--enroll requires an account name"),
        (
            &["run", "--enroll", "root"],
            "invalid enrollment account name",
        ),
        (
            &["run", "--enroll", "owner", "--enroll", "other"],
            "usage: appliance run",
        ),
        (&["stop", "--timeout"], "--timeout requires seconds"),
        (
            &["stop", "--timeout", "301", "--timeout", "20"],
            "shutdown timeout must be at most 300 seconds",
        ),
        (&["stop", "--provider"], "usage: appliance stop"),
    ] {
        let output = cli(&root, args);
        assert!(!output.status.success(), "{args:?}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains(error), "{args:?}: {stderr}");
    }
}
