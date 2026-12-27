use std::{
    fs,
    io::Write,
    net::Ipv4Addr,
    os::raw::c_int,
    process::{Command, Output},
    thread,
    time::Duration,
};

use appliance_sdk::{NetworkConfig, NetworkMode};

pub(crate) fn bring_up_loopback() -> Result<(), String> {
    busybox(&["ip", "link", "set", "dev", "lo", "up"]).map(|_| ())
}

const CONFIG_PATH: &str = "/etc/appliance/network.conf";
const BUSYBOX: &str = "/bin/busybox";
const SELF: &str = "/bin/appliance-net";
const SIGUSR1: c_int = 10;

unsafe extern "C" {
    fn kill(pid: c_int, signal: c_int) -> c_int;
}

#[derive(Clone)]
enum Mode {
    Dhcp,
    Static {
        address: String,
        gateway: Option<Ipv4Addr>,
        dns: Vec<Ipv4Addr>,
    },
}

#[derive(Clone)]
struct Interface {
    name: String,
    mode: Mode,
    default_route: bool,
    resolver: bool,
}

pub fn command(args: &[String]) -> Result<(), String> {
    match args.first().map(String::as_str) {
        Some("run") if args.len() == 1 => run_manager(),
        Some("status") if args.len() == 1 => show_status(),
        Some("show-config") if args.len() == 1 => show_config(),
        Some("check") if args.len() == 1 => check_config(),
        Some("apply") if args.len() == 1 => apply_config(),
        Some("set") => set_interface_command(&args[1..]),
        Some("remove") if args.len() == 2 => remove_interface(&args[1]),
        Some("help" | "--help" | "-h") if args.len() == 1 => {
            print_usage();
            Ok(())
        }
        Some(action @ ("deconfig" | "bound" | "renew" | "nak" | "leasefail")) => dhcp_hook(action),
        _ => Err("invalid arguments; run 'appliance-net help'".into()),
    }
}

fn load_config() -> Result<Vec<Interface>, String> {
    let text = fs::read_to_string(CONFIG_PATH)
        .map_err(|error| format!("cannot read {CONFIG_PATH}: {error}"))?;
    parse_config(&text)
}

fn parse_config(text: &str) -> Result<Vec<Interface>, String> {
    let config = NetworkConfig::parse(text).map_err(|error| error.to_string())?;
    Ok(config
        .interfaces()
        .iter()
        .map(|interface| {
            let (mode, default_route, resolver) = match interface.mode() {
                NetworkMode::Dhcp {
                    default_route,
                    resolver,
                } => (Mode::Dhcp, *default_route, *resolver),
                NetworkMode::Static {
                    address,
                    gateway,
                    dns,
                } => (
                    Mode::Static {
                        address: address.to_string(),
                        gateway: *gateway,
                        dns: dns.clone(),
                    },
                    gateway.is_some(),
                    !dns.is_empty(),
                ),
            };
            Interface {
                name: interface.name().to_owned(),
                mode,
                default_route,
                resolver,
            }
        })
        .collect())
}

fn show_config() -> Result<(), String> {
    let text = fs::read_to_string(CONFIG_PATH)
        .map_err(|error| format!("cannot read {CONFIG_PATH}: {error}"))?;
    if text.trim().is_empty() {
        println!("(no interfaces configured)");
    } else {
        print!("{text}");
        if !text.ends_with('\n') {
            println!();
        }
    }
    Ok(())
}

fn check_config() -> Result<(), String> {
    let interfaces = load_config()?;
    if interfaces.is_empty() {
        println!("network config is valid; networking is disabled");
    } else {
        println!("network config is valid; {} interface(s)", interfaces.len());
    }
    Ok(())
}

fn set_interface_command(args: &[String]) -> Result<(), String> {
    if args.len() < 2 {
        return Err("usage: appliance-net set IFACE dhcp [default|resolver] | set IFACE static CIDR GATEWAY|- DNS|-".into());
    }
    let name = &args[0];
    validate_interface(name)?;
    let line = match args[1].as_str() {
        "dhcp" if args.len() <= 3 => {
            if args.len() == 3 && !matches!(args[2].as_str(), "default" | "resolver") {
                return Err("DHCP option must be 'default' or 'resolver'".into());
            }
            format!("interface {name} dhcp{}", args.get(2).map_or(String::new(), |v| format!(" {v}")))
        }
        "static" if args.len() == 5 => {
            format!("interface {name} static {} {} {}", args[2], args[3], args[4])
        }
        _ => return Err("usage: appliance-net set IFACE dhcp [default|resolver] | set IFACE static CIDR GATEWAY|- DNS|-".into()),
    };

    let mut interfaces = load_config()?;
    let candidate = parse_config(&line)?;
    let replacement = candidate.into_iter().next().expect("one interface parsed");
    if let Some(existing) = interfaces
        .iter_mut()
        .find(|interface| interface.name == *name)
    {
        *existing = replacement;
    } else {
        interfaces.push(replacement);
    }
    save_config(&interfaces)?;
    println!("appliance-net: saved configuration for {name}");
    apply_config()
}

fn remove_interface(name: &str) -> Result<(), String> {
    validate_interface(name)?;
    let mut interfaces = load_config()?;
    let Some(index) = interfaces
        .iter()
        .position(|interface| interface.name == name)
    else {
        return Err(format!("interface {name} is not configured"));
    };
    interfaces.remove(index);
    save_config(&interfaces)?;
    println!("appliance-net: removed configuration for {name}");
    apply_config()
}

fn save_config(interfaces: &[Interface]) -> Result<(), String> {
    let contents = interfaces
        .iter()
        .map(serialize_interface)
        .collect::<Vec<_>>()
        .join("\n");
    let contents = if contents.is_empty() {
        String::new()
    } else {
        format!("{contents}\n")
    };
    parse_config(&contents)?;

    let mut file = fs::OpenOptions::new()
        .write(true)
        .truncate(true)
        .open(CONFIG_PATH)
        .map_err(|error| format!("cannot open {CONFIG_PATH} for writing: {error}"))?;
    file.write_all(contents.as_bytes())
        .and_then(|()| file.sync_all())
        .map_err(|error| format!("cannot save {CONFIG_PATH}: {error}"))
}

fn serialize_interface(interface: &Interface) -> String {
    match &interface.mode {
        Mode::Dhcp => {
            let option = if interface.default_route {
                " default"
            } else if interface.resolver {
                " resolver"
            } else {
                ""
            };
            format!("interface {} dhcp{option}", interface.name)
        }
        Mode::Static {
            address,
            gateway,
            dns,
        } => {
            let gateway = gateway.map_or_else(|| "-".to_owned(), |value| value.to_string());
            let dns = if dns.is_empty() {
                "-".to_owned()
            } else {
                dns.iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(",")
            };
            format!(
                "interface {} static {address} {gateway} {dns}",
                interface.name
            )
        }
    }
}

fn apply_config() -> Result<(), String> {
    const SIGNAL_READY: &str = "/run/appliance-init.network-reload";
    load_config()?;
    if !std::path::Path::new(SIGNAL_READY).exists() {
        return Err(
            "PID 1 does not support live network reload; reboot to apply the saved config".into(),
        );
    }
    let result = unsafe { kill(1, SIGUSR1) };
    if result != 0 {
        return Err(format!(
            "network config is saved but PID 1 could not be signaled: {}",
            std::io::Error::last_os_error()
        ));
    }
    println!("appliance-net: asked PID 1 to restart the network service");
    Ok(())
}

fn print_usage() {
    println!("Appliance OS network manager");
    println!("  appliance-net status");
    println!("  appliance-net show-config");
    println!("  appliance-net check");
    println!("  appliance-net set IFACE dhcp [default|resolver]");
    println!("  appliance-net set IFACE static CIDR GATEWAY|- DNS|-");
    println!("  appliance-net remove IFACE");
    println!("  appliance-net apply   apply edits made directly to network.conf");
    println!("  appliance-net run     service mode");
    println!(
        "set and remove save config and apply it immediately; an empty config disables networking"
    );
}

fn validate_interface(name: &str) -> Result<(), String> {
    if name.is_empty()
        || name.len() > 15
        || !name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_.:-".contains(&byte))
    {
        return Err(format!("invalid interface name {name:?}"));
    }
    Ok(())
}

fn run_manager() -> Result<(), String> {
    let interfaces = load_config()?;
    if std::env::var_os("APPLIANCE_NETWORK_RELOAD").is_some() {
        reset_managed_network(&interfaces)?;
    } else {
        remember_managed_interfaces(&interfaces)?;
    }
    for interface in interfaces {
        thread::Builder::new()
            .name(format!("net-{}", interface.name))
            .spawn(move || supervise_interface(interface))
            .map_err(|error| format!("cannot start interface manager: {error}"))?;
    }
    loop {
        thread::sleep(Duration::from_secs(3600));
    }
}

fn reset_managed_network(interfaces: &[Interface]) -> Result<(), String> {
    let state_path = "/run/appliance-net.interfaces";
    let mut names = std::collections::BTreeSet::new();
    if let Ok(previous) = fs::read_to_string(state_path) {
        for name in previous.split_whitespace() {
            if validate_interface(name).is_ok() {
                names.insert(name.to_owned());
            }
        }
    }
    names.extend(interfaces.iter().map(|interface| interface.name.clone()));
    for name in names {
        let _ = busybox(&["ip", "addr", "flush", "dev", &name]);
    }
    let _ = busybox(&["route", "del", "default"]);
    write_resolver(&[])?;
    remember_managed_interfaces(interfaces)
}

fn remember_managed_interfaces(interfaces: &[Interface]) -> Result<(), String> {
    let state_path = "/run/appliance-net.interfaces";
    let current = interfaces
        .iter()
        .map(|interface| interface.name.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    fs::write(state_path, current)
        .map_err(|error| format!("cannot record managed interfaces: {error}"))
}

fn supervise_interface(interface: Interface) -> ! {
    loop {
        if let Err(error) = busybox(&["ip", "link", "set", "dev", &interface.name, "up"]) {
            eprintln!(
                "appliance-net: {}: cannot bring link up: {error}",
                interface.name
            );
            thread::sleep(Duration::from_secs(2));
            continue;
        }

        match &interface.mode {
            Mode::Static {
                address,
                gateway,
                dns,
            } => {
                if let Err(error) = apply_static(&interface.name, address, *gateway, dns) {
                    eprintln!(
                        "appliance-net: {}: static setup failed: {error}",
                        interface.name
                    );
                    thread::sleep(Duration::from_secs(2));
                    continue;
                }
                println!(
                    "appliance-net: {} configured with static IPv4",
                    interface.name
                );
                loop {
                    thread::sleep(Duration::from_secs(3600));
                }
            }
            Mode::Dhcp => {
                println!("appliance-net: requesting DHCP lease on {}", interface.name);
                let dhcp_started = kernel_uptime_seconds();
                let result = Command::new(BUSYBOX)
                    .args(["udhcpc", "-f", "-T", "1", "-i", &interface.name, "-s", SELF])
                    .env(
                        "APPLIANCE_DHCP_STARTED_UPTIME",
                        dhcp_started
                            .map(|seconds| seconds.to_string())
                            .unwrap_or_default(),
                    )
                    .env(
                        "APPLIANCE_DEFAULT_ROUTE",
                        if interface.default_route { "1" } else { "0" },
                    )
                    .env(
                        "APPLIANCE_RESOLVER",
                        if interface.resolver { "1" } else { "0" },
                    )
                    .status();
                match result {
                    Ok(status) => eprintln!(
                        "appliance-net: udhcpc on {} exited ({status}); retrying",
                        interface.name
                    ),
                    Err(error) => eprintln!(
                        "appliance-net: cannot start udhcpc on {}: {error}",
                        interface.name
                    ),
                }
                thread::sleep(Duration::from_secs(2));
            }
        }
    }
}

fn apply_static(
    interface: &str,
    address: &str,
    gateway: Option<Ipv4Addr>,
    dns: &[Ipv4Addr],
) -> Result<(), String> {
    let (address, prefix) = address
        .split_once('/')
        .ok_or_else(|| format!("invalid static address {address:?}"))?;
    let address = address
        .parse::<Ipv4Addr>()
        .map_err(|_| format!("invalid static IPv4 address {address:?}"))?;
    let prefix = prefix
        .parse::<u8>()
        .map_err(|_| format!("invalid static IPv4 prefix {prefix:?}"))?;
    let mask = if prefix == 0 {
        Ipv4Addr::UNSPECIFIED
    } else {
        Ipv4Addr::from(u32::MAX << (32 - prefix))
    };
    busybox(&[
        "ifconfig",
        interface,
        &address.to_string(),
        "netmask",
        &mask.to_string(),
        "up",
    ])?;
    if let Some(gateway) = gateway {
        let _ = busybox(&["route", "del", "default"]);
        busybox(&[
            "route",
            "add",
            "default",
            "gw",
            &gateway.to_string(),
            "dev",
            interface,
        ])?;
    }
    if !dns.is_empty() {
        write_resolver(dns)?;
    }
    Ok(())
}

fn dhcp_hook(action: &str) -> Result<(), String> {
    let interface = std::env::var("interface")
        .map_err(|_| "udhcpc did not provide the interface name".to_owned())?;
    validate_interface(&interface)?;
    let default_route = std::env::var("APPLIANCE_DEFAULT_ROUTE").ok().as_deref() == Some("1");
    let resolver = std::env::var("APPLIANCE_RESOLVER").ok().as_deref() == Some("1");

    match action {
        "deconfig" => {
            let _ = busybox(&["ip", "addr", "flush", "dev", &interface]);
            if default_route {
                let _ = busybox(&["route", "del", "default"]);
            }
        }
        "bound" | "renew" => {
            let address = required_ipv4_env("ip")?;
            let netmask = required_ipv4_env("subnet")?;
            busybox(&[
                "ifconfig",
                &interface,
                &address.to_string(),
                "netmask",
                &netmask.to_string(),
                "up",
            ])?;

            if default_route {
                let _ = busybox(&["route", "del", "default"]);
                if let Some(router) = std::env::var("router")
                    .unwrap_or_default()
                    .split_whitespace()
                    .next()
                {
                    let router = router
                        .parse::<Ipv4Addr>()
                        .map_err(|_| format!("invalid DHCP router {router:?}"))?;
                    busybox(&[
                        "route",
                        "add",
                        "default",
                        "gw",
                        &router.to_string(),
                        "dev",
                        &interface,
                    ])?;
                }
            }

            if resolver {
                let dns = std::env::var("dns").unwrap_or_default();
                let servers = dns
                    .split_whitespace()
                    .map(|server| {
                        server
                            .parse::<Ipv4Addr>()
                            .map_err(|_| format!("invalid DHCP DNS server {server:?}"))
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                write_resolver(&servers)?;
            }
            if action == "bound" {
                if let (Some(started), Some(now)) = (
                    std::env::var("APPLIANCE_DHCP_STARTED_UPTIME")
                        .ok()
                        .and_then(|value| value.parse::<f64>().ok()),
                    kernel_uptime_seconds(),
                ) {
                    println!(
                        "appliance-net: {} IPv4 lease configured; DHCP took {:.2}s, system uptime {:.2}s",
                        interface,
                        (now - started).max(0.0),
                        now
                    );
                } else {
                    println!("appliance-net: {} IPv4 lease configured", interface);
                }
            } else {
                println!("appliance-net: {} IPv4 lease renewed", interface);
            }
        }
        "nak" | "leasefail" => {
            eprintln!("appliance-net: DHCP {action} on {interface}");
        }
        _ => {}
    }
    Ok(())
}

fn kernel_uptime_seconds() -> Option<f64> {
    fs::read_to_string("/proc/uptime")
        .ok()?
        .split_whitespace()
        .next()?
        .parse()
        .ok()
}

fn required_ipv4_env(name: &str) -> Result<Ipv4Addr, String> {
    std::env::var(name)
        .map_err(|_| format!("udhcpc did not provide {name}"))?
        .parse()
        .map_err(|_| format!("udhcpc provided invalid IPv4 value for {name}"))
}

fn write_resolver(servers: &[Ipv4Addr]) -> Result<(), String> {
    let mut contents = String::new();
    for server in servers {
        contents.push_str(&format!("nameserver {server}\n"));
    }
    let temporary = format!("/etc/.resolv.conf.{}.tmp", std::process::id());
    fs::write(&temporary, contents)
        .map_err(|error| format!("cannot write resolver config: {error}"))?;
    fs::rename(&temporary, "/etc/resolv.conf")
        .map_err(|error| format!("cannot activate resolver config: {error}"))
}

fn busybox(args: &[&str]) -> Result<(), String> {
    let output = Command::new(BUSYBOX)
        .args(args)
        .output()
        .map_err(|error| format!("cannot run busybox {}: {error}", args.join(" ")))?;
    check_output(args, output).map(|_| ())
}

fn check_output(args: &[&str], output: Output) -> Result<String, String> {
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    if output.status.success() {
        Ok(stdout)
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr);
        Err(format!(
            "busybox {} failed: {}{}",
            args.join(" "),
            stderr.trim(),
            if stderr.is_empty() { stdout.trim() } else { "" }
        ))
    }
}

fn show_status() -> Result<(), String> {
    for args in [&["ip", "addr"][..], &["ip", "route"][..]] {
        let output = Command::new(BUSYBOX)
            .args(args)
            .output()
            .map_err(|error| format!("cannot inspect network: {error}"))?;
        print!("{}", check_output(args, output)?);
    }
    println!("DNS:");
    match fs::read_to_string("/etc/resolv.conf") {
        Ok(contents) if !contents.is_empty() => print!("{contents}"),
        Ok(_) => println!("(not configured)"),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => println!("(not configured)"),
        Err(error) => return Err(format!("cannot read /etc/resolv.conf: {error}")),
    }
    Ok(())
}
