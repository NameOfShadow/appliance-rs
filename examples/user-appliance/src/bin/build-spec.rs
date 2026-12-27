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

    let appliance = ApplianceSpec::new("hello-appliance")
        .source_root(env!("CARGO_MANIFEST_DIR"))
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

    appliance.write_rootfs(&rootfs)?;
    println!(
        "Applied {} from the user project to {}",
        appliance.name(),
        rootfs.display()
    );
    Ok(())
}
