//! Declarative identities shared by the image builder and guest init.
use crate::SpecError;
use std::{collections::BTreeSet, fmt::Write, path::Path};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AccountRole {
    Administrator,
    Login,
    Service,
}

impl AccountRole {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Administrator => "admin",
            Self::Login => "login",
            Self::Service => "service",
        }
    }

    pub fn parse(value: &str) -> Result<Self, SpecError> {
        match value {
            "admin" => Ok(Self::Administrator),
            "login" => Ok(Self::Login),
            "service" => Ok(Self::Service),
            _ => Err(SpecError::new("invalid account role")),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GroupSpec {
    pub name: String,
    pub gid: u32,
}

impl GroupSpec {
    pub fn new(name: impl Into<String>, gid: u32) -> Self {
        Self {
            name: name.into(),
            gid,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AccountSpec {
    pub name: String,
    pub uid: u32,
    pub gid: u32,
    pub home: String,
    pub shell: String,
    pub role: AccountRole,
    pub supplementary_groups: Vec<u32>,
}

impl AccountSpec {
    pub fn new(name: impl Into<String>, uid: u32, gid: u32, role: AccountRole) -> Self {
        let name = name.into();
        let home = format!("/home/{name}");
        let shell = if role == AccountRole::Service {
            "/bin/false"
        } else {
            "/bin/sh"
        };
        Self {
            name,
            uid,
            gid,
            home,
            shell: shell.into(),
            role,
            supplementary_groups: Vec::new(),
        }
    }

    pub fn home(mut self, path: impl Into<String>) -> Self {
        self.home = path.into();
        self
    }

    pub fn shell(mut self, path: impl Into<String>) -> Self {
        self.shell = path.into();
        self
    }

    pub fn supplementary_group(mut self, gid: u32) -> Self {
        self.supplementary_groups.push(gid);
        self
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct IdentitySpec {
    pub product: String,
    pub version: String,
    pub hostname: String,
    pub console_banner: String,
    pub groups: Vec<GroupSpec>,
    pub accounts: Vec<AccountSpec>,
}

impl IdentitySpec {
    /// Creates an identity with a locked `admin` account (UID/GID 1000).
    /// Replace the default entries through `accounts` and `groups` if needed.
    pub fn new(
        product: impl Into<String>,
        version: impl Into<String>,
        hostname: impl Into<String>,
    ) -> Self {
        let product = product.into();
        let version = version.into();
        Self {
            console_banner: format!("{product} {version}"),
            product,
            version,
            hostname: hostname.into(),
            groups: vec![GroupSpec::new("admin", 1000)],
            accounts: vec![AccountSpec::new(
                "admin",
                1000,
                1000,
                AccountRole::Administrator,
            )],
        }
    }

    pub fn group(mut self, group: GroupSpec) -> Self {
        self.groups.push(group);
        self
    }

    pub fn account(mut self, account: AccountSpec) -> Self {
        self.accounts.push(account);
        self
    }

    pub fn console_banner(mut self, banner: impl Into<String>) -> Self {
        self.console_banner = banner.into();
        self
    }

    pub fn validate(&self) -> Result<(), SpecError> {
        for text in [&self.product, &self.version, &self.console_banner] {
            if text.is_empty() || text.len() > 128 || text.chars().any(char::is_control) {
                return Err(SpecError::new("invalid product, version or console banner"));
            }
        }
        if self.hostname.is_empty()
            || self.hostname.len() > 64
            || !self
                .hostname
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
            || !self.hostname.as_bytes()[0].is_ascii_alphanumeric()
        {
            return Err(SpecError::new("invalid guest hostname"));
        }
        let mut group_names = BTreeSet::new();
        let mut gids = BTreeSet::new();
        for group in &self.groups {
            if !valid_account_name(&group.name)
                || !valid_id(group.gid)
                || !group_names.insert(&group.name)
                || !gids.insert(group.gid)
            {
                return Err(SpecError::new(format!(
                    "invalid or repeated group {:?}",
                    group.name
                )));
            }
        }
        let mut names = BTreeSet::new();
        let mut uids = BTreeSet::new();
        let mut homes = BTreeSet::new();
        for account in &self.accounts {
            if !valid_account_name(&account.name)
                || !valid_id(account.uid)
                || !names.insert(&account.name)
                || !uids.insert(account.uid)
                || !homes.insert(&account.home)
                || !gids.contains(&account.gid)
                || account
                    .supplementary_groups
                    .iter()
                    .any(|gid| !gids.contains(gid) || *gid == account.gid)
                || account
                    .supplementary_groups
                    .iter()
                    .collect::<BTreeSet<_>>()
                    .len()
                    != account.supplementary_groups.len()
                || !account
                    .home
                    .strip_prefix("/home/")
                    .is_some_and(valid_component)
                || !valid_shell(&account.shell, account.role)
            {
                return Err(SpecError::new(format!(
                    "invalid or repeated account {:?}",
                    account.name
                )));
            }
        }
        if !self
            .accounts
            .iter()
            .any(|account| account.role == AccountRole::Administrator)
        {
            return Err(SpecError::new("declare at least one administrator"));
        }
        Ok(())
    }

    pub fn render(&self) -> Result<String, SpecError> {
        self.validate()?;
        let mut output = format!(
            "identity\t1\nproduct\t{}\nversion\t{}\nhostname\t{}\nconsole\t{}\n",
            self.product, self.version, self.hostname, self.console_banner
        );
        for group in &self.groups {
            writeln!(output, "group\t{}\t{}", group.name, group.gid).unwrap();
        }
        for account in &self.accounts {
            let groups = account
                .supplementary_groups
                .iter()
                .map(u32::to_string)
                .collect::<Vec<_>>()
                .join(",");
            writeln!(
                output,
                "account\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
                account.name,
                account.uid,
                account.gid,
                account.role.as_str(),
                account.home,
                account.shell,
                groups
            )
            .unwrap();
        }
        Ok(output)
    }

    pub fn parse(text: &str) -> Result<Self, SpecError> {
        let bad = || SpecError::new("invalid identity configuration");
        let number = |value: &str| value.parse::<u32>().map_err(|_| bad());
        let mut lines = text.lines();
        if lines.next() != Some("identity\t1") {
            return Err(bad());
        }
        let mut field = |key: &str| {
            lines
                .next()
                .and_then(|line| line.split_once('\t'))
                .filter(|(name, _)| *name == key)
                .map(|(_, value)| value.to_owned())
                .ok_or_else(bad)
        };
        let mut identity = Self {
            product: field("product")?,
            version: field("version")?,
            hostname: field("hostname")?,
            console_banner: field("console")?,
            groups: Vec::new(),
            accounts: Vec::new(),
        };
        for line in lines {
            let fields = line.split('\t').collect::<Vec<_>>();
            match fields.as_slice() {
                ["group", name, gid] => identity.groups.push(GroupSpec::new(*name, number(gid)?)),
                ["account", name, uid, gid, role, home, shell, groups] => {
                    identity.accounts.push(AccountSpec {
                        name: (*name).into(),
                        uid: number(uid)?,
                        gid: number(gid)?,
                        role: AccountRole::parse(role)?,
                        home: (*home).into(),
                        shell: (*shell).into(),
                        supplementary_groups: if groups.is_empty() {
                            Vec::new()
                        } else {
                            groups.split(',').map(number).collect::<Result<_, _>>()?
                        },
                    })
                }
                _ => return Err(bad()),
            }
        }
        identity.validate()?;
        Ok(identity)
    }
}

pub fn valid_account_name(name: &str) -> bool {
    name != "root"
        && name.len() <= 32
        && valid_component(name)
        && name.as_bytes()[0].is_ascii_lowercase()
}

fn valid_component(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_-".contains(&b))
        && !name.starts_with('-')
}

fn valid_id(id: u32) -> bool {
    (100..=60000).contains(&id)
}

fn valid_shell(shell: &str, role: AccountRole) -> bool {
    if role == AccountRole::Service {
        return shell == "/bin/false";
    }
    ["/bin", "/usr/bin"].iter().any(|base| {
        Path::new(shell)
            .strip_prefix(base)
            .ok()
            .and_then(Path::to_str)
            .is_some_and(valid_component)
    }) && shell != "/bin/false"
}
