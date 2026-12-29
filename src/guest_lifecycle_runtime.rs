use crate::{access::Access, journal::Journal, supervision::Service};
use appliance_init::guest_lifecycle::{
    self, Desired, GuestManifest, Observation, PlanStatus, ReconcileBackend, Resource,
    ResourceKind, STATE_PATH,
};
use appliance_sdk::{NetworkConfig, ServicePolicy};
use serde::Serialize;
use std::{fs, io, path::Path};

const BAKED: &str = "/usr/lib/appliance/defaults";
const LIVE: &str = "/etc/appliance";

pub struct Lifecycle {
    manifest: Result<Option<GuestManifest>, io::Error>,
    epoch: io::Result<String>,
    storage_mounted: bool,
    pub ready: bool,
}

impl Lifecycle {
    pub fn boot(prerequisites_ready: bool, storage_mounted: bool, journal: &mut Journal) -> Self {
        let manifest = GuestManifest::load(Path::new("/"));
        let mut lifecycle = Self {
            manifest,
            epoch: fs::read_to_string("/proc/sys/kernel/random/boot_id"),
            storage_mounted,
            ready: false,
        };
        match lifecycle.run_jobs(prerequisites_ready) {
            Ok(()) => lifecycle.ready = true,
            Err(error) => {
                let message = format!("guest lifecycle blocked: {error}");
                eprintln!("appliance-init: {message}");
                journal.event(None, appliance_sdk::observe::Severity::Error, &message);
            }
        }
        lifecycle
    }

    fn run_jobs(&self, prerequisites_ready: bool) -> io::Result<()> {
        let Some(manifest) = self
            .manifest
            .as_ref()
            .map_err(|error| io::Error::other(error.to_string()))?
        else {
            return Ok(());
        };
        if !prerequisites_ready {
            return Err(io::Error::other(
                "guest lifecycle requires storage, access initialization, enrollment and migration preflight",
            ));
        }
        if manifest.jobs().is_empty() {
            return Ok(());
        }
        if !self.storage_mounted {
            return Err(io::Error::other(
                "first boot requires mounted persistent storage",
            ));
        }
        manifest.run_jobs(
            Path::new(STATE_PATH),
            &guest_lifecycle::read_services(Path::new(BAKED))?,
            guest_lifecycle::execute_job,
        )
    }

    pub fn job_service(&self, name: &str) -> bool {
        self.manifest.as_ref().is_ok_and(|manifest| {
            manifest
                .as_ref()
                .is_some_and(|manifest| manifest.jobs().iter().any(|job| job.service == name))
        })
    }

    /// The caller checks the authenticated peer and operation permission first.
    pub fn control(
        &self,
        fields: &[&str],
        services: &mut [Service],
        access: &mut Option<Access>,
        journal: &mut Journal,
    ) -> io::Result<String> {
        let manifest = self
            .manifest
            .as_ref()
            .map_err(|error| io::Error::other(error.to_string()))?
            .as_ref()
            .ok_or_else(|| io::Error::other("guest lifecycle is undeclared"))?;
        let storage_mounted = self.storage_mounted
            && fs::read_to_string("/proc/self/mountinfo").is_ok_and(|text| {
                text.lines()
                    .any(|line| line.split_ascii_whitespace().nth(4) == Some("/data"))
            });
        if let ["retry", id] = fields {
            if !storage_mounted {
                return Err(io::Error::other(
                    "guest lifecycle requires mounted persistent storage",
                ));
            }
            manifest.approve_retry(Path::new(STATE_PATH), id)?;
            return json_reply(serde_json::json!({"id": id, "status": "retry-approved"}));
        }
        let epoch = self
            .epoch
            .as_deref()
            .map_err(|error| io::Error::other(error.to_string()))?;
        let mut backend = Runtime {
            services,
            access,
            journal,
            storage_mounted,
            baked_network: guest_lifecycle::read_network(Path::new(BAKED)).ok(),
            live_network: guest_lifecycle::read_network(Path::new(LIVE)).ok(),
        };
        match fields {
            ["plan"] => json_reply(manifest.plan(epoch, &backend)),
            ["apply", revision] if self.ready => {
                json_reply(manifest.apply(epoch, revision, &mut backend)?)
            }
            ["apply", _] => Err(io::Error::other("guest lifecycle is not ready")),
            _ => Err(io::Error::other("unknown lifecycle operation")),
        }
    }
}

fn json_reply(value: impl Serialize) -> io::Result<String> {
    Ok(format!("OK v1 {}\n", serde_json::to_string(&value)?))
}

struct Runtime<'a> {
    services: &'a mut [Service],
    access: &'a mut Option<Access>,
    journal: &'a mut Journal,
    storage_mounted: bool,
    baked_network: Option<NetworkConfig>,
    live_network: Option<NetworkConfig>,
}

fn observation(status: PlanStatus, detail: &str) -> Observation {
    Observation {
        status,
        detail: detail.into(),
    }
}

impl ReconcileBackend for Runtime<'_> {
    fn observe(&self, resource: &Resource) -> Observation {
        use PlanStatus::{Blocked, Pending, Satisfied};
        let desired = resource.desired();
        match resource.kind {
            ResourceKind::Network => {
                let interface = |config: &NetworkConfig| {
                    config
                        .interfaces()
                        .iter()
                        .find(|interface| interface.name() == resource.name)
                        .cloned()
                };
                match (&self.baked_network, &self.live_network) {
                    (Some(baked), Some(live))
                        if interface(baked).is_some_and(|value| Some(value) == interface(live)) =>
                    {
                        observation(
                            Satisfied,
                            "guest interface configuration matches baked settings",
                        )
                    }
                    _ => observation(
                        Blocked,
                        "guest network configuration differs or is unavailable; live network changes are protected",
                    ),
                }
            }
            ResourceKind::Storage if self.storage_mounted => {
                observation(Satisfied, "guest data volume mounted")
            }
            ResourceKind::Storage => {
                observation(Blocked, "guest data volume unavailable; mount during boot")
            }
            ResourceKind::Service => {
                let Some(service) = self
                    .services
                    .iter()
                    .find(|service| service.name == resource.name)
                else {
                    return observation(Blocked, "service unavailable to supervisor");
                };
                if service.policy() != ServicePolicy::Restart
                    || guest_lifecycle::protects_access_with(&resource.name, |name| {
                        self.services
                            .iter()
                            .find(|service| service.name == name)
                            .map(|service| service.options.after.as_slice())
                    })
                {
                    return observation(Blocked, "service or its dependency role is protected");
                }
                let enabled = service.enabled();
                let status = if enabled == (desired == Desired::Enabled) {
                    Satisfied
                } else {
                    Pending
                };
                observation(status, if enabled { "enabled" } else { "disabled" })
            }
            ResourceKind::Identity => {
                let Some(reply) = self
                    .access
                    .as_ref()
                    .and_then(|access| access.status(&resource.name).ok())
                else {
                    return observation(Blocked, "account unavailable");
                };
                let mut fields = reply.split_whitespace();
                let role = fields.nth(3).unwrap_or_default();
                let status = fields.next().unwrap_or_default();
                match (desired, role, status) {
                    (Desired::Present, _, _)
                    | (Desired::Locked, _, "locked")
                    | (Desired::Unlocked, _, "active") => observation(Satisfied, status),
                    (Desired::Locked, "admin", _) => {
                        observation(Blocked, "administrator credentials are protected")
                    }
                    (_, _, "unenrolled") => observation(Blocked, "account requires enrollment"),
                    _ if !self.storage_mounted => observation(
                        Blocked,
                        "account changes require mounted persistent storage",
                    ),
                    (Desired::Locked | Desired::Unlocked, _, _) => observation(Pending, status),
                    _ => observation(Blocked, "unsupported account state"),
                }
            }
        }
    }

    fn apply(&mut self, resource: &Resource) -> io::Result<String> {
        match (resource.kind, resource.desired()) {
            (ResourceKind::Service, desired @ (Desired::Enabled | Desired::Disabled)) => {
                let service = self
                    .services
                    .iter_mut()
                    .find(|service| service.name == resource.name)
                    .ok_or_else(|| io::Error::other("service unavailable to supervisor"))?;
                service.request(
                    if desired == Desired::Enabled {
                        "start"
                    } else {
                        "stop"
                    },
                    self.journal,
                );
                Ok("supervisor accepted desired service state".into())
            }
            (ResourceKind::Identity, desired @ (Desired::Locked | Desired::Unlocked)) => {
                self.access
                    .as_mut()
                    .ok_or_else(|| io::Error::other("guest access unavailable"))?
                    .set_locked(&resource.name, desired == Desired::Locked)?;
                Ok("guest credential state saved".into())
            }
            _ => Err(io::Error::other("resource does not support live mutation")),
        }
    }
}
