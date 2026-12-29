use appliance_init::guest_lifecycle::protected_service;
use appliance_sdk::{
    AccountRole, IdentitySpec, ServiceConfig, ServicePolicy, ServiceSpec,
    identity::valid_account_name,
    observe::{JournalFilter, MAX_RECORDS, Severity, valid_service},
};
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    fs::{self, OpenOptions},
    io::{self, Read},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
};

const MAX_POLICY_BYTES: u64 = 64 * 1024;

#[derive(Clone, Copy, Eq, PartialEq)]
pub enum Permission {
    Root,
    Administrator,
    Login,
    Service,
    Denied,
}

#[derive(Clone, Copy, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "kebab-case")]
pub enum ServiceAction {
    Start,
    Stop,
    Restart,
}

impl ServiceAction {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::Stop => "stop",
            Self::Restart => "restart",
        }
    }
}

/// The legacy and v1 control socket operations. Only parsed operations reach dispatch.
pub enum Operation<'a> {
    Whoami,
    Password,
    AccountStatus(&'a str),
    AccountLock(&'a str, bool),
    Poweroff,
    Journal(JournalFilter),
    SystemMetrics,
    ServiceMetrics(&'a str),
    ServiceStatus(&'a str),
    ServiceControl(ServiceAction, &'a str),
    LifecyclePlan,
    LifecycleApply(&'a str),
    LifecycleRetry(&'a str),
    UpdateStatus,
    UpdateStage(&'a str),
    UpdateArm,
    UpdateDiscard,
}

impl<'a> Operation<'a> {
    pub fn parse(line: &'a str) -> io::Result<Self> {
        use self::{Operation::*, ServiceAction::*};

        // Keep spaces, tabs and CRLF compatible with legacy text clients.
        if !line
            .bytes()
            .all(|b| b.is_ascii_graphic() || b" \t\r".contains(&b))
        {
            return Err(io::Error::other("invalid request"));
        }
        let fields: Vec<_> = line.split_ascii_whitespace().collect();
        let operation = match fields.as_slice() {
            ["v1", "whoami"] => Whoami,
            ["v1", "account", "status", name] if valid_account_name(name) => AccountStatus(name),
            ["v1", "account", action @ ("lock" | "unlock"), name] if valid_account_name(name) => {
                AccountLock(name, *action == "lock")
            }
            ["v1", "poweroff"] => Poweroff,
            ["v1", "metrics", "system"] => SystemMetrics,
            ["v1", "metrics", "service", name] if valid_service(name) => ServiceMetrics(name),
            ["v1", "journal", name, level, since, limit] => {
                let error = || io::Error::other("invalid journal filter");
                let limit = limit.parse().map_err(|_| error())?;
                if (*name != "~" && !valid_service(name)) || !(1..=MAX_RECORDS).contains(&limit) {
                    return Err(error());
                }
                Journal(JournalFilter {
                    service: (*name != "~").then(|| (*name).to_owned()),
                    minimum_severity: if *level == "-" {
                        None
                    } else {
                        Some(Severity::parse(level).ok_or_else(error)?)
                    },
                    since_ms: if *since == "-" {
                        None
                    } else {
                        Some(since.parse().map_err(|_| error())?)
                    },
                    limit,
                })
            }
            ["v1", "lifecycle", "plan"] => LifecyclePlan,
            ["v1", "lifecycle", "apply", revision] if valid_revision(revision) => {
                LifecycleApply(revision)
            }
            ["v1", "lifecycle", "retry", id] if valid_job_id(id) => LifecycleRetry(id),
            ["v1", "update", "status"] => UpdateStatus,
            ["v1", "update", "stage", id] if valid_bundle_id(id) => UpdateStage(id),
            ["v1", "update", "arm"] => UpdateArm,
            ["v1", "update", "discard"] => UpdateDiscard,
            ["status", name] if valid_service(name) => ServiceStatus(name),
            [action @ ("start" | "stop" | "restart"), name] if valid_service(name) => {
                let action = match *action {
                    "start" => Start,
                    "stop" => Stop,
                    _ => Restart,
                };
                ServiceControl(action, name)
            }
            _ => return Err(io::Error::other("unknown or malformed operation")),
        };
        Ok(operation)
    }

    /// Self-service password rotation is also available on read-only images.
    pub fn is_management_mutation(&self) -> bool {
        use Operation::*;
        match self {
            Whoami | Password | AccountStatus(_) | Journal(_) | SystemMetrics
            | ServiceMetrics(_) | ServiceStatus(_) | LifecyclePlan | UpdateStatus => false,
            AccountLock(..) | Poweroff | ServiceControl(..) | LifecycleApply(_)
            | LifecycleRetry(_) | UpdateStage(_) | UpdateArm | UpdateDiscard => true,
        }
    }

    /// The built-in authorization matrix, including the no-policy legacy baseline.
    pub fn allowed_by_role(&self, permission: Permission) -> bool {
        use Operation::*;
        use Permission::{Administrator, Denied, Login, Root};
        match self {
            Whoami => permission != Denied,
            Password => matches!(permission, Administrator | Login),
            ServiceControl(_, name) if protected_service(name) => permission == Root,
            AccountStatus(_) | Journal(_) | SystemMetrics | ServiceMetrics(_)
            | ServiceStatus(_) | LifecyclePlan | UpdateStatus | AccountLock(..) | Poweroff
            | ServiceControl(..) | LifecycleApply(_) | LifecycleRetry(_) | UpdateStage(_)
            | UpdateArm | UpdateDiscard => {
                matches!(permission, Root | Administrator)
            }
        }
    }
}

fn valid_revision(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

fn valid_job_id(value: &str) -> bool {
    (1..=63).contains(&value.len())
        && value.as_bytes()[0].is_ascii_lowercase()
        && value
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !value.ends_with('-')
        && !value.contains("--")
}

pub(crate) fn valid_bundle_id(value: &str) -> bool {
    (1..=64).contains(&value.len())
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

#[derive(Deserialize, Eq, PartialEq)]
#[serde(tag = "operation", rename_all = "kebab-case", deny_unknown_fields)]
enum Grant {
    AccountStatus {
        account: String,
    },
    Journal {
        service: String,
    },
    SystemMetrics {},
    ServiceMetrics {
        service: String,
    },
    ServiceStatus {
        service: String,
    },
    ServiceControl {
        action: ServiceAction,
        service: String,
    },
    LifecyclePlan {},
    UpdateStatus {},
}

impl Grant {
    fn valid(&self, identity: &IdentitySpec, mode: MutationMode) -> bool {
        match self {
            Self::AccountStatus { account } => identity
                .accounts
                .iter()
                .any(|declared| declared.name == *account),
            Self::Journal { service }
            | Self::ServiceMetrics { service }
            | Self::ServiceStatus { service } => valid_service(service),
            Self::ServiceControl { service, .. } => {
                mode == MutationMode::Custom
                    && valid_service(service)
                    && !protected_service(service)
            }
            Self::SystemMetrics {} | Self::LifecyclePlan {} | Self::UpdateStatus {} => true,
        }
    }

    fn matches(&self, operation: &Operation<'_>) -> bool {
        match (self, operation) {
            (Self::AccountStatus { account }, Operation::AccountStatus(name)) => account == name,
            (Self::Journal { service }, Operation::Journal(filter)) => {
                filter.service.as_ref() == Some(service)
            }
            (Self::ServiceMetrics { service }, Operation::ServiceMetrics(name))
            | (Self::ServiceStatus { service }, Operation::ServiceStatus(name)) => service == name,
            (
                Self::ServiceControl { action, service },
                Operation::ServiceControl(request_action, name),
            ) => action == request_action && service == name,
            (Self::SystemMetrics {}, Operation::SystemMetrics)
            | (Self::LifecyclePlan {}, Operation::LifecyclePlan)
            | (Self::UpdateStatus {}, Operation::UpdateStatus) => true,
            _ => false,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Subject {
    account: String,
    uid: u32,
    grants: Vec<Grant>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PolicyFile {
    version: u32,
    #[serde(default, rename = "mutation-mode")]
    mode: MutationMode,
    subjects: Vec<Subject>,
}

#[derive(Clone, Copy, Default, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "kebab-case")]
enum MutationMode {
    #[default]
    #[serde(skip)]
    Legacy,
    ReadOnly,
    AdminOnly,
    Custom,
}

#[derive(Default)]
pub struct Policy {
    mode: MutationMode,
    subjects: BTreeMap<u32, Vec<Grant>>,
    services: BTreeMap<String, ServiceSpec>,
}

impl Policy {
    pub fn load(identity: &IdentitySpec) -> io::Result<Self> {
        let Some(bytes) = Self::read(Path::new("/"), true)? else {
            return Ok(Self::default());
        };
        let mut policy = Self::parse(&bytes, identity)?;
        if policy.has_service_grants() {
            let config = appliance_init::guest_lifecycle::read_services(Path::new(
                "/usr/lib/appliance/defaults",
            ))?;
            policy.bind_services(&config)?;
        }
        Ok(policy)
    }

    pub fn validate_assembled(root: &Path) -> io::Result<()> {
        let Some(bytes) = Self::read(root, false)? else {
            return Ok(());
        };
        let identity = Self::assembled_identity(root)?;
        let mut policy = Self::parse(&bytes, &identity)?;
        if policy.has_service_grants() {
            let config = crate::read_service_config(&root.join("etc/appliance"))
                .map_err(|error| io::Error::other(error.to_string()))?;
            policy.bind_services(&config)?;
        }
        Ok(())
    }

    fn assembled_identity(root: &Path) -> io::Result<IdentitySpec> {
        let default =
            || IdentitySpec::new("Appliance OS", env!("CARGO_PKG_VERSION"), "appliance-os");
        for directory in ["etc", "etc/appliance"] {
            match fs::symlink_metadata(root.join(directory)) {
                Ok(metadata) if metadata.is_dir() => {}
                Ok(_) => return Err(io::Error::other("unsafe runtime policy identity directory")),
                Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(default()),
                Err(error) => return Err(error),
            }
        }
        let conf = root.join("etc/appliance/identity.conf");
        let file = match OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(conf)
        {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(default()),
            Err(error) => return Err(error),
        };
        if !file.metadata()?.is_file() {
            return Err(io::Error::other("unsafe runtime policy identity file"));
        }
        let mut text = String::new();
        (&file).read_to_string(&mut text)?;
        IdentitySpec::parse(&text).map_err(io::Error::other)
    }

    fn read(root: &Path, runtime: bool) -> io::Result<Option<Vec<u8>>> {
        // Image packing normalizes directory modes to 0755 and assigns root
        // ownership. Check actual ownership and write protection in the guest.
        for directory in ["usr", "usr/lib", "usr/lib/appliance"] {
            match fs::symlink_metadata(root.join(directory)) {
                Ok(metadata)
                    if metadata.is_dir()
                        && (!runtime
                            || (metadata.uid() == 0
                                && metadata.gid() == 0
                                && metadata.mode() & 0o022 == 0)) => {}
                Ok(_) => return Err(io::Error::other("unsafe runtime policy directory")),
                Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
                Err(error) => return Err(error),
            }
        }
        let file = match OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(root.join("usr/lib/appliance/runtime-permissions.json"))
        {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        let metadata = file.metadata()?;
        if !metadata.is_file()
            || (runtime && (metadata.uid() != 0 || metadata.gid() != 0))
            || metadata.mode() & 0o7777 != 0o444
            || metadata.nlink() != 1
            || metadata.len() > MAX_POLICY_BYTES
        {
            return Err(io::Error::other("unsafe runtime policy file"));
        }
        let mut bytes = Vec::new();
        file.take(MAX_POLICY_BYTES + 1).read_to_end(&mut bytes)?;
        Ok(Some(bytes))
    }

    pub(super) fn parse(bytes: &[u8], identity: &IdentitySpec) -> io::Result<Self> {
        if bytes.len() as u64 > MAX_POLICY_BYTES {
            return Err(io::Error::other("runtime policy exceeds size limit"));
        }
        let file: PolicyFile = serde_json::from_slice(bytes).map_err(io::Error::other)?;
        match (file.version, file.mode) {
            (1, MutationMode::Legacy) => {}
            (2, MutationMode::ReadOnly | MutationMode::AdminOnly | MutationMode::Custom) => {}
            _ => {
                return Err(io::Error::other(
                    "invalid runtime policy version or mutation-mode",
                ));
            }
        }
        let mut subjects = BTreeMap::new();
        for subject in file.subjects {
            if subject.uid == 0
                || !identity.accounts.iter().any(|account| {
                    account.name == subject.account
                        && account.uid == subject.uid
                        && account.role != AccountRole::Administrator
                })
            {
                return Err(io::Error::other("invalid runtime policy subject"));
            }
            if subject.grants.iter().enumerate().any(|(index, grant)| {
                !grant.valid(identity, file.mode) || subject.grants[..index].contains(grant)
            }) {
                return Err(io::Error::other(
                    "invalid or duplicate runtime policy grant",
                ));
            }
            if subjects.insert(subject.uid, subject.grants).is_some() {
                return Err(io::Error::other("duplicate runtime policy subject"));
            }
        }
        Ok(Self {
            mode: file.mode,
            subjects,
            services: BTreeMap::new(),
        })
    }

    pub fn read_only() -> Self {
        Self {
            mode: MutationMode::ReadOnly,
            ..Self::default()
        }
    }

    fn has_service_grants(&self) -> bool {
        self.subjects
            .values()
            .flatten()
            .any(|grant| matches!(grant, Grant::ServiceControl { .. }))
    }

    pub(super) fn bind_services(&mut self, config: &ServiceConfig) -> io::Result<()> {
        for grant in self.subjects.values().flatten() {
            let Grant::ServiceControl { service, .. } = grant else {
                continue;
            };
            let Some(spec) = config.services().iter().find(|spec| {
                spec.name() == service
                    && spec.policy() == ServicePolicy::Restart
                    && spec
                        .options()
                        .identity
                        .is_some_and(|(uid, gid)| uid != 0 && gid != 0)
                    && !config
                        .services()
                        .iter()
                        .any(|dependent| dependent.options().after.contains(service))
            }) else {
                return Err(io::Error::other(format!(
                    "delegated service {service} must be a non-root restart service with no dependents"
                )));
            };
            self.services.insert(service.clone(), spec.clone());
        }
        Ok(())
    }

    pub fn allows(&self, uid: u32, permission: Permission, operation: &Operation<'_>) -> bool {
        if self.mode == MutationMode::ReadOnly && operation.is_management_mutation() {
            return false;
        }
        if operation.allowed_by_role(permission) {
            return true;
        }
        if let Operation::ServiceControl(_, name) = operation
            && !self.services.contains_key(*name)
        {
            return false;
        }
        matches!(permission, Permission::Login | Permission::Service)
            && self
                .subjects
                .get(&uid)
                .is_some_and(|grants| grants.iter().any(|grant| grant.matches(operation)))
    }

    pub fn baked_service(&self, name: &str) -> Option<&ServiceSpec> {
        self.services.get(name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use appliance_sdk::AccountSpec;

    #[test]
    fn built_in_v1_and_legacy_matrix() {
        for line in [
            "status worker",
            "v1 account status admin",
            "v1 journal ~ - - 10",
            "v1 metrics system",
            "v1 metrics service worker",
            "v1 lifecycle plan",
            "v1 update status",
            "start worker",
            "stop worker",
            "restart worker",
            "v1 account lock admin",
            "v1 account unlock admin",
            "v1 poweroff",
            "v1 lifecycle retry init-db",
            "v1 update stage release_1",
            "v1 update arm",
            "v1 update discard",
        ] {
            let op = Operation::parse(line).unwrap();
            assert!(op.allowed_by_role(Permission::Administrator), "{line}");
            assert!(op.allowed_by_role(Permission::Root), "{line}");
            assert!(!op.allowed_by_role(Permission::Login), "{line}");
            assert!(!op.allowed_by_role(Permission::Service), "{line}");
            assert!(!op.allowed_by_role(Permission::Denied), "{line}");
        }

        for name in ["network", "console", "@guest-exec"] {
            let mutation = format!("restart {name}");
            let op = Operation::parse(&mutation).unwrap();
            assert!(op.allowed_by_role(Permission::Root));
            assert!(!op.allowed_by_role(Permission::Administrator));
            let read = format!("status {name}");
            assert!(
                Operation::parse(&read)
                    .unwrap()
                    .allowed_by_role(Permission::Administrator)
            );
        }
        assert!(Operation::Whoami.allowed_by_role(Permission::Service));
        assert!(Operation::Whoami.allowed_by_role(Permission::Login));
        assert!(Operation::Password.allowed_by_role(Permission::Login));
        assert!(Operation::Password.allowed_by_role(Permission::Administrator));
        assert!(!Operation::Password.allowed_by_role(Permission::Service));
        assert!(!Operation::Password.allowed_by_role(Permission::Root));

        let revision = "a".repeat(64);
        let line = format!("v1 lifecycle apply {revision}");
        let op = Operation::parse(&line).unwrap();
        assert!(op.allowed_by_role(Permission::Administrator));
        assert!(!op.allowed_by_role(Permission::Service));
    }

    #[test]
    fn unknown_and_malformed_requests_have_no_operation_even_for_root() {
        for line in [
            "v2 whoami",
            "v1 whoami 0",
            "v1 password",
            "status worker extra",
            "kill worker",
            "status worker\0",
            "v1 journal worker - - 0",
            "v1 journal worker bogus - 10",
            "v1 journal worker - nope 10",
            "v1 account status root",
            "v1 lifecycle apply stale",
            "v1 lifecycle retry bad--id",
            "v1 update stage /usr/lib/appliance",
            "v1 update stage release slot-a",
            "v1 update replace-base",
            "v1 update write-policy",
            "v1 update confirm",
            "v1 policy set",
        ] {
            assert!(Operation::parse(line).is_err(), "{line}");
        }
    }

    #[test]
    fn policy_v1_grants_only_exact_read_scopes_to_the_bound_active_peer() {
        let identity = IdentitySpec::new("Test OS", "1", "test").account(AccountSpec::new(
            "reader",
            1100,
            1100,
            AccountRole::Service,
        ));
        let policy = Policy::parse(
            br#"{
                "version": 1,
                "subjects": [{
                    "account": "reader", "uid": 1100,
                    "grants": [
                        {"operation":"journal","service":"worker"},
                        {"operation":"service-status","service":"worker"},
                        {"operation":"account-status","account":"admin"},
                        {"operation":"update-status"}
                    ]
                }]
            }"#,
            &identity,
        )
        .unwrap();

        for line in [
            "status worker",
            "v1 journal worker info - 20",
            "v1 account status admin",
            "v1 update status",
        ] {
            let op = Operation::parse(line).unwrap();
            assert!(policy.allows(1100, Permission::Service, &op), "{line}");
            assert!(!policy.allows(1100, Permission::Denied, &op), "{line}");
            assert!(!policy.allows(1101, Permission::Service, &op), "{line}");
        }
        for line in [
            "status worker2",
            "restart worker",
            "v1 metrics service worker",
            "v1 journal ~ - - 20",
            "v1 journal worker2 - - 20",
            "v1 account lock admin",
            "v1 lifecycle retry init-db",
            "v1 update stage release_1",
        ] {
            let op = Operation::parse(line).unwrap();
            assert!(!policy.allows(1100, Permission::Service, &op), "{line}");
        }
    }

    #[test]
    fn validates_policy_against_identity_written_by_sdk() {
        use appliance_sdk::{ApplianceSpec, GroupSpec};
        use std::os::unix::fs::PermissionsExt;

        let id = fs::read_to_string("/proc/sys/kernel/random/uuid").unwrap();
        let root = std::env::temp_dir().join(format!("appliance-policy-{}", id.trim()));
        fs::create_dir(&root).unwrap();
        let result = std::panic::catch_unwind(|| {
            let identity = IdentitySpec::new("Test OS", "1", "test")
                .group(GroupSpec::new("readers", 1100))
                .account(AccountSpec::new("reader", 1100, 1100, AccountRole::Service));
            ApplianceSpec::new("test")
                .identity(identity)
                .service(ServiceSpec::restart("worker", "/usr/bin/worker").user(1100, 1100))
                .service(ServiceSpec::restart("prepare", "/usr/bin/prepare").user(1100, 1100))
                .service(ServiceSpec::restart("dependent", "/usr/bin/dependent").after("prepare"))
                .service(ServiceSpec::restart("privileged", "/usr/bin/privileged"))
                .service(ServiceSpec::once("job", "/usr/bin/job").user(1100, 1100))
                .write_rootfs(&root)
                .unwrap();
            Policy::validate_assembled(&root).unwrap();

            let dir = root.join("usr/lib/appliance");
            fs::create_dir_all(&dir).unwrap();
            let policy = dir.join("runtime-permissions.json");
            let custom = |name| {
                format!(
                    r#"{{"version":2,"mutation-mode":"custom","subjects":[{{"account":"reader","uid":1100,"grants":[{{"operation":"service-control","service":"{name}","action":"restart"}}]}}]}}"#
                )
            };
            let worker = custom("worker");
            let dependency = custom("prepare");
            let privileged = custom("privileged");
            let job = custom("job");
            let missing = custom("missing");
            for (json, valid) in [
                (worker.as_str(), true),
                (dependency.as_str(), false),
                (privileged.as_str(), false),
                (job.as_str(), false),
                (missing.as_str(), false),
                (
                    r#"{"version":1,"subjects":[{"account":"reader","uid":1100,"grants":[{"operation":"journal","service":"worker"}]}]}"#,
                    true,
                ),
                (
                    r#"{"version":1,"subjects":[{"account":"reader","uid":1101,"grants":[]}]}"#,
                    false,
                ),
                ("{malformed", false),
            ] {
                fs::write(&policy, json).unwrap();
                fs::set_permissions(&policy, fs::Permissions::from_mode(0o644)).unwrap();
                assert!(Policy::validate_assembled(&root).is_err());
                fs::set_permissions(&policy, fs::Permissions::from_mode(0o444)).unwrap();
                assert_eq!(Policy::validate_assembled(&root).is_ok(), valid);
                fs::remove_file(&policy).unwrap();
            }
            std::os::unix::fs::symlink("missing.json", policy).unwrap();
            assert!(Policy::validate_assembled(&root).is_err());
        });
        fs::remove_dir_all(&root).unwrap();
        if let Err(payload) = result {
            std::panic::resume_unwind(payload);
        }
    }

    #[test]
    fn rejects_invalid_policy_as_a_whole() {
        let identity = IdentitySpec::new("Test OS", "1", "test").account(AccountSpec::new(
            "reader",
            1100,
            1100,
            AccountRole::Service,
        ));
        for json in [
            r#"{"version":2,"subjects":[]}"#,
            r#"{"version":2,"mutation-mode":null,"subjects":[]}"#,
            r#"{"version":2,"mutation-mode":"legacy","subjects":[]}"#,
            r#"{"version":2,"mutation-mode":"unrestricted","subjects":[]}"#,
            r#"{"version":1,"mutation-mode":"admin-only","subjects":[]}"#,
            r#"{"version":1,"subjects":[],"root":true}"#,
            r#"{"version":1,"subjects":[{"account":"admin","uid":1000,"grants":[]}]}"#,
            r#"{"version":1,"subjects":[{"account":"reader","uid":1101,"grants":[]}]}"#,
            r#"{"version":1,"subjects":[{"account":"reader","uid":1100,"grants":[]},{"account":"reader","uid":1100,"grants":[]}]}"#,
        ] {
            assert!(Policy::parse(json.as_bytes(), &identity).is_err(), "{json}");
        }
        for (mode, action, service) in [
            ("read-only", "restart", "worker"),
            ("admin-only", "restart", "worker"),
            ("custom", "*", "worker"),
            ("custom", "exec", "worker"),
            ("custom", "restart", "*"),
            ("custom", "restart", "network"),
            ("custom", "restart", "console"),
            ("custom", "stop", "@guest-exec"),
        ] {
            let json = format!(
                r#"{{"version":2,"mutation-mode":"{mode}","subjects":[{{"account":"reader","uid":1100,"grants":[{{"operation":"service-control","action":"{action}","service":"{service}"}}]}}]}}"#
            );
            assert!(Policy::parse(json.as_bytes(), &identity).is_err(), "{json}");
        }
        let write = Operation::parse("restart worker").unwrap();
        let fallback = Policy::read_only();
        assert!(!fallback.allows(0, Permission::Root, &write));
        assert!(!fallback.allows(1000, Permission::Administrator, &write));
        assert!(fallback.allows(1000, Permission::Administrator, &Operation::Password));

        for grants in [
            r#"[{"operation":"service-control","service":"worker","action":"restart"}]"#,
            r#"[{"operation":"journal","service":"*"}]"#,
            r#"[{"operation":"journal"}]"#,
            r#"[{"operation":"account-lock","account":"admin"}]"#,
            r#"[{"operation":"system-metrics","role":"admin"}]"#,
            r#"[{"operation":"account-status","account":"absent"}]"#,
            r#"[{"operation":"system-metrics"},{"operation":"system-metrics"}]"#,
        ] {
            let json = format!(
                r#"{{"version":1,"subjects":[{{"account":"reader","uid":1100,"grants":{grants}}}]}}"#
            );
            assert!(
                Policy::parse(json.as_bytes(), &identity).is_err(),
                "{grants}"
            );
        }
    }
}
