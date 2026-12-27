//! The user's folders: the home folder, the folders for data, settings
//! and caches, and those for documents, downloads, pictures and the like
//! as `user-dirs.dirs` names them.

use std::{
    fs,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::{Mutex, PoisonError},
};

/// One of the user's folders `user-dirs.dirs` names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Folder {
    Desktop,
    Documents,
    Downloads,
    Music,
    Pictures,
    PublicShare,
    Templates,
    Videos,
}

impl Folder {
    const ALL: [Self; 8] = [
        Self::Desktop,
        Self::Documents,
        Self::Downloads,
        Self::Music,
        Self::Pictures,
        Self::PublicShare,
        Self::Templates,
        Self::Videos,
    ];

    fn index(self) -> usize {
        match self {
            Self::Desktop => 0,
            Self::Documents => 1,
            Self::Downloads => 2,
            Self::Music => 3,
            Self::Pictures => 4,
            Self::PublicShare => 5,
            Self::Templates => 6,
            Self::Videos => 7,
        }
    }

    fn key(self) -> &'static str {
        match self {
            Self::Desktop => "XDG_DESKTOP_DIR",
            Self::Documents => "XDG_DOCUMENTS_DIR",
            Self::Downloads => "XDG_DOWNLOAD_DIR",
            Self::Music => "XDG_MUSIC_DIR",
            Self::Pictures => "XDG_PICTURES_DIR",
            Self::PublicShare => "XDG_PUBLICSHARE_DIR",
            Self::Templates => "XDG_TEMPLATES_DIR",
            Self::Videos => "XDG_VIDEOS_DIR",
        }
    }

    /// Its icon in the icon theme.
    pub fn icon(self) -> &'static str {
        match self {
            Self::Desktop => "user-desktop",
            Self::Documents => "folder-documents",
            Self::Downloads => "folder-download",
            Self::Music => "folder-music",
            Self::Pictures => "folder-pictures",
            Self::PublicShare => "folder-publicshare",
            Self::Templates => "folder-templates",
            Self::Videos => "folder-videos",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct FileStamp {
    dev: u64,
    ino: u64,
    mtime: (i64, i64),
    ctime: (i64, i64),
    len: u64,
}

struct CachedDirs {
    config: PathBuf,
    home: PathBuf,
    stamp: Option<FileStamp>,
    folders: [Option<PathBuf>; 8],
}

static CACHE: Mutex<Option<CachedDirs>> = Mutex::new(None);

/// Upper bound on `user-dirs.dirs`, well above the eight XDG user directory lines.
const MAX_USER_DIRS_BYTES: u64 = 64 * 1024;

fn open_regular_user_dirs(path: &Path) -> Option<(fs::File, FileStamp)> {
    use std::os::unix::fs::OpenOptionsExt;

    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(rustix::fs::OFlags::NONBLOCK.bits().cast_signed())
        .open(path)
        .ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.len() > MAX_USER_DIRS_BYTES {
        return None;
    }
    let stamp = FileStamp {
        dev: meta.dev(),
        ino: meta.ino(),
        mtime: (meta.mtime(), meta.mtime_nsec()),
        ctime: (meta.ctime(), meta.ctime_nsec()),
        len: meta.len(),
    };
    Some((file, stamp))
}

fn read_bounded_user_dirs(file: fs::File) -> String {
    use std::io::Read;

    let mut bytes = Vec::new();
    if file
        .take(MAX_USER_DIRS_BYTES + 1)
        .read_to_end(&mut bytes)
        .is_err()
    {
        return String::new();
    }
    if bytes.len() as u64 > MAX_USER_DIRS_BYTES {
        return String::new();
    }
    String::from_utf8(bytes).unwrap_or_default()
}

fn with_cached_reader<R>(
    config: &Path,
    home: &Path,
    read: impl FnOnce(fs::File) -> String,
    f: impl FnOnce(&[Option<PathBuf>; 8]) -> R,
) -> R {
    let opened = open_regular_user_dirs(config);
    let stamp = opened.as_ref().map(|(_, stamp)| *stamp);
    let mut cache = CACHE.lock().unwrap_or_else(PoisonError::into_inner);
    let fresh = cache.as_ref().is_some_and(|cached| {
        cached.config == config && cached.home == home && cached.stamp == stamp
    });
    if !fresh {
        let named = opened.map(|(file, _)| read(file)).unwrap_or_default();
        let folders = Folder::ALL.map(|folder| folder_in(&named, folder, home));
        *cache = Some(CachedDirs {
            config: config.to_path_buf(),
            home: home.to_path_buf(),
            stamp,
            folders,
        });
    }
    f(&cache.as_ref().expect("populated above").folders)
}

fn with_cached<R>(config: &Path, home: &Path, f: impl FnOnce(&[Option<PathBuf>; 8]) -> R) -> R {
    with_cached_reader(config, home, read_bounded_user_dirs, f)
}

/// Where the user's `folder` is, if they have one.
pub fn folder(folder: Folder) -> Option<PathBuf> {
    let config = meridian_dirs::config_home().join("user-dirs.dirs");
    let home = meridian_dirs::home();
    with_cached(&config, &home, |folders| folders[folder.index()].clone())
}

fn folder_in(named: &str, folder: Folder, home: &Path) -> Option<PathBuf> {
    let value = named.lines().rev().find_map(|line| {
        let trimmed = line.trim();
        if trimmed.starts_with('#') {
            return None;
        }
        let (key, value) = trimmed.split_once('=')?;
        (key.trim() == folder.key()).then(|| unquote(value.trim()))
    });
    match value {
        Some(value) => resolve_user_dir(&value, home),
        None => (folder == Folder::Desktop).then(|| home.join("Desktop")),
    }
}

fn resolve_user_dir(value: &str, home: &Path) -> Option<PathBuf> {
    if let Some(rest) = value.strip_prefix("$HOME") {
        let sub = rest.strip_prefix('/')?;
        let trimmed = sub.trim_start_matches('/');
        if trimmed.is_empty() {
            return None;
        }
        return Some(home.join(trimmed));
    }
    if value.starts_with('/') {
        let path = PathBuf::from(value);
        return (path != home).then_some(path);
    }
    None
}

fn unquote(value: &str) -> String {
    let inner = value
        .strip_prefix('"')
        .and_then(|value| value.strip_suffix('"'))
        .unwrap_or(value);
    let mut unquoted = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(char) = chars.next() {
        if char == '\\'
            && let Some(escaped) = chars.next()
        {
            unquoted.push(escaped);
        } else {
            unquoted.push(char);
        }
    }
    unquoted
}

/// The icon of `path` when it is the home folder or one of the user's
/// folders.
pub fn icon_of(path: &Path) -> Option<&'static str> {
    let home = meridian_dirs::home();
    if path == home {
        return Some("user-home");
    }
    let config = meridian_dirs::config_home().join("user-dirs.dirs");
    with_cached(&config, &home, |folders| {
        Folder::ALL
            .into_iter()
            .find(|known| folders[known.index()].as_deref() == Some(path))
            .map(Folder::icon)
    })
}

#[cfg(test)]
mod tests;
