//! The apps installed: desktop entries in the `applications` folders of
//! the data folders, the user's first.

use std::{
    collections::HashSet,
    io,
    mem::MaybeUninit,
    os::fd::{AsFd, BorrowedFd, OwnedFd},
    path::{Path, PathBuf},
};

use rustix::fs::inotify::{self, CreateFlags, ReadFlags, WatchFlags};

use crate::DesktopEntry;

/// The folders desktop entries are in, the user's first.
pub fn application_folders() -> Vec<PathBuf> {
    meridian_dirs::data_folders()
        .into_iter()
        .map(|folder| folder.join("applications"))
        .collect()
}

/// Every app installed: each desktop entry of type Application, by its id
/// the first of the folders has, those taken away with `Hidden` left out.
/// Those not to be listed (`NoDisplay`, other desktops) are in, for
/// [`DesktopEntry::shows`] to tell.
pub fn all() -> Vec<DesktopEntry> {
    all_in(&application_folders())
}

/// [`all`] from `folders`, the first winning for an id.
pub fn all_in(folders: &[PathBuf]) -> Vec<DesktopEntry> {
    let mut seen = HashSet::new();
    let mut apps = Vec::new();
    for folder in folders {
        let mut files = Vec::new();
        let mut visited = HashSet::new();
        entry_files(folder, folder, 0, &mut visited, &mut files);
        files.sort();
        for (id, path) in files {
            if !seen.insert(id.clone()) {
                continue;
            }
            if let Some(entry) = DesktopEntry::load(id, &path).filter(is_app) {
                apps.push(entry);
            }
        }
    }
    apps
}

/// The app with the desktop file id `id`, if it is installed.
pub fn find(id: &str) -> Option<DesktopEntry> {
    find_in(&application_folders(), id)
}

/// [`find`] in `folders`. An id is the path below a folder with each '/'
/// made a '-', so one holding a '/' is no id, and would reach outside.
pub fn find_in(folders: &[PathBuf], id: &str) -> Option<DesktopEntry> {
    if id.contains('/') {
        return None;
    }
    let id = if id.ends_with(".desktop") {
        id.to_owned()
    } else {
        format!("{id}.desktop")
    };
    folders
        .iter()
        .find_map(|folder| {
            path_of_id(folder, &id).map(|path| DesktopEntry::load(id.clone(), &path))
        })
        .flatten()
        .filter(is_app)
}

fn is_app(entry: &DesktopEntry) -> bool {
    entry.kind().as_deref() == Some("Application")
        && !entry.hidden()
        && (entry.exec().is_some() || entry.dbus_activatable())
}

fn find_preferred(
    entries: &[DesktopEntry],
    predicate: impl Fn(&DesktopEntry) -> bool,
) -> Option<&DesktopEntry> {
    let mut hidden_match = None;
    for entry in entries {
        if !predicate(entry) {
            continue;
        }
        if !entry.no_display() {
            return Some(entry);
        }
        hidden_match.get_or_insert(entry);
    }
    hidden_match
}

/// Matches an installed desktop entry by desktop id, `StartupWMClass`,
/// last reverse-DNS segment, or `Exec` program basename.
pub fn match_id<'a>(entries: &'a [DesktopEntry], id: &str) -> Option<&'a DesktopEntry> {
    let trimmed = id.trim();
    let bare = trimmed.strip_suffix(".desktop").unwrap_or(trimmed);
    if bare.is_empty() {
        return None;
    }
    find_preferred(entries, |entry| entry.app_id() == bare)
        .or_else(|| find_preferred(entries, |entry| entry.app_id().eq_ignore_ascii_case(bare)))
        .or_else(|| {
            find_preferred(entries, |entry| {
                entry
                    .startup_wm_class()
                    .is_some_and(|class| class.eq_ignore_ascii_case(bare))
            })
        })
        .or_else(|| {
            find_preferred(entries, |entry| {
                entry
                    .app_id()
                    .rsplit('.')
                    .next()
                    .is_some_and(|last| last.eq_ignore_ascii_case(bare))
            })
        })
        .or_else(|| {
            find_preferred(entries, |entry| {
                entry
                    .program()
                    .as_deref()
                    .and_then(|program| program.rsplit('/').next())
                    .is_some_and(|program| program.eq_ignore_ascii_case(bare))
            })
        })
}

/// Matches an installed desktop entry for an audio stream from its `app_id`
/// (portal id, application id, or process binary) and fallback `name`.
pub fn match_stream<'a>(
    entries: &'a [DesktopEntry],
    app_id: &str,
    name: &str,
) -> Option<&'a DesktopEntry> {
    match_id(entries, app_id)
        .or_else(|| match_id(entries, name))
        .or_else(|| {
            let trimmed = name.trim();
            if trimmed.is_empty() {
                return None;
            }
            find_preferred(entries, |entry| {
                entry.name().eq_ignore_ascii_case(trimmed)
                    || entry
                        .string("Name")
                        .is_some_and(|default_name| default_name.eq_ignore_ascii_case(trimmed))
            })
        })
}

/// Returns the localized desktop entry name when non-empty, else `fallback`.
pub fn stream_label(entry: Option<&DesktopEntry>, fallback: &str) -> String {
    entry
        .map(DesktopEntry::name)
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| fallback.to_owned())
}

fn path_of_id(folder: &Path, id: &str) -> Option<PathBuf> {
    path_of_id_at(folder, id, 0)
}

fn path_of_id_at(folder: &Path, id: &str, depth: usize) -> Option<PathBuf> {
    if depth > MAX_DEPTH || id.contains('/') {
        return None;
    }
    let direct = folder.join(id);
    if direct.is_file() {
        return Some(direct);
    }
    for (idx, _) in id.match_indices('-') {
        let first = &id[..idx];
        let rest = &id[idx + 1..];
        if matches!(first, "" | "." | "..") || rest.is_empty() {
            continue;
        }
        let below = folder.join(first);
        if below.is_dir()
            && let Some(found) = path_of_id_at(&below, rest, depth + 1)
        {
            return Some(found);
        }
    }
    None
}

// Caps recursion depth in nested application folders.
const MAX_DEPTH: usize = 16;

fn entry_files(
    root: &Path,
    folder: &Path,
    depth: usize,
    visited: &mut HashSet<(u64, u64)>,
    files: &mut Vec<(String, PathBuf)>,
) {
    use std::os::unix::fs::MetadataExt as _;
    if depth > MAX_DEPTH {
        return;
    }
    let Ok(meta) = std::fs::metadata(folder) else {
        return;
    };
    if !meta.is_dir() || !visited.insert((meta.dev(), meta.ino())) {
        return;
    }
    let Ok(read) = std::fs::read_dir(folder) else {
        return;
    };
    for entry in read.flatten() {
        let path = entry.path();
        if path.is_dir() {
            entry_files(root, &path, depth + 1, visited, files);
        } else if path
            .extension()
            .is_some_and(|extension| extension == "desktop")
            && let Ok(relative) = path.strip_prefix(root)
        {
            let id = relative.to_string_lossy().replace('/', "-");
            files.push((id, path));
        }
    }
}

/// Tells when an app is installed, removed or changed. Its file
/// descriptor turns readable then: a loop polls it and calls
/// [`Watcher::changed`].
pub struct Watcher {
    fd: OwnedFd,
    folders: Vec<PathBuf>,
}

const CHANGES: WatchFlags = WatchFlags::CLOSE_WRITE
    .union(WatchFlags::MOVED_TO)
    .union(WatchFlags::MOVED_FROM)
    .union(WatchFlags::CREATE)
    .union(WatchFlags::DELETE)
    .union(WatchFlags::DELETE_SELF)
    .union(WatchFlags::MOVE_SELF);

impl Watcher {
    /// Watches the application folders.
    ///
    /// # Errors
    /// When inotify cannot be had.
    pub fn new() -> io::Result<Self> {
        Self::of(application_folders())
    }

    /// Watches `folders`, and for each not there yet the nearest folder
    /// above it that is, so one made later is watched from then on.
    ///
    /// # Errors
    /// When inotify cannot be had.
    pub fn of(folders: Vec<PathBuf>) -> io::Result<Self> {
        let fd = inotify::init(CreateFlags::CLOEXEC | CreateFlags::NONBLOCK)?;
        let watcher = Self { fd, folders };
        watcher.watch();
        Ok(watcher)
    }

    fn watch(&self) {
        let mut seen = HashSet::new();
        for folder in &self.folders {
            if folder.is_dir() {
                watch_below(&self.fd, folder, 0, &mut seen);
            } else if let Some(above) = folder.ancestors().find(|above| above.is_dir()) {
                let _ = inotify::add_watch(&self.fd, above, CHANGES);
            }
        }
    }

    /// Whether anything changed since it was last asked.
    pub fn changed(&mut self) -> bool {
        let mut buffer = [MaybeUninit::<u8>::uninit(); 4096];
        let mut reader = inotify::Reader::new(&self.fd, &mut buffer);
        let mut changed = false;
        let mut rewatch = false;
        loop {
            let event = match reader.next() {
                Ok(event) => event,
                Err(rustix::io::Errno::INTR) => continue,
                Err(_) => break,
            };
            let flags = event.events();
            let structural = flags.intersects(
                ReadFlags::ISDIR
                    | ReadFlags::DELETE_SELF
                    | ReadFlags::MOVE_SELF
                    | ReadFlags::QUEUE_OVERFLOW
                    | ReadFlags::IGNORED,
            );
            let desktop = event
                .file_name()
                .is_none_or(|name| name.to_bytes().ends_with(b".desktop"));
            if structural {
                changed = true;
                rewatch = true;
            } else if desktop {
                changed = true;
            }
        }
        if rewatch {
            // Folders made since are watched too; a watch added twice is
            // the same watch.
            self.watch();
        }
        changed
    }
}

// Prevents runaway recursion or watch-exhaustion on deep desktop directories.
const MAX_WATCH_DEPTH: usize = 16;

fn watch_below(fd: &OwnedFd, folder: &Path, depth: usize, seen: &mut HashSet<(u64, u64)>) {
    use std::os::unix::fs::MetadataExt;
    if depth >= MAX_WATCH_DEPTH {
        return;
    }
    let Ok(meta) = std::fs::metadata(folder) else {
        return;
    };
    if !seen.insert((meta.dev(), meta.ino())) {
        return;
    }
    if inotify::add_watch(fd, folder, CHANGES).is_err() {
        return;
    }
    let Ok(read) = std::fs::read_dir(folder) else {
        return;
    };
    for entry in read.flatten() {
        if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            watch_below(fd, &entry.path(), depth + 1, seen);
        }
    }
}

impl AsFd for Watcher {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.fd.as_fd()
    }
}

#[cfg(test)]
mod tests;
