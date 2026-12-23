//! What the login screen and mdm say to each other over mdm's socket: one
//! JSON object a line, the login screen asking and mdm answering.

use std::io::{self, BufRead, Read, Write};

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use zeroize::Zeroizing;

/// Where the login screen finds mdm's socket.
pub const SOCKET_VARIABLE: &str = "MERIDIAN_DM_SOCKET";
/// Where a session finds the terminal the login screen is on, to go back
/// to as it ends.
pub const LOGIN_VT_VARIABLE: &str = "MERIDIAN_DM_LOGIN_VT";
/// The longest protocol line accepted in bytes: far above any login or PIN
/// request, keeping an unprivileged peer from growing memory without bound.
pub const MAX_LINE_BYTES: usize = 4096;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Request {
    /// The people who can log in.
    Users,
    /// The desktops a session can be.
    Sessions,
    /// Starts logging `user` in; mdm asks for what it needs with prompts.
    LogIn { user: String },
    /// What the last prompt asked for.
    Answer { text: String },
    /// Gives up on the login going on.
    Cancel,
    /// Starts the session of the user just logged in, as the desktop of
    /// that id.
    Start { session: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reply {
    Users {
        users: Vec<User>,
    },
    Sessions {
        sessions: Vec<Session>,
    },
    /// A question to answer, hidden as it is typed when `secret`.
    Prompt {
        text: String,
        secret: bool,
    },
    /// Something to show, an error or not.
    Message {
        text: String,
        error: bool,
    },
    Authenticated,
    /// The login failed, and why.
    Refused {
        text: String,
    },
    /// The session is starting: the login screen is done.
    Started,
    /// A request that could not be done.
    Failed {
        text: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct User {
    pub name: String,
    /// Their full name, when they have one.
    pub real_name: Option<String>,
    /// The path of their picture, when they have one.
    pub icon: Option<String>,
    /// The id of the desktop they last started, when they have.
    #[serde(default)]
    pub last_session: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Session {
    /// The name of its desktop file, without `.desktop`.
    pub id: String,
    pub name: String,
}

/// Writes `message` as a line.
///
/// # Errors
/// When the other end is gone.
pub fn send(to: &mut impl Write, message: &impl Serialize) -> io::Result<()> {
    let mut line = Zeroizing::new(serde_json::to_vec(message)?);
    line.push(b'\n');
    to.write_all(&line)?;
    to.flush()
}

/// Reads a line as a message; none once the other end has closed.
///
/// # Errors
/// When the line exceeds [`MAX_LINE_BYTES`], is no such message, or cannot
/// be read.
pub fn receive<T: DeserializeOwned>(from: &mut impl BufRead) -> io::Result<Option<T>> {
    // A password's answer passes through here.
    let mut bytes = Zeroizing::new(Vec::new());
    let limit = u64::try_from(MAX_LINE_BYTES).unwrap_or(u64::MAX);
    let read = from
        .take(limit.saturating_add(1))
        .read_until(b'\n', &mut bytes)?;
    if read == 0 {
        return Ok(None);
    }
    if bytes.len() > MAX_LINE_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "message exceeds line limit",
        ));
    }
    let line = std::str::from_utf8(&bytes)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    serde_json::from_str(line)
        .map(Some)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
}

#[cfg(test)]
mod tests;
