use std::{
    ffi::CString,
    fs,
    os::raw::{c_char, c_int, c_ulong, c_void},
    os::unix::fs::symlink,
    os::unix::process::CommandExt,
    process::{Command, Stdio},
    ptr,
    sync::atomic::{AtomicBool, AtomicUsize, Ordering},
    thread,
    time::{Duration, Instant},
};

use access::{
    Permission,
    runtime_permissions::{Operation, ServiceAction},
};
use appliance_sdk::{
    ServiceConfig, ServiceOptions, ServicePolicy, StorageConfig, StoragePolicy, dependency_layers,
};
use supervision::Service;

mod access;
mod dev_exec;
mod guest_lifecycle_runtime;
mod installed_boot_runtime;
mod journal;
mod metrics;
mod network;
mod power;
mod supervision;

#[cfg(test)]
mod runtime_permissions_socket_tests;

const VERSION: &str = env!("CARGO_PKG_VERSION");

unsafe extern "C" {
    fn mount(
        source: *const c_char,
        target: *const c_char,
        filesystemtype: *const c_char,
        mountflags: c_ulong,
        data: *const c_void,
    ) -> c_int;
}

const MS_BIND: c_ulong = 4096;
const MS_RDONLY: c_ulong = 1;
const MS_REMOUNT: c_ulong = 32;
const SIGUSR1: c_int = 10;
const SIG_ERR: usize = usize::MAX;
const NETWORK_RELOAD_READY: &str = "/run/appliance-init.network-reload";
const DEFAULT_PATH: &str = "/sbin:/usr/sbin:/bin:/usr/bin";

static STORAGE_MOUNTED: AtomicBool = AtomicBool::new(false);

static SHUTDOWN: AtomicUsize = AtomicUsize::new(0);

static NETWORK_RESTART_REQUESTED: AtomicBool = AtomicBool::new(false);

fn mount_fs(source: &str, target: &str, filesystem: &str) -> std::io::Result<()> {
    mount_with_flags(source, target, filesystem, 0)
}

fn bind_mount(source: &str, target: &str) -> std::io::Result<()> {
    mount_with_flags(source, target, "none", MS_BIND)
}

fn mount_with_flags(
    source: &str,
    target: &str,
    filesystem: &str,
    flags: c_ulong,
) -> std::io::Result<()> {
    let source = CString::new(source).expect("mount source has no NUL bytes");
    let target = CString::new(target).expect("mount target has no NUL bytes");
    let filesystem = CString::new(filesystem).expect("filesystem type has no NUL bytes");
    let result = unsafe {
        mount(
            source.as_ptr(),
            target.as_ptr(),
            filesystem.as_ptr(),
            flags,
            ptr::null(),
        )
    };
    if result == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

fn mount_persistent_paths() -> bool {
    let mut ready = true;
    STORAGE_MOUNTED.store(true, Ordering::SeqCst);
    let _ = fs::create_dir_all("/run/lock");
    for (source, target) in [
        ("/data/var", "/var"),
        ("/data/home", "/home"),
        ("/data/root", "/root"),
        ("/data/srv", "/srv"),
    ] {
        let result = fs::create_dir_all(source)
            .and_then(|()| {
                if target == "/var" {
                    ensure_runtime_link(source, "run", "/run")
                        .and_then(|()| ensure_runtime_link(source, "lock", "/run/lock"))
                } else {
                    Ok(())
                }
            })
            .and_then(|()| fs::create_dir_all(target))
            .and_then(|()| bind_mount(source, target));
        if let Err(error) = result {
            ready = false;
            eprintln!("appliance-init: cannot persist {target} from {source}: {error}");
        } else {
            println!("appliance-init: persistent {target} backed by {source}");
        }
    }

    ready &= mount_application_data();
    let config_dir = "/data/etc/appliance";
    if let Err(error) = fs::create_dir_all(config_dir) {
        eprintln!("appliance-init: cannot create persistent config directory: {error}");
        return false;
    }
    for name in ["network.conf", "services.conf", "service-options.conf"] {
        let source = format!("{config_dir}/{name}");
        let target = format!("/etc/appliance/{name}");
        if !std::path::Path::new(&target).exists() {
            continue;
        }
        if !std::path::Path::new(&source).exists()
            && let Err(error) = fs::copy(&target, &source)
        {
            ready = false;
            eprintln!("appliance-init: cannot seed persistent {name}: {error}");
            continue;
        }
        if let Err(error) = bind_mount(&source, &target) {
            ready = false;
            eprintln!("appliance-init: cannot persist {target}: {error}");
        } else {
            println!("appliance-init: persistent {target} backed by {source}");
        }
    }
    ready
}

fn mount_application_data() -> bool {
    let mut ready = true;
    // Runtime uses the same path validation as image generation.
    let text = fs::read_to_string("/etc/appliance/persistent.conf").unwrap_or_default();
    let mut spec = appliance_sdk::ApplianceSpec::new("validate");
    for path in text.lines().filter(|l| !l.is_empty()) {
        if std::path::Path::new(path).starts_with("/.appliance-system") {
            eprintln!("appliance-init: persistent path overlaps installed system volume");
            return false;
        }
        spec = spec.persistent_directory(path);
    }
    if let Err(e) = spec.validate() {
        eprintln!("appliance-init: invalid persistent paths: {e}");
        return false;
    }
    for target in text.lines().filter(|l| !l.is_empty()) {
        let source = format!("/data/application{}", target);
        let result = (|| -> std::io::Result<()> {
            if !std::path::Path::new(&source).exists() {
                let temporary = format!("{source}.seed");
                // A failed seed is retried in full next boot.
                if std::path::Path::new(&temporary).exists() {
                    fs::remove_dir_all(&temporary)?;
                }
                seed_directory(
                    std::path::Path::new(target),
                    std::path::Path::new(&temporary),
                )?;
                fs::rename(&temporary, &source)?;
            }
            fs::create_dir_all(target)?;
            bind_mount(&source, target)
        })();
        if let Err(e) = result {
            ready = false;
            eprintln!("appliance-init: cannot persist {target}: {e}");
        }
    }
    ready
}
fn seed_directory(source: &std::path::Path, destination: &std::path::Path) -> std::io::Result<()> {
    use std::os::unix::fs::MetadataExt;
    fs::create_dir_all(destination)?;
    if !source.exists() {
        return Ok(());
    }
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let target = destination.join(entry.file_name());
        let kind = entry.file_type()?;
        if kind.is_symlink() {
            symlink(fs::read_link(entry.path())?, &target)?;
            let owner = fs::symlink_metadata(entry.path())?;
            std::os::unix::fs::lchown(&target, Some(owner.uid()), Some(owner.gid()))?;
        } else if kind.is_dir() {
            seed_directory(&entry.path(), &target)?;
        } else if kind.is_file() {
            fs::copy(entry.path(), &target)?;
            let owner = entry.metadata()?;
            std::os::unix::fs::chown(&target, Some(owner.uid()), Some(owner.gid()))?;
        } else {
            return Err(std::io::Error::other("unsupported persistent seed entry"));
        }
    }
    let owner = fs::metadata(source)?;
    std::os::unix::fs::chown(destination, Some(owner.uid()), Some(owner.gid()))?;
    fs::set_permissions(destination, owner.permissions())?;
    Ok(())
}

fn run_data_migrations() -> Result<(), String> {
    use std::io::Write;
    let text = match fs::read_to_string("/etc/appliance/migrations.conf") {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(format!("cannot read migration config: {error}")),
    };
    let migrations = text
        .lines()
        .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
        .map(appliance_sdk::MigrationSpec::parse)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    if migrations.is_empty() {
        return Ok(());
    }
    if !STORAGE_MOUNTED.load(Ordering::SeqCst) {
        return Err("migrations require a mounted persistent disk".to_owned());
    }
    let directory = std::path::Path::new("/data/appliance-migrations");
    fs::create_dir_all(directory).map_err(|e| e.to_string())?;
    for migration in migrations {
        let spec = migration.service();
        let marker = directory.join(format!("{}.done", spec.name()));
        if marker.is_file() {
            continue;
        }
        println!("appliance-init: running data migration {}", spec.name());
        let mut child = Command::new(spec.program())
            .args(spec.arguments())
            .env("PATH", DEFAULT_PATH)
            .process_group(0)
            .stdin(Stdio::null())
            .spawn()
            .map_err(|e| format!("migration {}: {e}", spec.name()))?;
        let deadline = Instant::now() + Duration::from_secs(migration.timeout_seconds().into());
        loop {
            match child.try_wait().map_err(|e| e.to_string())? {
                Some(status) => {
                    if !status.success() {
                        return Err(format!("migration {} failed: {status}", spec.name()));
                    }
                    break;
                }
                None if Instant::now() >= deadline => {
                    unsafe {
                        kill(-(child.id() as i32), 9);
                    }
                    let _ = child.wait();
                    return Err(format!("migration {} timed out", spec.name()));
                }
                None => thread::sleep(Duration::from_millis(50)),
            }
        }
        let temporary = directory.join(format!("{}.pending", spec.name()));
        let mut file = fs::File::create(&temporary).map_err(|e| e.to_string())?;
        file.write_all(b"complete\n")
            .and_then(|_| file.sync_all())
            .map_err(|e| e.to_string())?;
        fs::rename(temporary, marker).map_err(|e| e.to_string())?;
        fs::File::open(directory)
            .and_then(|f| f.sync_all())
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn ensure_runtime_link(var_dir: &str, name: &str, target: &str) -> std::io::Result<()> {
    let link = format!("{var_dir}/{name}");
    match fs::symlink_metadata(&link) {
        Ok(_) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => symlink(target, link),
        Err(error) => Err(error),
    }
}

fn mount_virtual_filesystems() {
    // Mount independent kernel filesystems concurrently without spawning
    // three external BusyBox processes during boot.
    let _ = fs::create_dir_all("/proc");
    let _ = fs::create_dir_all("/sys");
    let _ = fs::create_dir_all("/dev");
    let _ = fs::create_dir_all("/run");
    thread::scope(|scope| {
        let proc_fs = scope.spawn(|| mount_fs("proc", "/proc", "proc"));
        let sys_fs = scope.spawn(|| mount_fs("sysfs", "/sys", "sysfs"));
        let dev_fs = scope.spawn(|| mount_fs("devtmpfs", "/dev", "devtmpfs"));
        for (name, result) in [
            ("proc", proc_fs.join()),
            ("sysfs", sys_fs.join()),
            ("devtmpfs", dev_fs.join()),
        ] {
            match result {
                Ok(Ok(())) => {}
                Ok(Err(error)) => eprintln!("appliance-init: {name} mount failed: {error}"),
                Err(_) => eprintln!("appliance-init: {name} mount thread panicked"),
            }
        }
    });
}

fn mount_persistent_storage() -> bool {
    let text = match fs::read_to_string("/etc/appliance/storage.conf") {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return true,
        Err(error) => {
            eprintln!("appliance-init: cannot read storage config: {error}");
            return false;
        }
    };

    let storage_config = match StorageConfig::parse(&text) {
        Ok(config) => config,
        Err(error) => {
            eprintln!("appliance-init: invalid storage config: {error}");
            return false;
        }
    };
    let Some(storage) = storage_config.storage() else {
        return true;
    };
    let required = storage.policy() == StoragePolicy::Required;
    let devices = storage.devices();

    if let Err(error) = fs::create_dir_all("/data") {
        eprintln!("appliance-init: cannot create /data: {error}");
        return !required;
    }

    let mut last_error = None;
    for device in devices {
        if !std::path::Path::new(device).exists() {
            continue;
        }
        match mount_fs(device, "/data", "ext4") {
            Ok(()) => {
                println!("appliance-init: mounted persistent storage {device} at /data");
                mount_persistent_paths();
                return true;
            }
            Err(error) => last_error = Some(format!("{device}: {error}")),
        }
    }

    let reason = last_error.unwrap_or_else(|| {
        format!(
            "no storage device found ({})",
            devices
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>()
                .join(",")
        )
    });
    if required {
        eprintln!("appliance-init: required persistent storage unavailable: {reason}");
        false
    } else {
        eprintln!(
            "appliance-init: persistent storage unavailable; continuing without /data: {reason}"
        );
        true
    }
}

fn read_service_config(
    directory: &std::path::Path,
) -> Result<ServiceConfig, Box<dyn std::error::Error>> {
    let text = fs::read_to_string(directory.join("services.conf"))?;
    let options = match fs::read_to_string(directory.join("service-options.conf")) {
        Ok(options) => options,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(error.into()),
    };
    Ok(ServiceConfig::parse_with_options(&text, &options)?)
}

fn load_services() -> Vec<Service> {
    match read_service_config(std::path::Path::new("/etc/appliance")) {
        Ok(config) if !config.services().is_empty() => {
            config.services().iter().map(Service::from_spec).collect()
        }
        result => {
            if let Err(error) = result {
                eprintln!("appliance-init: invalid service config: {error}");
            }
            vec![Service::new(
                "console",
                "/bin/busybox",
                ["setsid", "/bin/cttyhack", "/init", "--console-login"]
                    .map(String::from)
                    .to_vec(),
                ServicePolicy::Restart,
                ServiceOptions::default(),
            )]
        }
    }
}

unsafe extern "C" {
    fn kill(pid: i32, signal: i32) -> i32;
    fn signal(signal: c_int, handler: usize) -> usize;
    fn sync();
    fn reboot(command: c_int) -> c_int;
}

extern "C" fn request_network_restart(_: c_int) {
    NETWORK_RESTART_REQUESTED.store(true, Ordering::SeqCst);
}

fn enable_network_reload_signal() {
    let _ = fs::remove_file(NETWORK_RELOAD_READY);
    let handler = request_network_restart as *const () as usize;
    let previous = unsafe { signal(SIGUSR1, handler) };
    if previous == SIG_ERR {
        eprintln!("appliance-init: cannot enable network reload signal");
        return;
    }
    if let Err(error) = fs::write(NETWORK_RELOAD_READY, b"enabled\n") {
        eprintln!("appliance-init: cannot publish network reload control: {error}");
        return;
    }
    println!("appliance-init: local network reload control enabled");
}

fn configured_hostname() -> String {
    let hostname = fs::read_to_string("/etc/hostname")
        .unwrap_or_else(|_| "appliance-os".to_owned())
        .trim()
        .to_owned();
    if hostname.is_empty()
        || hostname.len() > 64
        || !hostname
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_.-".contains(&byte))
    {
        eprintln!("appliance-init: invalid /etc/hostname; using appliance-os");
        "appliance-os".to_owned()
    } else {
        hostname
    }
}

fn handle_control_requests(
    services: &mut [Service],
    journal: &mut journal::Journal,
    access: Option<&access::Access>,
) {
    if !NETWORK_RESTART_REQUESTED.swap(false, Ordering::SeqCst) {
        return;
    }
    if !network_reload_allowed(access) {
        return;
    }
    let Some(service) = services
        .iter_mut()
        .find(|service| service.name == "network")
    else {
        eprintln!("appliance-init: network reload requested but no network service is configured");
        return;
    };
    service.request("restart", journal);
}

fn network_reload_allowed(access: Option<&access::Access>) -> bool {
    access.is_some_and(|access| {
        access.allows(
            0,
            &Operation::ServiceControl(ServiceAction::Restart, "network"),
        )
    })
}

extern "C" fn request_poweroff(_: c_int) {
    SHUTDOWN.store(1, Ordering::SeqCst);
}
extern "C" fn request_reboot(_: c_int) {
    SHUTDOWN.store(2, Ordering::SeqCst);
}
fn shutdown_services(services: &mut [Service], mode: usize, journal: &mut journal::Journal) -> ! {
    use appliance_sdk::observe::Severity;
    println!("appliance-init: stopping services before shutdown");
    journal.event(None, Severity::Info, "shutdown requested");
    let mut layers = dependency_layers(
        services
            .iter()
            .map(|s| (s.name.as_str(), s.options.after.as_slice())),
    )
    .unwrap_or_else(|_| vec![(0..services.len()).collect()]);
    layers.reverse();
    let deadline = Instant::now() + Duration::from_secs(10);
    for batch in &layers {
        for &index in batch {
            if services[index].group().is_some() {
                journal.event(Some(&services[index].name), Severity::Info, "shutdown stop");
                services[index].shutdown();
            }
        }
        let grace = deadline.min(Instant::now() + Duration::from_secs(5));
        while Instant::now() < grace && batch.iter().any(|index| services[*index].group().is_some())
        {
            supervision::reap(services, journal);
            for service in services.iter_mut() {
                service.poll_shutdown(Instant::now(), journal);
            }
            thread::sleep(Duration::from_millis(25));
        }
        for &index in batch {
            if let Some(pid) = services[index].group() {
                supervision::signal_group(pid, libc::SIGKILL);
                journal.event(
                    Some(&services[index].name),
                    Severity::Warning,
                    "shutdown forced stop",
                );
            }
        }
    }
    let deadline = Instant::now() + Duration::from_secs(1);
    while Instant::now() < deadline && services.iter().any(|service| service.group().is_some()) {
        supervision::reap(services, journal);
        for service in services.iter_mut() {
            service.poll_shutdown(Instant::now(), journal);
        }
        thread::sleep(Duration::from_millis(25));
    }
    for service in services.iter_mut() {
        service.close_output(journal);
    }
    journal.close();
    unsafe {
        sync();
    }
    if STORAGE_MOUNTED.load(Ordering::SeqCst) {
        match mount_with_flags("none", "/data", "ext4", MS_REMOUNT | MS_RDONLY) {
            Ok(()) => println!("appliance-init: persistent storage remounted read-only"),
            Err(error) => {
                eprintln!("appliance-init: cannot remount persistent storage read-only: {error}")
            }
        }
    }
    unsafe {
        reboot(if mode == 1 { 0x4321fedc } else { 0x01234567 });
    }
    eprintln!(
        "appliance-init: reboot syscall returned: {}",
        std::io::Error::last_os_error()
    );
    loop {
        thread::sleep(Duration::from_secs(1));
    }
}

fn open_service_control() -> Option<std::os::unix::net::UnixListener> {
    use std::os::unix::fs::PermissionsExt;
    let result = (|| -> std::io::Result<_> {
        fs::create_dir_all("/run/appliance")?;
        fs::set_permissions("/run/appliance", fs::Permissions::from_mode(0o711))?;
        let _ = fs::remove_file(appliance_sdk::control::SOCKET);
        let listener = std::os::unix::net::UnixListener::bind(appliance_sdk::control::SOCKET)?;
        fs::set_permissions(
            appliance_sdk::control::SOCKET,
            fs::Permissions::from_mode(0o666),
        )?;
        listener.set_nonblocking(true)?;
        Ok(listener)
    })();
    match result {
        Ok(listener) => Some(listener),
        Err(e) => {
            eprintln!("appliance-init: service control unavailable: {e}");
            None
        }
    }
}
fn process_service_control(
    listener: &std::os::unix::net::UnixListener,
    services: &mut [Service],
    access: &mut Option<access::Access>,
    journal: &mut journal::Journal,
    lifecycle: &guest_lifecycle_runtime::Lifecycle,
    installed: Option<&mut installed_boot_runtime::Runtime>,
) {
    use std::io::{Read, Write};
    let mut installed = installed;
    for _ in 0..8 {
        let Ok((mut stream, _)) = listener.accept() else {
            break;
        };
        if stream
            .set_write_timeout(Some(Duration::from_millis(100)))
            .is_err()
        {
            continue;
        }
        let Ok(uid) = access::peer_uid(&stream) else {
            continue;
        };
        let permission = if uid == 0 {
            Permission::Root
        } else {
            access
                .as_ref()
                .map_or(Permission::Denied, |access| access.permission(uid))
        };
        if permission == Permission::Denied {
            let _ = stream.write_all(b"ERR access denied\n");
            continue;
        }
        let mut buffer = access::Request(
            [0; appliance_sdk::access::PASSWORD_HEADER.len()
                + 2
                + 2 * appliance_sdk::access::MAX_PASSWORD],
        );
        let bytes = &mut buffer.0;
        let mut length = 0;
        let deadline = Instant::now() + Duration::from_millis(100);
        while length < bytes.len() {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() || stream.set_read_timeout(Some(remaining)).is_err() {
                break;
            }
            match stream.read(&mut bytes[length..]) {
                Ok(0) | Err(_) => break,
                Ok(count) => {
                    length += count;
                    if bytes[..length].contains(&b'\n') {
                        break;
                    }
                }
            }
        }
        let Some(end) = bytes[..length].iter().position(|byte| *byte == b'\n') else {
            let _ = stream.write_all(b"ERR incomplete request\n");
            continue;
        };
        if &bytes[..=end] == appliance_sdk::access::PASSWORD_HEADER {
            if !access
                .as_ref()
                .is_some_and(|access| access.allows(uid, &Operation::Password))
            {
                let _ = stream
                    .write_all(b"ERR password change requires an active enrolled login account\n");
                continue;
            }
            let result = access
                .as_mut()
                .ok_or_else(|| std::io::Error::other("guest access unavailable"))
                .and_then(|access| {
                    let (current, replacement) =
                        access::rotation_payload(&mut stream, &mut buffer, length, deadline)?;
                    access.rotate(uid, current, replacement)
                });
            match result {
                Ok(()) => {
                    let _ = stream.write_all(b"OK v1 accepted\n");
                }
                Err(error) => {
                    let _ = writeln!(stream, "ERR {error}");
                }
            }
            continue;
        }
        if length != end + 1 {
            let _ = stream.write_all(b"ERR extra data after request\n");
            continue;
        }
        let result = std::str::from_utf8(&bytes[..end])
            .map_err(|_| std::io::Error::other("invalid request"))
            .and_then(Operation::parse)
            .and_then(|operation| {
                let allowed = access.as_ref().map_or_else(
                    || !operation.is_management_mutation() && operation.allowed_by_role(permission),
                    |access| access.allows(uid, &operation),
                );
                if !allowed {
                    return Err(std::io::Error::other("access denied"));
                }
                dispatch_control(
                    operation,
                    uid,
                    services,
                    access,
                    journal,
                    lifecycle,
                    installed.as_deref_mut(),
                )
            });
        match result {
            Ok(reply) => {
                let _ = stream.write_all(reply.as_bytes());
            }
            Err(error) => {
                let _ = writeln!(stream, "ERR {error}");
            }
        }
    }
}

fn dispatch_control(
    operation: Operation<'_>,
    uid: u32,
    services: &mut [Service],
    access: &mut Option<access::Access>,
    journal: &mut journal::Journal,
    lifecycle: &guest_lifecycle_runtime::Lifecycle,
    installed: Option<&mut installed_boot_runtime::Runtime>,
) -> std::io::Result<String> {
    use Operation::*;
    use std::io::Error;

    let unavailable = || Error::other("guest access unavailable");
    let unknown_service = || Error::other("unknown service");
    let update = |installed: Option<&mut installed_boot_runtime::Runtime>, args: &[&str]| {
        installed
            .ok_or_else(|| Error::other("installed boot is required"))?
            .control(args)
            .map_err(Error::other)
    };
    match operation {
        Whoami => Ok(access.as_ref().ok_or_else(unavailable)?.caller(uid)),
        AccountStatus(name) => access.as_ref().ok_or_else(unavailable)?.status(name),
        AccountLock(name, locked) => {
            let access = access.as_mut().ok_or_else(unavailable)?;
            access.set_locked(name, locked)?;
            access.status(name)
        }
        Poweroff => {
            SHUTDOWN.store(1, Ordering::SeqCst);
            Ok("OK v1 accepted\n".into())
        }
        Journal(filter) => journal.query(&filter),
        SystemMetrics => Ok(metrics::system()),
        ServiceMetrics(name) => services
            .iter()
            .find(|service| service.name == name)
            .map(metrics::service)
            .ok_or_else(unknown_service),
        ServiceStatus(name) => {
            let service = services
                .iter()
                .find(|s| s.name == name)
                .ok_or_else(unknown_service)?;
            Ok(format!(
                "OK {} {} {}\n",
                service.name,
                service.pid().unwrap_or(0),
                service.legacy_status()
            ))
        }
        ServiceControl(action, name) => {
            let delegated = access.as_ref().is_some_and(|access| {
                matches!(
                    access.permission(uid),
                    Permission::Login | Permission::Service
                )
            });
            if delegated {
                // A persisted definition may reuse a name or add new dependents.
                let baked = access
                    .as_ref()
                    .and_then(|access| access.baked_service(name));
                let matches_baked = baked.is_some_and(|spec| {
                    services.iter().any(|live| {
                        live.name == name
                            && live.program == spec.program()
                            && live.args == spec.arguments()
                            && live.policy() == spec.policy()
                            && &live.options == spec.options()
                    })
                });
                if !matches_baked
                    || !lifecycle.ready
                    || lifecycle.job_service(name)
                    || services.iter().any(|service| {
                        service
                            .options
                            .after
                            .iter()
                            .any(|dependency| dependency == name)
                    })
                    || installed
                        .as_ref()
                        .is_some_and(|runtime| runtime.requires_service(name))
                {
                    return Err(Error::other("access denied"));
                }
            }
            let service = services
                .iter_mut()
                .find(|s| s.name == name)
                .ok_or_else(unknown_service)?;
            if service.request(action.as_str(), journal) {
                Ok("OK accepted\n".into())
            } else {
                Ok("OK already running\n".into())
            }
        }
        LifecyclePlan => lifecycle.control(&["plan"], services, access, journal),
        LifecycleApply(revision) => {
            lifecycle.control(&["apply", revision], services, access, journal)
        }
        LifecycleRetry(id) => lifecycle.control(&["retry", id], services, access, journal),
        UpdateStatus => update(installed, &["status"]),
        UpdateStage(bundle) => update(installed, &["stage", bundle]),
        UpdateArm => update(installed, &["arm"]),
        UpdateDiscard => update(installed, &["discard"]),
        Password => Err(Error::other("password rotation requires a binary frame")),
    }
}

fn supervise(
    mut services: Vec<Service>,
    mut access: Option<access::Access>,
    mut journal: journal::Journal,
    lifecycle: guest_lifecycle_runtime::Lifecycle,
    mut installed: Option<installed_boot_runtime::Runtime>,
    installed_health: bool,
) -> ! {
    let control = open_service_control();
    let mut power = power::PowerButton::new();
    journal.event(
        None,
        appliance_sdk::observe::Severity::Info,
        "service supervisor started",
    );
    unsafe {
        signal(12, request_poweroff as *const () as usize);
        signal(15, request_reboot as *const () as usize);
        signal(2, request_reboot as *const () as usize);
    }
    loop {
        if power.pressed() {
            println!("appliance-init: ACPI power button pressed");
            SHUTDOWN.store(1, Ordering::SeqCst);
        }
        if let Some(listener) = &control {
            process_service_control(
                listener,
                &mut services,
                &mut access,
                &mut journal,
                &lifecycle,
                installed.as_mut(),
            );
        }
        handle_control_requests(&mut services, &mut journal, access.as_ref());
        supervision::reap(&mut services, &mut journal);
        for service in &mut services {
            service.poll(Instant::now(), &mut journal);
        }
        let shutdown = SHUTDOWN.load(Ordering::SeqCst);
        if shutdown != 0 {
            shutdown_services(&mut services, shutdown, &mut journal);
        }
        if let Some(runtime) = &mut installed {
            runtime.check_health(installed_health, lifecycle.ready, &services);
        }
        supervision::schedule(&mut services, &mut journal);
        thread::sleep(Duration::from_millis(50));
    }
}

fn main() {
    let mut argv = std::env::args_os();
    let invoked = argv.next().unwrap_or_default();
    let args: Vec<String> = argv.map(|arg| arg.to_string_lossy().into_owned()).collect();
    let entry = std::path::Path::new(&invoked)
        .file_name()
        .and_then(std::ffi::OsStr::to_str);
    let subcommand = match entry {
        Some("appliance-access") => Some(access::command(&args)),
        Some("appliance-observe") => Some(observe_cli(&args)),
        Some("appliance-update-control") => Some(installed_boot_runtime::command(&args)),
        Some("appliance-login") => Some(access::login(&args)),
        Some("appliance-session" | "-appliance-session") => Some(access::session()),
        _ => None,
    };
    if let Some(result) = subcommand {
        if let Err(error) = result {
            eprintln!("{}: {error}", entry.unwrap());
            std::process::exit(1);
        }
        return;
    }
    if let [action, directory] = args.as_slice()
        && action == "--validate-services"
    {
        if let Err(error) = read_service_config(std::path::Path::new(directory)) {
            eprintln!("invalid guest service configuration: {error}");
            std::process::exit(1);
        }
        return;
    }
    if let [action, config] = args.as_slice()
        && action == "--validate-installed-coordinator"
    {
        match installed_boot_runtime::validate_coordinator(std::path::Path::new(config)) {
            Ok(schema) => println!("{schema}"),
            Err(error) => {
                eprintln!("invalid installed coordinator: {error}");
                std::process::exit(1);
            }
        }
        return;
    }
    if let [action, root] = args.as_slice()
        && action == "--validate-guest-lifecycle"
    {
        let root = std::path::Path::new(root);
        let result = appliance_init::guest_lifecycle::GuestManifest::load(root)
            .and_then(|manifest| {
                manifest.ok_or_else(|| std::io::Error::other("guest lifecycle manifest missing"))
            })
            .and_then(|manifest| manifest.validate_assembled(root));
        if let Err(error) = result {
            eprintln!("invalid guest lifecycle: {error}");
            std::process::exit(1);
        }
        return;
    }
    if let [action, root] = args.as_slice()
        && action == "--validate-runtime-permissions"
    {
        if let Err(error) =
            access::runtime_permissions::Policy::validate_assembled(std::path::Path::new(root))
        {
            eprintln!("invalid runtime permissions: {error}");
            std::process::exit(1);
        }
        return;
    }
    if args == ["--console-login"] {
        if let Err(error) = access::console() {
            eprintln!("appliance-init: console login failed: {error}");
            std::process::exit(1);
        }
        return;
    }
    if dev_exec::is_broker(&args) {
        if let Err(error) = dev_exec::serve() {
            eprintln!("appliance-init: guest exec: {error}");
            std::process::exit(1);
        }
        return;
    }
    let installed_fd = match args.as_slice() {
        [flag, fd] if flag == "--installed-fd" => Some(fd.parse::<i32>().unwrap_or(-1)),
        _ => None,
    };
    if !args.is_empty() && installed_fd.is_none() {
        if let Err(error) = network::command(&args) {
            eprintln!("appliance-net: {error}");
            std::process::exit(1);
        }
        return;
    }

    if std::process::id() != 1 {
        eprintln!(
            "appliance-init must run as PID 1 inside the guest; use appliance to build or run a VM"
        );
        std::process::exit(1);
    }

    let init_started = Instant::now();
    println!("appliance-init: starting Appliance OS {VERSION}");
    let mounts_started = Instant::now();
    mount_virtual_filesystems();
    println!(
        "appliance-init: virtual filesystem setup took {:.2}s",
        mounts_started.elapsed().as_secs_f64()
    );
    if installed_fd.is_none() && installed_boot_runtime::is_coordinator() {
        installed_boot_runtime::coordinate();
    }
    let installed = installed_fd.map(|fd| {
        installed_boot_runtime::Runtime::from_receipt(fd)
            .unwrap_or_else(|error| installed_boot_runtime::rescue(&error.to_string()))
    });
    if let Err(error) = network::bring_up_loopback() {
        eprintln!("appliance-init: cannot bring up loopback: {error}");
    }
    let storage_started = Instant::now();
    let storage_ready = if let Some(runtime) = &installed {
        if let Err(error) = runtime.mount_data() {
            installed_boot_runtime::rescue(&error.to_string());
        }
        if !mount_persistent_paths() {
            installed_boot_runtime::rescue("persistent path initialization failed");
        }
        true
    } else {
        mount_persistent_storage()
    };
    println!(
        "appliance-init: storage setup took {:.2}s",
        storage_started.elapsed().as_secs_f64()
    );
    let mut journal = journal::Journal::open();
    journal.event(
        None,
        appliance_sdk::observe::Severity::Info,
        &format!(
            "Appliance init {VERSION}; persistent storage {}",
            if STORAGE_MOUNTED.load(Ordering::SeqCst) {
                "mounted"
            } else {
                "unavailable"
            },
        ),
    );
    let mut access = match access::identity(&configured_hostname()).and_then(|spec| {
        fs::write("/proc/sys/kernel/hostname", &spec.hostname)?;
        access::Access::initialize(spec, STORAGE_MOUNTED.load(Ordering::SeqCst))
    }) {
        Ok(access) => Some(access),
        Err(error) => {
            eprintln!("appliance-init: guest access disabled: {error}");
            journal.event(
                None,
                appliance_sdk::observe::Severity::Error,
                "guest access initialization failed",
            );
            None
        }
    };
    let enrollment_ready = match fs::read_to_string("/proc/cmdline") {
        Ok(cmdline) => cmdline
            .split_ascii_whitespace()
            .find_map(|arg| arg.strip_prefix("appliance.enroll="))
            .is_none_or(|name| {
                access.as_mut().is_some_and(|access| {
                    if let Err(error) = access.enroll(name) {
                        eprintln!("appliance-init: enrollment failed: {error}");
                        false
                    } else {
                        true
                    }
                })
            }),
        Err(_) => false,
    };

    let migrations_ready = if installed.is_some() {
        true
    } else if storage_ready {
        match run_data_migrations() {
            Ok(()) => true,
            Err(e) => {
                eprintln!("appliance-init: migration failed; entering rescue: {e}");
                journal.event(
                    None,
                    appliance_sdk::observe::Severity::Error,
                    "migration failed; entering rescue",
                );
                false
            }
        }
    } else {
        false
    };
    let lifecycle = guest_lifecycle_runtime::Lifecycle::boot(
        storage_ready && migrations_ready && access.is_some() && enrollment_ready,
        STORAGE_MOUNTED.load(Ordering::SeqCst),
        &mut journal,
    );
    println!(
        "appliance-init: service manager starts {:.2}s after init",
        init_started.elapsed().as_secs_f64()
    );
    let mut services = if storage_ready && migrations_ready {
        load_services()
    } else {
        load_services()
            .into_iter()
            .filter(|s| s.name == "console")
            .collect()
    };
    if !lifecycle.ready {
        let config = read_service_config(std::path::Path::new("/etc/appliance")).ok();
        services.retain(|service| {
            service.name == "console"
                || config.as_ref().is_some_and(|config| {
                    appliance_init::guest_lifecycle::protects_access(config, &service.name)
                })
        });
    }
    services.retain(|service| {
        !lifecycle.job_service(&service.name) && (service.name != "console" || access.is_some())
    });
    if lifecycle.ready {
        for service in &mut services {
            service
                .options
                .after
                .retain(|dependency| !lifecycle.job_service(dependency));
        }
    }
    // Old disks may contain the pre-authentication root console definition.
    if let Some(console) = services
        .iter_mut()
        .find(|service| service.name == "console")
    {
        console.program = "/bin/busybox".into();
        console.args = ["setsid", "/bin/cttyhack", "/init", "--console-login"]
            .map(String::from)
            .to_vec();
        console.options = ServiceOptions::default();
        *console = Service::new(
            "console",
            &console.program,
            std::mem::take(&mut console.args),
            ServicePolicy::Restart,
            ServiceOptions::default(),
        );
    }
    if services.iter().any(|service| service.name == "network")
        && network_reload_allowed(access.as_ref())
    {
        enable_network_reload_signal();
    }
    if STORAGE_MOUNTED.load(Ordering::SeqCst)
        && migrations_ready
        && lifecycle.ready
        && dev_exec::enabled()
    {
        services.push(Service::new(
            "@guest-exec",
            "/init",
            vec![dev_exec::BROKER.into()],
            ServicePolicy::Once,
            ServiceOptions::default(),
        ));
    }
    let installed_health = storage_ready
        && STORAGE_MOUNTED.load(Ordering::SeqCst)
        && access.is_some()
        && enrollment_ready;
    supervise(
        services,
        access,
        journal,
        lifecycle,
        installed,
        installed_health,
    );
}

fn observe_cli(args: &[String]) -> std::io::Result<()> {
    use appliance_sdk::observe::{self, JournalFilter, Severity};
    match args {
        [command, system] if command == "metrics" && system == "system" => {
            println!("{:#?}", observe::system_metrics()?);
        }
        [command, kind, service] if command == "metrics" && kind == "service" => {
            println!("{:#?}", observe::service_metrics(service)?);
        }
        [command, options @ ..] if command == "journal" => {
            let mut filter = JournalFilter::default();
            let mut pairs = options.chunks_exact(2);
            let bad = || {
                std::io::Error::other(
                    "use --service NAME, --severity info|warn|error, --since UNIX_MS or --limit COUNT",
                )
            };
            for pair in &mut pairs {
                let [key, value] = pair else { unreachable!() };
                match key.as_str() {
                    "--service" => filter.service = Some(value.to_owned()),
                    "--severity" => {
                        filter.minimum_severity = Some(Severity::parse(value).ok_or_else(bad)?)
                    }
                    "--since" => filter.since_ms = Some(value.parse().map_err(|_| bad())?),
                    "--limit" => filter.limit = value.parse().map_err(|_| bad())?,
                    _ => return Err(bad()),
                }
            }
            if !pairs.remainder().is_empty() {
                return Err(bad());
            }
            for record in observe::journal(&filter)? {
                println!(
                    "{} {} {} {} {:?}",
                    record.timestamp_ms,
                    record.severity.token(),
                    record.stream.token(),
                    record.service.as_deref().unwrap_or("-"),
                    record.message
                );
            }
        }
        _ => {
            return Err(std::io::Error::other(
                "usage: appliance-observe journal [FILTERS] | metrics system | metrics service NAME",
            ));
        }
    }
    Ok(())
}
