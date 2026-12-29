//! Immutable guest declarations, durable boot jobs, and authorized reconcile primitives.
use appliance_sdk::{
    IdentitySpec, NetworkConfig, ServiceConfig, ServicePolicy, ServiceSpec, StorageConfig,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub const MANIFEST_PATH: &str = "usr/lib/appliance/guest-lifecycle.json";
pub const STATE_PATH: &str = "/data/.appliance-lifecycle";
const MAX_MANIFEST: u64 = 32 * 1024;
const MAX_JOB_SECONDS: u32 = 60;
const MAX_TOTAL_SECONDS: u32 = 120;
const MAX_RESOURCES: usize = 32;
const MAX_JOBS: usize = 16;

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct GuestManifest {
    version: u32,
    #[serde(default)]
    first_boot: Option<FirstBoot>,
    #[serde(default)]
    reconcile: Option<Reconcile>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct FirstBoot {
    version: u32,
    #[serde(default)]
    jobs: Vec<Job>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Job {
    pub id: String,
    pub service: String,
    #[serde(default = "default_timeout")]
    pub timeout: u32,
    #[serde(default)]
    pub retry_safe: bool,
}

fn default_timeout() -> u32 {
    30
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Reconcile {
    version: u32,
    #[serde(default)]
    resources: Vec<Resource>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ResourceKind {
    Network,
    Service,
    Storage,
    Identity,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Desired {
    Baked,
    Mounted,
    Enabled,
    Disabled,
    Present,
    Locked,
    Unlocked,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Resource {
    pub id: String,
    pub kind: ResourceKind,
    pub name: String,
    #[serde(default)]
    desired: Option<Desired>,
}

impl Resource {
    pub fn desired(&self) -> Desired {
        self.desired.unwrap_or(match self.kind {
            ResourceKind::Network => Desired::Baked,
            ResourceKind::Service => Desired::Enabled,
            ResourceKind::Storage => Desired::Mounted,
            ResourceKind::Identity => Desired::Present,
        })
    }
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

fn key(value: &str) -> bool {
    (1..=63).contains(&value.len())
        && value.as_bytes()[0].is_ascii_lowercase()
        && value
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !value.ends_with('-')
        && !value.contains("--")
}

pub fn protected_service(name: &str) -> bool {
    matches!(name, "console" | "network" | "@guest-exec")
}

impl GuestManifest {
    pub fn load(root: &Path) -> io::Result<Option<Self>> {
        let file = match OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(root.join(MANIFEST_PATH))
        {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        if !file.metadata()?.is_file() {
            return Err(invalid("guest lifecycle manifest must be a regular file"));
        }
        let mut bytes = Vec::new();
        file.take(MAX_MANIFEST + 1).read_to_end(&mut bytes)?;
        Self::parse(&bytes).map(Some)
    }

    pub fn parse(bytes: &[u8]) -> io::Result<Self> {
        if bytes.len() as u64 > MAX_MANIFEST {
            return Err(invalid("guest lifecycle manifest exceeds its limit"));
        }
        let manifest: Self = serde_json::from_slice(bytes).map_err(io::Error::other)?;
        manifest.validate()?;
        Ok(manifest)
    }

    pub fn jobs(&self) -> &[Job] {
        self.first_boot.as_ref().map_or(&[], |phase| &phase.jobs)
    }

    pub fn resources(&self) -> &[Resource] {
        self.reconcile
            .as_ref()
            .map_or(&[], |phase| &phase.resources)
    }

    fn validate(&self) -> io::Result<()> {
        if self.version != 1
            || self
                .first_boot
                .as_ref()
                .is_some_and(|phase| phase.version != 1)
            || self
                .reconcile
                .as_ref()
                .is_some_and(|phase| phase.version != 1)
        {
            return Err(invalid("unsupported guest lifecycle version"));
        }
        if self.jobs().len() > MAX_JOBS || self.resources().len() > MAX_RESOURCES {
            return Err(invalid("too many guest lifecycle jobs or resources"));
        }
        let mut ids = BTreeSet::new();
        let mut services = BTreeSet::new();
        let mut seconds = 0;
        for job in self.jobs() {
            if !key(&job.id)
                || !key(&job.service)
                || protected_service(&job.service)
                || !ids.insert(&job.id)
                || !services.insert(job.service.as_str())
                || !(1..=MAX_JOB_SECONDS).contains(&job.timeout)
            {
                return Err(invalid(format!("invalid first boot job {}", job.id)));
            }
            seconds += job.timeout;
        }
        if seconds > MAX_TOTAL_SECONDS {
            return Err(invalid("first boot jobs exceed the total timeout budget"));
        }
        ids.clear();
        let mut targets = BTreeSet::new();
        for resource in self.resources() {
            let valid_desired = matches!(
                (resource.kind, resource.desired()),
                (ResourceKind::Network, Desired::Baked)
                    | (ResourceKind::Service, Desired::Enabled | Desired::Disabled)
                    | (ResourceKind::Storage, Desired::Mounted)
                    | (
                        ResourceKind::Identity,
                        Desired::Present | Desired::Locked | Desired::Unlocked
                    )
            );
            if !key(&resource.id)
                || !key(&resource.name)
                || !ids.insert(&resource.id)
                || !targets.insert((resource.kind, &resource.name))
                || !valid_desired
                || (resource.kind == ResourceKind::Service
                    && (services.contains(resource.name.as_str())
                        || protected_service(&resource.name)))
            {
                return Err(invalid(format!(
                    "invalid reconcile resource {}",
                    resource.id
                )));
            }
        }
        Ok(())
    }

    /// Build-time validation after all rootfs hooks. No guest code is executed.
    pub fn validate_assembled(&self, root: &Path) -> io::Result<()> {
        let conf = root.join("etc/appliance");
        let services = read_services(&conf)?;
        let network = read_network(&conf)?;
        let storage = StorageConfig::parse(&fs::read_to_string(conf.join("storage.conf"))?)
            .map_err(io::Error::other)?;
        let identity = match fs::read_to_string(conf.join("identity.conf")) {
            Ok(text) => Some(IdentitySpec::parse(&text).map_err(io::Error::other)?),
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => return Err(error),
        };
        if !self.jobs().is_empty() && storage.storage().is_none() {
            return Err(invalid(
                "first boot jobs require configured persistent storage",
            ));
        }
        let root = root.canonicalize()?;
        for spec in self.job_specs(&services)?.values() {
            let program = Path::new(spec.program())
                .strip_prefix("/")
                .map_err(io::Error::other)?;
            let executable = root.join(program).canonicalize()?;
            let path = executable
                .strip_prefix(&root)
                .map_err(|_| invalid("job executable escapes the assembled rootfs"))?;
            let metadata = executable.metadata()?;
            if !immutable_program_path(program)
                || !immutable_program_path(path)
                || !metadata.is_file()
                || metadata.mode() & 0o111 == 0
                || metadata.mode() & 0o6022 != 0
            {
                return Err(invalid(format!(
                    "job executable {} is outside the rootfs or is not executable",
                    spec.program()
                )));
            }
            appliance_sdk::executable::validate_guest_executable(&executable, &root)?;
        }
        for item in self.resources() {
            let found = match item.kind {
                ResourceKind::Network => network
                    .interfaces()
                    .iter()
                    .any(|entry| entry.name() == item.name),
                ResourceKind::Storage => item.name == "data" && storage.storage().is_some(),
                ResourceKind::Identity => identity.as_ref().is_some_and(|spec| {
                    spec.accounts.iter().any(|entry| {
                        entry.name == item.name
                            && !(item.desired() == Desired::Locked
                                && entry.role == appliance_sdk::AccountRole::Administrator)
                    })
                }),
                ResourceKind::Service => services.services().iter().any(|entry| {
                    entry.name() == item.name
                        && entry.policy() == ServicePolicy::Restart
                        && (item.desired() != Desired::Disabled
                            || !protects_access(&services, entry.name()))
                }),
            };
            if !found {
                return Err(invalid(format!(
                    "unknown or protected {:?} reference {} in {}",
                    item.kind, item.name, item.id
                )));
            }
        }
        Ok(())
    }

    pub fn job_specs<'a>(
        &self,
        config: &'a ServiceConfig,
    ) -> io::Result<BTreeMap<&str, &'a ServiceSpec>> {
        let mut specs = BTreeMap::new();
        let mut earlier = BTreeSet::new();
        for job in self.jobs() {
            let spec = config
                .services()
                .iter()
                .find(|spec| spec.name() == job.service)
                .ok_or_else(|| invalid(format!("unknown first boot service {}", job.service)))?;
            let options = spec.options();
            if spec.policy() != ServicePolicy::Once
                || options.ready_file.is_some()
                || options.health_file.is_some()
                || options.log_file.is_some()
                || protects_access(config, spec.name())
                || !options
                    .after
                    .iter()
                    .all(|dependency| earlier.contains(dependency.as_str()))
            {
                return Err(invalid(format!(
                    "{} must be a one-shot job with only earlier job dependencies and no readiness, health or log files",
                    job.service
                )));
            }
            earlier.insert(job.service.as_str());
            specs.insert(job.id.as_str(), spec);
        }
        Ok(specs)
    }

    /// Run in declaration order. The first blocked or failed job gates the rest.
    pub fn run_jobs(
        &self,
        directory: &Path,
        specs: &ServiceConfig,
        mut execute: impl FnMut(&Job, &ServiceSpec) -> io::Result<()>,
    ) -> io::Result<()> {
        if self.jobs().is_empty() {
            return Ok(());
        }
        let specs = self.job_specs(specs)?;
        let store = JobStore::open(directory, true)?;
        for job in self.jobs() {
            let current = store.read(job)?;
            match current {
                Some(JobState::Succeeded) => continue,
                Some(JobState::Running) if !job.retry_safe => {
                    return Err(io::Error::other(format!(
                        "job {} has an uncertain result and requires explicit retry",
                        job.id
                    )));
                }
                _ => {}
            }
            store.write(job, JobState::Running)?;
            execute(job, specs[job.id.as_str()]).map_err(|error| {
                io::Error::other(format!(
                    "job {} did not complete successfully: {error}",
                    job.id
                ))
            })?;
            store.write(job, JobState::Succeeded)?;
        }
        Ok(())
    }

    /// Record explicit operator approval for a subsequent boot.
    pub fn approve_retry(&self, directory: &Path, id: &str) -> io::Result<()> {
        let job = self
            .jobs()
            .iter()
            .find(|job| job.id == id)
            .ok_or_else(|| invalid("unknown first boot job"))?;
        let store = JobStore::open(directory, false)?;
        match store.read(job)? {
            Some(JobState::Running) => store.write(job, JobState::RetryApproved),
            Some(JobState::RetryApproved) => Ok(()),
            _ => Err(invalid("job has no uncertain attempt to retry")),
        }
    }

    pub fn plan(&self, boot_epoch: &str, backend: &impl ReconcileBackend) -> Plan {
        let entries: Vec<_> = self
            .resources()
            .iter()
            .map(|resource| PlanEntry {
                id: resource.id.clone(),
                kind: resource.kind,
                name: resource.name.clone(),
                desired: resource.desired(),
                observed: backend.observe(resource),
            })
            .collect();
        let digest = Sha256::digest(
            serde_json::to_vec(&(boot_epoch, self, &entries)).expect("serializable plan"),
        );
        Plan {
            revision: format!("{digest:x}"),
            entries,
        }
    }

    /// Call only after peer authorization, serialized with other guest mutations.
    pub fn apply(
        &self,
        boot_epoch: &str,
        revision: &str,
        backend: &mut impl ReconcileBackend,
    ) -> io::Result<ApplyReport> {
        let plan = self.plan(boot_epoch, backend);
        if revision != plan.revision {
            return Err(io::Error::other(
                "stale lifecycle revision; generate a new plan",
            ));
        }
        let entries = self
            .resources()
            .iter()
            .zip(plan.entries)
            .map(|(resource, entry)| {
                let observed = backend.observe(resource);
                let (outcome, detail) = if observed != entry.observed {
                    (
                        Outcome::Changed,
                        "resource changed during apply; generate a new plan".into(),
                    )
                } else {
                    match observed.status {
                        PlanStatus::Satisfied => (Outcome::Satisfied, observed.detail),
                        PlanStatus::Blocked => (Outcome::Blocked, observed.detail),
                        PlanStatus::Pending => match backend.apply(resource) {
                            Ok(detail) => (Outcome::Accepted, detail),
                            Err(error) => (Outcome::Failed, error.to_string()),
                        },
                    }
                };
                ApplyEntry {
                    id: entry.id,
                    outcome,
                    detail,
                }
            })
            .collect();
        Ok(ApplyReport {
            revision: plan.revision,
            entries,
        })
    }
}

fn immutable_program_path(path: &Path) -> bool {
    path.components()
        .all(|component| matches!(component, std::path::Component::Normal(_)))
        && ["bin", "usr/bin", "usr/lib/appliance"]
            .iter()
            .any(|base| path.starts_with(base))
}

pub fn read_services(directory: &Path) -> io::Result<ServiceConfig> {
    let services = fs::read_to_string(directory.join("services.conf"))?;
    let options = fs::read_to_string(directory.join("service-options.conf"))?;
    ServiceConfig::parse_with_options(&services, &options).map_err(io::Error::other)
}

pub fn read_network(directory: &Path) -> io::Result<NetworkConfig> {
    NetworkConfig::parse(&fs::read_to_string(directory.join("network.conf"))?)
        .map_err(io::Error::other)
}

/// Include indirect dependencies of the built-in access services.
pub fn protects_access(config: &ServiceConfig, name: &str) -> bool {
    protects_access_with(name, |name| {
        config
            .services()
            .iter()
            .find(|spec| spec.name() == name)
            .map(|spec| spec.options().after.as_slice())
    })
}

pub fn protects_access_with<'a>(
    name: &str,
    dependencies: impl Fn(&str) -> Option<&'a [String]>,
) -> bool {
    let mut pending = vec!["network", "console", "@guest-exec"];
    let mut visited = BTreeSet::new();
    while let Some(service) = pending.pop() {
        if service == name {
            return true;
        }
        if visited.insert(service)
            && let Some(after) = dependencies(service)
        {
            pending.extend(after.iter().map(String::as_str));
        }
    }
    false
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
enum JobState {
    Running,
    Succeeded,
    RetryApproved,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct JobRecord {
    version: u32,
    service: String,
    state: JobState,
}

struct JobStore {
    path: PathBuf,
    directory: File,
}

impl JobStore {
    fn open(path: &Path, create: bool) -> io::Result<Self> {
        let parent = path
            .parent()
            .ok_or_else(|| invalid("missing lifecycle state parent"))?;
        let uid = unsafe { libc::geteuid() };
        let parent_metadata = parent.symlink_metadata()?;
        if !parent_metadata.is_dir()
            || parent_metadata.uid() != uid
            || parent_metadata.mode() & 0o022 != 0
        {
            return Err(invalid("insecure lifecycle state parent"));
        }
        if create {
            match DirBuilder::new().mode(0o700).create(path) {
                Ok(()) => File::open(parent)?.sync_all()?,
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error),
            }
        }
        let directory = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
            .open(path)?;
        let metadata = directory.metadata()?;
        if metadata.uid() != uid || metadata.mode() & 0o777 != 0o700 {
            return Err(invalid("insecure lifecycle state directory"));
        }
        if unsafe { libc::flock(directory.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Self {
            path: path.into(),
            directory,
        })
    }

    fn read(&self, job: &Job) -> io::Result<Option<JobState>> {
        let file = match OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(self.path.join(format!("{}.json", job.id)))
        {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        let meta = file.metadata()?;
        if !meta.is_file()
            || meta.uid() != unsafe { libc::geteuid() }
            || meta.mode() & 0o777 != 0o600
            || meta.len() > 1024
        {
            return Err(invalid(format!("insecure job record {}", job.id)));
        }
        let record: JobRecord =
            serde_json::from_reader(file.take(1025)).map_err(io::Error::other)?;
        if record.version != 1 || record.service != job.service {
            return Err(invalid(format!(
                "job ID {} is bound to a different service or record version",
                job.id
            )));
        }
        Ok(Some(record.state))
    }

    fn write(&self, job: &Job, state: JobState) -> io::Result<()> {
        let temporary = self.path.join(".record-new");
        match fs::remove_file(&temporary) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&temporary)?;
        serde_json::to_writer(
            &mut file,
            &JobRecord {
                version: 1,
                service: job.service.clone(),
                state,
            },
        )?;
        file.write_all(b"\n")?;
        file.sync_all()?;
        fs::rename(temporary, self.path.join(format!("{}.json", job.id)))?;
        self.directory.sync_all()
    }
}

/// Execute a baked job only as the guest's PID 1.
pub fn execute_job(job: &Job, spec: &ServiceSpec) -> io::Result<()> {
    if std::process::id() != 1 {
        return Err(io::Error::other(
            "first boot execution requires guest PID 1",
        ));
    }
    let startup_timeout = spec.options().startup_timeout;
    let timeout = if startup_timeout == 0 {
        job.timeout
    } else {
        job.timeout.min(startup_timeout)
    };
    run_command(timeout, spec)
}

fn run_command(timeout: u32, spec: &ServiceSpec) -> io::Result<()> {
    let options = spec.options();
    let mut command = Command::new(spec.program());
    command
        .args(spec.arguments())
        .env_clear()
        .env("PATH", "/bin:/usr/bin")
        .envs(options.environment.iter().map(|(key, value)| (key, value)))
        .current_dir(options.directory.as_deref().unwrap_or("/"))
        .stdin(Stdio::null())
        .process_group(0);
    if let Some((uid, gid)) = options.identity {
        command.uid(uid).gid(gid);
    }
    let deadline = Instant::now() + Duration::from_secs(u64::from(timeout));
    let mut child = command.spawn()?;
    let pid = child.id() as i32;
    let result = loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                break if status.success() {
                    Ok(())
                } else {
                    Err(io::Error::other(format!("job exited with {status}")))
                };
            }
            Err(error) => break Err(error),
            Ok(None) if Instant::now() >= deadline => {
                break Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "job deadline exceeded",
                ));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
        }
    };
    // Tear down ordinary descendants even if the group leader exited successfully.
    unsafe { libc::kill(-pid, libc::SIGKILL) };
    let cleanup = Instant::now() + Duration::from_secs(1);
    loop {
        let _ = child.try_wait();
        // PID 1 adopts and reaps any orphan from this group.
        unsafe { libc::waitpid(-pid, std::ptr::null_mut(), libc::WNOHANG) };
        if unsafe { libc::kill(-pid, 0) } != 0
            && io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
        {
            return result;
        }
        if Instant::now() >= cleanup {
            return Err(io::Error::other("job process group did not terminate"));
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

pub trait ReconcileBackend {
    fn observe(&self, resource: &Resource) -> Observation;
    fn apply(&mut self, resource: &Resource) -> io::Result<String>;
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Observation {
    pub status: PlanStatus,
    pub detail: String,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum PlanStatus {
    Satisfied,
    Pending,
    Blocked,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct Plan {
    pub revision: String,
    pub entries: Vec<PlanEntry>,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct PlanEntry {
    pub id: String,
    pub kind: ResourceKind,
    pub name: String,
    pub desired: Desired,
    pub observed: Observation,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct ApplyReport {
    pub revision: String,
    pub entries: Vec<ApplyEntry>,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct ApplyEntry {
    pub id: String,
    pub outcome: Outcome,
    pub detail: String,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Outcome {
    Satisfied,
    Accepted,
    Blocked,
    Changed,
    Failed,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_exit_and_timeout_are_distinguished() {
        let shell = |script: &str| ServiceSpec::once("job", "/bin/sh").args(["-c", script]);
        run_command(1, &shell("exit 0")).unwrap();
        let error = run_command(1, &shell("exit 7")).unwrap_err();
        assert!(error.to_string().contains("exit status: 7"));

        let started = Instant::now();
        let error = run_command(1, &shell("while :; do :; done")).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
        assert!(started.elapsed() < Duration::from_secs(3));
    }
}
