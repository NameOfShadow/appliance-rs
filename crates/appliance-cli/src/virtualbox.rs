use super::{Project, Result, ensure_owned_vm, run, ui, vm_configure, vm_state};
use std::{
    fs::{self, DirBuilder, OpenOptions},
    io::{self, Write},
    os::unix::fs::{DirBuilderExt, MetadataExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

pub const ACCESS_DIRECTORY: &str = "virtualbox-access";

fn folder(project: &Project) -> PathBuf {
    project.output().join(ACCESS_DIRECTORY)
}

fn private(path: &Path) -> Result<()> {
    let metadata = path.symlink_metadata()?;
    if !metadata.is_dir()
        || metadata.uid() != unsafe { libc::geteuid() }
        || metadata.mode() & 0o777 != 0o700
    {
        return Err(
            "VirtualBox access requires a private directory owned by the current user".into(),
        );
    }
    Ok(())
}

fn attach(name: &str, medium: &Path) -> Result<()> {
    run(Command::new("VBoxManage")
        .args([
            "storageattach",
            name,
            "--storagectl",
            "SATA",
            "--port",
            "1",
            "--device",
            "0",
            "--type",
            "dvddrive",
            "--medium",
        ])
        .arg(medium))
}

pub fn reset(project: &Project) -> Result<()> {
    let directory = folder(project);
    match directory.symlink_metadata() {
        Ok(_) => private(&directory)?,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.into()),
    }
    let name = project.get("name")?;
    let iso = directory.join("boot.iso");
    // Detach the access-only boot image before retiring any socket or file.
    attach(name, &project.output().join("image.iso"))?;
    run(Command::new("VBoxManage").args(["modifyvm", name, "--uart1", "off", "--uart2", "off"]))?;
    if iso.is_file()
        && Command::new("VBoxManage")
            .args(["showmediuminfo", "dvd"])
            .arg(&iso)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()?
            .success()
    {
        run(Command::new("VBoxManage")
            .args(["closemedium", "dvd"])
            .arg(&iso))?;
    }
    for file in ["boot.iso", "grub.cfg", "serial.sock", "console.sock"] {
        match fs::remove_file(directory.join(file)) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
    }
    fs::remove_dir(directory)?;
    Ok(())
}

pub fn start(
    project: &Project,
    recreate: bool,
    headless: bool,
    development: bool,
    enroll: Option<&str>,
) -> Result<()> {
    let directory = folder(project);
    if !headless && !development && enroll.is_none() && directory.symlink_metadata().is_err() {
        return vm_configure(project, "create", recreate, false);
    }
    if (development || enroll.is_some()) && !super::has_tool("xorriso") {
        return Err("VirtualBox access boot options require xorriso on PATH".into());
    }
    let name = project.get("name")?;
    let image = project.output().join("image.iso");
    if !image.is_file() {
        return Err("run appliance build first".into());
    }
    let _lock = super::Lock::acquire(&project.output().join("virtualbox-start.lock"))?;
    let registered = Command::new("VBoxManage")
        .args(["showvminfo", name])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()?
        .success();
    if registered {
        ensure_owned_vm(project)?;
    }
    if !registered || recreate {
        vm_configure(project, "create", recreate, true)?;
    } else if !matches!(vm_state(project)?.as_str(), "poweroff" | "aborted") {
        return Err("power off this VirtualBox VM before changing its boot options".into());
    }
    reset(project)?;
    if development || enroll.is_some() {
        if (headless && directory.join("console.sock").as_os_str().len() >= 108)
            || (development && directory.join("serial.sock").as_os_str().len() >= 108)
        {
            return Err(
                "VirtualBox serial socket path is too long; use a shorter project path".into(),
            );
        }
        DirBuilder::new().mode(0o700).create(&directory)?;
        let configure = configure(
            directory.as_path(),
            name,
            &image,
            headless,
            development,
            enroll,
        );
        if configure.is_err() {
            if let Err(error) = reset(project) {
                eprintln!("Cannot remove failed VirtualBox access settings: {error}");
            }
            return configure;
        }
    }
    let frontend = if headless { "headless" } else { "gui" };
    let started = run(Command::new("VBoxManage").args(["startvm", name, "--type", frontend]));
    if started.is_err() {
        if vm_state(project).is_ok_and(|state| matches!(state.as_str(), "poweroff" | "aborted"))
            && let Err(error) = reset(project)
        {
            eprintln!("Cannot remove failed VirtualBox access settings: {error}");
        }
        return started;
    }
    if headless && (development || enroll.is_some()) {
        ui::line("Console", directory.join("console.sock").display());
    }
    Ok(())
}

fn configure(
    directory: &Path,
    name: &str,
    image: &Path,
    headless: bool,
    development: bool,
    enroll: Option<&str>,
) -> Result<()> {
    let console = if headless { "ttyS0,115200" } else { "tty0" };
    let mut args = format!("console={console} tsc=nowatchdog rdinit=/init loglevel=5");
    if development {
        args.push_str(" appliance.dev_exec=1");
    }
    if let Some(account) = enroll {
        args.push_str(" appliance.enroll=");
        args.push_str(account);
    }
    let grub = directory.join("grub.cfg");
    let mut configuration = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&grub)?;
    writeln!(
        configuration,
        "set timeout=0\nmenuentry 'Appliance OS' {{\n linux /boot/vmlinuz {args}\n initrd /boot/initramfs.cpio.gz\n}}"
    )?;
    drop(configuration);
    let iso = directory.join("boot.iso");
    run(Command::new("xorriso")
        .arg("-indev")
        .arg(image)
        .arg("-outdev")
        .arg(&iso)
        .args(["-boot_image", "any", "replay", "-map"])
        .arg(grub)
        .arg("/boot/grub/grub.cfg"))?;
    attach(name, &iso)?;
    if headless {
        run(Command::new("VBoxManage")
            .args([
                "modifyvm",
                name,
                "--uart1",
                "0x3f8",
                "4",
                "--uart-mode1",
                "server",
            ])
            .arg(directory.join("console.sock")))?;
    }
    if development {
        run(Command::new("VBoxManage")
            .args([
                "modifyvm",
                name,
                "--uart2",
                "0x2f8",
                "3",
                "--uart-mode2",
                "server",
            ])
            .arg(directory.join("serial.sock")))?;
    }
    Ok(())
}
