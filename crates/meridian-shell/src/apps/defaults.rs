use std::{
    cell::RefCell,
    path::PathBuf,
    sync::{Arc, OnceLock},
};

use meridian_config::groups;
use meridian_desktop::{
    DesktopEntry,
    defaults::{self, Associations},
    mime::Database,
    terminal,
};

use super::{CATALOG_SETTLING, installed};
use crate::config;

pub(super) const TERMINALS: [&str; 8] = [
    "org.hexmoss.Caret.desktop",
    "org.gnome.Ptyxis.desktop",
    "org.gnome.Console.desktop",
    "foot.desktop",
    "Alacritty.desktop",
    "kitty.desktop",
    "org.kde.konsole.desktop",
    "xterm.desktop",
];

pub(super) const DEFAULT_BROWSER: &str = "default:browser";
pub(super) const DEFAULT_TERMINAL: &str = "default:terminal";

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(super) struct PinnedDefaults {
    pub(super) browser: Option<String>,
    pub(super) terminal: Option<String>,
}

static SHARED_TYPES: OnceLock<Arc<Database>> = OnceLock::new();

thread_local! {
    pub(super) static TYPES: RefCell<Option<Arc<Database>>> = RefCell::default();
    pub(super) static DEFAULTS: RefCell<Option<PinnedDefaults>> = RefCell::default();
}

pub(super) fn shared_types() -> Arc<Database> {
    Arc::clone(SHARED_TYPES.get_or_init(|| Arc::new(Database::load())))
}

/// The file types, read once.
pub fn types() -> Arc<Database> {
    TYPES.with_borrow_mut(|kept| Arc::clone(kept.get_or_insert_with(shared_types)))
}

pub(super) fn set_cached(database: Arc<Database>, defaults: PinnedDefaults) -> bool {
    TYPES.with_borrow_mut(|kept| *kept = Some(database));
    DEFAULTS.with_borrow_mut(|kept| {
        let changed = kept.as_ref().is_some_and(|previous| previous != &defaults);
        *kept = Some(defaults);
        changed
    })
}

pub(super) fn clear_cached() {
    TYPES.take();
    DEFAULTS.take();
}

pub(super) fn resolve_defaults(all: &[DesktopEntry], database: &Database) -> PinnedDefaults {
    let browser = Associations::load()
        .default_for("x-scheme-handler/https", all, database)
        .map(|app| app.id().to_owned());
    let terminal = terminal::preferred(all, &TERMINALS).map(|app| app.id().to_owned());
    PinnedDefaults { browser, terminal }
}

fn pick_default(defaults: &PinnedDefaults, default: &str) -> Option<String> {
    if default == DEFAULT_BROWSER {
        defaults.browser.clone()
    } else {
        defaults.terminal.clone()
    }
}

pub(super) fn default_app(default: &str) -> Option<String> {
    DEFAULTS.with_borrow_mut(|kept| {
        if let Some(defaults) = kept {
            return pick_default(defaults, default);
        }
        if CATALOG_SETTLING.get() {
            return None;
        }
        let all = installed();
        let resolved = resolve_defaults(&all, &types());
        let chosen = pick_default(&resolved, default);
        *kept = Some(resolved);
        chosen
    })
}

pub(super) fn default_for<'a>(kind: &str, all: &'a [DesktopEntry]) -> Option<&'a DesktopEntry> {
    Associations::load().default_for(kind, all, &types())
}

pub(super) fn resolve_pinned(favorites: &[String]) -> Vec<String> {
    favorites
        .iter()
        .filter_map(|id| match id.as_str() {
            DEFAULT_BROWSER | DEFAULT_TERMINAL => default_app(id),
            id => Some(id.to_owned()),
        })
        .collect()
}

/// The desktop file ids of the apps pinned to the dock, in order, the
/// default browser and terminal as the apps they are now.
pub fn pinned() -> Vec<String> {
    resolve_pinned(&config::get::<groups::Dock>().favorite_apps)
}

/// Pins `ids`, in order. The default browser or terminal stays pinned as
/// whichever is the default while it was pinned as such.
pub fn set_pinned(ids: &[String]) {
    let mut kept: Vec<String> = ids.to_vec();
    let was = config::get::<groups::Dock>().favorite_apps;
    for default in [DEFAULT_BROWSER, DEFAULT_TERMINAL] {
        if was.iter().any(|id| id == default)
            && let Some(app) = default_app(default)
            && let Some(place) = kept.iter().position(|id| *id == app)
        {
            default.clone_into(&mut kept[place]);
        }
    }
    config::change::<groups::Dock>(|dock| dock.favorite_apps = kept);
}

pub(super) fn watch_defaults(on_change: impl Fn() + 'static) -> Option<meridian_loop::Task> {
    let mut watch = meridian_files::Watch::new().ok()?;
    let mut paths: Vec<PathBuf> = Vec::new();
    if let Some(mimeapps) = defaults::user_list() {
        paths.push(mimeapps);
    }
    if let Some(config_dir) = defaults::config_folders().into_iter().next() {
        paths.push(config_dir.join("meridian-mimeapps.list"));
        paths.push(config_dir.join("xdg-terminals.list"));
        paths.push(config_dir.join("meridian-xdg-terminals.list"));
    }
    let mut watched = false;
    for path in paths {
        if watch.file(&path).is_ok() {
            watched = true;
        }
    }
    watched.then(|| {
        meridian_loop::Task::start(async move {
            while watch.next().await.is_ok() {
                on_change();
            }
        })
    })
}
