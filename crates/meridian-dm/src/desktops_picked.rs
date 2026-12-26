//! The desktop each person last started from the login screen, which the
//! login screen picks for them the next time. mdm keeps it in a file of its
//! own; nothing of it comes from the people's homes.

use std::{
    collections::BTreeMap,
    fs::OpenOptions,
    io::{self, Read},
    os::unix::fs::OpenOptionsExt,
    path::Path,
};

use meridian_files::{WriteOptions, write_whole};

// Per-user desktop picks map stays small; 64 KiB bounds root-level reads.
const MAX_PICKED_BYTES: u64 = 64 * 1024;

/// Desktop ids by user name.
pub type Picked = BTreeMap<String, String>;

pub(crate) fn read_regular_bytes(path: &Path, limit: u64) -> io::Result<Vec<u8>> {
    // O_NONBLOCK prevents FIFOs from blocking mdm in open(2).
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{} is not a regular file", path.display()),
        ));
    }
    if metadata.len() > limit {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{} exceeds {limit} bytes", path.display()),
        ));
    }
    let mut bytes = Vec::new();
    file.take(limit.saturating_add(1)).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{} exceeds {limit} bytes", path.display()),
        ));
    }
    Ok(bytes)
}

/// What `file` holds, or nothing where it cannot be read.
pub fn read(file: &Path) -> Picked {
    read_regular_bytes(file, MAX_PICKED_BYTES)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

/// Notes in `file` that `user` started the desktop `session`, replacing the
/// file whole so that it is never left half written.
///
/// # Errors
/// When the file cannot be written.
pub fn remember(file: &Path, user: &str, session: &str) -> io::Result<()> {
    let mut picked = read(file);
    if picked.get(user).is_some_and(|known| known == session) {
        return Ok(());
    }
    picked.insert(user.to_owned(), session.to_owned());
    write_whole(
        file,
        &serde_json::to_vec(&picked)?,
        WriteOptions::DEFAULT_SYNCED,
    )
}

#[cfg(test)]
pub(crate) mod tests;
