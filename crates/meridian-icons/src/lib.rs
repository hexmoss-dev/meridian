//! Icons from the session's icon theme, found as the freedesktop icon theme
//! specification says: in the theme, then in those it inherits from, then in
//! hicolor, then as a file of its own in a base directory, as apps keep
//! icons in `/usr/share/pixmaps`; and the widgets' own, drawn for Meridian
//! ([`drawn`]), which are found before the theme's.

mod cache;
pub mod drawn;

use std::{
    collections::{HashMap, HashSet},
    ffi::{OsStr, OsString},
    path::{Component, Path, PathBuf},
    sync::{
        Arc, Mutex, OnceLock, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
    time::SystemTime,
};

const EXTENSIONS: [&str; 2] = ["png", "svg"];
const FALLBACK: &str = "hicolor";
// Covers full system and user icon themes while bounding malformed index.theme files.
const MAX_WATCHED_PATHS: usize = 4096;

static CACHE: OnceLock<Mutex<HashMap<String, Arc<IconTheme>>>> = OnceLock::new();
static REVISION: AtomicU64 = AtomicU64::new(0);
static EXTRA_BASES: OnceLock<Mutex<Vec<PathBuf>>> = OnceLock::new();

/// Adds `folder` to the icon base directories searched after the user's
/// `XDG_DATA_HOME/icons` and ahead of system `XDG_DATA_DIRS/icons`.
pub fn register_base_dir(folder: &Path) {
    let mut extra = EXTRA_BASES
        .get_or_init(|| Mutex::new(Vec::new()))
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    if !extra.iter().any(|existing| existing == folder) {
        extra.push(folder.to_path_buf());
        drop(extra);
        IconTheme::invalidate_cache();
    }
}

#[cfg(test)]
pub(crate) fn unregister_base_dir(folder: &Path) {
    let mut extra = EXTRA_BASES
        .get_or_init(|| Mutex::new(Vec::new()))
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let before = extra.len();
    extra.retain(|existing| existing != folder);
    let removed = extra.len() != before;
    drop(extra);
    if removed {
        IconTheme::invalidate_cache();
    }
}

/// A theme and all it inherits from, in the order icons are looked for.
#[derive(Debug, Default)]
pub struct IconTheme {
    themes: Vec<Theme>,
    bases: Vec<Folder>,
    base_paths: Vec<PathBuf>,
    watched: Vec<(PathBuf, Option<SystemTime>)>,
    revision: u64,
}

#[derive(Debug)]
struct Theme {
    specs: Vec<Spec>,
    directories: Vec<Directory>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Spec {
    path: String,
    size: u32,
    scale: u32,
    kind: Kind,
    min: u32,
    max: u32,
    threshold: u32,
}

#[derive(Debug)]
struct Directory {
    spec: Spec,
    folders: Vec<Folder>,
}

#[derive(Debug)]
struct Folder {
    path: PathBuf,
    entries: OnceLock<HashSet<OsString>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Fixed,
    Scalable,
    Threshold,
}

impl Folder {
    fn new(path: PathBuf) -> Self {
        Self {
            path,
            entries: OnceLock::new(),
        }
    }

    fn populate_entries(&self) -> &HashSet<OsString> {
        self.entries.get_or_init(|| {
            std::fs::read_dir(&self.path)
                .into_iter()
                .flatten()
                .flatten()
                .map(|entry| entry.file_name())
                .filter(|name| {
                    Path::new(name)
                        .extension()
                        .and_then(OsStr::to_str)
                        .is_some_and(|ext| EXTENSIONS.contains(&ext))
                })
                .collect()
        })
    }

    fn file(&self, icon: &str) -> Option<PathBuf> {
        if !is_single_component(icon) {
            return None;
        }
        let entries = self.populate_entries();
        let mut name = String::with_capacity(icon.len() + 4);
        for extension in EXTENSIONS {
            name.clear();
            name.push_str(icon);
            name.push('.');
            name.push_str(extension);
            if entries.contains(OsStr::new(&name)) {
                let file = self.path.join(&name);
                if file.is_file() {
                    return Some(file);
                }
            }
        }
        None
    }
}

impl IconTheme {
    /// The theme called `name`, read from where the session keeps themes.
    pub fn load(name: &str) -> Self {
        Self::load_in_cached(base_directories(), name, &cache::default_dir())
    }

    fn load_in_cached(base_paths: Vec<PathBuf>, name: &str, cache_dir: &Path) -> Self {
        let revision = Self::revision();
        if let Some(cached) = cache::read(cache_dir, name, &base_paths, revision) {
            return cached;
        }
        let loaded = Self::load_in(base_paths, name);
        cache::write(cache_dir, name, &loaded);
        loaded
    }

    /// The theme called `name`, reused across calls until the search paths
    /// or any watched base, theme root, icon folder, or index file changes
    /// on disk.
    pub fn cached(name: &str) -> Arc<Self> {
        let cache = CACHE.get_or_init(Mutex::default);
        let existing = cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(name)
            .cloned();
        if let Some(theme) = existing {
            let current = Self::revision();
            if theme.revision == current && theme.is_current() {
                return theme;
            }
            if theme.revision == current {
                REVISION.fetch_add(1, Ordering::AcqRel);
            }
        }
        let loaded = Arc::new(Self::load(name));
        if loaded.revision == Self::revision() {
            cache
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(name.to_owned(), Arc::clone(&loaded));
        }
        loaded
    }

    /// The theme called `name`, reused across calls until
    /// [`Self::invalidate_cache`] advances [`Self::revision`], without
    /// stat-polling watched paths on every lookup. Callers watching theme
    /// folders with inotify use this to avoid per-icon filesystem scans.
    pub fn cached_trusted(name: &str) -> Arc<Self> {
        let cache = CACHE.get_or_init(Mutex::default);
        let existing = cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(name)
            .cloned();
        if let Some(theme) = existing
            && theme.revision == Self::revision()
        {
            return theme;
        }
        let loaded = Arc::new(Self::load(name));
        if loaded.revision == Self::revision() {
            cache
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(name.to_owned(), Arc::clone(&loaded));
        }
        loaded
    }

    /// Monotonic counter that advances whenever cached themes are invalidated
    /// or reloaded after an on-disk change.
    pub fn revision() -> u64 {
        REVISION.load(Ordering::Acquire)
    }

    /// The [`Self::revision`] value when this theme was loaded from disk.
    pub fn loaded_revision(&self) -> u64 {
        self.revision
    }

    /// Drops cached themes and advances [`Self::revision`] so the next lookup
    /// reloads from disk.
    pub fn invalidate_cache() {
        REVISION.fetch_add(1, Ordering::AcqRel);
        if let Some(cache) = CACHE.get() {
            cache.lock().unwrap_or_else(PoisonError::into_inner).clear();
        }
    }

    /// The deduplicated paths whose on-disk changes invalidate this theme.
    pub fn watched_paths(&self) -> impl Iterator<Item = &Path> {
        self.watched.iter().map(|(path, _)| path.as_path())
    }

    /// Whether the search paths and the watched base directories, theme
    /// roots, icon folders, and index files are unchanged since this theme
    /// was loaded.
    pub fn is_current(&self) -> bool {
        self.base_paths == base_directories() && self.watched_current()
    }

    fn watched_current(&self) -> bool {
        self.watched
            .iter()
            .all(|(path, kept)| modified(path) == *kept)
    }

    fn load_in(base_paths: Vec<PathBuf>, name: &str) -> Self {
        let revision = Self::revision();
        let mut watched = Watched::default();
        for base in &base_paths {
            watched.push(base.clone());
        }
        let mut themes = Vec::new();
        let mut theme_roots = Vec::new();
        let mut seen = HashSet::new();
        let mut pending = Vec::new();
        if is_single_component(name) {
            pending.push(name.to_owned());
        }
        while let Some(name) = pending.pop() {
            if !is_single_component(&name) || !seen.insert(name.clone()) {
                continue;
            }
            for base in &base_paths {
                watched.push(base.join(&name));
            }
            let Some((theme, inherits, index_path, roots)) = Theme::read(&base_paths, &name) else {
                continue;
            };
            watched.push(index_path);
            theme_roots.push((themes.len(), roots));
            themes.push(theme);
            // Parents in their order, each before the next one's parents.
            pending.extend(inherits.into_iter().rev());
        }
        if !seen.contains(FALLBACK) {
            for base in &base_paths {
                watched.push(base.join(FALLBACK));
            }
            if let Some((theme, _, index_path, roots)) = Theme::read(&base_paths, FALLBACK) {
                watched.push(index_path);
                theme_roots.push((themes.len(), roots));
                themes.push(theme);
            }
        }
        watch_theme_folders(&themes, &theme_roots, &mut watched);
        let bases = base_paths
            .iter()
            .filter(|base| base.is_dir())
            .cloned()
            .map(Folder::new)
            .collect();
        Self {
            themes,
            bases,
            base_paths,
            watched: watched.entries,
            revision,
        }
    }

    /// The file of an icon meant to be `size` pixels at `scale`.
    pub fn find(&self, icon: &str, size: u32, scale: u32) -> Option<PathBuf> {
        self.find_first(&[icon], size, scale).map(|(_, file)| file)
    }

    /// The first of `names` the theme has and its file, before any a theme
    /// it inherits from has, as the names of a file's type go from its own
    /// to generic ones. Leading names sharing the first name's symbolic or
    /// full-color form are searched through every theme and base directory
    /// before falling back to trailing names of the other form.
    pub fn find_first<'a, N: AsRef<str>>(
        &self,
        names: &'a [N],
        size: u32,
        scale: u32,
    ) -> Option<(&'a str, PathBuf)> {
        let first_symbolic = names
            .first()
            .is_some_and(|name| name.as_ref().ends_with("-symbolic"));
        let leading = names
            .iter()
            .take_while(|name| name.as_ref().ends_with("-symbolic") == first_symbolic)
            .count();
        let rounds = if leading == 0 || leading == names.len() {
            [names, &[]]
        } else {
            [&names[..leading], &names[leading..]]
        };
        rounds.into_iter().find_map(|round| {
            self.themes
                .iter()
                .find_map(|theme| {
                    round.iter().find_map(|name| {
                        let name = name.as_ref();
                        Some((name, theme.find(name, size, scale)?))
                    })
                })
                .or_else(|| {
                    round.iter().find_map(|name| {
                        let name = name.as_ref();
                        self.bases
                            .iter()
                            .find_map(|base| base.file(name).map(|file| (name, file)))
                    })
                })
        })
    }
}

/// The file of an icon an app keeps in a `folder` of its own, as a tray
/// icon can: in the folder itself, or laid out under it as the hicolor
/// theme lays its icons out.
pub fn in_folder(folder: &Path, icon: &str, size: u32, scale: u32) -> Option<PathBuf> {
    if !is_single_component(icon) {
        return None;
    }
    EXTENSIONS
        .iter()
        .map(|extension| folder.join(format!("{icon}.{extension}")))
        .find(|file| file.is_file())
        .or_else(|| {
            let root = folder.join(FALLBACK);
            if !root.is_dir() {
                return None;
            }
            let fallback = IconTheme::cached(FALLBACK);
            let specs = &fallback.themes.first()?.specs;
            let theme = Theme {
                specs: Vec::new(),
                directories: directories_for(specs, &[root]),
            };
            theme.find(icon, size, scale)
        })
}

/// Upper bound on an icon theme's `index.theme`, well above the largest
/// desktop icon theme index files.
const MAX_INDEX_THEME_BYTES: u64 = 2 * 1024 * 1024;

fn read_index_theme(path: &Path) -> Option<String> {
    use std::{io::Read, os::unix::fs::OpenOptionsExt};

    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(rustix::fs::OFlags::NONBLOCK.bits().cast_signed())
        .open(path)
        .ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.len() > MAX_INDEX_THEME_BYTES {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(MAX_INDEX_THEME_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > MAX_INDEX_THEME_BYTES {
        return None;
    }
    String::from_utf8(bytes).ok()
}

impl Theme {
    fn read(bases: &[PathBuf], name: &str) -> Option<(Self, Vec<String>, PathBuf, Vec<PathBuf>)> {
        if !is_single_component(name) {
            return None;
        }
        let roots: Vec<PathBuf> = bases
            .iter()
            .map(|base| base.join(name))
            .filter(|root| root.is_dir())
            .collect();
        let (index_path, index) = roots.iter().find_map(|root| {
            let path = root.join("index.theme");
            read_index_theme(&path).map(|text| (path, text))
        })?;
        let (specs, inherits) = parse_index(&index);
        let directories = directories_for(&specs, &roots);
        Some((Self { specs, directories }, inherits, index_path, roots))
    }

    fn find(&self, icon: &str, size: u32, scale: u32) -> Option<PathBuf> {
        let exact = self
            .directories
            .iter()
            .filter(|directory| directory.spec.matches(size, scale))
            .find_map(|directory| directory.file(icon));
        exact.or_else(|| {
            self.directories
                .iter()
                .filter(|directory| !directory.spec.matches(size, scale))
                .filter_map(|directory| {
                    let file = directory.file(icon)?;
                    Some((directory.spec.distance(size, scale), file))
                })
                .min_by_key(|(distance, _)| *distance)
                .map(|(_, file)| file)
        })
    }
}

impl Directory {
    fn file(&self, icon: &str) -> Option<PathBuf> {
        self.folders.iter().find_map(|folder| folder.file(icon))
    }
}

fn directories_for(specs: &[Spec], roots: &[PathBuf]) -> Vec<Directory> {
    specs
        .iter()
        .filter(|spec| is_relative_subpath(Path::new(&spec.path)))
        .filter_map(|spec| {
            let folders: Vec<Folder> = roots
                .iter()
                .map(|root| root.join(&spec.path))
                .filter(|path| path.is_dir())
                .map(Folder::new)
                .collect();
            (!folders.is_empty()).then(|| Directory {
                spec: spec.clone(),
                folders,
            })
        })
        .collect()
}

impl Spec {
    fn matches(&self, size: u32, scale: u32) -> bool {
        if self.scale != scale {
            return false;
        }
        match self.kind {
            Kind::Fixed => self.size == size,
            Kind::Scalable => (self.min..=self.max).contains(&size),
            Kind::Threshold => (self.size.saturating_sub(self.threshold)
                ..=self.size.saturating_add(self.threshold))
                .contains(&size),
        }
    }

    /// How far it is from `size` at `scale`, in pixels. An index theme is
    /// any file, so its sizes are taken as large as they come, never
    /// wrapping round to look near.
    fn distance(&self, size: u32, scale: u32) -> u32 {
        let wanted = size.saturating_mul(scale);
        let (low, high) = match self.kind {
            Kind::Fixed => (self.size, self.size),
            Kind::Scalable => (self.min, self.max),
            Kind::Threshold => (
                self.size.saturating_sub(self.threshold),
                self.size.saturating_add(self.threshold),
            ),
        };
        let (low, high) = (
            low.saturating_mul(self.scale),
            high.saturating_mul(self.scale),
        );
        if wanted < low {
            low - wanted
        } else {
            wanted.saturating_sub(high)
        }
    }
}

#[derive(Default)]
struct Watched {
    entries: Vec<(PathBuf, Option<SystemTime>)>,
    seen: HashSet<PathBuf>,
}

impl Watched {
    fn push(&mut self, path: PathBuf) {
        if self.entries.len() < MAX_WATCHED_PATHS && self.seen.insert(path.clone()) {
            let mtime = modified(&path);
            self.entries.push((path, mtime));
        }
    }
}

fn watch_theme_folders(
    themes: &[Theme],
    theme_roots: &[(usize, Vec<PathBuf>)],
    watched: &mut Watched,
) {
    // Existing leaf folders go first so real icon directories keep priority
    // if a theme hits MAX_WATCHED_PATHS.
    for theme in themes {
        for directory in &theme.directories {
            for folder in &directory.folders {
                watched.push(folder.path.clone());
            }
        }
    }
    for (index, roots) in theme_roots {
        for spec in &themes[*index].specs {
            if !is_relative_subpath(Path::new(&spec.path)) {
                continue;
            }
            for root in roots {
                let target = root.join(&spec.path);
                if !target.is_dir()
                    && let Some(ancestor) = nearest_existing_ancestor(root, &target)
                {
                    watched.push(ancestor);
                }
            }
        }
    }
}

fn is_single_filename(bytes: &[u8]) -> bool {
    !bytes.is_empty()
        && bytes != b"."
        && bytes != b".."
        && !bytes.contains(&b'/')
        && !bytes.contains(&0)
}

fn is_single_component(name: &str) -> bool {
    is_single_filename(name.as_bytes())
}

fn is_relative_subpath(path: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    if path.as_os_str().as_bytes().contains(&0) {
        return false;
    }
    let mut components = path.components();
    components
        .next()
        .is_some_and(|first| matches!(first, Component::Normal(_)))
        && components.all(|component| matches!(component, Component::Normal(_)))
}

fn nearest_existing_ancestor(root: &Path, target: &Path) -> Option<PathBuf> {
    let mut current = target.parent()?;
    while current != root && current.starts_with(root) {
        if current.is_dir() {
            return Some(current.to_owned());
        }
        current = current.parent()?;
    }
    None
}

fn modified(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path)
        .and_then(|meta| meta.modified())
        .ok()
}

fn parse_index(text: &str) -> (Vec<Spec>, Vec<String>) {
    let mut sections: HashMap<&str, HashMap<&str, &str>> = HashMap::new();
    let mut current: Option<&str> = None;
    for line in text.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(name) = line
            .strip_prefix('[')
            .and_then(|line| line.strip_suffix(']'))
        {
            current = Some(name);
            sections.entry(name).or_default();
        } else if let Some((key, value)) = line.split_once('=')
            && let Some(section) = current
        {
            sections
                .entry(section)
                .or_default()
                .entry(key.trim())
                .or_insert(value.trim());
        }
    }
    let header = sections.get("Icon Theme");
    let list = |key: &str| {
        header
            .and_then(|entries| entries.get(key).copied())
            .into_iter()
            .flat_map(|value| value.split(','))
            .map(str::trim)
            .filter(|item| !item.is_empty())
    };
    let directories = list("Directories")
        .chain(list("ScaledDirectories"))
        .filter_map(|path| {
            let entries = sections.get(path)?;
            let number = |key: &str| entries.get(key).and_then(|value| value.parse().ok());
            let size = number("Size")?;
            Some(Spec {
                path: path.to_owned(),
                size,
                scale: number("Scale").unwrap_or(1),
                kind: match entries.get("Type").copied() {
                    Some("Fixed") => Kind::Fixed,
                    Some("Scalable") => Kind::Scalable,
                    _ => Kind::Threshold,
                },
                min: number("MinSize").unwrap_or(size),
                max: number("MaxSize").unwrap_or(size),
                threshold: number("Threshold").unwrap_or(2),
            })
        })
        .collect();
    let inherits = list("Inherits")
        .filter(|name| is_single_component(name))
        .map(ToOwned::to_owned)
        .collect();
    (directories, inherits)
}

fn base_directories() -> Vec<PathBuf> {
    let extra = EXTRA_BASES
        .get()
        .map(|dirs| dirs.lock().unwrap_or_else(PoisonError::into_inner).clone())
        .unwrap_or_default();
    let mut folders = vec![meridian_dirs::home().join(".icons")];
    let mut data = meridian_dirs::data_folders().into_iter();
    if let Some(home_data) = data.next() {
        folders.push(home_data.join("icons"));
    }
    folders.extend(extra);
    folders.extend(data.map(|folder| folder.join("icons")));
    folders.push(PathBuf::from("/usr/share/pixmaps"));
    folders
}

#[cfg(test)]
mod tests;
