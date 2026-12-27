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
    let status = cmd.status()?;
    if !status.success() {
        return Err(format!("command {cmd:?} failed: {status}").into());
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
// The v1 manifest deliberately supports a flat TOML subset: integer format and
// one basic quoted string per setting. Reject unsupported syntax rather than
// silently interpreting a different value. Guest settings live in the SDK.
#[derive(Debug)]
struct Project {
    root: PathBuf,
    values: BTreeMap<String, String>,
}
impl Project {
    fn load() -> Result<Self> {
        let mut root = env::current_dir()?;
        while !root.join("appliance.toml").is_file() {
            if !root.pop() {
                return Err("no appliance.toml found in this directory or its parents".into());
            }
        }
        let text = fs::read_to_string(root.join("appliance.toml"))?;
        let mut values = BTreeMap::new();
        for (i, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let (key, value) = line
                .split_once('=')
                .ok_or_else(|| format!("manifest line {}: expected key = value", i + 1))?;
            let key = key.trim();
            let value = value.trim();
            if ![
                "format",
                "name",
                "backend",
                "backend-sha256",
                "platform",
                "builder",
                "binaries",
                "target",
                "kernel",
                "fragment",
                "profile",
                "memory",
                "cpus",
                "adapters",
            ]
            .contains(&key)
            {
                return Err(format!("unknown manifest key: {key}").into());
            }
            let value = if key == "format" {
                value.to_owned()
            } else {
                if value.len() < 2
                    || !value.starts_with('"')
                    || !value.ends_with('"')
                    || value[1..value.len() - 1].contains(['"', '\\'])
                {
                    return Err(
                        format!("{key}: expected a plain quoted string without escapes").into(),
                    );
                }
                value[1..value.len() - 1].to_owned()
            };
            if values.insert(key.to_owned(), value).is_some() {
                return Err(format!("duplicate manifest key: {key}").into());
            }
        }
        let p = Self { root, values };
        if p.get("format")? != "1" || p.get("platform")? != VERSION {
            return Err("unsupported manifest format or platform version".into());
        }
        for k in ["name", "builder"] {
            if !valid_name(p.get(k)?) {
                return Err(format!("invalid {k}").into());
            }
        }
        for b in p.guest_binaries()? {
            if !valid_name(b) {
                return Err("invalid binaries list".into());
            }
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
        Ok(p)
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
fn create(args: &[String]) -> Result<()> {
    let mut positional = Vec::new();
    let mut template = "minimal";
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--template" {
            template = args
                .get(i + 1)
                .ok_or("--template requires minimal, router or firewall")?;
            i += 2;
        } else {
            positional.push(args[i].clone());
            i += 1;
        }
    }
    if !["minimal", "router", "firewall"].contains(&template) {
        return Err("unknown template".into());
    }
    let args = &positional;
    if args.is_empty() || args.len() > 2 || !valid_name(&args[0]) {
        return Err(
            "usage: appliance new NAME [DIRECTORY] [--template minimal|router|firewall]".into(),
        );
    }
    let name = &args[0];
    let destination = env::current_dir()?.join(args.get(1).unwrap_or(name));
    if destination.exists() || destination.symlink_metadata().is_ok() {
        return Err("destination already exists".into());
    }
    let os = backend()?;
    // Resolve before making the destination; never write into an existing project.
    let template_dir = os.join("examples/user-appliance");
    let spec = fs::read_to_string(template_dir.join("src/bin/build-spec.rs"))?
        .replace("hello-appliance", name);
    let hello = fs::read_to_string(template_dir.join("src/bin/appliance-hello.rs"))?;
    fs::create_dir_all(destination.parent().ok_or("invalid destination")?)?;
    fs::create_dir(&destination)?;
    fs::create_dir_all(destination.join("src/bin"))?;
    fs::create_dir_all(destination.join("assets"))?;
    fs::write(
        destination.join("Cargo.toml"),
        format!(
            "[package]\nname = {}\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.88\"\n\n[workspace]\n\n[dependencies]\nappliance-sdk = {{ path = {} }}\n\n[profile.release]\npanic = \"abort\"\nstrip = true\nlto = true\ncodegen-units = 1\n",
            quote(name),
            quote(".appliance/sdk")
        ),
    )?;
    let pin = cache::pin(&os);
    let backend_reference = if pin.is_some() {
        format!("cache:{VERSION}")
    } else {
        os.to_str().ok_or("non UTF-8 backend")?.to_owned()
    };
    let manifest = format!(
        "format = 1\nname = {}\nplatform = {}\nbackend = {}\nbuilder = \"build-spec\"\nbinaries = \"appliance-hello\"\ntarget = \"x86_64-unknown-linux-musl\"\nkernel = \"auto\"\nprofile = \"minimal\"\nmemory = \"256\"\ncpus = \"2\"\nadapters = \"1\"\n",
        quote(name),
        quote(VERSION),
        quote(&backend_reference)
    );
    let manifest = if let Some(hash) = pin {
        format!("{manifest}backend-sha256 = \"{hash}\"\n")
    } else {
        manifest
    };
    sdk_bridge(&destination, &os)?;
    fs::write(destination.join("appliance.toml"), &manifest)?;
    let profile = match template {
        "router" => "network",
        "firewall" => "firewall",
        _ => "minimal",
    };
    let spec = if template != "minimal" {
        spec.replace(".interface(NetworkInterface::dhcp_default(\"eth0\"))", ".interface(NetworkInterface::dhcp_default(\"eth0\"))\n        .interface(NetworkInterface::static_ipv4(\"eth1\", \"192.168.20.1/24\")?)")
    } else {
        spec
    };
    let manifest = manifest.replace("profile = \"minimal\"", &format!("profile = \"{profile}\""));
    let manifest = if template != "minimal" {
        manifest.replace("adapters = \"1\"", "adapters = \"2\"")
    } else {
        manifest
    };
    fs::write(destination.join("appliance.toml"), manifest)?;
    fs::write(destination.join("src/bin/build-spec.rs"), spec)?;
    fs::write(destination.join("src/bin/appliance-hello.rs"), hello)?;
    fs::write(
        destination.join("assets/banner.txt"),
        format!("Welcome to {name}!\n"),
    )?;
    fs::write(destination.join(".gitignore"), "/target/\n/.appliance/\n")?;
    fs::write(
        destination.join("README.md"),
        format!(
            "# {name}\n\nRun `appliance doctor`, `appliance build`, then `appliance run`.\nEdit src/bin/build-spec.rs to describe the OS and assets/ for files.\nAdd guest binaries to the comma-separated binaries setting in appliance.toml.\nThe platform version is described in appliance.toml. Run appliance prepare after cloning to restore the generated SDK link.\n"
        ),
    )?;
    println!(
        "Created {}\ncd {}\nappliance doctor\nappliance build\nappliance run",
        name,
        destination.display()
    );
    Ok(())
}
fn cargo(p: &Project, bin: &str, guest: bool) -> Result<()> {
    let mut c = Command::new("cargo");
    c.current_dir(&p.root)
        .args(["build", "--release", "--manifest-path"])
        .arg(p.root.join("Cargo.toml"))
        .arg("--target-dir")
        .arg(p.root.join("target"))
        .args(["--bin", bin]);
    if guest {
        c.args(["--target", p.get("target")?]);
    }
    run(&mut c)
}
fn image_tools_shell(p: &Project, rebuild_kernel: bool) -> Result<bool> {
    let mut missing = Vec::new();
    for tool in ["cargo", "python3", "grub-mkrescue", "xorriso", "sha256sum"] {
        if !Command::new("sh")
            .args(["-c", "command -v \"$1\" >/dev/null", "tools", tool])
            .status()?
            .success()
        {
            missing.push(tool);
        }
    }
    if missing.is_empty() {
        return Ok(false);
    }
    if env::var_os("APPLIANCE_IMAGE_SHELL").is_some() {
        return Err(format!("image tools still missing: {}", missing.join(", ")).into());
    }
    if !Command::new("sh")
        .args(["-c", "command -v nix-shell >/dev/null"])
        .status()?
        .success()
    {
        return Err(format!(
            "install image tools: {} (or provide Nix)",
            missing.join(", ")
        )
        .into());
    }
    let exe = env::current_exe()?;
    let quoted = format!(
        "'{}'",
        exe.to_str()
            .ok_or("non UTF-8 CLI path")?
            .replace('\'', "'\\''")
    );
    let command = format!(
        "exec {quoted} build{}",
        if rebuild_kernel {
            " --rebuild-kernel"
        } else {
            ""
        }
    );
    println!("Preparing image tools with Nix: {}", missing.join(", "));
    run(Command::new("nix-shell")
        .current_dir(&p.root)
        .env("APPLIANCE_IMAGE_SHELL", "1")
        .args(["-p", "grub2", "xorriso", "python3", "--run", &command]))?;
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

fn build(p: &Project, rebuild_kernel: bool) -> Result<()> {
    let os = prepare(p)?;
    if image_tools_shell(p, rebuild_kernel)? {
        return Ok(());
    }
    let out = p.output();
    fs::create_dir_all(&out)?;
    // Exclusive create prevents two builders from mutating the same rootfs.
    let lock = out.join("build.lock");
    let _guard = Lock::acquire(&lock)?;
    project_target::prepare(&p.root)?;
    if let Ok(targets) = Command::new("rustup")
        .args(["target", "list", "--installed"])
        .output()
        && targets.status.success()
        && !p.guest_binaries()?.is_empty()
        && !String::from_utf8_lossy(&targets.stdout)
            .lines()
            .any(|line| line == p.get("target").unwrap_or(""))
    {
        run(Command::new("rustup").args(["target", "add", p.get("target")?]))?;
    }
    cargo(p, p.get("builder")?, false)?;
    for bin in p.guest_binaries()? {
        cargo(p, bin, true)?;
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
            println!(
                "Using verified compatible cached kernel {}",
                kernel.display()
            );
        }
    }
    if !kernel.is_file() {
        return Err(format!("kernel not found: {}", kernel.display()).into());
    }
    let hook = p.root.join("target/release").join(p.get("builder")?);
    run(Command::new(os.join("scripts/build/build-initramfs.sh"))
        .env("APPLIANCE_OUTPUT_DIR", &out)
        .env("APPLIANCE_ROOTFS_HOOK", hook))?;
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
    let image = out.join("image.iso");
    let pending = out.join("image.pending.iso");
    run(Command::new("grub-mkrescue")
        .env("SOURCE_DATE_EPOCH", "315532800")
        .arg("-o")
        .arg(&pending)
        .arg(&iso))?;
    fs::rename(pending, &image)?;
    run(Command::new("sha256sum")
        .arg(&image)
        .stdout(Stdio::from(fs::File::create(out.join("image.sha256"))?)))?;
    fs::copy(
        p.root.join("appliance.toml"),
        out.join("build-manifest.toml"),
    )?;
    let mut provenance = format!(
        "platform={VERSION}\nkernel_sha256={}\ninitramfs_sha256={}\nimage_sha256={}\n",
        digest(&kernel)?,
        digest(&out.join("initramfs.cpio.gz"))?,
        digest(&image)?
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
    for bin in p.guest_binaries()? {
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
    println!(
        "Built {} ({} bytes)",
        image.display(),
        fs::metadata(&image)?.len()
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
fn vm(p: &Project, action: &str, recreate: bool) -> Result<()> {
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
            return run(Command::new("VBoxManage").args(["startvm", name, "--type", "gui"]));
        }
        c.args(["--name", name]);
    }
    run(&mut c)
}
fn qemu(p: &Project) -> Result<()> {
    let out = p.output();
    let image = out.join("image.iso");
    if !image.is_file() {
        return Err("run appliance build first".into());
    }
    // Extract the selected ISO's boot files so headless QEMU can select its
    // serial console without changing the universal VirtualBox ISO entry.
    let boot = out.join("qemu-boot");
    let checksum = digest(&image)?;
    if fs::read_to_string(boot.join("source.sha256"))
        .ok()
        .as_deref()
        != Some(&checksum)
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
        fs::write(boot.join("source.sha256"), checksum)?;
    }
    let disk = out.join("qemu-data.raw");
    if !disk.exists() {
        let pending = out.join("qemu-data.pending.raw");
        let file = fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&pending)?;
        file.set_len(1024 * 1024 * 1024)?;
        drop(file);
        run(Command::new("mke2fs")
            .args(["-q", "-t", "ext4", "-F"])
            .arg(&pending))?;
        fs::rename(pending, &disk)?;
    }
    let mut command =
        Command::new(env::var_os("QEMU").unwrap_or_else(|| "qemu-system-x86_64".into()));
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
            "console=ttyS0,115200 tsc=nowatchdog rdinit=/init loglevel=5",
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
    println!("Exported platform {VERSION} to {}", destination.display());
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
    for file in [
        "LICENSE",
        "THIRD_PARTY.md",
        "README.md",
        "rust-toolchain.toml",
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
fn doctor(args: &[String]) -> Result<()> {
    if args.iter().any(|a| a != "--build" && a != "--run") {
        return Err("usage: appliance doctor [--build|--run]".into());
    }
    let build = args.is_empty() || args.iter().any(|a| a == "--build");
    let runtime = args.is_empty() || args.iter().any(|a| a == "--run");
    let p = Project::load()?;
    let os = p.backend()?;
    println!("Project: {}\nBackend: {}", p.root.display(), os.display());
    let nix = has_tool("nix-shell");
    let mut missing = Vec::new();
    for tool in ["cargo", "python3", "sha256sum"] {
        let ok = has_tool(tool);
        println!("{} {tool}", if ok { "OK" } else { "MISSING" });
        if !ok {
            missing.push(tool);
        }
    }
    if build {
        for tool in ["grub-mkrescue", "xorriso"] {
            if has_tool(tool) {
                println!("OK {tool}");
            } else if nix {
                println!("NIX {tool} (provided automatically during build)");
            } else {
                println!("MISSING {tool}");
                missing.push(tool);
            }
        }
        if let Ok(targets) = Command::new("rustup")
            .args(["target", "list", "--installed"])
            .output()
        {
            if String::from_utf8_lossy(&targets.stdout)
                .lines()
                .any(|t| t == p.get("target").unwrap_or(""))
            {
                println!("OK Rust guest target");
            } else {
                println!("AUTO Rust guest target (rustup installs it during build)");
            }
        } else {
            println!(
                "INFO rustup unavailable; provide the guest target using your Rust installation"
            );
        }
    }
    if runtime {
        let vbox = has_tool("VBoxManage");
        let qemu = env::var_os("QEMU").is_some() || has_tool("qemu-system-x86_64");
        if vbox {
            println!("OK VirtualBox provider");
        }
        if qemu {
            println!("OK QEMU provider");
        }
        if !vbox && !qemu {
            println!("INFO no local VM provider (install VirtualBox or QEMU to run images)");
            if !build {
                missing.push("VirtualBox or QEMU");
            }
        }
        if has_tool("mke2fs") {
            println!("OK mke2fs");
        } else if nix {
            println!("NIX mke2fs (provided when creating a VirtualBox data disk)");
        } else if vbox || qemu {
            missing.push("mke2fs");
        }
    }
    if !missing.is_empty() {
        return Err(format!("missing dependencies: {}", missing.join(", ")).into());
    }
    println!(
        "Ready{}",
        if build && nix {
            " (image tools may use Nix)"
        } else {
            ""
        }
    );
    Ok(())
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
        println!("VM '{name}' is already off");
        return Ok(());
    }
    if state == "saved" {
        if !force {
            println!("VM '{name}' is saved and not running; --force discards the saved state");
            return Ok(());
        }
        run(Command::new("VBoxManage").args(["discardstate", name]))?;
        println!("Discarded saved state of '{name}'");
        return Ok(());
    }
    if !["running", "paused"].contains(&state.as_str()) {
        return Err(format!("cannot stop VM in state {state}").into());
    }
    if !force {
        if state == "paused" {
            run(Command::new("VBoxManage").args(["controlvm", name, "resume"]))?;
        }
        println!("Requesting ACPI shutdown of '{name}'...");
        run(Command::new("VBoxManage").args(["controlvm", name, "acpipowerbutton"]))?;
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(timeout);
        loop {
            if ["poweroff", "aborted"].contains(&vm_state(p)?.as_str()) {
                println!("Stopped '{name}'");
                return Ok(());
            }
            if std::time::Instant::now() >= deadline {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
        println!("Guest did not shut down in {timeout}s; forcing power-off.");
    }
    ensure_owned_vm(p)?;
    run(Command::new("VBoxManage").args(["controlvm", name, "poweroff"]))?;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        if ["poweroff", "aborted"].contains(&vm_state(p)?.as_str()) {
            println!("Stopped '{name}' (data disk kept)");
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
        eprintln!("appliance: {e}");
        std::process::exit(1);
    }
}
fn dispatch() -> Result<()> {
    let args: Vec<String> = env::args().skip(1).collect();
    match args.first().map(String::as_str).unwrap_or("help") {
        "new" => create(&args[1..]),
        "backend" => match args.get(1).map(String::as_str) {
            Some("export") if args.len()==3=>export_backend(&args[2]),
            Some("pack") if args.len()==3=>cache::pack(&backend()?,&env::current_dir()?.join(&args[2])),
            Some("install") if args.len()==3 || (args.len()==5 && args[3]=="--sha256")=>{let path=cache::install(&args[2],args.get(4).map(String::as_str))?;println!("Backend: {}",path.display());Ok(())},
            Some("list") if args.len()==2=>cache::list(),
            _=>Err("usage: appliance backend install PATH|VERSION [--sha256 HASH] | pack FILE.tar.gz | export DIRECTORY | list".into()),
        },
        "export" => export::export(&args[1..]),
        "doctor" => doctor(&args[1..]),
        "prepare" => {let p=Project::load()?;let root=prepare(&p)?;println!("Prepared SDK from {}",root.display());Ok(())},
        "build" => {
            if args[1..].iter().any(|a| a != "--rebuild-kernel") {
                return Err("usage: appliance build [--rebuild-kernel]".into());
            }
            build(
                &Project::load()?,
                args.iter().any(|a| a == "--rebuild-kernel"),
            )
        }
        "run" => {
            let mut provider = "virtualbox";
            let mut recreate = false;
            let mut i = 1;
            while i < args.len() {
                match args[i].as_str() {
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
            match provider {
                "virtualbox" => vm(&p, "create", recreate),
                "qemu" => qemu(&p),
                _ => Err("unknown VM provider".into()),
            }
        }
        "remove" => vm(&Project::load()?, "remove", false),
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
            println!(
                "appliance new NAME [DIRECTORY] [--template minimal|router|firewall]\nappliance doctor [--build|--run]\nappliance prepare\nappliance build [--rebuild-kernel]\nappliance export FILE.iso|FILE.ova\nappliance run [--provider virtualbox|qemu] [--recreate]\nappliance stop [--force] [--timeout SECONDS]\nappliance remove\nappliance release NAME [--sign-key FILE]\nappliance activate NAME [--verify-key FILE]\n\nappliance backend export DIRECTORY\nappliance backend pack FILE.tar.gz\nappliance backend install PATH|VERSION [--sha256 HASH]\nappliance backend list\n\nLocal backend: APPLIANCE_BACKEND=/path/to/appliance-rs\nInstall: cargo install appliance-cli --locked\nGitHub: cargo install --git https://github.com/NameOfShadow/appliance-rs.git --tag v{VERSION} --locked appliance-cli"
            );
            Ok(())
        }
        other => Err(format!("unknown command: {other}").into()),
    }
}
