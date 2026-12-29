use appliance_init::signed_update::{
    MAX_MANIFEST_BYTES, Manifest, ReleaseSpec, TrustPolicy, bounded_read,
};
use std::error::Error;
use std::ffi::OsString;
use std::fs::File;
use std::io::{self, Write};
use std::path::Path;

#[path = "appliance_update/offline_migration.rs"]
mod offline_migration;

const HELP: &str = "Usage:
  appliance-update manifest SPEC.json SYSTEM.img > MANIFEST.json
  appliance-update verify POLICY.json MANIFEST.json SIGNATURE SYSTEM.img
  appliance-update offline-migration --help

Sign the exact manifest bytes offline using Ed25519. SIGNATURE contains the raw 64-byte signature.";

fn main() -> std::process::ExitCode {
    if let Err(error) = run(std::env::args_os().skip(1).collect()) {
        eprintln!("appliance-update: {error}");
        return std::process::ExitCode::FAILURE;
    }
    std::process::ExitCode::SUCCESS
}

fn run(args: Vec<OsString>) -> Result<(), Box<dyn Error>> {
    match args.as_slice() {
        [help] if help == "--help" || help == "-h" => println!("{HELP}"),
        [command, help] if command == "offline-migration" && help == "--help" => {
            println!("{}", offline_migration::HELP);
        }
        [command, config, actions @ ..] if command == "offline-migration" => {
            offline_migration::run(Path::new(config), actions)?;
        }
        [command, spec, image] if command == "manifest" => {
            let spec: ReleaseSpec =
                serde_json::from_slice(&bounded_read(File::open(spec)?, MAX_MANIFEST_BYTES)?)?;
            let manifest = Manifest::describe(spec, File::open(image)?)?;
            io::stdout().lock().write_all(&manifest)?;
        }
        [command, policy, manifest, signature, image] if command == "verify" => {
            let policy: TrustPolicy =
                serde_json::from_slice(&bounded_read(File::open(policy)?, MAX_MANIFEST_BYTES)?)?;
            let manifest = bounded_read(File::open(manifest)?, MAX_MANIFEST_BYTES)?;
            let signature = bounded_read(File::open(signature)?, 64)?;
            Manifest::verify(&manifest, &signature, &policy)?.verify_image(File::open(image)?)?;
            println!("Verified system image");
        }
        _ => return Err(HELP.into()),
    }
    Ok(())
}
