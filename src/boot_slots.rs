//! Durable A/B transition logic for a trusted boot adapter.
//!
//! The store lives on a private, persistent system volume. Application data
//! lives elsewhere. All paths leading to the store must be trusted.

use crate::signed_update::{
    Manifest, Product, Release, TrustPolicy, UpdateError, bounded_read, copy_verified,
};
use crate::update_migration::{Fingerprint, JournalGate, MigrationTarget, journal_gate};
use serde::{Deserialize, Serialize};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::PathBuf;

const STATE_FILE: &str = "slots.json";
// The good image, pending image and release floor can each carry a full
// manifest-sized release. Reserve another unit for slot and migration metadata.
const MAX_STATE_BYTES: u64 = 4 * crate::signed_update::MAX_MANIFEST_BYTES;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum Slot {
    A,
    B,
}

impl Slot {
    fn other(self) -> Self {
        match self {
            Self::A => Self::B,
            Self::B => Self::A,
        }
    }

    fn image(self) -> &'static str {
        match self {
            Self::A => "slot-a.img",
            Self::B => "slot-b.img",
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum Phase {
    Staged,
    Armed,
    Attempted,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Image {
    slot: Slot,
    release: Release,
    size: u64,
    sha256: [u8; 32],
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Pending {
    phase: Phase,
    image: Image,
    #[serde(default)]
    attempt: Option<[u8; 32]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    migration: Option<MigrationTarget>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct State {
    format: u32,
    product: Product,
    data_schema: u32,
    highest: Release,
    good: Option<Image>,
    pending: Option<Pending>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    confirmed_migration: Option<Fingerprint>,
}

impl State {
    fn good_slot(&self) -> Slot {
        self.good.as_ref().map_or(Slot::A, |image| image.slot)
    }

    fn validate(&self) -> Result<(), UpdateError> {
        if self.format != 1
            || self.good.as_ref().is_some_and(|image| {
                image.size == 0
                    || image.size == u64::MAX
                    || image.release.sequence > self.highest.sequence
            })
            || self.pending.as_ref().is_some_and(|pending| {
                pending.image.slot == self.good_slot()
                    || pending.image.release != self.highest
                    || pending.image.size == 0
                    || pending.image.size == u64::MAX
                    || pending.migration.as_ref().is_some_and(|target| {
                        target.schema == self.data_schema
                            || target.payload != pending.image.sha256
                            || pending.phase == Phase::Staged
                    })
            })
        {
            return Err(UpdateError::Slot(
                "invalid slot state; use trusted rescue media",
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Serialize)]
pub struct Status {
    pub known_good: Slot,
    pub data_schema: u32,
    pub highest_accepted: Release,
    pub pending: Option<(Slot, Phase)>,
}

#[derive(Debug)]
pub struct BootSelection {
    pub slot: Slot,
    /// Rewound and verified open system image. None selects the factory image.
    pub image: Option<File>,
    pub trial: Option<Trial>,
    pub fallback: Option<Fallback>,
}

#[derive(Debug, Eq, PartialEq)]
pub enum Fallback {
    UnconfirmedTrial,
    UnreadableTrial,
}

/// Bind the health acknowledgment to the slot and release of this attempt.
/// A boot adapter must carry this receipt through its trusted handoff to PID 1.
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Trial {
    slot: Slot,
    release: Release,
    product: Product,
    attempt: [u8; 32],
}

pub struct SlotStore {
    pub(crate) root: PathBuf,
    pub(crate) policy: TrustPolicy,
}

impl SlotStore {
    /// Open a pre-provisioned 0700 system-volume directory owned by this user.
    /// The caller must protect the path, policy, and volume from untrusted writers.
    pub fn open(root: impl Into<PathBuf>, policy: TrustPolicy) -> Result<Self, UpdateError> {
        let root = root.into();
        let metadata = fs::symlink_metadata(&root)?;
        // SAFETY: geteuid has no arguments or preconditions.
        let uid = unsafe { libc::geteuid() };
        if !metadata.is_dir() || metadata.uid() != uid || metadata.mode() & 0o777 != 0o700 {
            return Err(UpdateError::Slot(
                "slot directory must be owned by this user with mode 0700",
            ));
        }
        policy.validate()?;
        Ok(Self {
            root: root.canonicalize()?,
            policy,
        })
    }

    /// Initialize once while the original factory system is the running slot A.
    pub fn initialize(&self, factory: Release, data_schema: u32) -> Result<(), UpdateError> {
        let _lock = self.lock()?;
        match self.root.join(STATE_FILE).symlink_metadata() {
            Ok(_) => return Err(UpdateError::Slot("slot state is already initialized")),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
        if !matches!(
            journal_gate(&self.root, &self.policy.product)?,
            JournalGate::Absent
        ) {
            return Err(UpdateError::Slot(
                "migration history requires the original slot store",
            ));
        }
        self.save(&State {
            format: 1,
            product: self.policy.product.clone(),
            data_schema,
            highest: factory,
            good: None,
            pending: None,
            confirmed_migration: None,
        })
    }

    pub fn status(&self) -> Result<Status, UpdateError> {
        let _lock = self.lock()?;
        let state = self.load()?;
        Ok(Status {
            known_good: state.good_slot(),
            data_schema: state.data_schema,
            highest_accepted: state.highest,
            pending: state
                .pending
                .map(|pending| (pending.image.slot, pending.phase)),
        })
    }

    /// Publish an authenticated payload in the inactive slot. The running slot
    /// must come from the trusted boot adapter.
    pub fn stage(
        &self,
        running: Slot,
        manifest: &[u8],
        signature: &[u8],
        payload: impl Read,
    ) -> Result<Slot, UpdateError> {
        let verified = Manifest::verify(manifest, signature, &self.policy)?;
        let _lock = self.lock()?;
        let mut state = self.load()?;
        if state.good_slot() != running || state.pending.is_some() {
            return Err(UpdateError::Slot(
                "staging requires the running known-good slot and no pending update",
            ));
        }
        let manifest = verified.manifest();
        if !manifest.spec.release.advances(&state.highest) {
            return Err(UpdateError::Stale);
        }
        if manifest.spec.data_schema != state.data_schema {
            return Err(UpdateError::MigrationRequired);
        }
        let slot = running.other();
        self.replace(slot.image(), |file| verified.copy_image(payload, file))?;
        state.highest = manifest.spec.release.clone();
        state.pending = Some(Pending {
            phase: Phase::Staged,
            attempt: None,
            migration: None,
            image: Image {
                slot,
                release: state.highest.clone(),
                size: manifest.size,
                sha256: verified.digest(),
            },
        });
        self.save(&state)?;
        Ok(slot)
    }

    pub fn activate(&self) -> Result<(), UpdateError> {
        let _lock = self.lock()?;
        let mut state = self.load()?;
        let pending = staged(&mut state)?;
        pending.phase = Phase::Armed;
        self.save(&state)
    }

    pub fn discard_staged(&self) -> Result<(), UpdateError> {
        let _lock = self.lock()?;
        let mut state = self.load()?;
        staged(&mut state)?;
        state.pending = None;
        self.save(&state)
    }

    /// Call once per boot before starting the selected system. Same-schema
    /// attempts may fall back. An unconfirmed migration requires restoration.
    pub fn select_for_boot(&self) -> Result<BootSelection, UpdateError> {
        self.select_for_boot_checked(|_, _| Ok(()))
    }

    pub fn select_for_boot_checked(
        &self,
        check_data: impl FnOnce(u32, Option<Fingerprint>) -> Result<(), UpdateError>,
    ) -> Result<BootSelection, UpdateError> {
        let _lock = self.lock()?;
        let mut state = self.load_slot_state()?;
        let (schema, identity) = self.boot_data(&state)?;
        check_data(schema, identity)?;
        let fallback = match state.pending.as_mut() {
            Some(pending) if pending.phase == Phase::Armed => {
                let slot = pending.image.slot;
                match self.open_image(&pending.image) {
                    Ok(image) => {
                        let mut attempt = [0; 32];
                        File::open("/dev/urandom")?.read_exact(&mut attempt)?;
                        pending.phase = Phase::Attempted;
                        pending.attempt = Some(attempt);
                        let trial = Trial {
                            slot,
                            release: pending.image.release.clone(),
                            product: state.product.clone(),
                            attempt,
                        };
                        self.save(&state)?;
                        return Ok(BootSelection {
                            slot,
                            image: Some(image),
                            trial: Some(trial),
                            fallback: None,
                        });
                    }
                    Err(error) if pending.migration.is_some() => return Err(error),
                    Err(_) => Some(Fallback::UnreadableTrial),
                }
            }
            Some(pending) if pending.phase == Phase::Attempted => {
                if pending.migration.is_some() {
                    return Err(UpdateError::MigrationRequired);
                }
                Some(Fallback::UnconfirmedTrial)
            }
            _ => None,
        };
        if fallback.is_some() {
            state.pending = None;
            self.save(&state)?;
        }
        Ok(BootSelection {
            slot: state.good_slot(),
            image: state
                .good
                .as_ref()
                .map(|good| self.open_image(good))
                .transpose()?,
            trial: None,
            fallback,
        })
    }

    /// PID 1 calls this after its required services and health policy succeed.
    /// The running slot and receipt must originate from the trusted boot adapter.
    pub fn confirm_healthy(&self, running: Slot, trial: &Trial) -> Result<(), UpdateError> {
        let _lock = self.lock()?;
        let mut state = self.load()?;
        validate_attempt(&state, running, trial)?;
        let pending = state.pending.take().expect("validated attempt");
        if let Some(target) = pending.migration {
            state.data_schema = target.schema;
            state.confirmed_migration = Some(target.transaction);
        }
        state.good = Some(pending.image);
        self.save(&state)
    }

    pub fn validate_running(
        &self,
        running: Slot,
        trial: Option<&Trial>,
        data_schema: u32,
    ) -> Result<(), UpdateError> {
        let _lock = self.lock()?;
        let state = self.load()?;
        if self.boot_data(&state)?.0 != data_schema {
            return Err(UpdateError::MigrationRequired);
        }
        if let Some(trial) = trial {
            validate_attempt(&state, running, trial)
        } else if running == state.good_slot()
            && !state
                .pending
                .as_ref()
                .is_some_and(|p| p.phase == Phase::Attempted)
        {
            Ok(())
        } else {
            Err(UpdateError::Slot(
                "running slot does not match durable state",
            ))
        }
    }

    fn open_image(&self, image: &Image) -> Result<File, UpdateError> {
        let mut file = File::open(self.root.join(image.slot.image()))?;
        if !file.metadata()?.is_file() {
            return Err(UpdateError::Payload);
        }
        copy_verified(&mut file, io::sink(), image.size, image.sha256)?;
        file.rewind()?;
        Ok(file)
    }

    /// The coordinator checks the journal and selected schema before launching
    /// userspace. PID 1 repeats the check before mounting data writable.
    pub fn guarded_data(&self) -> Result<(u32, Option<Fingerprint>), UpdateError> {
        self.with_data_guard(|schema, identity| Ok((schema, identity)))
    }

    pub fn with_data_guard<T>(
        &self,
        action: impl FnOnce(u32, Option<Fingerprint>) -> Result<T, UpdateError>,
    ) -> Result<T, UpdateError> {
        let _lock = self.lock()?;
        let (schema, identity) = self.boot_data(&self.load_slot_state()?)?;
        action(schema, identity)
    }

    pub fn guard_data_writes(&self) -> Result<Option<Fingerprint>, UpdateError> {
        Ok(self.guarded_data()?.1)
    }

    /// All maintenance operations hold the same lock used by slot selection.
    pub(crate) fn migration_source(
        &self,
        transaction: Option<Fingerprint>,
    ) -> Result<(u32, Release, Option<Fingerprint>), UpdateError> {
        let state = self.load_slot_state()?;
        if let Some(pending) = &state.pending
            && pending
                .migration
                .as_ref()
                .is_none_or(|target| Some(target.transaction) != transaction)
        {
            return Err(UpdateError::Slot(
                "migration requires no unrelated pending slot",
            ));
        }
        Ok((state.data_schema, state.highest, state.confirmed_migration))
    }

    pub(crate) fn arm_migration(
        &self,
        source: u32,
        target: &MigrationTarget,
        release: Release,
        size: u64,
        write: impl FnOnce(&File) -> Result<(), UpdateError>,
    ) -> Result<(), UpdateError> {
        let mut state = self.load_slot_state()?;
        if state.data_schema != source {
            return Err(UpdateError::MigrationRequired);
        }
        if let Some(pending) = &state.pending {
            if pending.phase == Phase::Armed
                && pending.migration.as_ref() == Some(target)
                && pending.image.release == release
                && pending.image.size == size
            {
                self.open_image(&pending.image)?;
                return Ok(());
            }
            return Err(UpdateError::MigrationRequired);
        }
        if !release.advances(&state.highest) {
            return Err(UpdateError::Stale);
        }
        let slot = state.good_slot().other();
        self.replace(slot.image(), write)?;
        state.highest = release.clone();
        state.pending = Some(Pending {
            phase: Phase::Armed,
            attempt: None,
            migration: Some(target.clone()),
            image: Image {
                slot,
                release,
                size,
                sha256: target.payload,
            },
        });
        self.save(&state)
    }

    pub(crate) fn clear_migration_trial(
        &self,
        transaction: Fingerprint,
    ) -> Result<(), UpdateError> {
        let mut state = self.load_slot_state()?;
        if state.confirmed_migration == Some(transaction) {
            return Err(UpdateError::MigrationRequired);
        }
        if let Some(pending) = &state.pending {
            if pending
                .migration
                .as_ref()
                .is_none_or(|target| target.transaction != transaction)
            {
                return Err(UpdateError::MigrationRequired);
            }
            state.pending = None;
            self.save(&state)?;
        }
        Ok(())
    }

    pub(crate) fn migration_trial(
        &self,
        transaction: Fingerprint,
    ) -> Result<Option<&'static str>, UpdateError> {
        let state = self.load_slot_state()?;
        if state.confirmed_migration == Some(transaction) {
            return Ok(Some("confirmed"));
        }
        Ok(state.pending.as_ref().and_then(|pending| {
            pending
                .migration
                .as_ref()
                .filter(|target| target.transaction == transaction)?;
            match pending.phase {
                Phase::Armed => Some("trial-armed"),
                Phase::Attempted => Some("trial-attempted"),
                Phase::Staged => None,
            }
        }))
    }

    pub(crate) fn require_restorable(&self, transaction: Fingerprint) -> Result<(), UpdateError> {
        let (_, _, confirmed) = self.migration_source(Some(transaction))?;
        if confirmed == Some(transaction) {
            return Err(UpdateError::MigrationRequired);
        }
        Ok(())
    }

    fn load(&self) -> Result<State, UpdateError> {
        let state = self.load_slot_state()?;
        self.boot_data(&state)?;
        Ok(state)
    }

    fn boot_data(&self, state: &State) -> Result<(u32, Option<Fingerprint>), UpdateError> {
        let pending = state
            .pending
            .as_ref()
            .and_then(|slot| slot.migration.as_ref());
        match journal_gate(&self.root, &state.product)? {
            JournalGate::Absent if pending.is_none() && state.confirmed_migration.is_none() => {
                Ok((state.data_schema, None))
            }
            JournalGate::Source { schema, identity }
                if pending.is_none() && state.data_schema == schema =>
            {
                Ok((schema, Some(identity)))
            }
            JournalGate::Target {
                source,
                target,
                identity,
            } if state.data_schema == source && pending == Some(&target) => {
                Ok((target.schema, Some(identity)))
            }
            JournalGate::Target {
                target, identity, ..
            } if pending.is_none()
                && state.data_schema == target.schema
                && state.confirmed_migration == Some(target.transaction) =>
            {
                Ok((target.schema, Some(identity)))
            }
            _ => Err(UpdateError::MigrationRequired),
        }
    }

    fn load_slot_state(&self) -> Result<State, UpdateError> {
        let data = bounded_read(File::open(self.root.join(STATE_FILE))?, MAX_STATE_BYTES)?;
        let state: State = serde_json::from_slice(&data)?;
        state.validate()?;
        if state.product != self.policy.product {
            return Err(UpdateError::Incompatible);
        }
        Ok(state)
    }

    fn save(&self, state: &State) -> Result<(), UpdateError> {
        state.validate()?;
        let data = serde_json::to_vec(state)?;
        if data.len() as u64 > MAX_STATE_BYTES {
            return Err(UpdateError::Slot("slot state exceeds its size limit"));
        }
        self.replace(STATE_FILE, |mut file| Ok(file.write_all(&data)?))
    }

    pub(crate) fn replace(
        &self,
        name: &str,
        write: impl FnOnce(&File) -> Result<(), UpdateError>,
    ) -> Result<(), UpdateError> {
        let temporary = self.root.join(format!(".{name}.new"));
        // Exclusive access is held throughout. Only a previous interrupted writer
        // can leave this file behind.
        match fs::remove_file(&temporary) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            result => result?,
        }
        let result = (|| {
            let file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&temporary)?;
            write(&file)?;
            file.sync_all()?;
            fs::rename(&temporary, self.root.join(name))?;
            File::open(&self.root)?.sync_all()?;
            Ok(())
        })();
        if result.is_err() {
            let _ = fs::remove_file(&temporary);
        }
        result
    }

    pub(crate) fn try_maintenance_lock(&self) -> Result<File, UpdateError> {
        self.lock_with(libc::LOCK_EX | libc::LOCK_NB)
    }

    fn lock(&self) -> Result<File, UpdateError> {
        self.lock_with(libc::LOCK_EX)
    }

    fn lock_with(&self, flags: i32) -> Result<File, UpdateError> {
        let file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .open(self.root.join(".lock"))?;
        loop {
            // SAFETY: file owns the live descriptor for the whole critical section.
            if unsafe { libc::flock(file.as_raw_fd(), flags) } == 0 {
                return Ok(file);
            }
            let error = io::Error::last_os_error();
            if error.kind() != io::ErrorKind::Interrupted {
                return Err(error.into());
            }
        }
    }
}

fn staged(state: &mut State) -> Result<&mut Pending, UpdateError> {
    state
        .pending
        .as_mut()
        .filter(|pending| pending.phase == Phase::Staged)
        .ok_or(UpdateError::Slot("no staged update"))
}

fn validate_attempt(state: &State, running: Slot, trial: &Trial) -> Result<(), UpdateError> {
    if state.pending.as_ref().is_some_and(|pending| {
        pending.phase == Phase::Attempted
            && pending.image.slot == running
            && trial.slot == running
            && pending.image.release == trial.release
            && state.product == trial.product
            && pending.attempt == Some(trial.attempt)
    }) {
        Ok(())
    } else {
        Err(UpdateError::Slot(
            "receipt does not match the attempted boot",
        ))
    }
}
