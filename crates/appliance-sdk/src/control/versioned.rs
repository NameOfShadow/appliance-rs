use super::{SOCKET, connect_at};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use std::{
    fmt,
    io::{self, Read, Write},
    net::Shutdown,
    path::PathBuf,
    time::Duration,
};

const MAX_FRAME: u64 = 48 * 1024;

/// Client for versioned operations on the guest's peer-authorized control socket.
#[derive(Clone, Debug)]
pub struct ControlClient {
    path: PathBuf,
}

impl Default for ControlClient {
    fn default() -> Self {
        Self::new()
    }
}

impl ControlClient {
    /// Use the guest's local control socket.
    pub fn new() -> Self {
        Self {
            path: PathBuf::from(SOCKET),
        }
    }

    pub fn lifecycle_plan(&self) -> Result<LifecyclePlan, ControlError> {
        let plan: LifecyclePlan = self.json("lifecycle plan")?;
        if !valid_revision(&plan.revision) {
            return Err(ControlError::InvalidReply("invalid lifecycle revision"));
        }
        Ok(plan)
    }

    /// Apply a revision from a current plan. Inspect each entry's outcome.
    pub fn lifecycle_apply(&self, revision: &str) -> Result<LifecycleApplyReport, ControlError> {
        if !valid_revision(revision) {
            return Err(ControlError::InvalidInput("invalid lifecycle revision"));
        }
        let report: LifecycleApplyReport = self.json(&format!("lifecycle apply {revision}"))?;
        if report.revision != revision {
            return Err(ControlError::InvalidReply("mismatched lifecycle revision"));
        }
        Ok(report)
    }

    /// Approve a first-boot job retry on the next boot.
    pub fn lifecycle_retry(&self, id: &str) -> Result<LifecycleRetry, ControlError> {
        if !(1..=63).contains(&id.len())
            || !id.as_bytes()[0].is_ascii_lowercase()
            || !id
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            || id.ends_with('-')
            || id.contains("--")
        {
            return Err(ControlError::InvalidInput("invalid first-boot job ID"));
        }
        let reply: LifecycleRetry = self.json(&format!("lifecycle retry {id}"))?;
        if reply.id != id {
            return Err(ControlError::InvalidReply("mismatched first-boot job ID"));
        }
        Ok(reply)
    }

    pub fn update_status(&self) -> Result<UpdateStatus, ControlError> {
        self.json("update status")
    }

    /// Submit an inbox bundle for staging. Poll status for the worker result.
    pub fn update_stage(&self, id: &str) -> Result<UpdateAccepted, ControlError> {
        if !(1..=64).contains(&id.len())
            || !id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return Err(ControlError::InvalidInput("invalid update bundle ID"));
        }
        self.accepted(&format!("update stage {id}"))
    }

    /// Submit an arm operation. Confirm worker success before rebooting.
    pub fn update_arm(&self) -> Result<UpdateAccepted, ControlError> {
        self.accepted("update arm")
    }

    /// Submit a discard operation. Poll status for the worker result.
    pub fn update_discard(&self) -> Result<UpdateAccepted, ControlError> {
        self.accepted("update discard")
    }

    fn json<T: DeserializeOwned>(&self, operation: &str) -> Result<T, ControlError> {
        Ok(serde_json::from_str(&self.exchange(operation)?)?)
    }

    fn accepted(&self, operation: &str) -> Result<UpdateAccepted, ControlError> {
        if self.exchange(operation)? != "accepted" {
            return Err(ControlError::InvalidReply("expected update admission"));
        }
        Ok(UpdateAccepted)
    }

    fn exchange(&self, operation: &str) -> Result<String, ControlError> {
        let mut socket = connect_at(&self.path, Duration::from_secs(2))?;
        writeln!(socket, "v1 {operation}")?;
        socket.shutdown(Shutdown::Write)?;

        let mut frame = Vec::new();
        socket.take(MAX_FRAME + 1).read_to_end(&mut frame)?;
        if frame.len() as u64 > MAX_FRAME {
            return Err(ControlError::InvalidReply(
                "control frame exceeds size limit",
            ));
        }
        let frame = std::str::from_utf8(&frame)
            .map_err(|_| ControlError::InvalidReply("control frame is not UTF-8"))?;
        let line = frame
            .strip_suffix('\n')
            .filter(|line| !line.contains(['\n', '\r']))
            .ok_or(ControlError::InvalidReply(
                "expected one newline-terminated control frame",
            ))?;
        if let Some(message) = line
            .strip_prefix("ERR ")
            .filter(|message| !message.is_empty())
        {
            return Err(ControlError::Rejected(message.to_owned()));
        }
        line.strip_prefix("OK v1 ")
            .filter(|payload| !payload.is_empty())
            .map(str::to_owned)
            .ok_or(ControlError::InvalidReply("expected a v1 control reply"))
    }
}

fn valid_revision(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// A local validation, transport, server rejection, or reply decoding failure.
#[derive(Debug)]
pub enum ControlError {
    InvalidInput(&'static str),
    Io(io::Error),
    Rejected(String),
    InvalidReply(&'static str),
    Json(serde_json::Error),
}

impl fmt::Display for ControlError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidInput(message) | Self::InvalidReply(message) => f.write_str(message),
            Self::Io(error) => write!(f, "control socket: {error}"),
            Self::Rejected(message) => write!(f, "control request rejected: {message}"),
            Self::Json(error) => write!(f, "invalid control JSON: {error}"),
        }
    }
}

impl std::error::Error for ControlError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            Self::Json(error) => Some(error),
            _ => None,
        }
    }
}

impl From<io::Error> for ControlError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<serde_json::Error> for ControlError {
    fn from(error: serde_json::Error) -> Self {
        Self::Json(error)
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
pub struct LifecyclePlan {
    pub revision: String,
    pub entries: Vec<LifecyclePlanEntry>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
pub struct LifecyclePlanEntry {
    pub id: String,
    pub kind: LifecycleResourceKind,
    pub name: String,
    pub desired: LifecycleDesired,
    pub observed: LifecycleObservation,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "kebab-case")]
pub enum LifecycleResourceKind {
    Network,
    Service,
    Storage,
    Identity,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "kebab-case")]
pub enum LifecycleDesired {
    Baked,
    Mounted,
    Enabled,
    Disabled,
    Present,
    Locked,
    Unlocked,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
pub struct LifecycleObservation {
    pub status: LifecyclePlanStatus,
    pub detail: String,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "kebab-case")]
pub enum LifecyclePlanStatus {
    Satisfied,
    Pending,
    Blocked,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
pub struct LifecycleApplyReport {
    pub revision: String,
    pub entries: Vec<LifecycleApplyEntry>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
pub struct LifecycleApplyEntry {
    pub id: String,
    pub outcome: LifecycleOutcome,
    pub detail: String,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "kebab-case")]
pub enum LifecycleOutcome {
    Satisfied,
    Accepted,
    Blocked,
    Changed,
    Failed,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
pub struct LifecycleRetry {
    pub id: String,
    pub status: LifecycleRetryStatus,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "kebab-case")]
pub enum LifecycleRetryStatus {
    RetryApproved,
}

/// Acknowledges admission to the local update worker.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct UpdateAccepted;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
pub struct UpdateStatus {
    pub running_slot: UpdateSlot,
    pub trial: bool,
    pub busy: bool,
    #[serde(deserialize_with = "Option::deserialize")]
    pub slots: Option<UpdateSlots>,
    #[serde(deserialize_with = "Option::deserialize")]
    pub last: Option<UpdateOperation>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
pub enum UpdateSlot {
    A,
    B,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
pub struct UpdateSlots {
    pub known_good: UpdateSlot,
    pub data_schema: u32,
    pub highest_accepted: UpdateRelease,
    #[serde(deserialize_with = "Option::deserialize")]
    pub pending: Option<(UpdateSlot, UpdatePhase)>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
pub struct UpdateRelease {
    pub sequence: u64,
    pub system: semver::Version,
    pub application: semver::Version,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
pub enum UpdatePhase {
    Staged,
    Armed,
    Attempted,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
pub struct UpdateOperation {
    pub action: UpdateAction,
    pub outcome: UpdateOutcome,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "kebab-case")]
pub enum UpdateAction {
    Stage,
    Arm,
    Discard,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
pub struct UpdateOutcome {
    #[serde(deserialize_with = "Option::deserialize")]
    pub error: Option<String>,
    pub slots: Option<UpdateSlots>,
}

#[cfg(test)]
mod tests;
