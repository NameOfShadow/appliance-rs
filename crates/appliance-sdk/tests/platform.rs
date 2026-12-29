use appliance_sdk::{ServiceConfig, ServiceSpec};
#[test]
fn service_options_survive_encoding_and_validate_dependencies() {
    let config = ServiceConfig::new([
        ServiceSpec::once("prepare", "/bin/true"),
        ServiceSpec::restart("worker", "/usr/bin/worker")
            .after("prepare")
            .env("MESSAGE", "hello world # newline\n")
            .env("EMPTY", "")
            .working_directory("/srv/worker")
            .ready_file("/run/worker.ready")
            .log_file("/var/log/worker.log")
            .readiness_timeout(7)
            .restart_delay(3)
            .max_restart_delay(20)
            .restart_limit(4)
            .health_file("/run/worker.healthy", 6)
            .user(65534, 65534),
    ]);
    let result = ServiceConfig::parse_with_options(
        &config.render().unwrap(),
        &config.render_options().unwrap(),
    )
    .unwrap();
    assert_eq!(config, result);
}
#[test]
fn service_cycles_and_unknown_dependencies_fail() {
    assert!(
        ServiceConfig::new([
            ServiceSpec::once("a", "/bin/true").after("b"),
            ServiceSpec::once("b", "/bin/true").after("a")
        ])
        .validate()
        .is_err()
    );
    assert!(
        ServiceConfig::new([ServiceSpec::once("a", "/bin/true").after("missing")])
            .validate()
            .is_err()
    );
}
#[test]
fn malformed_service_options_fail() {
    for value in [
        "a env KEY zzzz",
        "a directory 2f2e2e2f746d70",
        "missing delay 1",
        "a delay -1",
    ] {
        assert!(
            ServiceConfig::parse_with_options("a restart /bin/true\n", value).is_err(),
            "{value}"
        );
    }
}
#[test]
fn sendfile_preserves_cursor_and_handles_partial_chunks() {
    use std::{
        fs,
        io::{Read, Seek},
        os::unix::net::UnixStream,
    };
    let path = std::env::temp_dir().join(format!("appliance-sendfile-{}", std::process::id()));
    fs::write(&path, b"0123456789").unwrap();
    let mut file = fs::File::open(&path).unwrap();
    fs::remove_file(path).unwrap();
    let (sender, mut receiver) = UnixStream::pair().unwrap();
    let mut offset = 2;
    assert_eq!(
        appliance_sdk::zerocopy::send_file_chunk(&file, &sender, &mut offset, 3).unwrap(),
        3
    );
    assert_eq!(offset, 5);
    assert_eq!(file.stream_position().unwrap(), 0);
    let mut bytes = [0; 3];
    receiver.read_exact(&mut bytes).unwrap();
    assert_eq!(&bytes, b"234");
    offset = 10;
    assert_eq!(
        appliance_sdk::zerocopy::send_file_chunk(&file, &sender, &mut offset, 3).unwrap(),
        0
    );
    offset = u64::MAX;
    assert!(appliance_sdk::zerocopy::send_file_chunk(&file, &sender, &mut offset, 3).is_err());
}
#[test]
fn persistent_paths_are_application_directories() {
    use appliance_sdk::ApplianceSpec;
    for path in [
        "/",
        "/etc",
        "/etc/passwd",
        "/run/state",
        "/data/app",
        "/srv/../etc",
    ] {
        assert!(
            ApplianceSpec::new("test")
                .persistent_directory(path)
                .validate()
                .is_err(),
            "{path}"
        );
    }
    assert!(
        ApplianceSpec::new("test")
            .persistent_directory("/opt/app/state")
            .validate()
            .is_ok()
    );
    assert!(
        ApplianceSpec::new("test")
            .persistent_directory("/opt/app")
            .persistent_directory("/opt/app/state")
            .validate()
            .is_err()
    );
}
#[test]
fn wrong_architecture_and_missing_interpreters_are_rejected() {
    use appliance_sdk::executable::validate_guest_executable;
    let path = std::env::temp_dir().join(format!("appliance-elf-{}", std::process::id()));
    std::fs::write(&path, b"#!/missing/interpreter\n").unwrap();
    assert!(validate_guest_executable(&path, std::path::Path::new("/tmp")).is_err());
    let mut elf = vec![0u8; 64];
    elf[..4].copy_from_slice(b"\x7fELF");
    elf[4] = 2;
    elf[5] = 1;
    elf[18] = 183;
    std::fs::write(&path, &elf).unwrap();
    assert!(validate_guest_executable(&path, std::path::Path::new("/tmp")).is_err());
    elf[18] = 62;
    elf[16] = 1;
    std::fs::write(&path, &elf).unwrap();
    assert!(validate_guest_executable(&path, std::path::Path::new("/tmp")).is_err());
    std::fs::remove_file(path).unwrap();
}
#[test]
fn migrations_validate_and_roundtrip() {
    use appliance_sdk::{ApplianceSpec, MigrationSpec};
    let migration = MigrationSpec::new("state-v2", "/usr/bin/app")
        .arg("migrate")
        .timeout(10);
    assert_eq!(
        MigrationSpec::parse(migration.render().unwrap().trim()).unwrap(),
        migration
    );
    assert!(MigrationSpec::new("bad", "relative").validate().is_err());
    assert!(
        MigrationSpec::new("bad", "/bin/true")
            .timeout(0)
            .validate()
            .is_err()
    );
    assert!(
        ApplianceSpec::new("test")
            .migration(migration.clone())
            .migration(migration)
            .validate()
            .is_err()
    );
}

#[test]
fn identity_roundtrips_and_rejects_privileged_or_ambiguous_accounts() {
    use appliance_sdk::{
        AccountRole, AccountSpec, ApplianceSpec, GroupSpec, IdentitySpec, RootfsFile,
    };
    let identity = IdentitySpec::new("Test Appliance", "2026.1", "test-host")
        .console_banner("Private Console")
        .group(GroupSpec::new("worker", 1200))
        .account(AccountSpec::new("worker", 1200, 1200, AccountRole::Service))
        .account(
            AccountSpec::new("reader", 1300, 1000, AccountRole::Login)
                .home("/home/read-only")
                .supplementary_group(1200),
        );
    assert_eq!(
        IdentitySpec::parse(&identity.render().unwrap()).unwrap(),
        identity
    );
    for invalid in [
        AccountSpec::new("root", 1400, 1000, AccountRole::Login),
        AccountSpec::new("bad", 0, 1000, AccountRole::Administrator),
        AccountSpec::new("bad", 1200, 1000, AccountRole::Login),
        AccountSpec::new("bad", 1400, 65532, AccountRole::Login),
        AccountSpec::new("bad", 1400, 1000, AccountRole::Login).home("/home/../root"),
        AccountSpec::new("bad", 1400, 1000, AccountRole::Service).shell("/bin/sh"),
    ] {
        assert!(identity.clone().account(invalid).validate().is_err());
    }
    let owned = RootfsFile::new("asset", "/opt/test/state.txt", 0o600).owner(1200, 1200);
    assert!(
        ApplianceSpec::new("test")
            .identity(identity.clone())
            .file(owned)
            .validate()
            .is_ok()
    );
    let system_file = RootfsFile::new("asset", "/etc/shadow", 0o600).owner(1200, 1200);
    assert!(
        ApplianceSpec::new("test")
            .identity(identity)
            .file(system_file)
            .validate()
            .is_err()
    );
}

#[test]
fn dependency_layers_are_stable_and_identify_unknown_edges() {
    use appliance_sdk::dependency_layers;
    let dependent = ["first".into(), "second".into()];
    assert_eq!(
        dependency_layers([
            ("first", &[][..]),
            ("dependent", dependent.as_slice()),
            ("second", &[][..])
        ])
        .unwrap(),
        vec![vec![0, 2], vec![1]],
    );
    let missing = ["missing".into()];
    assert!(
        dependency_layers([("first", missing.as_slice())])
            .unwrap_err()
            .to_string()
            .contains("depends on unknown service missing")
    );
}

#[test]
fn journal_wire_keeps_newlines_and_unicode_in_a_single_record() {
    use appliance_sdk::observe::{JournalFilter, Record, Severity, Stream};
    let record = Record {
        timestamp_ms: 42,
        severity: Severity::Warning,
        stream: Stream::Stderr,
        service: Some("worker".into()),
        message: "line 1\n日本語\0line 2".into(),
    };
    let wire = record.encode();
    assert_eq!(wire.lines().count(), 1);
    assert_eq!(Record::decode(&wire).unwrap(), record);
    assert!(
        !JournalFilter {
            since_ms: Some(43),
            ..JournalFilter::default()
        }
        .matches(&record)
    );
    assert!(Record::decode("42 warn stderr worker xx").is_err());
}

#[test]
fn generated_configs_refuse_linked_files_and_allow_rebuilds() -> std::io::Result<()> {
    use appliance_sdk::ApplianceSpec;
    use std::{fs, os::unix::fs::symlink};

    let id = fs::read_to_string("/proc/sys/kernel/random/uuid")?;
    let directory = std::env::temp_dir().join(format!("sdk-config-{}", id.trim()));
    fs::create_dir(&directory)?;
    let root = directory.join("rootfs");
    let spec = ApplianceSpec::new("test");
    spec.write_rootfs(&root)?;
    spec.write_rootfs(&root)?;
    let sentinel = directory.join("sentinel");
    fs::write(&sentinel, "unchanged")?;
    for name in [
        "etc/hostname",
        "etc/appliance/identity.conf",
        "etc/appliance/services.conf",
    ] {
        let path = root.join(name);
        fs::remove_file(&path)?;
        symlink(&sentinel, &path)?;
        assert!(spec.write_rootfs(&root).is_err());
        fs::remove_file(&path)?;
        fs::hard_link(&sentinel, &path)?;
        assert!(spec.write_rootfs(&root).is_err());
        fs::remove_file(&path)?;
        assert_eq!(fs::read_to_string(&sentinel)?, "unchanged");
    }
    fs::remove_dir_all(directory)
}
