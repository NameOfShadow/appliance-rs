use crate::{Project, Result, digest, ui};
use serde::Deserialize;
use std::{
    collections::BTreeSet,
    fs, io,
    os::unix::{fs::DirBuilderExt, process::CommandExt},
    path::{Component, Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

#[derive(Debug, Default)]
pub struct Steps {
    pub pre_build: Vec<Step>,
    pub post_build: Vec<Step>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Step {
    id: String,
    command: Vec<String>,
    timeout: u64,
    cwd: Option<PathBuf>,
    #[serde(default)]
    after: Vec<String>,
}

impl Steps {
    pub fn validate(&self) -> Result<()> {
        for (phase, steps) in [
            ("pre_build", &self.pre_build),
            ("post_build", &self.post_build),
        ] {
            let mut seen = BTreeSet::new();
            for step in steps {
                let label = format!("{phase}.{}", step.id);
                if !crate::valid_name(&step.id) || seen.contains(step.id.as_str()) {
                    return Err(format!("{label}: invalid or repeated step id").into());
                }
                let mut dependencies = BTreeSet::new();
                for dependency in &step.after {
                    if !seen.contains(dependency.as_str()) || !dependencies.insert(dependency) {
                        return Err(format!("{label}: after must list distinct earlier steps in this phase ({dependency:?})").into());
                    }
                }
                seen.insert(step.id.as_str());
                validate_timeout(step.timeout, &label)?;
                if step.command.first().is_none_or(String::is_empty)
                    || step.command.iter().any(|arg| arg.contains('\0'))
                {
                    return Err(format!(
                        "{label}: command must contain a program and valid arguments"
                    )
                    .into());
                }
                if let Some(cwd) = &step.cwd {
                    relative(cwd, &label)?;
                }
            }
        }
        Ok(())
    }
}

pub fn relative(path: &Path, label: &str) -> Result<()> {
    if path.as_os_str().is_empty()
        || path.as_os_str().as_encoded_bytes().contains(&0)
        || path
            .components()
            .any(|part| !matches!(part, Component::Normal(_) | Component::CurDir))
    {
        return Err(format!("{label}: expected a relative path within its scope").into());
    }
    Ok(())
}

pub fn scoped(root: &Path, path: &Path, label: &str) -> Result<PathBuf> {
    relative(path, label)?;
    let resolved = root
        .join(path)
        .canonicalize()
        .map_err(|error| format!("{label}: {}: {error}", root.join(path).display()))?;
    if !resolved.starts_with(root) {
        return Err(format!("{label}: path escapes {}", root.display()).into());
    }
    Ok(resolved)
}

pub fn validate_timeout(seconds: u64, label: &str) -> Result<()> {
    if !(1..=3600).contains(&seconds) {
        return Err(format!("{label}: timeout must be between 1 and 3600 seconds").into());
    }
    Ok(())
}

pub fn command(program: impl AsRef<std::ffi::OsStr>, cwd: &Path) -> Command {
    let mut command = Command::new(program);
    command.env_clear().current_dir(cwd).stdin(Stdio::null());
    if let Some(path) = std::env::var_os("PATH") {
        command.env("PATH", path);
    }
    command.env("LC_ALL", "C");
    command
}

pub fn run(command: &mut Command, seconds: u64, label: &str) -> Result<()> {
    let deadline = Instant::now() + Duration::from_secs(seconds);
    let mut child = command
        .process_group(0)
        .spawn()
        .map_err(|error| format!("{label}: cannot start command: {error}"))?;
    let group = -(child.id() as i32);
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Ok(status),
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(20)),
            Ok(None) => break Err(format!("{label}: timed out after {seconds}s")),
            Err(error) => break Err(format!("{label}: cannot wait for command: {error}")),
        }
    };
    // Finish surviving children on either success or failure. A hook is a
    // synchronous build step, so background processes may not outlive it.
    unsafe { libc::kill(group, libc::SIGKILL) };
    child.wait()?;
    let status = status?;
    if !status.success() {
        return Err(format!("{label}: command failed ({status})").into());
    }
    Ok(())
}

pub struct Stage(PathBuf);

impl Stage {
    pub fn new(out: &Path) -> Result<Self> {
        let id = fs::read_to_string("/proc/sys/kernel/random/uuid")?;
        let path = out.join(format!(".build-{}", id.trim()));
        fs::DirBuilder::new().mode(0o700).create(&path)?;
        Ok(Self(path))
    }

    pub fn path(&self) -> &Path {
        &self.0
    }

    pub fn hooks(&self, project: &Project, post: bool) -> Result<()> {
        let (phase, steps, scope) = if post {
            (
                "post_build",
                &project.manifest.steps.post_build,
                self.path(),
            )
        } else {
            (
                "pre_build",
                &project.manifest.steps.pre_build,
                project.root.as_path(),
            )
        };
        let reports = self.path().join("post-build");
        if post {
            fs::create_dir(&reports)?;
        }
        for step in steps {
            let label = format!("{phase}.{}", step.id);
            let cwd = match &step.cwd {
                Some(path) => scoped(scope, path, &label)?,
                None => scope.to_owned(),
            };
            let (program, args) = step.command.split_first().expect("validated manifest");
            // Resolve relative executable paths against the declared working
            // directory, without relying on Command's platform-dependent lookup.
            let program = Path::new(program);
            let executable = if program.is_relative() && program.components().count() > 1 {
                cwd.join(program)
            } else {
                program.to_owned()
            };
            ui::line(phase, &step.id);
            let mut command = command(executable, &cwd);
            command
                .args(args)
                .env("APPLIANCE_PROJECT_DIR", &project.root)
                .env("APPLIANCE_BUILD_DIR", self.path());
            if post {
                command
                    .env("APPLIANCE_IMAGE_ISO", self.path().join("image.iso"))
                    .env("APPLIANCE_POST_OUTPUT_DIR", &reports);
            }
            run(&mut command, step.timeout, &label)?;
        }
        Ok(())
    }

    pub fn verify(&self, file: &str, hash: &str) -> Result<()> {
        let path = self.path().join(file);
        if !path
            .symlink_metadata()
            .is_ok_and(|metadata| metadata.is_file())
            || digest(&path)? != hash
        {
            return Err(format!("post_build changed or removed {file}").into());
        }
        Ok(())
    }

    pub fn publish(&self, out: &Path, ova: bool, guest: bool) -> Result<()> {
        // The artifacts have been verified and live on the same filesystem.
        // Each rename exposes a complete file. Move the ISO last so an aborted
        // build cannot displace the previously bootable image with partial bytes.
        validate_reports(&self.path().join("post-build"))?;
        for directory in ["rootfs", "iso-root", "post-build"] {
            let target = out.join(directory);
            if target.symlink_metadata().is_ok() {
                fs::rename(&target, self.path().join(format!("old-{directory}")))?;
            }
            fs::rename(self.path().join(directory), &target)?;
        }
        for file in [
            "initramfs.cpio.gz",
            "iso-inputs",
            "build-info.txt",
            "build-manifest.toml",
            "image.sha256",
        ] {
            fs::rename(self.path().join(file), out.join(file))?;
        }
        let declarations = out.join("guest-lifecycle.toml");
        if guest {
            fs::rename(self.path().join("guest-lifecycle.toml"), declarations)?;
        } else if let Err(error) = fs::remove_file(declarations)
            && error.kind() != io::ErrorKind::NotFound
        {
            return Err(error.into());
        }
        if ova {
            fs::hard_link(self.path().join("image.ova"), out.join("image.ova"))?;
        }
        fs::rename(self.path().join("image.iso"), out.join("image.iso"))?;
        Ok(())
    }
}

fn validate_reports(path: &Path) -> Result<()> {
    if !path.symlink_metadata()?.is_dir() {
        return Err("post-build output must be a real directory".into());
    }
    for entry in fs::read_dir(path)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        if kind.is_dir() {
            validate_reports(&entry.path())?;
        } else if !kind.is_file() {
            return Err(format!("invalid post-build output: {}", entry.path().display()).into());
        }
    }
    Ok(())
}

impl Drop for Stage {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(self.path());
    }
}
