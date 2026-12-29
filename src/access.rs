#[path = "runtime_permissions.rs"]
pub mod runtime_permissions;

pub use runtime_permissions::Permission;
use runtime_permissions::{Operation, Policy};

use appliance_sdk::{AccountRole, AccountSpec, IdentitySpec, identity::valid_account_name};
use std::{
    collections::BTreeMap,
    ffi::OsStr,
    fmt::Write as _,
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    os::{
        fd::AsRawFd,
        unix::{
            fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt, chown, symlink},
            net::UnixStream,
            process::CommandExt,
        },
    },
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

const PRIVATE: &str = "/data/appliance-access";
const SHADOW: &str = "/etc/shadow";
const HEADER: &str = "# appliance-shadow-v1";
const ALGORITHM: &str = "$6$rounds=200000$";

struct Credential {
    hash: String,
    locked: bool,
}

pub struct Access {
    identity: IdentitySpec,
    credentials: BTreeMap<String, Credential>,
    persisted: Option<PathBuf>,
    next_rotation: Option<Instant>,
    policy: Policy,
}

pub fn identity(default_hostname: &str) -> io::Result<IdentitySpec> {
    match fs::read_to_string("/etc/appliance/identity.conf") {
        Ok(text) => IdentitySpec::parse(&text).map_err(io::Error::other),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(IdentitySpec::new(
            "Appliance OS",
            env!("CARGO_PKG_VERSION"),
            default_hostname,
        )),
        Err(error) => Err(error),
    }
}

impl Access {
    pub fn initialize(identity: IdentitySpec, persistent_storage: bool) -> io::Result<Self> {
        let persisted = if persistent_storage {
            let directory = Path::new(PRIVATE);
            match fs::DirBuilder::new().mode(0o700).create(directory) {
                Ok(()) => File::open("/data")?.sync_all()?,
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error),
            }
            let metadata = directory.symlink_metadata()?;
            if !metadata.is_dir()
                || metadata.uid() != 0
                || metadata.gid() != 0
                || metadata.mode() & 0o7777 != 0o700
            {
                return Err(io::Error::other("invalid private access directory"));
            }
            Some(directory.join("shadow"))
        } else {
            None
        };
        let credentials = match &persisted {
            Some(path) => match OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NOFOLLOW)
                .open(path)
            {
                Ok(mut file) => {
                    let metadata = file.metadata()?;
                    if !metadata.is_file()
                        || metadata.uid() != 0
                        || metadata.gid() != 0
                        || metadata.mode() & 0o7777 != 0o600
                        || metadata.nlink() != 1
                        || metadata.len() > 1024 * 1024
                    {
                        return Err(io::Error::other("invalid access state file"));
                    }
                    let mut text = String::new();
                    file.read_to_string(&mut text)?;
                    parse_shadow(&identity, &text)?
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => BTreeMap::new(),
                Err(error) => return Err(error),
            },
            None => BTreeMap::new(),
        };
        let policy = Policy::load(&identity).unwrap_or_else(|error| {
            eprintln!("appliance-init: invalid runtime permission policy; management is read-only: {error}");
            Policy::read_only()
        });
        let access = Self {
            identity,
            credentials,
            persisted,
            next_rotation: None,
            policy,
        };
        access.write_accounts()?;
        access.save()?;
        if let Some(path) = &access.persisted {
            symlink(path, "/etc/.appliance-shadow-link")?;
            fs::rename("/etc/.appliance-shadow-link", SHADOW)?;
        }
        Ok(access)
    }

    fn account(&self, name: &str) -> Option<&AccountSpec> {
        self.identity
            .accounts
            .iter()
            .find(|account| account.name == name)
    }

    fn write_accounts(&self) -> io::Result<()> {
        let home = fs::symlink_metadata("/home")?;
        if !home.is_dir() || home.uid() != 0 || home.gid() != 0 || home.mode() & 0o022 != 0 {
            return Err(io::Error::other("invalid /home ownership or permissions"));
        }
        let root = fs::symlink_metadata("/root")?;
        if !root.is_dir() || root.uid() != 0 {
            return Err(io::Error::other("invalid /root ownership"));
        }
        fs::set_permissions("/root", fs::Permissions::from_mode(0o700))?;
        let mut passwd = String::from("root:!:0:0:root:/root:/bin/false\n");
        let mut groups = String::from("root:x:0:\n");
        for account in &self.identity.accounts {
            match fs::DirBuilder::new().mode(0o700).create(&account.home) {
                Ok(()) => chown(&account.home, Some(account.uid), Some(account.gid))?,
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error),
            }
            let metadata = fs::symlink_metadata(&account.home)?;
            if !metadata.is_dir() || metadata.uid() != account.uid || metadata.gid() != account.gid
            {
                return Err(io::Error::other(format!(
                    "unsafe home for {}",
                    account.name
                )));
            }
            writeln!(
                passwd,
                "{}:{}:{}:{}::{}:{}",
                account.name,
                if account.role == AccountRole::Service {
                    "!"
                } else {
                    "x"
                },
                account.uid,
                account.gid,
                account.home,
                if account.role == AccountRole::Service {
                    "/bin/false"
                } else {
                    "/bin/appliance-session"
                }
            )
            .unwrap();
        }
        for group in &self.identity.groups {
            let members = self
                .identity
                .accounts
                .iter()
                .filter(|account| account.supplementary_groups.contains(&group.gid))
                .map(|account| account.name.as_str())
                .collect::<Vec<_>>();
            writeln!(
                groups,
                "{}:x:{}:{}",
                group.name,
                group.gid,
                members.join(",")
            )
            .unwrap();
        }
        write_atomic(
            Path::new("/etc/appliance/identity.conf"),
            0o644,
            &self.identity.render().map_err(io::Error::other)?,
        )?;
        write_atomic(Path::new("/etc/passwd"), 0o644, &passwd)?;
        write_atomic(Path::new("/etc/group"), 0o644, &groups)?;
        let quote = |text: &str| {
            let mut escaped = String::from("\"");
            for ch in text.chars() {
                if ['"', '\\', '$', '`'].contains(&ch) {
                    escaped.push('\\');
                }
                escaped.push(ch);
            }
            escaped.push('"');
            escaped
        };
        write_atomic(
            Path::new("/etc/os-release"),
            0o644,
            &format!(
                "ID=appliance-os\nNAME={}\nVERSION={}\nPRETTY_NAME={}\n",
                quote(&self.identity.product),
                quote(&self.identity.version),
                quote(&format!(
                    "{} {}",
                    self.identity.product, self.identity.version
                ))
            ),
        )?;
        write_atomic(
            Path::new("/etc/issue"),
            0o644,
            &format!("{}\n", self.identity.console_banner),
        )?;
        Ok(())
    }

    fn save(&self) -> io::Result<()> {
        let mut shadow = format!("{HEADER}\nroot:!:0:0:99999:7:::\n");
        for account in &self.identity.accounts {
            writeln!(
                shadow,
                "# {} {} {} {}",
                account.name,
                account.uid,
                account.gid,
                account.role.as_str()
            )
            .unwrap();
            let (prefix, value) =
                self.credentials
                    .get(&account.name)
                    .map_or(("!", ""), |credential| {
                        (
                            if credential.locked { "!" } else { "" },
                            credential.hash.as_str(),
                        )
                    });
            writeln!(shadow, "{}:{prefix}{value}:0:0:99999:7:::", account.name).unwrap();
        }
        write_atomic(
            self.persisted.as_deref().unwrap_or(Path::new(SHADOW)),
            0o600,
            &shadow,
        )
    }

    pub fn permission(&self, uid: u32) -> Permission {
        if uid == 0 {
            return Permission::Root;
        }
        let Some(account) = self
            .identity
            .accounts
            .iter()
            .find(|account| account.uid == uid)
        else {
            return Permission::Denied;
        };
        if account.role == AccountRole::Service {
            return Permission::Service;
        }
        match self.credentials.get(&account.name) {
            Some(credential) if !credential.locked => {
                if account.role == AccountRole::Administrator {
                    Permission::Administrator
                } else {
                    Permission::Login
                }
            }
            _ => Permission::Denied,
        }
    }

    pub fn allows(&self, uid: u32, operation: &Operation<'_>) -> bool {
        self.policy.allows(uid, self.permission(uid), operation)
    }

    pub fn baked_service(&self, name: &str) -> Option<&appliance_sdk::ServiceSpec> {
        self.policy.baked_service(name)
    }

    #[cfg(test)]
    pub(crate) fn for_control_test(
        identity: IdentitySpec,
        policy: &[u8],
        services: &appliance_sdk::ServiceConfig,
    ) -> Self {
        let mut policy = Policy::parse(policy, &identity).unwrap();
        policy.bind_services(services).unwrap();
        Self {
            policy,
            identity,
            credentials: BTreeMap::new(),
            persisted: None,
            next_rotation: None,
        }
    }

    #[cfg(test)]
    pub(crate) fn enroll_for_control_test(&mut self, name: &str, state: PathBuf) {
        self.credentials.insert(
            name.into(),
            Credential {
                hash: format!("{ALGORITHM}{}${}", "a".repeat(16), "b".repeat(86)),
                locked: false,
            },
        );
        self.persisted = Some(state);
    }

    pub fn caller(&self, uid: u32) -> String {
        let name = self
            .identity
            .accounts
            .iter()
            .find(|account| account.uid == uid)
            .map_or("root", |account| account.name.as_str());
        format!("OK v1 {uid} {name}\n")
    }

    pub fn status(&self, name: &str) -> io::Result<String> {
        let account = self
            .account(name)
            .ok_or_else(|| io::Error::other("unknown account"))?;
        let status = match self.credentials.get(name) {
            Some(credential) if !credential.locked => "active",
            Some(_) => "locked",
            None => "unenrolled",
        };
        Ok(format!(
            "OK v1 {} {} {status}\n",
            account.name,
            account.role.as_str()
        ))
    }

    pub fn set_locked(&mut self, name: &str, locked: bool) -> io::Result<()> {
        let account = self
            .account(name)
            .ok_or_else(|| io::Error::other("unknown account"))?;
        if self.persisted.is_none() {
            return Err(io::Error::other(
                "account changes require persistent storage",
            ));
        }
        let previous = self
            .credentials
            .get(name)
            .ok_or_else(|| io::Error::other("account has no enrolled credential"))?
            .locked;
        if locked == previous {
            return Ok(());
        }
        if locked
            && account.role == AccountRole::Administrator
            && !self.identity.accounts.iter().any(|other| {
                other.name != name
                    && other.role == AccountRole::Administrator
                    && self
                        .credentials
                        .get(&other.name)
                        .is_some_and(|credential| !credential.locked)
            })
        {
            return Err(io::Error::other(
                "cannot lock the last enrolled administrator",
            ));
        }
        self.credentials.get_mut(name).unwrap().locked = locked;
        if let Err(error) = self.save() {
            self.credentials.get_mut(name).unwrap().locked = previous;
            return Err(error);
        }
        Ok(())
    }

    pub fn rotate(&mut self, uid: u32, current: &[u8], replacement: &[u8]) -> io::Result<()> {
        use appliance_sdk::access::valid_password;
        let denied =
            || io::Error::other("password change requires an active enrolled login account");
        if self.persisted.is_none()
            || uid == 0
            || !valid_password(current)
            || !valid_password(replacement)
        {
            return Err(denied());
        }
        let account = self
            .identity
            .accounts
            .iter()
            .find(|account| account.uid == uid && account.role != AccountRole::Service)
            .ok_or_else(denied)?;
        let credential = self
            .credentials
            .get(&account.name)
            .filter(|credential| !credential.locked)
            .ok_or_else(denied)?;
        let now = Instant::now();
        if self.next_rotation.is_some_and(|deadline| deadline > now) {
            return Err(io::Error::other(
                "password service busy; retry in two seconds",
            ));
        }
        let salt = credential
            .hash
            .strip_prefix("$6$")
            .and_then(|hash| hash.rsplit_once('$'))
            .map(|(salt, _)| salt)
            .ok_or_else(denied)?;
        self.next_rotation = Some(now + Duration::from_secs(2));
        let observed = crypt_password(current, salt)?;
        let different = credential
            .hash
            .bytes()
            .zip(observed.bytes())
            .fold(0_u8, |difference, (a, b)| difference | (a ^ b));
        self.next_rotation = Some(Instant::now() + Duration::from_secs(2));
        if different != 0 || observed.len() != credential.hash.len() {
            return Err(io::Error::other("current password does not match"));
        }
        if current == replacement {
            return Err(io::Error::other("choose a different password"));
        }
        let replacement = hash_password(replacement)?;
        let name = account.name.clone();
        let credential = self.credentials.get_mut(&name).unwrap();
        let previous = std::mem::replace(&mut credential.hash, replacement);
        if let Err(error) = self.save() {
            self.credentials.get_mut(&name).unwrap().hash = previous;
            return Err(error);
        }
        Ok(())
    }

    pub fn enroll(&mut self, name: &str) -> io::Result<()> {
        let account = self
            .account(name)
            .ok_or_else(|| io::Error::other("unknown enrollment account"))?;
        if self.persisted.is_none()
            || account.role == AccountRole::Service
            || self.credentials.contains_key(name)
        {
            return Err(io::Error::other(
                "enrollment requires persistent storage and an unenrolled login account",
            ));
        }
        let shell = fs::metadata(&account.shell)?;
        if !shell.is_file()
            || shell.uid() != 0
            || shell.mode() & 0o022 != 0
            || shell.mode() & 0o111 == 0
        {
            return Err(io::Error::other(
                "account shell must be a root-owned guest executable",
            ));
        }
        eprintln!("Enroll {name} on this console");
        let terminal = Terminal::password_input()?;
        let password = terminal.secret("New password: ")?;
        if !appliance_sdk::access::valid_password(&password.0) {
            return Err(io::Error::other("use 14 to 128 printable ASCII characters"));
        }
        let confirmation = terminal.secret("Confirm password: ")?;
        drop(terminal);
        if password.0 != confirmation.0 {
            return Err(io::Error::other("passwords did not match"));
        }
        let hash = hash_password(&password.0)?;
        self.credentials.insert(
            name.into(),
            Credential {
                hash,
                locked: false,
            },
        );
        if let Err(error) = self.save() {
            self.credentials.remove(name);
            return Err(error);
        }
        eprintln!("Enrolled {name}");
        Ok(())
    }
}

fn parse_shadow(identity: &IdentitySpec, text: &str) -> io::Result<BTreeMap<String, Credential>> {
    let invalid = || io::Error::other("invalid persisted credential metadata");
    let mut lines = text.lines();
    if lines.next() != Some(HEADER) || lines.next() != Some("root:!:0:0:99999:7:::") {
        return Err(invalid());
    }
    let mut credentials = BTreeMap::new();
    let mut seen = std::collections::BTreeSet::new();
    while let Some(record) = lines.next() {
        let fields = record.split(' ').collect::<Vec<_>>();
        let (["#", name, uid, gid, role], Some(shadow)) = (fields.as_slice(), lines.next()) else {
            return Err(invalid());
        };
        if !valid_account_name(name) || !seen.insert(*name) {
            return Err(invalid());
        }
        let uid: u32 = uid.parse().map_err(|_| invalid())?;
        let gid: u32 = gid.parse().map_err(|_| invalid())?;
        let role = AccountRole::parse(role).map_err(|_| invalid())?;
        let field = shadow
            .strip_prefix(name)
            .and_then(|rest| rest.strip_prefix(':'))
            .and_then(|rest| rest.strip_suffix(":0:0:99999:7:::"))
            .ok_or_else(invalid)?;
        let (locked, hash) = field
            .strip_prefix('!')
            .map_or((false, field), |hash| (true, hash));
        if locked && hash.is_empty() {
            continue;
        }
        if !valid_hash(hash) || role == AccountRole::Service {
            return Err(invalid());
        }
        if identity.accounts.iter().any(|account| {
            account.name == *name
                && account.uid == uid
                && account.gid == gid
                && account.role == role
        }) {
            credentials.insert(
                (*name).into(),
                Credential {
                    hash: hash.into(),
                    locked,
                },
            );
        }
    }
    Ok(credentials)
}

fn valid_hash(hash: &str) -> bool {
    let alphabet = |byte: u8| byte.is_ascii_alphanumeric() || b"./".contains(&byte);
    hash.strip_prefix(ALGORITHM)
        .and_then(|hash| hash.split_once('$'))
        .is_some_and(|(salt, digest)| {
            salt.len() == 16
                && digest.len() == 86
                && salt.bytes().all(alphabet)
                && digest.bytes().all(alphabet)
        })
}

fn write_atomic(path: &Path, mode: u32, text: &str) -> io::Result<()> {
    let directory = File::open(
        path.parent()
            .ok_or_else(|| io::Error::other("missing state directory"))?,
    )?;
    let temporary = path.with_extension("appliance-temp");
    match fs::remove_file(&temporary) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(&temporary)?;
    let result = (|| {
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        fs::rename(&temporary, path)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    } else if let Err(error) = directory.sync_all() {
        // The rename already took effect and the in-memory state must agree.
        eprintln!("appliance-init: could not sync access directory: {error}");
    }
    result
}

struct Secret(Vec<u8>);
impl Drop for Secret {
    fn drop(&mut self) {
        for byte in self.0.iter_mut() {
            unsafe { std::ptr::write_volatile(byte, 0) };
        }
    }
}

struct Terminal(libc::termios);
impl Drop for Terminal {
    fn drop(&mut self) {
        unsafe { libc::tcsetattr(libc::STDIN_FILENO, libc::TCSAFLUSH, &self.0) };
        eprintln!();
    }
}

impl Terminal {
    fn quiet() -> io::Result<Self> {
        Self::mode(false)
    }

    fn password_input() -> io::Result<Self> {
        Self::mode(true)
    }

    fn mode(password_input: bool) -> io::Result<Self> {
        let mut original = std::mem::MaybeUninit::uninit();
        if unsafe { libc::tcgetattr(libc::STDIN_FILENO, original.as_mut_ptr()) } != 0 {
            return Err(io::Error::other("password entry requires a guest terminal"));
        }
        let original = unsafe { original.assume_init() };
        let mut mode = original;
        mode.c_lflag &= !(libc::ECHO | libc::ECHONL | libc::ECHOE | libc::ECHOK);
        if password_input {
            mode.c_lflag &= !libc::ISIG;
        }
        if unsafe { libc::tcsetattr(libc::STDIN_FILENO, libc::TCSAFLUSH, &mode) } != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(original))
    }

    fn secret(&self, prompt: &str) -> io::Result<Secret> {
        eprint!("{prompt}");
        io::stderr().flush()?;
        let mut secret = Secret(Vec::with_capacity(129));
        while secret.0.len() <= 128 {
            let mut byte = 0u8;
            let read = unsafe { libc::read(libc::STDIN_FILENO, (&mut byte as *mut u8).cast(), 1) };
            if read < 0 {
                return Err(io::Error::last_os_error());
            }
            if read == 0 {
                return Err(io::Error::other("password input ended"));
            }
            if byte == b'\n' {
                eprintln!();
                return Ok(secret);
            }
            secret.0.push(byte);
            unsafe { std::ptr::write_volatile(&mut byte, 0) };
        }
        Err(io::Error::other("password exceeds 128 characters"))
    }
}

fn hash_password(password: &[u8]) -> io::Result<String> {
    const ALPHABET: &[u8] = b"./0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
    let mut random = [0; 16];
    if unsafe { libc::getrandom(random.as_mut_ptr().cast(), random.len(), 0) }
        != random.len() as libc::ssize_t
    {
        return Err(io::Error::other("could not obtain password salt"));
    }
    let salt: String = random
        .iter()
        .map(|byte| ALPHABET[(byte & 63) as usize] as char)
        .collect();
    crypt_password(password, &format!("rounds=200000${salt}"))
}

fn crypt_password(password: &[u8], salt: &str) -> io::Result<String> {
    let mut child = Command::new("/bin/busybox")
        .args(["mkpasswd", "-m", "sha512", "-S", salt, "-P", "0"])
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let mut input = child.stdin.take().unwrap();
    let sent = input
        .write_all(password)
        .and_then(|()| input.write_all(b"\n"));
    drop(input);
    let output = child.wait_with_output()?;
    sent?;
    let hash = std::str::from_utf8(&output.stdout)
        .ok()
        .and_then(|line| line.strip_suffix('\n'))
        .filter(|hash| valid_hash(hash));
    if output.status.success()
        && let Some(hash) = hash
    {
        return Ok(hash.to_owned());
    }
    Err(io::Error::other("password hashing failed"))
}

/// The control loop can receive secret payload bytes in the same read as the header.
pub struct Request(pub [u8; 12 + 2 + 2 * appliance_sdk::access::MAX_PASSWORD]);
impl Drop for Request {
    fn drop(&mut self) {
        for byte in &mut self.0 {
            unsafe { std::ptr::write_volatile(byte, 0) };
        }
    }
}

pub fn rotation_payload<'a>(
    stream: &mut UnixStream,
    request: &'a mut Request,
    received: usize,
    deadline: Instant,
) -> io::Result<(&'a [u8], &'a [u8])> {
    use appliance_sdk::access::{MAX_PASSWORD, PASSWORD_HEADER};
    let header = PASSWORD_HEADER.len();
    let mut filled = received;
    let mut needed = header + 2;
    loop {
        while filled < needed {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(io::Error::other("incomplete password request"));
            }
            stream.set_read_timeout(Some(left))?;
            let count = stream.read(&mut request.0[filled..needed])?;
            if count == 0 {
                return Err(io::Error::other("incomplete password request"));
            }
            filled += count;
        }
        let old = usize::from(request.0[header]);
        let new = usize::from(request.0[header + 1]);
        if old > MAX_PASSWORD || new > MAX_PASSWORD {
            return Err(io::Error::other("invalid password request"));
        }
        let start = header + 2;
        let total = start + old + new;
        if filled == total {
            return Ok((
                &request.0[start..start + old],
                &request.0[start + old..total],
            ));
        }
        if filled > total {
            return Err(io::Error::other("invalid password request"));
        }
        needed = total;
    }
}

pub fn peer_uid(stream: &UnixStream) -> io::Result<u32> {
    let mut credentials = std::mem::MaybeUninit::<libc::ucred>::uninit();
    let mut length = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    let result = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            credentials.as_mut_ptr().cast(),
            &mut length,
        )
    };
    if result != 0 {
        return Err(io::Error::last_os_error());
    }
    if length as usize != std::mem::size_of::<libc::ucred>() {
        return Err(io::Error::other("invalid control peer credentials"));
    }
    Ok(unsafe { credentials.assume_init() }.uid)
}

pub fn console() -> io::Result<()> {
    if unsafe { libc::geteuid() } != 0 || unsafe { libc::getppid() } != 1 {
        return Err(io::Error::other(
            "console must be started by appliance init",
        ));
    }
    let device = fs::read_link("/proc/self/fd/0")?;
    let tty = device
        .file_name()
        .and_then(OsStr::to_str)
        .filter(|name| name.starts_with("tty"))
        .filter(|name| name.bytes().all(|byte| byte.is_ascii_alphanumeric()));
    let Some(tty) = tty.filter(|_| device.parent() == Some(Path::new("/dev"))) else {
        return Err(io::Error::other("no usable guest console terminal"));
    };
    // Revoke open tty descriptors before accepting another password.
    if unsafe { libc::fchown(0, 0, 0) } != 0 || unsafe { libc::fchmod(0, 0o600) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let previous = unsafe { libc::signal(libc::SIGHUP, libc::SIG_IGN) };
    let hung_up = unsafe { libc::ioctl(0, libc::TIOCVHANGUP) };
    let error = io::Error::last_os_error();
    unsafe { libc::signal(libc::SIGHUP, previous) };
    if hung_up != 0 {
        return Err(error);
    }
    // getty reopens and configures the terminal, displays the issue and runs login.
    Err(Command::new("/bin/busybox")
        .args([
            "getty",
            "-L",
            "-l",
            "/bin/appliance-login",
            "115200",
            tty,
            "vt100",
        ])
        .env_clear()
        .env("PATH", "/bin:/usr/bin:/sbin:/usr/sbin")
        .exec())
}

pub fn login(args: &[String]) -> io::Result<()> {
    if unsafe { libc::geteuid() } != 0 || unsafe { libc::getppid() } != 1 {
        return Err(io::Error::other("login must be started by appliance init"));
    }
    let [option, name] = args else {
        return Err(io::Error::other("expected a console account name"));
    };
    let active = option == "--"
        && valid_account_name(name)
        && fs::read_to_string(SHADOW)?.lines().any(|line| {
            line.split_once(':').is_some_and(|(user, fields)| {
                user == name && fields.split(':').next().is_some_and(valid_hash)
            })
        });
    if !active {
        std::thread::sleep(std::time::Duration::from_secs(1));
        eprintln!("Login incorrect");
        return Ok(());
    }
    // BusyBox announces its prompt before changing tty echo. Disable echo
    // before handing it the terminal, and restore it only in the user shell.
    let _terminal = Terminal::quiet()?;
    Err(Command::new("/bin/busybox")
        .args(["login", "--", name])
        .exec())
}

pub fn session() -> io::Result<()> {
    let uid = unsafe { libc::geteuid() };
    let identity = identity("appliance-os")?;
    let account = identity
        .accounts
        .into_iter()
        .find(|account| uid != 0 && account.uid == uid && account.role != AccountRole::Service)
        .ok_or_else(|| io::Error::other("no login shell for this user"))?;
    let mut mode = std::mem::MaybeUninit::uninit();
    if unsafe { libc::tcgetattr(0, mode.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let mut mode = unsafe { mode.assume_init() };
    mode.c_lflag |= libc::ECHO | libc::ECHOE | libc::ECHOK;
    if unsafe { libc::tcsetattr(0, libc::TCSAFLUSH, &mode) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let basename = Path::new(&account.shell)
        .file_name()
        .and_then(OsStr::to_str)
        .ok_or_else(|| io::Error::other("invalid account shell"))?;
    Err(Command::new(&account.shell)
        .arg0(format!("-{basename}"))
        .env("SHELL", &account.shell)
        .exec())
}

pub fn command(args: &[String]) -> io::Result<()> {
    use appliance_sdk::access::{self, LoginState};
    match args {
        [action] if action == "whoami" => {
            let caller = access::caller()?;
            println!("{} {}", caller.uid, caller.name);
        }
        [action] if action == "poweroff" => access::poweroff()?,
        [action] if action == "passwd" => {
            let terminal = Terminal::password_input()?;
            let current = terminal.secret("Current password: ")?;
            let replacement = terminal.secret("New password: ")?;
            let confirmation = terminal.secret("Confirm password: ")?;
            drop(terminal);
            if replacement.0 != confirmation.0 {
                return Err(io::Error::other("passwords did not match"));
            }
            drop(confirmation);
            access::rotate_password(&current.0, &replacement.0)?;
            println!("Password changed");
        }
        [kind, action, name] if kind == "account" => {
            let status = match action.as_str() {
                "status" => access::account_status(name)?,
                "lock" => access::set_account_locked(name, true)?,
                "unlock" => access::set_account_locked(name, false)?,
                _ => return Err(io::Error::other("expected status, lock or unlock")),
            };
            let state = match status.state {
                LoginState::Active => "active",
                LoginState::Locked => "locked",
                LoginState::Unenrolled => "unenrolled",
            };
            println!("{} {} {state}", status.name, status.role.as_str());
        }
        _ => {
            return Err(io::Error::other(
                "usage: appliance-access whoami | passwd | account status|lock|unlock NAME | poweroff",
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Access {
        let identity = IdentitySpec::new("Test OS", "1", "test");
        let credential = Credential {
            hash: format!("{ALGORITHM}{}${}", "a".repeat(16), "b".repeat(86)),
            locked: false,
        };
        Access {
            identity,
            credentials: BTreeMap::from([("admin".into(), credential)]),
            persisted: Some(PathBuf::from("/unused-by-last-admin-test")),
            next_rotation: None,
            policy: Policy::default(),
        }
    }

    #[test]
    fn rotation_frame_accepts_coalesced_payload_and_rejects_excess_data() -> io::Result<()> {
        use appliance_sdk::access::PASSWORD_HEADER;
        let (mut server, _client) = UnixStream::pair()?;
        let mut request =
            Request([0; PASSWORD_HEADER.len() + 2 + 2 * appliance_sdk::access::MAX_PASSWORD]);
        request.0[..PASSWORD_HEADER.len()].copy_from_slice(PASSWORD_HEADER);
        request.0[PASSWORD_HEADER.len()..PASSWORD_HEADER.len() + 6]
            .copy_from_slice(&[2, 2, b'o', b'l', b'n', b'w']);
        let deadline = Instant::now() + Duration::from_secs(1);
        let received = PASSWORD_HEADER.len() + 6;
        assert_eq!(
            rotation_payload(&mut server, &mut request, received, deadline)?,
            (&b"ol"[..], &b"nw"[..])
        );
        assert!(rotation_payload(&mut server, &mut request, received + 1, deadline).is_err());
        assert!(
            fixture()
                .rotate(0, b"test credential only", b"another test credential")
                .is_err()
        );
        Ok(())
    }

    #[test]
    fn denies_unrecognized_uids_and_protects_last_enrolled_admin() {
        let mut access = fixture();
        assert!(access.permission(1000) == Permission::Administrator);
        assert!(access.permission(1001) == Permission::Denied);
        assert!(
            access
                .set_locked("admin", true)
                .unwrap_err()
                .to_string()
                .contains("last")
        );
        assert!(access.permission(1000) == Permission::Administrator);
    }

    #[test]
    fn a_login_grant_requires_an_active_enrolled_credential() {
        let mut access = fixture();
        access
            .identity
            .accounts
            .push(AccountSpec::new("reader", 1100, 1100, AccountRole::Login));
        access.policy = Policy::parse(
            br#"{"version":1,"subjects":[{"account":"reader","uid":1100,"grants":[{"operation":"system-metrics"}]}]}"#,
            &access.identity,
        )
        .unwrap();
        let metrics = Operation::parse("v1 metrics system").unwrap();
        assert!(!access.allows(1100, &metrics));
        let hash = access.credentials["admin"].hash.clone();
        access.credentials.insert(
            "reader".into(),
            Credential {
                hash,
                locked: false,
            },
        );
        assert!(access.allows(1100, &metrics));
        access.credentials.get_mut("reader").unwrap().locked = true;
        assert!(!access.allows(1100, &metrics));
    }

    #[test]
    fn validates_persisted_credentials_and_binds_them_to_declared_identity() {
        let access = fixture();
        let root_line = "root:!:0:0:99999:7:::";
        let hash = &access.credentials["admin"].hash;
        let record = format!(
            "{HEADER}\n{root_line}\n# admin 1000 1000 admin\nadmin:!{hash}:0:0:99999:7:::\n"
        );
        assert!(parse_shadow(&access.identity, &record).unwrap()["admin"].locked);
        assert!(
            parse_shadow(&access.identity, &record.replace("1000 1000", "1001 1000"))
                .unwrap()
                .is_empty()
        );
        assert!(
            parse_shadow(&access.identity, &record.replace(hash, ""))
                .unwrap()
                .is_empty()
        );
        assert!(parse_shadow(&access.identity, &record.replace(&format!("!{hash}"), "")).is_err());
        assert!(parse_shadow(&access.identity, &record.replace("200000", "5")).is_err());
    }

    #[test]
    fn reads_the_unix_peer_uid_from_the_kernel() {
        let (a, _b) = UnixStream::pair().unwrap();
        assert_eq!(peer_uid(&a).unwrap(), unsafe { libc::geteuid() });
    }
}
