//! Versioned, content-addressed platform cache. No platform payload in the CLI.
use super::{Result, VERSION, digest, validate_backend};
use std::os::unix::fs::DirBuilderExt;
use std::{
    env, fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
const ARCHIVE_HELPER: &str = include_str!("backend_archive.py");
const MAX_DOWNLOAD: u64 = 64 * 1024 * 1024;

pub fn home() -> Result<PathBuf> {
    if let Some(path) = env::var_os("APPLIANCE_CACHE_DIR") {
        return absolute(PathBuf::from(path));
    }
    if let Some(path) = env::var_os("XDG_CACHE_HOME") {
        return absolute(PathBuf::from(path).join("appliance"));
    }
    Ok(
        PathBuf::from(env::var_os("HOME").ok_or("HOME or APPLIANCE_CACHE_DIR is required")?)
            .join(".cache/appliance"),
    )
}
fn absolute(path: PathBuf) -> Result<PathBuf> {
    Ok(if path.is_absolute() {
        path
    } else {
        env::current_dir()?.join(path)
    })
}
pub fn valid_hash(hash: &str) -> bool {
    hash.len() == 64
        && hash
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn version_home() -> Result<PathBuf> {
    Ok(home()?.join("backends").join(VERSION))
}
fn installed(hash: &str) -> Result<PathBuf> {
    if !valid_hash(hash) {
        return Err("invalid backend SHA-256 pin".into());
    }
    let root = version_home()?.join(hash);
    if fs::read_to_string(root.join(".bundle.sha256"))?.trim() != hash {
        return Err("incomplete or invalid backend cache entry".into());
    }
    validate_backend(&root)?;
    Ok(root)
}
pub fn pin(root: &Path) -> Option<String> {
    let hash = fs::read_to_string(root.join(".bundle.sha256"))
        .ok()?
        .trim()
        .to_owned();
    if !valid_hash(&hash) {
        return None;
    }
    let expected = version_home().ok()?.join(&hash).canonicalize().ok()?;
    if root.canonicalize().ok()? != expected {
        return None;
    }
    Some(hash)
}
fn current() -> Result<PathBuf> {
    let hash = fs::read_to_string(version_home()?.join("current"))?;
    installed(hash.trim())
}
fn builtin_registry() -> Option<&'static str> {
    option_env!("APPLIANCE_DEFAULT_REGISTRY")
        .filter(|v| !v.is_empty())
        .or_else(|| {
            let value = include_str!("default-registry.txt").trim();
            if value.is_empty() { None } else { Some(value) }
        })
}
fn registry() -> Result<String> {
    if let Ok(value) = env::var("APPLIANCE_REGISTRY")
        && !value.is_empty()
    {
        return Ok(value);
    }
    if let Some(value) = builtin_registry() {
        return Ok(value.to_owned());
    }
    Err("no platform source configured; install a backend archive with 'appliance backend install FILE' or set APPLIANCE_REGISTRY to a trusted HTTPS URL/local directory".into())
}
fn registry_files(base: &str, name: &str) -> Result<String> {
    if base.starts_with("https://") {
        if base.contains(['?', '#', '@']) {
            return Err(
                "registry must be a plain HTTPS base URL without credentials/query/fragment".into(),
            );
        }
        if base.contains("{version}") {
            Ok(format!(
                "{}/{name}",
                base.replace("{version}", VERSION).trim_end_matches('/')
            ))
        } else {
            Ok(format!("{}/{VERSION}/{name}", base.trim_end_matches('/')))
        }
    } else if base.contains("://") {
        Err("remote registries must use HTTPS".into())
    } else {
        Ok(absolute(PathBuf::from(base))?
            .join(VERSION)
            .join(name)
            .to_str()
            .ok_or("non UTF-8 registry path")?
            .to_owned())
    }
}

struct Stage(PathBuf);
impl Stage {
    fn new() -> Result<Self> {
        let parent = home()?.join("staging");
        fs::create_dir_all(&parent)?;
        let id = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
        let path = parent.join(format!("{}-{id}", std::process::id()));
        fs::DirBuilder::new().mode(0o700).create(&path)?;
        Ok(Self(path))
    }
}
impl Drop for Stage {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
// Only use the final HTTP response. Redirects often have a different length.
fn response_length(headers: &str) -> Option<u64> {
    let mut size = None;
    for line in headers.lines() {
        if line.starts_with("HTTP/") {
            size = None;
        } else if let Some((key, value)) = line.split_once(':')
            && key.eq_ignore_ascii_case("content-length")
        {
            size = value.trim().parse().ok();
        }
    }
    size.filter(|&n| n > 0)
}
#[test]
fn redirect_sizes_do_not_leak_into_progress() {
    let h = "HTTP/2 302\r\ncontent-length: 20\r\n\r\nHTTP/2 200\r\n";
    assert_eq!(response_length(h), None);
    assert_eq!(
        response_length(&format!("{h}Content-Length: 1024\r\n")),
        Some(1024)
    );
}
fn fetch(source: &str, destination: &Path, limit: u64) -> Result<()> {
    if !source.starts_with("https://") {
        let source = Path::new(source);
        if !source.is_file() || fs::metadata(source)?.len() > limit {
            return Err("platform source missing or exceeds size limit".into());
        }
        fs::copy(source, destination)?;
        return Ok(());
    }
    // Keep redirect headers private and remove them with the staging directory.
    let headers = destination.with_extension("headers");
    let mut child = Command::new("curl")
        .args([
            "--disable",
            "--fail",
            "--location",
            "--proto",
            "=https",
            "--proto-redir",
            "=https",
            "--connect-timeout",
            "10",
            "--max-time",
            "120",
            "--silent",
            "--show-error",
            "--dump-header",
        ])
        .arg(&headers)
        .arg(source)
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .map_err(|e| format!("curl is needed to download the backend: {e}"))?;
    let mut progress = (limit == MAX_DOWNLOAD).then(super::ui::Transfer::new);
    let mut total = None;
    let mut count = 0;
    let result = (|| -> Result<()> {
        let mut input = child
            .stdout
            .take()
            .ok_or("cannot read download")?
            .take(limit + 1);
        let mut output = fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(destination)?;
        let mut buf = [0; 32768];
        loop {
            let n = input.read(&mut buf)?;
            if n == 0 {
                break;
            }
            if count == 0 && progress.is_some() {
                total = fs::read_to_string(&headers)
                    .ok()
                    .and_then(|h| response_length(&h));
            }
            count += n as u64;
            output.write_all(&buf[..n])?;
            if let Some(bar) = progress.as_mut() {
                bar.update(count, total);
            }
        }
        if count > limit {
            return Err("platform download exceeds size limit".into());
        }
        output.sync_all()?;
        Ok(())
    })();
    if result.is_err() {
        let _ = child.kill();
        let _ = child.wait();
        return result;
    }
    if !child.wait()?.success() {
        return Err("platform download failed".into());
    }
    if let Some(bar) = progress {
        bar.finish(count, total);
    }
    Ok(())
}
fn helper(mode: &str, source: &Path, destination: &Path) -> Result<()> {
    let status = Command::new("python3")
        .args(["-c", ARCHIVE_HELPER, mode])
        .arg(source)
        .arg(destination)
        .status()
        .map_err(|e| format!("python3 is required for backend packages: {e}"))?;
    if !status.success() {
        return Err(format!("backend archive {mode} failed: {status}").into());
    }
    Ok(())
}
struct InstallLock(PathBuf);
impl InstallLock {
    fn acquire(hash: &str) -> Result<Self> {
        let parent = home()?.join("locks");
        fs::create_dir_all(&parent)?;
        let path = parent.join(format!("{hash}.lock"));
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            match fs::OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(&path)
            {
                Ok(mut file) => {
                    writeln!(file, "{}", std::process::id())?;
                    return Ok(Self(path));
                }
                Err(e)
                    if e.kind() == std::io::ErrorKind::AlreadyExists
                        && Instant::now() < deadline =>
                {
                    std::thread::sleep(Duration::from_millis(100))
                }
                Err(e) => return Err(format!(
                    "platform install lock {}: {e}; check for another installation or a stale lock",
                    path.display()
                )
                .into()),
            }
        }
    }
}
impl Drop for InstallLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}
fn select(hash: &str) -> Result<()> {
    let root = version_home()?;
    fs::create_dir_all(&root)?;
    let temp = root.join(format!(
        ".current-{}-{}",
        std::process::id(),
        SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos()
    ));
    fs::write(&temp, hash)?;
    fs::rename(temp, root.join("current"))?;
    Ok(())
}
fn install_archive(
    archive: &Path,
    expected: Option<&str>,
    select_current: bool,
) -> Result<PathBuf> {
    if fs::metadata(archive)?.len() > MAX_DOWNLOAD {
        return Err("backend archive exceeds size limit".into());
    }
    let hash = digest(archive)?;
    if let Some(expected) = expected
        && (!valid_hash(expected) || hash != expected)
    {
        return Err("backend archive SHA-256 mismatch".into());
    }
    super::ui::line(
        "SHA-256",
        format!(
            "{} {hash}",
            if expected.is_some() {
                "Verified"
            } else {
                "Computed"
            }
        ),
    );
    let _lock = InstallLock::acquire(&hash)?;
    if let Ok(path) = installed(&hash) {
        if select_current {
            select(&hash)?;
        }
        return Ok(path);
    }
    let destination = version_home()?.join(&hash);
    if destination.symlink_metadata().is_ok() {
        return Err("incomplete cache entry exists; inspect it before removing it".into());
    }
    let stage = Stage::new()?;
    let unpacked = stage.0.join("backend");
    fs::create_dir(&unpacked)?;
    super::ui::line("Unpack", format!("Backend {VERSION}"));
    helper("unpack", archive, &unpacked)?;
    validate_backend(&unpacked)?;
    for required in [
        "crates/appliance-sdk/Cargo.toml",
        "examples/user-appliance/src/bin/build-spec.rs",
        "examples/user-appliance/src/bin/appliance-hello.rs",
        "scripts/build/build-initramfs.sh",
    ] {
        if !unpacked.join(required).is_file() {
            return Err(format!("backend is missing {required}").into());
        }
    }
    fs::write(unpacked.join(".bundle.sha256"), &hash)?;
    fs::create_dir_all(version_home()?)?;
    fs::rename(unpacked, &destination)?;
    if select_current {
        select(&hash)?;
    }
    super::ui::line(
        "OK",
        format!("Installed platform {VERSION} [{}]", &hash[..12]),
    );
    super::ui::line("Cached", destination.display());
    Ok(destination)
}
fn from_registry(pin: Option<&str>) -> Result<PathBuf> {
    let base = registry()?;
    let stage = Stage::new()?;
    let checksum = stage.0.join("backend.sha256");
    super::ui::line(
        "Download",
        format!("Platform {VERSION} from configured registry"),
    );
    fetch(&registry_files(&base, "backend.sha256")?, &checksum, 4096)?;
    let text = fs::read_to_string(checksum)?;
    let expected = text
        .split_whitespace()
        .next()
        .ok_or("empty backend checksum")?;
    if !valid_hash(expected) {
        return Err("invalid registry SHA-256".into());
    }
    if pin.is_some_and(|pin| pin != expected) {
        return Err("registry checksum differs from the project's backend pin; provide the original archive instead of changing the project silently".into());
    }
    if let Ok(path) = installed(expected) {
        if pin.is_none() {
            select(expected)?;
        }
        return Ok(path);
    }
    let archive = stage.0.join("backend.tar.gz");
    fetch(
        &registry_files(&base, "backend.tar.gz")?,
        &archive,
        MAX_DOWNLOAD,
    )?;
    install_archive(&archive, Some(expected), pin.is_none())
}
fn cache_hit(root: PathBuf) -> PathBuf {
    static NOTICE: std::sync::Once = std::sync::Once::new();
    NOTICE.call_once(|| super::ui::line("Cache", format!("Hit for backend {VERSION}")));
    root
}
pub fn resolve(pin: Option<&str>) -> Result<PathBuf> {
    if let Some(hash) = pin {
        if !valid_hash(hash) {
            return Err("invalid backend pin".into());
        }
        if let Ok(root) = installed(hash) {
            return Ok(cache_hit(root));
        }
        return from_registry(Some(hash));
    }
    if let Ok(root) = current() {
        return Ok(cache_hit(root));
    }
    from_registry(None)
}
pub fn default_backend(source: Option<&Path>) -> Result<PathBuf> {
    if let Ok(root) = current() {
        return Ok(cache_hit(root));
    }
    if env::var_os("APPLIANCE_REGISTRY").is_some() || builtin_registry().is_some() {
        return from_registry(None);
    }
    if let Some(source) = source {
        super::ui::line("Backend", format!("Cache platform {VERSION}"));
        let stage = Stage::new()?;
        let snapshot = stage.0.join("snapshot");
        super::export_backend_from(source, &snapshot)?;
        let archive = stage.0.join("backend.tar.gz");
        helper("pack", &snapshot, &archive)?;
        return install_archive(&archive, None, true);
    }
    resolve(None)
}
pub fn install(source: &str, checksum: Option<&str>) -> Result<PathBuf> {
    if source == VERSION {
        if checksum.is_some() {
            return Err(
                "use registry version pin through the project or install an archive with --sha256"
                    .into(),
            );
        }
        return from_registry(None);
    }
    let path = Path::new(source);
    if path.is_dir() {
        if checksum.is_some() {
            return Err("--sha256 applies to archives, not source directories".into());
        }
        validate_backend(path)?;
        let stage = Stage::new()?;
        let snapshot = stage.0.join("snapshot");
        super::export_backend_from(&path.canonicalize()?, &snapshot)?;
        let archive = stage.0.join("backend.tar.gz");
        helper("pack", &snapshot, &archive)?;
        install_archive(&archive, None, true)
    } else if source.starts_with("https://") {
        let expected = checksum.ok_or("direct archive downloads require --sha256 HASH")?;
        if !valid_hash(expected) {
            return Err("invalid SHA-256".into());
        }
        let stage = Stage::new()?;
        let archive = stage.0.join("backend.tar.gz");
        fetch(source, &archive, MAX_DOWNLOAD)?;
        install_archive(&archive, Some(expected), true)
    } else {
        install_archive(path, checksum, true)
    }
}
pub fn pack(source: &Path, output: &Path) -> Result<()> {
    let filename = output
        .file_name()
        .and_then(|v| v.to_str())
        .ok_or("invalid package filename")?;
    let stem = filename
        .strip_suffix(".tar.gz")
        .ok_or("package name must end in .tar.gz")?;
    let checksum_file = output.with_file_name(format!("{stem}.sha256"));
    if output.symlink_metadata().is_ok() || checksum_file.symlink_metadata().is_ok() {
        return Err("package output already exists".into());
    }
    let stage = Stage::new()?;
    let snapshot = stage.0.join("snapshot");
    super::export_backend_from(source, &snapshot)?;
    helper("pack", &snapshot, output)?;
    let hash = digest(output)?;
    fs::write(checksum_file, format!("{hash}\n"))?;
    super::ui::line(
        "Packed",
        format!(
            "{} ({} bytes)",
            output.display(),
            fs::metadata(output)?.len()
        ),
    );
    super::ui::line("SHA-256", hash);
    Ok(())
}
pub fn list() -> Result<()> {
    println!("Cache: {}", home()?.display());
    let parent = home()?.join("backends");
    if !parent.exists() {
        println!("No installed platforms");
        return Ok(());
    }
    let mut entries = Vec::new();
    for version in fs::read_dir(parent)? {
        let version = version?;
        if !version.file_type()?.is_dir() {
            continue;
        }
        let current = fs::read_to_string(version.path().join("current")).unwrap_or_default();
        for entry in fs::read_dir(version.path())? {
            let entry = entry?;
            let hash = entry.file_name().to_string_lossy().to_string();
            if entry.file_type()?.is_dir() && valid_hash(&hash) {
                entries.push(format!(
                    "{} {}{}",
                    version.file_name().to_string_lossy(),
                    hash,
                    if current.trim() == hash {
                        " (default)"
                    } else {
                        ""
                    }
                ));
            }
        }
    }
    entries.sort();
    for line in entries {
        println!("{line}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn github_release_urls_and_legacy_registries() {
        assert_eq!(
            registry_files(
                "https://github.com/NameOfShadow/appliance-rs/releases/download/v{version}",
                "backend.tar.gz"
            )
            .unwrap(),
            format!(
                "https://github.com/NameOfShadow/appliance-rs/releases/download/v{VERSION}/backend.tar.gz"
            )
        );
        assert_eq!(
            registry_files("https://example.org/releases/", "backend.sha256").unwrap(),
            format!("https://example.org/releases/{VERSION}/backend.sha256")
        );
        assert!(registry_files("http://example.org", "backend.sha256").is_err());
        assert!(registry_files("https://user@example.org", "backend.sha256").is_err());
    }
}
