use crate::journal::{self, Journal};
use appliance_sdk::{
    ServiceOptions, ServicePolicy, ServiceSpec,
    observe::{Phase, Severity, Stream},
};
use std::{
    ffi::CString,
    fs::{self, File},
    io::{self, Read, Write},
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::process::CommandExt,
    },
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

const GRACE: Duration = Duration::from_secs(5);
const STABLE: Duration = Duration::from_secs(30);
const START_LIMIT: usize = 8;
const START_LEASE: Duration = Duration::from_secs(30);
const LEGACY_LOG_BYTES: u64 = 1024 * 1024;

pub struct Service {
    pub name: String,
    pub program: String,
    pub args: Vec<String>,
    pub options: ServiceOptions,
    policy: ServicePolicy,
    enabled: bool,
    state: Phase,
    child: Option<i32>,
    stop: Option<Stop>,
    cleanup_network: bool,
    manual_restart: bool,
    retry_at: Instant,
    started_at: Option<Instant>,
    ever_ready: bool,
    ready_since: Option<Instant>,
    unhealthy_since: Option<Instant>,
    failures: u32,
    starts: u64,
    fault: bool,
    output: Option<Capture>,
}

struct Stop {
    group: i32,
    deadline: Instant,
    killed: bool,
}

impl Service {
    pub fn new(
        name: impl Into<String>,
        program: impl Into<String>,
        args: Vec<String>,
        policy: ServicePolicy,
        options: ServiceOptions,
    ) -> Self {
        Self {
            name: name.into(),
            program: program.into(),
            args,
            options,
            policy,
            enabled: true,
            state: Phase::Waiting,
            child: None,
            stop: None,
            cleanup_network: false,
            manual_restart: false,
            retry_at: Instant::now(),
            started_at: None,
            ever_ready: false,
            ready_since: None,
            unhealthy_since: None,
            failures: 0,
            starts: 0,
            fault: false,
            output: None,
        }
    }
    pub fn from_spec(spec: &ServiceSpec) -> Self {
        Self::new(
            spec.name(),
            spec.program(),
            spec.arguments().to_vec(),
            spec.policy(),
            spec.options().clone(),
        )
    }
    pub fn policy(&self) -> ServicePolicy {
        self.policy
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }

    pub fn pid(&self) -> Option<i32> {
        self.child
    }
    pub fn group(&self) -> Option<i32> {
        self.child
            .or_else(|| self.stop.as_ref().map(|stop| stop.group))
    }
    pub fn phase(&self) -> Phase {
        if self.stop.is_some() {
            Phase::Stopping
        } else {
            self.state
        }
    }
    pub fn installation_ready(&self) -> bool {
        self.phase() == Phase::Ready
            && self
                .options
                .health_file
                .as_ref()
                .is_some_and(|path| path.starts_with("/run/"))
    }

    pub fn restarts(&self) -> u64 {
        self.starts.saturating_sub(1)
    }
    pub fn uptime_ms(&self) -> Option<u64> {
        self.child
            .and(self.started_at)
            .map(|time| time.elapsed().as_millis() as u64)
    }
    pub fn legacy_status(&self) -> &'static str {
        match self.phase() {
            Phase::Succeeded | Phase::Failed | Phase::Stopped => "stopped",
            _ if self.child.is_some() => "running",
            _ => "waiting",
        }
    }
    pub fn request(&mut self, operation: &str, journal: &mut Journal) -> bool {
        if operation == "start" && self.child.is_some() && self.stop.is_none() {
            return false;
        }
        let now = Instant::now();
        self.enabled = operation != "stop";
        self.manual_restart = self.enabled && self.child.is_some();
        self.failures = 0;
        self.retry_at = now;
        self.state = if self.enabled {
            Phase::Waiting
        } else {
            Phase::Stopped
        };
        if self.name == "network" {
            self.cleanup_network = true;
        }
        if let Some(group) = self.child {
            self.terminate(group, now);
        }
        journal.event(
            Some(&self.name),
            Severity::Info,
            &format!("{operation} requested"),
        );
        true
    }
    pub fn shutdown(&mut self) {
        self.enabled = false;
        self.manual_restart = false;
        if let Some(pid) = self.child {
            self.terminate(pid, Instant::now());
        }
    }
    fn terminate(&mut self, group: i32, now: Instant) {
        if self.stop.is_none() {
            signal_group(group, libc::SIGTERM);
            self.stop = Some(Stop {
                group,
                deadline: now + GRACE,
                killed: false,
            });
        }
    }

    fn failed(&mut self, now: Instant, journal: &mut Journal) {
        self.failures = self.failures.saturating_add(1);
        if self.policy == ServicePolicy::Once || self.failures >= self.options.restart_limit {
            self.state = Phase::Failed;
            journal.event(
                Some(&self.name),
                Severity::Error,
                "service failed; manual restart required",
            );
        } else {
            let delay = backoff(&self.options, self.failures);
            self.retry_at = now + delay;
            self.state = Phase::Backoff;
            journal.event(
                Some(&self.name),
                Severity::Warning,
                &format!("restart scheduled in {} seconds", delay.as_secs()),
            );
        }
    }

    fn exited(&mut self, pid: i32, status: i32, now: Instant, journal: &mut Journal) {
        self.child = None;
        if group_alive(pid) {
            self.terminate(pid, now);
        } else {
            self.stop = None;
        }
        if self.name == "network" {
            self.cleanup_network = true;
        }
        let success = libc::WIFEXITED(status) && libc::WEXITSTATUS(status) == 0 && !self.fault;
        let result = if libc::WIFEXITED(status) {
            format!("exit status {}", libc::WEXITSTATUS(status))
        } else {
            format!("signal {}", libc::WTERMSIG(status))
        };
        println!("appliance-init: service {} exited ({result})", self.name);
        journal.event(
            Some(&self.name),
            if success || !self.enabled || self.manual_restart {
                Severity::Info
            } else {
                Severity::Warning
            },
            &result,
        );
        if !self.enabled {
            self.state = Phase::Stopped;
        } else if std::mem::take(&mut self.manual_restart) {
            self.state = Phase::Waiting;
            self.retry_at = now;
        } else if self.policy == ServicePolicy::Once && success {
            self.state = Phase::Succeeded;
        } else if self.name == "console" && success {
            self.state = Phase::Backoff;
            self.retry_at = now + Duration::from_secs(1);
            self.failures = 0;
        } else {
            self.failed(now, journal);
        }
    }

    pub fn close_output(&mut self, journal: &mut Journal) {
        if let Some(mut output) = self.output.take() {
            output.drain(&self.name, journal);
        }
    }

    pub fn poll_shutdown(&mut self, now: Instant, journal: &mut Journal) {
        if let Some(output) = &mut self.output
            && output.drain(&self.name, journal)
        {
            self.output = None;
        }
        if let Some(stop) = &mut self.stop {
            if self.child.is_none() && !group_alive(stop.group) {
                self.stop = None;
            } else if now >= stop.deadline && !stop.killed {
                stop.killed = true;
                signal_group(stop.group, libc::SIGKILL);
                journal.event(
                    Some(&self.name),
                    Severity::Warning,
                    "stop deadline expired; sent SIGKILL",
                );
            }
        }
    }

    pub fn poll(&mut self, now: Instant, journal: &mut Journal) {
        self.poll_shutdown(now, journal);
        if self.stop.is_some() {
            return;
        }
        let (Some(pid), Some(started)) = (self.child, self.started_at) else {
            return;
        };
        let elapsed = now.saturating_duration_since(started);
        let mut failure = None;
        if self.policy == ServicePolicy::Once {
            if self.options.startup_timeout > 0
                && elapsed >= Duration::from_secs(self.options.startup_timeout.into())
            {
                failure = Some("one-shot startup deadline expired");
            }
        } else {
            let ready = self.options.ready_file.as_ref().is_none_or(marker_present);
            let healthy = self.options.health_file.as_ref().is_none_or(marker_present);
            let old = self.state;
            if ready {
                self.ever_ready = true;
                if healthy {
                    self.state = Phase::Ready;
                    self.unhealthy_since = None;
                    let since = *self.ready_since.get_or_insert(now);
                    if now.saturating_duration_since(since) >= STABLE {
                        self.failures = 0;
                    }
                } else {
                    self.state = Phase::Unhealthy;
                    self.ready_since = None;
                    let since = *self.unhealthy_since.get_or_insert(now);
                    if now.saturating_duration_since(since)
                        >= Duration::from_secs(self.options.health_timeout.into())
                    {
                        failure = Some("health deadline expired");
                    }
                }
            } else {
                self.state = Phase::Starting;
                self.ready_since = None;
                self.unhealthy_since = None;
                if !self.ever_ready
                    && self.options.readiness_timeout > 0
                    && elapsed >= Duration::from_secs(self.options.readiness_timeout.into())
                {
                    failure = Some("readiness timed out");
                }
            }
            if old != self.state {
                journal.event(
                    Some(&self.name),
                    if self.state == Phase::Unhealthy {
                        Severity::Warning
                    } else {
                        Severity::Info
                    },
                    self.state.token(),
                );
            }
        }
        if let Some(reason) = failure {
            self.fault = true;
            eprintln!("appliance-init: {reason} for {}", self.name);
            journal.event(Some(&self.name), Severity::Error, reason);
            self.terminate(pid, now);
        }
    }

    fn holds_start_slot(&self, now: Instant) -> bool {
        let timeout = if self.policy == ServicePolicy::Once {
            self.options.startup_timeout
        } else {
            self.options.readiness_timeout
        };
        self.phase() == Phase::Starting
            && !self.ever_ready
            && (timeout != 0
                || self
                    .started_at
                    .is_some_and(|started| now.saturating_duration_since(started) < START_LEASE))
    }

    fn spawn(&mut self, now: Instant) -> io::Result<()> {
        let mut command = Command::new(&self.program);
        if let Some((uid, gid)) = self.options.identity {
            command.uid(uid).gid(gid);
        }
        if self.program != "/bin/busybox" || self.args.first().is_none_or(|arg| arg != "setsid") {
            command.process_group(0);
        }
        let console = self.name == "console";
        let interactive = console || self.name == "@guest-exec";
        if console {
            command
                .current_dir("/root")
                .env("HOME", "/root")
                .env("PWD", "/root");
        }
        if let Some(directory) = &self.options.directory {
            command.current_dir(directory);
        }
        if self.name == "network" && self.cleanup_network {
            command.env("APPLIANCE_NETWORK_RELOAD", "1");
        }
        command
            .args(&self.args)
            .env("PATH", crate::DEFAULT_PATH)
            .env("PS1", "appliance:${PWD}# ")
            .env("TERM", "linux")
            .envs(self.options.environment.iter().map(|(k, v)| (k, v)));
        let mut markers = Vec::new();
        for path in [&self.options.ready_file, &self.options.health_file]
            .into_iter()
            .flatten()
        {
            if self.options.identity.is_none_or(|(uid, _)| uid == 0) {
                journal::trusted_directory(Path::new(path).parent().unwrap(), 0o755)?;
            }
            markers.push(CString::new(path.as_str())?);
        }
        if !markers.is_empty() {
            // Runs after the configured UID/GID change; nothing here allocates.
            unsafe {
                command.pre_exec(move || {
                    for marker in &markers {
                        if libc::unlink(marker.as_ptr()) != 0 {
                            let error = io::Error::last_os_error();
                            if error.kind() != io::ErrorKind::NotFound {
                                return Err(error);
                            }
                        }
                    }
                    Ok(())
                });
            }
        }
        let output = if interactive {
            None
        } else {
            let (stdout, stdout_write) = capture_pipe()?;
            let (stderr, stderr_write) = capture_pipe()?;
            let legacy = if let Some(path) = &self.options.log_file {
                let path = Path::new(path);
                journal::trusted_directory(path.parent().unwrap(), 0o755)?;
                let file = journal::open_log(path, true, 0o644)?;
                let size = file.metadata()?.len();
                Some((file, size))
            } else {
                None
            };
            command
                .stdin(Stdio::null())
                .stdout(stdout_write)
                .stderr(stderr_write);
            Some(Capture {
                stdout: Output::new(stdout, Stream::Stdout),
                stderr: Output::new(stderr, Stream::Stderr),
                legacy,
            })
        };
        let child = command.spawn()?;
        self.child = Some(child.id() as i32);
        self.output = output;
        self.started_at = Some(now);
        self.cleanup_network = false;
        self.starts = self.starts.saturating_add(1);
        self.ever_ready = false;
        self.ready_since = None;
        self.unhealthy_since = None;
        self.fault = false;
        self.state = Phase::Starting;
        Ok(())
    }
}

fn backoff(options: &ServiceOptions, failures: u32) -> Duration {
    let factor = 1u64 << failures.saturating_sub(1).min(31);
    let base = u64::from(options.restart_delay.max(1));
    Duration::from_secs((base * factor).min(u64::from(options.max_restart_delay)))
}

fn marker_present(path: &String) -> bool {
    fs::symlink_metadata(path).is_ok_and(|metadata| metadata.is_file())
}

pub fn signal_group(pid: i32, signal: libc::c_int) {
    if unsafe { libc::kill(-pid, signal) } != 0 {
        let error = io::Error::last_os_error();
        if error.raw_os_error() != Some(libc::ESRCH) {
            eprintln!("appliance-init: could not signal service group {pid}: {error}");
        }
    }
}

pub fn group_alive(pid: i32) -> bool {
    unsafe { libc::kill(-pid, 0) == 0 }
}

pub fn reap(services: &mut [Service], journal: &mut Journal) {
    loop {
        let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
        if unsafe {
            libc::waitid(
                libc::P_ALL,
                0,
                &mut info,
                libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
            )
        } != 0
        {
            let error = io::Error::last_os_error();
            if error.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            if error.raw_os_error() != Some(libc::ECHILD) {
                eprintln!("appliance-init: cannot inspect child exit: {error}");
            }
            return;
        }
        let pid = unsafe { info.si_pid() };
        if pid == 0 {
            return;
        }
        let mut service = services
            .iter_mut()
            .find(|service| service.child == Some(pid));
        // Signal descendants while the zombie leader still reserves its PID.
        if let Some(service) = &mut service {
            service.terminate(pid, Instant::now());
        }
        let mut status = 0;
        if unsafe { libc::waitpid(pid, &mut status, libc::WNOHANG) } <= 0 {
            continue;
        }
        if let Some(service) = service {
            service.exited(pid, status, Instant::now(), journal);
        }
    }
}

pub fn schedule(services: &mut [Service], journal: &mut Journal) {
    let now = Instant::now();
    let mut slots = START_LIMIT.saturating_sub(
        services
            .iter()
            .filter(|service| service.holds_start_slot(now))
            .count(),
    );
    let mut launches = START_LIMIT;
    let available: std::collections::BTreeSet<_> = services
        .iter()
        .filter(|service| matches!(service.phase(), Phase::Ready | Phase::Succeeded))
        .map(|service| service.name.clone())
        .collect();
    for service in services {
        if launches == 0 {
            break;
        }
        if !service.enabled
            || service.child.is_some()
            || service.stop.is_some()
            || now < service.retry_at
            || !matches!(service.state, Phase::Waiting | Phase::Backoff)
            || !service
                .options
                .after
                .iter()
                .all(|name| available.contains(name))
        {
            continue;
        }
        let waits = service.policy == ServicePolicy::Once || service.options.ready_file.is_some();
        if waits && slots == 0 {
            continue;
        }
        launches -= 1;
        match service.spawn(now) {
            Ok(()) => {
                if waits {
                    slots -= 1;
                }
                if service.name == "console" {
                    println!("appliance-init: launching console");
                } else {
                    println!("appliance-init: started service {}", service.name);
                }
                journal.event(Some(&service.name), Severity::Info, "process started");
            }
            Err(error) => {
                journal.event(
                    Some(&service.name),
                    Severity::Error,
                    &format!("start failed: {error}"),
                );
                eprintln!("appliance-init: start {} failed: {error}", service.name);
                service.failed(now, journal);
            }
        }
    }
}

fn capture_pipe() -> io::Result<(File, File)> {
    let mut fds = [-1; 2];
    if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let (reader, writer) = unsafe { (File::from_raw_fd(fds[0]), File::from_raw_fd(fds[1])) };
    if unsafe { libc::fcntl(reader.as_raw_fd(), libc::F_SETFL, libc::O_NONBLOCK) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok((reader, writer))
}

struct Capture {
    stdout: Output,
    stderr: Output,
    legacy: Option<(File, u64)>,
}
impl Capture {
    fn drain(&mut self, name: &str, journal: &mut Journal) -> bool {
        self.stdout.drain(name, journal, &mut self.legacy);
        self.stderr.drain(name, journal, &mut self.legacy);
        self.stdout.reader.is_none() && self.stderr.reader.is_none()
    }
}

struct Output {
    reader: Option<File>,
    stream: Stream,
    partial: Vec<u8>,
}
impl Output {
    fn new(reader: File, stream: Stream) -> Self {
        Self {
            reader: Some(reader),
            stream,
            partial: Vec::new(),
        }
    }
    fn emit(&mut self, name: &str, journal: &mut Journal) {
        let line = String::from_utf8_lossy(&self.partial);
        let severity = if self.stream == Stream::Stderr {
            Severity::Warning
        } else {
            Severity::Info
        };
        journal.record(
            Some(name),
            severity,
            self.stream,
            line.trim_end_matches('\r'),
        );
        self.partial.clear();
    }
    fn drain(&mut self, name: &str, journal: &mut Journal, legacy: &mut Option<(File, u64)>) {
        let mut buffer = [0u8; 4096];
        let mut remaining = 32;
        for _ in 0..2 {
            let Some(reader) = &mut self.reader else {
                return;
            };
            match reader.read(&mut buffer) {
                Ok(0) => {
                    self.reader = None;
                    if !self.partial.is_empty() {
                        self.emit(name, journal);
                    }
                    return;
                }
                Ok(count) => {
                    if let Some((file, size)) = legacy {
                        let result = (|| {
                            if *size + count as u64 > LEGACY_LOG_BYTES {
                                file.set_len(0)?;
                                *size = 0;
                            }
                            file.write_all(&buffer[..count])?;
                            *size += count as u64;
                            Ok::<_, io::Error>(())
                        })();
                        if let Err(error) = result {
                            journal.event(
                                Some(name),
                                Severity::Warning,
                                &format!("log file write failed: {error}"),
                            );
                            *legacy = None;
                        }
                    }
                    for &byte in &buffer[..count] {
                        if remaining == 0 {
                            break;
                        }
                        if byte == b'\n' {
                            self.emit(name, journal);
                            remaining -= 1;
                        } else {
                            self.partial.push(byte);
                            if self.partial.len() == appliance_sdk::observe::MAX_MESSAGE {
                                self.emit(name, journal);
                                remaining -= 1;
                            }
                        }
                    }
                    if remaining == 0 {
                        journal.event(
                            Some(name),
                            Severity::Warning,
                            "service journal output rate limited",
                        );
                        return;
                    }
                }
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => return,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => {
                    journal.event(
                        Some(name),
                        Severity::Warning,
                        &format!("output read failed: {error}"),
                    );
                    self.reader = None;
                    return;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn restart_backoff_is_bounded() {
        let options = ServiceOptions {
            restart_delay: 2,
            max_restart_delay: 10,
            ..Default::default()
        };
        let seconds = [1, 2, 3, 4, u32::MAX].map(|failures| backoff(&options, failures).as_secs());
        assert_eq!(seconds, [2, 4, 8, 10, 10]);
    }
}
