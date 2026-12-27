//! org.freedesktop.impl.portal.GlobalShortcuts: shortcuts an app has work
//! whatever window has the keyboard. The user is asked once which an app
//! may have; what they allow is kept with Meridian's keybindings, where
//! Settings changes it, and the compositor takes the keys from the session.

use meridian_locale::tr;
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    rc::{Rc, Weak},
    sync::{Arc, Mutex},
};

use futures_channel::{mpsc, oneshot};
use futures_util::{StreamExt, lock::Mutex as AsyncMutex};
use meridian_config::{
    Group, Store,
    groups::{self, AppShortcut},
};
use meridian_toolkit::accelerator;
use zbus::zvariant::{ObjectPath, OwnedObjectPath};

use crate::{
    options,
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
const MAX_TRIGGER_BYTES: usize = 256;
// Caps untrusted D-Bus BindShortcuts payloads before dialog layout or config persistence.
const MAX_SHORTCUTS_PER_APP: usize = 64;
const MAX_SHORTCUT_ID_BYTES: usize = 256;
const MAX_DESCRIPTION_BYTES: usize = 512;

const MODIFIER_KEYSYMS: &[&str] = &[
    "Shift_L",
    "Shift_R",
    "Control_L",
    "Control_R",
    "Alt_L",
    "Alt_R",
    "Super_L",
    "Super_R",
    "Meta_L",
    "Meta_R",
    "Hyper_L",
    "Hyper_R",
    "Caps_Lock",
    "Shift_Lock",
    "Num_Lock",
    "ISO_Level3_Shift",
    "ISO_Level5_Shift",
    "Mode_switch",
    "VoidSymbol",
];

// Mirrors the session-reserved chords refused unconditionally by the compositor.
const SESSION_RESERVED: [&str; 13] = [
    "<Control><Alt>BackSpace",
    "<Control><Alt>F1",
    "<Control><Alt>F2",
    "<Control><Alt>F3",
    "<Control><Alt>F4",
    "<Control><Alt>F5",
    "<Control><Alt>F6",
    "<Control><Alt>F7",
    "<Control><Alt>F8",
    "<Control><Alt>F9",
    "<Control><Alt>F10",
    "<Control><Alt>F11",
    "<Control><Alt>F12",
];

type Described = Vec<(String, Properties)>;

enum Approval {
    Granted(Vec<(String, String)>),
    Refused(Response),
}

struct Asked {
    id: String,
    description: String,
    preferred: Option<String>,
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
    bound: Arc<Mutex<Vec<String>>>,
    presses: mpsc::UnboundedSender<(String, bool, u32)>,
    cancel_bind: RefCell<Vec<oneshot::Sender<()>>>,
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

impl AppSession {
    fn on_close(&self) -> oneshot::Receiver<()> {
        let (sender, receiver) = oneshot::channel();
        let mut cancel_bind = self.cancel_bind.borrow_mut();
        cancel_bind.retain(|existing| !existing.is_canceled());
        cancel_bind.push(sender);
        receiver
    }

    fn described(&self) -> Described {
        let bound = self.bound.lock().expect("the bound shortcuts");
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
    weak: Weak<Self>,
}

impl GlobalShortcuts {
    pub fn export(bus: &Bus, wayland: Option<&Rc<Wayland>>) -> Result<Self, Refusal> {
        let shortcuts = Rc::new_cyclic(|weak| Shortcuts {
            bus: bus.clone(),
            wayland: wayland.cloned(),
            sessions: RefCell::default(),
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
                        let asked = asked
                            .into_iter()
                            .take(MAX_SHORTCUTS_PER_APP * 4)
                            .map(asked_of)
                            .collect();
                        meridian_loop::spawn(async move {
                            let answer = shortcuts
                                .bind(handle.as_str(), path.as_str(), asked, &parent_window)
                                .await;
                            call.reply(answer);
                        });
                        return;
                    }
                    Err(refused) => Err(refused),
                }
            }
            "ListShortcuts" => call
                .args::<(OwnedObjectPath, OwnedObjectPath)>()
                .and_then(|(_, path)| self.session(path.as_str()))
                .map(|session| {
                    let results = if session.bound_once.get() {
                        session.results()
                    } else {
                        session.persisted_results(&Self::kept().apps)
                    };
                    portal::response(Response::Success, results)
                }),
            "ConfigureShortcuts" => call
                .args::<(OwnedObjectPath, String, Properties)>()
                .and_then(|(path, _, _)| self.session(path.as_str()))
                .map(|_| {
                    open_settings();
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
                bind_turn: AsyncMutex::new(()),
                _registration: registration,
                _listening: listening,
            }),
        );
        Ok(())
    }

    fn kept() -> groups::Shortcuts {
        Store::desktop().get::<groups::Shortcuts>()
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
        path: &str,
        mut asked: Vec<Asked>,
        parent_window: &str,
    ) -> Result<Return, Refusal> {
        let session = self.session(path)?;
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
        if !self.is_active(&session) {
            return Ok(portal::response(Response::Other, portal::Results::new()));
        }
        let mut seen = HashSet::new();
        asked.retain(|item| !item.id.is_empty() && seen.insert(item.id.clone()));
        asked.truncate(MAX_SHORTCUTS_PER_APP);
        let kept = Self::kept();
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
            let clipboard_history = Store::desktop().get::<groups::Privacy>().clipboard_history;
            match self
                .approve_shortcuts(
                    &mut request,
                    &session,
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
        if !self.is_active(&session) {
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
        take_keys(&wayland, &session, |_| true).await;
        if !self.is_active(&session) {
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
    let _turn = session.bind_turn.lock().await;
    if !weak.upgrade().is_some_and(|s| s.is_active(&session)) {
        return;
    }
    let kept = Shortcuts::kept();
    let changed =
        sync_held_accelerators(&session.app_id, &mut session.held.borrow_mut(), &kept.apps);
    if changed.is_empty() {
        return;
    }
    take_keys(&wayland, &session, |id| {
        changed.iter().any(|changed| changed == id)
    })
    .await;
    if !weak.upgrade().is_some_and(|s| s.is_active(&session)) {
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
            .expect("the bound shortcuts")
            .retain(|bound| *bound != id);
        if held.accelerator.is_empty() {
            continue;
        }
        let (bound, presses) = (Arc::clone(&session.bound), session.presses.clone());
        held.shortcut = wayland.bind_shortcut(
            &held.accelerator,
            Sink::new(move |event| match event {
                meridian_shortcut_v1::Event::Bound => {
                    bound.lock().expect("the bound shortcuts").push(id.clone());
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

async fn ask(app_id: &str, proposed: &[Proposed], parent_window: &str) -> bool {
    let shortcuts = question_shortcuts(proposed);
    let text = Text {
        title: tr!("shortcuts"),
        subtitle: tr!("allow-shortcuts-in-every-app"),
        body: tr!(
            "app-wants-these-shortcuts-to-work",
            app = &question::app_name(app_id)
        ),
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

fn question_shortcuts(proposed: &[Proposed]) -> Vec<question::Shortcut> {
    proposed
        .iter()
        .map(|entry| question::Shortcut {
            description: entry.description.clone(),
            keys: (!entry.accelerator.is_empty()).then(|| accelerator::label(&entry.accelerator)),
            conflict: entry
                .conflict
                .as_ref()
                .map(|(requested, source)| conflict_message(requested, source)),
        })
        .collect()
}

fn conflict_message(requested: &str, source: &ConflictSource) -> String {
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
        ConflictSource::App(app_id) => tr!(
            "shortcut-conflict-app",
            shortcut = &shortcut,
            app = &question::app_name(app_id)
        ),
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

fn accelerators_match(existing: &str, requested: &str) -> bool {
    // xkbcommon's keysym lookup builds a CString and panics on interior NULs.
    !existing.is_empty()
        && !existing.chars().any(char::is_control)
        && accelerator::same(existing, requested)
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

fn asked_of((id, details): (String, Properties)) -> Asked {
    Asked {
        description: truncate_utf8(
            &options::text(&details, "description"),
            MAX_DESCRIPTION_BYTES,
        ),
        preferred: accelerator_of(&options::text(&details, "preferred_trigger")),
        id: truncate_utf8(&id, MAX_SHORTCUT_ID_BYTES),
    }
}

fn accelerator_of(trigger: &str) -> Option<String> {
    // Reject control characters before trimming or calling xkbcommon, whose
    // keysym lookup builds a CString and panics on interior NULs.
    if trigger.len() > MAX_TRIGGER_BYTES || trigger.chars().any(char::is_control) {
        return None;
    }
    let trigger = trigger.trim();
    if trigger.is_empty() {
        return None;
    }
    let text = if trigger.starts_with('<') {
        if !angle_trigger_valid(trigger) {
            return None;
        }
        trigger.to_owned()
    } else {
        plus_trigger_to_accelerator(trigger)?
    };
    let canonical = accelerator::canonical(&text)?;
    let parsed = meridian_desktop::accelerator::parse(&canonical)?;
    if MODIFIER_KEYSYMS.contains(&parsed.key) {
        return None;
    }
    Some(canonical)
}

fn angle_trigger_valid(trigger: &str) -> bool {
    if trigger.contains('+') || trigger.chars().any(char::is_whitespace) {
        return false;
    }
    let mut seen = [false; 4];
    let mut rest = trigger;
    while let Some(tail) = rest.strip_prefix('<') {
        let Some((name, after)) = tail.split_once('>') else {
            return false;
        };
        let slot = match name.to_ascii_lowercase().as_str() {
            "shift" => 0,
            "control" | "ctrl" | "primary" => 1,
            "alt" | "mod1" => 2,
            "super" | "mod4" => 3,
            _ => return false,
        };
        if seen[slot] {
            return false;
        }
        seen[slot] = true;
        rest = after;
    }
    !rest.is_empty() && !rest.contains('<') && !rest.contains('>')
}

fn plus_trigger_to_accelerator(trigger: &str) -> Option<String> {
    let mut parts: Vec<&str> = trigger.split('+').map(str::trim).collect();
    let key = parts.pop().filter(|key| {
        !key.is_empty()
            && !key.contains('<')
            && !key.contains('>')
            && !key.chars().any(char::is_whitespace)
    })?;
    let mut seen = [false; 4];
    let mut text = String::new();
    for modifier in parts {
        let (slot, tag) = match modifier.to_ascii_uppercase().as_str() {
            "SHIFT" => (Some(0), "<Shift>"),
            "CTRL" | "CONTROL" => (Some(1), "<Control>"),
            "ALT" => (Some(2), "<Alt>"),
            "LOGO" | "SUPER" => (Some(3), "<Super>"),
            "NUM" => (None, ""),
            _ => return None,
        };
        if let Some(index) = slot {
            if seen[index] {
                return None;
            }
            seen[index] = true;
        }
        text.push_str(tag);
    }
    text.push_str(key);
    Some(text)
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
