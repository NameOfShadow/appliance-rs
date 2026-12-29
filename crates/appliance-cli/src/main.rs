mod build_plan;
mod commands;
mod dev_exec;
mod dev_protocol;
mod guest;
mod host;
mod image;
mod lifecycle;
mod manifest;
mod scaffold;
mod spec;
mod ui;
mod virtualbox;
use host::{Format, Options};
mod cache;
mod export;
mod project_target;

use std::{
    collections::BTreeMap,
    env,
    error::Error,
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};
type Result<T> = std::result::Result<T, Box<dyn Error>>;
const VERSION: &str = env!("CARGO_PKG_VERSION");
fn run(cmd: &mut Command) -> Result<()> {
    if !ui::interactive() || env::var_os("NO_COLOR").is_some() {
        cmd.env("CARGO_TERM_COLOR", "never");
    }
    let status = cmd
        .status()
        .map_err(|e| format!("cannot start {}: {e}", cmd.get_program().to_string_lossy()))?;
    if !status.success() {
        return Err(format!(
            "{} failed ({status}). Check the tool output above.",
            cmd.get_program().to_string_lossy()
        )
        .into());
    }
    Ok(())
}
fn validate_backend(root: &Path) -> Result<()> {
    if !root.join("scripts/build/build-initramfs.sh").is_file() {
        return Err("invalid backend checkout".into());
    }
    let version = if root.join("BACKEND_VERSION").is_file() {
        fs::read_to_string(root.join("BACKEND_VERSION"))?
            .trim()
            .to_owned()
    } else {
        fs::read_to_string(root.join("Cargo.toml"))?
            .lines()
            .find_map(|line| {
                line.strip_prefix("version = \"")
                    .and_then(|v| v.strip_suffix('"'))
            })
            .ok_or("backend version is missing")?
            .to_owned()
    };
    if version != VERSION {
        return Err(format!("backend version {version} is incompatible with CLI {VERSION}").into());
    }
    Ok(())
}
fn source_backend() -> Option<PathBuf> {
    let source = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .ok()?;
    validate_backend(&source).ok()?;
    Some(source)
}
fn backend() -> Result<PathBuf> {
    if let Some(path) = env::var_os("APPLIANCE_BACKEND") {
        let root = PathBuf::from(path).canonicalize()?;
        validate_backend(&root)?;
        return Ok(root);
    }
    cache::default_backend(source_backend().as_deref())
}
fn sdk_bridge(project: &Path, backend: &Path) -> Result<()> {
    let generated = project.join(".appliance");
    if generated
        .symlink_metadata()
        .is_ok_and(|m| m.file_type().is_symlink())
    {
        return Err("project .appliance directory must not be a symlink".into());
    }
    fs::create_dir_all(&generated)?;
    let link = generated.join("sdk");
    let target = backend.join("crates/appliance-sdk");
    match fs::symlink_metadata(&link) {
        Ok(metadata) if metadata.file_type().is_symlink() => {
            if fs::read_link(&link)? == target {
                return Ok(());
            }
            fs::remove_file(&link)?;
        }
        Ok(_) => return Err(
            "generated .appliance/sdk exists and is not a symlink; inspect it before removing it"
                .into(),
        ),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    std::os::unix::fs::symlink(target, link)?;
    Ok(())
}
fn prepare(p: &Project) -> Result<PathBuf> {
    let root = p.backend()?;
    sdk_bridge(&p.root, &root)?;
    Ok(root)
}
fn valid_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 63
        && s.as_bytes()[0].is_ascii_lowercase()
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !s.ends_with('-')
        && !s.contains("--")
}
fn quote(s: &str) -> String {
    format!("{:?}", s)
}
#[derive(Debug)]
struct Project {
    root: PathBuf,
    values: BTreeMap<String, String>,
    manifest: manifest::Manifest,
    manifest_text: String,
}
impl Project {
    fn load() -> Result<Self> {
        let mut root = env::current_dir()?;
        while !root.join("appliance.toml").is_file() {
            if !root.pop() {
                return Err("no appliance.toml found in this directory or its parents".into());
            }
        }
        let manifest_text = fs::read_to_string(root.join("appliance.toml"))?;
        let (manifest, values) = manifest::Manifest::parse(&manifest_text)?;
        let p = Self {
            root,
            values,
            manifest,
            manifest_text,
        };
        p.validate()?;
        Ok(p)
    }

    fn validate(&self) -> Result<()> {
        let p = self;
        if p.get("platform")? != VERSION {
            return Err("unsupported manifest format or platform version".into());
        }
        match p.values.get("sdk").map(String::as_str) {
            Some("rust") if p.values.contains_key("binaries") => {
                return Err(
                    "declare Rust binaries in the system spec when sdk = \"rust\" is set".into(),
                );
            }
            Some("rust") | None => {}
            Some(_) => return Err("only sdk = \"rust\" is supported".into()),
        }
        let declarative = p.manifest.declarative();
        if declarative
            && ["sdk", "builder", "binaries"]
                .iter()
                .any(|key| p.values.contains_key(*key))
        {
            return Err("system spec provider collision: remove sdk, builder and binaries when using spec or python".into());
        }
        if p.get("backend")?.is_empty() || p.get("kernel")?.is_empty() {
            return Err("backend and kernel must be nonempty".into());
        }
        if let Some(version) = p.get("backend")?.strip_prefix("cache:")
            && (version != VERSION || !cache::valid_hash(p.get("backend-sha256")?))
        {
            return Err(
                "cache backend requires a compatible version and valid backend-sha256 pin".into(),
            );
        }
        let builder = if declarative {
            "build-spec"
        } else {
            p.builder()?
        };
        for (key, value) in [("name", p.get("name")?), ("builder", builder)] {
            if !valid_name(value) {
                return Err(format!("invalid {key}").into());
            }
        }
        if !declarative
            && !p.typed_spec()
            && p.guest_binaries()?.into_iter().any(|bin| !valid_name(bin))
        {
            return Err("invalid binaries list".into());
        }
        if p.get("target")? != "x86_64-unknown-linux-musl" {
            return Err("only x86_64-unknown-linux-musl is supported".into());
        }
        if !["minimal", "network", "firewall", "storage"].contains(&p.get("profile")?) {
            return Err("unknown kernel profile".into());
        }
        for (k, min, max) in [("cpus", 1, 64), ("memory", 64, 1048576)] {
            let n: u32 = p.get(k)?.parse()?;
            if n < min || n > max {
                return Err(format!("invalid {k}").into());
            }
        }
        p.adapters()?;
        commands::Selection::validate_manifest(p)?;
        Ok(())
    }
    fn get(&self, k: &str) -> Result<&str> {
        self.values
            .get(k)
            .map(String::as_str)
            .ok_or_else(|| format!("missing manifest key: {k}").into())
    }
    fn backend(&self) -> Result<PathBuf> {
        let value = self.get("backend")?;
        if let Some(version) = value.strip_prefix("cache:") {
            if version != VERSION {
                return Err("backend version does not match this CLI".into());
            }
            let pin = self.get("backend-sha256")?;
            if !cache::valid_hash(pin) {
                return Err("cache backend requires a valid backend-sha256 pin".into());
            }
            return cache::resolve(Some(pin));
        }
        let root = self.root.join(value).canonicalize()?;
        validate_backend(&root)?;
        Ok(root)
    }
    fn output(&self) -> PathBuf {
        self.root.join(".appliance")
    }
    fn typed_spec(&self) -> bool {
        self.values.get("sdk").is_some_and(|value| value == "rust")
    }
    fn builder(&self) -> Result<&str> {
        if self.typed_spec() {
            Ok(self
                .values
                .get("builder")
                .map_or("build-spec", String::as_str))
        } else {
            self.get("builder")
        }
    }
    fn guest_binaries(&self) -> Result<Vec<&str>> {
        let value = self.get("binaries")?;
        Ok(if value.is_empty() {
            Vec::new()
        } else {
            value.split(',').collect()
        })
    }
    fn adapters(&self) -> Result<u8> {
        let count: u8 = self
            .values
            .get("adapters")
            .map(String::as_str)
            .unwrap_or("1")
            .parse()?;
        if !(1..=8).contains(&count) {
            return Err("adapters must be between 1 and 8".into());
        }
        Ok(count)
    }
    fn kernel(&self) -> Result<PathBuf> {
        let k = self.get("kernel")?;
        if k == "auto" {
            Ok(self.backend()?.join(format!(
                "dist/appliance-linux-7.3.11-{}-bzImage",
                self.get("profile")?
            )))
        } else {
            Ok(self.root.join(k))
        }
    }
}
fn cargo(p: &Project, bins: &[&str], guest: bool) -> Result<()> {
    let mut c = Command::new("cargo");
    c.current_dir(&p.root)
        .args(["build", "--release", "--manifest-path"])
        .arg(p.root.join("Cargo.toml"))
        .arg("--target-dir")
        .arg(p.root.join("target"));
    for bin in bins {
        c.args(["--bin", bin]);
    }
    if guest {
        c.args(["--target", p.get("target")?]);
    }
    run(&mut c)
}
fn image_tools_shell(p: &Project, o: &Options) -> Result<bool> {
    let missing = host::preflight(p.get("target")?, o.format != Format::Iso)?;
    if missing.is_empty() {
        return Ok(false);
    }
    let exe = env::current_exe()?;
    let quoted = format!(
        "'{}'",
        exe.to_str()
            .ok_or("non UTF-8 CLI path")?
            .replace('\'', "'\\''")
    );
    let command = format!(
        "exec {quoted} build --format {}{}",
        o.format.name(),
        if o.rebuild { " --rebuild-kernel" } else { "" }
    );
    ui::line(
        "Fallback",
        format!("Nix will provide {}", missing.join(", ")),
    );
    let mut shell = Command::new("nix-shell");
    shell.args(["-p", "grub2", "xorriso", "mtools"]);
    if o.format != Format::Iso && host::mke2fs().is_none() {
        shell.arg("e2fsprogs");
    }
    run(shell
        .current_dir(&p.root)
        .env("APPLIANCE_IMAGE_SHELL", "1")
        .args(["--run", &command]))?;
    Ok(true)
}

fn verify_kernel_cache(p: &Project, os: &Path, kernel: &Path) -> Result<()> {
    if digest(kernel)? != fs::read_to_string(format!("{}.sha256", kernel.display()))?.trim() {
        return Err("kernel checksum mismatch".into());
    }
    let mut fragments = vec![
        os.join("config/kernel/base.config"),
        os.join(format!("config/kernel/{}.config", p.get("profile")?)),
    ];
    if let Some(fragment) = p.values.get("fragment").filter(|s| !s.is_empty()) {
        fragments.push(p.root.join(fragment));
    }
    for fragment in fragments {
        let result = Command::new("python3")
            .arg(os.join("tools/kernel-profile.py"))
            .arg("verify")
            .arg(fragment)
            .arg(format!("{}.config", kernel.display()))
            .output()?;
        if !result.status.success() {
            return Err(String::from_utf8_lossy(&result.stderr).into_owned().into());
        }
    }
    Ok(())
}

fn build(p: &Project, o: Options) -> Result<()> {
    let output = p.output();
    let ova = output.join("image.ova");
    if o.format != Format::Iso && ova.symlink_metadata().is_ok() {
        return Err(format!(
            "move {} before rebuilding OVA or use appliance export with a new path",
            ova.display()
        )
        .into());
    }
    if image_tools_shell(p, &o)? {
        return Ok(());
    }
    let rebuild_kernel = o.rebuild;
    ui::section(&format!("Build / {} / {}", p.get("name")?, o.format.name()));
    if output
        .symlink_metadata()
        .is_ok_and(|metadata| !metadata.is_dir())
    {
        return Err("project .appliance must be a real directory".into());
    }
    fs::create_dir_all(&output)?;
    let _guard = Lock::acquire(&output.join("build.lock"))?;
    let stage = lifecycle::Stage::new(&output)?;
    let out = stage.path();
    ui::line("Phase", "pre_build");
    stage.hooks(p, false)?;
    let policy = p.manifest.stage_runtime_permissions(&p.root, out)?;
    let os = prepare(p)?;
    ui::line("Backend", format!("{VERSION} at {}", os.display()));
    let commands = commands::Selection::load(p, &os)?;
    ui::line("Commands", commands.summary());
    let declarative = p.manifest.declarative();
    if !declarative {
        project_target::prepare(&p.root)?;
    }
    let target = p.get("target")?;
    if !host::target_ready(target) {
        run(Command::new("rustup").args(["target", "add", target]))?;
        if !host::target_ready(target) {
            return Err(
                format!("active rustc still lacks {target}. Check rustup show and PATH.").into(),
            );
        }
    }
    if (declarative || p.typed_spec()) && !scaffold::supports_typed_spec(&os) {
        return Err(
            "this backend lacks Rust system spec support; use a backend with the typed SDK".into(),
        );
    }
    ui::line("Compile", "Host system spec");
    let (hook, python_inventory) = if declarative {
        spec::compile(p, out)?
    } else {
        let builder = p.builder()?;
        cargo(p, &[builder], false)?;
        (
            p.root.join("target/release").join(builder),
            spec::PythonInventory::default(),
        )
    };
    let plan = (declarative || p.typed_spec())
        .then(|| build_plan::BuildPlan::discover(&hook, &p.root))
        .transpose()?;
    ui::line("Phase", "build");
    let binaries: Vec<_> = if let Some(plan) = &plan {
        plan.targets().collect()
    } else {
        p.guest_binaries()?
    };
    if !binaries.is_empty() {
        if declarative {
            project_target::prepare(&p.root)?;
        }
        ui::line(
            "Compile",
            format!("Guest binaries for {target}: {}", binaries.join(", ")),
        );
        cargo(p, &binaries, true)?;
    }
    let mut kernel = p.kernel()?;
    if p.get("kernel")? == "auto" {
        let mut cached = verify_kernel_cache(p, &os, &kernel);
        if cached.is_err() && !rebuild_kernel {
            fs::create_dir_all(os.join("dist"))?;
            let mut candidates: Vec<_> = fs::read_dir(os.join("dist"))?
                .filter_map(|e| e.ok())
                .filter(|e| e.file_name().to_string_lossy().ends_with("-bzImage"))
                .map(|e| e.path())
                .collect();
            candidates.sort_by_key(|path| fs::metadata(path).map(|m| m.len()).unwrap_or(u64::MAX));
            for candidate in candidates {
                if verify_kernel_cache(p, &os, &candidate).is_ok() {
                    kernel = candidate;
                    cached = Ok(());
                    break;
                }
            }
        }
        if cached.is_err() || rebuild_kernel {
            if !os.join("build/linux-7.3.11/Makefile").is_file() {
                return Err("backend has no compatible cached kernel; use a supplied profile/kernel or a source checkout".into());
            }
            run(Command::new(os.join("scripts/build/kernel-env.sh"))
                .env("APPLIANCE_KERNEL_PROFILE", p.get("profile")?)
                .env(
                    "APPLIANCE_KERNEL_FRAGMENT",
                    p.values
                        .get("fragment")
                        .filter(|s| !s.is_empty())
                        .map(|s| p.root.join(s))
                        .unwrap_or_default(),
                )
                .env("APPLIANCE_KERNEL_OUTPUT", &kernel))?;
        } else {
            ui::line("Kernel", format!("verified {}", kernel.display()));
        }
    }
    if !kernel.is_file() {
        return Err(format!("kernel not found: {}", kernel.display()).into());
    }
    ui::line("Image", "Assemble guest filesystem and bootable ISO");
    let lifecycle = p.manifest.guest.stage_guest_manifest(out)?;
    let mut assemble = Command::new(os.join("scripts/build/build-initramfs.sh"));
    assemble
        .env_remove("CARGO_TARGET_DIR")
        .env_remove("APPLIANCE_TYPED_BUILD_PLAN")
        .env_remove("APPLIANCE_SYSTEM_SPEC_DIR")
        .env_remove("APPLIANCE_GUEST_LIFECYCLE_MANIFEST")
        .env_remove("APPLIANCE_RUNTIME_PERMISSIONS")
        .env("APPLIANCE_OUTPUT_DIR", out)
        .env("APPLIANCE_APPLETS", commands.list())
        .env("APPLIANCE_ROOTFS_HOOK", hook);
    if let Some(plan) = &plan {
        assemble
            .env("APPLIANCE_TYPED_BUILD_PLAN", plan.wire())
            .env("APPLIANCE_SYSTEM_SPEC_DIR", &p.root);
    }
    if let Some(path) = &lifecycle {
        assemble.env("APPLIANCE_GUEST_LIFECYCLE_MANIFEST", path);
    }
    if policy.is_some() {
        assemble.env(
            "APPLIANCE_RUNTIME_PERMISSIONS",
            out.join("runtime-permissions.json"),
        );
    }
    run(&mut assemble)?;
    if let Some(bytes) = &policy {
        use std::os::unix::fs::MetadataExt;

        let installed = out.join("rootfs/usr/lib/appliance/runtime-permissions.json");
        if !installed
            .symlink_metadata()
            .is_ok_and(|metadata| metadata.is_file() && metadata.mode() & 0o7777 == 0o444)
            || fs::read(installed).ok().as_deref() != Some(bytes)
        {
            return Err("backend did not install the requested runtime permissions; use a compatible backend".into());
        }
    }
    if let Some(path) = &lifecycle {
        let installed = out.join("rootfs/usr/lib/appliance/guest-lifecycle.json");
        if fs::read(installed).ok().as_deref() != Some(&fs::read(path)?) {
            return Err("backend did not install the requested guest lifecycle manifest; use a compatible backend".into());
        }
    }
    python_inventory.verify(&out.join("rootfs"))?;
    commands.validate(&out.join("rootfs"))?;
    ui::line("OK", "Guest commands and boot dependencies verified");
    let iso = out.join("iso-root");
    if iso.exists() {
        fs::remove_dir_all(&iso)?;
    }
    fs::create_dir_all(iso.join("boot/grub"))?;
    fs::copy(&kernel, iso.join("boot/vmlinuz"))?;
    fs::copy(
        out.join("initramfs.cpio.gz"),
        iso.join("boot/initramfs.cpio.gz"),
    )?;
    fs::write(
        iso.join("boot/grub/grub.cfg"),
        "set timeout=0\nmenuentry 'ApplianceOS' {\n linux /boot/vmlinuz console=ttyS0,115200 console=tty0 tsc=nowatchdog rdinit=/init loglevel=5 panic=10\n initrd /boot/initramfs.cpio.gz\n}\n",
    )?;
    let image = output.join("image.iso");
    let image_hash = image::assemble(out, &output, &iso, rebuild_kernel)?;
    let initramfs_hash = digest(&out.join("initramfs.cpio.gz"))?;
    ui::line("Phase", "post_build");
    stage.hooks(p, true)?;
    stage.verify("image.iso", &image_hash)?;
    stage.verify("initramfs.cpio.gz", &initramfs_hash)?;
    if fs::read(p.root.join("appliance.toml"))? != p.manifest_text.as_bytes() {
        return Err("appliance.toml changed during the build; retry with a stable manifest".into());
    }
    fs::write(out.join("build-manifest.toml"), &p.manifest_text)?;
    fs::write(
        out.join("image.sha256"),
        format!("{image_hash}  {}\n", image.display()),
    )?;
    let has_guest_lifecycle = p.manifest.guest.write(out)?;
    let mut provenance = format!(
        "platform={VERSION}\nkernel_sha256={}\ninitramfs_sha256={}\nimage_sha256={}\n",
        digest(&kernel)?,
        initramfs_hash,
        image_hash
    );
    for tool in ["cargo", "rustc"] {
        let output = Command::new(tool).arg("--version").output()?;
        if !output.status.success() {
            return Err(format!("cannot record {tool} version").into());
        }
        provenance.push_str(&format!(
            "{tool}={}\n",
            String::from_utf8_lossy(&output.stdout).trim()
        ));
    }
    for bin in binaries {
        provenance.push_str(&format!(
            "binary.{bin}={}\n",
            digest(
                &p.root
                    .join("target")
                    .join(p.get("target")?)
                    .join("release")
                    .join(bin)
            )?
        ));
    }
    for (name, path) in [
        ("project_lock", p.root.join("Cargo.lock")),
        ("platform_lock", os.join("Cargo.lock")),
    ] {
        if path.is_file() {
            provenance.push_str(&format!("{name}={}\n", digest(&path)?));
        }
    }
    fs::write(out.join("build-info.txt"), provenance)?;
    if o.format != Format::Iso {
        ui::line("Package", "Create a clean VirtualBox appliance");
        export::write_from(p, out, &out.join("image.ova"), true)?;
    }
    stage.publish(&output, o.format != Format::Iso, has_guest_lifecycle)?;
    ui::line(
        if o.format == Format::Ova {
            "Boot ISO"
        } else {
            "ISO"
        },
        format!(
            "{} ({} bytes)",
            image.display(),
            fs::metadata(&image)?.len()
        ),
    );
    if o.format != Format::Iso {
        ui::line("OVA", ova.display());
    }
    ui::line("OK", "Build complete");
    ui::line(
        "Next",
        "appliance run --provider virtualbox  or  appliance run --provider qemu",
    );
    Ok(())
}
struct Lock(PathBuf);
impl Lock {
    fn acquire(path: &Path) -> Result<Self> {
        let mut f=fs::OpenOptions::new().write(true).create_new(true).open(path).map_err(|e|format!("{}: {e}; if a builder crashed, remove this lock after checking no build is active",path.display()))?;
        use std::io::Write;
        writeln!(f, "{}", std::process::id())?;
        Ok(Self(path.to_owned()))
    }
}
impl Drop for Lock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}
fn vm_configure(p: &Project, action: &str, recreate: bool, no_start: bool) -> Result<()> {
    let os = p.backend()?;
    let out = p.output();
    let name = p.get("name")?;
    let script = if action == "remove" {
        "remove-virtualbox-vm.sh"
    } else {
        "create-virtualbox-vm.sh"
    };
    let mut c = Command::new(os.join("scripts/vm").join(script));
    c.env("APPLIANCE_VM_BASE", out.join("virtualbox"))
        .env("APPLIANCE_VM_ISO", out.join("image.iso"))
        .env("APPLIANCE_VM_DATA", out.join("data.vdi"))
        .env("APPLIANCE_VM_EXTERNAL_IMAGE", "1")
        .env("APPLIANCE_VM_NICS", p.adapters()?.to_string())
        .env("APPLIANCE_VM_MEMORY", p.get("memory")?)
        .env("APPLIANCE_VM_CPUS", p.get("cpus")?);
    if action == "remove" {
        c.arg(name);
    } else {
        if !out.join("image.iso").is_file() {
            return Err("run appliance build first".into());
        }
        if !recreate
            && Command::new("VBoxManage")
                .args(["showvminfo", name])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()?
                .success()
        {
            ensure_owned_vm(p)?;
            if no_start {
                return Ok(());
            }
            return run(Command::new("VBoxManage").args(["startvm", name, "--type", "gui"]));
        }
        c.args(["--name", name]);
        if no_start {
            c.arg("--no-start");
        }
    }
    run(&mut c)
}
fn qemu(p: &Project, development: bool, enroll: Option<&str>) -> Result<()> {
    let out = p.output();
    let image = out.join("image.iso");
    if !image.is_file() {
        return Err("run appliance build first".into());
    }
    // Extract the selected ISO's boot files so headless QEMU can select its
    // serial console without changing the universal VirtualBox ISO entry.
    let boot = out.join("qemu-boot");
    let checksum = digest(&image)?;
    let fingerprint = || -> Result<String> {
        Ok(format!(
            "{checksum}\n{}\n{}",
            digest(&boot.join("vmlinuz"))?,
            digest(&boot.join("initramfs.cpio.gz"))?
        ))
    };
    if !fs::read_to_string(boot.join("source.sha256"))
        .is_ok_and(|stamp| fingerprint().is_ok_and(|s| s == stamp))
    {
        if boot.exists() {
            fs::remove_dir_all(&boot)?;
        }
        fs::create_dir(&boot)?;
        for (source, target) in [
            ("/boot/vmlinuz", "vmlinuz"),
            ("/boot/initramfs.cpio.gz", "initramfs.cpio.gz"),
        ] {
            run(Command::new("xorriso")
                .args(["-osirrox", "on", "-indev"])
                .arg(&image)
                .args(["-extract", source])
                .arg(boot.join(target)))?;
        }
        fs::write(boot.join("source.sha256"), fingerprint()?)?;
    }
    let disk = out.join("qemu-data.raw");
    if !disk.exists() {
        let mke2fs = host::mke2fs().ok_or("mke2fs is required; install e2fsprogs")?;
        let pending = out.join("qemu-data.pending.raw");
        let file = fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&pending)?;
        file.set_len(1024 * 1024 * 1024)?;
        drop(file);
        run(Command::new(mke2fs)
            .args(["-q", "-t", "ext4", "-F"])
            .arg(&pending))?;
        fs::rename(pending, &disk)?;
    }
    ui::line("Boot", image.display());
    let executable =
        PathBuf::from(env::var_os("QEMU").unwrap_or_else(|| "qemu-system-x86_64".into()));
    let executable =
        if development && executable.is_relative() && executable.components().count() > 1 {
            env::current_dir()?.join(executable)
        } else {
            executable
        };
    let mut command = Command::new(executable);
    let acceleration = if fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open("/dev/kvm")
        .is_ok()
    {
        "kvm"
    } else {
        "tcg"
    };
    let _endpoint = if development {
        let endpoint = dev_exec::Endpoint::create(p)?;
        command.current_dir(&out).args([
            "-serial",
            "stdio",
            "-chardev",
            "socket,id=appliance-exec,path=dev-exec/serial.sock,server=on,wait=off",
            "-serial",
            "chardev:appliance-exec",
        ]);
        Some(endpoint)
    } else {
        None
    };
    let mut boot_args = String::from("console=ttyS0,115200 tsc=nowatchdog rdinit=/init loglevel=5");
    if development {
        boot_args.push_str(" appliance.dev_exec=1");
    }
    if let Some(account) = enroll {
        boot_args.push_str(" appliance.enroll=");
        boot_args.push_str(account);
    }
    command
        .args([
            "-machine",
            &format!("accel={acceleration}"),
            "-m",
            p.get("memory")?,
            "-smp",
            p.get("cpus")?,
            "-kernel",
        ])
        .arg(boot.join("vmlinuz"))
        .arg("-initrd")
        .arg(boot.join("initramfs.cpio.gz"))
        .args([
            "-append",
            &boot_args,
            "-drive",
            &format!("file={},format=raw,if=virtio", disk.display()),
            "-netdev",
            "user,id=net0",
            "-device",
            "virtio-net-pci,netdev=net0",
            "-nographic",
            "-monitor",
            "none",
            "-no-reboot",
        ]);
    for index in 1..p.adapters()? {
        command.args([
            "-netdev",
            &format!("user,id=net{index}"),
            "-device",
            &format!("virtio-net-pci,netdev=net{index}"),
        ]);
    }
    run(&mut command)
}

fn ensure_owned_vm(p: &Project) -> Result<()> {
    let info = Command::new("VBoxManage")
        .args(["showvminfo", p.get("name")?, "--machinereadable"])
        .output()?;
    if !info.status.success() {
        return Err("VM not found or VirtualBox unavailable".into());
    }
    let text = String::from_utf8(info.stdout)?;
    let file = text
        .lines()
        .find_map(|l| {
            l.strip_prefix("CfgFile=\"")
                .and_then(|l| l.strip_suffix('"'))
        })
        .ok_or("cannot locate VM settings")?;
    let expected = p
        .output()
        .join("virtualbox")
        .join(p.get("name")?)
        .canonicalize()?;
    if Path::new(file)
        .parent()
        .ok_or("invalid VM settings path")?
        .canonicalize()?
        != expected
    {
        return Err("VM name belongs to another project; change name in appliance.toml".into());
    }
    Ok(())
}
fn digest(path: &Path) -> Result<String> {
    let result = Command::new("sha256sum").arg(path).output()?;
    if !result.status.success() {
        return Err("sha256sum failed".into());
    }
    let digest = String::from_utf8(result.stdout)?
        .split_whitespace()
        .next()
        .ok_or("missing digest")?
        .to_owned();
    if digest.len() != 64 || !digest.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("invalid digest".into());
    }
    Ok(digest)
}
fn release(p: &Project, version: &str, sign_key: Option<&str>) -> Result<()> {
    if !valid_name(version) {
        return Err("release name must use lowercase letters, digits and hyphens".into());
    }
    let out = p.output();
    let _lock = Lock::acquire(&out.join("build.lock"))?;
    let directory = out.join("releases").join(version);
    if directory.exists() {
        return Err("release already exists".into());
    }
    let image = out.join("image.iso");
    let checksum = digest(&image)?;
    fs::create_dir_all(&directory)?;
    fs::copy(image, directory.join("image.iso"))?;
    fs::copy(
        out.join("build-manifest.toml"),
        directory.join("appliance.toml"),
    )?;
    fs::write(directory.join("sha256"), &checksum)?;
    let info = format!(
        "version={version}\nplatform={VERSION}\nimage_sha256={checksum}\nmanifest_sha256={}\n",
        digest(&directory.join("appliance.toml"))?
    );
    fs::write(directory.join("release-info"), info)?;
    if let Some(key) = sign_key {
        run(Command::new("openssl")
            .args(["pkeyutl", "-sign", "-rawin", "-inkey", key, "-in"])
            .arg(directory.join("release-info"))
            .arg("-out")
            .arg(directory.join("release.sig")))?;
    }
    println!(
        "Saved {} image release {version}",
        if sign_key.is_some() {
            "signed"
        } else {
            "local unsigned"
        }
    );
    Ok(())
}
fn activate(p: &Project, version: &str, verify_key: Option<&str>) -> Result<()> {
    if !valid_name(version) {
        return Err("invalid release name".into());
    }
    let out = p.output();
    let _lock = Lock::acquire(&out.join("build.lock"))?;
    // Swapping an ISO in use is forbidden. This does not update a running guest.
    if out.join("virtualbox").join(p.get("name")?).exists() {
        ensure_owned_vm(p)?;
        let info = Command::new("VBoxManage")
            .args(["showvminfo", p.get("name")?, "--machinereadable"])
            .output()?;
        if !info.status.success() {
            return Err("cannot determine VM state".into());
        }
        let text = String::from_utf8(info.stdout)?;
        if !text.contains("VMState=\"poweroff\"") && !text.contains("VMState=\"aborted\"") {
            return Err("stop the VM before activating an image".into());
        }
    }
    let directory = out.join("releases").join(version);
    let source = directory.join("image.iso");
    if digest(&source)? != fs::read_to_string(directory.join("sha256"))?.trim() {
        return Err("release checksum mismatch".into());
    }
    if let Some(key) = verify_key {
        let expected = format!(
            "version={version}\nplatform={VERSION}\nimage_sha256={}\nmanifest_sha256={}\n",
            digest(&source)?,
            digest(&directory.join("appliance.toml"))?
        );
        if fs::read_to_string(directory.join("release-info"))? != expected {
            return Err("signed release metadata mismatch".into());
        }
        run(Command::new("openssl")
            .args([
                "pkeyutl", "-verify", "-pubin", "-rawin", "-inkey", key, "-in",
            ])
            .arg(directory.join("release-info"))
            .arg("-sigfile")
            .arg(directory.join("release.sig")))?;
    }
    let pending = out.join("image.activate.iso");
    fs::copy(source, &pending)?;
    fs::rename(pending, out.join("image.iso"))?;
    fs::copy(
        directory.join("appliance.toml"),
        out.join("build-manifest.toml"),
    )?;
    fs::write(out.join("active-release"), version)?;
    fs::write(
        out.join("image.sha256"),
        format!(
            "{}  {}\n",
            digest(&out.join("image.iso"))?,
            out.join("image.iso").display()
        ),
    )?;
    println!(
        "Activated {version}; persistent data was preserved. Recreate the VM to attach this image."
    );
    Ok(())
}

fn copy_tree(source: &Path, destination: &Path) -> Result<()> {
    fs::create_dir_all(destination)?;
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let name = entry.file_name();
        if ["target", ".appliance", "__pycache__"]
            .iter()
            .any(|skip| name == *skip)
        {
            continue;
        }
        let target = destination.join(&name);
        let kind = entry.file_type()?;
        if kind.is_symlink() {
            return Err(
                format!("unexpected symlink in backend: {}", entry.path().display()).into(),
            );
        }
        if kind.is_dir() {
            copy_tree(&entry.path(), &target)?;
        } else if kind.is_file() {
            fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}
fn export_backend(destination: &str) -> Result<()> {
    let destination = env::current_dir()?.join(destination);
    export_backend_from(&backend()?, &destination)?;
    ui::line(
        "Exported",
        format!("Backend {VERSION} at {}", destination.display()),
    );
    Ok(())
}
fn export_backend_from(source: &Path, destination: &Path) -> Result<()> {
    validate_backend(source)?;
    let destination = destination.to_path_buf();
    if destination.exists() || destination.symlink_metadata().is_ok() {
        return Err("backend destination already exists".into());
    }
    fs::create_dir_all(destination.parent().ok_or("invalid export directory")?)?;
    let destination = destination
        .parent()
        .ok_or("invalid export directory")?
        .canonicalize()?
        .join(destination.file_name().ok_or("invalid export directory")?);
    if destination.starts_with(source) {
        return Err("export backend outside its source checkout".into());
    }
    fs::create_dir(&destination)?;
    for directory in [
        "src", "crates", "scripts", "tools", "config", "examples", ".cargo",
    ] {
        copy_tree(&source.join(directory), &destination.join(directory))?;
    }
    for file in ["Cargo.toml", "Cargo.lock"] {
        fs::copy(source.join(file), destination.join(file))?;
    }
    // Use the host toolchain in installed backends. The checkout pin also requests
    // development components that should never be fetched during an image build.
    for file in [
        "LICENSE",
        "THIRD_PARTY.md",
        "README.md",
        "CHANGELOG.md",
        "appliance",
    ] {
        if source.join(file).is_file() {
            fs::copy(source.join(file), destination.join(file))?;
        }
    }
    if source.join("licenses").is_dir() {
        copy_tree(&source.join("licenses"), &destination.join("licenses"))?;
    }
    if source.join("docs").is_dir() {
        copy_tree(&source.join("docs"), &destination.join("docs"))?;
    }
    for python_sdk in ["python/appliance_build.py", "python/appliance_runtime.py"] {
        if source.join(python_sdk).is_file() {
            fs::create_dir_all(destination.join("python"))?;
            fs::copy(source.join(python_sdk), destination.join(python_sdk))?;
        }
    }
    fs::create_dir_all(destination.join("dist"))?;
    for entry in fs::read_dir(source.join("dist"))? {
        let entry = entry?;
        let name = entry.file_name();
        let text = name.to_string_lossy();
        if !entry.file_type()?.is_file() {
            continue;
        }
        if text == "busybox-minimal" {
            fs::copy(entry.path(), destination.join("dist").join(name))?;
            continue;
        }
        if text.starts_with("appliance-linux-") && text.ends_with("-bzImage") {
            let kernel = entry.path();
            if !PathBuf::from(format!("{}.config", kernel.display())).is_file()
                || !PathBuf::from(format!("{}.sha256", kernel.display())).is_file()
            {
                continue;
            }
            if digest(&kernel)?
                != fs::read_to_string(format!("{}.sha256", kernel.display()))?.trim()
            {
                return Err("kernel checksum mismatch while packaging backend".into());
            }
            fs::copy(&kernel, destination.join("dist").join(&name))?;
            for suffix in ["config", "sha256"] {
                fs::copy(
                    format!("{}.{suffix}", kernel.display()),
                    destination.join("dist").join(format!("{text}.{suffix}")),
                )?;
            }
        }
    }
    fs::write(destination.join("BACKEND_VERSION"), VERSION)?;
    Ok(())
}

fn has_tool(tool: &str) -> bool {
    Command::new("sh")
        .args(["-c", "command -v \"$1\" >/dev/null", "doctor", tool])
        .status()
        .is_ok_and(|s| s.success())
}
fn vm_state(p: &Project) -> Result<String> {
    let info = Command::new("VBoxManage")
        .args(["showvminfo", p.get("name")?, "--machinereadable"])
        .output()?;
    if !info.status.success() {
        return Err("cannot determine VirtualBox VM state".into());
    }
    String::from_utf8(info.stdout)?
        .lines()
        .find_map(|line| {
            line.strip_prefix("VMState=\"")
                .and_then(|v| v.strip_suffix('"'))
                .map(str::to_owned)
        })
        .ok_or_else(|| "VM state is missing".into())
}
fn stop(p: &Project, force: bool, timeout: u64) -> Result<()> {
    ensure_owned_vm(p)?;
    let name = p.get("name")?;
    let state = vm_state(p)?;
    if state == "poweroff" || state == "aborted" {
        virtualbox::reset(p)?;
        ui::line("Info", format!("VM '{name}' is already off"));
        return Ok(());
    }
    if state == "saved" {
        if !force {
            ui::line(
                "Info",
                format!("VM '{name}' is saved and not running; --force discards the saved state"),
            );
            return Ok(());
        }
        run(Command::new("VBoxManage").args(["discardstate", name]))?;
        virtualbox::reset(p)?;
        ui::line("OK", format!("Discarded saved state of '{name}'"));
        return Ok(());
    }
    if !["running", "paused"].contains(&state.as_str()) {
        return Err(format!("cannot stop VM in state {state}").into());
    }
    if !force {
        if state == "paused" {
            run(Command::new("VBoxManage").args(["controlvm", name, "resume"]))?;
        }
        ui::line("Stop", format!("Requesting ACPI shutdown of '{name}'..."));
        run(Command::new("VBoxManage").args(["controlvm", name, "acpipowerbutton"]))?;
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(timeout);
        loop {
            if vm_state(p).is_ok_and(|state| matches!(state.as_str(), "poweroff" | "aborted")) {
                virtualbox::reset(p)?;
                ui::line("OK", format!("Stopped '{name}'"));
                return Ok(());
            }
            if std::time::Instant::now() >= deadline {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
        ui::line(
            "WARN",
            format!("Guest did not shut down in {timeout}s; forcing power-off."),
        );
    }
    ensure_owned_vm(p)?;
    run(Command::new("VBoxManage").args(["controlvm", name, "poweroff"]))?;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        if vm_state(p).is_ok_and(|state| matches!(state.as_str(), "poweroff" | "aborted")) {
            virtualbox::reset(p)?;
            ui::line("OK", format!("Stopped '{name}' (data disk kept)"));
            return Ok(());
        }
        if std::time::Instant::now() >= deadline {
            return Err("VM has not reached a powered-off state".into());
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
}
fn main() {
    if let Err(e) = dispatch() {
        ui::error(e);
        std::process::exit(1);
    }
}
fn dispatch() -> Result<()> {
    let mut raw = env::args_os().skip(1);
    if raw.next().is_some_and(|command| command == "exec") {
        let args: Vec<_> = raw.collect();
        if args.len() == 1 && (args[0] == "--help" || args[0] == "-h") {
            ui::help(Some("exec"));
            return Ok(());
        }
        let status = dev_exec::exec(&Project::load()?, &args)?;
        if status != 0 {
            std::process::exit(status);
        }
        return Ok(());
    }
    let args: Vec<String> = env::args().skip(1).collect();
    if args.len() == 2
        && matches!(
            args[0].as_str(),
            "commands"
                | "build"
                | "doctor"
                | "new"
                | "add"
                | "run"
                | "stop"
                | "prepare"
                | "backend"
                | "export"
        )
        && matches!(args[1].as_str(), "-h" | "--help")
    {
        ui::help(Some(&args[0]));
        return Ok(());
    }
    match args.first().map(String::as_str).unwrap_or("help") {
        "new" => scaffold::create(&args[1..]),
        "add" => scaffold::add(&Project::load()?, &args[1..]),
        "commands" if args.len()==1 => commands::Selection::show(&Project::load()?),
        "backend" => match args.get(1).map(String::as_str) {
            Some("export") if args.len()==3=>export_backend(&args[2]),
            Some("pack") if args.len()==3=>cache::pack(&backend()?,&env::current_dir()?.join(&args[2])),
            Some("install") if args.len()==3 || (args.len()==5 && args[3]=="--sha256")=>{let path=cache::install(&args[2],args.get(4).map(String::as_str))?;ui::line("Backend",path.display());Ok(())},
            Some("list") if args.len()==2=>cache::list(),
            _=>Err("usage: appliance backend install PATH|VERSION [--sha256 HASH] | pack FILE.tar.gz | export DIRECTORY | list".into()),
        },
        "export" => export::export(&args[1..]),
        "doctor" => host::doctor(&args[1..]),
        "prepare" => {let p=Project::load()?;let root=prepare(&p)?;ui::line("OK",format!("SDK ready at {}",root.join("crates/appliance-sdk").display()));ui::line("Next","appliance build");Ok(())},
        "build" => {let options=Options::parse(&args[1..],false)?;build(&Project::load()?,options)}
        "run" => {
            let mut provider = "virtualbox";
            let mut recreate = false;
            let mut development = false;
            let mut headless = false;
            let mut enroll = None;
            let mut i = 1;
            while i < args.len() {
                match args[i].as_str() {
                    "--headless" => {
                        headless = true;
                        i += 1;
                    }
                    "--dev-exec" => {
                        development = true;
                        i += 1;
                    }
                    "--enroll" if enroll.is_none() => {
                        let account = args.get(i + 1).ok_or("--enroll requires an account name")?;
                        if account.len() > 32 || account == "root"
                            || !account.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
                            || !account.bytes().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || b"_-".contains(&byte))
                        {
                            return Err("invalid enrollment account name".into());
                        }
                        enroll = Some(account.as_str());
                        i += 2;
                    }
                    "--recreate" => {
                        recreate = true;
                        i += 1;
                    }
                    "--provider" => {
                        provider = args
                            .get(i + 1)
                            .ok_or("--provider requires virtualbox or qemu")?;
                        i += 2;
                    }
                    _ => {
                        return Err(
                            "usage: appliance run [--provider virtualbox|qemu] [--recreate]".into(),
                        );
                    }
                }
            }
            let p = Project::load()?;
            ui::line("Start",format!("{} via {provider}",p.get("name")?));
            match provider {
                "virtualbox" => { virtualbox::start(&p,recreate,headless,development,enroll)?;ui::line("OK","VirtualBox started");ui::line("Next","appliance stop --timeout 20");Ok(()) },
                "qemu" => { qemu(&p, development, enroll)?; ui::line("OK","QEMU exited");Ok(()) },
                _=>Err("unknown VM provider".into()),
            }
        }
        "remove" => vm_configure(&Project::load()?, "remove", false, false),
        "stop" => {
            let mut force=false;let mut timeout=10;let mut i=1;
            while i<args.len(){match args[i].as_str(){"--force"=>{force=true;i+=1;},"--timeout"=>{timeout=args.get(i+1).ok_or("--timeout requires seconds")?.parse()?;if timeout>300{return Err("shutdown timeout must be at most 300 seconds".into());}i+=2;},_=>return Err("usage: appliance stop [--force] [--timeout SECONDS]".into())}}
            stop(&Project::load()?,force,timeout)
        }
        "release" if args.len() == 2 || (args.len() == 4 && args[2] == "--sign-key") => {
            release(&Project::load()?, &args[1], args.get(3).map(String::as_str))
        }
        "activate" if args.len() == 2 || (args.len() == 4 && args[2] == "--verify-key") => {
            activate(&Project::load()?, &args[1], args.get(3).map(String::as_str))
        }
        "version" | "--version" => {
            println!("appliance {VERSION}");
            Ok(())
        }
        "help" | "--help" | "-h" => {
            ui::help(None);
            Ok(())
        }
        other => Err(format!("unknown command: {other}. See appliance --help").into()),
    }
}
