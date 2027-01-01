//! Lazy and watched connection to the Wayland compositor so the portal can
//! answer Settings before a compositor starts and attach once it is reachable.

use std::{
    cell::{Cell, RefCell},
    ffi::{OsStr, OsString},
    mem::MaybeUninit,
    os::{
        fd::OwnedFd,
        unix::{ffi::OsStrExt, net::UnixStream},
    },
    path::{Path, PathBuf},
    rc::{Rc, Weak},
    time::Duration,
};

use futures_util::lock::Mutex as AsyncMutex;
use meridian_toolkit::Display;
use rustix::fs::inotify::{self, CreateFlags, ReadFlags, WatchFlags};
use zbus::{Connection, OwnedVariant};

use crate::{question, wayland::Wayland};

const DEFAULT_WAYLAND_DISPLAY: &str = "wayland-0";
const SYSTEMD_SERVICE: &str = "org.freedesktop.systemd1";
const SYSTEMD_PATH: &str = "/org/freedesktop/systemd1";
const SYSTEMD_MANAGER: &str = "org.freedesktop.systemd1.Manager";
// Bounds the optional systemd user-manager environment query so a stalled
// service cannot hang interactive portal calls.
const SYSTEMD_ENV_TIMEOUT: Duration = Duration::from_secs(2);

pub struct Compositor {
    bus_connection: RefCell<Option<Connection>>,
    display: RefCell<Option<Display>>,
    wayland: RefCell<Option<Rc<Wayland>>>,
    socket_path: RefCell<Option<PathBuf>>,
    on_lost: Rc<dyn Fn()>,
    watch: RefCell<Option<meridian_loop::Source>>,
    connecting: AsyncMutex<()>,
    warned_display: Cell<bool>,
    warned_wayland: Cell<bool>,
    recovered_logged: Cell<bool>,
    weak: Weak<Self>,
}

impl Compositor {
    pub fn connect(on_lost: impl Fn() + 'static) -> Rc<Self> {
        let on_lost: Rc<dyn Fn()> = Rc::new(on_lost);
        let compositor = Rc::new_cyclic(|weak| Self {
            bus_connection: RefCell::default(),
            display: RefCell::default(),
            wayland: RefCell::default(),
            socket_path: RefCell::default(),
            on_lost,
            watch: RefCell::default(),
            connecting: AsyncMutex::new(()),
            warned_display: Cell::new(false),
            warned_wayland: Cell::new(false),
            recovered_logged: Cell::new(false),
            weak: weak.clone(),
        });
        compositor.try_connect_env();
        if !compositor.is_connected() {
            compositor.start_watch();
        }
        compositor
    }

    pub async fn attach_bus(&self, connection: &Connection) {
        self.bus_connection.replace(Some(connection.clone()));
        if !self.is_connected() && allow_systemd_fallback() {
            self.try_connect().await;
        }
    }

    pub async fn ensure_display(&self) -> Option<Display> {
        if let Some(display) = self.display.borrow().clone() {
            return Some(display);
        }
        self.try_connect().await;
        self.display.borrow().clone()
    }

    pub async fn ensure_question(&self) -> bool {
        if question::can_ask() {
            return true;
        }
        self.ensure_display().await.is_some() && question::can_ask()
    }

    pub async fn ensure_wayland(&self) -> Option<Rc<Wayland>> {
        if let Some(wayland) = self.wayland.borrow().clone() {
            return Some(wayland);
        }
        self.try_connect().await;
        self.wayland.borrow().clone()
    }

    pub fn wayland_now(&self) -> Option<Rc<Wayland>> {
        if let Some(wayland) = self.wayland.borrow().clone() {
            return Some(wayland);
        }
        self.try_connect_env();
        self.wayland.borrow().clone()
    }

    pub fn wayland_if_connected(&self) -> Option<Rc<Wayland>> {
        self.wayland.borrow().clone()
    }

    fn is_connected(&self) -> bool {
        self.display.borrow().is_some() && self.wayland.borrow().is_some()
    }

    async fn try_connect(&self) {
        let _turn = self.connecting.lock().await;
        if self.is_connected() {
            return;
        }
        self.try_connect_env();
        if self.is_connected() {
            return;
        }
        let connection = (self.display.borrow().is_none() && allow_systemd_fallback())
            .then(|| self.bus_connection.borrow().clone())
            .flatten();
        if let Some(connection) = connection
            && let Some(path) = systemd_wayland_socket(&connection).await
        {
            self.try_connect_path(Some(&path));
        }
    }

    fn try_connect_env(&self) {
        let target = self.socket_path.borrow().clone();
        self.try_connect_path(target.as_deref());
    }

    fn try_connect_path(&self, socket_path: Option<&Path>) {
        if !self.connect_display_once(socket_path) {
            return;
        }
        self.connect_wayland_once();
        if self.is_connected() {
            self.watch.replace(None);
        }
    }

    fn connect_display_once(&self, socket_path: Option<&Path>) -> bool {
        if self.display.borrow().is_some() {
            return true;
        }
        match connect_display(socket_path) {
            Ok(display) => {
                question::start(&display);
                let on_lost = Rc::clone(&self.on_lost);
                display.on_lost(move || on_lost());
                self.display.replace(Some(display));
                self.socket_path.replace(socket_path.map(Path::to_path_buf));
                if self.warned_display.get() && !self.recovered_logged.replace(true) {
                    tracing::info!("connected to the compositor");
                }
                true
            }
            Err(error) => {
                if !self.warned_display.replace(true) {
                    tracing::warn!(
                        "no display: the portal can read settings but cannot ask anything: {error}"
                    );
                }
                false
            }
        }
    }

    fn connect_wayland_once(&self) {
        if self.wayland.borrow().is_some() {
            return;
        }
        let target = self.socket_path.borrow().clone();
        match connect_wayland(target.as_deref(), Rc::clone(&self.on_lost)) {
            Ok(wayland) => {
                self.wayland.replace(Some(wayland));
            }
            Err(error) => {
                if !self.warned_wayland.replace(true) {
                    tracing::warn!("cannot take pictures of the screen: {error}");
                }
            }
        }
    }

    fn start_watch(&self) {
        let wayland_display = std::env::var_os("WAYLAND_DISPLAY");
        let runtime_dir = meridian_dirs::runtime_dir();
        let Some((folder, target)) =
            watch_target(wayland_display.as_deref(), runtime_dir.as_deref())
        else {
            return;
        };
        let Some((fd, reader_fd)) = open_watch_fds(&folder) else {
            return;
        };
        let systemd_fallback = allow_systemd_fallback();
        let weak = self.weak.clone();
        let watch = meridian_loop::readable(fd, move || {
            let Some(matched) = drain_inotify(&reader_fd, &target, systemd_fallback) else {
                return false;
            };
            let Some(compositor) = weak.upgrade() else {
                return false;
            };
            if compositor.is_connected() {
                return false;
            }
            if matched {
                meridian_loop::spawn(async move {
                    compositor.try_connect().await;
                });
            }
            true
        });
        match watch {
            Ok(source) => {
                self.watch.replace(Some(source));
            }
            Err(error) => {
                tracing::debug!("cannot watch for the compositor socket: {error}");
            }
        }
    }
}

fn open_watch_fds(folder: &Path) -> Option<(OwnedFd, OwnedFd)> {
    let fd = init_inotify(folder)
        .inspect_err(|error| {
            tracing::debug!(
                "cannot watch {} for the compositor socket: {error}",
                folder.display()
            );
        })
        .ok()?;
    let reader_fd = fd
        .try_clone()
        .inspect_err(|error| {
            tracing::debug!("cannot clone compositor socket watch fd: {error}");
        })
        .ok()?;
    Some((fd, reader_fd))
}

#[derive(Debug, thiserror::Error)]
enum DisplayError {
    #[error(transparent)]
    Toolkit(#[from] meridian_toolkit::Error),
    #[error("cannot connect to {}: {source}", path.display())]
    Socket {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
}

fn connect_display(socket_path: Option<&Path>) -> Result<Display, DisplayError> {
    match socket_path {
        None => Ok(Display::connect()?),
        Some(path) => {
            let stream = UnixStream::connect(path).map_err(|source| DisplayError::Socket {
                path: path.to_path_buf(),
                source,
            })?;
            Ok(Display::from_socket(stream)?)
        }
    }
}

fn connect_wayland(
    socket_path: Option<&Path>,
    on_lost: Rc<dyn Fn()>,
) -> Result<Rc<Wayland>, crate::wayland::Error> {
    match socket_path {
        None => Wayland::connect(on_lost),
        Some(path) => {
            let stream = UnixStream::connect(path).map_err(|_| crate::wayland::Error::NoDisplay)?;
            Wayland::from_socket(stream, on_lost)
        }
    }
}

fn init_inotify(folder: &Path) -> Result<OwnedFd, rustix::io::Errno> {
    let fd = inotify::init(CreateFlags::CLOEXEC | CreateFlags::NONBLOCK)?;
    let mask = WatchFlags::CREATE | WatchFlags::MOVED_TO | WatchFlags::ONLYDIR;
    inotify::add_watch(&fd, folder, mask)?;
    Ok(fd)
}

fn drain_inotify(fd: &OwnedFd, target: &OsStr, systemd_fallback: bool) -> Option<bool> {
    let mut buffer = [MaybeUninit::<u8>::uninit(); 4096];
    let mut matched = false;
    let mut reader = inotify::Reader::new(fd, &mut buffer);
    loop {
        match reader.next() {
            Ok(event) => {
                let flags = event.events();
                if flags.contains(ReadFlags::QUEUE_OVERFLOW) {
                    matched = true;
                } else if let Some(name) = event.file_name()
                    && matches_socket_event(
                        OsStr::from_bytes(name.to_bytes()),
                        target,
                        systemd_fallback,
                    )
                {
                    matched = true;
                }
            }
            Err(rustix::io::Errno::INTR) => {}
            Err(rustix::io::Errno::AGAIN) => break,
            Err(error) => {
                tracing::debug!("compositor socket watch stopped: {error}");
                return None;
            }
        }
    }
    Some(matched)
}

fn allow_systemd_fallback() -> bool {
    let wayland_socket = std::env::var_os("WAYLAND_SOCKET");
    let wayland_display = std::env::var_os("WAYLAND_DISPLAY");
    let invocation_id = std::env::var_os("INVOCATION_ID");
    should_query_systemd_env(
        wayland_socket.as_deref(),
        wayland_display.as_deref(),
        invocation_id.as_deref(),
    )
}

fn should_query_systemd_env(
    wayland_socket: Option<&OsStr>,
    wayland_display: Option<&OsStr>,
    invocation_id: Option<&OsStr>,
) -> bool {
    if wayland_socket.is_some_and(|value| !value.is_empty()) {
        return false;
    }
    wayland_display.is_none_or(OsStr::is_empty)
        || invocation_id.is_some_and(|value| !value.is_empty())
}

fn watch_target(
    wayland_display: Option<&OsStr>,
    runtime_dir: Option<&Path>,
) -> Option<(PathBuf, OsString)> {
    let display = wayland_display.filter(|value| !value.is_empty());
    if let Some(display) = display {
        let path = Path::new(display);
        if path.is_absolute() {
            let folder = path.parent()?.to_path_buf();
            let target = path.file_name()?.to_os_string();
            return Some((folder, target));
        }
        return Some((runtime_dir?.to_path_buf(), display.to_os_string()));
    }
    Some((
        runtime_dir?.to_path_buf(),
        OsString::from(DEFAULT_WAYLAND_DISPLAY),
    ))
}

fn matches_socket_event(name: &OsStr, target: &OsStr, systemd_fallback: bool) -> bool {
    if name == target {
        return true;
    }
    if !systemd_fallback {
        return false;
    }
    let Some(name) = name.to_str() else {
        return false;
    };
    let extension = Path::new(name).extension().and_then(OsStr::to_str);
    (name.starts_with("wayland-") && extension != Some("lock"))
        || (name.starts_with("meridian-wayland-") && extension == Some("sock"))
}

fn wayland_socket_from_env(assignments: &[String], runtime_dir: Option<&Path>) -> Option<PathBuf> {
    let display = env_value(assignments, "WAYLAND_DISPLAY")?;
    if display.contains('\0') {
        return None;
    }
    let path = Path::new(display);
    if path.is_absolute() {
        return Some(path.to_path_buf());
    }
    let systemd_runtime = env_value(assignments, "XDG_RUNTIME_DIR")
        .filter(|value| !value.contains('\0'))
        .map(Path::new);
    let runtime = runtime_dir.or(systemd_runtime)?;
    Some(runtime.join(path))
}

fn env_value<'a>(assignments: &'a [String], key: &str) -> Option<&'a str> {
    let prefix = format!("{key}=");
    assignments
        .iter()
        .rev()
        .find_map(|entry| entry.strip_prefix(&prefix))
        .filter(|value| !value.is_empty())
}

async fn systemd_wayland_socket(connection: &Connection) -> Option<PathBuf> {
    let reply = meridian_loop::within(
        SYSTEMD_ENV_TIMEOUT,
        connection.call_method(
            Some(SYSTEMD_SERVICE),
            SYSTEMD_PATH,
            Some(meridian_loop::bus::PROPERTIES),
            "Get",
            &(SYSTEMD_MANAGER, "Environment"),
        ),
    )
    .await?
    .ok()?;
    let environment: OwnedVariant = reply.body().deserialize().ok()?;
    let assignments = Vec::<String>::try_from(environment).ok()?;
    wayland_socket_from_env(&assignments, meridian_dirs::runtime_dir().as_deref())
}

#[cfg(test)]
mod tests;
