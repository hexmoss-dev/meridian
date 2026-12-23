//! The session's accent in the icons other apps draw from Meridian's theme.
//! Each of its icons with parts marked as the accent's is copied into the
//! session's runtime directory with those parts in the accent, under a base
//! the session puts first in the data directories it hands out, so that
//! apps find the copy before the installed icon. Apps read the theme's
//! files themselves, and cannot be told the accent another way.

use std::{
    collections::HashSet,
    ffi::OsStr,
    fs, io,
    path::{Path, PathBuf},
    sync::mpsc,
    time::SystemTime,
};

use meridian_files::{WriteOptions, write_whole};

use tracing::warn;

use crate::render::icon::accent_sheet;

const THEME: &str = "Meridian";

const DATA_DIRS: &str = "/usr/local/share:/usr/share";

/// The base the copies are under: `meridian` in the session's runtime
/// directory.
pub fn base() -> Option<PathBuf> {
    meridian_dirs::runtime_dir().map(|dir| dir.join("meridian"))
}

/// The data directories `dirs` names, the environment's default when none,
/// with `base` first and nowhere else.
pub fn with_base(base: &Path, dirs: Option<&str>) -> String {
    let base = base.to_string_lossy();
    let dirs = dirs.filter(|dirs| !dirs.is_empty()).unwrap_or(DATA_DIRS);
    std::iter::once(base.as_ref())
        .chain(
            dirs.split(':')
                .filter(|dir| !dir.is_empty() && *dir != base),
        )
        .collect::<Vec<_>>()
        .join(":")
}

/// The data directories `dirs` names, without `base`.
pub fn without_base(base: &Path, dirs: &str) -> String {
    let base = base.to_string_lossy();
    dirs.split(':')
        .filter(|dir| !dir.is_empty() && *dir != base)
        .collect::<Vec<_>>()
        .join(":")
}

/// The SVG `icon` with its parts marked as the accent's in `accent`: a
/// style sheet first in it, whose rules win over the colors the file
/// gives them. None when it is no SVG.
pub fn recoloured(icon: &str, accent: u32) -> Option<String> {
    let start = icon.find("<svg")?;
    let end = start + icon[start..].find('>')? + 1;
    Some(format!(
        "{}<style>{}</style>{}",
        &icon[..end],
        accent_sheet(accent),
        &icon[end..]
    ))
}

/// Copies the icons of the theme in `sources`, the first source to have an
/// icon giving it, that have parts marked as the accent's into `base`,
/// those parts in `accent`, in place of those copied before: how many.
/// The theme's folder under `base` is marked changed, for apps to look
/// again.
///
/// # Errors
/// When a copy cannot be written, or one copied before taken away.
pub fn copy(base: &Path, sources: &[PathBuf], accent: u32) -> io::Result<usize> {
    let theme = base.join("icons").join(THEME);
    let mut copied = HashSet::new();
    for source in sources {
        for file in svgs(source) {
            let Ok(relative) = file.strip_prefix(source) else {
                continue;
            };
            if copied.contains(relative) {
                continue;
            }
            let Ok(icon) = fs::read_to_string(&file) else {
                continue;
            };
            if !icon.contains("class=\"accent") {
                continue;
            }
            let Some(recoloured) = recoloured(&icon, accent) else {
                continue;
            };
            let target = theme.join(relative);
            // Whole or not at all, for an app reading it meanwhile.
            write_whole(&target, recoloured.as_bytes(), WriteOptions::DEFAULT)?;
            copied.insert(relative.to_owned());
        }
    }
    for file in svgs(&theme) {
        let kept = file
            .strip_prefix(&theme)
            .is_ok_and(|relative| copied.contains(relative));
        if !kept {
            fs::remove_file(&file)?;
        }
    }
    if theme.is_dir() {
        fs::File::open(&theme)?.set_modified(SystemTime::now())?;
    }
    Ok(copied.len())
}

fn svgs(folder: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut pending = vec![folder.to_owned()];
    while let Some(folder) = pending.pop() {
        let Ok(entries) = fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            match entry.file_type() {
                Ok(kind) if kind.is_dir() => pending.push(path),
                Ok(kind)
                    if (kind.is_file() || (kind.is_symlink() && path.is_file()))
                        && path.extension() == Some(OsStr::new("svg")) =>
                {
                    found.push(path);
                }
                _ => {}
            }
        }
    }
    found
}

fn installed(base: &Path) -> Vec<PathBuf> {
    meridian_dirs::data_dirs()
        .into_iter()
        .filter(|dir| dir != base)
        .map(|dir| dir.join("icons").join(THEME))
        .collect()
}

/// Keeps the copies in the session's accent, on a thread of its own that
/// copies for the last accent told when more came meanwhile.
#[derive(Debug, Default)]
pub struct AccentIcons {
    told: Option<u32>,
    sender: Option<mpsc::Sender<u32>>,
}

impl AccentIcons {
    /// Has the copies made in `accent`, `0xRRGGBB`, unless they are.
    pub fn follow(&mut self, accent: u32) {
        if self.told == Some(accent) {
            return;
        }
        let Some(base) = base() else {
            return;
        };
        self.told = Some(accent);
        if self
            .sender
            .as_ref()
            .is_some_and(|sender| sender.send(accent).is_ok())
        {
            return;
        }
        let (sender, told) = mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("accent icons".to_owned())
            .spawn(move || {
                let sources = installed(&base);
                while let Ok(mut accent) = told.recv() {
                    while let Ok(later) = told.try_recv() {
                        accent = later;
                    }
                    if let Err(error) = copy(&base, &sources, accent) {
                        warn!("cannot copy the theme's icons in the accent: {error}");
                    }
                }
            });
        match spawned {
            Ok(_) => {
                // The thread was just given the receiver.
                let _ = sender.send(accent);
                self.sender = Some(sender);
            }
            Err(error) => warn!("no thread copies the theme's icons in the accent: {error}"),
        }
    }
}

#[cfg(test)]
mod tests;
