//! Meridian's settings, each group of them a TOML file a person can read
//! and edit: `~/.config/meridian/dock.toml` holds only what differs from
//! the dock's defaults, which are in code. An administrator can give
//! other defaults in `/etc/meridian/dock.toml` and force values in
//! `/etc/meridian/locked/dock.toml`.
//!
//! A write takes a lock, changes only the keys that changed (comments,
//! order and keys this version does not know stay), and replaces the file
//! in one step, keeping the version before it in
//! `~/.local/state/meridian/settings`. A file that does not parse leaves
//! its group on the defaults and is never written over: the next write
//! moves it aside as `dock.toml.damaged`. A value that does not fit its
//! key leaves only that key on its default.
//!
//! A group flipped often that holds no preference, as the rotation lock,
//! is state: its file is in `~/.local/state/meridian`, without an
//! administrator's defaults or locks or earlier versions.

mod device;
pub mod groups;
mod keys;
mod kind;
mod watch;
mod writer;

use std::{
    borrow::Cow,
    collections::{BTreeSet, VecDeque},
    ffi::OsString,
    fmt, fs, io,
    os::unix::fs::{MetadataExt as _, OpenOptionsExt as _, PermissionsExt as _},
    path::{Component, Path, PathBuf},
};

use serde::{Serialize, de::DeserializeOwned};
use toml::{Table, Value};

pub use device::Device;
pub use keys::{Described, Key, Keys, Limit, Shape};
pub use kind::{GROUPS, Kind, group};
pub use meridian_config_derive::{Choices, Keys};
pub use watch::{Watcher, Written};
pub use writer::Writer;

/// A group of settings: one file, its keys the struct's fields in kebab
/// case, their defaults its `Default`, what each says and allows derived
/// with `#[derive(Keys)]`.
pub trait Group:
    Serialize + DeserializeOwned + Keys + Default + Clone + PartialEq + 'static
{
    /// Its file's name, without `.toml`.
    const NAME: &'static str;

    /// True for runtime state groups; false for user settings groups.
    const STATE: bool = false;

    /// True for groups that may contain credentials and must be written
    /// owner-only (0600 in 0700 folders).
    const PRIVATE: bool = false;

    /// Its defaults on `device`, where some differ from those elsewhere.
    fn default_on(_device: Device) -> Self {
        Self::default()
    }
}

/// The Settings portal's namespace group `name` is told under, its keys
/// those of the group's file: `org.hexmoss.meridian.appearance`.
pub fn portal_namespace(name: &str) -> String {
    format!("org.hexmoss.meridian.{name}")
}

/// Group `G` as `table` has it over its defaults on `device`, the keys it
/// does not take, by type or limit, in faults told as from `origin`.
pub fn read_table<G: Group>(table: Table, origin: &str, device: Device) -> Read<G> {
    let mut faults = Vec::new();
    let mut value = table_of(&G::default_on(device));
    let layer = Layer {
        path: PathBuf::from(origin),
        text: String::new(),
        table,
    };
    merge::<G>(&mut value, &layer, &mut faults);
    let value = Value::Table(value)
        .try_into()
        .unwrap_or_else(|_| G::default_on(device));
    Read { value, faults }
}

/// Where a set of settings files are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Store {
    config: PathBuf,
    earlier: Option<PathBuf>,
    system: Option<PathBuf>,
    state: PathBuf,
    device: Device,
}

/// A group as read, and what in its files could not be.
#[derive(Debug)]
pub struct Read<G> {
    pub value: G,
    pub faults: Vec<Fault>,
}

/// Something in a settings file that was left out as it was read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fault {
    pub path: PathBuf,
    pub line: Option<usize>,
    /// The key left on its default, or none when the whole file was.
    pub key: Option<String>,
    pub message: String,
}

impl fmt::Display for Fault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.path.display())?;
        if let Some(line) = self.line {
            write!(f, ":{line}")?;
        }
        match &self.key {
            Some(key) => write!(f, ": {key} left on its default: {}", self.message),
            None => write!(f, ": every key left on its default: {}", self.message),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{}: {source}", path.display())]
    Io { path: PathBuf, source: io::Error },
    #[error("{} links to {} as another user", link.display(), target.display())]
    ForeignLink { link: PathBuf, target: PathBuf },
    #[error("{key} in {group} is locked by the administrator")]
    Locked { group: String, key: String },
    #[error("{group} could not be written: {message}")]
    Encode { group: String, message: String },
    #[error("{group} has no earlier version to restore")]
    NoEarlier { group: String },
    #[error("{group} has no key {key}")]
    UnknownKey { group: String, key: String },
    #[error("{key} in {group} cannot be {value}: {message}")]
    Value {
        group: String,
        key: String,
        value: String,
        message: String,
    },
}

fn io_error(path: &Path) -> impl FnOnce(io::Error) -> Error + '_ {
    move |source| Error::Io {
        path: path.to_owned(),
        source,
    }
}

impl Store {
    /// The desktop's own settings: in `$XDG_CONFIG_HOME/meridian`, the
    /// earlier versions in `$XDG_STATE_HOME/meridian/settings`, the
    /// administrator's in `/etc/meridian`.
    pub fn desktop() -> Self {
        Self::desktop_in(&meridian_dirs::config_home(), &meridian_dirs::state_home())
    }

    /// The settings of the app `id`: in `$XDG_CONFIG_HOME/ID`, the earlier
    /// versions in `$XDG_STATE_HOME/ID/settings`, state groups in
    /// `$XDG_STATE_HOME/ID`. An app has no administrator's defaults.
    pub fn app(id: &str) -> Self {
        Self::app_in(
            &meridian_dirs::config_home(),
            &meridian_dirs::state_home(),
            id,
        )
    }

    /// The settings of the app `id` for a home whose configuration and
    /// state are in `config_home` and `state_home`.
    pub fn app_in(config_home: &Path, state_home: &Path, id: &str) -> Self {
        Self {
            config: config_home.join(id),
            earlier: Some(state_home.join(id).join("settings")),
            system: None,
            state: state_home.join(id),
            device: Device::default(),
        }
    }

    /// The desktop's settings for a home whose configuration and state
    /// are in `config_home` and `state_home`, as a session's started for
    /// a test is.
    pub fn desktop_in(config_home: &Path, state_home: &Path) -> Self {
        Self {
            config: config_home.join("meridian"),
            earlier: Some(state_home.join("meridian/settings")),
            system: Some(PathBuf::from("/etc/meridian")),
            state: state_home.join("meridian"),
            device: Device::default(),
        }
    }

    /// Settings kept under `root`: a person's in `config`, earlier
    /// versions in `state`, the administrator's in `system`, state groups
    /// in `state-groups`.
    pub fn at(root: &Path) -> Self {
        Self {
            config: root.join("config"),
            earlier: Some(root.join("state")),
            system: Some(root.join("system")),
            state: root.join("state-groups"),
            device: Device::default(),
        }
    }

    fn of<G: Group>(&self) -> Cow<'_, Self> {
        if G::STATE {
            Cow::Owned(Self {
                config: self.state.clone(),
                earlier: None,
                system: None,
                state: self.state.clone(),
                device: self.device,
            })
        } else {
            Cow::Borrowed(self)
        }
    }

    /// The same settings, their defaults those of `device`.
    #[must_use]
    pub fn on(mut self, device: Device) -> Self {
        self.device = device;
        self
    }

    /// The folder a person's settings files are kept in.
    pub fn folder(&self) -> &Path {
        &self.config
    }

    /// The file a person's settings of group `name` are kept in.
    pub fn file(&self, name: &str) -> PathBuf {
        self.config.join(format!("{name}.toml"))
    }

    fn system_file(&self, name: &str) -> Option<PathBuf> {
        Some(self.system.as_ref()?.join(format!("{name}.toml")))
    }

    fn locked_file(&self, name: &str) -> Option<PathBuf> {
        Some(
            self.system
                .as_ref()?
                .join("locked")
                .join(format!("{name}.toml")),
        )
    }

    fn earlier_file(&self, name: &str) -> Option<PathBuf> {
        Some(self.earlier.as_ref()?.join(format!("{name}.toml")))
    }

    /// Group `G` as its files have it, saying in the log what in them was
    /// left out.
    pub fn get<G: Group>(&self) -> G {
        let read = self.read::<G>();
        for fault in &read.faults {
            tracing::warn!("{fault}");
        }
        read.value
    }

    /// Group `G` as its files have it: the code's defaults, then the
    /// administrator's, then a person's, then the values locked.
    pub fn read<G: Group>(&self) -> Read<G> {
        let store = self.of::<G>();
        let mut faults = Vec::new();
        let mut value = table_of(&G::default_on(self.device));
        for path in [
            store.system_file(G::NAME),
            Some(store.file(G::NAME)),
            store.locked_file(G::NAME),
        ]
        .into_iter()
        .flatten()
        {
            if let Some(layer) = layer(&path, &mut faults) {
                merge::<G>(&mut value, &layer, &mut faults);
            }
        }
        let value = Value::Table(value)
            .try_into()
            .unwrap_or_else(|_| G::default_on(self.device));
        Read { value, faults }
    }

    /// Whether `change` would change a key of group `G` the administrator
    /// locked, which `update` refuses.
    pub fn is_locked<G: Group>(&self, change: impl FnOnce(&mut G)) -> bool {
        let was = self.read::<G>().value;
        let mut now = was.clone();
        change(&mut now);
        let locked = self.of::<G>().locked(G::NAME);
        changed_keys(&table_of(&was), &table_of(&now)).any(|key| locked.contains_key(key))
    }

    fn locked(&self, name: &str) -> Table {
        self.locked_file(name)
            .and_then(|path| layer(&path, &mut Vec::new()))
            .map(|layer| layer.table)
            .unwrap_or_default()
    }

    /// Changes group `G` as `change` does, writing only the keys whose
    /// values differ, and taking out of the file those back at their
    /// defaults. Gives the group as written.
    ///
    /// # Errors
    ///
    /// A key `change` changed is locked, or the file cannot be written.
    pub fn update<G: Group>(&self, change: impl FnOnce(&mut G)) -> Result<G, Error> {
        self.of::<G>().update_kept(change)
    }

    fn update_kept<G: Group>(&self, change: impl FnOnce(&mut G)) -> Result<G, Error> {
        let _lock = self.lock(G::NAME, G::PRIVATE)?;
        let was = self.read::<G>().value;
        let mut now = was.clone();
        change(&mut now);
        if now == was {
            if G::PRIVATE {
                self.tighten_private_files(G::NAME)?;
            }
            return Ok(now);
        }
        let (was_table, now_table) = (table_of(&was), table_of(&now));
        let changed: Vec<&String> = changed_keys(&was_table, &now_table).collect();
        let locked = self.locked(G::NAME);
        let keys = G::keys();
        for &key in &changed {
            if locked.contains_key(key) {
                return Err(Error::Locked {
                    group: G::NAME.to_owned(),
                    key: key.clone(),
                });
            }
            if let Some(value) = now_table.get(key)
                && let Some(message) = keys::refused(&keys, key, value)
            {
                return Err(Error::Value {
                    group: G::NAME.to_owned(),
                    key: key.clone(),
                    value: value.to_string(),
                    message,
                });
            }
        }
        let defaults = self.defaults::<G>();
        let encoded = toml_edit::ser::to_document(&now).map_err(|error| Error::Encode {
            group: G::NAME.to_owned(),
            message: error.to_string(),
        })?;
        let path = written_path(&self.file(G::NAME))?;
        let mut document = Self::document(&path, G::PRIVATE)?;
        for key in changed {
            match now_table.get(key) {
                Some(value) if defaults.get(key) != Some(value) => {
                    if let Some(item) = encoded.get(key) {
                        document.insert(key, as_written(item.clone()));
                    }
                }
                _ => {
                    document.remove(key);
                }
            }
        }
        self.replace(G::NAME, &path, &document.to_string(), G::PRIVATE)?;
        Ok(now)
    }

    /// Puts back group `name` as it was before its last write.
    ///
    /// # Errors
    ///
    /// There is no earlier version, or the file cannot be written.
    pub fn restore(&self, name: &str) -> Result<(), Error> {
        let private = is_private_group(name);
        let _lock = self.lock(name, private)?;
        let no_earlier = || Error::NoEarlier {
            group: name.to_owned(),
        };
        let earlier = self.earlier_file(name).ok_or_else(no_earlier)?;
        let text = match meridian_files::read_text_bounded(&earlier, MAX_CONFIG_BYTES) {
            Ok(text) => text,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Err(no_earlier()),
            Err(error) => return Err(io_error(&earlier)(error)),
        };
        self.replace(name, &written_path(&self.file(name))?, &text, private)
    }

    /// Puts group `name` back on its defaults, keeping what it was as the
    /// earlier version. A file linked elsewhere is emptied, the link kept.
    ///
    /// # Errors
    ///
    /// The file cannot be removed or emptied.
    pub fn reset(&self, name: &str) -> Result<(), Error> {
        let private = is_private_group(name);
        let _lock = self.lock(name, private)?;
        let path = self.file(name);
        let target = written_path(&path)?;
        if !target.exists() {
            return Ok(());
        }
        self.keep_earlier(name, &target, private)?;
        if fs::symlink_metadata(&path).is_ok_and(|meta| meta.file_type().is_symlink()) {
            write_whole(&target, "", private)
        } else {
            fs::remove_file(&path).map_err(io_error(&path))
        }
    }

    /// Group `G` as it is without a person's settings: the code's
    /// defaults with the administrator's over them.
    pub fn defaulted<G: Group>(&self) -> G {
        Value::Table(self.defaults::<G>())
            .try_into()
            .unwrap_or_else(|_| G::default_on(self.device))
    }

    pub(crate) fn defaults<G: Group>(&self) -> Table {
        let mut defaults = table_of(&G::default_on(self.device));
        if let Some(layer) =
            (self.of::<G>().system_file(G::NAME)).and_then(|path| layer(&path, &mut Vec::new()))
        {
            merge::<G>(&mut defaults, &layer, &mut Vec::new());
        }
        defaults
    }

    fn document(path: &Path, private: bool) -> Result<toml_edit::DocumentMut, Error> {
        let text = match meridian_files::read_text_bounded(path, MAX_CONFIG_BYTES) {
            Ok(text) => text,
            Err(error) if error.kind() == io::ErrorKind::NotFound => String::new(),
            Err(error) => return Err(io_error(path)(error)),
        };
        if let Ok(document) = text.parse() {
            return Ok(document);
        }
        let mut damaged = path.as_os_str().to_owned();
        damaged.push(".damaged");
        let damaged = PathBuf::from(damaged);
        fs::rename(path, &damaged).map_err(io_error(path))?;
        if private {
            tighten_file_mode(&damaged)?;
        }
        tracing::warn!(
            "{} did not parse; moved to {}",
            path.display(),
            damaged.display()
        );
        Ok(toml_edit::DocumentMut::new())
    }

    fn lock(&self, name: &str, private: bool) -> Result<fs::File, Error> {
        let config = written_path(&self.config)?;
        fs::create_dir_all(&config).map_err(io_error(&config))?;
        let path = config.join(format!(".{name}.lock"));
        let mut options = fs::OpenOptions::new();
        options
            .create(true)
            .truncate(false)
            .write(true)
            .custom_flags(
                (rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK)
                    .bits()
                    .cast_signed(),
            );
        if private {
            options.mode(0o600);
        }
        let file = options.open(&path).map_err(io_error(&path))?;
        if !file.metadata().map_err(io_error(&path))?.is_file() {
            return Err(io_error(&path)(io::Error::new(
                io::ErrorKind::InvalidInput,
                "lock target is not a regular file",
            )));
        }
        file.lock().map_err(io_error(&path))?;
        Ok(file)
    }

    fn replace(&self, name: &str, path: &Path, text: &str, private: bool) -> Result<(), Error> {
        if path.exists() {
            self.keep_earlier(name, path, private)?;
        }
        write_whole(path, text, private)
    }

    fn keep_earlier(&self, name: &str, path: &Path, private: bool) -> Result<(), Error> {
        let Ok(text) = meridian_files::read_text_bounded(path, MAX_CONFIG_BYTES) else {
            return Ok(());
        };
        if text.parse::<Table>().is_err() {
            return Ok(());
        }
        let Some(earlier) = self.earlier_file(name) else {
            return Ok(());
        };
        write_whole(&earlier, &text, private)
    }

    fn tighten_private_files(&self, name: &str) -> Result<(), Error> {
        let path = written_path(&self.file(name))?;
        tighten_file_mode(&path)?;
        if let Some(earlier) = self.earlier_file(name) {
            tighten_file_mode(&earlier)?;
        }
        Ok(())
    }

    /// Watches every group's files for changes, state's too.
    ///
    /// # Errors
    ///
    /// The settings or state folder cannot be made, or inotify refuses.
    pub fn watch(&self) -> Result<Watcher, Error> {
        for folder in [&self.config, &self.state] {
            fs::create_dir_all(folder).map_err(io_error(folder))?;
        }
        Watcher::new(&[&self.config, &self.state], self.system.as_deref())
            .map_err(io_error(&self.config))
    }
}

fn is_private_group(name: &str) -> bool {
    group(name).is_some_and(Kind::is_private)
}

fn tighten_file_mode(path: &Path) -> Result<(), Error> {
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_file() => meta,
        Ok(_) => return Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(io_error(path)(error)),
    };
    if meta.permissions().mode() & 0o077 != 0 {
        fs::set_permissions(path, fs::Permissions::from_mode(0o600)).map_err(io_error(path))?;
    }
    Ok(())
}

/// Writes `text` as the file at `path` in one step, through a file beside
/// it, so that a crash leaves the old file or the new.
fn write_whole(path: &Path, text: &str, private: bool) -> Result<(), Error> {
    let options = if private {
        meridian_files::WriteOptions::PRIVATE_SYNCED
    } else {
        meridian_files::WriteOptions::DEFAULT_SYNCED
    };
    meridian_files::write_whole(path, text.as_bytes(), options).map_err(io_error(path))
}

/// Where the settings file at `path` is written: what it links to, through
/// every link, or the path itself, so that links into a person's own
/// folder of dotfiles stay. Only links of the user writing are followed:
/// one run with more rights, as root keeping the person's home, would
/// otherwise write wherever a link the person made points.
fn written_path(path: &Path) -> Result<PathBuf, Error> {
    written_path_by(path, rustix::process::geteuid().as_raw())
}

enum PathStep {
    Root,
    CurDir,
    ParentDir,
    Normal(OsString),
}

fn push_steps_front(queue: &mut VecDeque<PathStep>, path: &Path) {
    let mut steps = Vec::new();
    for component in path.components() {
        match component {
            Component::RootDir => steps.push(PathStep::Root),
            Component::CurDir => steps.push(PathStep::CurDir),
            Component::ParentDir => steps.push(PathStep::ParentDir),
            Component::Normal(part) => steps.push(PathStep::Normal(part.to_os_string())),
            Component::Prefix(_) => {}
        }
    }
    for step in steps.into_iter().rev() {
        queue.push_front(step);
    }
}

fn written_path_by(path: &Path, writer: u32) -> Result<PathBuf, Error> {
    let mut queue = VecDeque::new();
    push_steps_front(&mut queue, path);
    let mut built = PathBuf::new();
    let mut links = 0;

    while let Some(step) = queue.pop_front() {
        match step {
            PathStep::Root => {
                built.push(Component::RootDir.as_os_str());
                continue;
            }
            PathStep::CurDir => {
                if built.as_os_str().is_empty() {
                    built.push(".");
                }
                continue;
            }
            PathStep::ParentDir => {
                built.push("..");
                continue;
            }
            PathStep::Normal(part) => built.push(part),
        }
        match fs::symlink_metadata(&built) {
            Ok(meta) if meta.file_type().is_symlink() => {
                let is_leaf = queue.is_empty();
                // Allow root-owned ancestor directory symlinks (for example
                // `/home -> var/home` on immutable installations) while still
                // rejecting another user's symlinks and any foreign leaf link.
                let trusted = meta.uid() == writer || (!is_leaf && meta.uid() == 0);
                if !trusted {
                    return Err(Error::ForeignLink {
                        link: built.clone(),
                        target: resolved(&built),
                    });
                }
                if links >= MAX_LINKS {
                    return Err(io_error(&built)(io::Error::from(rustix::io::Errno::LOOP)));
                }
                links += 1;
                let target = fs::read_link(&built).map_err(io_error(&built))?;
                if target.is_absolute() {
                    built.clear();
                } else {
                    built.pop();
                }
                push_steps_front(&mut queue, &target);
            }
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(io_error(&built)(error)),
        }
    }
    Ok(built)
}

fn resolved_once(path: &Path) -> PathBuf {
    match fs::read_link(path) {
        Ok(target) => match path.parent() {
            Some(folder) => folder.join(target),
            None => target,
        },
        Err(_) => path.to_owned(),
    }
}

pub(crate) fn resolved(path: &Path) -> PathBuf {
    let mut path = path.to_owned();
    for _ in 0..MAX_LINKS {
        let next = resolved_once(&path);
        if next == path {
            break;
        }
        path = next;
    }
    path
}

const MAX_LINKS: usize = 40;
// Bounds settings and state TOML reads so malformed or hostile files cannot
// exhaust memory.
const MAX_CONFIG_BYTES: u64 = 1024 * 1024;

fn changed_keys<'a>(was: &'a Table, now: &'a Table) -> impl Iterator<Item = &'a String> {
    let keys: BTreeSet<&String> = was.keys().chain(now.keys()).collect();
    keys.into_iter()
        .filter(|key| was.get(*key) != now.get(*key))
}

#[cfg(test)]
fn encoded<G: Serialize>(value: &G) -> Result<String, toml_edit::ser::Error> {
    let mut document = toml_edit::ser::to_document(value)?;
    for (_, item) in document.as_table_mut().iter_mut() {
        *item = as_written(std::mem::take(item));
    }
    Ok(document.to_string())
}

fn as_written(item: toml_edit::Item) -> toml_edit::Item {
    item.into_array_of_tables()
        .map_or_else(|item| item, toml_edit::Item::ArrayOfTables)
}

/// `value` as the table of keys its file would hold were every key set.
pub fn table_of<G: Serialize>(value: &G) -> Table {
    match Value::try_from(value) {
        Ok(Value::Table(table)) => table,
        _ => Table::new(),
    }
}

struct Layer {
    path: PathBuf,
    text: String,
    table: Table,
}

impl Layer {
    fn line_of(&self, key: &str) -> Option<usize> {
        let document = toml_edit::Document::parse(self.text.as_str()).ok()?;
        let (key, _) = document.as_table().get_key_value(key)?;
        key.span().map(|span| line_at(&self.text, span.start))
    }
}

fn layer(path: &Path, faults: &mut Vec<Fault>) -> Option<Layer> {
    let text = match meridian_files::read_text_bounded(path, MAX_CONFIG_BYTES) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return None,
        Err(error) => {
            faults.push(Fault {
                path: path.to_owned(),
                line: None,
                key: None,
                message: error.to_string(),
            });
            return None;
        }
    };
    match text.parse::<Table>() {
        Ok(table) => Some(Layer {
            path: path.to_owned(),
            text,
            table,
        }),
        Err(error) => {
            faults.push(Fault {
                path: path.to_owned(),
                line: error.span().map(|span| line_at(&text, span.start)),
                key: None,
                message: error.message().to_owned(),
            });
            None
        }
    }
}

fn merge<G: Group>(value: &mut Table, layer: &Layer, faults: &mut Vec<Fault>) {
    let keys = G::keys();
    for (key, new) in &layer.table {
        let was = value.insert(key.clone(), new.clone());
        let refused = match Value::Table(value.clone()).try_into::<G>() {
            Ok(_) => keys::refused(&keys, key, new),
            Err(error) => Some(error.message().to_owned()),
        };
        if let Some(message) = refused {
            match was {
                Some(was) => value.insert(key.clone(), was),
                None => value.remove(key),
            };
            faults.push(Fault {
                path: layer.path.clone(),
                line: layer.line_of(key),
                key: Some(key.clone()),
                message,
            });
        }
    }
}

fn line_at(text: &str, offset: usize) -> usize {
    text[..offset.min(text.len())].matches('\n').count() + 1
}

#[cfg(test)]
mod tests;
