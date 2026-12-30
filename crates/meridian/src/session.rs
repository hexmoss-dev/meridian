//! Being the desktop session: what D-Bus and systemd start finds it, and the
//! programs set to start with the desktop are started.

use std::{
    collections::HashMap,
    ffi::OsString,
    io::{BufRead, BufReader, Write},
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
    sync::{Mutex, PoisonError, mpsc},
    time::Instant,
};

use calloop::RegistrationToken;
use meridian_desktop::{DesktopEntry, StartupWindowMode, launch::Launch, terminal};
use serde::Serialize;
use tracing::{debug, warn};
use zbus::{
    Connection, DynamicType, OwnedVariant, Variant,
    proxy::{CacheProperties, MethodFlags},
};

use crate::{
    accent_icons::{self, AccentIcons},
    spawner::Spawner,
};

const EXPORTED: [&str; 12] = [
    "WAYLAND_DISPLAY",
    "DISPLAY",
    "XAUTHORITY",
    "XDG_CURRENT_DESKTOP",
    "XDG_SESSION_DESKTOP",
    "XDG_SESSION_TYPE",
    "MERIDIAN_SOCKET",
    "DESKTOP_SESSION",
    "XCURSOR_THEME",
    "XCURSOR_SIZE",
    USE_PORTAL,
    "XDG_DATA_DIRS",
];

const USE_PORTAL: &str = "GTK_USE_PORTAL";

const DATA_DIRS: &str = "XDG_DATA_DIRS";

const TARGET: &str = "meridian-session.target";

const SSH_SOCKET: &str = "meridian-keyring-ssh.socket";

/// The session's names, as the environment of everything it runs and of
/// what D-Bus and systemd start.
#[derive(Debug)]
pub struct DesktopSession {
    exported: Vec<(String, String)>,
    accent_icons: AccentIcons,
    bus_address: Option<String>,
    renamer: Option<mpsc::Sender<Vec<(String, String)>>>,
}

impl DesktopSession {
    /// Names the session in `environment`, which everything Meridian runs
    /// gets, then, away from the compositor's thread, tells D-Bus and
    /// systemd and starts the autostart programs, by `spawner` when there
    /// is one.
    pub fn start(environment: &mut Vec<(OsString, OsString)>, spawner: Option<&Spawner>) -> Self {
        let own = |name: &str| std::env::var(name).ok().filter(|value| !value.is_empty());
        for (name, value) in [
            ("XDG_CURRENT_DESKTOP", own("XDG_CURRENT_DESKTOP")),
            ("XDG_SESSION_DESKTOP", own("XDG_SESSION_DESKTOP")),
            ("XDG_SESSION_TYPE", Some("wayland".to_owned())),
            ("DESKTOP_SESSION", own("DESKTOP_SESSION")),
        ] {
            let value = value.unwrap_or_else(|| "meridian".to_owned());
            environment.push((name.into(), value.into()));
        }
        let use_portal = own(USE_PORTAL).unwrap_or_else(|| "1".to_owned());
        environment.push((USE_PORTAL.into(), use_portal.into()));
        if let Some(base) = accent_icons::base() {
            let dirs = accent_icons::with_base(&base, own(DATA_DIRS).as_deref());
            environment.push((DATA_DIRS.into(), dirs.into()));
        }
        let mut exported: Vec<(String, String)> = EXPORTED
            .iter()
            .filter_map(|&name| {
                let value = environment
                    .iter()
                    .rev()
                    .find(|(set, _)| set == name)
                    .map(|(_, value)| value.to_string_lossy().into_owned())
                    .or_else(|| own(name))?;
                Some((name.to_owned(), value))
            })
            .collect();
        if let Some(agent) = keyring_agent() {
            environment.push(("SSH_AUTH_SOCK".into(), agent.clone().into()));
            exported.push(("SSH_AUTH_SOCK".to_owned(), agent));
        }
        let session = Self {
            exported,
            accent_icons: AccentIcons::default(),
            bus_address: bus_address(environment, BusType::Session),
            renamer: None,
        };
        let told = spawner.map(|spawner| spawner.start_session(&session.exported));
        if let Some(Err(error)) = &told {
            warn!("the spawner cannot start the session, so Meridian does: {error}");
        }
        if !matches!(told, Some(Ok(()))) {
            let started = session.exported.clone();
            std::thread::spawn(move || begin(&started));
        }
        session
    }

    /// Has the icons apps draw from Meridian's theme in `accent`,
    /// `0xRRGGBB`.
    pub fn follow_accent(&mut self, accent: u32) {
        self.accent_icons.follow(accent);
    }

    /// Tells D-Bus and systemd of names that changed, for what they start
    /// from now on.
    pub fn rename(&mut self, named: &[(&str, String)]) {
        self.record_renamed(named);
        let renamed: Vec<(String, String)> = named
            .iter()
            .map(|(name, value)| ((*name).to_owned(), value.clone()))
            .collect();
        if renamed.is_empty() {
            return;
        }
        self.send_rename(renamed);
    }

    fn send_rename(&mut self, mut renamed: Vec<(String, String)>) {
        if let Some(sender) = &self.renamer {
            match sender.send(renamed) {
                Ok(()) => return,
                Err(mpsc::SendError(unsent)) => {
                    self.renamer = None;
                    renamed = unsent;
                }
            }
        }
        let (sender, receiver) = mpsc::channel::<Vec<(String, String)>>();
        let address = self.bus_address.clone();
        let started = std::thread::Builder::new()
            .name("session rename".to_owned())
            .spawn(move || {
                let mut connection: Option<Connection> = None;
                for batch in receiver {
                    if connection.is_none() {
                        connection = bus(address.as_deref());
                    }
                    if let Some(bus) = &connection {
                        tell(bus, &batch);
                    }
                }
            });
        match started {
            Ok(_) => {
                let _ = sender.send(renamed);
                self.renamer = Some(sender);
            }
            Err(error) => warn!("cannot start renaming session environment: {error}"),
        }
    }

    fn record_renamed(&mut self, named: &[(&str, String)]) {
        for (name, value) in named {
            if let Some((_, set)) = self.exported.iter_mut().find(|(set, _)| set == name) {
                set.clone_from(value);
            } else {
                self.exported.push(((*name).to_owned(), value.clone()));
            }
        }
    }

    fn unset_names(&self) -> Vec<&str> {
        self.exported
            .iter()
            .map(|(name, _)| name.as_str())
            .filter(|&name| name != DATA_DIRS)
            .collect()
    }

    /// Ends the graphical session for systemd, and takes the session's names
    /// back from it, whose services outlive the session.
    pub fn end(&self) {
        let Some(bus) = session_bus() else {
            return;
        };
        let names = self.unset_names();
        call(&bus, SYSTEMD, "StopUnit", &(TARGET, "replace"));
        call(&bus, SYSTEMD, "UnsetEnvironment", &(names,));
        // Its data directories as they were, which the services that
        // outlive it go on needing, without the accent icons' base.
        if let Some(base) = accent_icons::base()
            && let Some(theirs) = systemd_variable(&bus, DATA_DIRS)
        {
            let left = accent_icons::without_base(&base, &theirs);
            let assignment = format!("{DATA_DIRS}={left}");
            call(&bus, SYSTEMD, "SetEnvironment", &(vec![assignment],));
        }
    }
}

/// Tells the desktop shell to run its actions, from a thread of its own
/// so a slow shell blocks that thread without stalling the compositor. The
/// thread starts with the first action and ends when this is dropped.
#[derive(Debug)]
pub struct ShellActions {
    address: Option<String>,
    sender: Option<mpsc::Sender<(&'static str, Option<OwnedVariant>)>>,
    /// Tells an action again and again while its key is held.
    pub repeat: Option<RegistrationToken>,
    /// Active between exiting Overview for Search and the Search layer taking focus.
    pub search_handoff: Option<Instant>,
}

impl ShellActions {
    /// Tells the shell on the session bus `environment` names, or on
    /// Meridian's own when it names none.
    pub fn new(environment: &[(OsString, OsString)]) -> Self {
        Self {
            address: bus_address(environment, BusType::Session),
            sender: None,
            repeat: None,
            search_handoff: None,
        }
    }

    pub fn activate(&mut self, action: &'static str) {
        self.activate_with(action, None);
    }

    #[cfg(test)]
    pub(crate) fn intercept(&mut self) -> mpsc::Receiver<(&'static str, Option<OwnedVariant>)> {
        let (sender, receiver) = mpsc::channel();
        self.sender = Some(sender);
        receiver
    }

    /// Tells the shell an action, with its parameter when it takes one.
    pub fn activate_with(&mut self, action: &'static str, mut parameter: Option<OwnedVariant>) {
        if let Some(sender) = &self.sender {
            match sender.send((action, parameter)) {
                Ok(()) => return,
                Err(mpsc::SendError((_, unsent))) => {
                    self.sender = None;
                    parameter = unsent;
                }
            }
        }
        let (sender, receiver) = mpsc::channel();
        let address = self.address.clone();
        let started = std::thread::Builder::new()
            .name("shell actions".to_owned())
            .spawn(move || {
                let mut proxy: Option<zbus::Proxy<'static>> = None;
                for (action, parameter) in receiver {
                    if proxy.is_none() {
                        proxy = bus(address.as_deref()).and_then(|bus| shell(&bus));
                    }
                    if let Some(shell) = &proxy
                        && !activate(shell, action, parameter)
                    {
                        proxy = None;
                    }
                }
            });
        match started {
            Ok(_) => {
                let _ = sender.send((action, parameter));
                self.sender = Some(sender);
            }
            Err(error) => warn!("cannot start telling the shell its actions: {error}"),
        }
    }
}

fn shell(bus: &Connection) -> Option<zbus::Proxy<'static>> {
    zbus::block_on(
        zbus::proxy::Builder::new(bus)
            .destination(SHELL.name)
            .path(SHELL.path)
            .interface(SHELL.interface)
            .cache_properties(CacheProperties::No)
            .build(),
    )
    .inspect_err(|error| warn!("cannot tell the shell its actions: {error}"))
    .ok()
}

fn activate(shell: &zbus::Proxy<'_>, action: &str, parameter: Option<OwnedVariant>) -> bool {
    let arguments = (
        action,
        parameter.into_iter().collect::<Vec<_>>(),
        HashMap::<String, OwnedVariant>::new(),
    );
    // A shell that is not running has nothing to be told.
    if let Err(error) = zbus::block_on(shell.call_with_flags::<_, _, ()>(
        "Activate",
        MethodFlags::NO_AUTO_START,
        &arguments,
    )) {
        debug!("the shell did not take {action}: {error}");
        return !matches!(error, zbus::Error::InputOutput(_));
    }
    true
}

#[derive(Clone, Copy)]
struct Destination {
    name: &'static str,
    path: &'static str,
    interface: &'static str,
}

const BUS: Destination = Destination {
    name: "org.freedesktop.DBus",
    path: "/org/freedesktop/DBus",
    interface: "org.freedesktop.DBus",
};

const SHELL: Destination = Destination {
    name: "org.hexmoss.meridian.Shell",
    path: "/org/hexmoss/meridian/Shell",
    interface: "org.gtk.Actions",
};

const SYSTEMD: Destination = Destination {
    name: "org.freedesktop.systemd1",
    path: "/org/freedesktop/systemd1",
    interface: "org.freedesktop.systemd1.Manager",
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BusType {
    Session,
    System,
}

pub(crate) fn bus_address(environment: &[(OsString, OsString)], kind: BusType) -> Option<String> {
    let variable = match kind {
        BusType::System => "DBUS_SYSTEM_BUS_ADDRESS",
        BusType::Session => "DBUS_SESSION_BUS_ADDRESS",
    };
    environment
        .iter()
        .rev()
        .find(|(name, _)| name == variable)
        .map(|(_, address)| address.to_string_lossy().into_owned())
}

pub(crate) fn bus(address: Option<&str>) -> Option<Connection> {
    match address {
        Some(address) => bus_at(address),
        None => session_bus(),
    }
}

pub(crate) fn system_bus(address: Option<&str>) -> Option<Connection> {
    let Some(address) = address else {
        return shared(BusType::System);
    };
    bus_at(address)
}

fn systemd_user_unit_dirs(runtime: &Path) -> Vec<PathBuf> {
    vec![
        meridian_dirs::config_home().join("systemd/user"),
        PathBuf::from("/etc/systemd/user"),
        runtime.join("systemd/user"),
        meridian_dirs::data_home().join("systemd/user"),
        PathBuf::from("/usr/local/lib/systemd/user"),
        PathBuf::from("/usr/lib/systemd/user"),
        PathBuf::from("/lib/systemd/user"),
    ]
}

fn unit_installed_in(dirs: &[PathBuf], name: &str) -> bool {
    // As systemd searches for user units, the first found deciding.
    let unit = dirs
        .iter()
        .map(|directory| directory.join(name))
        .find(|unit| unit.symlink_metadata().is_ok());
    unit.is_some_and(|unit| {
        std::fs::canonicalize(unit).is_ok_and(|target| target != Path::new("/dev/null"))
    })
}

fn keyring_agent() -> Option<String> {
    let runtime = meridian_dirs::runtime_dir()?;
    let agent = runtime.join("meridian/keyring/ssh");
    let installed = unit_installed_in(&systemd_user_unit_dirs(&runtime), SSH_SOCKET);
    (installed || agent.exists()).then(|| agent.to_str().map(ToOwned::to_owned))?
}

fn session_bus() -> Option<Connection> {
    shared(BusType::Session)
}

fn shared(kind: BusType) -> Option<Connection> {
    static SESSION: Mutex<Option<Connection>> = Mutex::new(None);
    static SYSTEM: Mutex<Option<Connection>> = Mutex::new(None);
    let kept = match kind {
        BusType::Session => &SESSION,
        BusType::System => &SYSTEM,
    };
    let mut kept = kept.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(connection) = kept.as_ref() {
        return Some(connection.clone());
    }
    let connected = match kind {
        BusType::Session => zbus::block_on(Connection::session()),
        BusType::System => zbus::block_on(Connection::system()),
    };
    match connected {
        Ok(connection) => Some(kept.insert(connection).clone()),
        Err(error) => {
            warn!("no {kind:?} bus: {error}");
            None
        }
    }
}

fn bus_at(address: &str) -> Option<Connection> {
    zbus::block_on(zbus::connection::Builder::address(address).build())
        .inspect_err(|error| warn!("no bus at {address}: {error}"))
        .ok()
}

fn call(bus: &Connection, to: Destination, method: &str, body: &(impl Serialize + DynamicType)) {
    if let Err(error) =
        zbus::block_on(bus.call_method(Some(to.name), to.path, Some(to.interface), method, body))
    {
        warn!("{}.{method} failed: {error}", to.interface);
    }
}

fn export(exported: &[(String, String)]) {
    let Some(bus) = session_bus() else {
        return;
    };
    tell(&bus, exported);
    // Only once systemd has the names, for the services it starts with the
    // session to find it.
    call(&bus, SYSTEMD, "StartUnit", &(TARGET, "replace"));
}

fn tell(bus: &Connection, exported: &[(String, String)]) {
    let base = accent_icons::base();
    let exported: Vec<(String, String)> = exported
        .iter()
        .map(|(name, value)| match &base {
            Some(base) if name == DATA_DIRS => {
                let theirs = systemd_variable(bus, DATA_DIRS);
                let dirs = accent_icons::with_base(base, Some(theirs.as_deref().unwrap_or(value)));
                (name.clone(), dirs)
            }
            _ => (name.clone(), value.clone()),
        })
        .collect();
    let activation: HashMap<&str, &str> = exported
        .iter()
        .map(|(name, value)| (name.as_str(), value.as_str()))
        .collect();
    call(bus, BUS, "UpdateActivationEnvironment", &(activation,));
    let assignments: Vec<String> = exported
        .iter()
        .map(|(name, value)| format!("{name}={value}"))
        .collect();
    call(bus, SYSTEMD, "SetEnvironment", &(assignments,));
}

fn systemd_variable(bus: &Connection, name: &str) -> Option<String> {
    let environment: OwnedVariant = zbus::block_on(bus.call_method(
        Some(SYSTEMD.name),
        SYSTEMD.path,
        Some(PROPERTIES),
        "Get",
        &(SYSTEMD.interface, "Environment"),
    ))
    .and_then(|reply| reply.body().deserialize())
    .inspect_err(|error| debug!("systemd's environment unread: {error}"))
    .ok()?;
    let assignments = Vec::<String>::try_from(environment).ok()?;
    let prefix = format!("{name}=");
    assignments
        .iter()
        .rev()
        .find_map(|assignment| assignment.strip_prefix(&prefix).map(str::to_owned))
}

pub(crate) fn begin(exported: &[(String, String)]) {
    export(exported);
    autostart(exported);
}

fn autostart(exported: &[(String, String)]) {
    let desktops: Vec<String> = exported
        .iter()
        .find(|(name, _)| name == "XDG_CURRENT_DESKTOP")
        .map(|(_, value)| value.split(':').map(str::to_owned).collect())
        .unwrap_or_default();
    let bus = session_bus();
    let launching = Launch {
        environment: exported
            .iter()
            .map(|(name, value)| (name.clone(), Some(value.clone())))
            .collect(),
        bus: bus.as_ref(),
        ..Launch::default()
    };
    let directories = meridian_desktop::defaults::config_folders()
        .into_iter()
        .map(|directory| directory.join("autostart"));
    let mut seen = std::collections::HashSet::new();
    for directory in directories {
        let Ok(listing) = std::fs::read_dir(&directory) else {
            continue;
        };
        let mut entries: Vec<PathBuf> = listing
            .filter_map(|entry| entry.ok().map(|entry| entry.path()))
            .filter(|path| {
                path.extension()
                    .is_some_and(|extension| extension == "desktop")
            })
            .collect();
        entries.sort();
        for path in entries {
            if path
                .file_name()
                .is_some_and(|name| seen.insert(name.to_owned()))
            {
                launch(&path, &desktops, &launching, bus.as_ref());
            }
        }
    }
}

const PROCESS_GONE: &str = "org.freedesktop.DBus.Error.UnixProcessIdUnknown";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";

pub(crate) fn put_in_scope(bus: &Connection, id: &str, pid: u32) -> String {
    let name = format!(
        "app-meridian-{}-{pid}.scope",
        meridian_desktop::system::unit_escape(id)
    );
    put_in_slice_scope(bus, "app.slice", &name, pid);
    name
}

fn is_process_gone(error: &zbus::Error) -> bool {
    meridian_loop::bus::error_name(error).is_some_and(|name| name.as_str() == PROCESS_GONE)
}

pub(crate) fn put_in_slice_scope(bus: &Connection, slice: &str, name: &str, pid: u32) {
    let properties = vec![
        ("PIDs", Variant::from(vec![pid])),
        ("Slice", Variant::from(slice)),
        ("CollectMode", Variant::from("inactive-or-failed")),
    ];
    let aux: Vec<(String, Vec<(String, Variant<'_>)>)> = Vec::new();
    let started = zbus::block_on(bus.call_method(
        Some(SYSTEMD.name),
        SYSTEMD.path,
        Some(SYSTEMD.interface),
        "StartTransientUnit",
        &(name, "fail", properties, aux),
    ));
    match started {
        Ok(_) => {}
        // A program that ran and ended at once is gone before its pid can be moved.
        Err(error) if is_process_gone(&error) => {
            debug!("{name} ended before it could be put in a scope");
        }
        Err(error) => warn!("{}.StartTransientUnit failed: {error}", SYSTEMD.interface),
    }
}

fn launch(
    path: &std::path::Path,
    desktops: &[String],
    launching: &Launch<'_>,
    bus: Option<&Connection>,
) {
    let Some(name) = path.file_name() else {
        return;
    };
    let Some(entry) = DesktopEntry::load(name.to_string_lossy(), path) else {
        return;
    };
    if !entry.startable() || entry.hidden() || !entry.shown_in(desktops) {
        return;
    }
    let mode = entry.startup_window_mode();
    let control = control_socket_in(&launching.environment);
    register_background(control.as_deref(), &entry, mode);
    let terminal = entry
        .terminal()
        .then(|| {
            let apps = meridian_desktop::apps::all();
            terminal::preferred(&apps, &[]).cloned()
        })
        .flatten();
    let launching = Launch {
        terminal: terminal.as_ref(),
        token: None,
        environment: launching.environment.clone(),
        bus: launching.bus,
        scope: true,
        extra_args: extra_launch_args(&entry, path),
    };
    match zbus::block_on(meridian_desktop::launch::launch(&entry, &[], &launching)) {
        Ok(started) => {
            for launched in started {
                let scope_unit = if launched.scoped {
                    launched.scope_unit
                } else {
                    bus.map(|bus| put_in_scope(bus, entry.app_id(), launched.pid))
                };
                attach_background(
                    control.as_deref(),
                    &entry,
                    mode,
                    launched.pid,
                    scope_unit.as_deref(),
                );
            }
        }
        Err(error) => warn!("cannot autostart {}: {error}", path.display()),
    }
}

fn extra_launch_args(entry: &DesktopEntry, path: &Path) -> Vec<String> {
    match (entry.launch_args(), entry.launch_args_split()) {
        (Some(_), Some(args)) => args,
        (Some(raw), None) => {
            warn!(
                "ignoring malformed X-Meridian-Launch-Args in {}: {raw}",
                path.display()
            );
            Vec::new()
        }
        (None, _) => Vec::new(),
    }
}

fn register_background(socket: Option<&Path>, entry: &DesktopEntry, mode: StartupWindowMode) {
    let (Some(socket), Some(mode_name)) = (socket, mode.as_key_value()) else {
        return;
    };
    let app_id = entry.app_id();
    let wm_class = entry.startup_wm_class();
    let wm_class_word = wm_class.as_deref().unwrap_or("-");
    if !valid_control_word(app_id) || !valid_control_word(wm_class_word) {
        warn!(
            "skipping autostart background registration for {}: control character in desktop entry field",
            entry.path().display()
        );
        return;
    }
    tell_compositor(
        socket,
        &[
            "autostart-background",
            "register",
            mode_name,
            app_id,
            wm_class_word,
            "0",
            "-",
        ],
    );
}

fn attach_background(
    socket: Option<&Path>,
    entry: &DesktopEntry,
    mode: StartupWindowMode,
    pid: u32,
    scope: Option<&str>,
) {
    let Some(socket) = socket.filter(|_| mode != StartupWindowMode::Normal) else {
        return;
    };
    let app_id = entry.app_id();
    let scope_word = scope.unwrap_or("-");
    if !valid_control_word(app_id) || !valid_control_word(scope_word) {
        warn!(
            "skipping autostart background attach for {}: control character in desktop entry or scope",
            entry.path().display()
        );
        return;
    }
    let pid = pid.to_string();
    tell_compositor(
        socket,
        &["autostart-background", "attach", app_id, &pid, scope_word],
    );
}

fn control_socket_in(environment: &[(String, Option<String>)]) -> Option<PathBuf> {
    environment
        .iter()
        .rev()
        .find(|(name, _)| name == "MERIDIAN_SOCKET")
        .and_then(|(_, value)| value.as_deref())
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

fn valid_control_word(word: &str) -> bool {
    !word.is_empty() && !word.chars().any(char::is_control)
}

fn tell_compositor(socket: &Path, words: &[&str]) {
    if words.is_empty() || words.iter().any(|word| !valid_control_word(word)) {
        warn!("autostart compositor registration skipped: invalid control word");
        return;
    }
    let timeout = Some(std::time::Duration::from_secs(1));
    let line = format!("{}\n", words.join("\u{1f}"));
    let sent = UnixStream::connect(socket).and_then(|mut stream| {
        stream.set_read_timeout(timeout)?;
        stream.set_write_timeout(timeout)?;
        stream.write_all(line.as_bytes())?;
        let mut reply = String::new();
        BufReader::new(stream).read_line(&mut reply)?;
        Ok(())
    });
    if let Err(error) = sent {
        debug!("autostart compositor registration skipped: {error}");
    }
}

#[cfg(test)]
mod tests;
