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

use appliance_sdk::{ServiceConfig, ServiceOptions, ServicePolicy, StorageConfig, StoragePolicy};

mod access;
mod dev_exec;
mod network;
mod power;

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

fn mount_persistent_paths() {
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
            eprintln!("appliance-init: cannot persist {target} from {source}: {error}");
        } else {
            println!("appliance-init: persistent {target} backed by {source}");
        }
    }

    mount_application_data();
    let config_dir = "/data/etc/appliance";
    if let Err(error) = fs::create_dir_all(config_dir) {
        eprintln!("appliance-init: cannot create persistent config directory: {error}");
        return;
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
            eprintln!("appliance-init: cannot seed persistent {name}: {error}");
            continue;
        }
        if let Err(error) = bind_mount(&source, &target) {
            eprintln!("appliance-init: cannot persist {target}: {error}");
        } else {
            println!("appliance-init: persistent {target} backed by {source}");
        }
    }
}

fn mount_application_data() {
    // Runtime uses the same path validation as image generation.
    let text = fs::read_to_string("/etc/appliance/persistent.conf").unwrap_or_default();
    let mut spec = appliance_sdk::ApplianceSpec::new("validate");
    for path in text.lines().filter(|l| !l.is_empty()) {
        spec = spec.persistent_directory(path);
    }
    if let Err(e) = spec.validate() {
        eprintln!("appliance-init: invalid persistent paths: {e}");
        return;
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
            eprintln!("appliance-init: cannot persist {target}: {e}");
        }
    }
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

struct Service {
    name: String,
    program: String,
    args: Vec<String>,
    restart: bool,
    cleanup_network: bool,
    finished: bool,
    child_pid: Option<i32>,
    retry_at: Instant,
    options: ServiceOptions,
    succeeded: bool,
    configured_restart: bool,
    stop_deadline: Option<Instant>,
    requested_restart: bool,
    stopping_group: Option<i32>,
    started_at: Instant,
}

fn load_services() -> Vec<Service> {
    let text = fs::read_to_string("/etc/appliance/services.conf").unwrap_or_default();
    let options = fs::read_to_string("/etc/appliance/service-options.conf").unwrap_or_default();
    let mut services = match ServiceConfig::parse_with_options(&text, &options) {
        Ok(config) => config
            .services()
            .iter()
            .map(|service| Service {
                name: service.name().to_owned(),
                restart: service.policy() == ServicePolicy::Restart,
                cleanup_network: false,
                program: service.program().to_owned(),
                args: service.arguments().to_vec(),
                finished: false,
                child_pid: None,
                retry_at: Instant::now(),
                options: service.options().clone(),
                succeeded: false,
                configured_restart: service.policy() == ServicePolicy::Restart,
                stop_deadline: None,
                requested_restart: false,
                stopping_group: None,
                started_at: Instant::now(),
            })
            .collect(),
        Err(error) => {
            eprintln!("appliance-init: invalid service config: {error}");
            Vec::new()
        }
    };
    if services.is_empty() {
        services.push(Service {
            name: "console".into(),
            restart: true,
            cleanup_network: false,
            program: "/bin/busybox".into(),
            args: vec![
                "setsid".into(),
                "/bin/cttyhack".into(),
                "/init".into(),
                "--console-login".into(),
            ],
            finished: false,
            child_pid: None,
            retry_at: Instant::now(),
            options: ServiceOptions::default(),
            succeeded: false,
            configured_restart: true,
            stop_deadline: None,
            requested_restart: false,
            stopping_group: None,
            started_at: Instant::now(),
        });
    }
    services
}

const WNOHANG: i32 = 1;
const SIGTERM: i32 = 15;

unsafe extern "C" {
    fn waitpid(pid: i32, status: *mut i32, options: i32) -> i32;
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

fn reap_children(services: &mut [Service]) {
    loop {
        let mut status = 0;
        // PID 1 must reap every child, including orphaned grandchildren.
        let pid = unsafe { waitpid(-1, &mut status, WNOHANG) };
        if pid == 0 {
            break;
        }
        if pid < 0 {
            let error = std::io::Error::last_os_error();
            if error.kind() != std::io::ErrorKind::Interrupted && error.raw_os_error() != Some(10)
            // ECHILD
            {
                eprintln!("appliance-init: waitpid failed: {error}");
            }
            break;
        }

        if let Some(service) = services
            .iter_mut()
            .find(|service| service.child_pid == Some(pid))
        {
            terminate_service_group(pid);
            service.stopping_group = Some(pid);
            if service.stop_deadline.is_none() {
                service.stop_deadline = Some(Instant::now() + Duration::from_secs(5));
            }
            let result = if status & 0x7f == 0 {
                format!("exit status {}", (status >> 8) & 0xff)
            } else {
                format!("signal {}", status & 0x7f)
            };
            println!("appliance-init: service {} exited ({result})", service.name);
            service.child_pid = None;
            service.succeeded = status == 0;
            if service.name == "network" {
                service.cleanup_network = true;
            }
            if service.requested_restart {
                service.requested_restart = false;
                service.finished = false;
                service.retry_at = Instant::now();
            } else if !service.restart {
                service.finished = true;
            } else {
                service.retry_at =
                    Instant::now() + Duration::from_secs(service.options.restart_delay.into());
            }
        } else {
            println!("appliance-init: reaped orphan child pid {pid}");
        }
    }
}

fn terminate_service_group(pid: i32) {
    let result = unsafe { kill(-pid, SIGTERM) };
    if result != 0 {
        let error = std::io::Error::last_os_error();
        if error.raw_os_error() != Some(3) {
            eprintln!("appliance-init: could not stop service process group {pid}: {error}");
        }
    }
}

fn kernel_uptime_seconds() -> Option<f64> {
    fs::read_to_string("/proc/uptime")
        .ok()?
        .split_whitespace()
        .next()?
        .parse()
        .ok()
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

fn handle_control_requests(services: &mut [Service]) {
    if !NETWORK_RESTART_REQUESTED.swap(false, Ordering::SeqCst) {
        return;
    }
    let Some(service) = services
        .iter_mut()
        .find(|service| service.name == "network")
    else {
        eprintln!("appliance-init: network reload requested but no network service is configured");
        return;
    };
    service.restart = true;
    service.finished = false;
    service.cleanup_network = true;
    if let Some(pid) = service.child_pid {
        println!("appliance-init: restarting network service on request");
        terminate_service_group(pid);
        service.stopping_group = Some(pid);
        service.stop_deadline = Some(Instant::now() + Duration::from_secs(5));
    } else {
        service.retry_at = Instant::now();
    }
}

extern "C" fn request_poweroff(_: c_int) {
    SHUTDOWN.store(1, Ordering::SeqCst);
}
extern "C" fn request_reboot(_: c_int) {
    SHUTDOWN.store(2, Ordering::SeqCst);
}
fn shutdown_services(services: &mut [Service], mode: usize) -> ! {
    println!("appliance-init: stopping services before shutdown");
    let groups: Vec<i32> = services
        .iter()
        .flat_map(|service| {
            [service.child_pid, service.stopping_group]
                .into_iter()
                .flatten()
        })
        .collect();
    for service in services.iter_mut() {
        service.restart = false;
        service.requested_restart = false;
        if let Some(pid) = service.child_pid {
            terminate_service_group(pid);
        }
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    while groups.iter().any(|pid| unsafe { kill(-*pid, 0) } == 0) && Instant::now() < deadline {
        reap_children(services);
        thread::sleep(Duration::from_millis(50));
    }
    for pid in &groups {
        unsafe {
            kill(-*pid, 9);
        }
    }
    // Reap killed descendants before the final sync so they cannot still write.
    let deadline = Instant::now() + Duration::from_secs(1);
    while groups.iter().any(|pid| unsafe { kill(-*pid, 0) } == 0) && Instant::now() < deadline {
        reap_children(services);
        thread::sleep(Duration::from_millis(25));
    }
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
) {
    use access::Permission;
    use std::io::{Read, Write};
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
        let administrator = matches!(permission, Permission::Root | Permission::Administrator);
        let mut bytes = [0u8; 256];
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
        let Ok(request) = std::str::from_utf8(&bytes[..end]) else {
            let _ = stream.write_all(b"ERR invalid request\n");
            continue;
        };
        let fields: Vec<_> = request.split_whitespace().collect();
        if fields.first() == Some(&"v1") {
            let response = match (access.as_mut(), fields.as_slice()) {
                (Some(access), ["v1", "whoami"]) => Ok(access.caller(uid)),
                (_, ["v1", "poweroff"]) if administrator => {
                    SHUTDOWN.store(1, Ordering::SeqCst);
                    Ok("OK v1 accepted\n".into())
                }
                (Some(access), ["v1", "account", action, name]) if administrator => match *action {
                    "status" => access.status(name),
                    "lock" | "unlock" => access
                        .set_locked(name, *action == "lock")
                        .and_then(|()| access.status(name)),
                    _ => Err(std::io::Error::other("unknown account operation")),
                },
                _ => Err(std::io::Error::other("access denied or unknown operation")),
            };
            match response {
                Ok(reply) => {
                    let _ = stream.write_all(reply.as_bytes());
                }
                Err(error) => {
                    let _ = writeln!(stream, "ERR {error}");
                }
            }
            continue;
        }
        if fields.len() != 2 {
            let _ = stream.write_all(b"ERR expected action and service\n");
            continue;
        }
        if !administrator
            || (permission != Permission::Root
                && matches!(fields[1], "console" | "network" | "@guest-exec")
                && fields[0] != "status")
        {
            let _ = stream.write_all(b"ERR access denied\n");
            continue;
        }
        let Some(service) = services.iter_mut().find(|s| s.name == fields[1]) else {
            let _ = stream.write_all(b"ERR unknown service\n");
            continue;
        };
        match fields[0] {
            "status" => {
                let _ = writeln!(
                    stream,
                    "OK {} {} {}",
                    service.name,
                    service.child_pid.unwrap_or(0),
                    if service.child_pid.is_some() {
                        "running"
                    } else if service.finished {
                        "stopped"
                    } else {
                        "waiting"
                    }
                );
            }
            "start" | "stop" | "restart" => {
                if fields[0] == "start" && service.child_pid.is_some() {
                    let _ = stream.write_all(b"OK already running\n");
                    continue;
                }
                service.restart = fields[0] != "stop" && service.configured_restart;
                service.requested_restart = fields[0] == "restart" && service.child_pid.is_some();
                service.finished = fields[0] == "stop";
                service.succeeded = false;
                if service.name == "network" {
                    service.cleanup_network = true;
                }
                if let Some(pid) = service.child_pid {
                    terminate_service_group(pid);
                    service.stopping_group = Some(pid);
                    service.stop_deadline = Some(Instant::now() + Duration::from_secs(5));
                } else {
                    service.retry_at = Instant::now();
                }
                let _ = stream.write_all(b"OK accepted\n");
            }
            _ => {
                let _ = stream.write_all(b"ERR unknown action\n");
            }
        }
    }
}

fn supervise(mut services: Vec<Service>, mut access: Option<access::Access>) -> ! {
    let control = open_service_control();
    let mut power = power::PowerButton::new();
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
        let shutdown = SHUTDOWN.load(Ordering::SeqCst);
        if shutdown != 0 {
            shutdown_services(&mut services, shutdown);
        }
        if let Some(listener) = &control {
            process_service_control(listener, &mut services, &mut access);
        }
        handle_control_requests(&mut services);
        reap_children(&mut services);
        let mut running = 0;
        let ready: Vec<String> = services
            .iter()
            .filter(|s| {
                (s.child_pid.is_some()
                    && s.stopping_group.is_none()
                    && s.options
                        .ready_file
                        .as_ref()
                        .is_none_or(|p| std::path::Path::new(p).exists()))
                    || (s.finished && s.succeeded)
            })
            .map(|s| s.name.clone())
            .collect();
        for service in &mut services {
            if service.stopping_group.is_none()
                && service.options.readiness_timeout > 0
                && service
                    .options
                    .ready_file
                    .as_ref()
                    .is_some_and(|p| !std::path::Path::new(p).exists())
                && service.started_at.elapsed()
                    >= Duration::from_secs(service.options.readiness_timeout.into())
                && let Some(pid) = service.child_pid
            {
                eprintln!("appliance-init: readiness timed out for {}", service.name);
                terminate_service_group(pid);
                service.stopping_group = Some(pid);
                service.stop_deadline = Some(Instant::now() + Duration::from_secs(5));
            }
            if let Some(group) = service.stopping_group {
                let alive = unsafe { kill(-group, 0) } == 0;
                if alive {
                    if service
                        .stop_deadline
                        .is_some_and(|deadline| Instant::now() >= deadline)
                    {
                        unsafe {
                            kill(-group, 9);
                        }
                    }
                    continue;
                }
                service.stopping_group = None;
                service.stop_deadline = None;
            }
            if let Some(pid) = service.child_pid {
                if service
                    .stop_deadline
                    .is_some_and(|deadline| Instant::now() >= deadline)
                {
                    unsafe {
                        kill(-pid, 9);
                    }
                    service.stop_deadline = None;
                }
                running += 1;
                continue;
            }
            if !service.options.after.iter().all(|d| ready.contains(d)) {
                continue;
            }
            if !service.finished && Instant::now() >= service.retry_at {
                let mut command = Command::new(&service.program);
                if let Some((uid, gid)) = service.options.identity {
                    command.uid(uid).gid(gid);
                }
                // The console's `setsid` applet must create its own session.
                // Making that process a group leader first forces setsid to fork.
                if service.args.first().is_none_or(|arg| arg != "setsid") {
                    command.process_group(0);
                }
                if service.name == "console" {
                    command
                        .current_dir("/root")
                        .env("HOME", "/root")
                        .env("PWD", "/root");
                }
                if let Some(directory) = &service.options.directory {
                    command.current_dir(directory);
                }
                if let Some(path) = &service.options.ready_file {
                    let _ = fs::remove_file(path);
                }
                let cleanup_network = service.name == "network" && service.cleanup_network;
                if cleanup_network {
                    command.env("APPLIANCE_NETWORK_RELOAD", "1");
                }
                command
                    .args(&service.args)
                    .env("PATH", DEFAULT_PATH)
                    .env("PS1", "appliance:${PWD}# ")
                    .env("TERM", "linux")
                    .stdin(Stdio::inherit())
                    .stdout(Stdio::inherit())
                    .stderr(Stdio::inherit());
                command.envs(service.options.environment.iter().map(|(k, v)| (k, v)));
                if let Some(path) = &service.options.log_file {
                    let result = (|| -> std::io::Result<std::fs::File> {
                        if let Some(parent) = std::path::Path::new(path).parent() {
                            fs::create_dir_all(parent)?;
                        }
                        fs::OpenOptions::new().create(true).append(true).open(path)
                    })();
                    match result {
                        Ok(file) => match file.try_clone() {
                            Ok(error_file) => {
                                command.stdout(file).stderr(error_file).stdin(Stdio::null());
                            }
                            Err(e) => {
                                eprintln!("appliance-init: log clone failed: {e}");
                                service.retry_at = Instant::now() + Duration::from_secs(1);
                                continue;
                            }
                        },
                        Err(e) => {
                            eprintln!("appliance-init: log open failed for {}: {e}", service.name);
                            service.retry_at = Instant::now() + Duration::from_secs(1);
                            continue;
                        }
                    }
                }
                let is_console = service.name == "console";
                if is_console {
                    if let Some(uptime) = kernel_uptime_seconds() {
                        println!(
                            "appliance-init: launching console {:.2}s after kernel boot",
                            uptime
                        );
                    } else {
                        println!("appliance-init: launching console");
                    }
                }
                match command.spawn() {
                    Ok(child) => {
                        if cleanup_network {
                            service.cleanup_network = false;
                        }
                        if !is_console {
                            println!("appliance-init: started service {}", service.name);
                        }
                        service.child_pid = Some(child.id() as i32);
                        service.started_at = Instant::now();
                        running += 1;
                    }
                    Err(error) => {
                        eprintln!("appliance-init: start {} failed: {error}", service.name);
                        service.retry_at = Instant::now()
                            + Duration::from_secs(service.options.restart_delay.into());
                    }
                }
            }
        }
        if running == 0 {
            thread::sleep(Duration::from_secs(1));
        } else {
            thread::sleep(Duration::from_millis(100));
        }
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
    if !args.is_empty() {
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
    if let Err(error) = network::bring_up_loopback() {
        eprintln!("appliance-init: cannot bring up loopback: {error}");
    }
    let storage_started = Instant::now();
    let storage_ready = mount_persistent_storage();
    println!(
        "appliance-init: storage setup took {:.2}s",
        storage_started.elapsed().as_secs_f64()
    );
    let mut access = match access::identity(&configured_hostname()).and_then(|spec| {
        fs::write("/proc/sys/kernel/hostname", &spec.hostname)?;
        access::Access::initialize(spec, STORAGE_MOUNTED.load(Ordering::SeqCst))
    }) {
        Ok(access) => Some(access),
        Err(error) => {
            eprintln!("appliance-init: guest access disabled: {error}");
            None
        }
    };
    if let Some(access) = &mut access
        && let Ok(cmdline) = fs::read_to_string("/proc/cmdline")
        && let Some(name) = cmdline
            .split_ascii_whitespace()
            .find_map(|arg| arg.strip_prefix("appliance.enroll="))
        && let Err(error) = access.enroll(name)
    {
        eprintln!("appliance-init: enrollment failed: {error}");
    }

    let migrations_ready = if storage_ready {
        match run_data_migrations() {
            Ok(()) => true,
            Err(e) => {
                eprintln!("appliance-init: migration failed; entering rescue: {e}");
                false
            }
        }
    } else {
        false
    };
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
    services.retain(|service| service.name != "console" || access.is_some());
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
        console.restart = true;
        console.configured_restart = true;
    }
    if services.iter().any(|service| service.name == "network") {
        enable_network_reload_signal();
    }
    if STORAGE_MOUNTED.load(Ordering::SeqCst) && migrations_ready && dev_exec::enabled() {
        let now = Instant::now();
        services.push(Service {
            name: "@guest-exec".into(),
            program: "/init".into(),
            args: vec![dev_exec::BROKER.into()],
            restart: false,
            cleanup_network: false,
            finished: false,
            child_pid: None,
            retry_at: now,
            options: ServiceOptions::default(),
            succeeded: false,
            configured_restart: false,
            stop_deadline: None,
            requested_restart: false,
            stopping_group: None,
            started_at: now,
        });
    }
    supervise(services, access);
}
