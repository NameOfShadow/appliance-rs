use appliance_init::guest_lifecycle::{
    Desired, GuestManifest, MANIFEST_PATH, Observation, Outcome, PlanStatus, ReconcileBackend,
    Resource,
};
use appliance_sdk::{ServiceConfig, ServiceSpec};
use serde_json::{Value, json};
use std::cell::Cell;
use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

struct Temp(PathBuf);

impl Temp {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "appliance-lifecycle-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed),
        ));
        fs::create_dir(&path).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        Self(path)
    }

    fn state(&self) -> PathBuf {
        self.0.join("state")
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn manifest(jobs: Value, resources: Value) -> GuestManifest {
    GuestManifest::parse(
        &serde_json::to_vec(&json!({
            "version": 1,
            "first_boot": {"version": 1, "jobs": jobs},
            "reconcile": {"version": 1, "resources": resources},
        }))
        .unwrap(),
    )
    .unwrap()
}

fn services() -> ServiceConfig {
    ServiceConfig::new([
        ServiceSpec::once("seed", "/bin/seed"),
        ServiceSpec::once("finish", "/bin/finish").after("seed"),
    ])
}

#[test]
fn omission_creates_no_records_and_completed_jobs_survive_reboot() {
    let dir = Temp::new();
    assert!(GuestManifest::load(&dir.0).unwrap().is_none());
    manifest(json!([]), json!([]))
        .run_jobs(&dir.state(), &services(), |_, _| unreachable!())
        .unwrap();
    assert!(!dir.state().exists());
    let image = manifest(
        json!([{"id":"stable-seed","service":"seed"},{"id":"stable-finish","service":"finish"}]),
        json!([]),
    );
    let mut ran = Vec::new();
    image
        .run_jobs(&dir.state(), &services(), |job, service| {
            let marker = fs::read_to_string(dir.state().join(format!("{}.json", job.id)))?;
            assert!(marker.contains("\"running\""));
            ran.push(service.name().to_owned());
            Ok(())
        })
        .unwrap();
    assert_eq!(ran, ["seed", "finish"]);
    assert_eq!(
        dir.state().metadata().unwrap().permissions().mode() & 0o777,
        0o700
    );
    let marker = dir.state().join("stable-seed.json");
    assert_eq!(
        marker.metadata().unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert!(
        fs::read_to_string(marker)
            .unwrap()
            .contains("\"succeeded\"")
    );
    image
        .run_jobs(&dir.state(), &services(), |_, _| unreachable!())
        .unwrap();
    assert!(image.approve_retry(&dir.state(), "stable-seed").is_err());
    let rebound = manifest(json!([{"id":"stable-seed","service":"finish"}]), json!([]));
    let new_config = ServiceConfig::new([ServiceSpec::once("finish", "/bin/finish")]);
    let error = rebound
        .run_jobs(&dir.state(), &new_config, |_, _| unreachable!())
        .unwrap_err();
    assert!(error.to_string().contains("bound to a different service"));
}

#[test]
fn interruption_blocks_later_jobs_until_explicit_retry() {
    let dir = Temp::new();
    let image = manifest(
        json!([{"id":"one","service":"seed"},{"id":"two","service":"finish"}]),
        json!([]),
    );
    let attempt = std::panic::catch_unwind(|| {
        image
            .run_jobs(&dir.state(), &services(), |job, _| {
                assert_eq!(job.id, "one");
                panic!("simulated power loss after starting the job");
            })
            .unwrap();
    });
    assert!(attempt.is_err());
    let error = image
        .run_jobs(&dir.state(), &services(), |_, _| unreachable!())
        .unwrap_err();
    assert!(error.to_string().contains("uncertain"));
    assert!(!dir.state().join("two.json").exists());
    image.approve_retry(&dir.state(), "one").unwrap();
    image.approve_retry(&dir.state(), "one").unwrap();
    let seen = Cell::new(0);
    image
        .run_jobs(&dir.state(), &services(), |_, _| {
            seen.set(seen.get() + 1);
            Ok(())
        })
        .unwrap();
    assert_eq!(seen.get(), 2);
}

#[test]
fn declared_safe_retry_and_private_state_validation() {
    let dir = Temp::new();
    let image = manifest(
        json!([{"id":"one","service":"seed","retry_safe":true}]),
        json!([]),
    );
    assert!(
        image
            .run_jobs(&dir.state(), &services(), |_, _| Err(io::Error::other(
                "failure"
            )))
            .is_err()
    );
    image
        .run_jobs(&dir.state(), &services(), |_, _| Ok(()))
        .unwrap();
    fs::set_permissions(dir.state(), fs::Permissions::from_mode(0o755)).unwrap();
    assert!(
        image
            .run_jobs(&dir.state(), &services(), |_, _| unreachable!())
            .is_err()
    );
    std::os::unix::fs::symlink(&dir.0, dir.0.join("redirect")).unwrap();
    assert!(
        image
            .run_jobs(&dir.0.join("redirect"), &services(), |_, _| unreachable!())
            .is_err()
    );
}

#[derive(Default)]
struct Fixture {
    enabled: bool,
    attempts: usize,
}

impl ReconcileBackend for Fixture {
    fn observe(&self, resource: &Resource) -> Observation {
        let (status, detail) = match resource.desired() {
            Desired::Enabled if self.enabled => (PlanStatus::Satisfied, "enabled"),
            Desired::Enabled => (PlanStatus::Pending, "disabled"),
            Desired::Baked => (PlanStatus::Blocked, "protected network"),
            _ => (PlanStatus::Pending, "would change"),
        };
        Observation {
            status,
            detail: detail.into(),
        }
    }

    fn apply(&mut self, resource: &Resource) -> io::Result<String> {
        self.attempts += 1;
        if resource.desired() == Desired::Enabled {
            self.enabled = true;
            return Ok("accepted".into());
        }
        Err(io::Error::other("guest mutation failed"))
    }
}

#[test]
fn plan_is_read_only_revision_is_checked_and_apply_reports_partial_results() {
    let image = manifest(
        json!([]),
        json!([
            {"id":"uplink","kind":"network","name":"eth0"},
            {"id":"worker","kind":"service","name":"worker"},
            {"id":"account","kind":"identity","name":"user","desired":"locked"}
        ]),
    );
    let mut fixture = Fixture::default();
    let plan = image.plan("boot-a", &fixture);
    assert_eq!(fixture.attempts, 0);
    assert!(image.apply("boot-b", &plan.revision, &mut fixture).is_err());
    assert_eq!(fixture.attempts, 0);
    let report = image.apply("boot-a", &plan.revision, &mut fixture).unwrap();
    assert_eq!(
        report
            .entries
            .iter()
            .map(|entry| entry.outcome)
            .collect::<Vec<_>>(),
        [Outcome::Blocked, Outcome::Accepted, Outcome::Failed]
    );
    assert!(image.apply("boot-a", &plan.revision, &mut fixture).is_err());
    let current = image.plan("boot-a", &fixture);
    let report = image
        .apply("boot-a", &current.revision, &mut fixture)
        .unwrap();
    assert_eq!(report.entries[1].outcome, Outcome::Satisfied);
    assert_eq!(fixture.attempts, 3);
}

#[test]
fn assembled_validation_resolves_references_and_protects_management() {
    let dir = Temp::new();
    let config = dir.0.join("etc/appliance");
    let bin = dir.0.join("bin");
    fs::create_dir_all(&config).unwrap();
    fs::create_dir(&bin).unwrap();
    let assembled = ServiceConfig::new([
        ServiceSpec::restart("network", "/bin/busybox").after("uplink-helper"),
        ServiceSpec::restart("uplink-helper", "/bin/busybox"),
        ServiceSpec::restart("worker", "/bin/busybox"),
        ServiceSpec::once("seed", "/bin/seed"),
    ]);
    fs::write(config.join("services.conf"), assembled.render().unwrap()).unwrap();
    fs::write(
        config.join("service-options.conf"),
        assembled.render_options().unwrap(),
    )
    .unwrap();
    fs::write(config.join("network.conf"), "interface eth0 dhcp default\n").unwrap();
    fs::write(config.join("storage.conf"), "required ext4 /dev/vda\n").unwrap();
    fs::write(bin.join("seed"), "#!/bin/seed\n").unwrap();
    fs::set_permissions(bin.join("seed"), fs::Permissions::from_mode(0o755)).unwrap();

    let image = manifest(
        json!([{"id":"one","service":"seed"}]),
        json!([
            {"id":"uplink","kind":"network","name":"eth0"},
            {"id":"disk","kind":"storage","name":"data"},
            {"id":"worker","kind":"service","name":"worker","desired":"disabled"}
        ]),
    );
    image.validate_assembled(&dir.0).unwrap();
    let protected = manifest(
        json!([]),
        json!([
            {"id":"bypass","kind":"service","name":"uplink-helper","desired":"disabled"}
        ]),
    );
    assert!(protected.validate_assembled(&dir.0).is_err());
    let unknown = manifest(
        json!([]),
        json!([
            {"id":"bogus","kind":"identity","name":"missing"}
        ]),
    );
    assert!(unknown.validate_assembled(&dir.0).is_err());
    assert!(GuestManifest::parse(br#"{"version":2}"#).is_err());
    assert!(
        GuestManifest::parse(
            br#"{"version":1,"first_boot":{"version":1,"jobs":[{"id":"../x","service":"seed"}]}}"#
        )
        .is_err()
    );

    let path = dir.0.join(MANIFEST_PATH);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, serde_json::to_vec(&image).unwrap()).unwrap();
    assert_eq!(
        GuestManifest::load(Path::new(&dir.0))
            .unwrap()
            .unwrap()
            .jobs()
            .len(),
        1
    );
}
