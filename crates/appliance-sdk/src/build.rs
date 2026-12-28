//! Entry point for a Rust system spec that the Appliance CLI builds and installs.

use crate::ApplianceSpec;
use std::{
    collections::BTreeSet,
    env,
    io::{self, Write},
    path::Path,
};

const PLAN_HEADER: &str = "appliance-build-plan-v1";

fn build_plan(spec: &ApplianceSpec) -> io::Result<String> {
    spec.validate()
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, error))?;
    let targets = spec
        .commands()
        .iter()
        .filter_map(|command| command.rust_target.as_deref())
        .collect::<BTreeSet<_>>();
    let mut plan = format!("{PLAN_HEADER}\n");
    for target in targets {
        plan.push_str(target);
        plan.push('\n');
    }
    Ok(plan)
}

/// Supplies the CLI with declared Cargo targets and applies the same spec to the
/// assembled guest filesystem. Call this from the host system spec's `main`.
/// Resolve relative assets from the package with [ApplianceSpec::source_root].
pub fn run(spec: ApplianceSpec) -> io::Result<()> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    if let [arg] = args.as_slice() {
        let plan = build_plan(&spec)?;
        if arg == "--build-plan-v1" {
            return io::stdout().lock().write_all(plan.as_bytes());
        }
        if env::var_os("APPLIANCE_TYPED_BUILD_PLAN").as_deref() != Some(plan.as_ref()) {
            return Err(io::Error::other(
                "Rust binary declarations changed between planning and installation; use a deterministic system spec",
            ));
        }
        return spec.write_rootfs(Path::new(arg));
    }
    Err(io::Error::new(
        io::ErrorKind::InvalidInput,
        "run the system spec through appliance build",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::CommandSpec;

    #[test]
    fn plan_uses_unique_cargo_targets_and_skips_prebuilt_commands() {
        let spec = ApplianceSpec::new("example")
            .command(CommandSpec::rust_binary("z", "z"))
            .command(CommandSpec::new("prebuilt", "artifacts/tool"))
            .command(CommandSpec::rust_binary("alias", "z"))
            .command(CommandSpec::rust_binary("a", "a"));
        assert_eq!(
            build_plan(&spec).unwrap(),
            "appliance-build-plan-v1\na\nz\n"
        );
        assert!(
            build_plan(&spec.command(CommandSpec::rust_binary("bad", "../x")))
                .unwrap_err()
                .to_string()
                .contains("Cargo binary target")
        );
    }
}
