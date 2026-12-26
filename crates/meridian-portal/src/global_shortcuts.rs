//! org.freedesktop.impl.portal.GlobalShortcuts: shortcuts an app has work
//! whatever window has the keyboard. The user is asked once which an app
//! may have; what they allow is kept with Meridian's keybindings, where
//! Settings changes it, and the compositor takes the keys from the session.

mod triggers;

use meridian_locale::tr;
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    rc::{Rc, Weak},
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant},
};

use futures_channel::{mpsc, oneshot};
use futures_util::{StreamExt, lock::Mutex as AsyncMutex};
use meridian_config::{
    Group, Store,
    groups::{self, AppShortcut},
};
use meridian_toolkit::accelerator;
use zbus::zvariant::{ObjectPath, OwnedObjectPath};

use self::triggers::{Asked, SESSION_RESERVED, accelerators_match, asked_of};
use crate::{
    portal::{self, Bus, Call, OBJECT_PATH, Properties, Refusal, Registration, Response, Return},
    protocols::shortcuts::meridian_shortcut_v1::{self, MeridianShortcutV1},
    question::{self, Extra, Question, Text},
    request::Request,
    session,
    wayland::{Sink, Wayland},
};

const NAME: &str = "org.freedesktop.impl.portal.GlobalShortcuts";
const INTERFACE: &str = r#"<node>
  <interface name="org.freedesktop.impl.portal.GlobalShortcuts">
    <method name="CreateSession">
      <arg type="o" name="handle" direction="in"/>
      <arg type="o" name="session_handle" direction="in"/>
      <arg type="s" name="app_id" direction="in"/>
      <arg type="a{sv}" name="options" direction="in"/>
      <arg type="u" name="response" direction="out"/>
      <arg type="a{sv}" name="results" direction="out"/>
    </method>
    <method name="BindShortcuts">
      <arg type="o" name="handle" direction="in"/>
      <arg type="o" name="session_handle" direction="in"/>
      <arg type="a(sa{sv})" name="shortcuts" direction="in"/>
      <arg type="s" name="parent_window" direction="in"/>
      <arg type="a{sv}" name="options" direction="in"/>
      <arg type="u" name="response" direction="out"/>
      <arg type="a{sv}" name="results" direction="out"/>
    </method>
    <method name="ListShortcuts">
      <arg type="o" name="handle" direction="in"/>
      <arg type="o" name="session_handle" direction="in"/>
      <arg type="u" name="response" direction="out"/>
      <arg type="a{sv}" name="results" direction="out"/>
    </method>
    <method name="ConfigureShortcuts">
      <arg type="o" name="session_handle" direction="in"/>
      <arg type="s" name="parent_window" direction="in"/>
      <arg type="a{sv}" name="options" direction="in"/>
    </method>
    <signal name="Activated">
      <arg type="o" name="session_handle" direction="out"/>
      <arg type="s" name="shortcut_id" direction="out"/>
      <arg type="t" name="timestamp" direction="out"/>
      <arg type="a{sv}" name="options" direction="out"/>
    </signal>
    <signal name="Deactivated">
      <arg type="o" name="session_handle" direction="out"/>
      <arg type="s" name="shortcut_id" direction="out"/>
      <arg type="t" name="timestamp" direction="out"/>
      <arg type="a{sv}" name="options" direction="out"/>
    </signal>
    <signal name="ShortcutsChanged">
      <arg type="o" name="session_handle" direction="out"/>
      <arg type="a(sa{sv})" name="shortcuts" direction="out"/>
    </signal>
    <property name="version" type="u" access="read"/>
  </interface>
</node>"#;
const VERSION: u32 = 2;
// Caps concurrent shortcut sessions to bound D-Bus object paths and listener tasks.
const MAX_SESSIONS: usize = 64;
// Caps untrusted D-Bus BindShortcuts payloads before dialog layout or config persistence.
const MAX_SHORTCUTS_PER_APP: usize = 64;
// Caps queued BindShortcuts tasks per session so repeated calls cannot grow
// tasks or cancellation channels unboundedly.
const MAX_PENDING_BINDS: usize = 8;
// Rate-limits spawning meridian-settings from ConfigureShortcuts.
const CONFIGURE_COOLDOWN: Duration = Duration::from_secs(2);
// Bounds waiting on the compositor wl_display.sync round-trip so a dropped
// Wayland connection cannot hold bind_turn forever.
const SYNC_TIMEOUT: Duration = Duration::from_secs(5);

type Described = Vec<(String, Properties)>;

enum Approval {
    Granted(Vec<(String, String)>),
    Refused(Response),
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ConflictSource {
    Desktop,
    Custom(String),
    App(String),
    InUse,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Proposed {
    id: String,
    description: String,
    accelerator: String,
    conflict: Option<(String, ConflictSource)>,
}

impl Proposed {
    fn unbound(asked: &Asked, conflict: Option<(String, ConflictSource)>) -> Self {
        Self {
            id: asked.id.clone(),
            description: asked.description.clone(),
            accelerator: String::new(),
            conflict,
        }
    }
}

struct Held {
    id: String,
    description: String,
    accelerator: String,
    shortcut: Option<MeridianShortcutV1>,
}

impl Drop for Held {
    fn drop(&mut self) {
        if let Some(shortcut) = self.shortcut.take() {
            shortcut.destroy();
        }
    }
}

struct AppSession {
    path: String,
    app_id: String,
    bound_once: Cell<bool>,
    held: RefCell<Vec<Held>>,
    bound: Arc<Mutex<HashSet<String>>>,
    presses: mpsc::UnboundedSender<(String, bool, u32)>,
    cancel_bind: RefCell<Vec<oneshot::Sender<()>>>,
    pending_binds: Cell<usize>,
    sync_running: Cell<bool>,
    sync_dirty: Cell<bool>,
    bind_turn: AsyncMutex<()>,
    _registration: session::Exported,
    _listening: meridian_loop::Task,
}

fn close_session_state(cancel_bind: &RefCell<Vec<oneshot::Sender<()>>>, held: &RefCell<Vec<Held>>) {
    for cancel in cancel_bind.borrow_mut().drain(..) {
        let _ = cancel.send(());
    }
    held.borrow_mut().clear();
}

struct PendingBindGuard(Rc<AppSession>);

impl Drop for PendingBindGuard {
    fn drop(&mut self) {
        self.0
            .pending_binds
            .set(self.0.pending_binds.get().saturating_sub(1));
    }
}

struct SyncGuard(Rc<AppSession>);

impl Drop for SyncGuard {
    fn drop(&mut self) {
        self.0.sync_running.set(false);
    }
}
impl AppSession {
    fn on_close(&self) -> oneshot::Receiver<()> {
        let (sender, receiver) = oneshot::channel();
        let mut cancel_bind = self.cancel_bind.borrow_mut();
        cancel_bind.retain(|existing| !existing.is_canceled());
        cancel_bind.push(sender);
        receiver
    }

    fn described(&self) -> Described {
        let bound = self.bound.lock().unwrap_or_else(PoisonError::into_inner);
        self.held
            .borrow()
            .iter()
            .map(|held| {
                let trigger = if bound.contains(&held.id) {
                    accelerator::label(&held.accelerator)
                } else {
                    String::new()
                };
                describe_shortcut(&held.id, &held.description, trigger)
            })
            .collect()
    }

    fn persisted_results(&self, kept: &[AppShortcut]) -> portal::Results {
        let described: Described = if self.app_id.is_empty() {
            Vec::new()
        } else {
            kept.iter()
                .filter(|entry| entry.app_id == self.app_id)
                .map(|entry| {
                    let trigger = if entry.accelerator.is_empty() {
                        String::new()
                    } else {
                        accelerator::label(&entry.accelerator)
                    };
                    describe_shortcut(&entry.id, &entry.description, trigger)
                })
                .collect()
        };
        portal::Results::from([("shortcuts".to_owned(), portal::owned(described))])
    }

    fn results(&self) -> portal::Results {
        portal::Results::from([("shortcuts".to_owned(), portal::owned(self.described()))])
    }
}

fn describe_shortcut(id: &str, description: &str, trigger: String) -> (String, Properties) {
    let details = Properties::from([
        ("description".to_owned(), portal::owned(description)),
        ("trigger_description".to_owned(), portal::owned(trigger)),
    ]);
    (id.to_owned(), details)
}

pub struct GlobalShortcuts {
    _registration: Registration,
    _shortcuts: Rc<Shortcuts>,
}

struct Shortcuts {
    bus: Bus,
    wayland: Option<Rc<Wayland>>,
    sessions: RefCell<HashMap<String, Rc<AppSession>>>,
    last_configure: Cell<Option<Instant>>,
    weak: Weak<Self>,
}

impl GlobalShortcuts {
    pub fn export(bus: &Bus, wayland: Option<&Rc<Wayland>>) -> Result<Self, Refusal> {
        let shortcuts = Rc::new_cyclic(|weak| Shortcuts {
            bus: bus.clone(),
            wayland: wayland.cloned(),
            sessions: RefCell::default(),
            last_configure: Cell::new(None),
            weak: weak.clone(),
        });
        let weak = Rc::downgrade(&shortcuts);
        let following =
            meridian_loop::follow(&Store::desktop(), &[groups::Shortcuts::NAME], move |_| {
                if let Some(shortcuts) = weak.upgrade() {
                    shortcuts.follow_kept();
                }
            });
        if let Some(following) = following {
            following.keep();
        }
        let answering = Rc::clone(&shortcuts);
        let registration = bus.register(
            OBJECT_PATH,
            (NAME, INTERFACE),
            portal::version(VERSION),
            move |call| answering.answer(call),
        )?;
        Ok(Self {
            _registration: registration,
            _shortcuts: shortcuts,
        })
    }
}

impl Shortcuts {
    fn answer(&self, call: Call) {
        let method = call.member();
        let answered = match method.as_str() {
            "CreateSession" => call
                .args::<(OwnedObjectPath, OwnedObjectPath, String, Properties)>()
                .and_then(|(_, path, app_id, _)| self.create(path.as_str(), app_id, call.sender()))
                .map(|()| portal::response(Response::Success, portal::Results::new())),
            "BindShortcuts" => {
                type Arguments = (
                    OwnedObjectPath,
                    OwnedObjectPath,
                    Vec<(String, Properties)>,
                    String,
                    Properties,
                );
                match call.args::<Arguments>() {
                    Ok((handle, path, asked, parent_window, _)) => {
                        let Some(shortcuts) = self.weak.upgrade() else {
                            return;
                        };
                        let session = match self.session(path.as_str()) {
                            Ok(session) => session,
                            Err(refused) => {
                                call.reply(Err(refused));
                                return;
                            }
                        };
                        if session.pending_binds.get() >= MAX_PENDING_BINDS {
                            call.reply(Err((
                                meridian_loop::bus::error::LIMITS_EXCEEDED,
                                format!(
                                    "too many pending BindShortcuts requests (limit {MAX_PENDING_BINDS})"
                                ),
                            )));
                            return;
                        }
                        session.pending_binds.set(session.pending_binds.get() + 1);
                        let guard = PendingBindGuard(Rc::clone(&session));
                        let asked = asked
                            .into_iter()
                            .take(MAX_SHORTCUTS_PER_APP * 4)
                            .map(asked_of)
                            .collect();
                        meridian_loop::spawn(async move {
                            let _guard = guard;
                            let answer = shortcuts
                                .bind(handle.as_str(), &session, asked, &parent_window)
                                .await;
                            call.reply(answer);
                        });
                        return;
                    }
                    Err(refused) => Err(refused),
                }
            }
            "ListShortcuts" => {
                match call
                    .args::<(OwnedObjectPath, OwnedObjectPath)>()
                    .and_then(|(_, path)| self.session(path.as_str()))
                {
                    Ok(session) if session.bound_once.get() => {
                        Ok(portal::response(Response::Success, session.results()))
                    }
                    Ok(session) => {
                        meridian_loop::spawn(async move {
                            let (kept, _) = Self::read_kept().await;
                            let results = if session.bound_once.get() {
                                session.results()
                            } else {
                                session.persisted_results(&kept.apps)
                            };
                            call.reply(Ok(portal::response(Response::Success, results)));
                        });
                        return;
                    }
                    Err(refused) => Err(refused),
                }
            }
            "ConfigureShortcuts" => call
                .args::<(OwnedObjectPath, String, Properties)>()
                .and_then(|(path, _, _)| self.session(path.as_str()))
                .map(|_| {
                    let mut last = self.last_configure.get();
                    if allow_configure(&mut last, Instant::now()) {
                        self.last_configure.set(last);
                        open_settings();
                    }
                    Return::empty()
                }),
            _ => Err(portal::unknown_method(&method)),
        };
        call.reply(answered);
    }

    fn session(&self, path: &str) -> Result<Rc<AppSession>, Refusal> {
        self.sessions
            .borrow()
            .get(path)
            .cloned()
            .ok_or_else(|| portal::denied(format!("no global shortcuts session at {path}")))
    }

    fn is_active(&self, session: &Rc<AppSession>) -> bool {
        self.sessions
            .borrow()
            .get(&session.path)
            .is_some_and(|held| Rc::ptr_eq(held, session))
    }

    fn create(&self, path: &str, app_id: String, owner: Option<String>) -> Result<(), Refusal> {
        {
            let sessions = self.sessions.borrow();
            validate_create(sessions.len(), sessions.contains_key(path), path)?;
        }
        let weak = self.weak.clone();
        let registration = session::export(&self.bus, path, owner, move |path| {
            if let Some(shortcuts) = weak.upgrade() {
                if let Some(session) = shortcuts.sessions.borrow_mut().remove(path) {
                    close_session_state(&session.cancel_bind, &session.held);
                    drop(session);
                }
                if let Some(wayland) = &shortcuts.wayland {
                    wayland.flush();
                }
            }
        })?;
        let (presses, mut heard) = mpsc::unbounded::<(String, bool, u32)>();
        let (bus, signalled) = (self.bus.clone(), path.to_owned());
        let listening = meridian_loop::Task::start(async move {
            while let Some((id, down, time)) = heard.next().await {
                let signal = if down { "Activated" } else { "Deactivated" };
                let session = ObjectPath::try_from(signalled.as_str()).expect("a session's path");
                bus.emit(
                    OBJECT_PATH,
                    NAME,
                    signal,
                    &(session, id, u64::from(time), Properties::new()),
                );
            }
        });
        self.sessions.borrow_mut().insert(
            path.to_owned(),
            Rc::new(AppSession {
                path: path.to_owned(),
                app_id,
                bound_once: Cell::new(false),
                held: RefCell::default(),
                bound: Arc::default(),
                presses,
                cancel_bind: RefCell::default(),
                pending_binds: Cell::new(0),
                sync_running: Cell::new(false),
                sync_dirty: Cell::new(false),
                bind_turn: AsyncMutex::new(()),
                _registration: registration,
                _listening: listening,
            }),
        );
        Ok(())
    }

    async fn read_kept() -> (groups::Shortcuts, bool) {
        meridian_loop::off_thread(|| {
            let store = Store::desktop();
            (
                store.get::<groups::Shortcuts>(),
                store.get::<groups::Privacy>().clipboard_history,
            )
        })
        .await
        .unwrap_or_else(|_| (groups::Shortcuts::default(), false))
    }

    async fn approve_shortcuts(
        &self,
        request: &mut Request,
        session: &Rc<AppSession>,
        kept: &groups::Shortcuts,
        clipboard_history: bool,
        unseen: &[&Asked],
        parent_window: &str,
    ) -> Approval {
        if !question::can_ask() {
            return Approval::Refused(Response::Other);
        }
        let proposed = propose_shortcuts(&session.app_id, kept, clipboard_history, unseen);
        let closed = session.on_close();
        let granted = request
            .unless_closed_or(closed, ask(&session.app_id, &proposed, parent_window))
            .await;
        match granted {
            Some(true) if self.is_active(session) => {}
            Some(false) => return Approval::Refused(Response::Cancelled),
            Some(true) | None => return Approval::Refused(Response::Other),
        }
        if !session.app_id.is_empty() {
            save_allowed(&session.app_id, &proposed).await;
            if !self.is_active(session) {
                return Approval::Refused(Response::Other);
            }
        }
        Approval::Granted(
            proposed
                .into_iter()
                .map(|entry| (entry.id, entry.accelerator))
                .collect(),
        )
    }

    async fn bind(
        &self,
        handle: &str,
        session: &Rc<AppSession>,
        mut asked: Vec<Asked>,
        parent_window: &str,
    ) -> Result<Return, Refusal> {
        let Some(wayland) = self.wayland.clone() else {
            return Ok(portal::response(Response::Other, portal::Results::new()));
        };
        let mut request = Request::export(&self.bus, handle)?;
        let closed = session.on_close();
        let Some(_turn) = request
            .unless_closed_or(closed, session.bind_turn.lock())
            .await
        else {
            return Ok(portal::response(Response::Other, portal::Results::new()));
        };
        if !self.is_active(session) {
            return Ok(portal::response(Response::Other, portal::Results::new()));
        }
        let mut seen = HashSet::new();
        asked.retain(|item| !item.id.is_empty() && seen.insert(item.id.clone()));
        asked.truncate(MAX_SHORTCUTS_PER_APP);
        let (kept, clipboard_history) = Self::read_kept().await;
        if !self.is_active(session) {
            return Ok(portal::response(Response::Other, portal::Results::new()));
        }
        let remembers = !session.app_id.is_empty();
        let mut chosen: HashMap<String, String> = kept
            .apps
            .iter()
            .filter(|kept| remembers && kept.app_id == session.app_id)
            .map(|kept| (kept.id.clone(), kept.accelerator.clone()))
            .collect();
        let unseen: Vec<&Asked> = asked
            .iter()
            .filter(|asked| !chosen.contains_key(&asked.id))
            .collect();
        if !unseen.is_empty() {
            match self
                .approve_shortcuts(
                    &mut request,
                    session,
                    &kept,
                    clipboard_history,
                    &unseen,
                    parent_window,
                )
                .await
            {
                Approval::Granted(approved) => chosen.extend(approved),
                Approval::Refused(response) => {
                    return Ok(portal::response(response, portal::Results::new()));
                }
            }
        }
        if !self.is_active(session) {
            return Ok(portal::response(Response::Other, portal::Results::new()));
        }
        let held = asked
            .into_iter()
            .map(|asked| Held {
                accelerator: chosen.remove(&asked.id).unwrap_or_default(),
                id: asked.id,
                description: asked.description,
                shortcut: None,
            })
            .collect();
        session.held.replace(held);
        let closed = session.on_close();
        let synced = request
            .unless_closed_or(
                closed,
                meridian_loop::within(SYNC_TIMEOUT, take_keys(&wayland, session, |_| true)),
            )
            .await
            .flatten();
        if synced.is_none() || !self.is_active(session) {
            session.held.borrow_mut().clear();
            wayland.flush();
            return Ok(portal::response(Response::Other, portal::Results::new()));
        }
        session.bound_once.set(true);
        Ok(portal::response(Response::Success, session.results()))
    }

    fn follow_kept(&self) {
        let Some(wayland) = self.wayland.clone() else {
            return;
        };
        let sessions: Vec<Rc<AppSession>> = self.sessions.borrow().values().cloned().collect();
        for session in sessions {
            session.sync_dirty.set(true);
            if session.sync_running.replace(true) {
                continue;
            }
            let (bus, wayland, weak) = (self.bus.clone(), Rc::clone(&wayland), self.weak.clone());
            meridian_loop::spawn(async move {
                sync_kept_session(weak, bus, wayland, session).await;
            });
        }
    }
}

async fn sync_kept_session(
    weak: Weak<Shortcuts>,
    bus: Bus,
    wayland: Rc<Wayland>,
    session: Rc<AppSession>,
) {
    let _guard = SyncGuard(Rc::clone(&session));
    while session.sync_dirty.replace(false) {
        let _turn = session.bind_turn.lock().await;
        if !weak.upgrade().is_some_and(|s| s.is_active(&session)) {
            return;
        }
        let (kept, _) = Shortcuts::read_kept().await;
        if !weak.upgrade().is_some_and(|s| s.is_active(&session)) {
            return;
        }
        let changed =
            sync_held_accelerators(&session.app_id, &mut session.held.borrow_mut(), &kept.apps);
        if changed.is_empty() {
            continue;
        }
        let synced = meridian_loop::within(
            SYNC_TIMEOUT,
            take_keys(&wayland, &session, |id| {
                changed.iter().any(|changed| changed == id)
            }),
        )
        .await;
        if synced.is_none() || !weak.upgrade().is_some_and(|s| s.is_active(&session)) {
            session.held.borrow_mut().clear();
            wayland.flush();
            return;
        }
        let path = ObjectPath::try_from(session.path.as_str()).expect("a session's path");
        bus.emit(
            OBJECT_PATH,
            NAME,
            "ShortcutsChanged",
            &(path, session.described()),
        );
    }
}

async fn take_keys(wayland: &Wayland, session: &AppSession, which: impl Fn(&str) -> bool) {
    for held in session.held.borrow_mut().iter_mut() {
        if !which(&held.id) {
            continue;
        }
        if let Some(shortcut) = held.shortcut.take() {
            shortcut.destroy();
        }
        let id = held.id.clone();
        session
            .bound
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&id);
        if held.accelerator.is_empty() {
            continue;
        }
        let (bound, presses) = (Arc::clone(&session.bound), session.presses.clone());
        held.shortcut = wayland.bind_shortcut(
            &held.accelerator,
            Sink::new(move |event| match event {
                meridian_shortcut_v1::Event::Bound => {
                    bound
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .insert(id.clone());
                }
                meridian_shortcut_v1::Event::Pressed { time } => {
                    let _ = presses.unbounded_send((id.clone(), true, time));
                }
                meridian_shortcut_v1::Event::Released { time } => {
                    let _ = presses.unbounded_send((id.clone(), false, time));
                }
                _ => {}
            }),
        );
    }
    let (sink, mut answered) = Sink::channel();
    wayland.sync(sink);
    answered.next().await;
}

async fn save_allowed(app_id: &str, proposed: &[Proposed]) {
    let allowed: Vec<AppShortcut> = proposed
        .iter()
        .map(|entry| AppShortcut {
            app_id: app_id.to_owned(),
            id: entry.id.clone(),
            description: entry.description.clone(),
            accelerator: entry.accelerator.clone(),
        })
        .collect();
    let kept = meridian_loop::off_thread(move || {
        Store::desktop().update(|shortcuts: &mut groups::Shortcuts| {
            for entry in allowed {
                if !shortcuts
                    .apps
                    .iter()
                    .any(|existing| existing.app_id == entry.app_id && existing.id == entry.id)
                {
                    shortcuts.apps.push(entry);
                }
            }
        })
    })
    .await;
    match kept {
        Ok(Ok(_)) => {}
        Ok(Err(error)) => tracing::warn!("cannot keep the shortcuts allowed: {error}"),
        Err(_) => tracing::warn!("saving allowed shortcuts panicked"),
    }
}

async fn resolve_app_names(app_ids: Vec<String>) -> HashMap<String, String> {
    let fallback = tr!("an-application");
    meridian_loop::off_thread(move || {
        let folders = meridian_desktop::apps::application_folders();
        let mut names = HashMap::new();
        for id in app_ids {
            if names.contains_key(&id) {
                continue;
            }
            let resolved = if id.is_empty() {
                fallback.clone()
            } else {
                meridian_desktop::apps::find_in(&folders, &id)
                    .map_or_else(|| id.clone(), |app| app.name())
            };
            names.insert(id, resolved);
        }
        names
    })
    .await
    .unwrap_or_default()
}

async fn ask(app_id: &str, proposed: &[Proposed], parent_window: &str) -> bool {
    let mut app_ids = vec![app_id.to_owned()];
    for entry in proposed {
        if let Some((_, ConflictSource::App(other))) = &entry.conflict {
            app_ids.push(other.clone());
        }
    }
    let names = resolve_app_names(app_ids).await;
    let shortcuts = question_shortcuts_with(proposed, &names);
    let app = names
        .get(app_id)
        .cloned()
        .unwrap_or_else(|| tr!("an-application"));
    let text = Text {
        title: tr!("shortcuts"),
        subtitle: tr!("allow-shortcuts-in-every-app"),
        body: tr!("app-wants-these-shortcuts-to-work", app = &app),
        deny_label: tr!("dont-allow"),
        grant_label: tr!("allow"),
        icon: "preferences-desktop-keyboard-shortcuts-symbolic".to_owned(),
        modal: true,
    };
    let mut question = Question::new(
        &text,
        Vec::new(),
        Extra::Shortcuts(shortcuts),
        parent_window,
    );
    question.answer().await.granted
}

#[cfg(test)]
fn question_shortcuts(proposed: &[Proposed]) -> Vec<question::Shortcut> {
    question_shortcuts_with(proposed, &HashMap::new())
}

fn question_shortcuts_with(
    proposed: &[Proposed],
    names: &HashMap<String, String>,
) -> Vec<question::Shortcut> {
    proposed
        .iter()
        .map(|entry| question::Shortcut {
            description: entry.description.clone(),
            keys: (!entry.accelerator.is_empty()).then(|| accelerator::label(&entry.accelerator)),
            conflict: entry
                .conflict
                .as_ref()
                .map(|(requested, source)| conflict_message(requested, source, names)),
        })
        .collect()
}

fn conflict_message(
    requested: &str,
    source: &ConflictSource,
    names: &HashMap<String, String>,
) -> String {
    let shortcut = accelerator::label(requested);
    match source {
        ConflictSource::Desktop => tr!("shortcut-conflict-desktop", shortcut = &shortcut),
        ConflictSource::Custom(name) => {
            tr!(
                "shortcut-conflict-custom",
                shortcut = &shortcut,
                name = name
            )
        }
        ConflictSource::App(app_id) => {
            let app = names
                .get(app_id)
                .map_or_else(|| app_id.as_str(), String::as_str);
            tr!("shortcut-conflict-app", shortcut = &shortcut, app = app)
        }
        ConflictSource::InUse => tr!("shortcut-conflict-in-use", shortcut = &shortcut),
    }
}

fn propose_shortcuts(
    app_id: &str,
    kept: &groups::Shortcuts,
    clipboard_history: bool,
    unseen: &[&Asked],
) -> Vec<Proposed> {
    let mut claimed: Vec<String> = Vec::new();
    let mut proposed = Vec::with_capacity(unseen.len());
    for asked in unseen {
        let Some(preferred) = asked.preferred.as_deref() else {
            proposed.push(Proposed::unbound(asked, None));
            continue;
        };
        if let Some(source) = find_conflict(
            preferred,
            app_id,
            &asked.id,
            kept,
            clipboard_history,
            &claimed,
        ) {
            proposed.push(Proposed::unbound(
                asked,
                Some((preferred.to_owned(), source)),
            ));
            continue;
        }
        claimed.push(preferred.to_owned());
        proposed.push(Proposed {
            id: asked.id.clone(),
            description: asked.description.clone(),
            accelerator: preferred.to_owned(),
            conflict: None,
        });
    }
    proposed
}

fn find_conflict(
    requested: &str,
    app_id: &str,
    shortcut_id: &str,
    kept: &groups::Shortcuts,
    clipboard_history: bool,
    claimed: &[String],
) -> Option<ConflictSource> {
    if desktop_conflict(requested, kept, clipboard_history) {
        return Some(ConflictSource::Desktop);
    }
    for custom in &kept.custom {
        if custom.command.trim().is_empty() {
            continue;
        }
        if accelerators_match(&custom.accelerator, requested) {
            let title = custom.title().trim();
            return Some(if title.is_empty() {
                ConflictSource::InUse
            } else {
                ConflictSource::Custom(title.to_owned())
            });
        }
    }
    for existing in &kept.apps {
        let same_entry =
            !app_id.is_empty() && existing.app_id == app_id && existing.id == shortcut_id;
        if same_entry || !accelerators_match(&existing.accelerator, requested) {
            continue;
        }
        return Some(if existing.app_id == app_id || existing.app_id.is_empty() {
            ConflictSource::InUse
        } else {
            ConflictSource::App(existing.app_id.clone())
        });
    }
    if claimed
        .iter()
        .any(|existing| accelerators_match(existing, requested))
    {
        return Some(ConflictSource::InUse);
    }
    None
}

fn desktop_conflict(requested: &str, kept: &groups::Shortcuts, clipboard_history: bool) -> bool {
    let default_action = groups::Shortcuts::DEFAULTS.iter().any(|&(action, _)| {
        (clipboard_history || action != "clipboard-history")
            && kept
                .of(action)
                .iter()
                .any(|existing| accelerators_match(existing, requested))
    });
    if default_action {
        return true;
    }
    let extra_action = kept.actions.iter().any(|(action, accelerators)| {
        let in_defaults = groups::Shortcuts::DEFAULTS
            .iter()
            .any(|&(default_action, _)| default_action == action);
        !in_defaults
            && accelerators
                .iter()
                .any(|existing| accelerators_match(existing, requested))
    });
    extra_action
        || SESSION_RESERVED
            .iter()
            .any(|reserved| accelerators_match(reserved, requested))
}

fn allow_configure(last: &mut Option<Instant>, now: Instant) -> bool {
    if last.is_some_and(|prev| now.duration_since(prev) < CONFIGURE_COOLDOWN) {
        return false;
    }
    *last = Some(now);
    true
}

fn open_settings() {
    let mut command = std::process::Command::new("meridian-settings");
    command.arg("shortcuts");
    for name in meridian_watchdog::VARIABLES {
        command.env_remove(name);
    }
    meridian_loop::unblock_signals(&mut command);
    if let Err(error) = async_process::Command::from(command).spawn() {
        tracing::warn!("cannot open Settings at the shortcuts: {error}");
    }
}

fn sync_held_accelerators(app_id: &str, held: &mut [Held], kept: &[AppShortcut]) -> Vec<String> {
    let mut changed = Vec::new();
    for entry in held {
        let next = kept
            .iter()
            .find(|kept| kept.app_id == app_id && kept.id == entry.id)
            .map_or("", |kept| kept.accelerator.as_str());
        if next != entry.accelerator {
            entry.accelerator = next.to_owned();
            changed.push(entry.id.clone());
        }
    }
    changed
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

#[cfg(test)]
mod tests;
