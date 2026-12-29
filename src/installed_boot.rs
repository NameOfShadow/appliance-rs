//! ABI 1 boots a signed userspace archive under the installation's trusted kernel.

use crate::boot_slots::{Slot, SlotStore, Trial};
use crate::signed_update::{TrustPolicy, UpdateError};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{self, Read};
use std::os::unix::fs::FileExt;

pub const ABI: u32 = 1;
pub const HEADER_SIZE: usize = 12;
const MAGIC: &[u8; 8] = b"APPLSYS1";

pub fn header(input: &mut impl Read, schema: u32) -> Result<[u8; HEADER_SIZE], UpdateError> {
    let mut header = [0; HEADER_SIZE];
    input.read_exact(&mut header)?;
    if &header[..8] != MAGIC {
        return Err(UpdateError::Invalid(
            "expected an installed boot ABI 1 payload",
        ));
    }
    if header[8..] != schema.to_be_bytes() {
        return Err(UpdateError::MigrationRequired);
    }
    Ok(header)
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Installation {
    pub policy: TrustPolicy,
    pub system_device: String,
    pub data_device: String,
    pub data_schema: u32,
    pub required_services: Vec<String>,
}

impl Installation {
    pub fn validate(&self) -> Result<(), UpdateError> {
        self.policy.validate()?;
        let device_name = |path: &str| {
            path.strip_prefix("/dev/").is_some_and(|name| {
                !name.is_empty()
                    && name.len() <= 32
                    && name.bytes().all(|c| c.is_ascii_alphanumeric())
            })
        };
        if self.policy.boot_abi != ABI
            || self.policy.max_image_bytes > 1024 * 1024 * 1024
            || !device_name(&self.system_device)
            || !device_name(&self.data_device)
            || self.system_device == self.data_device
            || self.required_services.is_empty()
            || self.required_services.len() > 32
            || self
                .required_services
                .iter()
                .any(|name| !appliance_sdk::observe::valid_service(name))
        {
            return Err(UpdateError::Invalid("invalid installed boot configuration"));
        }
        Ok(())
    }
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Handoff {
    pub installation: Installation,
    pub slot: Slot,
    pub trial: Option<Trial>,
    pub watchdog: Option<i32>,
}

impl Handoff {
    pub fn validate(&self, store: &SlotStore) -> Result<(), UpdateError> {
        self.installation.validate()?;
        if self.watchdog.is_some() != self.trial.is_some() {
            return Err(UpdateError::Slot("trial requires a watchdog"));
        }
        store.validate_running(
            self.slot,
            self.trial.as_ref(),
            self.installation.data_schema,
        )
    }
}

/// A missing or malformed marker requires operator recovery.
pub fn guard_marker(mut input: impl Read, schema: u32) -> Result<(), UpdateError> {
    let expected = format!("{schema}\n");
    let mut actual = Vec::new();
    (&mut input).take(16).read_to_end(&mut actual)?;
    if actual != expected.as_bytes() {
        return Err(UpdateError::MigrationRequired);
    }
    Ok(())
}

/// Identify the ext4 volume independently of the provisioning marker.
pub fn ext4_volume_id(image: &File) -> Result<[u8; 32], UpdateError> {
    let mut superblock = [0; 120];
    image.read_exact_at(&mut superblock, 1024)?;
    if superblock[56..58] != [0x53, 0xef] || superblock[104..120] == [0; 16] {
        return Err(UpdateError::Invalid(
            "expected an ext4 volume with a provisioned UUID",
        ));
    }
    Ok(Sha256::digest(&superblock[104..120]).into())
}

pub fn guard_legacy_migrations(input: impl Read) -> Result<(), UpdateError> {
    let mut text = String::new();
    input.take(65537).read_to_string(&mut text)?;
    if text.len() > 65536
        || !text.lines().all(|line| {
            let line = line.trim();
            line.is_empty() || line.starts_with('#')
        })
    {
        return Err(UpdateError::MigrationRequired);
    }
    Ok(())
}

pub fn set_cloexec(fd: std::os::fd::RawFd, enabled: bool) -> io::Result<()> {
    // SAFETY: fcntl only inspects or updates descriptor flags.
    if unsafe {
        libc::fcntl(
            fd,
            libc::F_SETFD,
            if enabled { libc::FD_CLOEXEC } else { 0 },
        )
    } == -1
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_wrong_payload_abi_and_schema() {
        assert!(header(&mut &b"APPLSYS1\0\0\0\x04"[..], 4).is_ok());
        assert!(matches!(
            header(&mut &b"APPLSYS1\0\0\0\x04"[..], 5),
            Err(UpdateError::MigrationRequired)
        ));
        assert!(header(&mut &b"APPLSYS2\0\0\0\x04"[..], 4).is_err());
        assert!(header(&mut &b"APPLSYS1"[..], 4).is_err());
    }

    #[test]
    fn schema_guard_rejects_unknown_state_and_legacy_migration() {
        assert!(guard_marker(&b"4\n"[..], 4).is_ok());
        assert!(guard_marker(&b"4\nextra"[..], 4).is_err());
        assert!(guard_marker(&b""[..], 4).is_err());
        assert!(guard_legacy_migrations(&b" # comment\n\n"[..]).is_ok());
        assert!(guard_legacy_migrations(&b"migrate app\n"[..]).is_err());
    }
}
