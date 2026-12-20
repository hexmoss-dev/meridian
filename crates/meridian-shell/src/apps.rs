//! The installed application a window belongs to, found by its app id,
//! which apps set to their desktop file's name or something close to it.

use meridian_locale::tr;
use std::{
    cell::{Cell, OnceCell, RefCell},
    collections::HashMap,
    ffi::OsStr,
    fs,
    os::{fd::AsFd, unix::ffi::OsStrExt},
    path::Path,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use meridian_config::groups;
use meridian_desktop::{
    Action, DesktopEntry, Target,
    apps::Watcher,
    defaults::Associations,
    launch::{self, Launch},
    mime::Database,
    terminal,
};
use std::path::PathBuf;

use meridian_toolkit::{
    Align, Image, MenuItem, View, WidgetLayout, WidgetLook,
    canvas::{DropShadow, Point},
    icon, image, overlay, picture, themed_icon,
};

use zbus::zvariant::Value;

use crate::config;

const SANDBOX_MARK: &str = "package-x-generic-symbolic";
const WHITE: [f32; 4] = [1.0, 1.0, 1.0, 1.0];

type Listener = (u64, Rc<dyn Fn()>);

thread_local! {
    static INSTALLED: RefCell<Option<Rc<[DesktopEntry]>>> = RefCell::default();
    static CATALOG_SETTLING: Cell<bool> = const { Cell::new(false) };
}

/// Every app installed, read again once one is installed or removed.
pub fn installed() -> Rc<[DesktopEntry]> {
    INSTALLED.with_borrow_mut(|kept| {
        kept.get_or_insert_with(|| meridian_desktop::apps::all().into())
            .clone()
    })
}

/// The apps listed: those whose entries let them show here.
pub fn shown() -> Vec<DesktopEntry> {
    installed()
        .iter()
        .filter(|app| app.shows())
        .cloned()
        .collect()
}

/// Resolves `lookup` against the cached catalog when settled, or scans desktop
/// entries off-thread when settling or missing, passing the outcome to `then`.
pub fn resolve_fresh<T: 'static>(
    mut lookup: impl FnMut(&[DesktopEntry]) -> Option<T> + 'static,
    then: impl FnOnce(Option<T>) + 'static,
) {
    if !CATALOG_SETTLING.get()
        && let Some(found) = lookup(&installed())
    {
        then(Some(found));
        return;
    }
    meridian_loop::spawn(async move {
        let Ok(fresh) = meridian_loop::off_thread(meridian_desktop::apps::all).await else {
            return;
        };
        then(lookup(&fresh));
    });
}

/// The app installed as the desktop file `id`, `.desktop` at its end or
/// not, searched within `all`.
pub fn find_in(all: &[DesktopEntry], id: &str) -> Option<DesktopEntry> {
    let id = id.strip_suffix(".desktop").unwrap_or(id);
    all.iter().find(|app| app.app_id() == id).cloned()
}

/// The app installed as the desktop file `id`, `.desktop` at its end or
/// not.
pub fn find(id: &str) -> Option<DesktopEntry> {
    find_in(&installed(), id)
}

pub struct Apps {
    watcher: Option<RefCell<Watcher>>,
    readable: RefCell<Option<meridian_loop::Source>>,
    found: RefCell<HashMap<String, Option<DesktopEntry>>>,
    listeners: RefCell<Vec<Listener>>,
    next_listener: Cell<u64>,
    reading: Cell<bool>,
    again: Cell<bool>,
    eager: Cell<bool>,
    notified_while_settling: Cell<bool>,
    settling: RefCell<Option<meridian_loop::Source>>,
    burst_started: Cell<Option<Instant>>,
    settle_delay: Duration,
    max_wait: Duration,
    loader: Arc<dyn Fn() -> Vec<DesktopEntry> + Send + Sync>,
}

// Quiet window after the last desktop-entry event before rescanning,
// coalescing rapid package transaction bursts.
const RELOAD_SETTLE: Duration = Duration::from_millis(350);
// Upper bound on coalescing continuous bursts so newly installed apps
// still appear during long package transactions.
const RELOAD_MAX_WAIT: Duration = Duration::from_millis(1500);

impl Apps {
    pub fn new() -> Rc<Self> {
        let watcher = Watcher::new()
            .inspect_err(|error| tracing::warn!("apps installed later are not heard of: {error}"))
            .ok();
        Self::with_loader(
            watcher,
            RELOAD_SETTLE,
            RELOAD_MAX_WAIT,
            Arc::new(meridian_desktop::apps::all),
        )
    }

    fn with_loader(
        watcher: Option<Watcher>,
        settle_delay: Duration,
        max_wait: Duration,
        loader: Arc<dyn Fn() -> Vec<DesktopEntry> + Send + Sync>,
    ) -> Rc<Self> {
        let fd = watcher
            .as_ref()
            .and_then(|watcher| watcher.as_fd().try_clone_to_owned().ok());
        let apps = Rc::new(Self {
            watcher: watcher.map(RefCell::new),
            readable: RefCell::default(),
            found: RefCell::default(),
            listeners: RefCell::default(),
            next_listener: Cell::new(0),
            reading: Cell::new(false),
            again: Cell::new(false),
            eager: Cell::new(false),
            notified_while_settling: Cell::new(false),
            settling: RefCell::default(),
            burst_started: Cell::new(None),
            settle_delay,
            max_wait,
            loader,
        });
        if let Some(fd) = fd {
            let weak = Rc::downgrade(&apps);
            let following = meridian_loop::readable(fd, move || {
                let Some(apps) = weak.upgrade() else {
                    return false;
                };
                if apps
                    .watcher
                    .as_ref()
                    .is_some_and(|watcher| watcher.borrow_mut().changed())
                {
                    apps.schedule_reload();
                }
                true
            });
            match following {
                Ok(following) => {
                    apps.readable.replace(Some(following));
                }
                Err(error) => tracing::warn!("apps installed later are not heard of: {error}"),
            }
        }
        apps
    }

    pub fn settling(&self) -> bool {
        self.settling.borrow().is_some() || self.reading.get() || self.again.get()
    }

    /// Starts a pending debounced reload off-thread immediately after draining
    /// queued watcher events so interactive views do not wait out the settle delay.
    pub fn flush_settling(self: &Rc<Self>) {
        if self
            .watcher
            .as_ref()
            .is_some_and(|watcher| watcher.borrow_mut().changed())
        {
            self.schedule_reload();
        }
        if self.reading.get() {
            if self.again.get() {
                self.eager.set(true);
            }
            return;
        }
        if self.settling.take().is_some() {
            self.reload();
        }
    }

    fn sync_settling(&self) {
        CATALOG_SETTLING.set(self.settling());
    }

    fn schedule_reload(self: &Rc<Self>) {
        if self.reading.get() {
            self.again.set(true);
            self.sync_settling();
            return;
        }
        let now = Instant::now();
        let first = self.burst_started.get().unwrap_or(now);
        self.burst_started.set(Some(first));
        let max_left = self
            .max_wait
            .saturating_sub(now.saturating_duration_since(first));
        let delay = self.settle_delay.min(max_left);
        if delay.is_zero() {
            self.settling.take();
            self.reload();
            return;
        }
        let weak = Rc::downgrade(self);
        let timer = meridian_loop::after(delay, move || {
            if let Some(apps) = weak.upgrade() {
                apps.settling.take();
                apps.reload();
            }
        });
        self.settling.replace(Some(timer));
        self.sync_settling();
    }

    fn reload(self: &Rc<Self>) {
        self.burst_started.set(None);
        self.reading.set(true);
        self.sync_settling();
        let weak = Rc::downgrade(self);
        let loader = Arc::clone(&self.loader);
        meridian_loop::spawn(async move {
            let Ok(entries) = meridian_loop::off_thread(move || loader()).await else {
                if let Some(apps) = weak.upgrade() {
                    apps.reading.set(false);
                    apps.again.set(false);
                    apps.eager.set(false);
                    apps.sync_settling();
                }
                return;
            };
            let Some(apps) = weak.upgrade() else {
                return;
            };
            let unchanged =
                INSTALLED.with_borrow(|kept| kept.as_deref() == Some(entries.as_slice()));
            let more = apps.again.replace(false);
            let eager = apps.eager.replace(false);
            apps.reading.set(false);
            if more {
                if eager {
                    apps.reload();
                } else {
                    apps.schedule_reload();
                }
            }
            let settling = apps.settling();
            if !unchanged {
                INSTALLED.set(Some(entries.into()));
                apps.found.borrow_mut().clear();
            }
            apps.sync_settling();
            if unchanged && (!apps.notified_while_settling.get() || settling) {
                return;
            }
            apps.notified_while_settling.set(settling);
            let listeners: Vec<_> = apps
                .listeners
                .borrow()
                .iter()
                .map(|(_, listener)| Rc::clone(listener))
                .collect();
            for listener in listeners {
                listener();
            }
        });
    }

    /// Runs `listener` when apps are installed or removed.
    pub fn connect_changed(&self, listener: impl Fn() + 'static) -> u64 {
        let id = self.next_listener.get();
        self.next_listener.set(id + 1);
        self.listeners.borrow_mut().push((id, Rc::new(listener)));
        id
    }

    pub fn disconnect(&self, id: u64) {
        self.listeners.borrow_mut().retain(|(kept, _)| *kept != id);
    }

    pub fn for_app_id(&self, app_id: &str) -> Option<DesktopEntry> {
        if let Some(found) = self.found.borrow().get(app_id) {
            return found.clone();
        }
        let found = search(app_id);
        // Settings shows apps by the ids their windows give, after they are
        // removed too.
        if let Some(app) = &found {
            meridian_apps::keep(app_id, app);
        }
        self.found
            .borrow_mut()
            .insert(app_id.to_owned(), found.clone());
        found
    }
}

fn search(app_id: &str) -> Option<DesktopEntry> {
    if app_id.is_empty() {
        return None;
    }
    let all = installed();
    let lower = app_id.to_lowercase();
    if let Some(app) = [app_id, lower.as_str()].into_iter().find_map(|name| {
        let id = format!("{name}.desktop");
        all.iter().find(|app| app.id() == id)
    }) {
        return Some(app.clone());
    }
    all.iter()
        .find(|app| {
            app.startup_wm_class()
                .is_some_and(|class| class.eq_ignore_ascii_case(app_id))
        })
        .or_else(|| all.iter().find(|app| named_like(app, app_id)))
        .cloned()
}

impl Drop for Apps {
    fn drop(&mut self) {
        self.settling.take();
        self.readable.take();
        INSTALLED.take();
        CATALOG_SETTLING.set(false);
    }
}

fn named_like(app: &DesktopEntry, app_id: &str) -> bool {
    let id = app.app_id();
    let last = id.rsplit('.').next().unwrap_or(id);
    id.eq_ignore_ascii_case(app_id) || last.eq_ignore_ascii_case(app_id)
}

/// The Flatpak app a process of `cgroup` runs in, from the scope Flatpak
/// starts each app in: app-flatpak-ID-NUMBER.scope.
pub fn flatpak_of(cgroup: &str) -> Option<String> {
    let scope = cgroup
        .lines()
        .find_map(|line| line.rsplit('/').next()?.strip_prefix("app-flatpak-"))?
        .strip_suffix(".scope")?;
    let (app, number) = scope.rsplit_once('-')?;
    number
        .chars()
        .all(|digit| digit.is_ascii_digit())
        .then(|| app.to_owned())
}

const INTERPRETERS: [&str; 7] = ["python", "perl", "ruby", "node", "java", "bash", "sh"];

/// The app a process is: a Flatpak's id, from the scope it runs in, else
/// the name of its program, or of the script an interpreter runs.
pub fn app_of(pid: u32) -> Option<String> {
    let process = Path::new("/proc").join(pid.to_string());
    if let Some(app) = fs::read_to_string(process.join("cgroup"))
        .ok()
        .and_then(|cgroup| flatpak_of(&cgroup))
    {
        return Some(app);
    }
    let program = fs::read_link(process.join("exe")).ok()?;
    let name = program.file_name()?.to_str()?.to_owned();
    if !INTERPRETERS
        .iter()
        .any(|interpreter| name.starts_with(interpreter))
    {
        return Some(name);
    }
    let arguments = fs::read(process.join("cmdline")).ok()?;
    let script = arguments
        .split(|&byte| byte == 0)
        .skip(1)
        .find(|argument| !argument.is_empty() && !argument.starts_with(b"-"))?;
    Path::new(OsStr::from_bytes(script))
        .file_name()?
        .to_str()
        .map(str::to_owned)
}

/// Whether `app` runs sandboxed, as Flatpak marks the entries it exports.
pub fn sandboxed(app: &DesktopEntry) -> bool {
    app.string("X-Flatpak").is_some()
}

/// The New Window action of the app's desktop file, if it has one.
pub fn new_window_action(app: &DesktopEntry) -> Option<Action> {
    app.actions()
        .into_iter()
        .find(|action| action.id == "new-window")
}

/// Whether the app can have another window: as its entry says it has one
/// main window or not, else as a New Window action says it can; an app
/// started over D-Bus is taken to keep to its one, any other gets another by
/// starting again.
pub fn opens_more_windows(app: &DesktopEntry) -> bool {
    for key in ["SingleMainWindow", "X-GNOME-SingleWindow"] {
        if app.string(key).is_some() {
            return !app.boolean(key);
        }
    }
    new_window_action(app).is_some() || !app.dbus_activatable()
}

const SETTINGS: &str = "io.github.meridian_de.settings.desktop";

fn with_settings(open: impl FnOnce(DesktopEntry) + 'static) {
    resolve_fresh(
        |all| find_in(all, SETTINGS),
        move |settings| {
            if let Some(settings) = settings {
                open(settings);
            } else {
                tracing::warn!("meridian-settings is not installed");
            }
        },
    );
}

/// Opens Settings.
pub fn open_settings() {
    with_settings(|settings| launch(&settings, false));
}

/// Opens Settings at one of its pages, by the name its sidebar keeps it by.
pub fn open_settings_page(page: &str) {
    start_settings(&[page]);
}

/// Opens the settings of the applet `instance`, on the page of `place`,
/// "panel" or "dock", where its applets are set.
pub fn open_applet_settings(place: &str, instance: &str) {
    start_settings(&[place, instance]);
}

fn start_settings(arguments: &[&str]) {
    let arguments: Vec<String> = arguments
        .iter()
        .map(|argument| (*argument).to_owned())
        .collect();
    with_settings(move |settings| {
        let Some(mut command) = settings
            .commands(&[])
            .and_then(|commands| commands.into_iter().next())
        else {
            tracing::warn!("meridian-settings is not installed");
            return;
        };
        command.extend(arguments);
        start(settings, Start::Command(command));
    });
}

thread_local! {
    static DISPLAY: OnceCell<meridian_toolkit::Display> = const { OnceCell::new() };
    static TYPES: OnceCell<Rc<Database>> = const { OnceCell::new() };
}

/// Starts apps from `display` from now on.
pub fn start_from(display: &meridian_toolkit::Display) {
    DISPLAY.with(|kept| {
        let _ = kept.set(display.clone());
    });
}

/// The file types, read once.
pub fn types() -> Rc<Database> {
    TYPES.with(|types| Rc::clone(types.get_or_init(|| Rc::new(Database::load()))))
}

enum Start {
    Open(Vec<Target>),
    Action(Action),
    Command(Vec<String>),
}

const TERMINALS: [&str; 8] = [
    "io.github.meridian_de.caret.desktop",
    "org.gnome.Ptyxis.desktop",
    "org.gnome.Console.desktop",
    "foot.desktop",
    "Alacritty.desktop",
    "kitty.desktop",
    "org.kde.konsole.desktop",
    "xterm.desktop",
];

#[derive(serde::Deserialize)]
struct RevealedReply {
    #[serde(default)]
    revealed: bool,
}

/// Starts `app` as `how` says, with an activation token for it even when
/// its entry does not say it takes one, so that an app that does use the
/// token comes forward. Each process it starts as goes into a scope of its own, and
/// Meridian is told when it ends.
fn start(app: DesktopEntry, how: Start) {
    let token = DISPLAY.with(|display| display.get()?.activation_token(Some(app.app_id())));
    let terminal = app
        .terminal()
        .then(|| {
            let all = installed();
            terminal::preferred(&all, &TERMINALS).cloned()
        })
        .flatten();
    meridian_loop::spawn(async move {
        if matches!(&how, Start::Open(targets) if targets.is_empty())
            && std::env::var_os("MERIDIAN_SOCKET").is_some()
            && meridian_control::ask_json::<RevealedReply>(&["autostart-reveal", app.app_id()])
                .await
                .is_ok_and(|reply| reply.revealed)
        {
            return;
        }
        let bus = meridian_loop::bus::session()
            .await
            .inspect_err(|error| tracing::warn!("no session bus to start apps on: {error}"))
            .ok();
        let launching = Launch {
            token: token.clone(),
            environment: meridian_watchdog::VARIABLES
                .iter()
                .map(|name| ((*name).to_owned(), None))
                .collect(),
            terminal: terminal.as_ref(),
            bus: bus.as_ref(),
            scope: true,
            extra_args: Vec::new(),
        };
        let started = match how {
            Start::Open(targets) => launch::launch(&app, &targets, &launching).await,
            Start::Action(action) => launch::launch_action(&app, &action, &launching).await,
            Start::Command(command) => {
                launch::run(&app, command, &launching).map(|launched| vec![launched])
            }
        };
        match started {
            Ok(started) => {
                for launched in started {
                    if !launched.scoped {
                        meridian_loop::spawn(put_in_scope(app.app_id().to_owned(), launched.pid));
                    }
                }
            }
            Err(error) => tracing::warn!("{error}"),
        }
    });
}

/// Builds an `async_process::Command` wrapped in `systemd-run --user --scope`
/// under `slice` when user systemd is available, returning `(command, scoped)`.
pub fn scoped_command(
    program: &str,
    unit_prefix: &str,
    slice: &str,
    description: Option<&str>,
) -> (async_process::Command, bool) {
    if let Some((systemd_run, prefix)) =
        meridian_desktop::system::scope_prefix(unit_prefix, slice, description)
    {
        let mut command = async_process::Command::new(systemd_run);
        command.args(prefix).arg(program);
        (command, true)
    } else {
        (async_process::Command::new(program), false)
    }
}

/// Moves the process an app started as into a scope named as systemd's
/// conventions for desktops have it: app-LAUNCHER-APPID-RANDOM.scope.
pub async fn put_in_scope(id: String, pid: u32) {
    let name = format!(
        "app-meridian-{}-{pid}.scope",
        meridian_desktop::system::unit_escape(&id)
    );
    let properties = vec![
        ("PIDs", Value::from(vec![pid])),
        ("Slice", Value::from("app.slice")),
        ("CollectMode", Value::from("inactive-or-failed")),
    ];
    let aux: Vec<(&str, Vec<(&str, Value<'_>)>)> = Vec::new();
    let started = async {
        meridian_loop::bus::session()
            .await?
            .call_method(
                Some("org.freedesktop.systemd1"),
                "/org/freedesktop/systemd1",
                Some("org.freedesktop.systemd1.Manager"),
                "StartTransientUnit",
                &(name.as_str(), "fail", properties, aux),
            )
            .await
    };
    if let Err(error) = started.await {
        tracing::warn!("{id} stays out of a scope: {error}");
    }
}

/// What an app's menu does but open it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppChoice {
    NewWindow,
    /// One of the actions its desktop entry offers, by name.
    Run(String),
    /// Pins it to the dock, or unpins it.
    Pin(bool),
}

/// The menu of `app` the dock, Show Apps and Search all give it: `lead`,
/// then New Window, where the app can have another, with what its desktop
/// entry offers, then Pin to Dock or Unpin from Dock as `pinned` says, or
/// neither with no dock to pin to, and `last`. Each of its own items tells
/// what `chose` makes of what it does.
pub fn app_menu_items<M>(
    app: &DesktopEntry,
    lead: Vec<MenuItem<M>>,
    pinned: Option<bool>,
    last: Vec<MenuItem<M>>,
    chose: impl Fn(AppChoice) -> M,
) -> Vec<Vec<MenuItem<M>>> {
    let mut doing = Vec::new();
    if opens_more_windows(app) {
        doing.push(MenuItem::new(
            tr!("new-window"),
            chose(AppChoice::NewWindow),
        ));
    }
    for action in app.actions() {
        if action.id != "new-window" {
            doing.push(MenuItem::new(action.name, chose(AppChoice::Run(action.id))));
        }
    }
    let mut keeping = Vec::new();
    match pinned {
        Some(true) => keeping.push(MenuItem::new(
            tr!("unpin-from-dock"),
            chose(AppChoice::Pin(false)),
        )),
        Some(false) => keeping.push(MenuItem::new(
            tr!("pin-to-dock"),
            chose(AppChoice::Pin(true)),
        )),
        None => {}
    }
    keeping.extend(last);
    vec![lead, doing, keeping]
}

/// What an icon shows.
#[derive(Clone, PartialEq)]
pub enum Face {
    /// The icon theme's by the first of these names it has.
    Themed(Vec<String>),
    Named(String),
    /// What a window of no installed app set as its icon.
    Image(Image),
    /// The picture in a file, as a program applet shows.
    Picture(PathBuf),
}

impl Face {
    /// The icon a program names: the picture in a file at an absolute
    /// path, else the icon theme's.
    pub fn named(icon: String) -> Self {
        if icon.starts_with('/') {
            Self::Picture(PathBuf::from(icon))
        } else {
            Self::Named(icon)
        }
    }

    /// The face of an app's icon.
    pub fn of_app(app: &DesktopEntry) -> Option<Self> {
        app.icon().map(|icon| match icon {
            meridian_desktop::Icon::Named(name) => Self::Named(name),
            meridian_desktop::Icon::File(path) => Self::Picture(path),
        })
    }

    pub fn view<M: 'static>(&self, size: f32) -> View<M> {
        match self {
            Self::Themed(names) => themed_icon(names.clone(), size).into(),
            Self::Named(name) => icon(name.clone(), size).into(),
            Self::Image(held) => image(held).min_size(size, size),
            Self::Picture(path) => picture(path.clone()).min_size(size, size),
        }
    }
}

/// The face of `app`'s icon, or of a program with none.
pub fn app_face(app: Option<&DesktopEntry>) -> Face {
    app.and_then(Face::of_app)
        .unwrap_or_else(|| Face::Named("application-x-executable".to_owned()))
}

/// The icon of `app`, `size` across.
pub fn app_icon<M: 'static>(app: &DesktopEntry, size: f32) -> View<M> {
    app_face(Some(app)).view(size)
}

/// `icon` with the mark of an app that runs sandboxed, `mark` across, when
/// `app` does.
pub fn marked<M: 'static>(app: &DesktopEntry, icon: View<M>, mark: f32) -> View<M> {
    if !sandboxed(app) {
        return icon;
    }
    let shadow = |y: f32, blur: f32, alpha: f32| DropShadow {
        offset: Point { x: 0.0, y },
        blur,
        color: [0.0, 0.0, 0.0, alpha],
    };
    let mark = meridian_toolkit::icon(SANDBOX_MARK, mark)
        .color(WHITE)
        .drop_shadow(shadow(1.0, 2.0, 0.7))
        .drop_shadow(shadow(0.0, 1.0, 0.5))
        .align(Align::End, Align::End);
    overlay![icon, mark].into()
}

/// The face of the app of `windows`, installed as `app` or not: its
/// installed icon first, then the icon a window set for itself.
pub fn face_of(app: Option<&DesktopEntry>, windows: &[crate::wayland::Window]) -> Face {
    let own = windows
        .iter()
        .find(|window| window.icon_image.is_some() || window.icon_name.is_some());
    if let Some(face) = app.and_then(Face::of_app) {
        face
    } else if let Some(image) = own.and_then(|window| window.icon_image.clone()) {
        Face::Image(image)
    } else if let Some(name) = own.and_then(|window| window.icon_name.clone()) {
        Face::Named(name)
    } else {
        Face::Named("application-x-executable".to_owned())
    }
}

const DEFAULT_BROWSER: &str = "default:browser";
const DEFAULT_TERMINAL: &str = "default:terminal";

/// The desktop file ids of the apps pinned to the dock, in order, the
/// default browser and terminal as the apps they are now.
pub fn pinned() -> Vec<String> {
    config::get::<groups::Dock>()
        .favorite_apps
        .iter()
        .filter_map(|id| match id.as_str() {
            DEFAULT_BROWSER | DEFAULT_TERMINAL => default_app(id),
            id => Some(id.to_owned()),
        })
        .collect()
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

fn default_app(default: &str) -> Option<String> {
    let all = installed();
    if default == DEFAULT_BROWSER {
        default_for("x-scheme-handler/https", &all).map(|app| app.id().to_owned())
    } else {
        terminal::preferred(&all, &TERMINALS).map(|app| app.id().to_owned())
    }
}

fn default_for<'a>(kind: &str, all: &'a [DesktopEntry]) -> Option<&'a DesktopEntry> {
    Associations::load().default_for(kind, all, &types())
}

/// Pins the app whose desktop file is `id` to the dock, at its end, or
/// unpins it.
pub fn pin_to_dock(id: &str, pinned: bool) {
    let mut ids = self::pinned();
    ids.retain(|kept| kept != id);
    if pinned {
        ids.push(id.to_owned());
    }
    set_pinned(&ids);
}

/// Starts `app` on `targets`.
pub fn open_with(app: &DesktopEntry, targets: Vec<Target>) {
    start(app.clone(), Start::Open(targets));
}

fn resolve_uri_handler(uri: &str, kind: &str, all: &[DesktopEntry]) -> Option<DesktopEntry> {
    if let Some(app) = default_for(kind, all) {
        return Some(app.clone());
    }
    // The trash is a folder, as what shows folders shows it.
    if uri.starts_with("trash:") {
        return default_for("inode/directory", all).cloned();
    }
    None
}

/// Opens `uri` with what opens it: what opens its scheme, or for a file
/// what opens its type.
pub fn open_uri(uri: &str) {
    let target = Target::of_uri(uri);
    let kind = launch::kind_of(&target, &types());
    let uri = uri.to_owned();
    let failed_uri = uri.clone();
    let failed_kind = if uri.starts_with("trash:") {
        "inode/directory".to_owned()
    } else {
        kind.clone()
    };
    resolve_fresh(
        move |all| resolve_uri_handler(&uri, &kind, all),
        move |app| {
            if let Some(app) = app {
                open_with(&app, vec![target]);
            } else {
                tracing::warn!("nothing opens {failed_uri}, a {failed_kind}");
            }
        },
    );
}

/// Runs the action of `app`'s desktop entry named `action`.
pub fn run_action(app: &DesktopEntry, action: &str) {
    let offered = app
        .actions()
        .into_iter()
        .find(|offered| offered.id == action);
    if let Some(action) = offered {
        start(app.clone(), Start::Action(action));
    } else {
        tracing::warn!("{} has no action {action}", app.id());
    }
}

/// Starts `app`, or asks it for a new window when `new_window` is set and
/// it offers one.
pub fn launch(app: &DesktopEntry, new_window: bool) {
    if new_window && let Some(action) = new_window_action(app) {
        start(app.clone(), Start::Action(action));
        return;
    }
    start(app.clone(), Start::Open(Vec::new()));
}

/// The software manager that can show `app`'s page, where one is
/// installed: the one opening appstream links, which a sandboxed one does
/// only for an app as sandboxed as it, the system's own apps being out of
/// its sight.
pub fn page_shown_by(app: &DesktopEntry) -> Option<DesktopEntry> {
    let all = installed();
    let manager = default_for("x-scheme-handler/appstream", &all)?;
    (sandboxed(app) || !sandboxed(manager)).then(|| manager.clone())
}

/// Opens `app`'s page in the software manager that can show it.
pub fn show_page(app: &DesktopEntry) {
    if let Some(manager) = page_shown_by(app) {
        let uri = format!("appstream://{}", app.app_id());
        open_with(&manager, vec![Target::Uri(uri)]);
    }
}

/// Brings back the window of `app` used last, dialogs aside, or starts it
/// while it has none.
pub fn bring_up(shell: &crate::Shell, app: &DesktopEntry) {
    let window = shell
        .wayland
        .windows()
        .into_iter()
        .filter(|window| window.parent.is_none())
        .filter(|window| {
            shell
                .apps
                .for_app_id(&window.app_id)
                .is_some_and(|found| found.id() == app.id())
        })
        .max_by_key(|window| (window.last_active, window.id));
    match window {
        Some(window) => shell.wayland.activate(window.id),
        None => launch(app, false),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DEMO_APP: &str = "[Desktop Entry]\nType=Application\nName=Demo\nExec=demo\n";

    #[test]
    fn a_flatpak_is_known_by_the_scope_it_runs_in() {
        let cgroup = "0::/user.slice/user-1000.slice/user@1000.service/app.slice/\
                      app-flatpak-org.localsend.localsend_app-3625.scope\n";
        assert_eq!(
            flatpak_of(cgroup).as_deref(),
            Some("org.localsend.localsend_app")
        );
        assert_eq!(
            flatpak_of("0::/user.slice/user-1000.slice/session-2.scope\n"),
            None
        );
    }

    fn drive_for(loop_: &mut meridian_loop::Loop, duration: Duration) {
        let end = Instant::now() + duration;
        while let Some(left) = end.checked_duration_since(Instant::now()) {
            loop_
                .turn(Some(left.min(Duration::from_millis(10))))
                .expect("loop turn");
        }
    }

    #[test]
    fn rapid_desktop_burst_coalesces_into_single_notification() {
        let mut loop_ = meridian_loop::Loop::new().expect("loop");
        let dir = tempfile::tempdir().expect("tempdir");
        let folder = dir.path().to_path_buf();
        let watcher = Watcher::of(vec![folder.clone()]).expect("watcher");
        let load_dir = folder.clone();
        let apps = Apps::with_loader(
            Some(watcher),
            Duration::from_millis(80),
            Duration::from_millis(500),
            Arc::new(move || meridian_desktop::apps::all_in(std::slice::from_ref(&load_dir))),
        );
        INSTALLED.set(Some(Vec::new().into()));
        let notifications = Rc::new(Cell::new(0usize));
        let count = Rc::clone(&notifications);
        apps.connect_changed(move || count.set(count.get() + 1));

        for index in 0..10 {
            let path = folder.join(format!("org.example.App{index}.desktop"));
            fs::write(&path, DEMO_APP).expect("write desktop entry");
            drive_for(&mut loop_, Duration::from_millis(15));
        }
        drive_for(&mut loop_, Duration::from_millis(200));

        assert_eq!(
            notifications.get(),
            1,
            "rapid burst of desktop file writes must coalesce into one notification"
        );
        assert_eq!(installed().len(), 10);
        assert!(!CATALOG_SETTLING.get());
    }

    #[test]
    fn catalog_settling_flag_tracks_pending_reload_window() {
        let mut loop_ = meridian_loop::Loop::new().expect("loop");
        let dir = tempfile::tempdir().expect("tempdir");
        let folder = dir.path().to_path_buf();
        let watcher = Watcher::of(vec![folder.clone()]).expect("watcher");
        let load_dir = folder.clone();
        let _apps = Apps::with_loader(
            Some(watcher),
            Duration::from_millis(120),
            Duration::from_millis(500),
            Arc::new(move || meridian_desktop::apps::all_in(std::slice::from_ref(&load_dir))),
        );
        INSTALLED.set(Some(Vec::new().into()));
        assert!(!CATALOG_SETTLING.get());

        fs::write(folder.join("org.example.New.desktop"), DEMO_APP).expect("write desktop entry");
        drive_for(&mut loop_, Duration::from_millis(30));
        assert!(
            CATALOG_SETTLING.get(),
            "catalog must report settling during debounce window"
        );

        drive_for(&mut loop_, Duration::from_millis(200));
        assert!(
            !CATALOG_SETTLING.get(),
            "catalog must clear settling once reload completes"
        );
        assert_eq!(installed().len(), 1);
    }

    #[test]
    fn flush_settling_starts_pending_reload_without_waiting_settle_delay() {
        let mut loop_ = meridian_loop::Loop::new().expect("loop");
        let dir = tempfile::tempdir().expect("tempdir");
        let folder = dir.path().to_path_buf();
        let watcher = Watcher::of(vec![folder.clone()]).expect("watcher");
        let load_dir = folder.clone();
        let apps = Apps::with_loader(
            Some(watcher),
            Duration::from_secs(2),
            Duration::from_secs(5),
            Arc::new(move || meridian_desktop::apps::all_in(std::slice::from_ref(&load_dir))),
        );
        INSTALLED.set(Some(Vec::new().into()));

        fs::write(folder.join("org.example.Immediate.desktop"), DEMO_APP)
            .expect("write desktop entry");
        apps.flush_settling();
        drive_for(&mut loop_, Duration::from_millis(120));
        assert!(
            !CATALOG_SETTLING.get(),
            "flushed reload must complete before the 2s settle delay"
        );
        assert!(find("org.example.Immediate.desktop").is_some());
        assert!(find_in(&installed(), "org.example.Immediate").is_some());
    }

    #[test]
    fn flush_settling_runs_followup_reload_without_waiting_when_events_arrive_mid_scan() {
        let mut loop_ = meridian_loop::Loop::new().expect("loop");
        let dir = tempfile::tempdir().expect("tempdir");
        let folder = dir.path().to_path_buf();
        let watcher = Watcher::of(vec![folder.clone()]).expect("watcher");
        let load_dir = folder.clone();
        let loads = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let load_count = Arc::clone(&loads);
        let apps = Apps::with_loader(
            Some(watcher),
            Duration::from_secs(2),
            Duration::from_secs(5),
            Arc::new(move || {
                if load_count.fetch_add(1, std::sync::atomic::Ordering::AcqRel) == 0 {
                    std::thread::sleep(Duration::from_millis(60));
                }
                meridian_desktop::apps::all_in(std::slice::from_ref(&load_dir))
            }),
        );
        INSTALLED.set(Some(Vec::new().into()));

        fs::write(folder.join("org.example.First.desktop"), DEMO_APP).expect("write first");
        apps.flush_settling();
        drive_for(&mut loop_, Duration::from_millis(20));
        fs::write(folder.join("org.example.Second.desktop"), DEMO_APP).expect("write second");
        apps.flush_settling();
        drive_for(&mut loop_, Duration::from_millis(150));

        assert!(!CATALOG_SETTLING.get());
        assert!(find("org.example.First").is_some());
        assert!(find("org.example.Second").is_some());
    }

    #[test]
    fn unchanged_desktop_rewrite_skips_listener_notification() {
        let mut loop_ = meridian_loop::Loop::new().expect("loop");
        let dir = tempfile::tempdir().expect("tempdir");
        let folder = dir.path().to_path_buf();
        let path = folder.join("org.example.Same.desktop");
        fs::write(&path, DEMO_APP).expect("write initial desktop entry");
        let initial = meridian_desktop::apps::all_in(std::slice::from_ref(&folder));
        let watcher = Watcher::of(vec![folder.clone()]).expect("watcher");
        let load_dir = folder.clone();
        let apps = Apps::with_loader(
            Some(watcher),
            Duration::from_millis(50),
            Duration::from_millis(250),
            Arc::new(move || meridian_desktop::apps::all_in(std::slice::from_ref(&load_dir))),
        );
        INSTALLED.set(Some(initial.into()));
        let notifications = Rc::new(Cell::new(0usize));
        let count = Rc::clone(&notifications);
        apps.connect_changed(move || count.set(count.get() + 1));

        // Identical rewrite (e.g. package reinstall) should not notify listeners.
        fs::write(&path, DEMO_APP).expect("rewrite identical desktop entry");
        drive_for(&mut loop_, Duration::from_millis(150));
        assert_eq!(
            notifications.get(),
            0,
            "byte-identical desktop entry rewrite must not trigger dock refresh"
        );

        // Actual metadata change notifies listeners once.
        fs::write(&path, DEMO_APP.replace("Name=Demo", "Name=Renamed"))
            .expect("write updated desktop entry");
        drive_for(&mut loop_, Duration::from_millis(150));
        assert_eq!(notifications.get(), 1);
    }

    #[test]
    fn settled_unchanged_followup_notifies_after_mid_burst_notification() {
        let mut loop_ = meridian_loop::Loop::new().expect("loop");
        let dir = tempfile::tempdir().expect("tempdir");
        let folder = dir.path().to_path_buf();
        let path = folder.join("org.example.Removed.desktop");
        fs::write(&path, DEMO_APP).expect("write initial desktop entry");
        let initial = meridian_desktop::apps::all_in(std::slice::from_ref(&folder));
        let watcher = Watcher::of(vec![folder.clone()]).expect("watcher");
        let load_dir = folder.clone();
        let loads = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let load_count = Arc::clone(&loads);
        let apps = Apps::with_loader(
            Some(watcher),
            Duration::from_millis(40),
            Duration::from_millis(200),
            Arc::new(move || {
                if load_count.fetch_add(1, std::sync::atomic::Ordering::AcqRel) == 0 {
                    // Pause the first scan so a second event arrives while reading.
                    std::thread::sleep(Duration::from_millis(60));
                }
                meridian_desktop::apps::all_in(std::slice::from_ref(&load_dir))
            }),
        );
        INSTALLED.set(Some(initial.into()));
        let states = Rc::new(RefCell::new(Vec::<bool>::new()));
        let seen = Rc::clone(&states);
        let apps_ref = Rc::clone(&apps);
        apps.connect_changed(move || seen.borrow_mut().push(apps_ref.settling()));

        // Remove the app, wait for the first scan to start, then trigger a no-op
        // desktop event mid-scan so `more == true` while the follow-up is unchanged.
        fs::remove_file(&path).expect("remove desktop entry");
        drive_for(&mut loop_, Duration::from_millis(55));
        let extra = folder.join("org.example.NoExec.desktop");
        fs::write(&extra, "[Desktop Entry]\nType=Application\nName=Ignored\n")
            .expect("write non-app desktop entry");
        drive_for(&mut loop_, Duration::from_millis(220));

        assert_eq!(
            *states.borrow(),
            vec![true, false],
            "follow-up settled scan must notify once settling ends even when catalog is unchanged"
        );
    }

    #[test]
    fn fallback_terminals_prefer_caret_ahead_of_other_terminals() {
        let dir = tempfile::tempdir().expect("tempdir");
        for (id, name) in [
            ("org.gnome.Ptyxis.desktop", "Ptyxis"),
            ("foot.desktop", "Foot"),
            ("io.github.meridian_de.caret.desktop", "Caret"),
        ] {
            fs::write(
                dir.path().join(id),
                format!(
                    "[Desktop Entry]\nType=Application\nName={name}\nExec=true\n\
                     Categories=System;TerminalEmulator;\n"
                ),
            )
            .expect("write terminal entry");
        }
        let entries = meridian_desktop::apps::all_in(&[dir.path().to_path_buf()]);
        assert_eq!(
            terminal::preferred_in(&[], &entries, &TERMINALS).map(DesktopEntry::id),
            Some("io.github.meridian_de.caret.desktop")
        );

        let without_caret: Vec<DesktopEntry> = entries
            .into_iter()
            .filter(|entry| entry.id() != "io.github.meridian_de.caret.desktop")
            .collect();
        assert_eq!(
            terminal::preferred_in(&[], &without_caret, &TERMINALS).map(DesktopEntry::id),
            Some("org.gnome.Ptyxis.desktop")
        );
    }
}
