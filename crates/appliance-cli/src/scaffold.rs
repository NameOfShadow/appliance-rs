use super::{Lock, Project, Result, VERSION, backend, cache, quote, sdk_bridge, ui, valid_name};
use std::{
    env, fs,
    io::{self, IsTerminal, Write},
    path::Path,
};

const NEW_USAGE: &str = "usage: appliance new [NAME] [DIRECTORY] [--name NAME] [--directory DIRECTORY] [--template minimal|router|firewall] [--sdk rust] [--non-interactive]";
const ADD_USAGE: &str = "usage: appliance add command|service NAME [--layout file|module]";

pub fn supports_typed_spec(backend: &Path) -> bool {
    backend.join("crates/appliance-sdk/src/build.rs").is_file()
}

pub fn create(args: &[String]) -> Result<()> {
    let mut positional = Vec::new();
    let (mut name, mut directory, mut template, mut sdk) = (None, None, None, None);
    let mut non_interactive = false;
    let mut args = args.iter().map(String::as_str);
    while let Some(arg) = args.next() {
        let option = match arg {
            "--name" => &mut name,
            "--directory" => &mut directory,
            "--template" => &mut template,
            "--sdk" => &mut sdk,
            "--non-interactive" if !non_interactive => {
                non_interactive = true;
                continue;
            }
            _ if arg.starts_with('-') => {
                return Err(format!("unknown option {arg}\n{NEW_USAGE}").into());
            }
            _ => {
                positional.push(arg);
                continue;
            }
        };
        if option.is_some() {
            return Err(format!("{arg} was given more than once").into());
        }
        *option = Some(
            args.next()
                .filter(|value| !value.is_empty() && !value.starts_with("--"))
                .ok_or_else(|| format!("{arg} requires a value"))?,
        );
    }
    let mut positional = positional.into_iter();
    let name = name.or_else(|| positional.next());
    let directory = directory.or_else(|| positional.next());
    if positional.next().is_some() {
        return Err(NEW_USAGE.into());
    }
    if sdk.is_some_and(|sdk| sdk != "rust") {
        return Err("only --sdk rust is supported".into());
    }
    let template = template.unwrap_or("minimal");
    let (profile, adapters) = match template {
        "minimal" => ("minimal", 1),
        "router" => ("network", 2),
        "firewall" => ("firewall", 2),
        _ => return Err("unknown template; choose minimal, router or firewall".into()),
    };
    let name = match name {
        Some(name) => name.to_owned(),
        None if non_interactive => "my-appliance".to_owned(),
        None if io::stdin().is_terminal() && io::stderr().is_terminal() => {
            eprint!("Project name [my-appliance] (Rust SDK): ");
            io::stderr().flush()?;
            let mut name = String::new();
            if io::stdin().read_line(&mut name)? == 0 {
                return Err("no project name entered".into());
            }
            if name.trim().is_empty() {
                "my-appliance".to_owned()
            } else {
                name.trim().to_owned()
            }
        }
        None => {
            return Err(
                format!("provide a project name or use --non-interactive\n{NEW_USAGE}").into(),
            );
        }
    };
    if !valid_name(&name) {
        return Err("project names must start with a lowercase letter and use lowercase letters, digits and single hyphens".into());
    }

    let destination = env::current_dir()?.join(directory.unwrap_or(&name));
    if destination.symlink_metadata().is_ok() {
        return Err("destination already exists".into());
    }
    let os = backend()?;
    let typed = supports_typed_spec(&os);
    if !typed && sdk.is_some() {
        return Err("this backend lacks the typed Rust SDK; select a compatible backend".into());
    }
    let pin = cache::pin(&os);
    let backend_reference = if pin.is_some() {
        format!("cache:{VERSION}")
    } else {
        os.to_str().ok_or("non UTF-8 backend")?.to_owned()
    };
    let source = |name: &str| os.join("examples/user-appliance/src/bin").join(name);
    let secondary = if adapters == 2 {
        "\n        .interface(NetworkInterface::static_ipv4(\"eth1\", \"192.168.20.1/24\")?)"
    } else {
        ""
    };
    let mut files = Vec::new();
    let mut manifest = format!(
        "format = 1\nname = {}\nplatform = {}\nbackend = {}\n",
        quote(&name),
        quote(VERSION),
        quote(&backend_reference),
    );
    if let Some(hash) = pin {
        manifest.push_str(&format!("backend-sha256 = \"{hash}\"\n"));
    }
    let mut cargo = format!(
        "[package]\nname = {}\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.88\"\n\n[workspace]\n\n[dependencies]\nappliance-sdk = {{ path = \".appliance/sdk\" }}\n\n[profile.release]\npanic = \"abort\"\nstrip = true\nlto = true\ncodegen-units = 1\n",
        quote(&name)
    );
    if typed {
        manifest.push_str("sdk = \"rust\"\n");
        cargo.push_str("\n[[bin]]\nname = \"build-spec\"\npath = \"system.rs\"\n");
        files.push(("system.rs", format!(
            "use appliance_sdk::prelude::*;\n\nfn main() -> Result<(), Box<dyn std::error::Error>> {{\n    let system = ApplianceSpec::new(env!(\"CARGO_PKG_NAME\"))\n        .source_root(env!(\"CARGO_MANIFEST_DIR\"))\n        .interface(NetworkInterface::dhcp_default(\"eth0\")){secondary}\n        .storage(StorageSpec::optional_ext4([\"/dev/vda1\", \"/dev/sda1\", \"/dev/vda\", \"/dev/sda\"]));\n    appliance_sdk::build::run(system)?;\n    Ok(())\n}}\n"
        )));
    } else {
        // Published format-1 backends predate the typed entry point.
        manifest.push_str("builder = \"build-spec\"\nbinaries = \"appliance-hello\"\n");
        let spec = fs::read_to_string(source("build-spec.rs"))?.replace("hello-appliance", &name);
        let dhcp = ".interface(NetworkInterface::dhcp_default(\"eth0\"))";
        files.push((
            "src/bin/build-spec.rs",
            spec.replace(dhcp, &format!("{dhcp}{secondary}")),
        ));
        files.push((
            "src/bin/appliance-hello.rs",
            fs::read_to_string(source("appliance-hello.rs"))?,
        ));
        files.push(("assets/banner.txt", format!("Welcome to {name}!\n")));
        files.push(("README.md", format!(
            "# {name}\n\nRun `appliance doctor`, `appliance build`, then `appliance run`.\nEdit `src/bin/build-spec.rs` to describe the OS and `assets/` for files.\nAdd guest binaries to the comma-separated `binaries` setting in `appliance.toml`.\nRun `appliance prepare` after cloning to restore the SDK link.\n"
        )));
    }
    manifest.push_str(&format!(
        "target = \"x86_64-unknown-linux-musl\"\nkernel = \"auto\"\nprofile = \"{profile}\"\nmemory = \"256\"\ncpus = \"2\"\nadapters = \"{adapters}\"\ncommand-set = \"standard\"\n"
    ));
    files.extend([
        ("AGENTS.md", project_guidance(typed)),
        ("Cargo.toml", cargo),
        ("appliance.toml", manifest),
        (".gitignore", "/target/\n/.appliance/\n".to_owned()),
    ]);
    fs::create_dir_all(destination.parent().ok_or("invalid destination")?)?;
    fs::create_dir(&destination)?;
    for (name, contents) in files {
        let file = destination.join(name);
        fs::create_dir_all(file.parent().expect("file has a parent"))?;
        write_new(&file, &contents)?;
    }
    sdk_bridge(&destination, &os)?;
    let layout = if typed {
        "Rust SDK"
    } else {
        "legacy Rust layout"
    };
    ui::line(
        "Created",
        format!("{name} at {} ({layout}, {template})", destination.display()),
    );
    ui::line(
        "Next",
        format!(
            "cd '{}'",
            destination.display().to_string().replace('\'', "'\\''")
        ),
    );
    ui::line("Next", "appliance doctor --build");
    ui::line("Next", "appliance build");
    Ok(())
}

fn project_guidance(typed: bool) -> String {
    let layout = if typed {
        r#"- Edit `system.rs` to declare networking, storage, files, commands and services
  with the Rust SDK. This host build spec runs during planning and installation.
  Keep it deterministic and send diagnostics to stderr so stdout carries the plan.
- Use `appliance add command NAME` or `appliance add service NAME` to create
  `commands/NAME.rs` or `services/NAME.rs`. With `--layout module`, the entry point
  is `NAME/main.rs` inside the corresponding directory. Add the printed
  `[[bin]]` target to `Cargo.toml` and register it with `CommandSpec::rust_binary`
  in `system.rs`. For a supervised startup service, also register a `ServiceSpec`.
- Create `assets/` as needed and declare any files to install in the spec."#
    } else {
        r#"- Edit `src/bin/build-spec.rs` to describe the guest filesystem and runtime.
  The host runs the binary named by `builder` in `appliance.toml`.
- Add guest Cargo binaries under `src/bin/` or declare explicit targets in
  `Cargo.toml`. List the guest targets in the comma-separated `binaries` setting
  and register commands and services in the build spec. This layout includes
  `appliance-hello` and `assets/banner.txt` as examples."#
    };
    include_str!("project-agents.md").replace("{{layout}}", layout)
}

pub fn add(project: &Project, args: &[String]) -> Result<()> {
    let (kind, name, module) = match args {
        [kind, name] => (kind, name, false),
        [kind, name, option, layout] if option == "--layout" => match layout.as_str() {
            "file" => (kind, name, false),
            "module" => (kind, name, true),
            _ => return Err("component layout must be file or module".into()),
        },
        _ => return Err(ADD_USAGE.into()),
    };
    let folder = match kind.as_str() {
        "command" => "commands",
        "service" => "services",
        _ => return Err(ADD_USAGE.into()),
    };
    if !project.typed_spec() {
        return Err("component scaffolding requires a project with sdk = \"rust\"".into());
    }
    if !valid_name(name) || name == project.builder()? {
        return Err("invalid or reserved component name".into());
    }

    fs::create_dir_all(project.output())?;
    let _lock = Lock::acquire(&project.output().join("scaffold.lock"))?;
    for folder in ["commands", "services"] {
        let directory = project.root.join(folder);
        for path in [directory.join(name), directory.join(format!("{name}.rs"))] {
            match path.symlink_metadata() {
                Ok(_) => {
                    return Err(format!("component path {} already exists", path.display()).into());
                }
                Err(err) if err.kind() == io::ErrorKind::NotFound => {}
                Err(err) => return Err(err.into()),
            }
        }
    }
    let parent = project.root.join(folder);
    match fs::create_dir(&parent) {
        Ok(()) => {}
        Err(error)
            if error.kind() == io::ErrorKind::AlreadyExists
                && parent.symlink_metadata()?.is_dir() => {}
        Err(error) => return Err(error.into()),
    }

    let contents = if kind == "service" {
        format!(
            "    println!(\"{name} started\");\n    loop {{\n        std::thread::sleep(std::time::Duration::from_secs(60));\n    }}\n"
        )
    } else {
        format!("    println!(\"Hello from {name}!\");\n")
    };
    let relative = if module {
        let directory = parent.join(name);
        fs::create_dir(&directory)?;
        let implementation = directory.join("implementation.rs");
        let result = write_new(&implementation, &format!("pub fn run() {{\n{contents}}}\n"));
        if let Err(error) = result {
            let _ = fs::remove_dir(&directory);
            return Err(error.into());
        }
        if let Err(error) = write_new(
            &directory.join("main.rs"),
            "mod implementation;\n\nfn main() {\n    implementation::run();\n}\n",
        ) {
            let _ = fs::remove_file(implementation);
            let _ = fs::remove_dir(directory);
            return Err(error.into());
        }
        format!("{folder}/{name}/main.rs")
    } else {
        write_new(
            &parent.join(format!("{name}.rs")),
            &format!("fn main() {{\n{contents}}}\n"),
        )?;
        format!("{folder}/{name}.rs")
    };
    ui::line("Created", &relative);
    println!(
        "\nAdd this binary target to Cargo.toml.\n\n[[bin]]\nname = \"{name}\"\npath = \"{relative}\""
    );
    println!(
        "\nAdd the registration to your ApplianceSpec.\n\n    .command(CommandSpec::rust_binary(\"{name}\", \"{name}\"))"
    );
    if kind == "service" {
        println!("    .service(ServiceSpec::restart(\"{name}\", \"/usr/bin/{name}\"))");
    }
    Ok(())
}

fn write_new(path: &Path, contents: &str) -> io::Result<()> {
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?;
    if let Err(error) = file.write_all(contents.as_bytes()) {
        let _ = fs::remove_file(path);
        return Err(error);
    }
    Ok(())
}
