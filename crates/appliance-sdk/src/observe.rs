//! Bounded, guest-local journal and metrics queries.
use crate::control;
use std::io;

pub const MAX_RECORDS: usize = 32;
pub const MAX_MESSAGE: usize = 512;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum Severity {
    Info,
    Warning,
    Error,
}
impl Severity {
    pub fn token(self) -> &'static str {
        match self {
            Self::Info => "info",
            Self::Warning => "warn",
            Self::Error => "error",
        }
    }
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "info" => Some(Self::Info),
            "warn" => Some(Self::Warning),
            "error" => Some(Self::Error),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Stream {
    System,
    Stdout,
    Stderr,
}
impl Stream {
    pub fn token(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Stdout => "stdout",
            Self::Stderr => "stderr",
        }
    }
    fn parse(value: &str) -> Option<Self> {
        match value {
            "system" => Some(Self::System),
            "stdout" => Some(Self::Stdout),
            "stderr" => Some(Self::Stderr),
            _ => None,
        }
    }
}

#[derive(Debug, Eq, PartialEq)]
pub struct Record {
    pub timestamp_ms: u64,
    pub severity: Severity,
    pub stream: Stream,
    pub service: Option<String>,
    pub message: String,
}

#[derive(Clone, Debug)]
pub struct JournalFilter {
    pub service: Option<String>,
    pub minimum_severity: Option<Severity>,
    pub since_ms: Option<u64>,
    pub limit: usize,
}
impl Default for JournalFilter {
    fn default() -> Self {
        Self {
            service: None,
            minimum_severity: None,
            since_ms: None,
            limit: 16,
        }
    }
}

pub fn valid_service(value: &str) -> bool {
    value == "@guest-exec"
        || !value.is_empty()
            && value.len() <= 64
            && value
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
}
impl JournalFilter {
    pub fn matches(&self, record: &Record) -> bool {
        self.service
            .as_ref()
            .is_none_or(|name| record.service.as_ref() == Some(name))
            && self
                .minimum_severity
                .is_none_or(|level| record.severity >= level)
            && self
                .since_ms
                .is_none_or(|since| record.timestamp_ms >= since)
    }

    fn validate(&self) -> io::Result<()> {
        if !(1..=MAX_RECORDS).contains(&self.limit)
            || self
                .service
                .as_deref()
                .is_some_and(|name| !valid_service(name))
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid journal filter",
            ));
        }
        Ok(())
    }
}

impl Record {
    /// Encodes a record without allowing service output to add protocol fields or lines.
    pub fn encode(&self) -> String {
        let mut bytes = self.message.as_bytes();
        if bytes.len() > MAX_MESSAGE {
            let end = (0..=MAX_MESSAGE)
                .rev()
                .find(|index| self.message.is_char_boundary(*index))
                .unwrap();
            bytes = &bytes[..end];
        }
        let mut text = format!(
            "{} {} {} {} ",
            self.timestamp_ms,
            self.severity.token(),
            self.stream.token(),
            self.service.as_deref().unwrap_or("~")
        );
        use std::fmt::Write;
        for byte in bytes {
            write!(text, "{byte:02x}").unwrap();
        }
        text
    }
    pub fn decode(line: &str) -> io::Result<Self> {
        let fields = line.splitn(5, ' ').collect::<Vec<_>>();
        let [time, severity, stream, service, message] = fields.as_slice() else {
            return Err(invalid());
        };
        if (*service != "~" && !valid_service(service))
            || message.len() > MAX_MESSAGE * 2
            || message.len() % 2 != 0
            || !message.bytes().all(|byte| byte.is_ascii_hexdigit())
        {
            return Err(invalid());
        }
        let bytes = (0..message.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&message[i..i + 2], 16).map_err(|_| invalid()))
            .collect::<io::Result<Vec<_>>>()?;
        Ok(Self {
            timestamp_ms: time.parse().map_err(|_| invalid())?,
            severity: Severity::parse(severity).ok_or_else(invalid)?,
            stream: Stream::parse(stream).ok_or_else(invalid)?,
            service: (*service != "~").then(|| (*service).into()),
            message: String::from_utf8(bytes).map_err(|_| invalid())?,
        })
    }
}

pub fn journal(filter: &JournalFilter) -> io::Result<Vec<Record>> {
    filter.validate()?;
    let reply = control::request(&format!(
        "v1 journal {} {} {} {}",
        filter.service.as_deref().unwrap_or("~"),
        filter.minimum_severity.map_or("-", Severity::token),
        filter
            .since_ms
            .map_or_else(|| "-".into(), |value| value.to_string()),
        filter.limit
    ))?;
    reply
        .strip_prefix("OK v1 journal\n")
        .ok_or_else(invalid)?
        .lines()
        .map(Record::decode)
        .collect()
}

#[derive(Debug, Eq, PartialEq)]
pub struct SystemMetrics {
    pub uptime_ms: Option<u64>,
    pub cpu_busy_ticks: Option<u64>,
    pub cpu_total_ticks: Option<u64>,
    pub memory_total_bytes: Option<u64>,
    pub memory_available_bytes: Option<u64>,
    pub data_total_bytes: Option<u64>,
    pub data_available_bytes: Option<u64>,
    pub network_rx_bytes: Option<u64>,
    pub network_tx_bytes: Option<u64>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Phase {
    Waiting,
    Starting,
    Ready,
    Unhealthy,
    Backoff,
    Stopping,
    Succeeded,
    Failed,
    Stopped,
}
impl Phase {
    pub fn token(self) -> &'static str {
        match self {
            Self::Waiting => "waiting",
            Self::Starting => "starting",
            Self::Ready => "ready",
            Self::Unhealthy => "unhealthy",
            Self::Backoff => "backoff",
            Self::Stopping => "stopping",
            Self::Succeeded => "succeeded",
            Self::Failed => "failed",
            Self::Stopped => "stopped",
        }
    }
    fn parse(value: &str) -> io::Result<Self> {
        [
            Self::Waiting,
            Self::Starting,
            Self::Ready,
            Self::Unhealthy,
            Self::Backoff,
            Self::Stopping,
            Self::Succeeded,
            Self::Failed,
            Self::Stopped,
        ]
        .into_iter()
        .find(|phase| phase.token() == value)
        .ok_or_else(invalid)
    }
}

#[derive(Debug, Eq, PartialEq)]
pub struct ServiceMetrics {
    pub phase: Phase,
    pub pid: Option<u32>,
    pub restarts: u64,
    pub uptime_ms: Option<u64>,
    pub cpu_ticks: Option<u64>,
    pub resident_bytes: Option<u64>,
}

pub fn system_metrics() -> io::Result<SystemMetrics> {
    let reply = control::request("v1 metrics system")?;
    let tokens: Vec<_> = reply.split_whitespace().collect();
    let [
        "OK",
        "v1",
        uptime,
        busy,
        total,
        memory,
        free_memory,
        disk,
        free_disk,
        rx,
        tx,
    ] = tokens.as_slice()
    else {
        return Err(invalid());
    };
    Ok(SystemMetrics {
        uptime_ms: number(uptime)?,
        cpu_busy_ticks: number(busy)?,
        cpu_total_ticks: number(total)?,
        memory_total_bytes: number(memory)?,
        memory_available_bytes: number(free_memory)?,
        data_total_bytes: number(disk)?,
        data_available_bytes: number(free_disk)?,
        network_rx_bytes: number(rx)?,
        network_tx_bytes: number(tx)?,
    })
}

pub fn service_metrics(service: &str) -> io::Result<ServiceMetrics> {
    if !valid_service(service) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid service name",
        ));
    }
    let reply = control::request(&format!("v1 metrics service {service}"))?;
    let tokens: Vec<_> = reply.split_whitespace().collect();
    let ["OK", "v1", phase, pid, restarts, uptime, cpu, rss] = tokens.as_slice() else {
        return Err(invalid());
    };
    Ok(ServiceMetrics {
        phase: Phase::parse(phase)?,
        pid: number(pid)?,
        restarts: restarts.parse().map_err(|_| invalid())?,
        uptime_ms: number(uptime)?,
        cpu_ticks: number(cpu)?,
        resident_bytes: number(rss)?,
    })
}

fn number<T: std::str::FromStr>(value: &str) -> io::Result<Option<T>> {
    if value == "-" {
        Ok(None)
    } else {
        value.parse().map(Some).map_err(|_| invalid())
    }
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid v1 observability reply")
}
