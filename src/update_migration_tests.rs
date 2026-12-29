use super::*;
use crate::boot_slots::Slot;
use crate::signed_update::{Architecture, Release, ReleaseSpec, TrustPolicy};
use ed25519_dalek::{Signer, SigningKey};
use std::os::unix::fs::{DirBuilderExt, FileExt};
use std::sync::atomic::{AtomicU64, Ordering};

const DATA: &[u8] = b"\x07original source data";
const IMAGE: &[u8] = b"APPLSYS1\0\0\0\x08signed target";
static NEXT: AtomicU64 = AtomicU64::new(0);

#[derive(Default)]
struct Options {
    fail_step: Option<&'static str>,
    reject_scratch: bool,
    reject_live_source: bool,
    reject_target: bool,
    replay: Option<Fingerprint>,
    wrong_device: bool,
}

struct Adapter<'a> {
    fixture: &'a Fixture,
    options: Options,
    executed: Vec<String>,
}

impl OfflineAdapter for Adapter<'_> {
    fn quiesce(&mut self, _: Instant) -> Result<(Identity, File, u64)> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .open(&self.fixture.data)?;
        let mut identity = self.fixture.plan.identity.clone();
        if self.options.wrong_device {
            identity.data_volume[0] ^= 1;
        }
        Ok((identity, file, DATA.len() as u64))
    }

    fn validate(&mut self, image: &File, _: &Plan, schema: u32, _: Instant) -> Result<()> {
        let scratch = image.metadata()?.nlink() == 0;
        if (scratch && self.options.reject_scratch)
            || (!scratch && schema == 7 && self.options.reject_live_source)
            || (schema == 8 && self.options.reject_target)
        {
            return Err(UpdateError::Invalid("fixture reader rejected image"));
        }
        let mut data = [0; DATA.len()];
        image.read_exact_at(&mut data, 0)?;
        if data[0] != schema as u8 || (schema == 7 && data != DATA) {
            return Err(UpdateError::Invalid("fixture schema or data mismatch"));
        }
        Ok(())
    }

    fn execute(&mut self, data: &File, step: &Step, _: Instant) -> Result<()> {
        self.executed.push(step.id.clone());
        if step.id == "prepare-data" {
            data.write_all_at(b"x", 1)?;
        } else {
            data.write_all_at(&[8], 0)?;
        }
        if self.options.fail_step == Some(&step.id) {
            data.write_all_at(b"partial", 1)?;
            data.sync_all()?;
            return Err(UpdateError::Invalid("fixture failed after writing data"));
        }
        Ok(())
    }

    fn proven_idempotent(&self, plan: Fingerprint, step: &Step) -> bool {
        self.options.replay == Some(plan) && step.implementation == [8; 32]
    }
}

struct Fixture {
    root: PathBuf,
    backups: PathBuf,
    data: PathBuf,
    target: PathBuf,
    store: SlotStore,
    plan: Plan,
    manifest: Vec<u8>,
    signature: [u8; 64],
}

impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "appliance-migration-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed),
        ));
        let mkdir = |path: &Path| fs::DirBuilder::new().mode(0o700).create(path).unwrap();
        mkdir(&root);
        let slots = root.join("slots");
        let backups = root.join("backups");
        mkdir(&slots);
        mkdir(&backups);

        let product = Product {
            id: "org.example.edge".into(),
            channel: "stable".into(),
            arch: Architecture::X86_64,
        };
        let mut seed = [0; 32];
        File::open("/dev/urandom")
            .unwrap()
            .read_exact(&mut seed)
            .unwrap();
        let key = SigningKey::from_bytes(&seed);
        let store = SlotStore::open(
            &slots,
            TrustPolicy {
                product: product.clone(),
                boot_abi: 1,
                max_image_bytes: 4096,
                keys: vec![
                    key.verifying_key()
                        .as_bytes()
                        .iter()
                        .map(|b| format!("{b:02x}"))
                        .collect(),
                ],
            },
        )
        .unwrap();
        let release = |sequence, version: &str| Release {
            sequence,
            system: version.parse().unwrap(),
            application: version.parse().unwrap(),
        };
        store.initialize(release(1, "1.0.0"), 7).unwrap();
        let mut spec = ReleaseSpec {
            product: product.clone(),
            release: release(2, "2.0.0"),
            boot_abi_min: 1,
            boot_abi_max: 1,
            data_schema: 7,
            payload_url: None,
            release_notes: String::new(),
        };
        let same_schema = Manifest::describe(spec.clone(), &b"same schema payload"[..]).unwrap();
        store
            .stage(
                Slot::A,
                &same_schema,
                &key.sign(&same_schema).to_bytes(),
                &b"same schema payload"[..],
            )
            .unwrap();
        store.discard_staged().unwrap();

        spec.data_schema = 8;
        spec.release = release(3, "3.0.0");
        let manifest = Manifest::describe(spec, IMAGE).unwrap();
        let signature = key.sign(&manifest).to_bytes();
        let plan = Plan {
            version: 1,
            identity: Identity {
                product,
                installation: [1; 32],
                data_volume: [2; 32],
            },
            source_schema: 7,
            target_schema: 8,
            target_manifest: Sha256::digest(&manifest).into(),
            target_payload: Sha256::digest(IMAGE).into(),
            data_bytes: DATA.len() as u64,
            timeout_seconds: 120,
            steps: vec![
                Step {
                    id: "prepare-data".into(),
                    implementation: [7; 32],
                    timeout_seconds: 60,
                    irreversible: false,
                },
                Step {
                    id: "publish-schema".into(),
                    implementation: [8; 32],
                    timeout_seconds: 60,
                    irreversible: true,
                },
            ],
        };

        let data = root.join("data.img");
        let target = root.join("target.img");
        fs::write(&data, DATA).unwrap();
        fs::write(&target, IMAGE).unwrap();
        Self {
            root,
            backups,
            data,
            target,
            store,
            plan,
            manifest,
            signature,
        }
    }

    fn session(&self, options: Options) -> Result<Maintenance<'_, Adapter<'_>>> {
        Maintenance::open(
            &self.store,
            &self.backups,
            Adapter {
                fixture: self,
                options,
                executed: Vec::new(),
            },
        )
    }

    fn prepare(&self, session: &mut Maintenance<'_, Adapter<'_>>) {
        session
            .prepare(
                self.plan.clone(),
                &self.manifest,
                &self.signature,
                File::open(&self.target).unwrap(),
            )
            .unwrap();
    }

    fn authorize(&self, session: &mut Maintenance<'_, Adapter<'_>>) {
        self.prepare(session);
        let consent = session.verify_backup().unwrap();
        assert!(consent.is_some());
        session.authorize(consent).unwrap();
    }

    fn assert_blocked(&self) {
        assert!(self.store.select_for_boot().is_err());
        assert!(self.store.validate_running(Slot::A, None, 7).is_err());
        assert!(self.store.guard_data_writes().is_err());
    }

    fn assert_source(&self) {
        assert_eq!(fs::read(&self.data).unwrap(), DATA);
        assert_eq!(self.store.select_for_boot().unwrap().slot, Slot::A);
        assert_eq!(self.store.status().unwrap().highest_accepted.sequence, 2);
        assert!(matches!(
            self.store
                .stage(Slot::A, &self.manifest, &self.signature, IMAGE),
            Err(UpdateError::MigrationRequired)
        ));
        assert_eq!(
            self.store.guard_data_writes().unwrap(),
            Some(self.plan.identity.data_volume)
        );
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.root).unwrap();
    }
}

#[test]
fn declined_or_stale_consent_preserves_source_and_release_floor() {
    let f = Fixture::new();
    let mut session = f.session(Options::default()).unwrap();
    f.prepare(&mut session);
    assert!(f.session(Options::default()).is_err());
    let first = session.verify_backup().unwrap();
    assert!(session.authorize(None).is_err());
    assert!(session.execute().is_err());
    drop(session);
    f.assert_blocked();

    let mut session = f.session(Options::default()).unwrap();
    session.cancel().unwrap();
    drop(session);
    f.assert_source();
    let mut session = f.session(Options::default()).unwrap();
    f.prepare(&mut session);
    let second = session.verify_backup().unwrap();
    assert_ne!(first, second);
    assert!(session.authorize(first).is_err());
    session.cancel().unwrap();
    drop(session);
    f.assert_source();
}

#[test]
fn interrupted_step_needs_independent_proof_or_exact_restore() {
    let f = Fixture::new();
    let mut session = f
        .session(Options {
            fail_step: Some("publish-schema"),
            ..Options::default()
        })
        .unwrap();
    f.authorize(&mut session);
    assert!(session.execute().is_err());
    let Phase::Executing { next, intent_until } = session.record().unwrap().phase else {
        panic!("missing step intent")
    };
    assert_eq!(next, 1);
    assert!(intent_until.is_some());
    drop(session);
    f.assert_blocked();

    let mut session = f.session(Options::default()).unwrap();
    assert!(matches!(
        session.execute(),
        Err(UpdateError::MigrationRequired)
    ));
    assert!(session.adapter.executed.is_empty());
    assert!(session.cancel().is_err());
    session.restore(30).unwrap();
    drop(session);
    f.assert_source();
}

#[test]
fn proven_idempotent_replays_only_the_incomplete_step_and_target_stays_blocked() {
    let f = Fixture::new();
    let mut session = f
        .session(Options {
            fail_step: Some("publish-schema"),
            ..Options::default()
        })
        .unwrap();
    f.authorize(&mut session);
    assert!(session.execute().is_err());
    drop(session);

    let mut session = f
        .session(Options {
            replay: Some(f.plan.fingerprint().unwrap()),
            ..Options::default()
        })
        .unwrap();
    session.execute().unwrap();
    assert_eq!(session.adapter.executed, ["publish-schema"]);
    assert_eq!(session.record().unwrap().phase, Phase::TargetVerified);
    drop(session);
    f.assert_blocked();
}

#[test]
fn backup_and_restore_require_reader_validation_and_intact_bytes() {
    let f = Fixture::new();
    let mut session = f
        .session(Options {
            reject_scratch: true,
            ..Options::default()
        })
        .unwrap();
    f.prepare(&mut session);
    assert!(session.verify_backup().is_err());
    assert_eq!(session.record().unwrap().phase, Phase::Prepared);
    drop(session);
    f.assert_blocked();

    let mut session = f
        .session(Options {
            reject_target: true,
            ..Options::default()
        })
        .unwrap();
    let approval = session.verify_backup().unwrap();
    session.authorize(approval).unwrap();
    assert!(session.execute().is_err());
    let path = f
        .backups
        .join(session.record().unwrap().artifact_name("backup"));
    fs::write(&path, [0; DATA.len()]).unwrap();
    let changed = fs::read(&f.data).unwrap();
    assert!(session.restore(30).is_err());
    assert_eq!(fs::read(&f.data).unwrap(), changed);
    fs::write(&path, DATA).unwrap();
    drop(session);

    let mut session = f
        .session(Options {
            reject_live_source: true,
            ..Options::default()
        })
        .unwrap();
    assert!(session.restore(30).is_err());
    assert_eq!(session.record().unwrap().phase, Phase::Restoring);
    assert_eq!(fs::read(&f.data).unwrap(), DATA);
    drop(session);
    f.assert_blocked();

    f.session(Options::default()).unwrap().restore(30).unwrap();
    f.assert_source();
}

#[test]
fn wrong_identity_invalid_signature_payload_and_tampered_journal_fail_closed() {
    let f = Fixture::new();
    let mut session = f
        .session(Options {
            wrong_device: true,
            ..Options::default()
        })
        .unwrap();
    assert!(matches!(
        session.prepare(
            f.plan.clone(),
            &f.manifest,
            &f.signature,
            File::open(&f.target).unwrap()
        ),
        Err(UpdateError::Incompatible)
    ));
    drop(session);

    let mut session = f.session(Options::default()).unwrap();
    assert!(matches!(
        session.prepare(
            f.plan.clone(),
            &f.manifest,
            &[0; 64],
            File::open(&f.target).unwrap()
        ),
        Err(UpdateError::Signature)
    ));
    let mut changed = IMAGE.to_vec();
    *changed.last_mut().unwrap() ^= 1;
    fs::write(&f.target, changed).unwrap();
    assert!(matches!(
        session.prepare(
            f.plan.clone(),
            &f.manifest,
            &f.signature,
            File::open(&f.target).unwrap()
        ),
        Err(UpdateError::Payload)
    ));
    assert!(!f.store.root.join(JOURNAL).exists());

    fs::write(&f.target, IMAGE).unwrap();
    f.prepare(&mut session);
    let mut journal = session.record().unwrap();
    journal.plan.steps[0].implementation[0] ^= 1;
    fs::write(
        f.store.root.join(JOURNAL),
        serde_json::to_vec(&journal).unwrap(),
    )
    .unwrap();
    drop(session);
    f.assert_blocked();
    assert!(f.session(Options::default()).is_err());
}

#[test]
fn changed_source_and_expired_intent_cannot_execute() {
    let f = Fixture::new();
    let mut session = f.session(Options::default()).unwrap();
    f.authorize(&mut session);
    fs::write(&f.data, [0; DATA.len()]).unwrap();
    assert!(session.execute().is_err());
    assert!(session.adapter.executed.is_empty());
    fs::write(&f.data, DATA).unwrap();
    drop(session);

    let mut session = f
        .session(Options {
            fail_step: Some("publish-schema"),
            replay: Some(f.plan.fingerprint().unwrap()),
            ..Options::default()
        })
        .unwrap();
    assert!(session.execute().is_err());
    let mut journal = session.record().unwrap();
    journal.phase = Phase::Executing {
        next: 1,
        intent_until: Some(unix_ms().unwrap() - 1),
    };
    session
        .save(&journal, Instant::now() + Duration::from_secs(30))
        .unwrap();
    session.adapter.executed.clear();
    assert!(session.execute().is_err());
    assert!(session.adapter.executed.is_empty());
    session.restore(30).unwrap();
    drop(session);
    f.assert_source();
}
