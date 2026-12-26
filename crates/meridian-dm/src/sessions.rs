//! The desktops a session can be, as display managers find them: the
//! desktop files in `wayland-sessions` under the data directories.

use std::{fs, path::PathBuf};

use crate::{desktops_picked::read_regular_bytes, protocol::Session};

// Session .desktop entries are short key files; 64 KiB bounds root scans.
const MAX_SESSION_ENTRY_BYTES: u64 = 64 * 1024;

/// A desktop to start a session as.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Desktop {
    pub id: String,
    pub name: String,
    /// The command line that starts it.
    pub exec: String,
    /// What `XDG_CURRENT_DESKTOP` names it, when it says.
    pub desktop_names: Option<String>,
}

impl Desktop {
    pub fn session(&self) -> Session {
        Session {
            id: self.id.clone(),
            name: self.name.clone(),
        }
    }
}

/// The desktops in `directories`, by name; a file in an earlier directory
/// hides one of the same name in a later one. `installed` says whether a
/// program named by `TryExec` is there.
pub fn find(directories: &[PathBuf], installed: impl Fn(&str) -> bool) -> Vec<Desktop> {
    let mut seen = Vec::new();
    let mut found = Vec::new();
    for directory in directories {
        let Ok(entries) = fs::read_dir(directory) else {
            continue;
        };
        let mut files: Vec<PathBuf> = entries
            .filter_map(|entry| Some(entry.ok()?.path()))
            .filter(|path| {
                path.extension()
                    .is_some_and(|extension| extension == "desktop")
            })
            .collect();
        files.sort();
        for file in files {
            let Some(id) = file.file_stem().and_then(|stem| stem.to_str()) else {
                continue;
            };
            if seen.iter().any(|seen| seen == id) {
                continue;
            }
            seen.push(id.to_owned());
            let Ok(bytes) = read_regular_bytes(&file, MAX_SESSION_ENTRY_BYTES) else {
                continue;
            };
            let Ok(text) = String::from_utf8(bytes) else {
                continue;
            };
            if let Some(desktop) = parse(id, &text, &installed) {
                found.push(desktop);
            }
        }
    }
    found.sort_by_key(|desktop| desktop.name.to_lowercase());
    found
}

fn parse(id: &str, text: &str, installed: &impl Fn(&str) -> bool) -> Option<Desktop> {
    let mut in_entry = false;
    let (mut name, mut exec, mut try_exec, mut desktop_names) = (None, None, None, None);
    let mut hidden = false;
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            in_entry = line == "[Desktop Entry]";
            continue;
        }
        let Some((key, value)) = line.split_once('=').filter(|_| in_entry) else {
            continue;
        };
        let value = value.trim().to_owned();
        match key.trim() {
            "Name" => name = Some(value),
            "Exec" => exec = Some(value),
            "TryExec" => try_exec = Some(value),
            "DesktopNames" => desktop_names = Some(value.trim_end_matches(';').to_owned()),
            "Hidden" | "NoDisplay" => hidden |= value == "true",
            _ => {}
        }
    }
    if hidden || try_exec.is_some_and(|program| !installed(&program)) {
        return None;
    }
    Some(Desktop {
        id: id.to_owned(),
        name: name?,
        exec: exec.filter(|exec| !exec.is_empty())?,
        desktop_names,
    })
}

#[cfg(test)]
mod tests;
