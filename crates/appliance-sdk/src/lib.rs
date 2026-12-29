pub mod access;
pub mod build;
pub mod migration;
pub mod observe;
mod service_graph;
pub use migration::MigrationSpec;
pub use service_graph::dependency_layers;
pub mod control;
pub mod executable;
pub mod identity;
pub use identity::{AccountRole, AccountSpec, GroupSpec, IdentitySpec};
pub mod zerocopy;

use std::{
    collections::HashSet,
    error::Error,
    fmt, fs,
    net::Ipv4Addr,
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::{Component, Path, PathBuf},
    str::FromStr,
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SpecError {
    message: String,
}

impl SpecError {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl fmt::Display for SpecError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl Error for SpecError {}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Ipv4Cidr {
    address: Ipv4Addr,
    prefix: u8,
}

impl Ipv4Cidr {
    pub fn new(address: Ipv4Addr, prefix: u8) -> Result<Self, SpecError> {
        if prefix > 32 {
            return Err(SpecError::new(format!(
                "IPv4 prefix must be between 0 and 32: {prefix}"
            )));
        }
        Ok(Self { address, prefix })
    }

    pub fn address(&self) -> Ipv4Addr {
        self.address
    }

    pub fn prefix(&self) -> u8 {
        self.prefix
    }
}

impl FromStr for Ipv4Cidr {
    type Err = SpecError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let (address, prefix) = value.split_once('/').ok_or_else(|| {
            SpecError::new(format!("expected IPv4 address/prefix, got {value:?}"))
        })?;
        let address = address
            .parse::<Ipv4Addr>()
            .map_err(|_| SpecError::new(format!("invalid IPv4 address {address:?}")))?;
        let prefix = prefix
            .parse::<u8>()
            .map_err(|_| SpecError::new(format!("invalid IPv4 prefix {prefix:?}")))?;
        Self::new(address, prefix)
    }
}

impl fmt::Display for Ipv4Cidr {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}/{}", self.address, self.prefix)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum NetworkMode {
    Dhcp {
        default_route: bool,
        resolver: bool,
    },
    Static {
        address: Ipv4Cidr,
        gateway: Option<Ipv4Addr>,
        dns: Vec<Ipv4Addr>,
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NetworkInterface {
    name: String,
    mode: NetworkMode,
}

impl NetworkInterface {
    pub fn dhcp(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            mode: NetworkMode::Dhcp {
                default_route: false,
                resolver: false,
            },
        }
    }

    pub fn dhcp_default(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            mode: NetworkMode::Dhcp {
                default_route: true,
                resolver: true,
            },
        }
    }

    pub fn dhcp_resolver(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            mode: NetworkMode::Dhcp {
                default_route: false,
                resolver: true,
            },
        }
    }

    pub fn static_ipv4(
        name: impl Into<String>,
        address: impl AsRef<str>,
    ) -> Result<Self, SpecError> {
        Ok(Self {
            name: name.into(),
            mode: NetworkMode::Static {
                address: address.as_ref().parse()?,
                gateway: None,
                dns: Vec::new(),
            },
        })
    }

    pub fn default_route(mut self) -> Result<Self, SpecError> {
        if let NetworkMode::Dhcp {
            default_route,
            resolver,
        } = &mut self.mode
        {
            *default_route = true;
            *resolver = true;
            Ok(self)
        } else {
            Err(SpecError::new(
                "default_route is a DHCP option; set a gateway on static interfaces",
            ))
        }
    }

    pub fn resolver(mut self) -> Result<Self, SpecError> {
        if let NetworkMode::Dhcp { resolver, .. } = &mut self.mode {
            *resolver = true;
            Ok(self)
        } else {
            Err(SpecError::new(
                "resolver is a DHCP option; set DNS servers on static interfaces",
            ))
        }
    }

    pub fn gateway(mut self, gateway: Ipv4Addr) -> Result<Self, SpecError> {
        if let NetworkMode::Static {
            gateway: current, ..
        } = &mut self.mode
        {
            *current = Some(gateway);
            Ok(self)
        } else {
            Err(SpecError::new(
                "gateway is a static IPv4 option; use default_route for DHCP",
            ))
        }
    }

    pub fn dns_servers(
        mut self,
        dns: impl IntoIterator<Item = Ipv4Addr>,
    ) -> Result<Self, SpecError> {
        if let NetworkMode::Static { dns: current, .. } = &mut self.mode {
            *current = dns.into_iter().collect();
            Ok(self)
        } else {
            Err(SpecError::new(
                "DNS server addresses are a static IPv4 option; use resolver for DHCP",
            ))
        }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn mode(&self) -> &NetworkMode {
        &self.mode
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct NetworkConfig {
    interfaces: Vec<NetworkInterface>,
}

impl NetworkConfig {
    pub fn new(interfaces: impl IntoIterator<Item = NetworkInterface>) -> Self {
        Self {
            interfaces: interfaces.into_iter().collect(),
        }
    }

    pub fn interfaces(&self) -> &[NetworkInterface] {
        &self.interfaces
    }

    pub fn validate(&self) -> Result<(), SpecError> {
        let mut names = HashSet::new();
        let mut defaults = 0;
        let mut resolvers = 0;
        for interface in &self.interfaces {
            validate_interface_name(interface.name())?;
            if !names.insert(interface.name()) {
                return Err(SpecError::new(format!(
                    "interface {} is configured more than once",
                    interface.name()
                )));
            }
            match interface.mode() {
                NetworkMode::Dhcp {
                    default_route,
                    resolver,
                } => {
                    defaults += usize::from(*default_route);
                    resolvers += usize::from(*resolver);
                }
                NetworkMode::Static { gateway, dns, .. } => {
                    defaults += usize::from(gateway.is_some());
                    resolvers += usize::from(!dns.is_empty());
                }
            }
        }
        if defaults > 1 {
            return Err(SpecError::new(
                "only one interface may provide the default route",
            ));
        }
        if resolvers > 1 {
            return Err(SpecError::new("only one interface may provide DNS"));
        }
        Ok(())
    }

    pub fn render(&self) -> Result<String, SpecError> {
        self.validate()?;
        let lines = self
            .interfaces
            .iter()
            .map(render_network_interface)
            .collect::<Vec<_>>();
        Ok(lines_with_newline(lines))
    }

    pub fn parse(text: &str) -> Result<Self, SpecError> {
        let mut interfaces = Vec::new();
        let mut names = HashSet::new();
        for (index, raw_line) in text.lines().enumerate() {
            let line = raw_line.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            let fields: Vec<_> = line.split_whitespace().collect();
            let line_no = index + 1;
            if fields.len() < 3 || fields[0] != "interface" {
                return Err(SpecError::new(format!(
                    "invalid network config at line {line_no}"
                )));
            }
            let name = fields[1];
            validate_interface_name(name)
                .map_err(|error| SpecError::new(format!("line {line_no}: {error}")))?;
            if !names.insert(name) {
                return Err(SpecError::new(format!(
                    "interface {name} is configured more than once"
                )));
            }
            let mode = match fields[2] {
                "dhcp" if fields.len() <= 5 => {
                    if !fields[3..]
                        .iter()
                        .all(|option| matches!(*option, "default" | "resolver"))
                    {
                        return Err(SpecError::new(format!(
                            "invalid network config at line {line_no}"
                        )));
                    }
                    let default_route = fields[3..].contains(&"default");
                    let resolver = default_route || fields[3..].contains(&"resolver");
                    NetworkMode::Dhcp {
                        default_route,
                        resolver,
                    }
                }
                "static" if fields.len() == 6 => {
                    let address = fields[3]
                        .parse::<Ipv4Cidr>()
                        .map_err(|error| SpecError::new(format!("line {line_no}: {error}")))?;
                    let gateway = parse_optional_ipv4(fields[4])
                        .map_err(|error| SpecError::new(format!("line {line_no}: {error}")))?;
                    let dns = parse_dns(fields[5])
                        .map_err(|error| SpecError::new(format!("line {line_no}: {error}")))?;
                    NetworkMode::Static {
                        address,
                        gateway,
                        dns,
                    }
                }
                _ => {
                    return Err(SpecError::new(format!(
                        "invalid network config at line {line_no}"
                    )));
                }
            };
            interfaces.push(NetworkInterface {
                name: name.to_owned(),
                mode,
            });
        }
        let config = Self { interfaces };
        config.validate()?;
        Ok(config)
    }
}

fn render_network_interface(interface: &NetworkInterface) -> String {
    match interface.mode() {
        NetworkMode::Dhcp {
            default_route,
            resolver,
        } => {
            let option = if *default_route {
                " default"
            } else if *resolver {
                " resolver"
            } else {
                ""
            };
            format!("interface {} dhcp{option}", interface.name())
        }
        NetworkMode::Static {
            address,
            gateway,
            dns,
        } => {
            let gateway = gateway.map_or_else(|| "-".to_owned(), |value| value.to_string());
            let dns = if dns.is_empty() {
                "-".to_owned()
            } else {
                dns.iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(",")
            };
            format!(
                "interface {} static {address} {gateway} {dns}",
                interface.name()
            )
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ServicePolicy {
    Restart,
    Once,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ServiceOptions {
    pub environment: Vec<(String, String)>,
    pub directory: Option<String>,
    pub after: Vec<String>,
    pub ready_file: Option<String>,
    pub log_file: Option<String>,
    pub restart_delay: u32,
    pub readiness_timeout: u32,
    pub startup_timeout: u32,
    pub health_file: Option<String>,
    pub health_timeout: u32,
    pub restart_limit: u32,
    pub max_restart_delay: u32,
    pub identity: Option<(u32, u32)>,
}
impl Default for ServiceOptions {
    fn default() -> Self {
        Self {
            environment: Vec::new(),
            directory: None,
            after: Vec::new(),
            ready_file: None,
            log_file: None,
            restart_delay: 1,
            readiness_timeout: 30,
            startup_timeout: 0,
            health_file: None,
            health_timeout: 5,
            restart_limit: 8,
            max_restart_delay: 60,
            identity: None,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ServiceSpec {
    name: String,
    policy: ServicePolicy,
    program: String,
    args: Vec<String>,
    options: ServiceOptions,
}

impl ServiceSpec {
    pub fn restart(name: impl Into<String>, program: impl Into<String>) -> Self {
        Self::new(name, ServicePolicy::Restart, program)
    }

    pub fn once(name: impl Into<String>, program: impl Into<String>) -> Self {
        Self::new(name, ServicePolicy::Once, program)
    }

    fn new(name: impl Into<String>, policy: ServicePolicy, program: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            policy,
            program: program.into(),
            args: Vec::new(),
            options: ServiceOptions::default(),
        }
    }

    pub fn arg(mut self, arg: impl Into<String>) -> Self {
        self.args.push(arg.into());
        self
    }

    pub fn args(mut self, args: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.args.extend(args.into_iter().map(Into::into));
        self
    }

    pub fn env(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.options.environment.push((key.into(), value.into()));
        self
    }
    pub fn working_directory(mut self, path: impl Into<String>) -> Self {
        self.options.directory = Some(path.into());
        self
    }
    pub fn after(mut self, service: impl Into<String>) -> Self {
        self.options.after.push(service.into());
        self
    }
    pub fn ready_file(mut self, path: impl Into<String>) -> Self {
        self.options.ready_file = Some(path.into());
        self
    }
    pub fn log_file(mut self, path: impl Into<String>) -> Self {
        self.options.log_file = Some(path.into());
        self
    }
    pub fn restart_delay(mut self, seconds: u32) -> Self {
        self.options.restart_delay = seconds;
        self
    }
    /// Run with a declared guest account's primary UID/GID.
    pub fn run_as(self, account: &AccountSpec) -> Self {
        self.user(account.uid, account.gid)
    }

    /// Run under numeric guest UID/GID. PID 1 opens logs before dropping identity.
    pub fn user(mut self, uid: u32, gid: u32) -> Self {
        self.options.identity = Some((uid, gid));
        self
    }
    /// Seconds to wait for ready_file; zero disables this timeout.
    pub fn readiness_timeout(mut self, seconds: u32) -> Self {
        self.options.readiness_timeout = seconds;
        self
    }
    /// Deadline for successful completion of a one-shot service. Zero disables it.
    pub fn startup_timeout(mut self, seconds: u32) -> Self {
        self.options.startup_timeout = seconds;
        self
    }
    /// A ready long-running service must maintain this marker.
    pub fn health_file(mut self, path: impl Into<String>, grace_seconds: u32) -> Self {
        self.options.health_file = Some(path.into());
        self.options.health_timeout = grace_seconds;
        self
    }
    /// Consecutive failures before the service needs a manual start or restart.
    pub fn restart_limit(mut self, attempts: u32) -> Self {
        self.options.restart_limit = attempts;
        self
    }
    pub fn max_restart_delay(mut self, seconds: u32) -> Self {
        self.options.max_restart_delay = seconds;
        self
    }
    pub fn options(&self) -> &ServiceOptions {
        &self.options
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn policy(&self) -> ServicePolicy {
        self.policy
    }

    pub fn program(&self) -> &str {
        &self.program
    }

    pub fn arguments(&self) -> &[String] {
        &self.args
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ServiceConfig {
    services: Vec<ServiceSpec>,
}

impl ServiceConfig {
    pub fn new(services: impl IntoIterator<Item = ServiceSpec>) -> Self {
        Self {
            services: services.into_iter().collect(),
        }
    }

    pub fn services(&self) -> &[ServiceSpec] {
        &self.services
    }

    pub fn validate(&self) -> Result<(), SpecError> {
        let mut names = HashSet::new();
        for service in &self.services {
            validate_name(service.name(), "service")?;
            if !names.insert(service.name()) {
                return Err(SpecError::new(format!(
                    "service {} is configured more than once",
                    service.name()
                )));
            }
            validate_token(service.program(), "service executable")?;
            if !service.program().starts_with('/') {
                return Err(SpecError::new(format!(
                    "service executable must be an absolute path: {:?}",
                    service.program()
                )));
            }
            for arg in service.arguments() {
                validate_token(arg, "service argument")?;
            }
            for (key, value) in &service.options.environment {
                if key.is_empty()
                    || key.as_bytes()[0].is_ascii_digit()
                    || !key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                    || value.contains('\0')
                {
                    return Err(SpecError::new("invalid service environment"));
                }
            }
            for path in [
                &service.options.directory,
                &service.options.ready_file,
                &service.options.health_file,
                &service.options.log_file,
            ]
            .into_iter()
            .flatten()
            {
                validate_rootfs_destination(Path::new(path))?;
                if path.contains('\0') {
                    return Err(SpecError::new("NUL in service path"));
                }
            }
        }
        for service in &self.services {
            let options = service.options();
            if options.restart_limit == 0
                || options.max_restart_delay == 0
                || options.health_file.is_some()
                    && (service.policy() == ServicePolicy::Once || options.health_timeout == 0)
                || options.startup_timeout > 0 && service.policy() != ServicePolicy::Once
            {
                return Err(SpecError::new(format!(
                    "invalid lifecycle options for {}",
                    service.name()
                )));
            }
        }
        dependency_layers(
            self.services
                .iter()
                .map(|s| (s.name(), s.options().after.as_slice())),
        )?;
        Ok(())
    }

    pub fn render_options(&self) -> Result<String, SpecError> {
        self.validate()?;
        let mut lines = Vec::new();
        for s in &self.services {
            let o = &s.options;
            for (key, value) in &o.environment {
                lines.push(format!("{} env {} {}", s.name, key, hex_encode(value)));
            }
            for (key, value) in [
                ("directory", &o.directory),
                ("ready", &o.ready_file),
                ("health", &o.health_file),
                ("log", &o.log_file),
            ] {
                if let Some(value) = value {
                    lines.push(format!("{} {} {}", s.name, key, hex_encode(value)));
                }
            }
            for dependency in &o.after {
                lines.push(format!("{} after {}", s.name, dependency));
            }
            lines.push(format!("{} delay {}", s.name, o.restart_delay));
            lines.push(format!("{} ready-timeout {}", s.name, o.readiness_timeout));
            let default = ServiceOptions::default();
            for (key, value, baseline) in [
                (
                    "startup-timeout",
                    o.startup_timeout,
                    default.startup_timeout,
                ),
                ("health-timeout", o.health_timeout, default.health_timeout),
                ("restart-limit", o.restart_limit, default.restart_limit),
                ("max-delay", o.max_restart_delay, default.max_restart_delay),
            ] {
                if value != baseline {
                    lines.push(format!("{} {key} {value}", s.name));
                }
            }
            if let Some((uid, gid)) = o.identity {
                lines.push(format!("{} identity {} {}", s.name, uid, gid));
            }
        }
        Ok(lines_with_newline(lines))
    }
    pub fn parse_with_options(text: &str, options: &str) -> Result<Self, SpecError> {
        let mut config = Self::parse(text)?;
        for line in options
            .lines()
            .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
        {
            let fields: Vec<_> = line.split_whitespace().collect();
            if fields.len() < 3 {
                return Err(SpecError::new("invalid service option"));
            }
            let s = config
                .services
                .iter_mut()
                .find(|s| s.name == fields[0])
                .ok_or_else(|| SpecError::new("option references unknown service"))?;
            match (fields[1], fields.len()) {
                ("env", 4) => s
                    .options
                    .environment
                    .push((fields[2].to_owned(), hex_decode(fields[3])?)),
                ("directory", 3) => s.options.directory = Some(hex_decode(fields[2])?),
                ("ready", 3) => s.options.ready_file = Some(hex_decode(fields[2])?),
                ("health", 3) => s.options.health_file = Some(hex_decode(fields[2])?),
                ("log", 3) => s.options.log_file = Some(hex_decode(fields[2])?),
                ("after", 3) => s.options.after.push(fields[2].to_owned()),
                ("identity", 4) => {
                    s.options.identity = Some((
                        fields[2]
                            .parse()
                            .map_err(|_| SpecError::new("invalid UID"))?,
                        fields[3]
                            .parse()
                            .map_err(|_| SpecError::new("invalid GID"))?,
                    ))
                }
                (key, 3)
                    if matches!(
                        key,
                        "ready-timeout"
                            | "startup-timeout"
                            | "health-timeout"
                            | "restart-limit"
                            | "max-delay"
                            | "delay"
                    ) =>
                {
                    let number = fields[2]
                        .parse()
                        .map_err(|_| SpecError::new(format!("invalid service {key}")))?;
                    match key {
                        "ready-timeout" => s.options.readiness_timeout = number,
                        "startup-timeout" => s.options.startup_timeout = number,
                        "health-timeout" => s.options.health_timeout = number,
                        "restart-limit" => s.options.restart_limit = number,
                        "max-delay" => s.options.max_restart_delay = number,
                        _ => s.options.restart_delay = number,
                    }
                }
                _ => return Err(SpecError::new("unknown service option")),
            }
        }
        config.validate()?;
        Ok(config)
    }

    pub fn render(&self) -> Result<String, SpecError> {
        self.validate()?;
        let lines = self
            .services
            .iter()
            .map(|service| {
                let policy = match service.policy() {
                    ServicePolicy::Restart => "restart",
                    ServicePolicy::Once => "once",
                };
                let mut line = format!("{} {policy} {}", service.name(), service.program());
                for arg in service.arguments() {
                    line.push(' ');
                    line.push_str(arg);
                }
                line
            })
            .collect::<Vec<_>>();
        Ok(lines_with_newline(lines))
    }

    pub fn parse(text: &str) -> Result<Self, SpecError> {
        let mut services = Vec::new();
        for (index, raw_line) in text.lines().enumerate() {
            let line = raw_line.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            let fields: Vec<_> = line.split_whitespace().collect();
            if fields.len() < 3 {
                return Err(SpecError::new(format!(
                    "invalid service config at line {}",
                    index + 1
                )));
            }
            let policy = match fields[1] {
                "restart" => ServicePolicy::Restart,
                "once" => ServicePolicy::Once,
                _ => {
                    return Err(SpecError::new(format!(
                        "invalid service policy at line {}",
                        index + 1
                    )));
                }
            };
            let service = ServiceSpec {
                name: fields[0].to_owned(),
                policy,
                program: fields[2].to_owned(),
                args: fields[3..].iter().map(|arg| (*arg).to_owned()).collect(),
                options: ServiceOptions::default(),
            };
            services.push(service);
        }
        let config = Self { services };
        config.validate()?;
        Ok(config)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StoragePolicy {
    Optional,
    Required,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StorageSpec {
    policy: StoragePolicy,
    filesystem: String,
    devices: Vec<String>,
}

impl StorageSpec {
    pub fn optional_ext4(devices: impl IntoIterator<Item = impl Into<String>>) -> Self {
        Self::new(StoragePolicy::Optional, "ext4", devices)
    }

    pub fn required_ext4(devices: impl IntoIterator<Item = impl Into<String>>) -> Self {
        Self::new(StoragePolicy::Required, "ext4", devices)
    }

    fn new(
        policy: StoragePolicy,
        filesystem: impl Into<String>,
        devices: impl IntoIterator<Item = impl Into<String>>,
    ) -> Self {
        Self {
            policy,
            filesystem: filesystem.into(),
            devices: devices.into_iter().map(Into::into).collect(),
        }
    }

    pub fn policy(&self) -> StoragePolicy {
        self.policy
    }

    pub fn filesystem(&self) -> &str {
        &self.filesystem
    }

    pub fn devices(&self) -> &[String] {
        &self.devices
    }

    fn validate(&self) -> Result<(), SpecError> {
        if self.filesystem != "ext4" {
            return Err(SpecError::new(format!(
                "unsupported storage filesystem {:?}",
                self.filesystem
            )));
        }
        if self.devices.is_empty() {
            return Err(SpecError::new("storage requires at least one device"));
        }
        let mut seen = HashSet::new();
        for device in &self.devices {
            if !device.starts_with("/dev/")
                || !device
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"/_.-".contains(&byte))
            {
                return Err(SpecError::new(format!(
                    "invalid storage device path {device:?}"
                )));
            }
            if !seen.insert(device) {
                return Err(SpecError::new(format!(
                    "storage device {device} is listed more than once"
                )));
            }
        }
        Ok(())
    }

    fn render(&self) -> String {
        let policy = match self.policy {
            StoragePolicy::Optional => "optional",
            StoragePolicy::Required => "required",
        };
        format!("{policy} {} {}\n", self.filesystem, self.devices.join(","))
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct StorageConfig {
    storage: Option<StorageSpec>,
}

impl StorageConfig {
    pub fn new(storage: Option<StorageSpec>) -> Self {
        Self { storage }
    }

    pub fn storage(&self) -> Option<&StorageSpec> {
        self.storage.as_ref()
    }

    pub fn render(&self) -> Result<String, SpecError> {
        if let Some(storage) = &self.storage {
            storage.validate()?;
            Ok(storage.render())
        } else {
            Ok(String::new())
        }
    }

    pub fn parse(text: &str) -> Result<Self, SpecError> {
        let entries = text
            .lines()
            .map(|line| line.split('#').next().unwrap_or("").trim())
            .filter(|line| !line.is_empty())
            .collect::<Vec<_>>();
        if entries.is_empty() {
            return Ok(Self::default());
        }
        if entries.len() != 1 {
            return Err(SpecError::new(
                "storage config must contain one storage entry",
            ));
        }
        let fields = entries[0].split_whitespace().collect::<Vec<_>>();
        if fields.len() != 3 {
            return Err(SpecError::new(
                "expected 'optional|required ext4 DEVICES' in storage config",
            ));
        }
        let policy = match fields[0] {
            "optional" => StoragePolicy::Optional,
            "required" => StoragePolicy::Required,
            _ => {
                return Err(SpecError::new(
                    "expected 'optional|required ext4 DEVICES' in storage config",
                ));
            }
        };
        let storage = StorageSpec {
            policy,
            filesystem: fields[1].to_owned(),
            devices: fields[2].split(',').map(str::to_owned).collect(),
        };
        storage.validate()?;
        Ok(Self {
            storage: Some(storage),
        })
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RootfsFile {
    source: PathBuf,
    destination: PathBuf,
    mode: u32,
    owner: Option<(u32, u32)>,
}

impl RootfsFile {
    pub fn new(source: impl Into<PathBuf>, destination: impl Into<PathBuf>, mode: u32) -> Self {
        Self {
            source: source.into(),
            destination: destination.into(),
            mode,
            owner: None,
        }
    }

    /// Assigns ownership to a declared guest account and group at image packing.
    pub fn owner(mut self, uid: u32, gid: u32) -> Self {
        self.owner = Some((uid, gid));
        self
    }

    pub fn source(&self) -> &Path {
        &self.source
    }

    pub fn destination(&self) -> &Path {
        &self.destination
    }

    pub fn mode(&self) -> u32 {
        self.mode
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CommandSpec {
    name: String,
    source: PathBuf,
    rust_target: Option<String>,
}

impl CommandSpec {
    /// Installs a prebuilt, guest-compatible executable.
    pub fn new(name: impl Into<String>, source: impl Into<PathBuf>) -> Self {
        Self {
            name: name.into(),
            source: source.into(),
            rust_target: None,
        }
    }

    /// Declares a Cargo binary for the CLI to cross-compile and install.
    pub fn rust_binary(name: impl Into<String>, target: impl Into<String>) -> Self {
        let target_directory =
            host_cargo_target_directory().unwrap_or_else(|| PathBuf::from("target"));
        Self::rust_binary_in(name, target, target_directory)
    }

    /// Declares a Cargo binary using an explicit project target directory.
    pub fn rust_binary_in(
        name: impl Into<String>,
        target: impl Into<String>,
        target_directory: impl AsRef<Path>,
    ) -> Self {
        let target = target.into();
        let mut command = Self::cargo_release_in(name, &target, target_directory);
        command.rust_target = Some(target);
        command
    }

    /// Points at `target/x86_64-unknown-linux-musl/release/{binary}` relative
    /// to the running host builder's Cargo target directory. Pass `examples/name`
    /// as `binary` for a Cargo example target.
    pub fn cargo_release(name: impl Into<String>, binary: impl AsRef<Path>) -> Self {
        let target_directory =
            host_cargo_target_directory().unwrap_or_else(|| PathBuf::from("target"));
        Self::cargo_release_in(name, binary, target_directory)
    }

    /// Uses an explicit Cargo target directory, useful when the builder and
    /// appliance binary live in separate Cargo projects.
    pub fn cargo_release_in(
        name: impl Into<String>,
        binary: impl AsRef<Path>,
        target_directory: impl AsRef<Path>,
    ) -> Self {
        Self::new(
            name,
            target_directory
                .as_ref()
                .join("x86_64-unknown-linux-musl/release")
                .join(binary),
        )
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn source(&self) -> &Path {
        &self.source
    }
}

pub mod prelude {
    pub use crate::{
        AccountRole, AccountSpec, ApplianceSpec, CommandSpec, GroupSpec, IdentitySpec, Ipv4Cidr,
        MigrationSpec, NetworkConfig, NetworkInterface, NetworkMode, RootfsFile, ServiceConfig,
        ServicePolicy, ServiceSpec, StorageConfig, StoragePolicy, StorageSpec,
    };
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ApplianceSpec {
    name: String,
    identity: Option<IdentitySpec>,
    network: NetworkConfig,
    services: ServiceConfig,
    storage: Option<StorageSpec>,
    files: Vec<RootfsFile>,
    commands: Vec<CommandSpec>,
    source_root: Option<PathBuf>,
    persistent: Vec<PathBuf>,
    migrations: Vec<MigrationSpec>,
}

impl ApplianceSpec {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            identity: None,
            network: NetworkConfig::default(),
            services: ServiceConfig::new([
                ServiceSpec::restart("network", "/bin/appliance-net").arg("run"),
                ServiceSpec::restart("console", "/bin/busybox").args([
                    "setsid",
                    "/bin/cttyhack",
                    "/bin/busybox",
                    "login",
                ]),
            ]),
            storage: None,
            files: Vec::new(),
            commands: Vec::new(),
            source_root: None,
            persistent: Vec::new(),
            migrations: Vec::new(),
        }
    }

    pub fn identity(mut self, identity: IdentitySpec) -> Self {
        self.identity = Some(identity);
        self
    }

    pub fn interface(mut self, interface: NetworkInterface) -> Self {
        self.network.interfaces.push(interface);
        self
    }

    pub fn service(mut self, service: ServiceSpec) -> Self {
        if let Some(existing) = self
            .services
            .services
            .iter_mut()
            .find(|existing| existing.name() == service.name())
        {
            *existing = service;
        } else {
            self.services.services.push(service);
        }
        self
    }

    pub fn remove_service(mut self, name: &str) -> Self {
        self.services
            .services
            .retain(|service| service.name() != name);
        self
    }

    pub fn storage(mut self, storage: StorageSpec) -> Self {
        self.storage = Some(storage);
        self
    }

    pub fn file(mut self, file: RootfsFile) -> Self {
        self.files.push(file);
        self
    }

    pub fn command(mut self, command: CommandSpec) -> Self {
        self.commands.push(command);
        self
    }

    pub fn migration(mut self, migration: MigrationSpec) -> Self {
        self.migrations.push(migration);
        self
    }

    /// Persist a directory across image replacements. Existing image contents
    /// seed the data directory only on its first creation.
    pub fn persistent_directory(mut self, directory: impl Into<PathBuf>) -> Self {
        self.persistent.push(directory.into());
        self
    }

    /// Resolves relative command and asset paths from the VA project directory.
    pub fn source_root(mut self, directory: impl Into<PathBuf>) -> Self {
        self.source_root = Some(directory.into());
        self
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn network(&self) -> &NetworkConfig {
        &self.network
    }

    pub fn services(&self) -> &ServiceConfig {
        &self.services
    }

    pub fn storage_config(&self) -> Option<&StorageSpec> {
        self.storage.as_ref()
    }

    pub fn commands(&self) -> &[CommandSpec] {
        &self.commands
    }

    pub fn validate(&self) -> Result<(), SpecError> {
        validate_name(&self.name, "appliance")?;
        if let Some(identity) = &self.identity {
            identity.validate()?;
        }
        self.network.validate()?;
        self.services.validate()?;
        for (i, path) in self.persistent.iter().enumerate() {
            validate_rootfs_destination(path)?;
            let value = path
                .to_str()
                .ok_or_else(|| SpecError::new("non UTF-8 persistent path"))?;
            validate_token(value, "persistent directory")?;
            if [
                "/proc", "/sys", "/dev", "/run", "/tmp", "/data", "/etc", "/bin", "/usr", "/sbin",
                "/lib",
            ]
            .iter()
            .any(|base| path == Path::new(base) || path.starts_with(base))
            {
                return Err(SpecError::new(
                    "persistent directories must be application data paths, such as /srv/app or /opt/app/state",
                ));
            }
            if self.persistent[..i]
                .iter()
                .any(|p| path.starts_with(p) || p.starts_with(path))
            {
                return Err(SpecError::new("overlapping persistent directories"));
            }
        }
        if let Some(storage) = &self.storage {
            storage.validate()?;
        }
        let mut migrations = HashSet::new();
        for migration in &self.migrations {
            migration.validate()?;
            if !migrations.insert(migration.service().name()) {
                return Err(SpecError::new("duplicate migration name"));
            }
        }
        let mut command_names = HashSet::new();
        for command in &self.commands {
            validate_name(command.name(), "command")?;
            if let Some(target) = &command.rust_target {
                validate_name(target, "Cargo binary target")?;
                if !target.as_bytes()[0].is_ascii_alphanumeric() || target.contains('.') {
                    return Err(SpecError::new(format!(
                        "invalid Cargo binary target {target:?}"
                    )));
                }
            }
            if command.source().as_os_str().is_empty() {
                return Err(SpecError::new(format!(
                    "command {} has an empty source path",
                    command.name()
                )));
            }
            if !command_names.insert(command.name()) {
                return Err(SpecError::new(format!(
                    "command {} is configured more than once",
                    command.name()
                )));
            }
        }
        let mut destinations = HashSet::new();
        for file in &self.files {
            validate_rootfs_destination(file.destination())?;
            if matches!(
                file.destination().to_str(),
                Some(
                    "/etc/appliance/network.conf"
                        | "/etc/appliance/services.conf"
                        | "/etc/appliance/service-options.conf"
                        | "/etc/appliance/persistent.conf"
                        | "/etc/appliance/migrations.conf"
                        | "/etc/appliance/storage.conf"
                        | "/etc/appliance/identity.conf"
                        | "/etc/appliance/ownership.conf"
                        | "/etc/hostname"
                        | "/etc/os-release"
                        | "/etc/passwd"
                        | "/etc/group"
                        | "/etc/shadow"
                        | "/etc/motd"
                )
            ) {
                return Err(SpecError::new(format!(
                    "{} is generated from appliance resources and cannot be replaced by a file asset",
                    file.destination().display()
                )));
            }
            if file.mode() > 0o777 {
                return Err(SpecError::new(format!(
                    "invalid file mode {:o} for {}",
                    file.mode(),
                    file.destination().display()
                )));
            }
            if let Some((uid, gid)) = file.owner {
                let declared = self.identity.as_ref().is_some_and(|identity| {
                    identity.accounts.iter().any(|account| account.uid == uid)
                        && identity.groups.iter().any(|group| group.gid == gid)
                });
                if !declared
                    || file.mode() & 0o111 != 0
                    || ![Path::new("/opt"), Path::new("/srv"), Path::new("/var/lib")]
                        .iter()
                        .any(|base| {
                            file.destination().starts_with(base) && file.destination() != *base
                        })
                    || file
                        .destination()
                        .to_str()
                        .is_none_or(|path| path.chars().any(char::is_whitespace))
                {
                    return Err(SpecError::new(
                        "owned files must be non-executable application data with a declared UID and GID",
                    ));
                }
            }
            if !destinations.insert(file.destination()) {
                return Err(SpecError::new(format!(
                    "rootfs destination {} is configured more than once",
                    file.destination().display()
                )));
            }
            if self.commands.iter().any(|command| {
                file.destination() == Path::new("/usr/bin").join(command.name())
                    || file.destination() == Path::new("/bin").join(command.name())
            }) {
                return Err(SpecError::new(format!(
                    "rootfs file {} conflicts with a declared command",
                    file.destination().display()
                )));
            }
        }
        Ok(())
    }

    pub fn render_configs(&self) -> Result<ConfigBundle, SpecError> {
        self.validate()?;
        Ok(ConfigBundle {
            network: self.network.render()?,
            migrations: self
                .migrations
                .iter()
                .map(MigrationSpec::render)
                .collect::<Result<Vec<_>, _>>()?
                .join(""),
            services: self.services.render()?,
            service_options: self.services.render_options()?,
            storage: StorageConfig::new(self.storage.clone()).render()?,
            persistent: lines_with_newline(
                self.persistent
                    .iter()
                    .map(|p| p.display().to_string())
                    .collect(),
            ),
        })
    }

    /// Writes the generated files into an existing or newly created
    /// `/etc/appliance` directory. The supplied path is the directory itself.
    /// Use an exclusively controlled directory. Generated files must be regular
    /// files without additional hard links.
    pub fn write_configs_to(&self, directory: impl AsRef<Path>) -> std::io::Result<()> {
        let bundle = self
            .render_configs()
            .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidInput, error))?;
        write_config_bundle(directory.as_ref(), bundle)
    }

    /// Generates appliance configs and installs declared files under a rootfs.
    /// Use an exclusively controlled rootfs. Generated config destinations
    /// must be regular files without additional hard links.
    pub fn write_rootfs(&self, rootfs: impl AsRef<Path>) -> std::io::Result<()> {
        let bundle = self
            .render_configs()
            .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidInput, error))?;
        let rootfs = rootfs.as_ref();
        fs::create_dir_all(rootfs)?;
        for command in &self.commands {
            let existing = rootfs.join("bin").join(command.name());
            if fs::symlink_metadata(&existing).is_ok() {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::AlreadyExists,
                    format!(
                        "command '{}' conflicts with an existing /bin command; choose a unique name",
                        command.name()
                    ),
                ));
            }
        }
        rootfs_directory(rootfs, Path::new("etc/appliance"))?;
        let identity = self.identity.clone().unwrap_or_else(|| {
            IdentitySpec::new("Appliance OS", env!("CARGO_PKG_VERSION"), &self.name)
        });
        write_generated(
            rootfs.join("etc/hostname"),
            format!("{}\n", identity.hostname),
        )?;
        let config = rootfs.join("etc/appliance");
        write_config_bundle(&config, bundle)?;
        write_generated(
            config.join("identity.conf"),
            identity.render().map_err(std::io::Error::other)?,
        )?;
        let ownership = self
            .files
            .iter()
            .filter_map(|file| {
                file.owner
                    .map(|(uid, gid)| format!("{uid} {gid} {}\n", file.destination().display()))
            })
            .collect::<String>();
        write_generated(config.join("ownership.conf"), ownership)?;
        for file in &self.files {
            let relative = file
                .destination()
                .strip_prefix("/")
                .expect("rootfs destinations were validated as absolute");
            let destination = rootfs.join(relative);
            let source = resolve_source(file.source(), self.source_root.as_deref());
            install_file(rootfs, &source, &destination, file.mode())?;
        }
        for command in &self.commands {
            let destination = rootfs.join("usr/bin").join(command.name());
            let source = resolve_source(command.source(), self.source_root.as_deref());
            executable::validate_guest_executable(&source, rootfs)?;
            install_file(rootfs, &source, &destination, 0o755)?;
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ConfigBundle {
    pub network: String,
    pub services: String,
    pub service_options: String,
    pub storage: String,
    pub persistent: String,
    pub migrations: String,
}

// As with rootfs_directory, the caller owns the staging tree throughout the build.
fn write_generated(path: PathBuf, contents: String) -> std::io::Result<()> {
    use std::io::Write;
    let mut file = match fs::symlink_metadata(&path) {
        Ok(meta) if meta.is_file() && meta.nlink() == 1 => {
            let file = fs::OpenOptions::new().write(true).open(&path)?;
            let opened = file.metadata()?;
            if opened.dev() != meta.dev() || opened.ino() != meta.ino() || opened.nlink() != 1 {
                return Err(std::io::Error::other("generated file changed during build"));
            }
            file.set_len(0)?;
            file
        }
        Ok(_) => {
            return Err(std::io::Error::other(format!(
                "expected a regular config file with a single link: {}",
                path.display()
            )));
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => fs::File::create_new(path)?,
        Err(error) => return Err(error),
    };
    file.write_all(contents.as_bytes())
}

fn write_config_bundle(directory: &Path, bundle: ConfigBundle) -> std::io::Result<()> {
    fs::create_dir_all(directory)?;
    write_generated(directory.join("network.conf"), bundle.network)?;
    write_generated(directory.join("services.conf"), bundle.services)?;
    write_generated(
        directory.join("service-options.conf"),
        bundle.service_options,
    )?;
    write_generated(directory.join("storage.conf"), bundle.storage)?;
    write_generated(directory.join("persistent.conf"), bundle.persistent)?;
    write_generated(directory.join("migrations.conf"), bundle.migrations)?;
    Ok(())
}

fn rootfs_directory(rootfs: &Path, relative: &Path) -> std::io::Result<()> {
    let mut directory = rootfs.to_path_buf();
    for component in relative.iter() {
        directory.push(component);
        match fs::symlink_metadata(&directory) {
            Ok(metadata) if metadata.is_dir() => {}
            Ok(_) => {
                return Err(std::io::Error::other(format!(
                    "guest destination parent is not a real directory: {}",
                    directory.display()
                )));
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                fs::create_dir(&directory)?
            }
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

fn install_file(
    rootfs: &Path,
    source: &Path,
    destination: &Path,
    mode: u32,
) -> std::io::Result<()> {
    let parent = destination.parent().ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "destination has no parent",
        )
    })?;
    rootfs_directory(
        rootfs,
        parent.strip_prefix(rootfs).map_err(std::io::Error::other)?,
    )?;
    let file_name = destination.file_name().ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "destination has no filename",
        )
    })?;
    let mut temporary_name = file_name.to_os_string();
    temporary_name.push(format!(".appliance-sdk-{}.tmp", std::process::id()));
    let temporary = parent.join(temporary_name);
    match fs::remove_file(&temporary) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let result = (|| {
        fs::copy(source, &temporary)?;
        fs::set_permissions(&temporary, fs::Permissions::from_mode(mode))?;
        fs::rename(&temporary, destination)
    })();
    if result.is_err() {
        let _ = fs::remove_file(temporary);
    }
    result.map(|_| ())
}

fn host_cargo_target_directory() -> Option<PathBuf> {
    let executable = std::env::current_exe().ok()?;
    let mut directory = executable.parent()?.to_path_buf();
    if directory.file_name().is_some_and(|name| name == "examples") {
        directory.pop();
    }
    if !directory
        .file_name()
        .is_some_and(|name| name == "release" || name == "debug")
    {
        return None;
    }
    directory.pop();
    Some(directory)
}

fn resolve_source(source: &Path, source_root: Option<&Path>) -> PathBuf {
    if source.is_absolute() {
        source.to_path_buf()
    } else if let Some(root) = source_root {
        root.join(source)
    } else {
        source.to_path_buf()
    }
}

fn validate_name(value: &str, kind: &str) -> Result<(), SpecError> {
    if value.is_empty()
        || value.len() > 64
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_.-".contains(&byte))
    {
        return Err(SpecError::new(format!("invalid {kind} name {value:?}")));
    }
    Ok(())
}

fn validate_interface_name(name: &str) -> Result<(), SpecError> {
    if name.is_empty()
        || name.len() > 15
        || !name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_.:-".contains(&byte))
    {
        return Err(SpecError::new(format!("invalid interface name {name:?}")));
    }
    Ok(())
}

fn validate_token(value: &str, kind: &str) -> Result<(), SpecError> {
    if value.is_empty() || value.contains('#') || value.chars().any(char::is_whitespace) {
        return Err(SpecError::new(format!("invalid {kind} {value:?}")));
    }
    Ok(())
}

fn validate_rootfs_destination(destination: &Path) -> Result<(), SpecError> {
    let mut has_filename = false;
    if !destination.is_absolute() {
        return Err(SpecError::new(format!(
            "rootfs destination must be absolute: {}",
            destination.display()
        )));
    }
    for component in destination.components() {
        match component {
            Component::Normal(_) => has_filename = true,
            Component::RootDir => {}
            Component::ParentDir | Component::CurDir | Component::Prefix(_) => {
                return Err(SpecError::new(format!(
                    "rootfs destination contains an invalid component: {}",
                    destination.display()
                )));
            }
        }
    }
    if !has_filename {
        return Err(SpecError::new(format!(
            "rootfs destination must name a file below root: {}",
            destination.display()
        )));
    }
    Ok(())
}

fn parse_optional_ipv4(value: &str) -> Result<Option<Ipv4Addr>, SpecError> {
    if value == "-" {
        Ok(None)
    } else {
        value
            .parse()
            .map(Some)
            .map_err(|_| SpecError::new(format!("invalid IPv4 address {value:?}")))
    }
}

fn parse_dns(value: &str) -> Result<Vec<Ipv4Addr>, SpecError> {
    if value == "-" {
        return Ok(Vec::new());
    }
    value
        .split(',')
        .map(|server| {
            server
                .parse()
                .map_err(|_| SpecError::new(format!("invalid DNS IPv4 address {server:?}")))
        })
        .collect()
}

fn lines_with_newline(lines: Vec<String>) -> String {
    if lines.is_empty() {
        String::new()
    } else {
        format!("{}\n", lines.join("\n"))
    }
}

fn hex_encode(value: &str) -> String {
    if value.is_empty() {
        return "-".to_owned();
    }
    value
        .as_bytes()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
fn hex_decode(value: &str) -> Result<String, SpecError> {
    if value == "-" {
        return Ok(String::new());
    }
    if !value.is_ascii() || !value.len().is_multiple_of(2) {
        return Err(SpecError::new("invalid encoded value"));
    }
    let bytes = (0..value.len())
        .step_by(2)
        .map(|i| {
            u8::from_str_radix(&value[i..i + 2], 16)
                .map_err(|_| SpecError::new("invalid encoded value"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    String::from_utf8(bytes).map_err(|_| SpecError::new("invalid UTF-8 value"))
}
