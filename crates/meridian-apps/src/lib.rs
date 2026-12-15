//! The names and icons of apps, kept as they are come across, for Settings
//! to show an app it lists by id, as Screen Time and Notifications do,
//! after the app is removed: a keyfile and a copy of the icon each, in the
//! user's cache.

use std::{
    collections::HashSet,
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
    let mut keyfile = KeyFile::new();
    keyfile.set_string(GROUP, "Name", name);
    if let Some(icon) = icon {
        let extension = icon
            .extension()
            .and_then(|extension| extension.to_str())
            .filter(|extension| !extension.is_empty() && !extension.contains(['/', '\\', '\0']))
            .unwrap_or("png");
        let copy = folder.join(format!("{file}.{extension}"));
        copy_atomically(icon, folder, file, &copy)?;
        keyfile.set_string(GROUP, "Icon", &copy.to_string_lossy());
        keyfile.set_string(GROUP, "From", &icon.to_string_lossy());
    }
    keyfile.save(&folder.join(format!("{file}.ini")))
}

fn copy_atomically(from: &Path, folder: &Path, file: &str, to: &Path) -> std::io::Result<()> {
    static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);
    let mut source = std::fs::File::open(from)?;
    let temp = folder.join(format!(
        ".{file}.{}.{}.tmp",
        std::process::id(),
        NEXT_TEMP.fetch_add(1, Ordering::Relaxed)
    ));
    let mut dest = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)?;
    let written = std::io::copy(&mut source, &mut dest);
    drop(dest);
    if let Err(error) = written.and_then(|_| std::fs::rename(&temp, to)) {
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
mod tests {
    use super::*;

    #[test]
    fn a_name_and_icon_are_read_as_kept() {
        let folder = std::env::temp_dir().join(format!("meridian-apps-{}", std::process::id()));
        let icon = folder.join("source.svg");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(&icon, "<svg/>").unwrap();
        write(&folder, "org.example.Notes", "Notes", Some(&icon)).unwrap();
        std::fs::remove_file(&icon).unwrap();
        let kept = read(&folder, "org.example.Notes");
        write(&folder, "plain", "Plain", None).unwrap();
        let plain = read(&folder, "plain");
        std::fs::remove_dir_all(&folder).unwrap();
        assert_eq!(
            kept,
            Some(Kept {
                name: "Notes".to_owned(),
                icon: Some(folder.join("org.example.Notes.svg")),
                from: Some(icon),
            })
        );
        assert_eq!(plain.map(|plain| plain.icon), Some(None));
    }

    #[test]
    fn an_icon_changed_since_it_was_kept_is_kept_again() {
        let folder =
            std::env::temp_dir().join(format!("meridian-apps-changed-{}", std::process::id()));
        let (icon, other) = (folder.join("source.svg"), folder.join("other.svg"));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(&icon, "<svg/>").unwrap();
        std::fs::write(&other, "<svg/>").unwrap();
        write(&folder, "notes", "Notes", Some(&icon)).unwrap();
        let kept = read(&folder, "notes").unwrap();
        let as_kept = kept.is_of(Some(&icon));
        let elsewhere = kept.is_of(Some(&other));
        let lost = kept.is_of(None);
        std::fs::File::options()
            .write(true)
            .open(&icon)
            .unwrap()
            .set_modified(std::time::SystemTime::now() + std::time::Duration::from_mins(1))
            .unwrap();
        let updated = kept.is_of(Some(&icon));
        std::fs::remove_dir_all(&folder).unwrap();
        assert!(as_kept);
        assert!(!elsewhere);
        assert!(!lost);
        assert!(!updated);
    }

    #[test]
    fn only_an_id_that_can_name_a_file_is_kept() {
        assert_eq!(
            file_name("org.example.Notes.desktop").as_deref(),
            Some("org.example.Notes")
        );
        assert_eq!(file_name("../escape"), None);
        assert_eq!(file_name("a/b"), None);
        assert_eq!(file_name(".desktop"), None);
    }

    #[test]
    fn keep_runs_off_thread_without_requiring_a_main_loop() {
        let dir = std::env::temp_dir().join(format!("meridian-apps-off-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let icon = dir.join("source.svg");
        std::fs::write(&icon, "<svg/>").expect("icon file");

        let id = format!("org.example.OffThread{}", std::process::id());
        let mut keyfile = KeyFile::new();
        keyfile.set_string("Desktop Entry", "Name", "OffThread");
        keyfile.set_string("Desktop Entry", "Icon", &icon.to_string_lossy());
        let entry = DesktopEntry::of(
            format!("{id}.desktop"),
            &dir.join(format!("{id}.desktop")),
            keyfile,
        )
        .expect("desktop entry");

        let cache = folder();
        let _ = std::fs::remove_file(cache.join(format!("{id}.ini")));
        let _ = std::fs::remove_file(cache.join(format!("{id}.svg")));

        keep(&id, &entry);

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        let mut saved = None;
        while std::time::Instant::now() < deadline {
            if let Some(found) = kept(&id) {
                saved = Some(found);
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }

        let _ = std::fs::remove_file(cache.join(format!("{id}.ini")));
        let _ = std::fs::remove_file(cache.join(format!("{id}.svg")));
        let _ = std::fs::remove_dir_all(&dir);

        let saved = saved.expect("keep writes metadata asynchronously on worker thread");
        assert_eq!(saved.name, "OffThread");
        assert_eq!(saved.icon, Some(cache.join(format!("{id}.svg"))));
    }

    #[test]
    fn icon_cache_update_replaces_file_atomically_and_leaves_no_temp_files() {
        use std::{io::Read as _, os::unix::fs::MetadataExt as _};

        let folder =
            std::env::temp_dir().join(format!("meridian-apps-atomic-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).expect("temp dir");
        let original = folder.join("good.svg");
        std::fs::write(&original, "<svg>old</svg>").expect("original icon");
        write(&folder, "org.example.Atomic", "Atomic", Some(&original)).expect("initial write");

        let cached = folder.join("org.example.Atomic.svg");
        let old_ino = std::fs::metadata(&cached).expect("initial metadata").ino();
        let mut reader = std::fs::File::open(&cached).expect("open existing cached icon");

        let updated = folder.join("next.svg");
        std::fs::write(&updated, "<svg>updated-icon</svg>").expect("updated icon");
        write(&folder, "org.example.Atomic", "Atomic", Some(&updated)).expect("replacement write");

        let mut old_bytes = String::new();
        reader
            .read_to_string(&mut old_bytes)
            .expect("existing open reader sees original bytes");
        assert_eq!(old_bytes, "<svg>old</svg>");

        let new_ino = std::fs::metadata(&cached).expect("updated metadata").ino();
        assert_ne!(new_ino, old_ino, "cached icon must be replaced via rename");
        assert_eq!(
            std::fs::read_to_string(&cached).expect("updated cached icon"),
            "<svg>updated-icon</svg>"
        );

        let unreadable = folder.join("bad.svg");
        std::fs::create_dir_all(&unreadable).expect("directory posing as icon");
        assert!(write(&folder, "org.example.Atomic", "Atomic", Some(&unreadable)).is_err());
        assert_eq!(
            std::fs::read_to_string(&cached).expect("cached icon stays intact after error"),
            "<svg>updated-icon</svg>"
        );

        let temps: Vec<_> = std::fs::read_dir(&folder)
            .expect("read dir")
            .filter_map(Result::ok)
            .filter(|entry| {
                entry
                    .path()
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("tmp"))
            })
            .collect();
        std::fs::remove_dir_all(&folder).expect("remove temp dir");
        assert!(temps.is_empty(), "leftover temp files: {temps:?}");
    }
}
