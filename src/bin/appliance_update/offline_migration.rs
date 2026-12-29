//! Operator entry point for trusted offline Linux maintenance media.

use appliance_init::{
    boot_slots::SlotStore,
    installed_boot::{Installation, ext4_volume_id, guard_marker},
    signed_update::{MAX_MANIFEST_BYTES, UpdateError, bounded_read},
    update_migration::{Fingerprint, Identity, Maintenance, OfflineAdapter, Plan, Step},
};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

type Result<T> = std::result::Result<T, UpdateError>;
const CONFIG_BYTES: u64 = 32 * 1024;
const PROGRAM_BYTES: u64 = 128 * 1024 * 1024;
const OUTPUT_BYTES: usize = 4096;

pub const HELP: &str = "Usage: appliance-update offline-migration CONFIG.json ACTION
  policy-fingerprint
  status
  prepare
  backup
  authorize TOKEN|reversible
  cancel
  execute
  arm
  restore-token
  restore TOKEN SECONDS

Run as root from trusted maintenance media with the installed VM powered off.
The restore token authorizes overwriting the offline data volume.";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    coordinator: PathBuf,
    system_mount: PathBuf,
    backup_directory: PathBuf,
    bundle: PathBuf,
    installation_id: Fingerprint,
    target_manifest: Fingerprint,
    helper_cgroup: PathBuf,
    debugfs: Program,
    source_reader: Program,
    target_reader: Program,
    steps: BTreeMap<String, Program>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Coordinator {
    installation: Installation,
    #[serde(rename = "factory")]
    _factory: appliance_init::signed_update::Release,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Program {
    path: PathBuf,
    sha256: Fingerprint,
}

enum Action {
    PolicyFingerprint,
    Status,
    Prepare,
    Backup,
    Authorize(Option<Fingerprint>),
    Cancel,
    Execute,
    Arm,
    RestoreToken,
    Restore(Fingerprint, u32),
}

impl Action {
    fn parse(args: &[impl AsRef<OsStr>]) -> Result<Self> {
        let args: Vec<_> = args.iter().map(|arg| arg.as_ref().to_str()).collect();
        Ok(match args.as_slice() {
            [Some("policy-fingerprint")] => Self::PolicyFingerprint,
            [Some("status")] => Self::Status,
            [Some("prepare")] => Self::Prepare,
            [Some("backup")] => Self::Backup,
            [Some("authorize"), Some("reversible")] => Self::Authorize(None),
            [Some("authorize"), Some(token)] => Self::Authorize(Some(parse_token(token)?)),
            [Some("cancel")] => Self::Cancel,
            [Some("execute")] => Self::Execute,
            [Some("arm")] => Self::Arm,
            [Some("restore-token")] => Self::RestoreToken,
            [Some("restore"), Some(token), Some(seconds)] => Self::Restore(
                parse_token(token)?,
                seconds
                    .parse()
                    .map_err(|_| UpdateError::Invalid("invalid restore timeout"))?,
            ),
            _ => return Err(UpdateError::Invalid("invalid offline migration action")),
        })
    }
}

pub fn run(config: &Path, args: &[impl AsRef<OsStr>]) -> Result<()> {
    let action = Action::parse(args)?;
    // SAFETY: geteuid has no arguments.
    if unsafe { libc::geteuid() } != 0 {
        return Err(UpdateError::Invalid(
            "offline migration requires local root",
        ));
    }
    let config: Config = document(config)?;
    if matches!(action, Action::PolicyFingerprint) {
        print_token(config.fingerprint()?);
        return Ok(());
    }
    let Coordinator { installation, .. } = document(&config.coordinator)?;
    installation.validate()?;
    let system_device = block_device(Path::new(&installation.system_device))?;
    let system_mount = protected(&config.system_mount)?;
    let backups = protected(&config.backup_directory)?;
    let system = fs::metadata(&system_mount)?;
    if system.dev() != system_device.rdev()
        || system.mode() & 0o777 != 0o700
        || fs::metadata(&backups)?.dev() == system.dev()
        || system_mount.parent().is_none_or(|parent| {
            fs::metadata(parent).is_ok_and(|metadata| metadata.dev() == system.dev())
        })
    {
        return Err(UpdateError::Invalid(
            "mount the configured system and separate backup volumes",
        ));
    }
    let slots = system_mount.join("slots");
    if fs::symlink_metadata(&slots)?.dev() != system.dev() {
        return Err(UpdateError::Incompatible);
    }
    let store = SlotStore::open(slots, installation.policy.clone())?;
    let adapter = Ext4 {
        config: &config,
        installation,
        system_device: system_device.rdev(),
        helper: HelperGroup::open(&config.helper_cgroup)?,
    };
    let mut session = Maintenance::open(&store, &backups, adapter)?;
    let bundle = |name: &str| config.bundle.join(name);
    let read_target = || -> Result<_> {
        Ok((
            bounded_read(regular(&bundle("manifest.json"))?, MAX_MANIFEST_BYTES)?,
            bounded_read(regular(&bundle("manifest.sig"))?, 64)?,
            regular(&bundle("system.img"))?,
        ))
    };

    match action {
        Action::PolicyFingerprint => unreachable!(),
        Action::Status => println!("{}", session.status()?.unwrap_or("idle")),
        Action::Prepare => {
            let plan: Plan = document(&bundle("plan.json"))?;
            config.source_reader.verified_file()?;
            config.target_reader.verified_file()?;
            config.debugfs.verified_file()?;
            for step in &plan.steps {
                config.step(step)?.verified_file()?;
            }
            let (manifest, signature, image) = read_target()?;
            session.prepare(plan, &manifest, &signature, image)?;
        }
        Action::Backup => match session.verify_backup()? {
            Some(token) => print_token(token),
            None => println!("reversible"),
        },
        Action::Authorize(token) => session.authorize(token)?,
        Action::Cancel => session.cancel()?,
        Action::Execute => session.execute()?,
        Action::Arm => {
            let (manifest, signature, image) = read_target()?;
            session.arm(&manifest, &signature, image)?;
        }
        Action::RestoreToken => print_token(session.restoration_token()?),
        Action::Restore(token, seconds) => {
            if token != session.restoration_token()? {
                return Err(UpdateError::Invalid("stale or invalid restore approval"));
            }
            session.restore(seconds)?;
        }
    }
    Ok(())
}

struct Ext4<'a> {
    config: &'a Config,
    installation: Installation,
    system_device: u64,
    helper: HelperGroup,
}

impl OfflineAdapter for Ext4<'_> {
    fn quiesce(&mut self, _: Instant) -> Result<(Identity, File, u64)> {
        self.helper.require_empty()?;
        let path = Path::new(&self.installation.data_device);
        let expected = block_device(path)?.rdev();
        // With no O_CREAT, Linux O_EXCL claims a block device and refuses a
        // mounted or otherwise claimed volume. The session retains this file.
        let data = OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_EXCL | libc::O_NOFOLLOW)
            .open(path)?;
        let actual = data.metadata()?;
        if !actual.file_type().is_block_device()
            || actual.rdev() != expected
            || actual.rdev() == self.system_device
        {
            return Err(UpdateError::Incompatible);
        }
        let mut bytes = 0u64;
        // Linux x86_64 BLKGETSIZE64. The ioctl writes a sector-independent size.
        // SAFETY: data is an open block device and bytes has the required size.
        if unsafe { libc::ioctl(data.as_raw_fd(), 0x8008_1272_u32 as _, &mut bytes) } < 0 {
            return Err(io::Error::last_os_error().into());
        }
        let identity = Identity {
            product: self.installation.policy.product.clone(),
            installation: self.config.installation_id,
            data_volume: ext4_volume_id(&data)?,
        };
        Ok((identity, data, bytes))
    }

    fn verify_plan(&self, plan: &Plan) -> Result<()> {
        if plan.target_manifest != self.config.target_manifest
            || plan.maintenance_policy != Some(self.config.fingerprint()?)
        {
            return Err(UpdateError::Incompatible);
        }
        Ok(())
    }

    fn validate(
        &mut self,
        image: &File,
        plan: &Plan,
        schema: u32,
        deadline: Instant,
    ) -> Result<()> {
        self.verify_plan(plan)?;
        if plan.identity.data_volume != ext4_volume_id(image)? {
            return Err(UpdateError::Incompatible);
        }
        let cat = |marker, deadline| {
            self.config.debugfs.run(
                &self.helper,
                image,
                &["-R", marker, "/proc/self/fd/0"],
                deadline,
            )
        };
        guard_marker(
            cat("cat /.appliance-data-schema", deadline)?.as_slice(),
            schema,
        )?;
        if cat("cat /.appliance-data-id", deadline)? != plan.identity.data_volume {
            return Err(UpdateError::Incompatible);
        }
        let reader = if schema == plan.source_schema {
            &self.config.source_reader
        } else {
            &self.config.target_reader
        };
        reader.run(&self.helper, image, &[], deadline)?;
        Ok(())
    }

    fn execute(&mut self, data: &File, step: &Step, deadline: Instant) -> Result<()> {
        self.config
            .step(step)?
            .run(&self.helper, data, &[], deadline)?;
        Ok(())
    }
}

impl Config {
    fn fingerprint(&self) -> Result<Fingerprint> {
        let steps: BTreeMap<_, _> = self
            .steps
            .iter()
            .map(|(name, program)| (name, program.sha256))
            .collect();
        let binding = (
            "appliance-offline-ext4-v1",
            self.target_manifest,
            self.debugfs.sha256,
            self.source_reader.sha256,
            self.target_reader.sha256,
            steps,
        );
        Ok(Sha256::digest(serde_json::to_vec(&binding)?).into())
    }

    fn step(&self, step: &Step) -> Result<&Program> {
        self.steps
            .get(&step.id)
            .filter(|program| program.sha256 == step.implementation)
            .ok_or(UpdateError::Invalid(
                "missing approved migration step executable",
            ))
    }
}

struct HelperGroup(PathBuf);

impl HelperGroup {
    fn open(path: &Path) -> Result<Self> {
        let path = protected(path)?;
        let root = Path::new("/sys/fs/cgroup");
        if !path.starts_with(root) || path == root || !path.is_dir() {
            return Err(UpdateError::Invalid("expected a dedicated cgroup v2 leaf"));
        }
        let group = Self(path);
        // These cgroup v2 interfaces also detect an undelegated path early.
        group.require_empty()?;
        group.procs()?;
        group.kill_file()?;
        Ok(group)
    }

    fn procs(&self) -> io::Result<File> {
        OpenOptions::new()
            .write(true)
            .open(self.0.join("cgroup.procs"))
    }

    fn kill_file(&self) -> io::Result<File> {
        OpenOptions::new()
            .write(true)
            .open(self.0.join("cgroup.kill"))
    }

    fn is_empty(&self) -> Result<bool> {
        let events = fs::read_to_string(self.0.join("cgroup.events"))?;
        Ok(events.lines().any(|line| line == "populated 0"))
    }

    fn require_empty(&self) -> Result<()> {
        if !self.is_empty()? {
            return Err(UpdateError::Invalid(
                "maintenance helper cgroup still contains processes",
            ));
        }
        Ok(())
    }

    fn terminate(&self) -> Result<()> {
        use std::io::Write;
        self.kill_file()?.write_all(b"1")?;
        let deadline = Instant::now() + Duration::from_secs(3);
        while !self.is_empty()? {
            if Instant::now() >= deadline {
                return Err(UpdateError::Invalid(
                    "maintenance helper did not stop; keep the volume offline",
                ));
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        Ok(())
    }
}

impl Program {
    fn verified_file(&self) -> Result<File> {
        let file = regular(&self.path)?;
        let mut sha = Sha256::new();
        if file.metadata()?.mode() & 0o111 == 0
            || io::copy(&mut (&file).take(PROGRAM_BYTES + 1), &mut sha)? > PROGRAM_BYTES
            || Fingerprint::from(sha.finalize()) != self.sha256
        {
            return Err(UpdateError::Invalid(
                "maintenance executable digest mismatch",
            ));
        }
        Ok(file)
    }

    fn run(
        &self,
        group: &HelperGroup,
        mut image: &File,
        args: &[&str],
        deadline: Instant,
    ) -> Result<Vec<u8>> {
        let executable = self.verified_file()?;
        group.require_empty()?;
        let procs = group.procs()?;
        image.rewind()?;
        if Instant::now() >= deadline {
            return Err(UpdateError::Invalid("maintenance helper deadline expired"));
        }
        let mut command = Command::new(format!("/proc/self/fd/{}", executable.as_raw_fd()));
        command
            .args(args)
            .current_dir("/")
            .env_clear()
            .stdin(Stdio::from(image.try_clone()?))
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .process_group(0);
        let parent = std::process::id() as libc::pid_t;
        // SAFETY: the child invokes only async-signal-safe libc calls before exec.
        unsafe {
            command.pre_exec(move || {
                if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) < 0
                    || libc::write(procs.as_raw_fd(), c"0".as_ptr().cast(), 1) != 1
                    || libc::fcntl(executable.as_raw_fd(), libc::F_SETFD, 0) < 0
                {
                    return Err(io::Error::last_os_error());
                }
                if libc::getppid() != parent {
                    return Err(io::Error::from_raw_os_error(libc::ESRCH));
                }
                Ok(())
            });
        }
        let mut child = command.spawn()?;
        let result = (|| {
            let mut output = child.stdout.take().expect("piped stdout");
            // SAFETY: output is an open descriptor solely owned here.
            if unsafe { libc::fcntl(output.as_raw_fd(), libc::F_SETFL, libc::O_NONBLOCK) } < 0 {
                return Err(io::Error::last_os_error().into());
            }
            let mut bytes = Vec::new();
            let mut buffer = [0; 1024];
            let mut eof = false;
            loop {
                if Instant::now() >= deadline {
                    return Err(UpdateError::Invalid("maintenance helper deadline expired"));
                }
                match output.read(&mut buffer) {
                    Ok(0) => eof = true,
                    Ok(count) if bytes.len() + count <= OUTPUT_BYTES => {
                        bytes.extend(&buffer[..count])
                    }
                    Ok(_) => {
                        return Err(UpdateError::Invalid("maintenance helper output too large"));
                    }
                    Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
                    Err(error) => return Err(error.into()),
                }
                // Wait for EOF before reaping the leader. A helper that leaves
                // descendants holding the pipe open will hit the deadline.
                if eof && let Some(status) = child.try_wait()? {
                    return if status.success() {
                        Ok(bytes)
                    } else {
                        Err(UpdateError::Invalid("maintenance helper failed"))
                    };
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        })();
        let empty = group.is_empty();
        if result.is_err() || !matches!(empty, Ok(true)) {
            group.terminate()?;
            let _ = child.try_wait();
            if result.is_ok() {
                return Err(UpdateError::Invalid(
                    "maintenance helper left a running descendant",
                ));
            }
        }
        result
    }
}

fn block_device(path: &Path) -> Result<fs::Metadata> {
    let metadata = fs::symlink_metadata(path)?;
    if !metadata.file_type().is_block_device() || metadata.uid() != 0 {
        return Err(UpdateError::Invalid(
            "expected a root-owned direct block device",
        ));
    }
    Ok(metadata)
}

fn protected(path: &Path) -> Result<PathBuf> {
    let path = path.canonicalize()?;
    for ancestor in path.ancestors() {
        let metadata = fs::symlink_metadata(ancestor)?;
        if metadata.uid() != 0 || metadata.mode() & 0o022 != 0 {
            return Err(UpdateError::Invalid(
                "maintenance paths require root-controlled ancestors",
            ));
        }
    }
    Ok(path)
}

fn regular(path: &Path) -> Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(protected(path)?)?;
    if !file.metadata()?.is_file() {
        return Err(UpdateError::Invalid("expected a regular maintenance file"));
    }
    Ok(file)
}

fn document<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T> {
    Ok(serde_json::from_slice(&bounded_read(
        regular(path)?,
        CONFIG_BYTES,
    )?)?)
}

fn parse_token(token: &str) -> Result<Fingerprint> {
    let mut result = [0; 32];
    if token.len() != result.len() * 2 || !token.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(UpdateError::Invalid("expected a 64-digit approval token"));
    }
    for (index, byte) in result.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&token[2 * index..2 * index + 2], 16)
            .map_err(|_| UpdateError::Invalid("invalid approval token"))?;
    }
    Ok(result)
}

fn print_token(token: Fingerprint) {
    for byte in token {
        print!("{byte:02x}");
    }
    println!();
}
