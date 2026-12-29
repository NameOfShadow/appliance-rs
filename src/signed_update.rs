//! Versioned product release metadata and streamed verification of system images.

use ed25519_dalek::{Signature, VerifyingKey};
use semver::Version;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::{self, Read, Write};
use url::Url;

pub const MAX_MANIFEST_BYTES: u64 = 16 * 1024;
const FORMAT: &str = "appliance-system-image-v1";

#[derive(Debug, thiserror::Error)]
pub enum UpdateError {
    #[error("invalid update metadata: {0}")]
    Invalid(&'static str),
    #[error("update manifest signature did not match a trusted key")]
    Signature,
    #[error("update does not match the provisioned product, channel, architecture, or boot ABI")]
    Incompatible,
    #[error("update sequence was already accepted or its versions would downgrade the deployment")]
    Stale,
    #[error("system image has the wrong length or SHA-256 digest")]
    Payload,
    #[error("data schema change requires an authorized migration and recovery adapter")]
    MigrationRequired,
    #[error("invalid boot-slot operation: {0}")]
    Slot(&'static str),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error(transparent)]
    Io(#[from] io::Error),
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Product {
    pub id: String,
    pub channel: String,
    pub arch: Architecture,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Architecture {
    X86_64,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Release {
    pub sequence: u64,
    pub system: Version,
    pub application: Version,
}

impl Release {
    pub(crate) fn advances(&self, previous: &Self) -> bool {
        use std::cmp::Ordering::*;
        let system = self.system.cmp_precedence(&previous.system);
        let application = self.application.cmp_precedence(&previous.application);
        self.sequence > previous.sequence
            && system != Less
            && application != Less
            && (system == Greater || application == Greater)
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ReleaseSpec {
    pub product: Product,
    pub release: Release,
    pub boot_abi_min: u32,
    pub boot_abi_max: u32,
    pub data_schema: u32,
    pub payload_url: Option<String>,
    pub release_notes: String,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    format: String,
    pub spec: ReleaseSpec,
    pub size: u64,
    sha256: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct TrustPolicy {
    pub product: Product,
    pub boot_abi: u32,
    pub max_image_bytes: u64,
    /// Hex-encoded raw 32-byte Ed25519 public keys. Any configured key may sign releases.
    pub keys: Vec<String>,
}

impl TrustPolicy {
    pub(crate) fn validate(&self) -> Result<Vec<VerifyingKey>, UpdateError> {
        self.product.validate()?;
        if self.keys.is_empty()
            || self.keys.len() > 16
            || self.max_image_bytes == 0
            || self.max_image_bytes == u64::MAX
            || self.boot_abi == 0
        {
            return Err(UpdateError::Invalid("invalid trust policy limits"));
        }
        self.keys
            .iter()
            .map(|key| {
                let bytes =
                    decode_hex(key).ok_or(UpdateError::Invalid("invalid Ed25519 public key"))?;
                let key = VerifyingKey::from_bytes(&bytes)
                    .map_err(|_| UpdateError::Invalid("invalid Ed25519 public key"))?;
                if key.is_weak() {
                    return Err(UpdateError::Invalid("weak Ed25519 public key"));
                }
                Ok(key)
            })
            .collect()
    }
}

impl Product {
    pub(crate) fn validate(&self) -> Result<(), UpdateError> {
        for id in [&self.id, &self.channel] {
            if id.is_empty()
                || id.len() > 64
                || !id.as_bytes()[0].is_ascii_alphanumeric()
                || !id
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b".-_".contains(&b))
            {
                return Err(UpdateError::Invalid(
                    "invalid product or channel identifier",
                ));
            }
        }
        Ok(())
    }
}

impl Manifest {
    /// Generate the exact bytes for an offline publisher to sign with Ed25519.
    pub fn describe(spec: ReleaseSpec, image: impl Read) -> Result<Vec<u8>, UpdateError> {
        let (size, digest) = hash_copy(image, io::sink())?;
        let manifest = Self {
            format: FORMAT.into(),
            spec,
            size,
            sha256: encode_hex(&digest),
        };
        manifest.validate()?;
        let data = serde_json::to_vec_pretty(&manifest)?;
        if data.len() as u64 > MAX_MANIFEST_BYTES {
            return Err(UpdateError::Invalid("manifest is too large"));
        }
        Ok(data)
    }

    /// Check the exact signed bytes before parsing or trusting any metadata.
    pub fn verify(
        bytes: &[u8],
        signature: &[u8],
        policy: &TrustPolicy,
    ) -> Result<VerifiedManifest, UpdateError> {
        if bytes.len() as u64 > MAX_MANIFEST_BYTES {
            return Err(UpdateError::Invalid("manifest is too large"));
        }
        let signature = Signature::from_slice(signature).map_err(|_| UpdateError::Signature)?;
        if !policy
            .validate()?
            .iter()
            .any(|key| key.verify_strict(bytes, &signature).is_ok())
        {
            return Err(UpdateError::Signature);
        }
        let manifest: Self = serde_json::from_slice(bytes)?;
        let digest = manifest.validate()?;
        let spec = &manifest.spec;
        if spec.product != policy.product
            || !(spec.boot_abi_min..=spec.boot_abi_max).contains(&policy.boot_abi)
        {
            return Err(UpdateError::Incompatible);
        }
        if manifest.size > policy.max_image_bytes {
            return Err(UpdateError::Invalid("image exceeds policy limit"));
        }
        Ok(VerifiedManifest { manifest, digest })
    }

    fn validate(&self) -> Result<[u8; 32], UpdateError> {
        self.spec.product.validate()?;
        if self.format != FORMAT
            || self.size == 0
            || self.size == u64::MAX
            || self.spec.release.sequence == 0
            || self.spec.boot_abi_min == 0
            || self.spec.boot_abi_min > self.spec.boot_abi_max
            || self.spec.release_notes.len() > 4096
        {
            return Err(UpdateError::Invalid(
                "unsupported format or invalid manifest limits",
            ));
        }
        if let Some(value) = &self.spec.payload_url {
            let url = Url::parse(value).map_err(|_| UpdateError::Invalid("invalid payload URL"))?;
            if value.len() > 2048
                || url.scheme() != "https"
                || url.host().is_none()
                || !url.username().is_empty()
                || url.password().is_some()
                || url.fragment().is_some()
            {
                return Err(UpdateError::Invalid(
                    "payload URL must be HTTPS without credentials or fragments",
                ));
            }
        }
        decode_hex(&self.sha256).ok_or(UpdateError::Invalid("invalid SHA-256 digest"))
    }
}

#[derive(Debug)]
pub struct VerifiedManifest {
    manifest: Manifest,
    digest: [u8; 32],
}

impl VerifiedManifest {
    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    pub fn verify_image(&self, image: impl Read) -> Result<(), UpdateError> {
        self.copy_image(image, io::sink())
    }

    pub(crate) fn copy_image(
        &self,
        image: impl Read,
        output: impl Write,
    ) -> Result<(), UpdateError> {
        copy_verified(image, output, self.manifest.size, self.digest)
    }

    pub(crate) fn digest(&self) -> [u8; 32] {
        self.digest
    }
}

pub(crate) fn copy_verified(
    mut image: impl Read,
    output: impl Write,
    size: u64,
    digest: [u8; 32],
) -> Result<(), UpdateError> {
    let (actual_size, actual_digest) = hash_copy(image.by_ref().take(size), output)?;
    if actual_size != size || actual_digest != digest || image.read(&mut [0])? != 0 {
        return Err(UpdateError::Payload);
    }
    Ok(())
}

fn hash_copy(image: impl Read, mut output: impl Write) -> io::Result<(u64, [u8; 32])> {
    let mut image = io::BufReader::new(image);
    let mut hash = Sha256::new();
    let size = io::copy(&mut image, &mut HashWriter(&mut hash, &mut output))?;
    Ok((size, hash.finalize().into()))
}

struct HashWriter<'a, W>(&'a mut Sha256, &'a mut W);

impl<W: Write> Write for HashWriter<'_, W> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let count = self.1.write(data)?;
        self.0.update(&data[..count]);
        Ok(count)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.1.flush()
    }
}

#[doc(hidden)]
pub fn bounded_read(mut reader: impl Read, limit: u64) -> Result<Vec<u8>, UpdateError> {
    let mut data = Vec::new();
    reader.by_ref().take(limit + 1).read_to_end(&mut data)?;
    if data.len() as u64 > limit {
        return Err(UpdateError::Invalid("metadata input is too large"));
    }
    Ok(data)
}

fn encode_hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut hex = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        write!(hex, "{byte:02x}").expect("writing to a String succeeds");
    }
    hex
}

fn decode_hex<const N: usize>(value: &str) -> Option<[u8; N]> {
    if value.len() != 2 * N || !value.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut decoded = [0; N];
    for (index, byte) in decoded.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&value[2 * index..2 * index + 2], 16).ok()?;
    }
    Some(decoded)
}
