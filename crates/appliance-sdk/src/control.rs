//! Local privileged service control, usable by a CLI, TUI or web backend.
use std::{
    io::{self, Read, Write},
    os::unix::net::UnixStream,
    time::Duration,
};
mod versioned;
pub use versioned::*;

pub const SOCKET: &str = "/run/appliance/control.sock";
/// Root-owned socket; callers must have permission to connect.
/// Replies beginning with ERR are returned as errors, not successful requests.
pub fn service_request(action: &str, name: &str) -> io::Result<String> {
    if !["status", "start", "stop", "restart"].contains(&action)
        || name.is_empty()
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid service request",
        ));
    }
    request(&format!("{action} {name}"))
}

pub(crate) fn request(message: &str) -> io::Result<String> {
    request_with_timeout(message, Duration::from_secs(2))
}

pub(crate) fn request_with_timeout(message: &str, timeout: Duration) -> io::Result<String> {
    let mut socket = connect(timeout)?;
    writeln!(socket, "{message}")?;
    reply(socket)
}

pub(crate) fn connect(timeout: Duration) -> io::Result<UnixStream> {
    connect_at(SOCKET.as_ref(), timeout)
}

fn connect_at(path: &std::path::Path, timeout: Duration) -> io::Result<UnixStream> {
    let socket = UnixStream::connect(path)?;
    socket.set_read_timeout(Some(timeout))?;
    socket.set_write_timeout(Some(Duration::from_secs(2)))?;
    Ok(socket)
}

pub(crate) fn reply(socket: UnixStream) -> io::Result<String> {
    socket.shutdown(std::net::Shutdown::Write)?;
    let mut reply = String::new();
    socket.take(48 * 1024).read_to_string(&mut reply)?;
    if reply.starts_with("ERR ") {
        return Err(io::Error::other(reply.trim().to_owned()));
    }
    if !reply.starts_with("OK ") {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid control reply",
        ));
    }
    Ok(reply)
}
/// Save a complete validated network configuration, then request a network restart.
/// The restart is asynchronous. If applying fails, the saved config remains on
/// disk and the error explicitly reports that state.
pub fn apply_network(config: &crate::NetworkConfig) -> io::Result<String> {
    let rendered = config
        .render()
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .truncate(true)
        .open("/etc/appliance/network.conf")?;
    file.write_all(rendered.as_bytes())?;
    file.sync_all()?;
    service_request("restart", "network").map_err(|e| {
        io::Error::other(format!(
            "network configuration saved, but restart failed: {e}"
        ))
    })
}
/// Read current desired networking using the same validators as PID 1.
pub fn network_config() -> io::Result<crate::NetworkConfig> {
    let text = std::fs::read_to_string("/etc/appliance/network.conf")?;
    crate::NetworkConfig::parse(&text).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}
