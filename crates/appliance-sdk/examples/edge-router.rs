use appliance_sdk::prelude::*;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let uplink = NetworkInterface::dhcp_default("eth0");
    let lan = NetworkInterface::static_ipv4("eth1", "192.168.10.1/24")?;

    let appliance = ApplianceSpec::new("edge-router")
        .source_root(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."))
        .interface(uplink)
        .interface(lan)
        .service(ServiceSpec::restart("router", "/opt/edge-router/bin/router").arg("--foreground"))
        .storage(StorageSpec::required_ext4(["/dev/vda1"]))
        .file(RootfsFile::new(
            "build/cargo/release/router",
            "/opt/edge-router/bin/router",
            0o755,
        ));

    if let Some(rootfs) = std::env::args_os().nth(1) {
        appliance.write_rootfs(rootfs)?;
        println!("Applied edge-router spec to rootfs");
        return Ok(());
    }

    let configs = appliance.render_configs()?;
    println!("network.conf:\n{}", configs.network);
    println!("services.conf:\n{}", configs.services);
    println!("storage.conf:\n{}", configs.storage);
    Ok(())
}
