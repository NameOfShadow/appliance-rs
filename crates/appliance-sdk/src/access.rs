//! Versioned guest-local access operations. The server authorizes kernel peer credentials.
use crate::{AccountRole, control, identity::valid_account_name};
use std::{
    io::{self, Write},
    time::Duration,
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Caller {
    pub uid: u32,
    pub name: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LoginState {
    Unenrolled,
    Active,
    Locked,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AccountStatus {
    pub name: String,
    pub role: AccountRole,
    pub state: LoginState,
}

fn invalid_reply() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid v1 access reply")
}

pub fn caller() -> io::Result<Caller> {
    let reply = control::request("v1 whoami")?;
    let tokens = reply.split_whitespace().collect::<Vec<_>>();
    let ["OK", "v1", uid, name] = tokens.as_slice() else {
        return Err(invalid_reply());
    };
    let uid = uid.parse().map_err(|_| invalid_reply())?;
    if !(uid == 0 && *name == "root" || uid != 0 && valid_account_name(name)) {
        return Err(invalid_reply());
    }
    Ok(Caller {
        uid,
        name: (*name).into(),
    })
}

fn account(action: &str, name: &str) -> io::Result<AccountStatus> {
    if !valid_account_name(name) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid account name",
        ));
    }
    let reply = control::request_with_timeout(
        &format!("v1 account {action} {name}"),
        Duration::from_secs(20),
    )?;
    let tokens = reply.split_whitespace().collect::<Vec<_>>();
    let ["OK", "v1", actual, role, state] = tokens.as_slice() else {
        return Err(invalid_reply());
    };
    if *actual != name {
        return Err(invalid_reply());
    }
    let role = AccountRole::parse(role).map_err(|_| invalid_reply())?;
    let state = match *state {
        "unenrolled" => LoginState::Unenrolled,
        "active" => LoginState::Active,
        "locked" => LoginState::Locked,
        _ => return Err(invalid_reply()),
    };
    Ok(AccountStatus {
        name: name.into(),
        role,
        state,
    })
}

pub fn account_status(name: &str) -> io::Result<AccountStatus> {
    account("status", name)
}

/// Changes login and control access for an enrolled user. Existing processes
/// remain running. The final enrolled administrator cannot be locked.
pub fn set_account_locked(name: &str, locked: bool) -> io::Result<AccountStatus> {
    account(if locked { "lock" } else { "unlock" }, name)
}

pub fn poweroff() -> io::Result<()> {
    if control::request("v1 poweroff")?.trim() != "OK v1 accepted" {
        return Err(invalid_reply());
    }
    Ok(())
}

pub const PASSWORD_HEADER: &[u8] = b"v1 password\n";
pub const MAX_PASSWORD: usize = 128;

/// Replace the enrolled credential of the current Unix peer after verifying
/// its current password. Keep both byte slices private and clear them after use.
pub fn rotate_password(current: &[u8], replacement: &[u8]) -> io::Result<()> {
    if !valid_password(current) || !valid_password(replacement) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "use 14 to 128 printable ASCII characters",
        ));
    }
    let mut socket = control::connect(Duration::from_secs(20))?;
    socket.write_all(PASSWORD_HEADER)?;
    socket.write_all(&[current.len() as u8, replacement.len() as u8])?;
    socket.write_all(current)?;
    socket.write_all(replacement)?;
    if control::reply(socket)?.trim() != "OK v1 accepted" {
        return Err(invalid_reply());
    }
    Ok(())
}

pub fn valid_password(password: &[u8]) -> bool {
    (14..=MAX_PASSWORD).contains(&password.len())
        && password.iter().all(|byte| (b' '..=b'~').contains(byte))
}
