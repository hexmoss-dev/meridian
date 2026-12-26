//! The terminal apps with `Terminal=true` run in, as the xdg-terminal-exec
//! specification has it: `xdg-terminals.list` files name the ones wanted,
//! first to last.

use std::path::PathBuf;

use crate::{DesktopEntry, defaults::config_folders, entry::current_desktops};

const LIST: &str = "xdg-terminals.list";
// Bounds terminal preference lists so malformed files cannot exhaust memory.
const MAX_TERMINAL_LIST_BYTES: u64 = 64 * 1024;

/// The lists that may name terminals, the one that decides first: the
/// config folders, then the data folders' `xdg-terminal-exec`, each with
/// the lists of the desktops the session is first.
pub fn lists() -> Vec<PathBuf> {
    let names: Vec<String> = current_desktops()
        .iter()
        .map(|desktop| format!("{}-{LIST}", desktop.to_lowercase()))
        .chain([LIST.to_owned()])
        .collect();
    config_folders()
        .into_iter()
        .chain(
            meridian_dirs::data_folders()
                .into_iter()
                .map(|folder| folder.join("xdg-terminal-exec")),
        )
        .flat_map(|folder| {
            names
                .iter()
                .map(move |name| folder.join(name))
                .collect::<Vec<_>>()
        })
        .collect()
}

/// Whether `app` is a terminal.
pub fn is_terminal(app: &DesktopEntry) -> bool {
    app.categories()
        .iter()
        .any(|category| category == "TerminalEmulator")
}

/// The terminal to run in: the first installed one a list names, each
/// list in turn, those it marks `-` passed over; else the first of
/// `fallbacks` installed; else any terminal shown.
pub fn preferred<'a>(apps: &'a [DesktopEntry], fallbacks: &[&str]) -> Option<&'a DesktopEntry> {
    preferred_in(&lists(), apps, fallbacks)
}

/// [`preferred`] by the lists at `lists`.
pub fn preferred_in<'a>(
    lists: &[PathBuf],
    apps: &'a [DesktopEntry],
    fallbacks: &[&str],
) -> Option<&'a DesktopEntry> {
    let installed = |id: &str| apps.iter().find(|app| app.id() == id && is_terminal(app));
    let mut excluded: Vec<String> = Vec::new();
    for list in lists {
        let Ok(text) = meridian_files::read_text_bounded(list, MAX_TERMINAL_LIST_BYTES) else {
            continue;
        };
        for line in text.lines().map(str::trim) {
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Some(id) = line.strip_prefix('-') {
                excluded.push(id.to_owned());
                continue;
            }
            // An entry may name one of its actions after a colon.
            let named = line.trim_start_matches('+');
            let id = named.split_once(':').map_or(named, |(id, _)| id);
            if !excluded.iter().any(|excluded| excluded == id)
                && let Some(terminal) = installed(id)
            {
                return Some(terminal);
            }
        }
    }
    let allowed = |id: &str| !excluded.iter().any(|excluded| excluded == id);
    fallbacks
        .iter()
        .copied()
        .filter(|id| allowed(id))
        .find_map(installed)
        .or_else(|| {
            apps.iter()
                .find(|app| is_terminal(app) && allowed(app.id()) && app.shows())
        })
}

/// The argument a terminal takes before the command it is to run:
/// its `X-TerminalArgExec`, else `-e`.
pub fn exec_argument(terminal: &DesktopEntry) -> String {
    terminal
        .string("X-TerminalArgExec")
        .unwrap_or_else(|| "-e".to_owned())
}

/// The command line that runs `command` in `terminal`.
pub fn wrap(terminal: &DesktopEntry, command: &[String]) -> Option<Vec<String>> {
    let mut wrapped = terminal.commands(&[])?.into_iter().next()?;
    let argument = exec_argument(terminal);
    if !argument.is_empty() {
        wrapped.push(argument);
    }
    wrapped.extend(command.iter().cloned());
    Some(wrapped)
}

/// Puts `id` first in the person's own list.
///
/// # Errors
/// When the list cannot be written.
pub fn set_preferred(id: &str) -> std::io::Result<()> {
    let path = config_folders()
        .into_iter()
        .next()
        .ok_or_else(|| std::io::Error::other("no config folder"))?
        .join(LIST);
    set_preferred_in(&path, id)
}

/// [`set_preferred`] in the list at `path`.
///
/// # Errors
/// When the list cannot be written.
pub fn set_preferred_in(path: &std::path::Path, id: &str) -> std::io::Result<()> {
    let text = match meridian_files::read_text_bounded(path, MAX_TERMINAL_LIST_BYTES) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(error),
    };
    let mut lines: Vec<&str> = text
        .lines()
        .filter(|line| {
            let named = line.trim().trim_start_matches(['+', '-']);
            named.split_once(':').map_or(named, |(named, _)| named) != id
        })
        .collect();
    lines.insert(0, id);
    meridian_files::write_whole(
        path,
        (lines.join("\n") + "\n").as_bytes(),
        meridian_files::WriteOptions::DEFAULT_SYNCED,
    )
}

#[cfg(test)]
mod tests;
