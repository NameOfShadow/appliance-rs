use appliance_sdk::prelude::*;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let appliance = ApplianceSpec::new("sdk-command-demo")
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
            "examples/appliance-hello",
        ));

    if let Some(rootfs) = std::env::args_os().nth(1) {
        appliance.write_rootfs(rootfs)?;
        println!("Installed /usr/bin/appliance-hello in the appliance rootfs");
    } else {
        let configs = appliance.render_configs()?;
        println!("appliance name: {}", appliance.name());
        println!("network.conf:\n{}", configs.network);
        println!("services.conf:\n{}", configs.services);
        println!("command: appliance-hello -> /usr/bin/appliance-hello");
    }
    Ok(())
}
