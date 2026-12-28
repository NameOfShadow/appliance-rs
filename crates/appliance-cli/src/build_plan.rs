use super::Result;
use std::{
    io::{self, Write},
    path::Path,
    process::Command,
};

const HEADER: &str = "appliance-build-plan-v1";

pub struct BuildPlan {
    wire: String,
}

impl BuildPlan {
    pub fn discover(builder: &Path, project: &Path) -> Result<Self> {
        let output = Command::new(builder)
            .current_dir(project)
            .arg("--build-plan-v1")
            .env_remove("APPLIANCE_TYPED_BUILD_PLAN")
            .output()?;
        if !output.status.success() {
            return Err(format!(
                "Rust system spec failed ({}): {}",
                output.status,
                String::from_utf8_lossy(&output.stderr).trim()
            )
            .into());
        }
        io::stderr().lock().write_all(&output.stderr)?;
        Self::parse(String::from_utf8(output.stdout)?)
    }

    fn parse(wire: String) -> Result<Self> {
        let mut lines = wire.lines();
        if lines.next() != Some(HEADER) || !wire.ends_with('\n') {
            return Err("expected a v1 build plan from the Rust system spec".into());
        }
        let mut previous = "";
        for name in lines {
            if name.len() > 64
                || !name
                    .as_bytes()
                    .first()
                    .is_some_and(u8::is_ascii_alphanumeric)
                || !name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
                || previous >= name
            {
                return Err(format!(
                    "invalid or repeated Cargo binary target in build plan: {name:?}"
                )
                .into());
            }
            previous = name;
        }
        Ok(Self { wire })
    }

    pub fn targets(&self) -> impl Iterator<Item = &str> {
        self.wire.lines().skip(1)
    }

    pub fn wire(&self) -> &str {
        &self.wire
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_noncanonical_or_ambiguous_target_lists() {
        for suffix in [
            "example",
            "\n",
            "../example\n",
            "--example\n",
            "b\na\n",
            "a\na\n",
        ] {
            assert!(
                BuildPlan::parse(format!("{HEADER}\n{suffix}")).is_err(),
                "{suffix:?}"
            );
        }
        let plan = BuildPlan::parse(format!("{HEADER}\na\nexample_tool\n")).unwrap();
        assert_eq!(plan.targets().collect::<Vec<_>>(), ["a", "example_tool"]);
    }
}
