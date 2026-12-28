//! Select links in a freshly generated rootfs. BusyBox itself is immutable.
use super::{Project, Result, ui};
use std::{
    collections::BTreeSet,
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

const CORE: &[&str] = &[
    "sh", "setsid", "cttyhack", "ip", "ifconfig", "route", "udhcpc", "sync", "poweroff", "reboot",
    "mount", "umount", "ls", "cat", "echo", "printf",
];

fn names(value: &str) -> Result<BTreeSet<String>> {
    let mut result = BTreeSet::new();
    if !value.is_empty() {
        for name in value.split(',').map(str::trim) {
            if name.is_empty()
                || name.starts_with(['.', '-'])
                || !name
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"_+-.".contains(&c))
            {
                return Err(format!("invalid guest command name {name:?}").into());
            }
            if !result.insert(name.to_owned()) {
                return Err(format!("duplicate guest command {name}").into());
            }
        }
    }
    Ok(result)
}

pub struct Selection {
    profile: String,
    links: BTreeSet<String>,
    available: BTreeSet<String>,
    required: BTreeSet<String>,
}
impl Selection {
    fn select(
        profile: &str,
        extra: &str,
        required: &str,
        available: BTreeSet<String>,
    ) -> Result<Self> {
        let mut links: BTreeSet<String> = CORE.iter().map(|s| s.to_string()).collect();
        let required = names(required)?;
        if available.contains("login") {
            links.insert("login".into());
        }
        match profile {
            "standard" | "minimal" if !extra.is_empty() => {
                return Err("busybox-applets requires command-set = \"custom\"".into());
            }
            "standard" => links.extend(available.iter().cloned()),
            "minimal" => (),
            "custom" => links.extend(names(extra)?),
            _ => return Err("command-set must be minimal, standard or custom".into()),
        }
        if let Some(name) = links.difference(&available).next() {
            return Err(format!(
                "BusyBox lacks '{name}'. Choose an applet from this backend or rebuild BusyBox."
            )
            .into());
        }
        Ok(Self {
            profile: profile.into(),
            links,
            available,
            required,
        })
    }
    pub fn validate_manifest(p: &Project) -> Result<()> {
        let option = |key: &str, default| p.values.get(key).map(String::as_str).unwrap_or(default);
        let extra = option("busybox-applets", "");
        match option("command-set", "standard") {
            "custom" => {
                names(extra)?;
            }
            "minimal" | "standard" if extra.is_empty() => (),
            "minimal" | "standard" => {
                return Err("busybox-applets requires command-set = \"custom\"".into());
            }
            _ => return Err("command-set must be minimal, standard or custom".into()),
        }
        names(option("required-commands", ""))?;
        for name in names(option("busybox-exclude", ""))? {
            if CORE.contains(&name.as_str()) || name == "login" {
                return Err(format!("cannot exclude essential guest applet {name}").into());
            }
        }
        Ok(())
    }

    pub fn load(p: &Project, backend: &Path) -> Result<Self> {
        let path = env::var_os("BUSYBOX")
            .map(PathBuf::from)
            .map(|path| backend.join(path))
            .unwrap_or_else(|| backend.join("dist/busybox-minimal"));
        let output = Command::new(&path).arg("--list").output().map_err(|e| {
            format!(
                "cannot list {}: {e}. Install the matching backend or build BusyBox.",
                path.display()
            )
        })?;
        if !output.status.success() {
            return Err("BusyBox --list failed".into());
        }
        let available = names(
            &String::from_utf8(output.stdout)?
                .lines()
                .collect::<Vec<_>>()
                .join(","),
        )?;
        let option = |key: &str, default| p.values.get(key).map(String::as_str).unwrap_or(default);
        let excluded = names(option("busybox-exclude", ""))?;
        for name in &excluded {
            if available.contains(name) {
                return Err(format!("BusyBox still compiles excluded applet {name}. Supply a rebuilt binary through BUSYBOX. Removing its link is insufficient.").into());
            }
        }
        Self::select(
            option("command-set", "standard"),
            option("busybox-applets", ""),
            option("required-commands", ""),
            available,
        )
    }
    pub fn list(&self) -> String {
        self.links.iter().cloned().collect::<Vec<_>>().join(" ")
    }
    pub fn summary(&self) -> String {
        format!(
            "{} / {} links / {} compiled applets",
            self.profile,
            self.links.len(),
            self.available.len()
        )
    }
    pub fn show(p: &Project) -> Result<()> {
        let selection = Self::load(p, &p.backend()?)?;
        ui::section("Guest commands");
        ui::line("BusyBox", selection.summary());
        ui::line("Linked", selection.list());
        let other = selection
            .available
            .difference(&selection.links)
            .cloned()
            .collect::<Vec<_>>();
        if !other.is_empty() {
            ui::line("Unlinked", other.join(" "));
        }
        if !selection.required.is_empty() {
            ui::line(
                "Required",
                selection.required.into_iter().collect::<Vec<_>>().join(" "),
            );
        }
        Ok(())
    }
    pub fn validate(&self, root: &Path) -> Result<()> {
        for name in &self.available {
            let linked =
                fs::read_link(root.join("bin").join(name)).is_ok_and(|t| t == Path::new("busybox"));
            if linked != self.links.contains(name) {
                return Err(format!("unexpected /bin/{name} link. Check the command set, backend version and builder.").into());
            }
        }
        for name in &self.required {
            if !["bin", "usr/bin"]
                .iter()
                .any(|dir| super::guest::executable(root, &format!("/{dir}/{name}")).is_ok())
            {
                return Err(format!("missing required guest command '{name}'. Include its BusyBox link or install a project command.").into());
            }
        }
        super::guest::validate(root, &self.available)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn profiles_protect_core_and_validate_extras() {
        let mut all: BTreeSet<String> = CORE.iter().map(|s| s.to_string()).collect();
        all.extend(["vi".to_string(), "ping".to_string()]);
        let choose = |profile, extra| Selection::select(profile, extra, "", all.clone());
        assert_eq!(choose("standard", "").unwrap().links, all);
        assert!(!choose("minimal", "").unwrap().links.contains("vi"));
        let custom = choose("custom", "ping").unwrap();
        assert!(
            custom.links.contains("ping")
                && custom.links.contains("sh")
                && !custom.links.contains("vi")
        );
        for v in ["../sh", "-sh", "ping,ping", "not-compiled", "ping,"] {
            assert!(choose("custom", v).is_err());
        }
        assert!(choose("minimal", "vi").is_err());
        assert!(choose("unknown", "").is_err());
        all.remove("cttyhack");
        assert!(Selection::select("standard", "", "", all).is_err());
    }
}
