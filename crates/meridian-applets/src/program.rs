//! Applets that are programs: a folder with a manifest, `applet.ini`, and
//! the program it names, which the shell runs and talks to in lines of
//! JSON. Found in a source, one runs only once enabled. A source is a
//! folder of applets, or itself an applet's folder.
//!
//! The manifest is a key file:
//!
//! ```ini
//! [Applet]
//! Id=someone/weather
//! Name=Weather
//! Name[de]=Wetter
//! Description=The weather where you are
//! Icon=weather-clear-symbolic
//! Exec=run
//! Places=panel;dock;
//! ```
//!
//! The id is the author and a name; placed more than once, each instance is
//! the id and a number, "someone/weather#2". `Exec` is a path in the folder,
//! run with the folder as its working directory, `MERIDIAN_APPLET_INSTANCE`
//! set to the instance and `MERIDIAN_APPLET_PLACE` to "panel" or "dock"; one
//! that leads out of the folder, by `..` or a link, leaves the applet out.
//! `Places` leaves out the dock unless it names it.
//!
//! The program writes what it shows to its standard output, one JSON
//! object a line, of at most a mebibyte; a longer one is passed over. A
//! line says only what changed; a key left out stays as it was, and null
//! clears it:
//!
//! ```json
//! {"icon": "weather-few-clouds-symbolic", "label": "18°", "tooltip": "Kyiv",
//!  "urgent": false,
//!  "menu": [{"id": "refresh", "label": "Refresh"}, {"separator": true},
//!           {"id": "metric", "label": "Metric", "checked": true},
//!           {"label": "More", "submenu": [{"id": "about", "label": "About"}]}],
//!  "card": {"title": "Kyiv", "widgets": [
//!     {"type": "label", "text": "Partly cloudy", "style": "dim"},
//!     {"type": "row", "icon": "...", "title": "...", "subtitle": "...",
//!      "id": "alerts", "switch": true},
//!     {"type": "row", "title": "...", "id": "open", "button": "Open"},
//!     {"type": "slider", "id": "volume", "value": 0.4, "min": 0, "max": 1, "step": 0.01},
//!     {"type": "progress", "value": 0.7},
//!     {"type": "image", "path": "/a/picture.png"},
//!     {"type": "buttons", "buttons": [{"id": "go", "label": "Go"}]},
//!     {"type": "separator"},
//!     {"type": "list", "id": "city", "items": [{"id": "lviv", "title": "Lviv", "subtitle": "16°"}]}
//!  ]}}
//! ```
//!
//! A widget of a type the shell does not know shows its `text` if it has
//! one, else nothing.
//!
//! An icon is a name from the icon theme or the path of a picture; until
//! the program names one, the manifest's shows. A label shows beside it on
//! the panel; `label_room` is text as wide as the room kept for it, "100%"
//! say, so that its figures changing do not move what is beside it. A
//! primary click opens the card while there is one, else the menu; a
//! secondary click opens the menu. What is done with it comes to the
//! program's standard input, one JSON object a line:
//!
//! ```json
//! {"event": "settings", "settings": {}}
//! {"event": "click", "button": 1}
//! {"event": "scroll", "dx": 0.0, "dy": 1.0}
//! {"event": "menu", "id": "refresh"}
//! {"event": "menu", "id": "metric", "checked": false}
//! {"event": "opened"}
//! {"event": "card", "id": "alerts", "active": false}
//! {"event": "card", "id": "volume", "value": 0.55}
//! {"event": "card", "id": "go"}
//! {"event": "card", "id": "city", "item": "lviv"}
//! {"event": "closed"}
//! ```
//!
//! The settings come first, and again when they change. A click comes only
//! while there is neither card nor menu to open, or with the middle button.
//! A program that ends is started again after a second, then five; one
//! that ends three times in a minute is left broken, its icon showing so
//! and its tooltip and menu the last line it wrote to its standard error,
//! its menu with Restart. A broken one is tried again after five minutes,
//! then every half hour.

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::Arc,
};

use meridian_config::groups::{Dock, EnabledApplet, Panel};
use meridian_desktop::KeyFile;

use crate::{
    Place,
    settings::Setting,
    sources::{self, Kind},
};

/// The source every user has: applets put in their data folder.
pub const LOCAL_SOURCE: &str = "local";
pub const MANIFEST: &str = "applet.ini";
const GROUP: &str = "Applet";
/// The protocol the shell speaks with programs; a manifest's `Protocol=`
/// names the oldest it works with, the first unless it says.
pub const PROTOCOL: u32 = 2;
/// The shell's action that starts an instance's program again, by the
/// instance's name.
pub const RESTART_ACTION: &str = "restart-applet";
/// What the shell does beyond the first protocol, told to a program
/// written for a later one as it starts.
pub const FEATURES: &[&str] = &[
    "resumed",
    "online",
    "visible",
    "style",
    "gauge",
    "readouts",
    "links",
    "settings_action",
    "notify",
];

#[derive(Debug, Clone, PartialEq)]
pub struct Manifest {
    /// "author/name", which it is placed by.
    pub id: String,
    pub name: String,
    pub description: String,
    pub icon: String,
    /// The program, whose folder it runs in.
    pub exec: PathBuf,
    pub places: Vec<Place>,
    /// Whether one shared process serves every instance (`Instances=shared`),
    /// instead of one process per instance.
    pub shared: bool,
    /// The protocol it is written for.
    pub protocol: u32,
    pub folder: PathBuf,
    /// What each instance can be set to, as its `[Setting <key>]` groups
    /// say.
    pub settings: Vec<Setting>,
}

/// Why an applet's manifest was not read.
#[derive(Debug, Clone, thiserror::Error)]
pub enum ManifestError {
    #[error("{}: {source}", .path.display())]
    Unreadable {
        path: PathBuf,
        #[source]
        source: Arc<std::io::Error>,
    },
    #[error("{}: no {key}", .path.display())]
    Missing { path: PathBuf, key: &'static str },
    #[error("{}: the id {id:?} is not author/name", .path.display())]
    Id { path: PathBuf, id: String },
    #[error("{}: the program {exec:?} is not in the applet's folder", .path.display())]
    Outside { path: PathBuf, exec: String },
    #[error("{}: written for protocol {protocol:?}, the shell speaks {PROTOCOL}", .path.display())]
    Protocol { path: PathBuf, protocol: String },
}

impl Manifest {
    /// The manifest in `folder`, translated as the locale has it.
    ///
    /// # Errors
    /// When there is none, or it lacks an id, a name or a program, the id
    /// is not "author/name", or it is written for a later protocol.
    pub fn read(folder: &Path) -> Result<Self, ManifestError> {
        let path = folder.join(MANIFEST);
        let keyfile = KeyFile::load(&path).map_err(|source| ManifestError::Unreadable {
            path: path.clone(),
            source: Arc::new(source),
        })?;
        let string = |key: &str| keyfile.string(GROUP, key);
        let localized = |key: &str| keyfile.locale_string(GROUP, key);
        let missing = |key| ManifestError::Missing {
            path: path.clone(),
            key,
        };
        let id = string("Id").ok_or_else(|| missing("Id"))?;
        let well_formed = id.split_once('/').is_some_and(|(author, name)| {
            !author.is_empty()
                && !name.is_empty()
                && !name.contains('/')
                && !id.contains('#')
                && !id.chars().any(char::is_whitespace)
        });
        if !well_formed {
            return Err(ManifestError::Id { path, id });
        }
        let protocol = match string("Protocol") {
            None => 1,
            Some(protocol) => protocol
                .parse()
                .ok()
                .filter(|protocol| (1..=PROTOCOL).contains(protocol))
                .ok_or(ManifestError::Protocol {
                    path: path.clone(),
                    protocol,
                })?,
        };
        let exec = string("Exec").ok_or_else(|| missing("Exec"))?;
        let exec = inside(folder, &exec).ok_or_else(|| ManifestError::Outside {
            path: path.clone(),
            exec: exec.clone(),
        })?;
        let places = keyfile.strings(GROUP, "Places").map_or_else(
            || vec![Place::Panel],
            |places| {
                places
                    .iter()
                    .filter_map(|place| match place.as_str() {
                        "panel" => Some(Place::Panel),
                        "dock" => Some(Place::Dock),
                        _ => None,
                    })
                    .collect()
            },
        );
        Ok(Self {
            id,
            name: localized("Name").ok_or_else(|| missing("Name"))?,
            description: localized("Description").unwrap_or_default(),
            icon: string("Icon")
                .and_then(|icon| icon_in(folder, icon))
                .unwrap_or_else(|| "application-x-executable-symbolic".to_owned()),
            exec,
            places,
            shared: string("Instances").as_deref() == Some("shared"),
            protocol,
            folder: folder.to_owned(),
            settings: {
                let mut seen = HashSet::new();
                keyfile
                    .groups()
                    .filter_map(|group| Setting::read(&keyfile, group))
                    .filter(|setting| seen.insert(setting.key.clone()))
                    .collect()
            },
        })
    }
}

/// The program `exec` names in `folder`, if it is there: a path relative to
/// the folder, through nothing that leads out of it, a link included, so
/// that approving a folder or a commit approves what runs.
fn inside(folder: &Path, exec: &str) -> Option<PathBuf> {
    let relative = Path::new(exec);
    if relative.components().next().is_none()
        || !relative
            .components()
            .all(|part| matches!(part, std::path::Component::Normal(_)))
    {
        return None;
    }
    let exec = folder.join(relative);
    match exec.canonicalize() {
        Ok(real) => {
            let folder_canon = folder.canonicalize().ok()?;
            (real != folder_canon && real.starts_with(&folder_canon)).then_some(exec)
        }
        // Not there: it fails to start, saying so.
        Err(_) if exec.symlink_metadata().is_err() => Some(exec),
        Err(_) => None,
    }
}

/// The icon `icon` names: the picture in `folder` it names, through
/// nothing that leads out of it, as an absolute path, so that a checkout's
/// own icon shows wherever it was checked out; otherwise an icon of the
/// theme, or a picture by its absolute path. None for a relative path to
/// no file in the folder.
fn icon_in(folder: &Path, icon: String) -> Option<String> {
    if icon.trim().is_empty() {
        return None;
    }
    if Path::new(&icon).is_absolute() {
        return Some(icon);
    }
    match inside(folder, &icon) {
        Some(picture) if picture.is_file() => Some(picture.to_string_lossy().into_owned()),
        _ if icon.contains('/') => None,
        _ => Some(icon),
    }
}

/// Where applets put in by hand are: `meridian/applets` in the user's data
/// folder.
pub fn local_folder() -> PathBuf {
    meridian_dirs::data_home().join("meridian").join("applets")
}

/// The applet in `source`, or those in each folder under it, those whose
/// manifest cannot be read left out.
pub fn scan(source: &Path) -> Vec<Manifest> {
    let (found, unread) = scan_all(source);
    for (_, error) in unread {
        tracing::warn!("leaving out an applet: {error}");
    }
    found
}

fn scan_all(source: &Path) -> (Vec<Manifest>, Vec<(PathBuf, ManifestError)>) {
    let folders: Vec<PathBuf> = if source.join(MANIFEST).is_file() {
        vec![source.to_owned()]
    } else {
        let Ok(entries) = std::fs::read_dir(source) else {
            return (Vec::new(), Vec::new());
        };
        entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|folder| folder.join(MANIFEST).is_file())
            .collect()
    };
    let (mut found, mut unread) = (Vec::new(), Vec::new());
    for folder in folders {
        match Manifest::read(&folder) {
            Ok(manifest) => found.push(manifest),
            Err(error) => unread.push((folder, error)),
        }
    }
    found.sort_by(|a, b| a.name.cmp(&b.name));
    unread.sort_by(|a, b| a.0.cmp(&b.0));
    (found, unread)
}

/// An applet found in a source.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    pub source: String,
    /// The commit a repository offers it at, empty in a folder.
    pub commit: String,
    pub manifest: Manifest,
}

/// The folder of an applet in a source whose manifest cannot be read, and
/// why.
#[derive(Debug, Clone)]
pub struct Unreadable {
    pub source: String,
    pub folder: PathBuf,
    pub error: ManifestError,
}

/// Where applets are looked for, and which are enabled from where, as a
/// thread can take it.
#[derive(Debug, Clone)]
pub struct Places {
    local: PathBuf,
    sources: Vec<sources::Source>,
    enabled: HashMap<String, (String, String)>,
}

impl Places {
    pub fn of(panel: &Panel) -> Self {
        Self {
            local: local_folder(),
            sources: sources::sources(panel),
            enabled: enabled(panel),
        }
    }

    /// Every applet found: in the user's folder, then in each source added;
    /// and those whose manifest cannot be read. It reads them all, so is
    /// run off the main loop.
    pub fn found(&self) -> (Vec<Found>, Vec<Unreadable>) {
        let (mut found, mut unreadable) = (Vec::new(), Vec::new());
        let mut in_folder = |source: &str, commit: &str, folder: &Path| {
            let (manifests, unread) = scan_all(folder);
            found.extend(manifests.into_iter().map(|manifest| Found {
                source: source.to_owned(),
                commit: commit.to_owned(),
                manifest,
            }));
            unreadable.extend(unread.into_iter().map(|(folder, error)| Unreadable {
                source: source.to_owned(),
                folder,
                error,
            }));
        };
        in_folder(LOCAL_SOURCE, "", &self.local);
        for source in &self.sources {
            let folder = source.folder();
            let commit = match source.kind {
                Kind::Git => match sources::head(&folder) {
                    Some(commit) => commit,
                    None => continue,
                },
                Kind::Folder => String::new(),
            };
            in_folder(&source.name, &commit, &folder);
        }
        (found, unreadable)
    }

    async fn check_out_missing(&self) {
        let mut approved: Vec<(&str, &str)> = (self.enabled.values())
            .map(|(source, commit)| (source.as_str(), commit.as_str()))
            .collect();
        approved.sort_unstable();
        approved.dedup();
        for (source, commit) in approved {
            let from_repository =
                (self.sources.iter()).any(|kept| kept.name == source && kept.kind == Kind::Git);
            let into = sources::checkout_folder(source, commit);
            if !from_repository || !sources::is_commit(commit) || into.is_dir() {
                continue;
            }
            let clone = sources::clone_folder(source);
            if let Err(error) = sources::check_out(&clone, commit, &into).await {
                tracing::warn!("checking out {source} at {commit} again: {error}");
            }
        }
    }

    /// The applets enabled, by id, as found where each was enabled from:
    /// the user's folder, a folder added, or a repository at the commit
    /// approved. Each folder is read once, off the main loop.
    pub fn runnable(&self) -> HashMap<String, Manifest> {
        let mut wanted: HashMap<PathBuf, Vec<&str>> = HashMap::new();
        for (id, (source, commit)) in &self.enabled {
            let folder = if source == LOCAL_SOURCE {
                self.local.clone()
            } else {
                let Some(source) = self.sources.iter().find(|kept| kept.name == *source) else {
                    continue;
                };
                match source.kind {
                    Kind::Git if !sources::is_commit(commit) => continue,
                    Kind::Git => sources::checkout_folder(&source.name, commit),
                    Kind::Folder => source.folder(),
                }
            };
            wanted.entry(folder).or_default().push(id);
        }
        wanted
            .into_iter()
            .flat_map(|(folder, ids)| {
                scan(&folder)
                    .into_iter()
                    .filter(move |manifest| ids.contains(&manifest.id.as_str()))
            })
            .map(|manifest| (manifest.id.clone(), manifest))
            .collect()
    }
}

/// [`Places::found`], read on a thread.
pub async fn found(panel: &Panel) -> (Vec<Found>, Vec<Unreadable>) {
    let places = Places::of(panel);
    meridian_loop::off_thread(move || places.found())
        .await
        .unwrap_or_default()
}

/// [`Places::runnable`], read on a thread once what is approved from a
/// repository and not checked out is checked out again.
pub async fn runnable(panel: &Panel) -> HashMap<String, Manifest> {
    let places = Places::of(panel);
    places.check_out_missing().await;
    meridian_loop::off_thread(move || places.runnable())
        .await
        .unwrap_or_default()
}

/// The applets enabled, by id: the source and the commit approved.
pub fn enabled(panel: &Panel) -> HashMap<String, (String, String)> {
    panel
        .enabled_applets
        .iter()
        .map(|(id, enabled)| (id.clone(), (enabled.source.clone(), enabled.commit.clone())))
        .collect()
}

/// Moves every applet enabled from the source `source` to `commit`, at
/// once, for none to run from one commit while others run from the next.
pub fn move_enabled(panel: &mut Panel, source: &str, commit: &str) {
    for enabled in panel.enabled_applets.values_mut() {
        if enabled.source == source {
            commit.clone_into(&mut enabled.commit);
        }
    }
}

/// Disables the applets enabled that are placed nowhere, on no display's
/// panel and not in `dock`, for placing one again to ask again. Returns the
/// disabled ids so callers can delete their shared folders once on the UI
/// loop.
pub fn disable_unplaced(panel: &mut Panel, dock: &Dock) -> Vec<String> {
    let placed = crate::instances_anywhere(panel, dock);
    let mut disabled = Vec::new();
    panel.enabled_applets.retain(|id, _| {
        let kept = placed.iter().any(|instance| crate::kind(instance) == id);
        if !kept {
            disabled.push(id.clone());
        }
        kept
    });
    disabled.sort();
    disabled
}

/// Enables the applet `id` as approved: from a source, at a commit; with
/// none, disables it.
pub fn set_enabled(panel: &mut Panel, id: &str, approved: Option<(&str, &str)>) {
    match approved {
        Some((source, commit)) => {
            panel.enabled_applets.insert(
                id.to_owned(),
                EnabledApplet {
                    source: source.to_owned(),
                    commit: commit.to_owned(),
                },
            );
        }
        None => {
            panel.enabled_applets.remove(id);
        }
    }
}

#[cfg(test)]
mod tests;
