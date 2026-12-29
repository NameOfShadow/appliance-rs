use appliance_init::{
    boot_slots::{Slot, SlotStore},
    installed_boot::{
        Handoff, Installation, ext4_volume_id, guard_legacy_migrations, guard_marker, header,
        set_cloexec,
    },
    signed_update::{MAX_MANIFEST_BYTES, Release, UpdateError, bounded_read},
};
use serde::Deserialize;
use std::ffi::CString;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const COORDINATOR: &str = "/etc/appliance/boot-coordinator.json";
const SYSTEM: &str = "/.appliance-system";
const FACTORY: &str = "/factory.img";
const NEW_ROOT: &str = "/newroot";
const WATCHDOG: &str = "/dev/watchdog0";
const SEALS: i32 = libc::F_SEAL_WRITE | libc::F_SEAL_GROW | libc::F_SEAL_SHRINK | libc::F_SEAL_SEAL;
const TRIAL_TIMEOUT: libc::c_int = 180;
const MARKER: &str = "/data/.appliance-data-schema";
const DATA_ID: &str = "/data/.appliance-data-id";
const DATA_FLAGS: libc::c_ulong = libc::MS_NODEV | libc::MS_NOSUID;
type Result<T> = std::result::Result<T, UpdateError>;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Coordinator {
    installation: Installation,
    factory: Release,
}

pub fn validate_coordinator(path: &Path) -> Result<u32> {
    let coordinator: Coordinator = read_json(File::open(path)?)?;
    coordinator.installation.validate()?;
    Ok(coordinator.installation.data_schema)
}

pub fn is_coordinator() -> bool {
    Path::new(COORDINATOR).exists()
}

pub fn coordinate() -> ! {
    if let Err(error) = boot() {
        rescue(&error.to_string());
    }
    unreachable!()
}

pub fn rescue(reason: &str) -> ! {
    eprintln!("appliance-init: installed boot recovery: {reason}");
    loop {
        thread::park();
    }
}

fn read_json<T: serde::de::DeserializeOwned>(file: File) -> Result<T> {
    Ok(serde_json::from_slice(&bounded_read(
        file,
        MAX_MANIFEST_BYTES,
    )?)?)
}

fn validate_devices(config: &Installation) -> Result<()> {
    let system = fs::symlink_metadata(&config.system_device)?;
    let data = fs::symlink_metadata(&config.data_device)?;
    if !system.file_type().is_block_device()
        || !data.file_type().is_block_device()
        || system.rdev() == data.rdev()
    {
        return Err(UpdateError::Slot(
            "system and data need separate block devices",
        ));
    }
    Ok(())
}

fn private_directory(path: &str) -> Result<()> {
    let metadata = fs::symlink_metadata(path)?;
    if !metadata.is_dir() || metadata.uid() != 0 || metadata.mode() & 0o777 != 0o700 {
        return Err(UpdateError::Slot(
            "expected a root-owned 0700 system directory",
        ));
    }
    Ok(())
}

fn store(config: &Installation) -> Result<SlotStore> {
    private_directory(SYSTEM)?;
    SlotStore::open(Path::new(SYSTEM).join("slots"), config.policy.clone())
}

fn boot() -> Result<()> {
    let cmdline = fs::read_to_string("/proc/cmdline")?;
    let flag = |name| cmdline.split_ascii_whitespace().any(|arg| arg == name);
    if flag("appliance.rescue=1") {
        return Err(UpdateError::Slot("operator selected offline recovery"));
    }
    let Coordinator {
        mut installation,
        factory,
    } = read_json(File::open(COORDINATOR)?)?;
    installation.validate()?;
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match validate_devices(&installation) {
            Err(UpdateError::Io(error))
                if error.kind() == io::ErrorKind::NotFound && Instant::now() < deadline =>
            {
                thread::sleep(Duration::from_millis(100));
            }
            result => {
                result?;
                break;
            }
        }
    }
    mount("", "/", None, libc::MS_REC | libc::MS_PRIVATE, None)?;
    mount(
        &installation.system_device,
        SYSTEM,
        Some("ext4"),
        libc::MS_NODEV | libc::MS_NOSUID | libc::MS_NOEXEC,
        None,
    )?;
    private_directory(SYSTEM)?;
    if flag("appliance.provision=1") {
        let path = Path::new(SYSTEM).join("slots");
        match fs::DirBuilder::new().mode(0o700).create(&path) {
            Ok(()) => File::open(SYSTEM)?.sync_all()?,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error.into()),
        }
        let store = store(&installation)?;
        // Initialization refuses any existing state, including unreadable state.
        store.initialize(factory, installation.data_schema)?;
    }
    let store = store(&installation)?;
    let selection = store.select_for_boot_checked(|schema, identity| {
        installation.data_schema = schema;
        if identity.is_some() {
            preflight_data(&installation, identity)?;
        }
        Ok(())
    })?;
    if let Some(reason) = selection.fallback {
        eprintln!("appliance-init: installed fallback: {reason:?}");
    }
    let trial = selection.trial.is_some();
    let result = (|| {
        let watchdog = if trial { Some(start_watchdog()?) } else { None };
        let mut image = match selection.image {
            Some(image) => image,
            None => File::open(FACTORY)?,
        };
        let bytes = image.metadata()?.len();
        if bytes > installation.policy.max_image_bytes {
            return Err(UpdateError::Payload);
        }
        header(&mut image, installation.data_schema)?;
        mount("tmpfs", NEW_ROOT, Some("tmpfs"), 0, Some("mode=0755"))?;
        let unpack = Command::new("/bin/busybox")
            .args(["tar", "-xp", "-f", "-", "-C", NEW_ROOT])
            .stdin(Stdio::from(image))
            .status()?;
        if !unpack.success() {
            return Err(UpdateError::Payload);
        }
        for directory in ["dev", "proc", "sys", "run", "data", ".appliance-system"] {
            if !fs::symlink_metadata(Path::new(NEW_ROOT).join(directory))?.is_dir() {
                return Err(UpdateError::Payload);
            }
        }
        guard_migrations(Path::new(NEW_ROOT))?;
        fs::remove_file(FACTORY)?;
        let handoff = Handoff {
            installation,
            slot: selection.slot,
            trial: selection.trial,
            watchdog: watchdog.as_ref().map(AsRawFd::as_raw_fd),
        };
        let receipt = seal_receipt(&handoff)?;
        if let Some(watchdog) = &watchdog {
            set_cloexec(watchdog.as_raw_fd(), false)?;
        }
        println!(
            "appliance-init: starting installed slot {:?}, trial={trial}",
            handoff.slot
        );
        mount(
            SYSTEM,
            "/newroot/.appliance-system",
            None,
            libc::MS_MOVE,
            None,
        )?;
        std::env::set_current_dir(NEW_ROOT)?;
        mount(".", "/", None, libc::MS_MOVE, None)?;
        // SAFETY: the current directory is the verified root, and this is PID 1.
        if unsafe { libc::chroot(c".".as_ptr()) } != 0 {
            return Err(io::Error::last_os_error().into());
        }
        std::env::set_current_dir("/")?;
        let error = Command::new("/init")
            .args(["--installed-fd", &receipt.as_raw_fd().to_string()])
            .exec();
        Err(error.into())
    })();
    if trial && let Err(error) = &result {
        eprintln!("appliance-init: installed trial startup failed: {error}");
        reboot();
    }
    result
}

use std::os::unix::fs::DirBuilderExt;

fn seal_receipt(handoff: &Handoff) -> Result<File> {
    // SAFETY: memfd_create receives a valid constant string.
    let fd =
        unsafe { libc::memfd_create(c"installed-boot-receipt".as_ptr(), libc::MFD_ALLOW_SEALING) };
    if fd < 0 {
        return Err(io::Error::last_os_error().into());
    }
    // SAFETY: fd was created above and is now owned exclusively by File.
    let mut file = unsafe { File::from_raw_fd(fd) };
    serde_json::to_writer(&mut file, handoff)?;
    // SAFETY: fd is an open sealable memfd.
    if unsafe { libc::fcntl(fd, libc::F_ADD_SEALS, SEALS) } == -1 {
        return Err(io::Error::last_os_error().into());
    }
    Ok(file)
}

fn receive(fd: i32) -> Result<Handoff> {
    // SAFETY: fcntl checks the supplied descriptor without assuming ownership.
    if fd < 3 || unsafe { libc::fcntl(fd, libc::F_GET_SEALS) } != SEALS {
        return Err(UpdateError::Slot(
            "installed boot requires a sealed handoff",
        ));
    }
    // SAFETY: validated inherited receipt descriptor, with no other Rust owner.
    let file = unsafe { File::from_raw_fd(fd) };
    use std::io::Seek;
    (&file).rewind()?;
    // A receipt combines the coordinator policy and a separately signed trial
    // release, plus the attempt and descriptor metadata.
    Ok(serde_json::from_slice(&bounded_read(
        file,
        3 * MAX_MANIFEST_BYTES,
    )?)?)
}

fn guard_migrations(root: &Path) -> Result<()> {
    match regular(&root.join("etc/appliance/migrations.conf")) {
        Ok(file) => guard_legacy_migrations(file),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
    }
}

fn start_watchdog() -> Result<File> {
    // Linux struct watchdog_info, returned even without CONFIG_WATCHDOG_SYSFS.
    #[repr(C)]
    #[derive(Default)]
    struct WatchdogInfo {
        options: u32,
        firmware_version: u32,
        identity: [u8; 32],
    }

    let watchdog = OpenOptions::new().write(true).open(WATCHDOG)?;
    let mut support = WatchdogInfo::default();
    // Linux x86_64 WDIOC_GETSUPPORT = _IOR('W', 0, struct watchdog_info).
    // SAFETY: watchdog is open and support is a writable watchdog_info.
    if unsafe { libc::ioctl(watchdog.as_raw_fd(), 0x80285700_u32 as _, &mut support) } < 0 {
        return Err(io::Error::last_os_error().into());
    }
    if !support.identity.starts_with(b"Software Watchdog\0") {
        return Err(UpdateError::Slot(
            "installed ABI 1 requires the trusted software watchdog",
        ));
    }
    let mut seconds = TRIAL_TIMEOUT;
    // Linux x86_64 WDIOC_SETTIMEOUT = _IOWR('W', 6, int).
    // SAFETY: watchdog is open and seconds is a writable int.
    if unsafe { libc::ioctl(watchdog.as_raw_fd(), 0xc0045706_u32 as _, &mut seconds) } < 0
        || !(1..=TRIAL_TIMEOUT).contains(&seconds)
    {
        return Err(UpdateError::Slot("cannot set a bounded trial watchdog"));
    }
    Ok(watchdog)
}

pub fn reboot() -> ! {
    eprintln!("appliance-init: rebooting after installed trial failure");
    // The timeout path must avoid blocking on unresponsive persistent storage.
    // SAFETY: PID 1 invokes the Linux restart command.
    unsafe { libc::reboot(libc::LINUX_REBOOT_CMD_RESTART) };
    rescue("trial reboot failed")
}

fn mount(
    source: &str,
    target: &str,
    kind: Option<&str>,
    flags: libc::c_ulong,
    options: Option<&str>,
) -> io::Result<()> {
    let source = CString::new(source)?;
    let target = CString::new(target)?;
    let kind = kind.map(CString::new).transpose()?;
    let options = options.map(CString::new).transpose()?;
    // SAFETY: the strings remain live through the mount call.
    if unsafe {
        libc::mount(
            source.as_ptr(),
            target.as_ptr(),
            kind.as_ref().map_or(std::ptr::null(), |s| s.as_ptr()),
            flags,
            options
                .as_ref()
                .map_or(std::ptr::null(), |s| s.as_ptr())
                .cast(),
        )
    } != 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn regular(path: &Path) -> io::Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_PATH | libc::O_NOFOLLOW)
        .open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::other("expected a regular file"));
    }
    File::open(format!("/proc/self/fd/{}", file.as_raw_fd()))
}

fn private_data_marker(path: &str) -> Result<File> {
    let file = regular(Path::new(path))?;
    let metadata = file.metadata()?;
    if metadata.uid() != 0 || metadata.mode() & 0o777 != 0o600 {
        return Err(UpdateError::Slot(
            "data markers must be private root-owned files",
        ));
    }
    Ok(file)
}

fn guard_data_markers(schema: u32, identity: Option<[u8; 32]>) -> Result<()> {
    guard_marker(private_data_marker(MARKER)?, schema)?;
    if let Some(identity) = identity
        && bounded_read(private_data_marker(DATA_ID)?, 32)? != identity
    {
        return Err(UpdateError::Incompatible);
    }
    Ok(())
}

fn preflight_data(config: &Installation, identity: Option<[u8; 32]>) -> Result<()> {
    if let Some(identity) = identity {
        let raw = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW)
            .open(&config.data_device)?;
        if !raw.metadata()?.file_type().is_block_device() || ext4_volume_id(&raw)? != identity {
            return Err(UpdateError::Incompatible);
        }
    }
    mount(
        &config.data_device,
        "/data",
        Some("ext4"),
        DATA_FLAGS | libc::MS_RDONLY,
        Some("noload"),
    )?;
    let checked = guard_data_markers(config.data_schema, identity);
    // SAFETY: unmount the dedicated read-only preflight mount.
    if unsafe { libc::umount(c"/data".as_ptr()) } != 0 {
        return Err(io::Error::last_os_error().into());
    }
    checked
}

pub struct Runtime {
    handoff: Handoff,
    watchdog: Option<File>,
    running_status: serde_json::Value,
    worker: Option<JoinHandle<(String, serde_json::Value)>>,
    last: Option<serde_json::Value>,
    ready_since: Option<Instant>,
}

impl Runtime {
    #[cfg(test)]
    pub(crate) fn for_control_test(handoff: Handoff) -> Self {
        Self {
            handoff,
            watchdog: None,
            running_status: serde_json::Value::Null,
            worker: None,
            last: None,
            ready_since: None,
        }
    }

    pub fn from_receipt(fd: i32) -> Result<Self> {
        let handoff = receive(fd)?;
        let store = store(&handoff.installation)?;
        handoff.validate(&store)?;
        validate_devices(&handoff.installation)?;
        guard_migrations(Path::new("/"))?;
        let watchdog = if let Some(fd) = handoff.watchdog {
            if fd < 3 {
                return Err(UpdateError::Slot("invalid inherited watchdog"));
            }
            set_cloexec(fd, true)?;
            // SAFETY: this is the inherited watchdog named by the sealed receipt.
            let watchdog = unsafe { File::from_raw_fd(fd) };
            let metadata = watchdog.metadata()?;
            if !metadata.file_type().is_char_device()
                || metadata.rdev() != fs::metadata(WATCHDOG)?.rdev()
            {
                return Err(UpdateError::Slot("invalid inherited watchdog"));
            }
            Some(watchdog)
        } else {
            None
        };
        Ok(Self {
            handoff,
            watchdog,
            running_status: status(&store)?,
            worker: None,
            last: None,
            ready_since: None,
        })
    }

    pub fn mount_data(&self) -> Result<()> {
        let config = &self.handoff.installation;
        store(config)?.with_data_guard(|schema, identity| {
            if schema != config.data_schema {
                return Err(UpdateError::MigrationRequired);
            }
            preflight_data(config, identity)?;
            mount(&config.data_device, "/data", Some("ext4"), DATA_FLAGS, None)?;
            guard_data_markers(schema, identity)
        })
    }

    pub fn requires_service(&self, name: &str) -> bool {
        self.handoff
            .installation
            .required_services
            .iter()
            .any(|service| service == name)
    }

    pub fn check_health(&mut self, storage: bool, lifecycle: bool, services: &[crate::Service]) {
        let Some(trial) = &self.handoff.trial else {
            return;
        };
        let healthy = storage
            && lifecycle
            && self
                .handoff
                .installation
                .required_services
                .iter()
                .all(|name| {
                    services
                        .iter()
                        .any(|service| service.name == *name && service.installation_ready())
                });
        if !healthy {
            self.ready_since = None;
            return;
        }
        if self.ready_since.get_or_insert_with(Instant::now).elapsed() < Duration::from_secs(5) {
            return;
        }
        let result = (|| {
            let store = store(&self.handoff.installation)?;
            store.confirm_healthy(self.handoff.slot, trial)?;
            if let Some(mut watchdog) = self.watchdog.take() {
                watchdog.write_all(b"V")?;
            }
            self.running_status = status(&store)?;
            Ok::<_, UpdateError>(())
        })();
        if let Err(error) = result {
            eprintln!("appliance-init: confirmation failed: {error}");
            reboot();
        }
        self.handoff.trial = None;
        println!(
            "appliance-init: installed slot {:?} confirmed",
            self.handoff.slot
        );
    }

    pub fn control(&mut self, args: &[&str]) -> Result<String> {
        if self
            .worker
            .as_ref()
            .is_some_and(|handle| handle.is_finished())
        {
            let handle = self.worker.take().expect("finished operation");
            let (action, outcome) = handle
                .join()
                .map_err(|_| UpdateError::Slot("update worker failed"))?;
            if let Some(value) = outcome.get("slots") {
                self.running_status = value.clone();
            } else {
                self.running_status = serde_json::Value::Null;
            }
            self.last = Some(serde_json::json!({"action": action, "outcome": outcome}));
        }

        if args == ["status"] {
            return Ok(format!(
                "OK v1 {}\n",
                serde_json::json!({
                    "running_slot": self.handoff.slot,
                    "trial": self.handoff.trial.is_some(),
                    "busy": self.worker.is_some(),
                    "slots": self.running_status,
                    "last": self.last,
                })
            ));
        }
        let (action, bundle) = match args {
            ["stage", id] if valid_id(id) => ("stage", Some((*id).to_owned())),
            ["arm"] => ("arm", None),
            ["discard"] => ("discard", None),
            _ => {
                return Err(UpdateError::Slot(
                    "unknown update operation or invalid bundle ID",
                ));
            }
        };
        if self.handoff.trial.is_some() || self.worker.is_some() {
            return Err(UpdateError::Slot(
                "update changes require an idle known-good boot",
            ));
        }
        let config = self.handoff.installation.clone();
        let running = self.handoff.slot;
        self.worker = Some(
            thread::Builder::new()
                .name("installed-update".into())
                .spawn(move || {
                    let outcome = match store(&config) {
                        Ok(store) => {
                            let result = match (action, bundle) {
                                ("stage", Some(id)) => {
                                    stage(&store, running, &id, config.data_schema)
                                }
                                ("arm", _) => store.activate(),
                                ("discard", _) => store.discard_staged(),
                                _ => unreachable!(),
                            };
                            serde_json::json!({
                                "error": result.err().map(|error| error.to_string()),
                                "slots": status(&store).ok(),
                            })
                        }
                        Err(error) => serde_json::json!({"error": error.to_string()}),
                    };
                    (action.to_owned(), outcome)
                })?,
        );
        Ok("OK v1 accepted\n".into())
    }
}

fn status(store: &SlotStore) -> Result<serde_json::Value> {
    Ok(serde_json::to_value(store.status()?)?)
}

pub fn command(args: &[String]) -> io::Result<()> {
    let request = match args {
        [action] if matches!(action.as_str(), "status" | "arm" | "discard") => action.clone(),
        [action, id] if action == "stage" && valid_id(id) => format!("stage {id}"),
        _ => {
            return Err(io::Error::other(
                "usage: appliance-update-control status|stage ID|arm|discard",
            ));
        }
    };
    let mut socket = std::os::unix::net::UnixStream::connect(appliance_sdk::control::SOCKET)?;
    let timeout = Some(Duration::from_secs(2));
    socket.set_read_timeout(timeout)?;
    socket.set_write_timeout(timeout)?;
    writeln!(socket, "v1 update {request}")?;
    socket.shutdown(std::net::Shutdown::Write)?;
    let mut reply = String::new();
    socket.take(48 * 1024).read_to_string(&mut reply)?;
    let payload = reply
        .strip_prefix("OK v1 ")
        .filter(|reply| reply.ends_with('\n'))
        .ok_or_else(|| {
            io::Error::other(if reply.starts_with("ERR ") {
                reply.trim()
            } else {
                "invalid update reply"
            })
        })?;
    print!("{payload}");
    Ok(())
}

fn valid_id(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
}

fn stage(store: &SlotStore, running: Slot, id: &str, schema: u32) -> Result<()> {
    let directory = |path: &Path| {
        OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
            .open(path)
    };
    let inbox = directory(Path::new("/data/appliance-update-inbox"))?;
    let bundle = directory(Path::new(&format!(
        "/proc/self/fd/{}/{id}",
        inbox.as_raw_fd()
    )))?;
    let entry = |name| {
        regular(Path::new(&format!(
            "/proc/self/fd/{}/{name}",
            bundle.as_raw_fd()
        )))
    };
    let manifest = bounded_read(entry("manifest.json")?, MAX_MANIFEST_BYTES)?;
    let signature = bounded_read(entry("manifest.sig")?, 64)?;
    let mut image = entry("system.img")?;
    let prefix = header(&mut image, schema)?;
    store.stage(
        running,
        &manifest,
        &signature,
        prefix.as_slice().chain(image),
    )?;
    Ok(())
}

#[test]
fn sealed_handoff_fits_both_policy_and_large_trial() {
    use std::os::fd::IntoRawFd;
    let product = serde_json::json!({"id":"org.test", "channel":"stable", "arch":"x86_64"});
    let handoff: Handoff = serde_json::from_value(serde_json::json!({
        "installation": {
            "policy": {"product":product, "boot_abi":1, "max_image_bytes":1024,
                       "keys":vec!["a".repeat(64); 16]},
            "system_device":"/dev/vda", "data_device":"/dev/vdb",
            "data_schema":1, "required_services":["worker"]
        },
        "slot":"B", "watchdog":4,
        "trial": {
            "slot":"B", "product":product, "attempt":vec![255_u8; 32],
            "release":{"sequence":2, "system":format!("2.0.0+{}", "x".repeat(15400)), "application":"1.0.0"}
        }
    })).unwrap();
    let file = seal_receipt(&handoff).unwrap();
    assert!(file.metadata().unwrap().len() > MAX_MANIFEST_BYTES);
    let received = receive(file.into_raw_fd()).unwrap();
    assert_eq!(
        serde_json::to_value(received).unwrap(),
        serde_json::to_value(handoff).unwrap()
    );
}
