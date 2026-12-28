use super::{Project, Result, dev_protocol as protocol};
use std::{
    ffi::OsString,
    fs::{self, DirBuilder, File, OpenOptions},
    io::{self, BufReader, Read, Write},
    os::{
        fd::AsRawFd,
        unix::{
            ffi::OsStrExt,
            fs::{DirBuilderExt, FileTypeExt, MetadataExt, OpenOptionsExt},
            net::UnixStream,
        },
    },
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

const HEARTBEAT_INTERVAL: Duration = Duration::from_millis(250);
const DIRECTORY: &str = "dev-exec";
const SOCKET: &str = "serial.sock";

pub struct Endpoint(PathBuf);
impl Endpoint {
    pub fn create(project: &Project) -> Result<Self> {
        let directory = project.output().join(DIRECTORY);
        DirBuilder::new()
            .mode(0o700)
            .create(&directory)
            .map_err(|e| {
                format!(
                    "cannot create guest exec endpoint at {}: {e}",
                    directory.display()
                )
            })?;
        Ok(Self(directory))
    }
}

impl Drop for Endpoint {
    fn drop(&mut self) {
        let _ = fs::remove_file(self.0.join(SOCKET));
        let _ = fs::remove_dir(&self.0);
    }
}

fn connect(project: &Project) -> Result<(File, UnixStream)> {
    let out = project.output();
    let qemu = out.join(DIRECTORY);
    let virtualbox = out.join(super::virtualbox::ACCESS_DIRECTORY);
    let qemu_exists = qemu.join(SOCKET).symlink_metadata().is_ok();
    let vbox_exists = virtualbox.join(SOCKET).symlink_metadata().is_ok();
    match (qemu_exists, vbox_exists) {
        (true, true) => Err(
            "both providers have a guest exec endpoint; stop one VM before using appliance exec"
                .into(),
        ),
        (true, false) => connect_endpoint(&qemu),
        (false, true) => connect_endpoint(&virtualbox),
        (false, false) => Err(
            "guest exec endpoint unavailable; start this project with appliance run --dev-exec"
                .into(),
        ),
    }
}

fn connect_endpoint(path: &Path) -> Result<(File, UnixStream)> {
    let directory = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(path)?;
    let owner = unsafe { libc::geteuid() };
    let metadata = directory.metadata()?;
    if metadata.uid() != owner || metadata.mode() & 0o777 != 0o700 {
        return Err(
            "guest exec requires an endpoint directory owned by this user with mode 0700".into(),
        );
    }
    // Hold the lock on the directory inode for the life of this request.
    if unsafe { libc::flock(directory.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        let error = io::Error::last_os_error();
        if error.kind() == io::ErrorKind::WouldBlock {
            return Err("another guest exec request is active for this project".into());
        }
        return Err(error.into());
    }
    let socket = format!("/proc/self/fd/{}/{SOCKET}", directory.as_raw_fd());
    let metadata = fs::symlink_metadata(&socket)?;
    if !metadata.file_type().is_socket() || metadata.uid() != owner {
        return Err("guest exec endpoint must be a socket owned by this user".into());
    }
    Ok((directory, UnixStream::connect(socket)?))
}

pub fn exec(project: &Project, args: &[OsString]) -> Result<i32> {
    let separator = args
        .iter()
        .position(|arg| arg == "--")
        .ok_or("usage: appliance exec [--timeout SECONDS] -- COMMAND [ARG ...]")?;
    let timeout: u64 = match &args[..separator] {
        [] => 30,
        [option, seconds] if option == "--timeout" => seconds
            .to_str()
            .ok_or("exec timeout must be a number")?
            .parse()?,
        _ => return Err("exec accepts only --timeout before --".into()),
    };
    if !(1..=protocol::TIMEOUT_LIMIT).contains(&timeout) {
        return Err("exec timeout must be between 1 and 60 seconds".into());
    }
    let argv = &args[separator + 1..];
    if argv.first().is_none_or(|arg| arg.is_empty()) {
        return Err("exec requires a command".into());
    }
    let argv = argv.iter().map(|arg| arg.as_bytes()).collect::<Vec<_>>();
    let payload = protocol::encode(&argv.join(&0));
    let mut nonce = [0; 16];
    File::open("/dev/urandom")?.read_exact(&mut nonce)?;
    let nonce = protocol::encode(&nonce);
    let request = format!("\n{nonce} {timeout} {payload} !\n");
    if request.len() > protocol::REQUEST_LIMIT {
        return Err("guest exec arguments exceed the size limit".into());
    }

    let (_lock, mut stream) = connect(project)?;
    stream.set_write_timeout(Some(HEARTBEAT_INTERVAL))?;
    stream.set_read_timeout(Some(HEARTBEAT_INTERVAL))?;
    // End any partial frame from a previous client. The broker accepts only
    // requests that contain the closing marker.
    stream.write_all(request.as_bytes())?;
    let deadline = Instant::now() + Duration::from_secs(timeout + 5);
    let heartbeat = format!("{nonce}\n");
    let mut next_heartbeat = Instant::now() + HEARTBEAT_INTERVAL;
    let mut reader = BufReader::new(&stream);
    let mut frame = protocol::Frame::default();
    while Instant::now() < deadline {
        match frame.read(&mut reader, protocol::OUTPUT_LIMIT * 4 + 128) {
            Ok(Some(response)) => {
                let fields: Vec<_> = response.split(' ').collect();
                if let [id, status, stdout, stderr] = fields.as_slice()
                    && *id == nonce
                {
                    let status = status.parse::<u8>()?;
                    let stdout = protocol::decode(stdout)?;
                    let stderr = protocol::decode(stderr)?;
                    io::stdout().write_all(&stdout)?;
                    io::stderr().write_all(&stderr)?;
                    return Ok(i32::from(status));
                }
            }
            Ok(None) => return Err("guest exec channel closed".into()),
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock
                        | io::ErrorKind::TimedOut
                        | io::ErrorKind::InvalidData
                ) => {}
            Err(error) => return Err(error.into()),
        }
        if Instant::now() >= next_heartbeat {
            (&stream).write_all(heartbeat.as_bytes())?;
            next_heartbeat = Instant::now() + HEARTBEAT_INTERVAL;
        }
    }
    Err("timed out waiting for the guest exec response".into())
}
