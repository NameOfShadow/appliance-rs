//! Offline transaction core. An installed adapter must keep all other data
//! writers stopped until the journal permits boot, including across resets.

use crate::boot_slots::SlotStore;
use crate::installed_boot::header;
use crate::signed_update::{Manifest, Product, UpdateError, bounded_read};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, Write};
use std::os::unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const JOURNAL: &str = "migration.json";
const INSTALLATION_ID: &str = ".appliance-installation-id";
const MAX_JOURNAL: u64 = 32 * 1024;
const MAX_SECONDS: u32 = 24 * 60 * 60;
const MAX_STEPS: usize = 32;
const MAX_DATA_BYTES: u64 = 1 << 40;

type Result<T> = std::result::Result<T, UpdateError>;
pub type Fingerprint = [u8; 32];

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Identity {
    pub product: Product,
    /// Stable, provisioned IDs that are readable even if application data is damaged.
    pub installation: Fingerprint,
    pub data_volume: Fingerprint,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Step {
    pub id: String,
    pub implementation: Fingerprint,
    pub timeout_seconds: u32,
    pub irreversible: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Plan {
    pub version: u32,
    pub identity: Identity,
    pub source_schema: u32,
    pub target_schema: u32,
    pub target_manifest: Fingerprint,
    pub target_payload: Fingerprint,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub maintenance_policy: Option<Fingerprint>,
    pub data_bytes: u64,
    pub timeout_seconds: u32,
    pub steps: Vec<Step>,
}

impl Plan {
    fn validate(&self) -> Result<()> {
        self.identity.product.validate()?;
        if self.version != 1
            || self.identity.installation == [0; 32]
            || self.identity.data_volume == [0; 32]
            || self.source_schema == self.target_schema
            || !(1..=MAX_DATA_BYTES).contains(&self.data_bytes)
            || !(1..=MAX_SECONDS).contains(&self.timeout_seconds)
            || !(1..=MAX_STEPS).contains(&self.steps.len())
        {
            return Err(UpdateError::Invalid("invalid offline migration plan"));
        }
        for (index, step) in self.steps.iter().enumerate() {
            if !(1..=64).contains(&step.id.len())
                || !step
                    .id
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"-_".contains(&c))
                || step.implementation == [0; 32]
                || !(1..=self.timeout_seconds).contains(&step.timeout_seconds)
                || self.steps[..index]
                    .iter()
                    .any(|previous| previous.id == step.id)
            {
                return Err(UpdateError::Invalid("invalid offline migration step"));
            }
        }
        Ok(())
    }

    pub fn fingerprint(&self) -> Result<Fingerprint> {
        self.validate()?;
        fingerprint(self)
    }
}

/// Trusted maintenance adapter. It must fence other writers for the session
/// (including legacy media, other VMs and mounts), bind the exact data device
/// and byte length, and run and reap all workers within each supplied deadline.
/// Reader validation must check the data identity and schema, using the
/// known-good source reader or a verified reader from the exact target in the
/// plan. Before each step, the adapter must verify the executable against the
/// declared implementation digest and validate the step's postconditions
/// before returning success. Keep the volume offline when this handle drops.
pub trait OfflineAdapter {
    fn quiesce(&mut self, deadline: Instant) -> Result<(Identity, File, u64)>;
    fn verify_plan(&self, _plan: &Plan) -> Result<()> {
        Ok(())
    }
    fn validate(&mut self, image: &File, plan: &Plan, schema: u32, deadline: Instant)
    -> Result<()>;
    fn execute(&mut self, data: &File, step: &Step, deadline: Instant) -> Result<()>;

    /// Independently authorize retry of this exact implementation in this plan
    /// after arbitrary partial execution. The default is recovery only.
    fn proven_idempotent(&self, _plan: Fingerprint, _step: &Step) -> bool {
        false
    }
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Backup {
    created_unix_ms: u64,
    digest: Fingerprint,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
enum Phase {
    Prepared,
    BackupVerified,
    Authorized,
    Executing {
        next: usize,
        intent_until: Option<u64>,
    },
    TargetVerified,
    Restoring,
    Restored,
    Cancelled,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Record {
    transaction: Fingerprint,
    plan: Plan,
    plan_digest: Fingerprint,
    expires_unix_ms: u64,
    backup: Option<Backup>,
    consent: Option<Fingerprint>,
    phase: Phase,
}

impl Record {
    fn requires_consent(&self) -> bool {
        self.plan.steps.iter().any(|step| step.irreversible)
    }

    fn consent_token(&self) -> Result<Option<Fingerprint>> {
        self.backup
            .as_ref()
            .map(|backup| {
                fingerprint(&(
                    "appliance-migration-consent-v1",
                    self.transaction,
                    self.plan_digest,
                    backup,
                ))
            })
            .transpose()
    }

    fn validate(&self) -> Result<()> {
        if self.transaction == [0; 32] || self.plan_digest != self.plan.fingerprint()? {
            return Err(UpdateError::Invalid("migration plan fingerprint mismatch"));
        }
        if let Some(backup) = &self.backup
            && (backup.created_unix_ms == 0 || backup.created_unix_ms >= self.expires_unix_ms)
        {
            return Err(UpdateError::Invalid("invalid backup provenance"));
        }
        let authorized = matches!(
            self.phase,
            Phase::Authorized
                | Phase::Executing { .. }
                | Phase::TargetVerified
                | Phase::Restoring
                | Phase::Restored
        );
        let expected_consent = if authorized && self.requires_consent() {
            self.consent_token()?
        } else {
            None
        };
        if self.consent != expected_consent
            || (!matches!(self.phase, Phase::Prepared | Phase::Cancelled) && self.backup.is_none())
            || (self.phase == Phase::Prepared && self.backup.is_some())
            || matches!(self.phase, Phase::Executing { next, intent_until } if
                next > self.plan.steps.len() || intent_until.is_some_and(|until|
                    next >= self.plan.steps.len() || until == 0 || until > self.expires_unix_ms))
        {
            return Err(UpdateError::Invalid(
                "inconsistent offline migration journal",
            ));
        }
        Ok(())
    }

    fn artifact_name(&self, suffix: &str) -> String {
        use std::fmt::Write as _;
        let mut name = String::new();
        for byte in self.transaction {
            write!(&mut name, "{byte:02x}").expect("writing to String");
        }
        format!("{name}.{suffix}")
    }
}

fn fingerprint(value: &impl Serialize) -> Result<Fingerprint> {
    Ok(Sha256::digest(serde_json::to_vec(value)?).into())
}

fn private_file(path: &Path) -> io::Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
        .open(path)?;
    let metadata = file.metadata()?;
    // SAFETY: geteuid has no preconditions.
    if !metadata.is_file()
        || metadata.uid() != unsafe { libc::geteuid() }
        || metadata.mode() & 0o777 != 0o600
        || metadata.nlink() != 1
    {
        return Err(io::Error::other(
            "expected a private, regular migration file",
        ));
    }
    Ok(file)
}

fn read_record(root: &Path) -> Result<Option<Record>> {
    let file = match private_file(&root.join(JOURNAL)) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    let record: Record = serde_json::from_slice(&bounded_read(file, MAX_JOURNAL)?)?;
    record.validate()?;
    check_installation(root, &record.plan)?;
    Ok(Some(record))
}

fn check_installation(root: &Path, plan: &Plan) -> Result<()> {
    if plan.maintenance_policy.is_some()
        && bounded_read(private_file(&root.join(INSTALLATION_ID))?, 32)?
            != plan.identity.installation
    {
        return Err(UpdateError::Incompatible);
    }
    Ok(())
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct MigrationTarget {
    pub(crate) transaction: Fingerprint,
    pub(crate) schema: u32,
    pub(crate) payload: Fingerprint,
}

pub(crate) enum JournalGate {
    Absent,
    Source {
        schema: u32,
        identity: Fingerprint,
    },
    Target {
        source: u32,
        target: MigrationTarget,
        identity: Fingerprint,
    },
    Blocked,
}

impl Record {
    fn target(&self) -> MigrationTarget {
        MigrationTarget {
            transaction: self.transaction,
            schema: self.plan.target_schema,
            payload: self.plan.target_payload,
        }
    }
}

pub(crate) fn journal_gate(root: &Path, product: &Product) -> Result<JournalGate> {
    let Some(record) = read_record(root)? else {
        return Ok(JournalGate::Absent);
    };
    if &record.plan.identity.product != product {
        return Err(UpdateError::Incompatible);
    }
    let identity = record.plan.identity.data_volume;
    let source = record.plan.source_schema;
    Ok(match record.phase {
        Phase::Restored | Phase::Cancelled => JournalGate::Source {
            schema: source,
            identity,
        },
        Phase::TargetVerified => JournalGate::Target {
            source,
            target: record.target(),
            identity,
        },
        _ => JournalGate::Blocked,
    })
}

/// Hold the same lock as the boot selector and slot-state writers. Only a
/// trusted offline program may construct a session.
pub struct Maintenance<'a, A> {
    store: &'a SlotStore,
    backups: PathBuf,
    adapter: A,
    identity: Identity,
    data: File,
    bytes: u64,
    _lock: File,
}

impl<'a, A: OfflineAdapter> Maintenance<'a, A> {
    pub fn open(store: &'a SlotStore, backups: &Path, mut adapter: A) -> Result<Self> {
        let lock = store.try_maintenance_lock()?;
        let record = read_record(&store.root)?;
        let (source, _, confirmed) =
            store.migration_source(record.as_ref().map(|record| record.transaction))?;
        let metadata = fs::symlink_metadata(backups)?;
        // SAFETY: geteuid has no preconditions.
        if !metadata.is_dir()
            || metadata.uid() != unsafe { libc::geteuid() }
            || metadata.mode() & 0o777 != 0o700
        {
            return Err(UpdateError::Invalid("backup directory must be private"));
        }
        let deadline = Instant::now() + Duration::from_secs(30);
        let (identity, data, bytes) = adapter.quiesce(deadline)?;
        check_deadline(deadline)?;
        let device = data.metadata()?;
        let usable = if device.file_type().is_block_device() {
            metadata.dev() != device.rdev() && fs::metadata(&store.root)?.dev() != device.rdev()
        } else {
            // A regular file represents a disposable whole-volume image.
            device.is_file() && device.len() == bytes && device.nlink() == 1
        };
        if !usable
            || !(1..=MAX_DATA_BYTES).contains(&bytes)
            || identity.product != store.policy.product
        {
            return Err(UpdateError::Incompatible);
        }
        let session = Self {
            _lock: lock,
            store,
            backups: backups.canonicalize()?,
            adapter,
            identity,
            data,
            bytes,
        };
        if let Some(record) = record
            && (session.identity != record.plan.identity
                || session.bytes != record.plan.data_bytes
                || source
                    != if confirmed == Some(record.transaction) {
                        record.plan.target_schema
                    } else {
                        record.plan.source_schema
                    })
        {
            return Err(UpdateError::Incompatible);
        }
        Ok(session)
    }

    pub fn prepare(
        &mut self,
        plan: Plan,
        manifest: &[u8],
        signature: &[u8],
        mut image: File,
    ) -> Result<()> {
        let plan_digest = plan.fingerprint()?;
        check_installation(&self.store.root, &plan)?;
        self.adapter.verify_plan(&plan)?;
        let (source, floor, confirmed) = self.store.migration_source(None)?;
        if plan.identity != self.identity
            || plan.source_schema != source
            || plan.data_bytes != self.bytes
        {
            return Err(UpdateError::Incompatible);
        }
        if read_record(&self.store.root)?.is_some_and(|record| {
            !(matches!(record.phase, Phase::Cancelled | Phase::Restored)
                || record.phase == Phase::TargetVerified && confirmed == Some(record.transaction))
        }) {
            return Err(UpdateError::MigrationRequired);
        }
        let expires_unix_ms = expires(plan.timeout_seconds)?;
        let deadline = remaining(expires_unix_ms)?;
        let verified = Manifest::verify(manifest, signature, &self.store.policy)?;
        let release = &verified.manifest().spec.release;
        if !release.advances(&floor) {
            return Err(UpdateError::Stale);
        }
        if verified.manifest().spec.data_schema != plan.target_schema
            || verified.digest() != plan.target_payload
            || Fingerprint::from(Sha256::digest(manifest)) != plan.target_manifest
        {
            return Err(UpdateError::Incompatible);
        }
        image.rewind()?;
        header(&mut image, plan.target_schema)?;
        if copy_exact(&image, io::sink(), verified.manifest().size, deadline)?
            != plan.target_payload
        {
            return Err(UpdateError::Payload);
        }
        self.adapter
            .validate(&read_only(&self.data)?, &plan, source, deadline)?;
        let mut transaction = [0; 32];
        File::open("/dev/urandom")?.read_exact(&mut transaction)?;
        self.save(
            &Record {
                transaction,
                plan,
                plan_digest,
                expires_unix_ms,
                backup: None,
                consent: None,
                phase: Phase::Prepared,
            },
            deadline,
        )
    }

    /// Sync an independent backup and validate a disposable restoration with
    /// the source reader before publishing provenance. No live writes occur.
    /// Returns the exact approval token when irreversible steps are present.
    pub fn verify_backup(&mut self) -> Result<Option<Fingerprint>> {
        let mut record = self.record()?;
        let deadline = remaining(record.expires_unix_ms)?;
        if record.phase == Phase::Prepared {
            let backup_path = self.backups.join(record.artifact_name("backup"));
            // A crash before publishing provenance can leave an orphan copy.
            remove_if_present(&backup_path)?;
            let file = new_private_file(&backup_path)?;
            let digest = copy_exact(&self.data, &file, self.bytes, deadline)?;
            file.sync_all()?;
            File::open(&self.backups)?.sync_all()?;
            self.disposable_restore(&record, digest, deadline)?;
            record.backup = Some(Backup {
                created_unix_ms: unix_ms()?,
                digest,
            });
            record.phase = Phase::BackupVerified;
            self.save(&record, deadline)?;
        } else if record.phase != Phase::BackupVerified {
            return Err(UpdateError::MigrationRequired);
        }
        let digest = record.backup.as_ref().expect("verified backup").digest;
        if self.backup_digest(&record, deadline)? != digest {
            return Err(UpdateError::Invalid("migration backup digest mismatch"));
        }
        if record.requires_consent() {
            record.consent_token()
        } else {
            Ok(None)
        }
    }

    /// Call from a trusted local consent UI after explicit approval.
    pub fn authorize(&mut self, approval: Option<Fingerprint>) -> Result<()> {
        let mut record = self.record()?;
        let deadline = remaining(record.expires_unix_ms)?;
        if record.phase != Phase::BackupVerified
            || approval
                != if record.requires_consent() {
                    record.consent_token()?
                } else {
                    None
                }
        {
            return Err(UpdateError::Invalid("missing or stale migration approval"));
        }
        if self.backup_digest(&record, deadline)?
            != record.backup.as_ref().expect("verified backup").digest
        {
            return Err(UpdateError::Invalid("migration backup digest mismatch"));
        }
        record.consent = approval;
        record.phase = Phase::Authorized;
        self.save(&record, deadline)
    }

    /// Leave the data unchanged on an explicit decline, or cancel before any
    /// step intent. A new transaction will require its own backup and consent.
    pub fn cancel(&mut self) -> Result<()> {
        let mut record = self.record()?;
        if !matches!(
            record.phase,
            Phase::Prepared | Phase::BackupVerified | Phase::Authorized
        ) {
            return Err(UpdateError::MigrationRequired);
        }
        record.phase = Phase::Cancelled;
        record.consent = None;
        self.save(&record, Instant::now() + Duration::from_secs(30))
    }

    pub fn execute(&mut self) -> Result<()> {
        let mut record = self.record()?;
        self.adapter.verify_plan(&record.plan)?;
        let deadline = remaining(record.expires_unix_ms)?;
        let (mut next, mut intent_until) = match record.phase {
            Phase::Authorized => (0, None),
            Phase::Executing { next, intent_until } => (next, intent_until),
            _ => return Err(UpdateError::MigrationRequired),
        };
        let digest = record.backup.as_ref().expect("validated backup").digest;
        if self.backup_digest(&record, deadline)? != digest {
            return Err(UpdateError::Invalid("migration backup digest mismatch"));
        }

        if record.phase == Phase::Authorized
            && copy_exact(&self.data, io::sink(), self.bytes, deadline)? != digest
        {
            return Err(UpdateError::Invalid("source data changed after backup"));
        }

        while let Some(step) = record.plan.steps.get(next) {
            let until = match intent_until.take() {
                Some(until) if self.adapter.proven_idempotent(record.plan_digest, step) => until,
                Some(_) => return Err(UpdateError::MigrationRequired),
                None => expires(step.timeout_seconds)?.min(record.expires_unix_ms),
            };
            let step_deadline = remaining(until)?.min(deadline);
            record.phase = Phase::Executing {
                next,
                intent_until: Some(until),
            };
            self.save(&record, step_deadline)?;
            check_deadline(step_deadline)?;
            self.adapter.execute(&self.data, step, step_deadline)?;
            check_deadline(step_deadline)?;
            self.data.sync_all()?;
            next += 1;
            record.phase = Phase::Executing {
                next,
                intent_until: None,
            };
            self.save(&record, step_deadline)?;
        }
        self.adapter.validate(
            &read_only(&self.data)?,
            &record.plan,
            record.plan.target_schema,
            deadline,
        )?;
        record.phase = Phase::TargetVerified;
        self.save(&record, deadline)
    }

    /// Publish and arm only the exact signed target verified by this transaction.
    /// Publishing the image before accepting its release leaves interrupted
    /// publication retryable. The boot gate requires both durable records.
    pub fn arm(&mut self, manifest: &[u8], signature: &[u8], image: File) -> Result<()> {
        let record = self.record()?;
        if record.phase != Phase::TargetVerified {
            return Err(UpdateError::MigrationRequired);
        }
        let deadline = remaining(record.expires_unix_ms)?;
        self.adapter.validate(
            &read_only(&self.data)?,
            &record.plan,
            record.plan.target_schema,
            deadline,
        )?;
        let verified = Manifest::verify(manifest, signature, &self.store.policy)?;
        if verified.manifest().spec.data_schema != record.plan.target_schema
            || verified.digest() != record.plan.target_payload
            || Fingerprint::from(Sha256::digest(manifest)) != record.plan.target_manifest
        {
            return Err(UpdateError::Incompatible);
        }
        if self.backup_digest(&record, deadline)?
            != record.backup.as_ref().expect("verified backup").digest
        {
            return Err(UpdateError::Invalid("migration backup digest mismatch"));
        }
        let release = verified.manifest().spec.release.clone();
        let size = verified.manifest().size;
        self.store.arm_migration(
            record.plan.source_schema,
            &record.target(),
            release,
            size,
            |file| {
                if copy_exact(&image, file, size, deadline)? != record.plan.target_payload {
                    return Err(UpdateError::Payload);
                }
                Ok(())
            },
        )
    }

    pub fn status(&self) -> Result<Option<&'static str>> {
        let Some(record) = read_record(&self.store.root)? else {
            return Ok(None);
        };
        Ok(Some(match record.phase {
            Phase::Prepared => "prepared",
            Phase::BackupVerified => "backup-verified",
            Phase::Authorized => "authorized",
            Phase::Executing { .. } => "executing",
            Phase::TargetVerified => self
                .store
                .migration_trial(record.transaction)?
                .unwrap_or("target-verified"),
            Phase::Restoring => "restoring",
            Phase::Restored => "restored",
            Phase::Cancelled => "cancelled",
        }))
    }

    pub fn restoration_token(&self) -> Result<Fingerprint> {
        let record = self.restorable_record()?;
        fingerprint(&(
            "appliance-migration-restore-v1",
            record.transaction,
            record.plan_digest,
            record.backup,
        ))
    }

    fn restorable_record(&self) -> Result<Record> {
        let record = self.record()?;
        if !matches!(
            record.phase,
            Phase::Executing { .. } | Phase::TargetVerified | Phase::Restoring
        ) {
            return Err(UpdateError::MigrationRequired);
        }
        self.store.require_restorable(record.transaction)?;
        Ok(record)
    }

    /// Only a new, bounded recovery attempt can restore after expiry. Validate
    /// the disposable image before overwriting live bytes, then verify the exact
    /// bytes and source reader on the restored device before admitting boot.
    pub fn restore(&mut self, timeout_seconds: u32) -> Result<()> {
        if !(1..=MAX_SECONDS).contains(&timeout_seconds) {
            return Err(UpdateError::Invalid("invalid recovery timeout"));
        }
        let deadline = remaining(expires(timeout_seconds)?)?;
        let mut record = self.restorable_record()?;
        let digest = record.backup.as_ref().expect("validated backup").digest;
        let copy = self.disposable_restore(&record, digest, deadline)?;
        record.phase = Phase::Restoring;
        self.save(&record, deadline)?;
        check_deadline(deadline)?;
        (&self.data).rewind()?;
        copy_exact(&copy, &self.data, self.bytes, deadline)?;
        self.data.sync_all()?;
        self.adapter.validate(
            &read_only(&self.data)?,
            &record.plan,
            record.plan.source_schema,
            deadline,
        )?;
        if copy_exact(&self.data, io::sink(), self.bytes, deadline)? != digest {
            return Err(UpdateError::Invalid(
                "restored migration data digest mismatch",
            ));
        }
        self.store.clear_migration_trial(record.transaction)?;
        record.phase = Phase::Restored;
        self.save(&record, deadline)
    }

    fn record(&self) -> Result<Record> {
        read_record(&self.store.root)?.ok_or(UpdateError::MigrationRequired)
    }

    fn save(&self, record: &Record, deadline: Instant) -> Result<()> {
        check_deadline(deadline)?;
        record.validate()?;
        let data = serde_json::to_vec(record)?;
        if data.len() as u64 > MAX_JOURNAL {
            return Err(UpdateError::Invalid("migration journal exceeds limit"));
        }
        self.store
            .replace(JOURNAL, |mut file| Ok(file.write_all(&data)?))
    }

    fn backup_digest(&self, record: &Record, deadline: Instant) -> Result<Fingerprint> {
        let backup = private_file(&self.backups.join(record.artifact_name("backup")))?;
        copy_exact(&backup, io::sink(), self.bytes, deadline)
    }

    fn disposable_restore(
        &mut self,
        record: &Record,
        digest: Fingerprint,
        deadline: Instant,
    ) -> Result<File> {
        let backup = private_file(&self.backups.join(record.artifact_name("backup")))?;
        let path = self.backups.join(record.artifact_name("restore"));
        remove_if_present(&path)?;
        let copy = new_private_file(&path)?;
        // Hold the scratch image by descriptor so neither errors nor resets
        // normally leave another copy of application data on the filesystem.
        fs::remove_file(&path)?;
        if copy_exact(&backup, &copy, self.bytes, deadline)? != digest {
            return Err(UpdateError::Invalid("migration backup digest mismatch"));
        }
        copy.sync_all()?;
        self.adapter.validate(
            &read_only(&copy)?,
            &record.plan,
            record.plan.source_schema,
            deadline,
        )?;
        if copy_exact(&copy, io::sink(), self.bytes, deadline)? != digest {
            return Err(UpdateError::Invalid("disposable restore digest mismatch"));
        }
        Ok(copy)
    }
}

fn read_only(file: &File) -> io::Result<File> {
    use std::os::fd::AsRawFd;
    File::open(format!("/proc/self/fd/{}", file.as_raw_fd()))
}

fn new_private_file(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
}

fn remove_if_present(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

fn copy_exact(
    mut source: &File,
    mut output: impl Write,
    mut remaining: u64,
    deadline: Instant,
) -> Result<Fingerprint> {
    source.rewind()?;
    let mut sha = Sha256::new();
    let mut buffer = [0; 64 * 1024];
    while remaining != 0 {
        check_deadline(deadline)?;
        let limit = remaining.min(buffer.len() as u64) as usize;
        let amount = source.read(&mut buffer[..limit])?;
        if amount == 0 {
            return Err(UpdateError::Invalid(
                "migration image shorter than expected",
            ));
        }
        check_deadline(deadline)?;
        output.write_all(&buffer[..amount])?;
        sha.update(&buffer[..amount]);
        remaining -= amount as u64;
    }
    if source.read(&mut buffer[..1])? != 0 {
        return Err(UpdateError::Invalid("migration image longer than expected"));
    }
    check_deadline(deadline)?;
    Ok(sha.finalize().into())
}

fn unix_ms() -> Result<u64> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|duration| duration.as_millis().try_into().ok())
        .ok_or(UpdateError::Invalid(
            "migration requires a trusted wall clock",
        ))
}

fn expires(seconds: u32) -> Result<u64> {
    unix_ms()?
        .checked_add(u64::from(seconds) * 1000)
        .ok_or(UpdateError::Invalid("migration deadline overflow"))
}

fn remaining(until: u64) -> Result<Instant> {
    let millis = until.saturating_sub(unix_ms()?);
    if millis == 0 || millis > u64::from(MAX_SECONDS) * 1000 {
        return Err(UpdateError::Invalid(
            "migration deadline expired or clock shifted",
        ));
    }
    Ok(Instant::now() + Duration::from_millis(millis))
}

fn check_deadline(deadline: Instant) -> Result<()> {
    if Instant::now() >= deadline {
        return Err(UpdateError::Invalid("migration deadline expired"));
    }
    Ok(())
}

#[cfg(test)]
#[path = "update_migration_tests.rs"]
mod tests;
