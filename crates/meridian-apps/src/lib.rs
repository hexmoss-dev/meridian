//! The names and icons of apps, kept as they are come across, for Settings
//! to show an app it lists by id, as Screen Time and Notifications do,
//! after the app is removed: a keyfile and a copy of the icon each, in the
//! user's cache.

use std::{
    collections::HashSet,
    io::{self, Read as _},
    os::unix::fs::OpenOptionsExt as _,
    path::{Path, PathBuf},
    sync::{
        LazyLock, Mutex, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
};

use meridian_desktop::{DesktopEntry, Icon, KeyFile};

const GROUP: &str = "App";
/// The size the icon is looked up at, for one of its larger files.
const ICON_SIZE: u32 = 64;
/// Caps copied app icon files so special files or huge assets cannot fill the cache.
const MAX_ICON_BYTES: u64 = 16 * 1024 * 1024;

static WRITING: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Default::default);

struct InFlight(String);

impl InFlight {
    fn start(file: &str) -> Option<Self> {
        let mut writing = WRITING.lock().unwrap_or_else(PoisonError::into_inner);
        writing
            .insert(file.to_owned())
            .then(|| Self(file.to_owned()))
    }
}

impl Drop for InFlight {
    fn drop(&mut self) {
        let mut writing = WRITING.lock().unwrap_or_else(PoisonError::into_inner);
        writing.remove(&self.0);
    }
}

/// An app's name and icon, as they were kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Kept {
    pub name: String,
    pub icon: Option<PathBuf>,
    from: Option<PathBuf>,
}

/// Keeps the name and icon of `app` under `id`, the id it is listed by,
/// unless they are kept already, the icon as it is now. The lookup and
/// writes run on a worker thread.
pub fn keep(id: &str, app: &DesktopEntry) {
    let Some(file) = file_name(id) else {
        return;
    };
    let Some(guard) = InFlight::start(&file) else {
        return;
    };
    let name = app.name();
    let icon = app.icon();
    meridian_loop::spawn_off_thread(move || {
        keep_in(&folder(), &file, &name, icon);
        drop(guard);
    });
}

fn keep_in(dir: &Path, file: &str, name: &str, icon: Option<Icon>) {
    let icon = icon.and_then(icon_file);
    if read(dir, file).is_some_and(|kept| kept.name == name && kept.is_of(icon.as_deref())) {
        return;
    }
    if let Err(error) = write(dir, file, name, icon.as_deref()) {
        tracing::warn!("cannot keep the name and icon of {file}: {error}");
    }
}

impl Kept {
    fn is_of(&self, icon: Option<&Path>) -> bool {
        let modified = |path: &Path| path.metadata().and_then(|file| file.modified()).ok();
        self.from.as_deref() == icon
            && match (icon, &self.icon) {
                (None, _) => true,
                (Some(from), Some(copy)) => modified(from) <= modified(copy),
                (Some(_), None) => false,
            }
    }
}

/// The name and icon kept under `id`.
pub fn kept(id: &str) -> Option<Kept> {
    read(&folder(), &file_name(id)?)
}

fn folder() -> PathBuf {
    meridian_dirs::cache_home().join("meridian").join("apps")
}

fn file_name(id: &str) -> Option<String> {
    let id = id.trim_end_matches(".desktop");
    (!id.is_empty() && !id.starts_with('.') && !id.contains('/')).then(|| id.to_owned())
}

fn icon_file(icon: Icon) -> Option<PathBuf> {
    match icon {
        Icon::File(path) => Some(path),
        Icon::Named(name) => meridian_icons::IconTheme::cached(&theme_name())
            .find_first(&[name], ICON_SIZE, 1)
            .map(|(_, file)| file),
    }
}

/// The icon theme the session has.
pub fn theme_name() -> String {
    meridian_config::Store::desktop()
        .get::<meridian_config::groups::Themes>()
        .icons
}

fn write(folder: &Path, file: &str, name: &str, icon: Option<&Path>) -> std::io::Result<()> {
    std::fs::create_dir_all(folder)?;
    let previous_icon = read(folder, file).and_then(|kept| kept.icon);
    let mut keyfile = KeyFile::new();
    keyfile.set_string(GROUP, "Name", name);
    let new_copy = if let Some(icon) = icon {
        let extension = icon
            .extension()
            .and_then(|extension| extension.to_str())
            .filter(|extension| !extension.is_empty() && !extension.contains(['/', '\\', '\0']))
            .unwrap_or("png");
        let copy = folder.join(format!("{file}.{extension}"));
        copy_atomically(icon, folder, file, &copy)?;
        keyfile.set_string(GROUP, "Icon", &copy.to_string_lossy());
        keyfile.set_string(GROUP, "From", &icon.to_string_lossy());
        Some(copy)
    } else {
        None
    };
    keyfile.save(&folder.join(format!("{file}.ini")))?;
    if let Some(old) = previous_icon
        && Some(old.as_path()) != new_copy.as_deref()
        && old.parent() == Some(folder)
    {
        let _ = std::fs::remove_file(&old);
    }
    Ok(())
}

fn copy_atomically(from: &Path, folder: &Path, file: &str, to: &Path) -> std::io::Result<()> {
    static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);
    // O_NONBLOCK prevents FIFOs from hanging the worker thread in open(2).
    let source = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(rustix::fs::OFlags::NONBLOCK.bits().cast_signed())
        .open(from)?;
    let metadata = source.metadata()?;
    if !metadata.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "icon path is not a regular file",
        ));
    }
    if metadata.len() > MAX_ICON_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "icon exceeds size limit",
        ));
    }
    let temp = folder.join(format!(
        ".{file}.{}.{}.tmp",
        std::process::id(),
        NEXT_TEMP.fetch_add(1, Ordering::Relaxed)
    ));
    let mut dest = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)?;
    let mut limited = source.take(MAX_ICON_BYTES + 1);
    let copied = io::copy(&mut limited, &mut dest);
    drop(dest);
    let finish = copied.and_then(|bytes| {
        if bytes > MAX_ICON_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "icon exceeds size limit",
            ));
        }
        std::fs::rename(&temp, to)
    });
    if let Err(error) = finish {
        let _ = std::fs::remove_file(&temp);
        return Err(error);
    }
    Ok(())
}

fn read(folder: &Path, file: &str) -> Option<Kept> {
    let keyfile = KeyFile::load(&folder.join(format!("{file}.ini"))).ok()?;
    Some(Kept {
        name: keyfile.string(GROUP, "Name")?,
        icon: keyfile
            .string(GROUP, "Icon")
            .map(PathBuf::from)
            .filter(|icon| icon.is_file()),
        from: keyfile.string(GROUP, "From").map(PathBuf::from),
    })
}

#[cfg(test)]
mod tests;
