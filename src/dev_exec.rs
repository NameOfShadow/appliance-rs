#[path = "../crates/appliance-cli/src/dev_protocol.rs"]
mod protocol;

use std::{
    ffi::OsStr,
    fs::{self, File, OpenOptions, Permissions},
    io::{self, BufReader, Read, Write},
    os::{
        fd::AsRawFd,
        unix::{
            ffi::OsStrExt,
            fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt},
            process::{CommandExt, ExitStatusExt},
        },
    },
    path::Path,
    process::{Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant},
};

const UID: u32 = 65532;
const WORKSPACE: &str = "/data/test";
pub const BROKER: &str = "--guest-exec-broker";
const DEVICE: &str = "/dev/ttyS1";
const DISCONNECT_TIMEOUT: Duration = Duration::from_secs(2);
const POLL_INTERVAL: Duration = Duration::from_millis(20);
static STOPPING: AtomicBool = AtomicBool::new(false);

pub fn enabled() -> bool {
    fs::read_to_string("/proc/cmdline").is_ok_and(|line| {
        line.split_ascii_whitespace()
            .any(|word| word == "appliance.dev_exec=1")
    })
}

extern "C" fn stop(_: libc::c_int) {
    STOPPING.store(true, Ordering::Relaxed);
}

pub fn is_broker(args: &[String]) -> bool {
    args == [BROKER]
}

pub fn serve() -> io::Result<()> {
    if !enabled() || unsafe { libc::geteuid() } != 0 || unsafe { libc::getppid() } != 1 {
        return Err(io::Error::other("guest exec is disabled"));
    }
    if unsafe { libc::signal(libc::SIGTERM, stop as *const () as libc::sighandler_t) }
        == libc::SIG_ERR
    {
        return Err(io::Error::last_os_error());
    }
    match fs::DirBuilder::new().mode(0o700).create(WORKSPACE) {
        Ok(()) => std::os::unix::fs::chown(WORKSPACE, Some(UID), Some(UID))?,
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
            use std::os::unix::fs::MetadataExt;
            let meta = fs::symlink_metadata(WORKSPACE)?;
            if !meta.is_dir() || meta.uid() != UID || meta.gid() != UID {
                return Err(io::Error::other(
                    "existing /data/test is not owned by the development UID",
                ));
            }
        }
        Err(e) => return Err(e),
    }
    let mut serial = OpenOptions::new()
        .write(true)
        .custom_flags(libc::O_NOCTTY)
        .open(DEVICE)?;
    serial.set_permissions(Permissions::from_mode(0o600))?;
    configure(&serial)?;
    let input = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOCTTY | libc::O_NONBLOCK)
        .open(DEVICE)?;
    let mut reader = BufReader::new(input);
    let mut frame = protocol::Frame::default();
    let spool = Path::new("/run/appliance-exec");
    fs::DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(spool)?;
    let mut pending = None;
    while !STOPPING.load(Ordering::Relaxed) {
        let request = match pending.take() {
            Some(request) => request,
            None => match read_input(&mut frame, &mut reader)? {
                Input::Request(request) => request,
                Input::Idle => {
                    let mut fd = libc::pollfd {
                        fd: reader.get_ref().as_raw_fd(),
                        events: libc::POLLIN,
                        revents: 0,
                    };
                    if unsafe { libc::poll(&mut fd, 1, 200) } < 0 {
                        let error = io::Error::last_os_error();
                        if error.kind() != io::ErrorKind::Interrupted {
                            return Err(error);
                        }
                    }
                    continue;
                }
                _ => continue,
            },
        };
        let (id, fields) = request.split_once(' ').expect("request has fields");
        let (status, stdout, stderr) = match run_request(spool, fields, || {
            match read_input(&mut frame, &mut reader)? {
                Input::Heartbeat(ref token) if token == id => Ok(Activity::Heartbeat),
                Input::Request(next) => {
                    pending = Some(next);
                    Ok(Activity::NewRequest)
                }
                _ => Ok(Activity::None),
            }
        }) {
            Ok(Some(output)) => output,
            Ok(None) => continue,
            Err(error) => (
                125,
                Vec::new(),
                format!("guest exec: {error}\n").into_bytes(),
            ),
        };
        writeln!(
            serial,
            "\n{id} {status} {} {}",
            protocol::encode(&stdout),
            protocol::encode(&stderr)
        )?;
    }
    Ok(())
}

enum Input {
    Request(String),
    Heartbeat(String),
    Idle,
    Ignored,
}

fn read_input(frame: &mut protocol::Frame, reader: &mut BufReader<File>) -> io::Result<Input> {
    match frame.read(reader, protocol::REQUEST_LIMIT) {
        Ok(Some(text)) => {
            let id = text.split(' ').next().unwrap_or_default();
            if id.len() != 32 || !id.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                return Ok(Input::Ignored);
            }
            if id.len() == text.len() {
                Ok(Input::Heartbeat(text))
            } else if let Some(request) = text.strip_suffix(" !")
                && request.len() > id.len() + 1
            {
                Ok(Input::Request(request.to_owned()))
            } else {
                Ok(Input::Ignored)
            }
        }
        Ok(None) => Err(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "guest exec serial input closed",
        )),
        Err(error) if error.kind() == io::ErrorKind::WouldBlock => Ok(Input::Idle),
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::InvalidData | io::ErrorKind::Interrupted
            ) =>
        {
            Ok(Input::Ignored)
        }
        Err(error) => Err(error),
    }
}

enum Activity {
    Heartbeat,
    NewRequest,
    None,
}

fn configure(serial: &File) -> io::Result<()> {
    let fd = serial.as_raw_fd();
    let mut settings = std::mem::MaybeUninit::uninit();
    if unsafe { libc::tcgetattr(fd, settings.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let mut settings = unsafe { settings.assume_init() };
    unsafe {
        libc::cfmakeraw(&mut settings);
        libc::cfsetspeed(&mut settings, libc::B115200);
    }
    if unsafe { libc::tcsetattr(fd, libc::TCSANOW, &settings) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

type Output = (i32, Vec<u8>, Vec<u8>);

fn capture(path: &Path) -> io::Result<(File, File)> {
    let output = OpenOptions::new().create_new(true).write(true).open(path)?;
    let input = File::open(path);
    // Keep distinct read offsets and fresh inodes for each command.
    fs::remove_file(path)?;
    Ok((output, input?))
}

fn run_request(
    spool: &Path,
    fields: &str,
    mut activity: impl FnMut() -> io::Result<Activity>,
) -> io::Result<Option<Output>> {
    let (seconds, payload) = fields
        .split_once(' ')
        .ok_or_else(|| io::Error::other("missing timeout or argv"))?;
    let seconds: u64 = seconds
        .parse()
        .ok()
        .filter(|seconds| (1..=protocol::TIMEOUT_LIMIT).contains(seconds))
        .ok_or_else(|| io::Error::other("invalid timeout"))?;
    let payload = protocol::decode(payload)?;
    let mut argv = payload.split(|byte| *byte == 0).map(OsStr::from_bytes);
    let executable = argv
        .next()
        .filter(|name| !name.is_empty())
        .ok_or_else(|| io::Error::other("missing command"))?;
    let (stdout, read_stdout) = capture(&spool.join("stdout"))?;
    let (stderr, read_stderr) = capture(&spool.join("stderr"))?;
    let mut command = Command::new(executable);
    command
        .args(argv)
        .current_dir(WORKSPACE)
        .env_clear()
        .env("PATH", "/bin:/usr/bin:/sbin:/usr/sbin")
        .env("HOME", WORKSPACE)
        .uid(UID)
        .gid(UID)
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(stdout)
        .stderr(stderr);
    // Cap each captured stream and prevent setuid executables from elevating.
    unsafe {
        command.pre_exec(|| {
            let maximum = protocol::OUTPUT_LIMIT as libc::rlim_t;
            let limit = libc::rlimit {
                rlim_cur: maximum,
                rlim_max: maximum,
            };
            if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0
                || libc::setrlimit(libc::RLIMIT_FSIZE, &limit) != 0
            {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let deadline = Instant::now() + Duration::from_secs(seconds);
    let mut child = command.spawn()?;
    let group = -(child.id() as i32);
    let mut last_heartbeat = Instant::now();
    let outcome = loop {
        if STOPPING.load(Ordering::Relaxed) {
            break Ok(None);
        }
        // Peek without reaping so the group leader's PID cannot be reused.
        let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
        let observed = unsafe {
            libc::waitid(
                libc::P_PID,
                child.id(),
                &mut info,
                libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
            )
        };
        if observed != 0 {
            let error = io::Error::last_os_error();
            if error.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            break Err(error);
        }
        if unsafe { info.si_pid() } != 0 {
            break Ok(Some(false));
        }
        let now = Instant::now();
        if now >= deadline {
            break Ok(Some(true));
        }
        match activity() {
            Ok(Activity::Heartbeat) => last_heartbeat = now,
            Ok(Activity::NewRequest) => break Ok(None),
            Ok(Activity::None) => {}
            Err(error) => break Err(error),
        }
        if now.duration_since(last_heartbeat) >= DISCONNECT_TIMEOUT {
            break Ok(None);
        }
        thread::sleep(POLL_INTERVAL);
    };
    unsafe {
        libc::kill(group, libc::SIGKILL);
    }
    let status = child.wait()?;
    let Some(timed_out) = outcome? else {
        return Ok(None);
    };
    let code = if timed_out {
        124
    } else {
        status
            .code()
            .unwrap_or_else(|| 128 + status.signal().unwrap_or(0))
    };
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    read_stdout
        .take(protocol::OUTPUT_LIMIT as u64)
        .read_to_end(&mut stdout)?;
    read_stderr
        .take(protocol::OUTPUT_LIMIT as u64)
        .read_to_end(&mut stderr)?;
    Ok(Some((code, stdout, stderr)))
}
