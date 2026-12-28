//! Reuse the last bootable ISO only after rebuilding its actual inputs.
//! Project hooks can read external files, so they must always run.
use super::{Result, digest, host, run, ui};
use std::{env, fs, os::unix::fs::PermissionsExt, path::Path, process::Command};

fn inputs(tree: &Path, grub: &str) -> Result<String> {
    let mut key = String::from("iso-v1\n");
    for file in [
        "boot/grub/grub.cfg",
        "boot/initramfs.cpio.gz",
        "boot/vmlinuz",
    ] {
        key.push_str(&format!("{file}={}\n", digest(&tree.join(file))?));
    }
    let search = env::var_os("PATH").ok_or("missing PATH")?;
    for tool in [grub, "xorriso", "mcopy", "mformat", "cargo", "rustc"] {
        let path = env::split_paths(&search)
            .map(|dir| dir.join(tool))
            .find(|p| {
                p.metadata()
                    .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
            })
            .ok_or_else(|| format!("cannot locate {tool}"))?;
        key.push_str(&format!(
            "{tool}={}:{}\n",
            path.canonicalize()?.display(),
            digest(&path)?
        ));
        if matches!(tool, "cargo" | "rustc") {
            let version = Command::new(tool).arg("--version").output()?;
            if !version.status.success() {
                return Err(format!("cannot identify {tool}").into());
            }
            key.push_str(&String::from_utf8(version.stdout)?);
        }
    }
    Ok(key)
}

pub fn assemble(out: &Path, previous: &Path, tree: &Path, force: bool) -> Result<String> {
    let grub = host::grub().ok_or("GRUB rescue tool missing")?;
    let marker = out.join("iso-inputs");
    let image = out.join("image.iso");
    let key = inputs(tree, grub)?;
    let previous_image = previous.join("image.iso");
    if !force
        && previous_image.symlink_metadata().is_ok_and(|m| m.is_file())
        && let Ok(previous_key) = fs::read_to_string(previous.join("iso-inputs"))
        && let Some(expected) = previous_key.strip_prefix(&key)
        && super::cache::valid_hash(expected)
    {
        fs::copy(previous_image, &image)?;
        if digest(&image)? == expected && host::verify_iso(&image).is_ok() {
            fs::write(&marker, previous_key.as_bytes())?;
            ui::line(
                "Cache",
                "Reused verified ISO (unchanged boot files and tools)",
            );
            return Ok(expected.to_owned());
        }
        fs::remove_file(&image)?;
    }
    let pending = out.join("image.pending.iso");
    if pending.symlink_metadata().is_ok() {
        return Err(format!(
            "inspect and move stale {} before rebuilding",
            pending.display()
        )
        .into());
    }
    let result = (|| -> Result<String> {
        run(Command::new(grub)
            .env("SOURCE_DATE_EPOCH", "315532800")
            .arg("-o")
            .arg(&pending)
            .arg(tree))?;
        host::verify_iso(&pending)?;
        let hash = digest(&pending)?;
        fs::rename(&pending, &image)?;
        fs::write(marker, format!("{key}{hash}"))?;
        Ok(hash)
    })();
    if result.is_err() {
        let _ = fs::remove_file(pending);
    }
    result
}
