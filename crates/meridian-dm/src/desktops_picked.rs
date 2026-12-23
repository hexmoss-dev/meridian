//! The desktop each person last started from the login screen, which the
//! login screen picks for them the next time. mdm keeps it in a file of its
//! own; nothing of it comes from the people's homes.

use std::{collections::BTreeMap, fs, io, path::Path};

use meridian_files::{WriteOptions, write_whole};

/// Desktop ids by user name.
pub type Picked = BTreeMap<String, String>;

/// What `file` holds, or nothing where it cannot be read.
pub fn read(file: &Path) -> Picked {
    fs::read(file)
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
mod tests;
