use crate::{Result, lifecycle::Steps, spec};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};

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
            let mut ids = BTreeSet::new();
            let mut services = BTreeSet::new();
            for job in &boot.jobs {
                unique_id(&mut ids, &job.id)?;
                if !crate::valid_name(&job.service) || !services.insert(&job.service) {
                    return Err(format!(
                        "invalid or repeated first_boot service: {:?}",
                        job.service
                    )
                    .into());
                }
            }
        }
        if let Some(config) = &self.reconcile {
            if config.version != 1 {
                return Err("reconcile.version must be 1".into());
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

    pub fn write(&self, out: &std::path::Path) -> Result<bool> {
        let declared = self.first_boot.is_some() || self.reconcile.is_some();
        if declared {
            std::fs::write(out.join("guest-lifecycle.toml"), toml::to_string(self)?)?;
        }
        Ok(declared)
    }
}
