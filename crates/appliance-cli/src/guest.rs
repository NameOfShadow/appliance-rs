//! Verify guest entry points without invoking the program or its dynamic loader.
use super::Result;
use std::{
    collections::BTreeSet,
    fs,
    os::unix::fs::PermissionsExt,
    path::{Component, Path, PathBuf},
    process::Command,
};

fn file(root: &Path, name: &str) -> Result<PathBuf> {
    let relative = Path::new(name).strip_prefix("/")?;
    if relative
        .components()
        .any(|c| !matches!(c, Component::Normal(_)))
    {
        return Err(format!("invalid guest path {name}").into());
    }
    // Interpret absolute symlink targets inside the guest filesystem.
    let mut pending = std::collections::VecDeque::from_iter(
        relative.components().map(|c| c.as_os_str().to_owned()),
    );
    let mut resolved = PathBuf::new();
    let mut hops = 0;
    while let Some(part) = pending.pop_front() {
        if part == "." {
            continue;
        }
        if part == ".." {
            if !resolved.pop() {
                return Err("guest symlink escapes rootfs".into());
            }
            continue;
        }
        let path = root.join(&resolved).join(&part);
        if fs::symlink_metadata(&path)?.file_type().is_symlink() {
            hops += 1;
            if hops > 40 {
                return Err("too many guest symlinks".into());
            }
            let target = fs::read_link(&path)?;
            if target.is_absolute() {
                resolved.clear();
            }
            for c in target.components().rev() {
                match c {
                    Component::RootDir => (),
                    Component::Normal(v) => pending.push_front(v.to_owned()),
                    Component::ParentDir => pending.push_front("..".into()),
                    Component::CurDir => (),
                    _ => return Err("invalid guest symlink".into()),
                }
            }
        } else {
            resolved.push(part);
        }
    }
    let path = root.join(resolved);
    if !path.is_file() {
        return Err(format!("missing guest file {name}").into());
    }
    Ok(path)
}
pub fn executable(root: &Path, name: &str) -> Result<PathBuf> {
    let path = file(root, name)?;
    if path.metadata()?.permissions().mode() & 0o111 == 0 {
        return Err(format!("guest program is not executable: {name}").into());
    }
    Ok(path)
}

struct Graph<'a> {
    root: &'a Path,
    checked: BTreeSet<PathBuf>,
}
impl Graph<'_> {
    fn program(&mut self, name: &str, depth: usize) -> Result<()> {
        if depth > 4 {
            return Err(format!("too many script interpreters for {name}").into());
        }
        let path = executable(self.root, name)?;
        if self.checked.contains(&path) {
            return Ok(());
        }
        let data = fs::read(&path)?;
        if let Some(script) = data.strip_prefix(b"#!") {
            let first =
                std::str::from_utf8(script.split(|&b| b == b'\n').next().unwrap_or_default())?;
            let mut fields = first.split_whitespace();
            let interpreter = fields.next().ok_or("empty guest shebang")?;
            self.program(interpreter, depth + 1)?;
            if interpreter.ends_with("/env") {
                let command = fields.next().ok_or("missing env command")?;
                let candidate = ["/usr/bin", "/bin", "/usr/sbin", "/sbin"]
                    .map(|dir| format!("{dir}/{command}"))
                    .into_iter()
                    .find(|s| executable(self.root, s).is_ok())
                    .ok_or_else(|| format!("unresolved env interpreter for {name}: {command}"))?;
                self.program(&candidate, depth + 1)?;
            }
            self.checked.insert(path);
            return Ok(());
        }
        self.elf(&path, &data, false)
    }

    fn elf(&mut self, path: &Path, data: &[u8], library: bool) -> Result<()> {
        if !self.checked.insert(path.to_owned()) {
            return Ok(());
        }
        if data.len() < 64
            || !data.starts_with(b"\x7fELF\x02\x01")
            || !matches!(data[16..18], [2 | 3, 0])
            || data[18..20] != [62, 0]
        {
            return Err(format!(
                "expected a Linux x86_64 executable or script: {}",
                path.display()
            )
            .into());
        }
        let offset = u64::from_le_bytes(data[32..40].try_into()?) as usize;
        let size = u16::from_le_bytes(data[54..56].try_into()?) as usize;
        let count = u16::from_le_bytes(data[56..58].try_into()?) as usize;
        if size < 56 || count == 0 {
            return Err("invalid ELF program header".into());
        }
        let headers = data
            .get(offset..)
            .and_then(|d| d.get(..size * count))
            .ok_or("truncated ELF headers")?;
        let mut dynamic = false;
        let mut interpreter = false;
        for header in headers.chunks_exact(size) {
            match u32::from_le_bytes(header[..4].try_into()?) {
                2 => dynamic = true,
                3 => {
                    let start = u64::from_le_bytes(header[8..16].try_into()?) as usize;
                    let length = u64::from_le_bytes(header[32..40].try_into()?) as usize;
                    let raw = data
                        .get(start..)
                        .and_then(|d| d.get(..length))
                        .and_then(|d| d.strip_suffix(&[0]))
                        .ok_or("invalid ELF interpreter")?;
                    let loader = executable(self.root, std::str::from_utf8(raw)?)?;
                    if !self.checked.contains(&loader) {
                        self.elf(&loader, &fs::read(&loader)?, true)?;
                    }
                    interpreter = true;
                }
                _ => (),
            }
        }
        if dynamic && (interpreter || library) {
            let info = Command::new("readelf")
                .env("LC_ALL", "C")
                .args(["-W", "-d"])
                .arg(path)
                .output()
                .map_err(|e| {
                    format!("install binutils (readelf) to validate dynamic guest binaries: {e}")
                })?;
            if !info.status.success() {
                return Err(format!("cannot inspect {}", path.display()).into());
            }
            let text = String::from_utf8(info.stdout)?;
            let mut dirs = vec![];
            let origin = path
                .parent()
                .unwrap()
                .strip_prefix(self.root)?
                .to_str()
                .ok_or("invalid ELF path")?;
            for line in text
                .lines()
                .filter(|l| l.contains("(RUNPATH)") || l.contains("(RPATH)"))
            {
                for dir in bracket(line)?.split(':') {
                    let dir = dir
                        .replace("${ORIGIN}", &format!("/{origin}"))
                        .replace("$ORIGIN", &format!("/{origin}"));
                    if dir.starts_with('/') {
                        dirs.push(dir);
                    }
                }
            }
            dirs.extend(
                [
                    "/lib",
                    "/usr/lib",
                    "/lib64",
                    "/usr/lib64",
                    "/lib/x86_64-linux-gnu",
                    "/usr/lib/x86_64-linux-gnu",
                ]
                .map(str::to_string),
            );
            for line in text.lines().filter(|l| l.contains("(NEEDED)")) {
                let name = bracket(line)?;
                let dep = if name.starts_with('/') {
                    file(self.root, name)?
                } else {
                    dirs.iter()
                        .find_map(|d| file(self.root, &format!("{d}/{name}")).ok())
                        .ok_or_else(|| {
                            format!(
                                "missing guest library {name} required by {}",
                                path.display()
                            )
                        })?
                };
                if !self.checked.contains(&dep) {
                    self.elf(&dep, &fs::read(&dep)?, true)?;
                }
            }
        }
        Ok(())
    }
}
fn bracket(line: &str) -> Result<&str> {
    Ok(line
        .split_once('[')
        .and_then(|(_, v)| v.strip_suffix(']'))
        .ok_or("invalid readelf dependency record")?)
}

pub fn validate(root: &Path, applets: &BTreeSet<String>) -> Result<()> {
    let root = root.canonicalize()?;
    let mut graph = Graph {
        root: &root,
        checked: BTreeSet::new(),
    };
    for program in [
        "/init",
        "/bin/busybox",
        "/bin/appliance-net",
        "/bin/cttyhack",
        "/bin/sh",
    ] {
        graph.program(program, 0)?;
    }
    for file in ["services.conf", "migrations.conf"] {
        let config = fs::read_to_string(root.join("etc/appliance").join(file))?;
        for line in config
            .lines()
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.starts_with('#'))
        {
            let mut fields = line.split_whitespace();
            let exe = fields
                .nth(2)
                .ok_or_else(|| format!("invalid entry in {file}"))?;
            graph.program(exe, 0).map_err(|e| format!("{file}: {e}"))?;
            if exe == "/bin/busybox"
                && let Some(applet) = fields.next()
                && !applet.starts_with('-')
                && !applets.contains(applet)
            {
                return Err(format!("{file}: BusyBox lacks '{applet}'").into());
            }
        }
    }
    for entry in fs::read_dir(root.join("usr/bin"))? {
        let entry = entry?;
        if entry.metadata()?.is_file() && entry.metadata()?.permissions().mode() & 0o111 != 0 {
            graph.program(
                &format!("/usr/bin/{}", entry.file_name().to_string_lossy()),
                0,
            )?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reject_missing_transitive_libraries_and_invalid_scripts() {
        let dir = std::env::temp_dir().join(format!("appliance-elf-test-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let root = dir.canonicalize().unwrap();
        fs::create_dir(root.join("lib")).unwrap();
        let validate = |name| {
            Graph {
                root: &root,
                checked: BTreeSet::new(),
            }
            .program(name, 0)
        };
        let script = root.join("script");
        fs::write(&script, "#!/script\n").unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(validate("/script").is_err());
        fs::write(&script, "#!/bin/missing\n").unwrap();
        assert!(validate("/script").is_err());
        fs::write(root.join("lib/target"), b"data").unwrap();
        std::os::unix::fs::symlink("/lib/target", root.join("absolute")).unwrap();
        assert_eq!(file(&root, "/absolute").unwrap(), root.join("lib/target"));
        std::os::unix::fs::symlink("../../escape", root.join("lib/escape")).unwrap();
        assert!(file(&root, "/lib/escape").is_err());
        std::os::unix::fs::symlink("/bin/sh", root.join("outside")).unwrap();
        assert!(validate("/outside").is_err());
        let compile = |source: &str, output: &str, args: &[&str]| {
            fs::write(root.join("fixture.c"), source).unwrap();
            assert!(
                Command::new("cc")
                    .current_dir(&root)
                    .args(["-nostdlib", "-fPIC", "fixture.c", "-o", output, "-Llib"])
                    .args(args)
                    .status()
                    .unwrap()
                    .success()
            );
        };
        compile("int leaf(void){return 1;}", "lib/libleaf.so", &["-shared"]);
        compile(
            "extern int leaf(void); int parent(void){return leaf();}",
            "lib/libparent.so",
            &["-shared", "-lleaf"],
        );
        compile(
            "extern int parent(void); int _start(void){return parent();}",
            "app",
            &[
                "-pie",
                "-Wl,--dynamic-linker=/lib/loader",
                "-Wl,-rpath-link,lib",
                "-lparent",
            ],
        );
        assert!(validate("/app").is_err());
        // An inert ELF fixture stands in for the loader. Nothing in the guest executes.
        fs::copy(root.join("lib/libleaf.so"), root.join("lib/loader")).unwrap();
        validate("/app").unwrap();
        fs::remove_file(root.join("lib/libleaf.so")).unwrap();
        assert!(
            validate("/app")
                .unwrap_err()
                .to_string()
                .contains("libleaf.so")
        );
        fs::remove_dir_all(root).unwrap();
    }
}
