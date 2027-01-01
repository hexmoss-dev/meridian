//! `org.freedesktop.impl.portal.Inhibit`: holds compositor idle timers and
//! logind suspend off while a portal inhibition request stays open.

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    future,
    os::fd::OwnedFd,
    rc::{Rc, Weak},
};

use futures_util::{StreamExt as _, stream};
use meridian_loop::bus;
use zbus::{ObjectPath, OwnedObjectPath, OwnedVariant};

use crate::{
    compositor::Compositor,
    options,
    portal::{self, Bus, Call, OBJECT_PATH, Refusal, Registration, Return},
    request::Request,
    session,
    wayland::Wayland,
};

const NAME: &str = "org.freedesktop.impl.portal.Inhibit";
const INTERFACE: &str = r#"<node>
  <interface name="org.freedesktop.impl.portal.Inhibit">
    <method name="Inhibit">
      <arg type="o" name="handle" direction="in"/>
      <arg type="s" name="app_id" direction="in"/>
      <arg type="s" name="window" direction="in"/>
      <arg type="u" name="flags" direction="in"/>
      <arg type="a{sv}" name="options" direction="in"/>
    </method>
    <method name="CreateMonitor">
      <arg type="o" name="handle" direction="in"/>
      <arg type="o" name="session_handle" direction="in"/>
      <arg type="s" name="app_id" direction="in"/>
      <arg type="s" name="window" direction="in"/>
      <arg type="u" name="response" direction="out"/>
    </method>
    <method name="QueryEndResponse">
      <arg type="o" name="session_handle" direction="in"/>
    </method>
    <signal name="StateChanged">
      <arg type="o" name="session_handle"/>
      <arg type="a{sv}" name="state"/>
    </signal>
  </interface>
</node>"#;

const FLAG_LOGOUT: u32 = 1;
const FLAG_SWITCH: u32 = 2;
const FLAG_SUSPEND: u32 = 4;
const FLAG_IDLE: u32 = 8;
const ALL_KNOWN_FLAGS: u32 = FLAG_LOGOUT | FLAG_SWITCH | FLAG_SUSPEND | FLAG_IDLE;
const SUPPORTED_FLAGS: u32 = FLAG_SUSPEND | FLAG_IDLE;
const SESSION_RUNNING: u32 = 1;
const SESSION_ENDING: u32 = 3;
/// Caps active portal inhibitions so runaway callers cannot exhaust fds or
/// memory.
const MAX_INHIBITS: usize = 256;
const MAX_MONITORS: usize = 64;
/// Bounds `app_id` and reason forwarded to `logind.Inhibit`.
const MAX_INHIBIT_TEXT_BYTES: usize = 256;

const LOGIND_SERVICE: &str = "org.freedesktop.login1";
const LOGIND_PATH: &str = "/org/freedesktop/login1";
const LOGIND_MANAGER: &str = "org.freedesktop.login1.Manager";

const SCREENSAVER_SERVICE: &str = "org.freedesktop.ScreenSaver";
const SCREENSAVER_PATH: &str = "/org/freedesktop/ScreenSaver";
const SCREENSAVER_INTERFACE: &str = "org.freedesktop.ScreenSaver";

pub struct Inhibit {
    _registration: Registration,
    _state: Rc<State>,
}

struct Hold {
    owner: Option<String>,
    _task: meridian_loop::Task,
}

struct Monitor {
    owner: Option<String>,
    _registration: session::Exported,
}

struct State {
    compositor: Rc<Compositor>,
    holds: RefCell<HashMap<String, Hold>>,
    monitors: RefCell<HashMap<String, Monitor>>,
    shared_watch: RefCell<Option<meridian_loop::Task>>,
    watch_ready: Cell<bool>,
    screensaver_active: Cell<bool>,
    session_state: Cell<u32>,
}

impl Inhibit {
    pub fn export(bus: &Bus, compositor: &Rc<Compositor>) -> Result<Self, Refusal> {
        let state = Rc::new(State {
            compositor: Rc::clone(compositor),
            holds: RefCell::default(),
            monitors: RefCell::default(),
            shared_watch: RefCell::default(),
            watch_ready: Cell::new(false),
            screensaver_active: Cell::new(false),
            session_state: Cell::new(SESSION_RUNNING),
        });
        let owner_state = Rc::downgrade(&state);
        bus.on_desktop_change(move |owner| {
            if let Some(state) = owner_state.upgrade() {
                state.drop_departed(owner);
            }
        });
        let handler_state = Rc::clone(&state);
        let registration = bus.register(
            OBJECT_PATH,
            (NAME, INTERFACE),
            portal::no_properties,
            move |call| match call.member().as_str() {
                "Inhibit" => handler_state.inhibit(call),
                "CreateMonitor" => handler_state.create_monitor(call),
                "QueryEndResponse" => call.reply(Ok(Return::empty())),
                other => call.reply(Err(portal::unknown_method(other))),
            },
        )?;
        Ok(Self {
            _registration: registration,
            _state: state,
        })
    }
}

impl State {
    fn drop_departed(&self, current_owner: Option<&str>) {
        self.holds
            .borrow_mut()
            .retain(|_, hold| hold.owner.as_deref() == current_owner);
        self.monitors
            .borrow_mut()
            .retain(|_, monitor| monitor.owner.as_deref() == current_owner);
        self.stop_watch_if_unused();
    }

    fn stop_watch_if_unused(&self) {
        if self.monitors.borrow().is_empty() {
            self.shared_watch.take();
            self.watch_ready.set(false);
            self.screensaver_active.set(false);
            self.session_state.set(SESSION_RUNNING);
        }
    }

    fn inhibit(self: &Rc<Self>, call: Call) {
        type Args = (
            OwnedObjectPath,
            String,
            String,
            u32,
            HashMap<String, OwnedVariant>,
        );
        let (handle, app_id, _window, flags, opts) = match call.args::<Args>() {
            Ok(args) => args,
            Err(error) => {
                call.reply(Err(error));
                return;
            }
        };
        if flags == 0 || flags & !ALL_KNOWN_FLAGS != 0 {
            call.reply(Err(portal::invalid("invalid inhibit flags")));
            return;
        }
        if flags & SUPPORTED_FLAGS == 0 {
            call.reply(Ok(Return::empty()));
            return;
        }
        if self.holds.borrow().len() >= MAX_INHIBITS {
            call.reply(Err(portal::failed("too many active inhibitions")));
            return;
        }
        let handle = handle.as_str().to_owned();
        let request = match Request::export(call.bus(), &handle) {
            Ok(request) => request,
            Err(error) => {
                call.reply(Err(error));
                return;
            }
        };
        let reason = options::text(&opts, "reason");
        let reason = if reason.is_empty() {
            "Inhibited by application".to_owned()
        } else {
            truncate_utf8(&reason, MAX_INHIBIT_TEXT_BYTES)
        };
        let who = if app_id.is_empty() {
            "Meridian".to_owned()
        } else {
            truncate_utf8(&app_id, MAX_INHIBIT_TEXT_BYTES)
        };
        let want_idle = flags & FLAG_IDLE != 0;
        let idle_hold = if want_idle {
            self.compositor
                .wayland_now()
                .and_then(|wayland| Wayland::inhibit_idle(&wayland))
        } else {
            None
        };
        let late_idle = (want_idle && idle_hold.is_none()).then(|| Rc::clone(&self.compositor));
        let suspend = flags & FLAG_SUSPEND != 0;
        let owner = call.sender();
        call.reply(Ok(Return::empty()));

        let weak = Rc::downgrade(self);
        let key = handle.clone();
        let task = meridian_loop::Task::start(async move {
            Box::pin(hold_inhibition(
                request, idle_hold, late_idle, suspend, who, reason,
            ))
            .await;
            if let Some(state) = weak.upgrade() {
                state.holds.borrow_mut().remove(&key);
            }
        });
        self.holds
            .borrow_mut()
            .insert(handle, Hold { owner, _task: task });
    }

    fn create_monitor(self: &Rc<Self>, call: Call) {
        type Args = (OwnedObjectPath, OwnedObjectPath, String, String);
        let (handle, session_handle, _app_id, _window) = match call.args::<Args>() {
            Ok(args) => args,
            Err(error) => {
                call.reply(Err(error));
                return;
            }
        };
        if self.monitors.borrow().len() >= MAX_MONITORS {
            call.reply(Err(portal::failed("too many active inhibit monitors")));
            return;
        }
        let _request = match Request::export(call.bus(), handle.as_str()) {
            Ok(request) => request,
            Err(error) => {
                call.reply(Err(error));
                return;
            }
        };
        let session_path = session_handle.as_str().to_owned();
        let weak = Rc::downgrade(self);
        let registration = match session::export(call.bus(), &session_path, None, move |path| {
            if let Some(state) = weak.upgrade() {
                state.monitors.borrow_mut().remove(path);
                state.stop_watch_if_unused();
            }
        }) {
            Ok(registration) => registration,
            Err(error) => {
                call.reply(Err(error));
                return;
            }
        };
        let bus = call.bus().clone();
        let owner = call.sender();
        self.monitors.borrow_mut().insert(
            session_path.clone(),
            Monitor {
                owner,
                _registration: registration,
            },
        );
        call.reply(Ok(Return::with((0u32,))));
        if self.watch_ready.get() {
            emit_state(
                &bus,
                &session_path,
                self.screensaver_active.get(),
                self.session_state.get(),
            );
        }
        if self.shared_watch.borrow().is_none() {
            let watch =
                meridian_loop::Task::start(watch_shared_session_state(bus, Rc::downgrade(self)));
            self.shared_watch.replace(Some(watch));
        }
    }

    fn broadcast_state(&self, bus: &Bus) {
        let active = self.screensaver_active.get();
        let state = self.session_state.get();
        let paths: Vec<String> = self.monitors.borrow().keys().cloned().collect();
        for path in paths {
            emit_state(bus, &path, active, state);
        }
    }
}

#[derive(Debug, Clone, Copy)]
enum MonitorEvent {
    ScreensaverActive(bool),
    ScreensaverPresence(bool),
    Shutdown(bool),
}

fn truncate_utf8(text: &str, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text.to_owned();
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_owned()
}

fn emit_state(bus: &Bus, session_path: &str, screensaver_active: bool, session_state: u32) {
    if let Ok(path) = ObjectPath::try_from(session_path) {
        let mut state = HashMap::new();
        state.insert("screensaver-active", portal::owned(screensaver_active));
        state.insert("session-state", portal::owned(session_state));
        bus.emit(OBJECT_PATH, NAME, "StateChanged", &(path, state));
    }
}

async fn query_screensaver_active(connection: &zbus::Connection) -> bool {
    let Ok(reply) = connection
        .call_method(
            Some(SCREENSAVER_SERVICE),
            SCREENSAVER_PATH,
            Some(SCREENSAVER_INTERFACE),
            "GetActive",
            &(),
        )
        .await
    else {
        return false;
    };
    reply.body().deserialize::<bool>().unwrap_or(false)
}

async fn screensaver_signals(
    connection: &zbus::Connection,
) -> stream::LocalBoxStream<'static, MonitorEvent> {
    match bus::signals(
        connection,
        (
            Some(SCREENSAVER_SERVICE),
            SCREENSAVER_PATH,
            SCREENSAVER_INTERFACE,
        ),
        Some("ActiveChanged"),
    )
    .await
    {
        Ok(signals) => signals
            .filter_map(|msg| async move {
                bus::body::<bool>(&msg).map(MonitorEvent::ScreensaverActive)
            })
            .boxed_local(),
        Err(error) => {
            tracing::debug!("cannot watch screensaver signals for inhibit monitor: {error}");
            stream::pending().boxed_local()
        }
    }
}

async fn screensaver_presence(
    connection: &zbus::Connection,
) -> stream::LocalBoxStream<'static, MonitorEvent> {
    match bus::presence(connection, SCREENSAVER_SERVICE).await {
        Ok(presence) => presence
            .map(MonitorEvent::ScreensaverPresence)
            .boxed_local(),
        Err(error) => {
            tracing::debug!("cannot watch screensaver presence for inhibit monitor: {error}");
            stream::pending().boxed_local()
        }
    }
}

async fn shutdown_signals() -> stream::LocalBoxStream<'static, MonitorEvent> {
    let system = match bus::system().await {
        Ok(system) => system,
        Err(error) => {
            tracing::debug!("no system bus for inhibit monitor: {error}");
            return stream::pending().boxed_local();
        }
    };
    match bus::signals(
        &system,
        (Some(LOGIND_SERVICE), LOGIND_PATH, LOGIND_MANAGER),
        Some("PrepareForShutdown"),
    )
    .await
    {
        Ok(signals) => signals
            .filter_map(|msg| async move { bus::body::<bool>(&msg).map(MonitorEvent::Shutdown) })
            .boxed_local(),
        Err(error) => {
            tracing::debug!("cannot watch logind shutdown for inhibit monitor: {error}");
            stream::pending().boxed_local()
        }
    }
}

async fn watch_shared_session_state(bus: Bus, state: Weak<State>) {
    let connection = bus.connection();
    let active_stream = screensaver_signals(connection).await;
    let presence_stream = screensaver_presence(connection).await;
    let shutdown_stream = shutdown_signals().await;

    let mut screensaver_active = query_screensaver_active(connection).await;
    let mut screensaver_present = true;
    let mut session_state = SESSION_RUNNING;
    if let Some(shared) = state.upgrade() {
        shared.screensaver_active.set(screensaver_active);
        shared.session_state.set(session_state);
        shared.watch_ready.set(true);
        shared.broadcast_state(&bus);
    } else {
        return;
    }

    let mut events = stream::select(
        stream::select(active_stream, presence_stream),
        shutdown_stream,
    );
    while let Some(event) = events.next().await {
        let Some(shared) = state.upgrade() else {
            return;
        };
        let next = match event {
            MonitorEvent::ScreensaverActive(active) => (active, session_state),
            MonitorEvent::ScreensaverPresence(false) => {
                screensaver_present = false;
                (false, session_state)
            }
            MonitorEvent::ScreensaverPresence(true) => {
                let active = if screensaver_present {
                    screensaver_active
                } else {
                    screensaver_present = true;
                    query_screensaver_active(connection).await
                };
                (active, session_state)
            }
            MonitorEvent::Shutdown(starting) => (
                screensaver_active,
                if starting {
                    SESSION_ENDING
                } else {
                    SESSION_RUNNING
                },
            ),
        };
        if next != (screensaver_active, session_state) {
            (screensaver_active, session_state) = next;
            shared.screensaver_active.set(screensaver_active);
            shared.session_state.set(session_state);
            shared.broadcast_state(&bus);
        }
    }
}

async fn hold_inhibition(
    mut request: Request,
    idle_hold: Option<crate::wayland::IdleHold>,
    late_idle: Option<Rc<Compositor>>,
    suspend: bool,
    who: String,
    reason: String,
) {
    let work = async {
        let _idle_hold = match idle_hold {
            Some(hold) => Some(hold),
            None => match late_idle {
                Some(compositor) => compositor
                    .ensure_wayland()
                    .await
                    .and_then(|wayland| Wayland::inhibit_idle(&wayland)),
                None => None,
            },
        };
        let _sleep_fd = if suspend {
            inhibit_logind_sleep(&who, &reason).await
        } else {
            None
        };
        future::pending::<()>().await;
    };
    let _ = request.unless_closed(work).await;
}

async fn inhibit_logind_sleep(who: &str, reason: &str) -> Option<OwnedFd> {
    let system = bus::system()
        .await
        .inspect_err(|error| tracing::warn!("no system bus for sleep inhibition: {error}"))
        .ok()?;
    let reply = system
        .call_method(
            Some(LOGIND_SERVICE),
            LOGIND_PATH,
            Some(LOGIND_MANAGER),
            "Inhibit",
            &("sleep", who, reason, "block"),
        )
        .await
        .inspect_err(|error| tracing::warn!("logind refused sleep inhibition: {error}"))
        .ok()?;
    let fd: zbus::OwnedFd = reply
        .body()
        .deserialize()
        .inspect_err(|error| tracing::warn!("unexpected logind Inhibit reply: {error}"))
        .ok()?;
    Some(fd.into())
}
