//! Cargo can reuse a moved builder that embeds the previous CARGO_MANIFEST_DIR.
use super::{Result, run};
use std::{fs, path::Path, process::Command};

pub fn prepare(root: &Path) -> Result<()> {
    let target = root.join("target");
    let marker = target.join(".appliance-project-root");
    let canonical = root.canonicalize()?;
    let identity = canonical.as_os_str().as_encoded_bytes();
    if fs::read(&marker).ok().as_deref() == Some(identity) {
        return Ok(());
    }
    if target.symlink_metadata().is_ok() {
        if target.symlink_metadata()?.file_type().is_symlink() {
            return Err("cannot refresh relocated Cargo outputs through a target symlink".into());
        }
        println!("Refreshing Cargo outputs for this project location...");
        run(Command::new("cargo")
            .current_dir(root)
            .args(["clean", "--manifest-path"])
            .arg(root.join("Cargo.toml"))
            .arg("--target-dir")
            .arg(&target))?;
    }
    fs::create_dir_all(&target)?;
    fs::write(marker, identity)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        path::PathBuf,
        sync::atomic::{AtomicU64, Ordering},
    };

    static NEXT: AtomicU64 = AtomicU64::new(0);
    struct Folder(PathBuf);
    impl Folder {
        fn new() -> Self {
            let root = std::env::temp_dir().join(format!(
                "appliance-target-test-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&root).unwrap();
            Self(root)
        }
    }
    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn moved_builder_recompiles_with_the_new_project_path() {
        let temporary = Folder::new();
        let root = temporary.0.join("original");
        fs::create_dir_all(root.join("src")).unwrap();
        fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"builder\"\nversion = \"0.1.0\"\nedition = \"2024\"\n[workspace]\n",
        )
        .unwrap();
        fs::write(
            root.join("src/main.rs"),
            "fn main() { println!(\"{}\", env!(\"CARGO_MANIFEST_DIR\")); }\n",
        )
        .unwrap();
        let build = |path: &Path| {
            assert!(
                Command::new("cargo")
                    .current_dir(path)
                    .args(["build", "--release", "--offline", "--target-dir"])
                    .arg(path.join("target"))
                    .status()
                    .unwrap()
                    .success()
            );
            let output = Command::new(path.join("target/release/builder"))
                .output()
                .unwrap();
            assert!(output.status.success());
            assert_eq!(
                String::from_utf8(output.stdout).unwrap().trim(),
                path.to_str().unwrap()
            );
        };
        prepare(&root).unwrap();
        build(&root);
        prepare(&root).unwrap();
        assert!(root.join("target/release/builder").is_file());
        let moved = temporary.0.join("moved");
        fs::rename(&root, &moved).unwrap();
        prepare(&moved).unwrap();
        assert!(!moved.join("target/release/builder").exists());
        build(&moved);
    }

    #[test]
    fn symlink_target_is_preserved_when_refresh_is_required() {
        use std::os::unix::fs::symlink;
        let temporary = Folder::new();
        let root = temporary.0.join("project");
        let shared = temporary.0.join("shared");
        fs::create_dir(&root).unwrap();
        fs::create_dir(&shared).unwrap();
        fs::write(shared.join("keep"), b"other project outputs").unwrap();
        symlink(&shared, root.join("target")).unwrap();
        assert!(prepare(&root).is_err());
        assert_eq!(
            fs::read(shared.join("keep")).unwrap(),
            b"other project outputs"
        );
    }
}
