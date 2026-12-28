use super::{Lock, Project, Result, run};
use std::{fs, os::unix::fs::DirBuilderExt, path::Path, process::Command};

const USAGE: &str = "appliance export FILE.iso|FILE.ova";
pub(super) fn export(args: &[String]) -> Result<()> {
    let [file] = args else {
        return Err(USAGE.into());
    };
    let dest = Path::new(file);
    let ova = match dest.extension().and_then(|s| s.to_str()) {
        Some("iso") => false,
        Some("ova") => true,
        _ => return Err(USAGE.into()),
    };
    if dest.try_exists()? {
        return Err(format!("refusing to overwrite {file}").into());
    }
    let p = Project::load()?;
    let out = p.output();
    let image = out.join("image.iso");
    if !image.is_file() {
        return Err("run appliance build first".into());
    }
    let _lock = Lock::acquire(&out.join("build.lock"))?;
    if fs::read(out.join("build-manifest.toml"))? != fs::read(p.root.join("appliance.toml"))? {
        return Err("manifest changed; run appliance build first".into());
    }
    if ova {
        super::host::ova()?;
    }
    super::ui::section("Export");
    write(&p, dest, ova)?;
    super::ui::line(
        if ova { "OVA" } else { "ISO" },
        dest.canonicalize()?.display(),
    );
    Ok(())
}
// Both callers hold the project build lock for the complete snapshot.
pub fn write(p: &Project, dest: &Path, ova: bool) -> Result<()> {
    let image = p.output().join("image.iso");
    let id = fs::read_to_string("/proc/sys/kernel/random/uuid")?;
    let name = format!("export-{}", id.trim());
    let dir = dest.parent().unwrap().join(format!(".{name}"));
    fs::DirBuilder::new().mode(0o700).create(&dir)?;
    let result = (|| -> Result<()> {
        let work = dir.canonicalize()?;
        let iso = work.join("image.iso");
        fs::copy(image, &iso)?;
        let artifact = if ova {
            make_ova(p, &work, &name)?;
            work.join("image.ova")
        } else {
            iso
        };
        // Same filesystem, atomic no-clobber even if another writer wins the race.
        fs::hard_link(artifact, dest)?;
        Ok(())
    })();
    if dir.join("machines").join(&name).exists() {
        eprintln!("Temporary VM cleanup incomplete. Inspect {}", dir.display());
    } else if let Err(e) = fs::remove_dir_all(&dir) {
        eprintln!("Could not clean {}: {e}", dir.display());
    }
    result
}

fn make_ova(p: &Project, work: &Path, name: &str) -> Result<()> {
    let scripts = p.backend()?.join("scripts/vm");
    let base = work.join("machines");
    let mut create = Command::new(scripts.join("create-virtualbox-vm.sh"));
    create.stdout(std::process::Stdio::null());
    create
        .env("APPLIANCE_VM_BASE", &base)
        .env("APPLIANCE_VM_ISO", work.join("image.iso"))
        .env("APPLIANCE_VM_DATA", work.join("data.vdi"))
        .env("APPLIANCE_VM_EXTERNAL_IMAGE", "1")
        .env("APPLIANCE_VM_NICS", p.adapters()?.to_string())
        .env("APPLIANCE_VM_MEMORY", p.get("memory")?)
        .env("APPLIANCE_VM_CPUS", p.get("cpus")?)
        .args(["--name", name, "--no-start"]);
    let result = run(&mut create).and_then(|_| {
        run(Command::new("VBoxManage").current_dir(work).args([
            "export",
            name,
            "--output=image.ova",
            "--options=iso,manifest,nomacs",
            "--vsys",
            "0",
            "--vmname",
            p.get("name")?,
        ]))
    });
    // Backend removal verifies the VM belongs to this private base before unregistering.
    if base.join(name).join(format!("{name}.vbox")).is_file() {
        run(Command::new(scripts.join("remove-virtualbox-vm.sh"))
            .stdout(std::process::Stdio::null())
            .env("APPLIANCE_VM_BASE", &base)
            .arg(name))?;
    }
    result
}
