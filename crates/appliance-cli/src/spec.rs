//! Translate data providers to the backend's typed Rust SDK build entry point.
use crate::{Project, Result, cache, digest, lifecycle, run};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write,
    fs,
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Python {
    script: PathBuf,
    timeout: u64,
}

impl Python {
    pub fn validate(&self) -> Result<()> {
        lifecycle::relative(&self.script, "python.script")?;
        lifecycle::validate_timeout(self.timeout, "python")
    }

    fn generate(&self, project: &Path, work: &Path) -> Result<Spec> {
        let script = lifecycle::scoped(project, &self.script, "python.script")?;
        let output = work.join("python-spec.json");
        let file = fs::File::create_new(&output)?;
        let mut command = lifecycle::command("python3", project);
        command
            .args(["-E", "-s", "-B"])
            .arg(script)
            .env("APPLIANCE_PROJECT_DIR", project)
            .env("APPLIANCE_BUILD_DIR", work)
            .stdout(Stdio::from(file));
        lifecycle::run(&mut command, self.timeout, "python system spec")?;
        const LIMIT: u64 = 1024 * 1024;
        let mut data = Vec::new();
        fs::File::open(output)?
            .take(LIMIT + 1)
            .read_to_end(&mut data)?;
        if data.len() as u64 > LIMIT {
            return Err("python system spec exceeds 1 MiB".into());
        }
        let spec = serde_json::from_slice(&data)
            .map_err(|error| format!("python system spec JSON: {error}"))?;
        Ok(spec)
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Spec {
    version: u32,
    #[serde(default)]
    network: Vec<Interface>,
    #[serde(default)]
    services: Vec<Service>,
    #[serde(default)]
    commands: Vec<Binary>,
    #[serde(default)]
    files: Vec<File>,
    #[serde(default)]
    persistent: Vec<String>,
    storage: Option<Storage>,
    identity: Option<Identity>,
    #[serde(default)]
    migrations: Vec<Migration>,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "mode", rename_all = "kebab-case", deny_unknown_fields)]
enum Interface {
    Dhcp {
        name: String,
        #[serde(default)]
        default_route: bool,
        #[serde(default)]
        resolver: bool,
    },
    Static {
        name: String,
        address: String,
        gateway: Option<std::net::Ipv4Addr>,
        #[serde(default)]
        dns: Vec<std::net::Ipv4Addr>,
    },
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Service {
    name: String,
    program: String,
    policy: Policy,
    #[serde(default)]
    args: Vec<String>,
    #[serde(default)]
    after: Vec<String>,
    #[serde(default)]
    environment: BTreeMap<String, String>,
    directory: Option<String>,
    ready_file: Option<String>,
    log_file: Option<String>,
    health: Option<Health>,
    startup_timeout: Option<u32>,
    readiness_timeout: Option<u32>,
    restart_limit: Option<u32>,
    restart_delay: Option<u32>,
    max_restart_delay: Option<u32>,
    user: Option<User>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Health {
    file: String,
    timeout: u32,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct User {
    uid: u32,
    gid: u32,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Policy {
    Once,
    Restart,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Binary {
    name: String,
    source: Option<String>,
    cargo: Option<String>,
    sha256: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    source: String,
    destination: String,
    mode: u32,
    sha256: Option<String>,
    owner: Option<User>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Storage {
    required: bool,
    devices: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Identity {
    product: String,
    version: String,
    hostname: Option<String>,
    console_banner: Option<String>,
    groups: Option<Vec<Group>>,
    accounts: Option<Vec<Account>>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Group {
    name: String,
    gid: u32,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Account {
    name: String,
    uid: u32,
    gid: u32,
    role: String,
    home: Option<String>,
    shell: Option<String>,
    #[serde(default)]
    supplementary_groups: Vec<u32>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Migration {
    name: String,
    program: String,
    #[serde(default)]
    args: Vec<String>,
    timeout: Option<u32>,
}

fn asset(project: &Path, work: &Path, source: &str, hash: Option<&str>) -> Result<String> {
    let (root, path) = source
        .strip_prefix("build:")
        .map_or((project, source), |path| (work, path));
    let path = lifecycle::scoped(root, Path::new(path), "spec asset source")?;
    if !path.is_file() {
        return Err(format!("spec asset must be a regular file: {}", path.display()).into());
    }
    if let Some(hash) = hash
        && (!cache::valid_hash(hash) || digest(&path)? != hash)
    {
        return Err(format!("spec asset SHA-256 mismatch: {}", path.display()).into());
    }
    Ok(path
        .to_str()
        .ok_or("spec asset path is not UTF-8")?
        .to_owned())
}

fn list(items: &[String]) -> String {
    // An explicitly typed empty array also works with SDK methods that take
    // IntoIterator<Item = impl Into<String>>.
    if items.is_empty() {
        "[] as [&str; 0]".to_owned()
    } else {
        format!("{items:?}")
    }
}

impl Spec {
    pub fn validate_schema(&self) -> Result<()> {
        if self.version != 1 {
            return Err("spec.version must be 1".into());
        }
        let mut names = BTreeSet::from(["network", "console"]);
        for service in &self.services {
            if !names.insert(&service.name) {
                return Err(format!("spec service collision: {:?}", service.name).into());
            }
        }
        Ok(())
    }

    fn render(&self, project: &Project, work: &Path) -> Result<String> {
        self.validate_schema()?;
        let name = project.get("name")?;
        let root = project.root.to_str().ok_or("project path is not UTF-8")?;
        let mut code = format!(
            "use appliance_sdk::prelude::*;\nfn main() -> Result<(), Box<dyn std::error::Error>> {{\n    let mut spec = ApplianceSpec::new({name:?}).source_root({root:?});\n"
        );
        for interface in &self.network {
            match interface {
                Interface::Dhcp {
                    name,
                    default_route,
                    resolver,
                } => {
                    let option = if *default_route {
                        ".default_route()?"
                    } else if *resolver {
                        ".resolver()?"
                    } else {
                        ""
                    };
                    writeln!(
                        code,
                        "    spec = spec.interface(NetworkInterface::dhcp({name:?}){option});"
                    )?;
                }
                Interface::Static {
                    name,
                    address,
                    gateway,
                    dns,
                } => {
                    writeln!(
                        code,
                        "    let interface = NetworkInterface::static_ipv4({name:?}, {address:?})?;"
                    )?;
                    if let Some(gateway) = gateway {
                        writeln!(
                            code,
                            "    let interface = interface.gateway({:?}.parse()?)?;",
                            gateway.to_string()
                        )?;
                    }
                    if !dns.is_empty() {
                        let addresses = dns
                            .iter()
                            .map(|ip| {
                                format!("{:?}.parse::<std::net::Ipv4Addr>()?", ip.to_string())
                            })
                            .collect::<Vec<_>>()
                            .join(", ");
                        writeln!(
                            code,
                            "    let interface = interface.dns_servers([{addresses}])?;"
                        )?;
                    }
                    writeln!(code, "    spec = spec.interface(interface);")?;
                }
            }
        }
        for service in &self.services {
            service.render(&mut code)?;
        }
        if let Some(identity) = &self.identity {
            identity.render(&mut code, name)?;
        }
        for migration in &self.migrations {
            writeln!(
                code,
                "    let migration = MigrationSpec::new({:?}, {:?});",
                migration.name, migration.program
            )?;
            for arg in &migration.args {
                writeln!(code, "    let migration = migration.arg({arg:?});")?;
            }
            if let Some(timeout) = migration.timeout {
                writeln!(code, "    let migration = migration.timeout({timeout});")?;
            }
            writeln!(code, "    spec = spec.migration(migration);")?;
        }
        for file in &self.files {
            let source = asset(&project.root, work, &file.source, file.sha256.as_deref())?;
            writeln!(
                code,
                "    let file = RootfsFile::new({source:?}, {:?}, {});",
                file.destination, file.mode
            )?;
            if let Some(owner) = &file.owner {
                writeln!(
                    code,
                    "    let file = file.owner({}, {});",
                    owner.uid, owner.gid
                )?;
            }
            writeln!(code, "    spec = spec.file(file);")?;
        }
        for binary in &self.commands {
            let name = &binary.name;
            let source = match (&binary.source, &binary.cargo, &binary.sha256) {
                (Some(source), None, hash) => {
                    let source = asset(&project.root, work, source, hash.as_deref())?;
                    format!("CommandSpec::new({name:?}, {source:?})")
                }
                (None, Some(target), None) => format!(
                    "CommandSpec::rust_binary_in({name:?}, {target:?}, std::path::Path::new({root:?}).join(\"target\"))"
                ),
                _ => return Err(format!("spec command {name:?}: declare either cargo or source, with sha256 allowed for source").into()),
            };
            writeln!(code, "    spec = spec.command({source});")?;
        }
        for path in &self.persistent {
            writeln!(code, "    spec = spec.persistent_directory({path:?});")?;
        }
        if let Some(storage) = &self.storage {
            let factory = if storage.required {
                "required_ext4"
            } else {
                "optional_ext4"
            };
            writeln!(
                code,
                "    spec = spec.storage(StorageSpec::{factory}({}));",
                list(&storage.devices)
            )?;
        }
        code.push_str("    appliance_sdk::build::run(spec)?;\n    Ok(())\n}\n");
        Ok(code)
    }
}

impl Service {
    fn render(&self, code: &mut String) -> Result<()> {
        let factory = match self.policy {
            Policy::Once => "once",
            Policy::Restart => "restart",
        };
        writeln!(
            code,
            "    let service = ServiceSpec::{factory}({:?}, {:?}).args({});",
            self.name,
            self.program,
            list(&self.args)
        )?;
        for after in &self.after {
            writeln!(code, "    let service = service.after({after:?});")?;
        }
        for (key, value) in &self.environment {
            writeln!(code, "    let service = service.env({key:?}, {value:?});")?;
        }
        for (method, value) in [
            ("working_directory", &self.directory),
            ("ready_file", &self.ready_file),
            ("log_file", &self.log_file),
        ] {
            if let Some(value) = value {
                writeln!(code, "    let service = service.{method}({value:?});")?;
            }
        }
        for (method, value) in [
            ("startup_timeout", self.startup_timeout),
            ("readiness_timeout", self.readiness_timeout),
            ("restart_limit", self.restart_limit),
            ("restart_delay", self.restart_delay),
            ("max_restart_delay", self.max_restart_delay),
        ] {
            if let Some(value) = value {
                writeln!(code, "    let service = service.{method}({value});")?;
            }
        }
        if let Some(health) = &self.health {
            writeln!(
                code,
                "    let service = service.health_file({:?}, {});",
                health.file, health.timeout
            )?;
        }
        if let Some(user) = &self.user {
            writeln!(
                code,
                "    let service = service.user({}, {});",
                user.uid, user.gid
            )?;
        }
        writeln!(code, "    spec = spec.service(service);")?;
        Ok(())
    }
}

impl Identity {
    fn render(&self, code: &mut String, name: &str) -> Result<()> {
        let hostname = self.hostname.as_deref().unwrap_or(name);
        writeln!(
            code,
            "    #[allow(unused_mut)] let mut identity = IdentitySpec::new({:?}, {:?}, {hostname:?});",
            self.product, self.version
        )?;
        if let Some(banner) = &self.console_banner {
            writeln!(code, "    identity = identity.console_banner({banner:?});")?;
        }
        if let Some(groups) = &self.groups {
            writeln!(code, "    identity.groups.clear();")?;
            for group in groups {
                writeln!(
                    code,
                    "    identity = identity.group(GroupSpec::new({:?}, {}));",
                    group.name, group.gid
                )?;
            }
        }
        if let Some(accounts) = &self.accounts {
            writeln!(code, "    identity.accounts.clear();")?;
            for account in accounts {
                writeln!(
                    code,
                    "    let account = AccountSpec::new({:?}, {}, {}, AccountRole::parse({:?})?);",
                    account.name, account.uid, account.gid, account.role
                )?;
                for (method, value) in [("home", &account.home), ("shell", &account.shell)] {
                    if let Some(value) = value {
                        writeln!(code, "    let account = account.{method}({value:?});")?;
                    }
                }
                for gid in &account.supplementary_groups {
                    writeln!(
                        code,
                        "    let account = account.supplementary_group({gid});"
                    )?;
                }
                writeln!(code, "    identity = identity.account(account);")?;
            }
        }
        writeln!(code, "    spec = spec.identity(identity);")?;
        Ok(())
    }
}

pub fn compile(project: &Project, work: &Path) -> Result<PathBuf> {
    let generated;
    let spec = match &project.manifest.python {
        Some(python) => {
            generated = python.generate(&project.root, work)?;
            &generated
        }
        None => project
            .manifest
            .spec
            .as_ref()
            .expect("selected declarative provider"),
    };
    let code = spec.render(project, work)?;
    let bridge = work.join("spec-bridge");
    fs::create_dir(&bridge)?;
    fs::write(bridge.join("main.rs"), code)?;
    fs::write(
        bridge.join("Cargo.toml"),
        "[package]\nname = \"appliance-project-spec\"\nversion = \"0.0.0\"\nedition = \"2024\"\n[workspace]\n[dependencies]\nappliance-sdk = { path = \"../../sdk\" }\n[[bin]]\nname = \"appliance-project-spec\"\npath = \"main.rs\"\n",
    )?;
    let target = bridge.join("target");
    run(Command::new("cargo")
        .current_dir(&bridge)
        .args(["build", "--release", "--offline", "--target-dir"])
        .arg(&target))?;
    Ok(target.join("release/appliance-project-spec"))
}
