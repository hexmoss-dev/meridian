//! org.freedesktop.impl.portal.InputCapture: the keyboard and pointer taken
//! for an app the user allowed it, once the pointer crosses a barrier at the
//! edge of the screen, as an app sharing them with another computer does.
//! The compositor takes them and sends them to the app over EIS.

use meridian_locale::tr;
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet, VecDeque},
    os::fd::OwnedFd,
    rc::{Rc, Weak},
};

use futures_channel::oneshot;
use futures_util::{StreamExt, lock::Mutex};
use meridian_toolkit::accelerator;
use zbus::{ObjectPath, OwnedObjectPath};

use crate::{
    clipboard,
    compositor::Compositor,
    options,
    portal::{self, Bus, Call, OBJECT_PATH, Properties, Refusal, Registration, Response, Return},
    protocols::input_capture::{
        meridian_input_capture_session_v1::{self, MeridianInputCaptureSessionV1},
        meridian_input_capture_v1::Capability,
    },
    question::{self, Extra, Question, Text},
    request::Request,
    session,
    wayland::{Sink, Wayland},
};

const NAME: &str = "org.freedesktop.impl.portal.InputCapture";
const INTERFACE: &str = r#"<node>
  <interface name="org.freedesktop.impl.portal.InputCapture">
    <method name="CreateSession">
      <arg type="o" name="handle" direction="in"/>
      <arg type="o" name="session_handle" direction="in"/>
      <arg type="s" name="app_id" direction="in"/>
      <arg type="s" name="parent_window" direction="in"/>
      <arg type="a{sv}" name="options" direction="in"/>
      <arg type="u" name="response" direction="out"/>
      <arg type="a{sv}" name="results" direction="out"/>
    </method>
    <method name="GetZones">
      <arg type="o" name="handle" direction="in"/>
      <arg type="o" name="session_handle" direction="in"/>
      <arg type="s" name="app_id" direction="in"/>
      <arg type="a{sv}" name="options" direction="in"/>
      <arg type="u" name="response" direction="out"/>
      <arg type="a{sv}" name="results" direction="out"/>
    </method>
    <method name="SetPointerBarriers">
      <arg type="o" name="handle" direction="in"/>
      <arg type="o" name="session_handle" direction="in"/>
      <arg type="s" name="app_id" direction="in"/>
      <arg type="a{sv}" name="options" direction="in"/>
      <arg type="aa{sv}" name="barriers" direction="in"/>
      <arg type="u" name="zone_set" direction="in"/>
      <arg type="u" name="response" direction="out"/>
      <arg type="a{sv}" name="results" direction="out"/>
    </method>
    <method name="Enable">
      <arg type="o" name="session_handle" direction="in"/>
      <arg type="s" name="app_id" direction="in"/>
      <arg type="a{sv}" name="options" direction="in"/>
      <arg type="u" name="response" direction="out"/>
      <arg type="a{sv}" name="results" direction="out"/>
    </method>
    <method name="Disable">
      <arg type="o" name="session_handle" direction="in"/>
      <arg type="s" name="app_id" direction="in"/>
      <arg type="a{sv}" name="options" direction="in"/>
      <arg type="u" name="response" direction="out"/>
      <arg type="a{sv}" name="results" direction="out"/>
    </method>
    <method name="Release">
      <arg type="o" name="session_handle" direction="in"/>
      <arg type="s" name="app_id" direction="in"/>
      <arg type="a{sv}" name="options" direction="in"/>
      <arg type="u" name="response" direction="out"/>
      <arg type="a{sv}" name="results" direction="out"/>
    </method>
    <method name="ConnectToEIS">
      <arg type="o" name="session_handle" direction="in"/>
      <arg type="s" name="app_id" direction="in"/>
      <arg type="a{sv}" name="options" direction="in"/>
      <arg type="h" name="fd" direction="out"/>
    </method>
    <signal name="Disabled">
      <arg type="o" name="session_handle" direction="out"/>
      <arg type="a{sv}" name="options" direction="out"/>
    </signal>
    <signal name="Activated">
      <arg type="o" name="session_handle" direction="out"/>
      <arg type="a{sv}" name="options" direction="out"/>
    </signal>
    <signal name="Deactivated">
      <arg type="o" name="session_handle" direction="out"/>
      <arg type="a{sv}" name="options" direction="out"/>
    </signal>
    <signal name="ZonesChanged">
      <arg type="o" name="session_handle" direction="out"/>
      <arg type="a{sv}" name="options" direction="out"/>
    </signal>
    <property name="SupportedCapabilities" type="u" access="read"/>
    <property name="version" type="u" access="read"/>
  </interface>
</node>"#;
const VERSION: u32 = 1;
const KEYBOARD: u32 = 1;
const POINTER: u32 = 2;
const SUPPORTED: u32 = KEYBOARD | POINTER;
// Caps concurrent input capture sessions to bound D-Bus paths and compositor objects.
const MAX_SESSIONS: usize = 64;
// Caps queued ConnectToEIS calls per session to bound pending tasks and EIS requests.
const MAX_PENDING_CONNECTS: usize = 16;
// Caps pointer barriers per SetPointerBarriers call to bound compositor barrier checks.
const MAX_BARRIERS: usize = 64;
// Caps in-flight barrier commits (including cancelled commits awaiting compositor BarriersDone).
const MAX_INFLIGHT_BARRIER_COMMITS: usize = 16;

struct PendingCommit {
    id: u64,
    refused: Vec<u32>,
    done: Option<oneshot::Sender<Vec<u32>>>,
}

#[derive(Default)]
struct BarrierState {
    lock: Mutex<()>,
    next_id: Cell<u64>,
    queue: RefCell<VecDeque<PendingCommit>>,
}

struct ActiveBarrierCommit<'a> {
    state: &'a BarrierState,
    id: u64,
    armed: Cell<bool>,
}

impl Drop for ActiveBarrierCommit<'_> {
    fn drop(&mut self) {
        if !self.armed.get() {
            return;
        }
        if let Some(entry) = self
            .state
            .queue
            .borrow_mut()
            .iter_mut()
            .find(|entry| entry.id == self.id)
        {
            entry.done = None;
        }
    }
}

impl BarrierState {
    fn refuse(&self, barrier_id: u32) {
        if let Some(front) = self.queue.borrow_mut().front_mut()
            && front.done.is_some()
        {
            front.refused.push(barrier_id);
        }
    }

    fn finish(&self) {
        if let Some(entry) = self.queue.borrow_mut().pop_front()
            && let Some(done) = entry.done
        {
            let _ = done.send(entry.refused);
        }
    }

    fn cancel(&self) {
        self.queue.borrow_mut().clear();
    }

    async fn commit(
        &self,
        still_open: impl Fn() -> bool,
        send: impl FnOnce() -> bool,
    ) -> Option<Vec<u32>> {
        let _turn = self.lock.lock().await;
        if !still_open() || self.queue.borrow().len() >= MAX_INFLIGHT_BARRIER_COMMITS {
            return None;
        }
        let id = self.next_id.get().wrapping_add(1);
        self.next_id.set(id);
        let (done, set) = oneshot::channel();
        self.queue.borrow_mut().push_back(PendingCommit {
            id,
            refused: Vec::new(),
            done: Some(done),
        });
        let guard = ActiveBarrierCommit {
            state: self,
            id,
            armed: Cell::new(true),
        };
        if !send() {
            guard.armed.set(false);
            self.queue.borrow_mut().retain(|entry| entry.id != id);
            return Some(Vec::new());
        }
        let Ok(refused) = set.await else {
            return None;
        };
        guard.armed.set(false);
        if !still_open() {
            return None;
        }
        Some(refused)
    }
}

struct PendingPath<'a> {
    creating: &'a RefCell<HashSet<String>>,
    path: String,
}

impl Drop for PendingPath<'_> {
    fn drop(&mut self) {
        self.creating.borrow_mut().remove(&self.path);
    }
}

struct CaptureSession {
    path: String,
    compositor: MeridianInputCaptureSessionV1,
    wayland: Weak<Wayland>,
    destroyed: Cell<bool>,
    zone_set: Cell<u32>,
    barriers: BarrierState,
    connecting: RefCell<VecDeque<oneshot::Sender<Option<OwnedFd>>>>,
    _registration: session::Exported,
    _listening: meridian_loop::Task,
}

impl CaptureSession {
    fn destroy(&self) {
        if !self.destroyed.replace(true) {
            self.compositor.destroy();
            if let Some(wayland) = self.wayland.upgrade() {
                wayland.flush();
            }
        }
    }
}

impl Drop for CaptureSession {
    fn drop(&mut self) {
        self.destroy();
    }
}

pub struct InputCapture {
    _registration: Registration,
    _captures: Rc<Captures>,
}

struct Captures {
    bus: Bus,
    compositor: Rc<Compositor>,
    sessions: RefCell<HashMap<String, Rc<CaptureSession>>>,
    creating: RefCell<HashSet<String>>,
    weak: Weak<Self>,
}

impl InputCapture {
    pub fn export(bus: &Bus, compositor: &Rc<Compositor>) -> Result<Self, Refusal> {
        let captures = Rc::new_cyclic(|weak| Captures {
            bus: bus.clone(),
            compositor: Rc::clone(compositor),
            sessions: RefCell::default(),
            creating: RefCell::default(),
            weak: weak.clone(),
        });
        let answering = Rc::clone(&captures);
        let registration = bus.register(
            OBJECT_PATH,
            (NAME, INTERFACE),
            |property| match property {
                "SupportedCapabilities" => Some(portal::owned(SUPPORTED)),
                "version" => Some(portal::owned(VERSION)),
                _ => None,
            },
            move |call| answering.answer(call),
        )?;
        Ok(Self {
            _registration: registration,
            _captures: captures,
        })
    }
}

fn succeeded(results: impl IntoIterator<Item = (&'static str, zbus::OwnedVariant)>) -> Return {
    let results = results
        .into_iter()
        .map(|(key, value)| (key.to_owned(), value))
        .collect();
    portal::response(Response::Success, results)
}

impl Captures {
    fn answer(&self, call: Call) {
        let Some(captures) = self.weak.upgrade() else {
            return;
        };
        let method = call.member();
        match method.as_str() {
            "CreateSession" => Self::answer_create_session(captures, call),
            "GetZones" => {
                let answered = call
                    .args::<(OwnedObjectPath, OwnedObjectPath, String, Properties)>()
                    .and_then(|(_, path, _, _)| self.zones(path.as_str()));
                call.reply(answered);
            }
            "SetPointerBarriers" => Self::answer_set_barriers(captures, call),
            "Enable" | "Disable" | "Release" => {
                let answered = call
                    .args::<(OwnedObjectPath, String, Properties)>()
                    .and_then(|(path, _, options)| self.switch(&method, path.as_str(), &options))
                    .map(|()| succeeded([]));
                call.reply(answered);
            }
            "ConnectToEIS" => self.answer_connect_to_eis(call),
            _ => call.reply(Err(portal::unknown_method(&method))),
        }
    }

    fn answer_create_session(captures: Rc<Self>, call: Call) {
        type CreateArgs = (OwnedObjectPath, OwnedObjectPath, String, String, Properties);
        let (handle, path, app_id, parent_window, options) = match call.args::<CreateArgs>() {
            Ok(args) => args,
            Err(refused) => {
                call.reply(Err(refused));
                return;
            }
        };
        let asked = number(&options, "capabilities") & SUPPORTED;
        meridian_loop::spawn(async move {
            let answer = captures
                .create(
                    handle.as_str(),
                    path.as_str(),
                    &app_id,
                    &parent_window,
                    asked,
                    call.sender(),
                )
                .await;
            call.reply(answer);
        });
    }

    fn answer_set_barriers(captures: Rc<Self>, call: Call) {
        type BarrierArgs = (
            OwnedObjectPath,
            OwnedObjectPath,
            String,
            Properties,
            Vec<Properties>,
            u32,
        );
        let (handle, path, _, _, barriers, zone_set) = match call.args::<BarrierArgs>() {
            Ok(args) => args,
            Err(refused) => {
                call.reply(Err(refused));
                return;
            }
        };
        meridian_loop::spawn(async move {
            let answer = captures
                .set_barriers(handle.as_str(), path.as_str(), &barriers, zone_set)
                .await;
            call.reply(answer);
        });
    }

    fn answer_connect_to_eis(&self, call: Call) {
        let session = match call
            .args::<(OwnedObjectPath, String, Properties)>()
            .and_then(|(path, _, _)| self.session(path.as_str()))
        {
            Ok(session) => session,
            Err(refused) => {
                call.reply(Err(refused));
                return;
            }
        };
        let answered = {
            let mut connecting = session.connecting.borrow_mut();
            if let Err(refused) = validate_pending_connects(connecting.len()) {
                call.reply(Err(refused));
                return;
            }
            let (answer, answered) = oneshot::channel();
            connecting.push_back(answer);
            answered
        };
        session.compositor.connect();
        if let Some(wayland) = self.compositor.wayland_if_connected() {
            wayland.flush();
        }
        meridian_loop::spawn(async move {
            let answer = answered
                .await
                .ok()
                .flatten()
                .map(clipboard::fd_answer)
                .ok_or_else(|| {
                    portal::failed("the compositor gave no connection to receive input on")
                });
            call.reply(answer);
        });
    }

    fn session(&self, path: &str) -> Result<Rc<CaptureSession>, Refusal> {
        self.sessions
            .borrow()
            .get(path)
            .cloned()
            .ok_or_else(|| portal::denied(format!("no input capture session at {path}")))
    }

    fn is_active(&self, session: &Rc<CaptureSession>) -> bool {
        self.sessions
            .borrow()
            .get(&session.path)
            .is_some_and(|held| Rc::ptr_eq(held, session))
    }

    async fn create(
        &self,
        handle: &str,
        path: &str,
        app_id: &str,
        parent_window: &str,
        asked: u32,
        owner: Option<String>,
    ) -> Result<Return, Refusal> {
        let none = || portal::Results::new();
        let Some(wayland) = self.compositor.ensure_wayland().await else {
            return Ok(portal::response(Response::Other, none()));
        };
        {
            let sessions = self.sessions.borrow();
            let mut creating = self.creating.borrow_mut();
            let exists = sessions.contains_key(path) || creating.contains(path);
            let active = sessions.len().saturating_add(creating.len());
            validate_create(active, exists, path)?;
            creating.insert(path.to_owned());
        }
        let _pending = PendingPath {
            creating: &self.creating,
            path: path.to_owned(),
        };
        if asked == 0 || !question::can_ask() {
            return Ok(portal::response(Response::Other, none()));
        }
        let mut request = Request::export(&self.bus, handle)?;
        match request.unless_closed(ask(app_id, parent_window)).await {
            Some(true) => {}
            Some(false) => return Ok(portal::response(Response::Cancelled, none())),
            None => return Ok(portal::response(Response::Other, none())),
        }
        if self.sessions.borrow().contains_key(path) {
            return Err(portal::invalid(format!(
                "there is already a session at {path}"
            )));
        }
        let weak = self.weak.clone();
        let registration = session::export(&self.bus, path, owner, move |path| {
            if let Some(captures) = weak.upgrade() {
                if let Some(session) = captures.sessions.borrow_mut().remove(path) {
                    session.barriers.cancel();
                    session.connecting.borrow_mut().clear();
                    session.destroy();
                    drop(session);
                }
                if let Some(wayland) = captures.compositor.wayland_if_connected() {
                    wayland.flush();
                }
            }
        })?;
        let (sink, mut heard) = Sink::channel();
        let Some(compositor) = wayland.capture_session(Capability::from_bits_truncate(asked), sink)
        else {
            return Ok(portal::response(Response::Other, none()));
        };
        let (weak, followed) = (self.weak.clone(), path.to_owned());
        let listening = meridian_loop::Task::start(async move {
            while let Some(event) = heard.next().await {
                let Some(captures) = weak.upgrade() else {
                    return;
                };
                captures.heard(&followed, event);
            }
        });
        self.sessions.borrow_mut().insert(
            path.to_owned(),
            Rc::new(CaptureSession {
                path: path.to_owned(),
                compositor,
                wayland: Rc::downgrade(&wayland),
                destroyed: Cell::new(false),
                zone_set: Cell::new(1),
                barriers: BarrierState::default(),
                connecting: RefCell::default(),
                _registration: registration,
                _listening: listening,
            }),
        );
        Ok(succeeded([("capabilities", portal::owned(asked))]))
    }

    fn heard(&self, path: &str, event: meridian_input_capture_session_v1::Event) {
        use meridian_input_capture_session_v1::Event;
        let Ok(session) = self.session(path) else {
            return;
        };
        let emit = |signal: &str, options: &[(&str, zbus::OwnedVariant)]| {
            let options: Properties = options
                .iter()
                .map(|(key, value)| ((*key).to_owned(), value.clone()))
                .collect();
            let session = ObjectPath::try_from(path).expect("a session's path");
            self.bus
                .emit(OBJECT_PATH, NAME, signal, &(session, options));
        };
        match event {
            Event::BarrierRefused { barrier_id } => session.barriers.refuse(barrier_id),
            Event::BarriersDone => session.barriers.finish(),
            Event::Activated {
                activation_id,
                barrier_id,
                x,
                y,
            } => {
                emit(
                    "Activated",
                    &[
                        ("activation_id", portal::owned(activation_id)),
                        ("barrier_id", portal::owned(barrier_id)),
                        ("cursor_position", portal::owned((x, y))),
                    ],
                );
            }
            Event::Deactivated {
                activation_id,
                x,
                y,
            } => {
                emit(
                    "Deactivated",
                    &[
                        ("activation_id", portal::owned(activation_id)),
                        ("cursor_position", portal::owned((x, y))),
                    ],
                );
            }
            Event::ZonesChanged => {
                let invalidated = session.zone_set.get();
                session.zone_set.set(invalidated.wrapping_add(1).max(1));
                emit("ZonesChanged", &[("zone_set", portal::owned(invalidated))]);
            }
            Event::Disabled => {
                emit("Disabled", &[]);
            }
            Event::Connection { fd } => {
                if let Some(waiting) = session.connecting.borrow_mut().pop_front() {
                    let _ = waiting.send(Some(fd));
                }
            }
            Event::Failed => {
                if let Some(waiting) = session.connecting.borrow_mut().pop_front() {
                    let _ = waiting.send(None);
                }
            }
            _ => {}
        }
    }

    fn zones(&self, path: &str) -> Result<Return, Refusal> {
        let session = self.session(path)?;
        let zones: Vec<(u32, u32, i32, i32)> = self
            .compositor
            .wayland_if_connected()
            .map(|wayland| wayland.outputs())
            .unwrap_or_default()
            .iter()
            .map(|output| {
                let area = &output.area;
                (
                    area.width.unsigned_abs(),
                    area.height.unsigned_abs(),
                    area.x,
                    area.y,
                )
            })
            .collect();
        Ok(succeeded([
            ("zones", portal::owned(zones)),
            ("zone_set", portal::owned(session.zone_set.get())),
        ]))
    }

    async fn set_barriers(
        &self,
        handle: &str,
        path: &str,
        barriers: &[Properties],
        zone_set: u32,
    ) -> Result<Return, Refusal> {
        validate_barriers(barriers.len())?;
        let mut request = Request::export(&self.bus, handle)?;
        let session = self.session(path)?;
        let mut failed: Vec<u32> = Vec::new();
        let outcome = request
            .unless_closed(session.barriers.commit(
                || self.is_active(&session),
                || {
                    if zone_set != session.zone_set.get() {
                        failed.extend(barriers.iter().map(|barrier| number(barrier, "barrier_id")));
                        return false;
                    }
                    for barrier in barriers {
                        let id = number(barrier, "barrier_id");
                        match options::option::<(i32, i32, i32, i32)>(barrier, "position") {
                            Some((x1, y1, x2, y2)) if id != 0 => {
                                session.compositor.barrier(id, x1, y1, x2, y2);
                            }
                            _ => failed.push(id),
                        }
                    }
                    session.compositor.commit_barriers();
                    if let Some(wayland) = self.compositor.wayland_if_connected() {
                        wayland.flush();
                    }
                    true
                },
            ))
            .await
            .flatten();
        let Some(refused) = outcome else {
            return Ok(portal::response(
                Response::Cancelled,
                portal::Results::new(),
            ));
        };
        failed.extend(refused);
        Ok(succeeded([("failed_barriers", portal::owned(failed))]))
    }

    fn switch(&self, method: &str, path: &str, options: &Properties) -> Result<(), Refusal> {
        let session = self.session(path)?;
        let compositor = &session.compositor;
        match method {
            "Enable" => compositor.enable(),
            "Disable" => compositor.disable(),
            _ => {
                let activation = number(options, "activation_id");
                match validate_cursor_position(options::option::<(f64, f64)>(
                    options,
                    "cursor_position",
                ))? {
                    Some((x, y)) => compositor.release_at(activation, x, y),
                    None => compositor.release(activation),
                }
            }
        }
        if let Some(wayland) = self.compositor.wayland_if_connected() {
            wayland.flush();
        }
        Ok(())
    }
}

fn validate_cursor_position(position: Option<(f64, f64)>) -> Result<Option<(f64, f64)>, Refusal> {
    match position {
        Some((x, y)) if x.is_finite() && y.is_finite() => Ok(Some((x, y))),
        Some(_) => Err(portal::invalid("cursor_position must be finite")),
        None => Ok(None),
    }
}

fn number(options: &Properties, key: &str) -> u32 {
    options::option(options, key).unwrap_or_default()
}

async fn restore_shortcut_label(store: meridian_config::Store) -> Option<String> {
    let shortcuts =
        meridian_loop::off_thread(move || store.get::<meridian_config::groups::Shortcuts>())
            .await
            .unwrap_or_default();
    shortcuts
        .of("restore-shortcuts")
        .first()
        .map(|accelerator| accelerator::label(accelerator))
        .filter(|back| !back.is_empty())
}

async fn ask(app_id: &str, parent_window: &str) -> bool {
    let (back, who) = futures_util::future::join(
        restore_shortcut_label(meridian_config::Store::desktop()),
        question::app_name(app_id),
    )
    .await;
    let mut body = tr!("app-wants-to-take-the-keyboard", app = &who);
    if let Some(back) = back {
        // Translators: the shortcut is written as it is pressed, like Super+Escape.
        let giving_back = tr!("shortcut-gives-them-back", shortcut = &back);
        body.push(' ');
        body.push_str(&giving_back);
    }
    let text = Text {
        title: tr!("input-capture"),
        subtitle: tr!("allow-taking-the-keyboard-and-mouse"),
        body,
        deny_label: tr!("dont-allow"),
        grant_label: tr!("allow"),
        icon: "input-keyboard-symbolic".to_owned(),
        modal: true,
    };
    let mut question = Question::new(&text, Vec::new(), Extra::Nothing, parent_window);
    question.answer().await.granted
}

fn validate_create(active: usize, exists: bool, path: &str) -> Result<(), Refusal> {
    if exists {
        return Err(portal::invalid(format!(
            "there is already a session at {path}"
        )));
    }
    if active >= MAX_SESSIONS {
        return Err((
            meridian_loop::bus::error::LIMITS_EXCEEDED,
            format!("too many active sessions (limit {MAX_SESSIONS})"),
        ));
    }
    Ok(())
}

fn validate_pending_connects(pending: usize) -> Result<(), Refusal> {
    if pending >= MAX_PENDING_CONNECTS {
        return Err((
            meridian_loop::bus::error::LIMITS_EXCEEDED,
            format!("too many pending EIS connections (limit {MAX_PENDING_CONNECTS})"),
        ));
    }
    Ok(())
}

fn validate_barriers(count: usize) -> Result<(), Refusal> {
    if count > MAX_BARRIERS {
        return Err((
            meridian_loop::bus::error::LIMITS_EXCEEDED,
            format!("too many pointer barriers (limit {MAX_BARRIERS})"),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
