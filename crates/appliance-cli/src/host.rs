use super::{Project, Result, VERSION, has_tool, ui};
use std::{env, fs, path::Path, process::Command};

#[derive(Default, PartialEq, Debug, Clone, Copy)]
pub enum Format {
    #[default]
    Iso,
    Ova,
    Both,
}
impl Format {
    pub fn name(self) -> &'static str {
        match self {
            Self::Iso => "iso",
            Self::Ova => "ova",
            Self::Both => "both",
        }
    }
}
#[derive(Default)]
pub struct Options {
    pub format: Format,
    pub rebuild: bool,
    build: bool,
    runtime: bool,
    provider: Option<String>,
}
impl Options {
    pub fn parse(args: &[String], doctor: bool) -> Result<Self> {
        let mut o = Self::default();
        let mut it = args.iter();
        let mut selected = false;
        while let Some(a) = it.next() {
            match a.as_str() {
                "--format" if !selected => {
                    o.format = match it.next().map(String::as_str) {
                        Some("iso") => Format::Iso,
                        Some("ova") => Format::Ova,
                        Some("both") => Format::Both,
                        _ => return Err("--format requires iso, ova or both".into()),
                    };
                    selected = true;
                    o.build = true;
                }
                "--rebuild-kernel" if !doctor => o.rebuild = true,
                "--build" if doctor => o.build = true,
                "--run" if doctor => o.runtime = true,
                "--provider" if doctor && o.provider.is_none() => {
                    let Some(provider) = it
                        .next()
                        .filter(|v| matches!(v.as_str(), "virtualbox" | "qemu"))
                    else {
                        return Err("--provider requires virtualbox or qemu".into());
                    };
                    o.provider = Some(provider.clone());
                    o.runtime = true;
                }
                _ => {
                    return Err(
                        format!("invalid or duplicate option {a}. See appliance --help").into(),
                    );
                }
            }
        }
        if args.is_empty() && doctor {
            o.build = true;
            o.runtime = true;
        }
        Ok(o)
    }
}
#[derive(Debug, PartialEq)]
enum Family {
    Apt,
    Fedora,
    Arch,
    Nixos,
    Other,
}
struct Host {
    label: String,
    family: Family,
}
impl Host {
    fn parse(text: &str) -> Self {
        let get = |key: &str| {
            text.lines()
                .find_map(|l| l.strip_prefix(key))
                .unwrap_or("")
                .trim()
                .trim_matches(['"', '\''])
        };
        let id = get("ID=");
        let family = std::iter::once(id)
            .chain(get("ID_LIKE=").split_whitespace())
            .find_map(|s| match s {
                "ubuntu" | "debian" => Some(Family::Apt),
                "fedora" => Some(Family::Fedora),
                "arch" => Some(Family::Arch),
                "nixos" => Some(Family::Nixos),
                _ => None,
            })
            .unwrap_or(Family::Other);
        let pretty = get("PRETTY_NAME=");
        let label = if !pretty.is_empty() {
            pretty
        } else if !id.is_empty() {
            id
        } else {
            "Linux"
        };
        Self {
            label: label.replace(|c: char| c.is_control(), ""),
            family,
        }
    }
    fn detect() -> Self {
        Self::parse(
            &fs::read_to_string("/etc/os-release")
                .or_else(|_| fs::read_to_string("/usr/lib/os-release"))
                .unwrap_or_default(),
        )
    }
    fn nix(&self) -> bool {
        let allowed = match env::var("APPLIANCE_USE_NIX") {
            Ok(v) => v == "1",
            Err(_) => self.family == Family::Nixos,
        };
        allowed && env::var_os("APPLIANCE_IMAGE_SHELL").is_none() && has_tool("nix-shell")
    }
    fn hint(&self) -> &'static str {
        match self.family {
            Family::Apt => {
                "apt-get install build-essential python3 curl ca-certificates grub-common grub-pc-bin xorriso mtools e2fsprogs"
            }
            Family::Fedora => {
                "dnf install gcc glibc-devel python3 curl grub2-tools-extra grub2-pc-modules xorriso mtools e2fsprogs"
            }
            Family::Arch => {
                "pacman -S --needed base-devel python curl grub libisoburn mtools e2fsprogs"
            }
            Family::Nixos => "nix-shell -p gcc python3 curl grub2 xorriso mtools e2fsprogs",
            Family::Other => {
                "Install a C linker, Python 3.11+, GRUB BIOS tools, xorriso, mtools and e2fsprogs using your package manager."
            }
        }
    }
}
pub fn grub() -> Option<&'static str> {
    ["grub-mkrescue", "grub2-mkrescue"]
        .into_iter()
        .find(|s| has_tool(s))
}
pub fn mke2fs() -> Option<&'static str> {
    ["mke2fs", "/usr/sbin/mke2fs", "/sbin/mke2fs"]
        .into_iter()
        .find(|tool| has_tool(tool))
}
pub fn target_ready(target: &str) -> bool {
    Command::new("rustc")
        .args(["--print", "target-libdir", "--target", target])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .is_some_and(|o| {
            fs::read_dir(String::from_utf8_lossy(&o.stdout).trim()).is_ok_and(|mut files| {
                files.any(|f| {
                    f.is_ok_and(|f| f.file_name().to_string_lossy().starts_with("libstd-"))
                })
            })
        })
}
struct Checks {
    host: Host,
    verbose: bool,
    missing: Vec<String>,
    fallback: Vec<&'static str>,
}
impl Checks {
    fn new(verbose: bool) -> Self {
        Self {
            host: Host::detect(),
            verbose,
            missing: vec![],
            fallback: vec![],
        }
    }
    fn group(&self, name: &str) {
        if self.verbose {
            ui::section(name)
        }
    }
    fn mark(&self, kind: &str, label: &str) {
        if self.verbose {
            ui::line(kind, label)
        }
    }
    fn check(&mut self, ok: bool, label: &str) {
        self.mark(if ok { "OK" } else { "MISSING" }, label);
        if !ok {
            self.missing.push(label.to_owned());
        }
    }
    fn finish(self) -> Result<Vec<&'static str>> {
        if !self.missing.is_empty() {
            let mut hint = String::new();
            let missing = |part: &str| self.missing.iter().any(|s| s.contains(part));
            if self.missing.iter().any(|t| {
                matches!(
                    t.as_str(),
                    "cc" | "bash"
                        | "sha256sum"
                        | "python3 >= 3.11"
                        | "grub-mkrescue"
                        | "xorriso"
                        | "mcopy"
                        | "mformat"
                        | "mke2fs (e2fsprogs)"
                )
            }) {
                hint.push_str(&format!("\n  Host packages: {}", self.host.hint()));
            }
            if missing("rust") || missing("cargo") {
                hint.push_str("\n  Rust: install Rust 1.88+ with rustup and run rustup target add x86_64-unknown-linux-musl");
            }
            if missing("VBoxManage") {
                hint.push_str("\n  VirtualBox: install VirtualBox and add VBoxManage to PATH.");
            }
            if missing("QEMU") {
                hint.push_str(if self.host.family == Family::Apt {
                    "\n  QEMU: apt-get install qemu-system-x86"
                } else {
                    "\n  QEMU: install qemu-system-x86_64 or set QEMU to its path."
                });
            }
            return Err(format!("missing dependencies: {}{hint}", self.missing.join(", ")).into());
        }
        Ok(self.fallback)
    }
    fn compiler(&mut self, tool: &str) {
        let version = Command::new(tool)
            .arg("--version")
            .output()
            .ok()
            .filter(|o| o.status.success())
            .and_then(|o| {
                String::from_utf8_lossy(&o.stdout)
                    .split_whitespace()
                    .nth(1)
                    .map(str::to_owned)
            });
        let supported = version
            .as_deref()
            .and_then(|v| {
                let mut parts = v.split('.');
                Some(
                    (
                        parts.next()?.parse::<u32>().ok()?,
                        parts.next()?.parse::<u32>().ok()?,
                    ) >= (1, 88),
                )
            })
            .unwrap_or(false);
        let label = if supported {
            format!("{tool} {}", version.unwrap())
        } else {
            format!("{tool} >= 1.88")
        };
        self.check(supported, &label);
    }
    fn build(&mut self, target: &str, ova: bool) {
        self.group("Toolchain");
        self.compiler("cargo");
        self.compiler("rustc");
        for t in ["cc", "bash", "sha256sum"] {
            self.check(has_tool(t), t);
        }
        self.check(
            Command::new("python3")
                .args(["-c", "import sys;sys.exit(sys.version_info < (3,11))"])
                .output()
                .is_ok_and(|s| s.status.success()),
            "python3 >= 3.11",
        );
        if target_ready(target) {
            self.mark("OK", target)
        } else if has_tool("rustup") {
            self.mark(
                "WARN",
                "Build will request x86_64-unknown-linux-musl from rustup",
            )
        } else {
            self.check(false, &format!("rustc target {target}"))
        }
        self.group("Image tools");
        for t in [
            grub().unwrap_or("grub-mkrescue"),
            "xorriso",
            "mcopy",
            "mformat",
        ] {
            if !has_tool(t) && self.host.nix() {
                self.mark("WARN", &format!("{t} (Nix fallback)"));
                self.fallback.push(t);
            } else {
                self.check(has_tool(t), t);
            }
        }
        if ova {
            self.ova()
        }
    }
    fn ova(&mut self) {
        self.group("OVA export");
        self.check(has_tool("tar"), "tar");
        self.check(has_tool("VBoxManage"), "VBoxManage");
        self.disk(true);
    }
    fn disk(&mut self, vbox: bool) {
        let available = mke2fs().is_some();
        if vbox && !available && self.host.nix() {
            self.mark("WARN", "mke2fs (Nix fallback)")
        } else {
            self.check(available, "mke2fs (e2fsprogs)");
        }
    }
}
pub fn preflight(target: &str, ova: bool) -> Result<Vec<&'static str>> {
    let mut c = Checks::new(false);
    c.build(target, ova);
    c.finish()
}
pub fn ova() -> Result<()> {
    let mut c = Checks::new(false);
    c.ova();
    c.finish()?;
    Ok(())
}
pub fn verify_iso(path: &Path) -> Result<()> {
    let r = Command::new("xorriso")
        .env("LC_ALL", "C")
        .arg("-indev")
        .arg(path)
        .args(["-report_el_torito", "plain"])
        .output()?;
    if !r.status.success()
        || !String::from_utf8_lossy(&r.stdout).lines().any(|l| {
            l.starts_with("El Torito boot img") && l.split_whitespace().any(|s| s == "BIOS")
        })
    {
        return Err(format!(
            "ISO has no verified BIOS boot entry. Install GRUB i386-pc modules. Host packages: {}",
            Host::detect().hint()
        )
        .into());
    }
    Ok(())
}
pub fn doctor(args: &[String]) -> Result<()> {
    let o = Options::parse(args, true)?;
    let mut c = Checks::new(true);
    c.group("Host");
    c.check(
        cfg!(all(target_os = "linux", target_arch = "x86_64")),
        &format!("{} / {}", c.host.label, env::consts::ARCH),
    );
    if o.build {
        c.build("x86_64-unknown-linux-musl", o.format != Format::Iso);
    }
    c.group("Backend");
    if has_tool("curl") {
        c.mark("OK", "curl (downloads)")
    } else {
        c.mark("WARN", "curl unavailable for HTTPS downloads");
    }
    if env::current_dir()?
        .ancestors()
        .any(|p| p.join("appliance.toml").is_file())
    {
        let p = Project::load()?;
        match p.backend() {
            Ok(path) => {
                c.mark("OK", &format!("{VERSION} at {}", path.display()));
                if o.build {
                    c.group("Guest commands");
                    match super::commands::Selection::load(&p, &path) {
                        Ok(selection) => c.mark("OK", &selection.summary()),
                        Err(e)
                            if !path.join("dist/busybox-minimal").exists()
                                && path.join("build/busybox-1.37.0").is_dir() =>
                        {
                            c.mark("WARN", &e.to_string())
                        }
                        Err(e) => c.check(false, &e.to_string()),
                    }
                }
            }
            Err(e) => c.check(false, &format!("project backend: {e}")),
        }
    } else {
        c.mark(
            "WARN",
            "No project selected. Run appliance new my-app or enter a project.",
        );
    }
    if o.runtime {
        c.group("VM provider");
        let vbox = has_tool("VBoxManage");
        let qemu =
            env::var("QEMU").map_or_else(|_| has_tool("qemu-system-x86_64"), |v| has_tool(&v));
        match o.provider.as_deref() {
            Some("virtualbox") => {
                c.check(vbox, "VBoxManage");
                c.disk(true);
            }
            Some("qemu") => {
                c.check(qemu, "QEMU (qemu-system-x86_64)");
                c.check(has_tool("xorriso"), "xorriso");
                c.disk(false);
            }
            _ if vbox => {
                c.mark("OK", "VirtualBox (default)");
                c.disk(true);
                if qemu {
                    c.mark("OK", "QEMU detected. Check with --provider qemu");
                }
            }
            _ if qemu => {
                c.mark("OK", "QEMU (use --provider qemu)");
                c.check(has_tool("xorriso"), "xorriso");
                c.disk(false);
            }
            _ if args.is_empty() => c.mark(
                "WARN",
                "No local VM provider. Install VirtualBox or QEMU to run images.",
            ),
            _ => c.check(false, "VBoxManage or QEMU"),
        }
    }
    let fallback = c.finish()?;
    ui::section("Summary");
    if fallback.is_empty() {
        ui::line("OK", "Requested checks passed")
    } else {
        ui::line("WARN", "Build needs the Nix fallback")
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn os_release() {
        for (s, f) in [
            ("ID=debian", Family::Apt),
            ("ID=ubuntu", Family::Apt),
            ("ID=arch", Family::Arch),
            ("ID=nixos", Family::Nixos),
            ("ID=fedora", Family::Fedora),
            ("ID=custom\nID_LIKE=\"ubuntu debian\"", Family::Apt),
            ("", Family::Other),
        ] {
            assert_eq!(Host::parse(s).family, f);
        }
    }
    #[test]
    fn formats() {
        for f in ["iso", "ova", "both"] {
            let o = Options::parse(
                &["--format".into(), f.into(), "--rebuild-kernel".into()],
                false,
            )
            .unwrap();
            assert_eq!(o.format.name(), f);
            assert!(o.rebuild);
        }
        assert_eq!(Options::parse(&[], false).unwrap().format, Format::Iso);
        for a in [
            vec!["--format"],
            vec!["--format", "bad"],
            vec!["--format", "iso", "--format", "ova"],
            vec!["--provider", "qemu"],
        ] {
            assert!(
                Options::parse(&a.into_iter().map(String::from).collect::<Vec<_>>(), false)
                    .is_err()
            );
        }
    }
}
