use crate::{Result, lifecycle::Steps, spec};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::OpenOptions,
    io::Read,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};

const STRINGS: &[&str] = &[
    "name",
    "backend",
    "backend-sha256",
    "platform",
    "builder",
    "sdk",
    "target",
    "kernel",
    "fragment",
    "profile",
    "command-set",
];
const LISTS: &[&str] = &[
    "binaries",
    "busybox-applets",
    "busybox-exclude",
    "required-commands",
];
const NUMBERS: &[&str] = &["memory", "cpus", "adapters"];

#[derive(Debug, Default)]
pub struct Manifest {
    pub steps: Steps,
    pub spec: Option<spec::Spec>,
    pub python: Option<spec::Python>,
    pub guest: GuestLifecycle,
    runtime_permissions: Option<PathBuf>,
}

impl Manifest {
    pub fn parse(text: &str) -> Result<(Self, BTreeMap<String, String>)> {
        let mut table: toml::Table =
            toml::from_str(text).map_err(|error| format!("appliance.toml: {error}"))?;
        let format = match table.remove("format").and_then(|value| value.as_integer()) {
            Some(format @ (1 | 2)) => format,
            _ => return Err("unsupported manifest format: format must be 1 or 2".into()),
        };
        let mut manifest = Self::default();
        if format == 2 {
            manifest.steps.pre_build = take(&mut table, "pre_build")?.unwrap_or_default();
            manifest.steps.post_build = take(&mut table, "post_build")?.unwrap_or_default();
            manifest.runtime_permissions = take(&mut table, "runtime-permissions")?;
            if let Some(path) = &manifest.runtime_permissions {
                crate::lifecycle::relative(path, "runtime-permissions")?;
            }
            manifest.spec = take(&mut table, "spec")?;
            manifest.python = take(&mut table, "python")?;
            manifest.guest.first_boot = take(&mut table, "first_boot")?;
            manifest.guest.reconcile = take(&mut table, "reconcile")?;
            if manifest.spec.is_some() && manifest.python.is_some() {
                return Err(
                    "system spec provider collision: spec and python are mutually exclusive".into(),
                );
            }
            if let Some(spec) = &manifest.spec {
                spec.validate_schema()?;
            }
            manifest.steps.validate()?;
            manifest.guest.validate()?;
            if let Some(python) = &manifest.python {
                python.validate()?;
            }
        }
        let mut values = BTreeMap::new();
        for (key, value) in table {
            let text = if format == 2 && NUMBERS.contains(&key.as_str()) {
                value
                    .as_integer()
                    .ok_or_else(|| format!("{key}: expected a TOML integer"))?
                    .to_string()
            } else if format == 2 && LISTS.contains(&key.as_str()) {
                let items: Vec<String> = value
                    .try_into()
                    .map_err(|error| format!("{key}: {error}"))?;
                if items
                    .iter()
                    .any(|item| item.is_empty() || item.contains(','))
                {
                    return Err(
                        format!("{key}: array items must be nonempty individual names").into(),
                    );
                }
                items.join(",")
            } else if STRINGS.contains(&key.as_str())
                || (format == 1
                    && (NUMBERS.contains(&key.as_str()) || LISTS.contains(&key.as_str())))
            {
                value
                    .as_str()
                    .ok_or_else(|| format!("{key}: expected a TOML string"))?
                    .to_owned()
            } else {
                return Err(format!("unknown manifest key: {key}").into());
            };
            if text.contains('\0') {
                return Err(format!("{key}: NUL characters are not allowed").into());
            }
            values.insert(key, text);
        }
        Ok((manifest, values))
    }

    pub fn stage_runtime_permissions(&self, root: &Path, out: &Path) -> Result<Option<Vec<u8>>> {
        let Some(source) = &self.runtime_permissions else {
            return Ok(None);
        };
        let source = crate::lifecycle::scoped(root, source, "runtime-permissions")?;
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
            .open(&source)?;
        let metadata = file.metadata()?;
        if !metadata.is_file() {
            return Err("runtime-permissions: expected a regular project file".into());
        }
        let limit = 64 * 1024;
        let mut bytes = Vec::new();
        file.take(limit + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > limit {
            return Err("runtime-permissions: policy exceeds 64 KiB".into());
        }
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(out.join("runtime-permissions.json"))
            .and_then(|mut file| std::io::Write::write_all(&mut file, &bytes))?;
        Ok(Some(bytes))
    }

    pub fn declarative(&self) -> bool {
        self.spec.is_some() || self.python.is_some()
    }
}

fn take<T: serde::de::DeserializeOwned>(table: &mut toml::Table, key: &str) -> Result<Option<T>> {
    table
        .remove(key)
        .map(|value| {
            value
                .try_into()
                .map_err(|error| format!("{key}: {error}").into())
        })
        .transpose()
}

#[derive(Debug, Default, serde::Serialize)]
pub struct GuestLifecycle {
    #[serde(skip_serializing_if = "Option::is_none")]
    first_boot: Option<FirstBoot>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reconcile: Option<Reconcile>,
}

#[derive(Debug, Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
struct FirstBoot {
    version: u32,
    #[serde(default)]
    jobs: Vec<FirstBootJob>,
}

#[derive(Debug, Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
struct FirstBootJob {
    id: String,
    service: String,
    #[serde(default = "default_timeout")]
    timeout: u32,
    #[serde(default)]
    retry_safe: bool,
}

fn default_timeout() -> u32 {
    30
}

#[derive(Debug, Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
struct Reconcile {
    version: u32,
    #[serde(default)]
    resources: Vec<Resource>,
}

#[derive(Debug, Deserialize, serde::Serialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "kebab-case")]
enum ResourceKind {
    Network,
    Service,
    Storage,
    Identity,
}

#[derive(Debug, Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
struct Resource {
    id: String,
    kind: ResourceKind,
    name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    desired: Option<String>,
}

fn unique_id<'a>(ids: &mut BTreeSet<&'a str>, id: &'a str) -> Result<()> {
    if !crate::valid_name(id) || !ids.insert(id) {
        return Err(format!("invalid or repeated guest lifecycle resource id: {id:?}").into());
    }
    Ok(())
}

impl GuestLifecycle {
    fn validate(&self) -> Result<()> {
        if let Some(boot) = &self.first_boot {
            if boot.version != 1 {
                return Err("first_boot.version must be 1".into());
            }
            if boot.jobs.len() > 16 {
                return Err("first_boot accepts at most 16 jobs".into());
            }
            let mut ids = BTreeSet::new();
            let mut services = BTreeSet::new();
            for job in &boot.jobs {
                unique_id(&mut ids, &job.id)?;
                if !(1..=60).contains(&job.timeout) {
                    return Err(
                        format!("first_boot job {} timeout must be 1–60 seconds", job.id).into(),
                    );
                }
                if !crate::valid_name(&job.service) || !services.insert(&job.service) {
                    return Err(format!(
                        "invalid or repeated first_boot service: {:?}",
                        job.service
                    )
                    .into());
                }
            }
        }
        if let Some(boot) = &self.first_boot
            && boot.jobs.iter().map(|job| job.timeout).sum::<u32>() > 120
        {
            return Err("first_boot jobs exceed the 120 second total timeout budget".into());
        }
        if let Some(config) = &self.reconcile {
            if config.version != 1 {
                return Err("reconcile.version must be 1".into());
            }
            if config.resources.len() > 32 {
                return Err("reconcile accepts at most 32 resources".into());
            }
            let mut ids = BTreeSet::new();
            let mut resources = BTreeSet::new();
            for resource in &config.resources {
                unique_id(&mut ids, &resource.id)?;
                if !crate::valid_name(&resource.name)
                    || !resources.insert((&resource.kind, &resource.name))
                {
                    return Err(format!(
                        "invalid or repeated reconcile resource: {:?}",
                        resource.name
                    )
                    .into());
                }
            }
        }
        Ok(())
    }

    pub fn stage_guest_manifest(
        &self,
        out: &std::path::Path,
    ) -> Result<Option<std::path::PathBuf>> {
        #[derive(serde::Serialize)]
        struct GuestManifest<'a> {
            version: u32,
            #[serde(flatten)]
            declarations: &'a GuestLifecycle,
        }

        if self.first_boot.is_none() && self.reconcile.is_none() {
            return Ok(None);
        }
        let path = out.join("guest-lifecycle.json");
        std::fs::write(
            &path,
            serde_json::to_vec(&GuestManifest {
                version: 1,
                declarations: self,
            })?,
        )?;
        Ok(Some(path))
    }

    pub fn write(&self, out: &std::path::Path) -> Result<bool> {
        let declared = self.first_boot.is_some() || self.reconcile.is_some();
        if declared {
            std::fs::write(out.join("guest-lifecycle.toml"), toml::to_string(self)?)?;
        }
        Ok(declared)
    }
}
