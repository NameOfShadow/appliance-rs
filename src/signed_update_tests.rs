use crate::boot_slots::{Fallback, Phase, Slot, SlotStore};
use crate::signed_update::{
    Architecture, Manifest, Product, Release, ReleaseSpec, TrustPolicy, UpdateError,
};
use ed25519_dalek::{Signer, SigningKey};
use std::fs::{self, File};
use std::io::{self, Read};
use std::os::unix::fs::DirBuilderExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const IMAGE: &[u8] = b"example immutable system image";
static NEXT_STORE: AtomicU64 = AtomicU64::new(0);

struct Fixture {
    store: SlotStore,
    root: PathBuf,
    key: SigningKey,
}

impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "appliance-update-test-{}-{}",
            std::process::id(),
            NEXT_STORE.fetch_add(1, Ordering::Relaxed),
        ));
        fs::DirBuilder::new().mode(0o700).create(&root).unwrap();
        let key = random_key();
        let store = SlotStore::open(&root, policy(&key)).unwrap();
        store.initialize(release(1, "1.0.0"), 7).unwrap();
        Self { store, root, key }
    }

    fn stage(&self, running: Slot, sequence: u64, version: &str) -> Result<Slot, UpdateError> {
        let (manifest, signature) = sign(spec(sequence, version), &self.key);
        self.store.stage(running, &manifest, &signature, IMAGE)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.root).unwrap();
    }
}

fn random_key() -> SigningKey {
    let mut seed = [0; 32];
    File::open("/dev/urandom")
        .unwrap()
        .read_exact(&mut seed)
        .unwrap();
    SigningKey::from_bytes(&seed)
}

fn product() -> Product {
    Product {
        id: "org.example.edge".into(),
        channel: "stable".into(),
        arch: Architecture::X86_64,
    }
}

fn policy(key: &SigningKey) -> TrustPolicy {
    TrustPolicy {
        product: product(),
        boot_abi: 2,
        max_image_bytes: 1024,
        keys: vec![
            key.verifying_key()
                .as_bytes()
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect(),
        ],
    }
}

fn release(sequence: u64, version: &str) -> Release {
    Release {
        sequence,
        system: version.parse().unwrap(),
        application: version.parse().unwrap(),
    }
}

fn spec(sequence: u64, version: &str) -> ReleaseSpec {
    ReleaseSpec {
        product: product(),
        release: release(sequence, version),
        boot_abi_min: 1,
        boot_abi_max: 2,
        data_schema: 7,
        payload_url: Some("https://example.org/releases/current.img".into()),
        release_notes: "Example release".into(),
    }
}

fn sign(spec: ReleaseSpec, key: &SigningKey) -> (Vec<u8>, [u8; 64]) {
    let manifest = Manifest::describe(spec, IMAGE).unwrap();
    let signature = key.sign(&manifest).to_bytes();
    (manifest, signature)
}

#[test]
fn rejects_bad_signature_wrong_scope_and_invalid_document() {
    let key = random_key();
    let mut policy = policy(&key);
    let (manifest, signature) = sign(spec(2, "2.0.0"), &key);
    let (_, untrusted_signature) = sign(spec(2, "2.0.0"), &random_key());
    assert!(matches!(
        Manifest::verify(&manifest, &untrusted_signature, &policy),
        Err(UpdateError::Signature)
    ));
    let mut altered = manifest.clone();
    altered.push(b' ');
    assert!(matches!(
        Manifest::verify(&altered, &signature, &policy),
        Err(UpdateError::Signature)
    ));
    let mut release = spec(2, "2.0.0");
    release.product.id = "org.example.other".into();
    let (other, other_signature) = sign(release, &key);
    assert!(matches!(
        Manifest::verify(&other, &other_signature, &policy),
        Err(UpdateError::Incompatible)
    ));
    policy.product.channel = "testing".into();
    assert!(matches!(
        Manifest::verify(&manifest, &signature, &policy),
        Err(UpdateError::Incompatible)
    ));
    policy.product = product();
    policy.boot_abi = 3;
    assert!(matches!(
        Manifest::verify(&manifest, &signature, &policy),
        Err(UpdateError::Incompatible)
    ));
    policy.boot_abi = 2;
    policy.max_image_bytes = 1;
    assert!(matches!(
        Manifest::verify(&manifest, &signature, &policy),
        Err(UpdateError::Invalid(_))
    ));

    let document = String::from_utf8(manifest).unwrap().replacen(
        "\"format\":",
        "\"format\": \"appliance-system-image-v1\", \"format\":",
        1,
    );
    let signature = key.sign(document.as_bytes()).to_bytes();
    assert!(matches!(
        Manifest::verify(document.as_bytes(), &signature, &policy),
        Err(UpdateError::Json(_))
    ));
}

#[test]
fn rotation_accepts_only_the_currently_provisioned_keys() {
    let old = random_key();
    let new = random_key();
    let (manifest, old_signature) = sign(spec(2, "2.0.0"), &old);
    let new_signature = new.sign(&manifest).to_bytes();
    let mut transition = policy(&new);
    transition.keys.extend(policy(&old).keys);
    assert!(Manifest::verify(&manifest, &new_signature, &transition).is_ok());
    assert!(Manifest::verify(&manifest, &old_signature, &transition).is_ok());
    assert!(matches!(
        Manifest::verify(&manifest, &old_signature, &policy(&new)),
        Err(UpdateError::Signature)
    ));
}

#[test]
fn rejects_truncated_overlong_and_altered_images_without_changing_slots() {
    let fixture = Fixture::new();
    let (manifest, signature) = sign(spec(2, "2.0.0"), &fixture.key);
    let mut altered = IMAGE.to_vec();
    altered[0] ^= 1;
    let overlong = [IMAGE, b"extra"].concat();
    for payload in [&IMAGE[..IMAGE.len() - 1], &altered, &overlong] {
        assert!(matches!(
            fixture.store.stage(Slot::A, &manifest, &signature, payload),
            Err(UpdateError::Payload)
        ));
        assert_eq!(fixture.store.status().unwrap().highest_accepted.sequence, 1);
        assert!(fixture.store.status().unwrap().pending.is_none());
        assert!(!fixture.root.join("slot-b.img").exists());
    }
}

#[test]
fn validates_migration_and_monotonic_version_before_touching_inactive_slot() {
    let fixture = Fixture::new();
    let mut migration = spec(2, "2.0.0");
    migration.data_schema += 1;
    let (manifest, signature) = sign(migration, &fixture.key);
    assert!(matches!(
        fixture.store.stage(Slot::A, &manifest, &signature, IMAGE),
        Err(UpdateError::MigrationRequired)
    ));
    let mut downgrade = spec(2, "2.0.0");
    downgrade.release.application = "0.9.9".parse().unwrap();
    let (manifest, signature) = sign(downgrade, &fixture.key);
    assert!(matches!(
        fixture.store.stage(Slot::A, &manifest, &signature, IMAGE),
        Err(UpdateError::Stale)
    ));
    assert!(matches!(
        fixture.stage(Slot::A, 2, "1.0.0+build2"),
        Err(UpdateError::Stale)
    ));
    assert!(matches!(
        fixture.stage(Slot::B, 2, "2.0.0"),
        Err(UpdateError::Slot(_))
    ));
    assert!(!fixture.root.join("slot-b.img").exists());
}

#[test]
fn stages_arms_and_confirms_with_boot_receipt_across_reopens() {
    let fixture = Fixture::new();
    fixture.stage(Slot::A, 2, "2.0.0").unwrap();
    assert_eq!(
        fixture.store.status().unwrap().pending,
        Some((Slot::B, Phase::Staged))
    );
    assert_eq!(fixture.store.select_for_boot().unwrap().slot, Slot::A);
    fixture.store.activate().unwrap();

    let reboot = SlotStore::open(&fixture.root, policy(&fixture.key)).unwrap();
    let trial = reboot.select_for_boot().unwrap();
    assert_eq!(trial.slot, Slot::B);
    assert_eq!(
        reboot.status().unwrap().pending,
        Some((Slot::B, Phase::Attempted))
    );
    let mut image = Vec::new();
    trial.image.unwrap().read_to_end(&mut image).unwrap();
    assert_eq!(image, IMAGE);

    let receipt = serde_json::to_vec(&trial.trial.unwrap()).unwrap();
    let mut forged: serde_json::Value = serde_json::from_slice(&receipt).unwrap();
    let first = &mut forged["attempt"][0];
    *first = serde_json::json!(first.as_u64().unwrap() ^ 1);
    let forged = serde_json::from_value(forged).unwrap();
    assert!(reboot.validate_running(Slot::B, Some(&forged), 7).is_err());
    assert!(reboot.confirm_healthy(Slot::B, &forged).is_err());
    let receipt = serde_json::from_slice(&receipt).unwrap();
    reboot.validate_running(Slot::B, Some(&receipt), 7).unwrap();
    assert!(reboot.confirm_healthy(Slot::A, &receipt).is_err());
    reboot.confirm_healthy(Slot::B, &receipt).unwrap();
    assert!(reboot.confirm_healthy(Slot::B, &receipt).is_err());
    assert_eq!(reboot.select_for_boot().unwrap().slot, Slot::B);

    fixture.stage(Slot::B, 3, "3.0.0").unwrap();
    assert_eq!(
        reboot.status().unwrap().pending,
        Some((Slot::A, Phase::Staged))
    );
}

#[test]
fn unconfirmed_and_corrupt_trials_fall_back_without_resetting_replay_floor() {
    let fixture = Fixture::new();
    fixture.stage(Slot::A, 2, "2.0.0").unwrap();
    fixture.store.activate().unwrap();
    let trial = fixture.store.select_for_boot().unwrap();
    let reboot = SlotStore::open(&fixture.root, policy(&fixture.key)).unwrap();
    let fallback = reboot.select_for_boot().unwrap();
    assert_eq!(fallback.slot, Slot::A);
    assert_eq!(fallback.fallback, Some(Fallback::UnconfirmedTrial));
    assert!(
        reboot
            .confirm_healthy(Slot::B, &trial.trial.unwrap())
            .is_err()
    );
    assert!(matches!(
        fixture.stage(Slot::A, 2, "3.0.0"),
        Err(UpdateError::Stale)
    ));
    assert!(matches!(
        fixture.stage(Slot::A, 3, "1.1.0"),
        Err(UpdateError::Stale)
    ));

    fixture.stage(Slot::A, 3, "3.0.0").unwrap();
    reboot.activate().unwrap();
    fs::write(fixture.root.join("slot-b.img"), b"broken").unwrap();
    let fallback = reboot.select_for_boot().unwrap();
    assert_eq!(fallback.fallback, Some(Fallback::UnreadableTrial));
    assert_eq!(fallback.slot, Slot::A);

    fixture.stage(Slot::A, 4, "4.0.0").unwrap();
    reboot.activate().unwrap();
    let selection = reboot.select_for_boot().unwrap();
    reboot
        .confirm_healthy(Slot::B, &selection.trial.unwrap())
        .unwrap();
    fs::write(fixture.root.join("slot-b.img"), b"broken").unwrap();
    assert!(matches!(
        reboot.select_for_boot(),
        Err(UpdateError::Payload)
    ));
}

#[test]
fn interrupted_writes_leave_the_running_slot_and_allow_safe_retry() {
    struct BrokenStream(bool);
    impl Read for BrokenStream {
        fn read(&mut self, data: &mut [u8]) -> io::Result<usize> {
            if self.0 {
                return Err(io::Error::other("simulated interrupted download"));
            }
            data[0] = IMAGE[0];
            self.0 = true;
            Ok(1)
        }
    }

    let fixture = Fixture::new();
    let (manifest, signature) = sign(spec(2, "2.0.0"), &fixture.key);
    fs::write(
        fixture.root.join(".slot-b.img.new"),
        b"stale temporary image",
    )
    .unwrap();
    assert!(matches!(
        fixture
            .store
            .stage(Slot::A, &manifest, &signature, BrokenStream(false)),
        Err(UpdateError::Io(_))
    ));
    assert!(!fixture.root.join("slot-b.img").exists());

    // Force publication of slot metadata to fail after the verified image rename.
    let blocked = fixture.root.join(".slots.json.new");
    fs::create_dir(&blocked).unwrap();
    assert!(fixture.stage(Slot::A, 2, "2.0.0").is_err());
    assert_eq!(fixture.store.select_for_boot().unwrap().slot, Slot::A);
    assert!(fixture.store.status().unwrap().pending.is_none());
    assert_eq!(fs::read(fixture.root.join("slot-b.img")).unwrap(), IMAGE);
    fs::remove_dir(blocked).unwrap();
    fixture.stage(Slot::A, 2, "2.0.0").unwrap();
    fixture.store.discard_staged().unwrap();
    assert!(matches!(
        fixture.stage(Slot::A, 2, "2.0.0"),
        Err(UpdateError::Stale)
    ));
}

#[test]
fn concurrent_stage_has_one_winner_and_reinitialization_is_rejected() {
    let fixture = Fixture::new();
    let results = std::thread::scope(|scope| {
        let first = scope.spawn(|| fixture.stage(Slot::A, 2, "2.0.0"));
        let second = scope.spawn(|| fixture.stage(Slot::A, 3, "3.0.0"));
        [first.join().unwrap(), second.join().unwrap()]
    });
    assert_eq!(results.iter().filter(|result| result.is_ok()).count(), 1);
    assert!(fixture.store.initialize(release(0, "0.0.0"), 7).is_err());
    assert_eq!(
        fixture.store.status().unwrap().pending,
        Some((Slot::B, Phase::Staged))
    );
}

#[test]
fn failed_durable_boot_transitions_preserve_previous_state() {
    let fixture = Fixture::new();
    fixture.stage(Slot::A, 2, "2.0.0").unwrap();
    let blocked = fixture.root.join(".slots.json.new");
    fs::create_dir(&blocked).unwrap();
    assert!(fixture.store.activate().is_err());
    assert_eq!(fixture.store.select_for_boot().unwrap().slot, Slot::A);
    fs::remove_dir(&blocked).unwrap();

    fixture.store.activate().unwrap();
    fs::create_dir(&blocked).unwrap();
    assert!(fixture.store.select_for_boot().is_err());
    assert_eq!(
        fixture.store.status().unwrap().pending,
        Some((Slot::B, Phase::Armed))
    );
    fs::remove_dir(&blocked).unwrap();

    let trial = fixture.store.select_for_boot().unwrap().trial.unwrap();
    fs::create_dir(&blocked).unwrap();
    assert!(fixture.store.confirm_healthy(Slot::B, &trial).is_err());
    assert_eq!(fixture.store.status().unwrap().known_good, Slot::A);
    fs::remove_dir(&blocked).unwrap();
    assert_eq!(fixture.store.select_for_boot().unwrap().slot, Slot::A);
}

#[test]
fn corrupt_state_blocks_boot_and_cannot_be_reinitialized() {
    let fixture = Fixture::new();
    fs::write(fixture.root.join("slots.json"), b"{").unwrap();
    assert!(fixture.store.select_for_boot().is_err());
    assert!(fixture.stage(Slot::A, 2, "2.0.0").is_err());
    assert!(fixture.store.initialize(release(1, "1.0.0"), 7).is_err());
}

#[test]
fn consecutive_large_signed_releases_fit_all_slot_transitions() {
    let fixture = Fixture::new();
    let mut running = Slot::A;
    for sequence in 2..=3 {
        let version = format!("{sequence}.0.0+{}", "x".repeat(7700));
        running = fixture.stage(running, sequence, &version).unwrap();
        fixture.store.activate().unwrap();
        let selection = fixture.store.select_for_boot().unwrap();
        assert_eq!(selection.slot, running);
        fixture
            .store
            .confirm_healthy(running, &selection.trial.unwrap())
            .unwrap();
    }
    assert_eq!(fixture.store.status().unwrap().highest_accepted.sequence, 3);
}
