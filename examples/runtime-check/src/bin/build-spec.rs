use std::{io, path::PathBuf};

use appliance_sdk::prelude::*;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let rootfs = std::env::args_os().nth(1).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "build-spec expects the rootfs directory as its first argument",
        )
    })?;
    let rootfs = PathBuf::from(rootfs);

    let appliance = ApplianceSpec::new("runtime-check")
        .source_root(env!("CARGO_MANIFEST_DIR"))
        .identity(IdentitySpec::new(
            "Appliance OS",
            env!("CARGO_PKG_VERSION"),
            "runtime-check",
        ))
        .interface(NetworkInterface::dhcp_default("eth0"))
        .storage(StorageSpec::optional_ext4([
            "/dev/vda1",
            "/dev/sda1",
            "/dev/vda",
            "/dev/sda",
        ]))
        .command(CommandSpec::cargo_release(
            "appliance-hello",
            "appliance-hello",
        ))
        .file(RootfsFile::new(
            "assets/banner.txt",
            "/etc/appliance/banner.txt",
            0o644,
        ));

    let appliance = appliance
        .service(ServiceSpec::once("prepare", "/usr/bin/appliance-hello").arg("prepare"))
        .service(
            ServiceSpec::restart("worker", "/usr/bin/appliance-hello")
                .arg("daemon")
                .after("prepare")
                .env("TEST_MESSAGE", "hello with spaces")
                .working_directory("/srv")
                .ready_file("/run/worker.ready")
                .log_file("/var/log/worker.log")
                .restart_delay(2),
        )
        .persistent_directory("/opt/platform/state")
        .file(
            RootfsFile::new("assets/banner.txt", "/opt/platform/state/check.txt", 0o644)
                .owner(1000, 1000),
        )
        .file(
            RootfsFile::new("assets/banner.txt", "/opt/platform/state/acpi.txt", 0o644)
                .owner(1000, 1000),
        )
        .file(RootfsFile::new(
            "assets/banner.txt",
            "/opt/platform/state/seed.txt",
            0o644,
        ));
    let appliance = appliance.service(
        ServiceSpec::once("identity", "/usr/bin/appliance-hello")
            .arg("identity")
            .user(65534, 65534)
            .log_file("/var/log/identity.log"),
    );
    let appliance = appliance
        .service(
            ServiceSpec::restart("stubborn", "/usr/bin/appliance-hello")
                .arg("ignore-term")
                .log_file("/var/log/stubborn.log"),
        )
        .service(
            ServiceSpec::restart("never-ready", "/usr/bin/appliance-hello")
                .arg("daemon")
                .after("prepare")
                .env("TEST_MESSAGE", "never ready")
                .ready_file("/run/never.ready")
                .readiness_timeout(1)
                .log_file("/var/log/never-ready.log"),
        );
    let appliance = appliance.service(
        ServiceSpec::once("platform", "/usr/bin/appliance-hello")
            .arg("platform")
            .log_file("/var/log/platform.log"),
    );
    let appliance = appliance
        .service(
            ServiceSpec::restart("gate-a", "/usr/bin/appliance-hello")
                .args(["gate", "a", "b"])
                .ready_file("/run/gate-a.ready"),
        )
        .service(
            ServiceSpec::restart("gate-b", "/usr/bin/appliance-hello")
                .args(["gate", "b", "a"])
                .ready_file("/run/gate-b.ready"),
        )
        .service(
            ServiceSpec::restart("leaf", "/usr/bin/appliance-hello")
                .arg("leaf")
                .after("gate-a")
                .after("gate-b"),
        )
        .service(
            ServiceSpec::restart("health-watch", "/usr/bin/appliance-hello")
                .arg("bad-health")
                .ready_file("/run/health.ready")
                .health_file("/run/health.live", 1)
                .restart_limit(2)
                .max_restart_delay(2),
        );
    let appliance = appliance.migration(
        MigrationSpec::new("state-v1", "/usr/bin/appliance-hello")
            .arg("migrate")
            .timeout(10),
    );
    appliance.write_rootfs(&rootfs)?;
    println!(
        "Applied {} from the user project to {}",
        appliance.name(),
        rootfs.display()
    );
    Ok(())
}
