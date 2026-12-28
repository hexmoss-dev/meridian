//! Applets that are programs, as the shell runs them: a process for each
//! place one has, or one for all of them, started again when it ends, whose
//! lines of JSON on its standard output tell what it shows, and to whose
//! standard input go lines telling what is done with it. What it shows is drawn in the shell's own
//! look: an icon, a label and a tooltip, a menu and a card it describes.

use meridian_locale::tr;
use std::{
    cell::{Cell, Ref, RefCell},
    collections::{HashMap, VecDeque},
    path::{Path, PathBuf},
    rc::{Rc, Weak},
    time::Duration,
};

use meridian_applets::{
    program::{Manifest, RESTART_ACTION},
    settings::Kind as SettingKind,
};
use meridian_config::groups;
use meridian_toolkit::{Paint, paint};
use serde_json::{Map, Value, json};
use zeroize::Zeroizing;

use crate::config;

mod applet;
mod edited;
mod journal;
mod notice;
mod process;
mod scope;
mod session;

#[cfg(test)]
pub(crate) use applet::popup_menu;
pub use applet::{Applet, Event, Picked, Popup, applet_card, described_menu, gauge};
use process::{PROCESSES, Process};
#[cfg(test)]
use process::{Running, Waiting};

/// How far apart programs placed together start, those placed as the
/// shell starts among them, so they do not all start up at once.
const STARTED_APART: Duration = Duration::from_millis(100);
const MAX_WIDGETS: usize = 200;
const MAX_ITEMS: usize = 500;
const MAX_CHARS: usize = 4096;

/// The applets enabled that can run, by id: looked for off the main loop,
/// and again whenever which are enabled, or where from, changes, or the
/// files of one enabled from a folder are edited.
pub struct Enabled {
    found: RefCell<HashMap<String, Manifest>>,
    looks: Cell<u64>,
    following: RefCell<Option<config::Following>>,
    changed: Box<dyn Fn()>,
    edits: edited::Edits,
}

impl Enabled {
    pub fn new(changed: impl Fn() + 'static) -> Rc<Self> {
        let enabled = Rc::new(Self {
            found: RefCell::default(),
            looks: Cell::new(0),
            following: RefCell::default(),
            changed: Box::new(changed),
            edits: edited::Edits::default(),
        });
        let weak = Rc::downgrade(&enabled);
        let was = config::get::<groups::Panel>();
        let kept = RefCell::new((was.enabled_applets, was.applet_sources));
        let following = config::follow::<groups::Panel>(move |panel| {
            let now = (panel.enabled_applets, panel.applet_sources);
            if *kept.borrow() != now
                && let Some(enabled) = weak.upgrade()
            {
                kept.replace(now);
                enabled.look();
            }
        });
        enabled.following.replace(Some(following));
        enabled.look();
        enabled
    }

    pub fn get(&self, id: &str) -> Option<Manifest> {
        self.found.borrow().get(id).cloned()
    }

    fn look(self: &Rc<Self>) {
        let look = self.looks.get() + 1;
        self.looks.set(look);
        let weak = Rc::downgrade(self);
        let panel = config::get::<groups::Panel>();
        meridian_loop::spawn(async move {
            let found = meridian_applets::program::runnable(&panel).await;
            if let Some(enabled) = weak.upgrade()
                && enabled.looks.get() == look
            {
                edited::restart_edited(&enabled.edits.take(), &found);
                enabled.found.replace(found);
                enabled.follow_edits();
                (enabled.changed)();
            }
            remove_unused_checkouts(panel).await;
        });
    }
}

thread_local! {
    static RUNNING_FROM: RefCell<HashMap<PathBuf, usize>> = RefCell::default();
    static STARTS: RefCell<Starts> = RefCell::default();
}

#[derive(Default)]
struct Starts {
    shown: bool,
    waiting: VecDeque<Weak<Process>>,
    pacing: bool,
}

/// Adds the action `meridian applet restart` runs: the program of the
/// instance it names started again now, as Restart in its menu does; for
/// an applet whose instances share one, that one.
pub fn add_actions(application: &crate::actions::Actions) {
    application.add(RESTART_ACTION, Some("s"), |instance| {
        let Some(instance) = instance.and_then(|instance| String::try_from(instance).ok()) else {
            return;
        };
        let processes: Vec<Rc<Process>> = PROCESSES.with_borrow(|processes| {
            (processes.iter())
                .filter_map(Weak::upgrade)
                .filter(|process| {
                    (process.instances().iter()).any(|program| program.instance == instance)
                })
                .collect()
        });
        for process in processes {
            process.restart();
        }
    });
}

/// Lets the programs placed start, the shell's bar or dock having first
/// shown.
pub fn shell_shown() {
    STARTS.with_borrow_mut(|starts| starts.shown = true);
    start_next();
}

fn start_next() {
    let next = STARTS.with_borrow_mut(|starts| {
        if !starts.shown || starts.pacing {
            return None;
        }
        let next =
            std::iter::from_fn(|| starts.waiting.pop_front()).find_map(|waiting| waiting.upgrade());
        starts.pacing = next.is_some();
        next
    });
    let Some(process) = next else {
        return;
    };
    process.spawn();
    meridian_loop::after(STARTED_APART, || {
        STARTS.with_borrow_mut(|starts| starts.pacing = false);
        start_next();
    })
    .keep();
}

async fn remove_unused_checkouts(panel: groups::Panel) {
    let in_use = |checkout: &Path| {
        RUNNING_FROM
            .with_borrow(|running| running.keys().any(|folder| folder.starts_with(checkout)))
    };
    meridian_applets::sources::remove_unused_checkouts(panel, in_use).await;
}

impl Drop for Enabled {
    fn drop(&mut self) {
        self.edits.stop();
    }
}

/// What the program last said it shows.
#[derive(Debug, Default)]
pub struct State {
    /// An icon name, or the path of a picture.
    pub icon: Option<String>,
    /// A meter drawn under the icon.
    pub gauge: Option<Gauge>,
    pub label: String,
    /// Text as wide as the room kept for the label, so that its figures
    /// changing do not move what is beside it.
    pub label_room: String,
    pub tooltip: String,
    pub urgent: bool,
    pub menu: Vec<Value>,
    pub card: Option<Value>,
    /// Once it ended too often: the last it wrote of what went wrong.
    pub broken: Option<String>,
}

impl State {
    pub fn has_popup(&self) -> bool {
        self.broken.is_some() || self.card.is_some() || !self.menu.is_empty()
    }

    fn merge(&mut self, update: &Map<String, Value>) -> bool {
        let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
        let mut changed = false;
        for (key, value) in update {
            changed |= match key.as_str() {
                "icon" => {
                    let (icon, gauge) = match value {
                        Value::Object(drawn) => (
                            drawn.get("name").and_then(Value::as_str).map(str::to_owned),
                            Gauge::of(drawn),
                        ),
                        _ => (value.as_str().map(str::to_owned), None),
                    };
                    put(&mut self.icon, icon) | put(&mut self.gauge, gauge)
                }
                "label" => put(&mut self.label, text(value)),
                "label_room" => put(&mut self.label_room, text(value)),
                "tooltip" => put(&mut self.tooltip, text(value)),
                "urgent" => put(&mut self.urgent, value.as_bool().unwrap_or(false)),
                "menu" => put(
                    &mut self.menu,
                    value.as_array().cloned().unwrap_or_default(),
                ),
                "card" => put(&mut self.card, Some(value.clone()).filter(Value::is_object)),
                _ => false,
            };
        }
        changed
    }
}

fn fit(update: &mut Map<String, Value>) -> bool {
    let mut cut = false;
    if let Some(Value::Array(widgets)) = update
        .get_mut("card")
        .and_then(|card| card.get_mut("widgets"))
    {
        cut = widgets.len() > MAX_WIDGETS;
        widgets.truncate(MAX_WIDGETS);
    }
    for value in update.values_mut() {
        cut |= cut_to_size(value);
    }
    cut
}

fn cut_to_size(value: &mut Value) -> bool {
    match value {
        Value::String(text) => match text.char_indices().nth(MAX_CHARS) {
            Some((at, _)) => {
                text.truncate(at);
                true
            }
            None => false,
        },
        Value::Array(items) => {
            let mut cut = items.len() > MAX_ITEMS;
            items.truncate(MAX_ITEMS);
            for item in items {
                cut |= cut_to_size(item);
            }
            cut
        }
        Value::Object(fields) => {
            let mut cut = false;
            for field in fields.values_mut() {
                cut |= cut_to_size(field);
            }
            cut
        }
        _ => false,
    }
}

/// A meter the shell draws under a program's icon: how full it is, and
/// the signal it is drawn in, if any.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Gauge {
    pub share: f32,
    pub level: Option<Level>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Success,
    Warning,
    Error,
}

impl Gauge {
    fn of(drawn: &Map<String, Value>) -> Option<Self> {
        let share = drawn
            .get("gauge")
            .and_then(Value::as_f64)
            .filter(|share| share.is_finite())?;
        Some(Self {
            share: share.clamp(0.0, 1.0) as f32,
            level: Level::of(drawn.get("level")),
        })
    }
}

impl Level {
    /// The level `named` names, as a line writes it.
    pub fn of(named: Option<&Value>) -> Option<Self> {
        match named?.as_str()? {
            "success" => Some(Self::Success),
            "warning" => Some(Self::Warning),
            "error" => Some(Self::Error),
            _ => None,
        }
    }

    /// What it fills.
    pub fn fill(self) -> Paint {
        match self {
            Self::Success => paint::SUCCESS,
            Self::Warning => paint::WARNING,
            Self::Error => paint::ERROR,
        }
    }

    /// Text and symbols in it.
    pub fn text(self) -> Paint {
        match self {
            Self::Success => paint::SUCCESS_TEXT,
            Self::Warning => paint::WARNING_TEXT,
            Self::Error => paint::ERROR_TEXT,
        }
    }
}

fn put<T: PartialEq>(field: &mut T, value: T) -> bool {
    if *field == value {
        return false;
    }
    *field = value;
    true
}

/// An applet placed: what its program last said it shows there, and what
/// it is told of what is done with it.
pub struct Program {
    process: Rc<Process>,
    instance: String,
    place: &'static str,
    settings: RefCell<Value>,
    state: RefCell<State>,
    card_shown: Cell<bool>,
    visible: Cell<bool>,
    changed: RefCell<Vec<Box<dyn Fn()>>>,
    opening: RefCell<Vec<Box<dyn Fn()>>>,
    /// Its secret settings as the keyring keeps them, by key; whether they
    /// were read since it was placed, for its program to be told its
    /// settings only once they are; and the last time they were asked
    /// for, whose answer alone is taken.
    secrets: RefCell<HashMap<String, Zeroizing<String>>>,
    secrets_read: Cell<bool>,
    secrets_asked: Cell<u64>,
    noticing: Cell<bool>,
}

impl Program {
    /// Runs the applet of `manifest` as `instance`, placed in `place`,
    /// with `settings` sent to it first: in a program of its own started
    /// in its turn, or in the one its instances share.
    pub fn start(
        manifest: Manifest,
        instance: &str,
        place: &'static str,
        settings: Value,
    ) -> Rc<Self> {
        let (process, fresh) = Process::of(manifest, instance);
        let program = Rc::new(Self {
            process: Rc::clone(&process),
            instance: instance.to_owned(),
            place,
            settings: RefCell::new(settings),
            state: RefCell::default(),
            card_shown: Cell::new(false),
            visible: Cell::new(true),
            changed: RefCell::default(),
            opening: RefCell::default(),
            secrets: RefCell::default(),
            secrets_read: Cell::new(true),
            secrets_asked: Cell::new(0),
            noticing: Cell::new(false),
        });
        if !program.secret_marks(&program.settings.borrow()).is_empty() {
            program.secrets_read.set(false);
            program.read_secrets();
        }
        process.instances.borrow_mut().push(Rc::downgrade(&program));
        RUNNING_FROM.with_borrow_mut(|running| {
            *running.entry(process.manifest.folder.clone()).or_default() += 1;
        });
        if fresh {
            STARTS.with_borrow_mut(|starts| starts.waiting.push_back(Rc::downgrade(&process)));
            start_next();
        } else {
            program.introduce();
        }
        program
    }

    pub fn name(&self) -> &str {
        &self.process.manifest.name
    }

    pub fn instance(&self) -> &str {
        &self.instance
    }

    /// "panel" or "dock".
    pub fn place(&self) -> &'static str {
        self.place
    }

    /// The applet's manifest, as it was read when it started.
    pub fn manifest(&self) -> &Manifest {
        &self.process.manifest
    }

    pub fn state(&self) -> Ref<'_, State> {
        self.state.borrow()
    }

    /// The icon it shows, an icon name or the path of a picture: its
    /// manifest's until it names one, and a broken one once it ended too
    /// often.
    pub fn icon(&self) -> String {
        let state = self.state();
        if state.broken.is_some() {
            return "dialog-error-symbolic".to_owned();
        }
        state
            .icon
            .clone()
            .filter(|icon| !icon.is_empty())
            .unwrap_or_else(|| self.process.manifest.icon.clone())
    }

    /// The meter it draws under its icon, unless it is broken.
    pub fn gauge(&self) -> Option<Gauge> {
        let state = self.state();
        state.gauge.filter(|_| state.broken.is_none())
    }

    /// What screen readers call it: its name, and the label it shows.
    pub fn accessible_name(&self) -> String {
        let state = self.state();
        spoken(self.name(), &state.label, state.broken.is_some())
    }

    /// What it says while the pointer rests on it.
    pub fn tooltip(&self) -> String {
        let state = self.state();
        match &state.broken {
            Some(error) if error.is_empty() => {
                tr!("applet-stopped-working", applet = self.name())
            }
            Some(error) => tr!(
                "applet-stopped-working-error",
                applet = self.name(),
                error = error
            ),
            None if state.tooltip.is_empty() => self.name().to_owned(),
            None => state.tooltip.clone(),
        }
    }

    /// Has `changed` run whenever what it shows changes.
    pub fn connect_changed(&self, changed: impl Fn() + 'static) {
        self.changed.borrow_mut().push(Box::new(changed));
    }

    fn notify(&self) {
        for changed in self.changed.borrow().iter() {
            changed();
        }
    }

    /// Has `open` run whenever its card or menu is asked to open.
    pub fn connect_opening(&self, open: impl Fn() + 'static) {
        self.opening.borrow_mut().push(Box::new(open));
    }

    fn ask_open(&self) {
        for open in self.opening.borrow().iter() {
            open();
        }
    }

    fn notify_soon(self: &Rc<Self>) {
        if self.noticing.replace(true) {
            return;
        }
        let weak = Rc::downgrade(self);
        meridian_loop::idle(move || {
            if let Some(program) = weak.upgrade() {
                program.noticing.set(false);
                program.notify();
            }
        });
    }

    /// Tells it what its settings are now, as `panel` keeps them, unless
    /// it was told so already.
    pub fn take_settings(self: &Rc<Self>, panel: &groups::Panel) {
        let settings = meridian_applets::settings::json(&meridian_applets::settings::values(
            panel,
            &self.instance,
            &self.process.manifest.settings,
        ));
        if *self.settings.borrow() == settings {
            return;
        }
        let kept_again = self.secret_marks(&settings) != self.secret_marks(&self.settings.borrow());
        self.settings.replace(settings);
        // Told once what the keyring keeps now is read.
        if kept_again {
            self.read_secrets();
        } else {
            self.send(&self.settings_event());
        }
    }

    fn secret_marks(&self, settings: &Value) -> Vec<String> {
        self.process
            .manifest
            .settings
            .iter()
            .filter(|setting| setting.kind == SettingKind::Secret)
            .filter_map(|setting| settings.get(&setting.key)?.as_str())
            .filter(|marked| !marked.is_empty())
            .map(str::to_owned)
            .collect()
    }

    fn read_secrets(self: &Rc<Self>) {
        let asked = self.secrets_asked.get() + 1;
        self.secrets_asked.set(asked);
        let (weak, instance) = (Rc::downgrade(self), self.instance.clone());
        meridian_loop::spawn(async move {
            let read = meridian_applets::secrets::read(&instance).await;
            let Some(program) = weak
                .upgrade()
                .filter(|program| program.secrets_asked.get() == asked)
            else {
                return;
            };
            let read = read.unwrap_or_else(|error| {
                tracing::warn!("the secrets of {instance} could not be read: {error}");
                HashMap::new()
            });
            program.secrets.replace(read);
            let process = &program.process;
            if program.secrets_read.replace(true) {
                program.send(&program.settings_event());
            } else if process.held.replace(false) {
                process.spawn();
            } else if process.process.borrow().is_some() {
                program.introduce();
            }
        });
    }

    fn settings_event(&self) -> Value {
        let mut settings = self.settings.borrow().clone();
        let secrets = self.secrets.borrow();
        for setting in &self.process.manifest.settings {
            if setting.kind == SettingKind::Secret {
                let secret = secrets
                    .get(&setting.key)
                    .map_or("", |secret| secret.as_str());
                settings[&setting.key] = json!(secret);
            }
        }
        let mut event = json!({"event": "settings", "settings": settings});
        if self.process.manifest.shared {
            event["place"] = json!(self.place);
        }
        event
    }

    fn introduce(&self) {
        if !self.secrets_read.get() {
            return;
        }
        self.send(&self.settings_event());
        if self.card_shown.get() {
            self.send(&json!({"event": "opened"}));
        }
        if !self.visible.get() {
            self.tell_visible();
        }
    }

    /// Takes in whether a panel or the dock shows it in sight, telling a
    /// program written for the second protocol as that changes.
    pub fn set_visible(&self, visible: bool) {
        if self.visible.replace(visible) != visible {
            self.tell_visible();
        }
    }

    fn tell_visible(&self) {
        if self.process.manifest.protocol >= 2 {
            self.send(&json!({"event": "visible", "visible": self.visible.get()}));
        }
    }

    /// Tells it its card shows, or no longer does.
    pub fn card_shown(&self, shown: bool) {
        self.card_shown.set(shown);
        self.send(&json!({"event": if shown { "opened" } else { "closed" }}));
    }

    /// Starts its program again now, broken or not, as Restart in its
    /// menu asks.
    pub fn restart(&self) {
        self.process.restart();
    }

    /// Writes `event` to its program, as a line, after those before it,
    /// saying which instance it is about when the program runs for all of
    /// them; while the program is not running, nothing is kept for it.
    pub fn send(&self, event: &Value) {
        if self.process.manifest.shared {
            let mut event = event.clone();
            event["instance"] = json!(self.instance);
            self.process.send(&event);
        } else {
            self.process.send(event);
        }
    }
}

impl Drop for Program {
    fn drop(&mut self) {
        self.process
            .instances
            .borrow_mut()
            .retain(|program| program.strong_count() > 0);
        let remaining = self.process.instances();
        // A program going on for its other instances stops showing it.
        if self.process.manifest.shared && !remaining.is_empty() {
            self.process
                .send(&json!({"event": "removed", "instance": self.instance}));
        }
        if self.process.held.get()
            && !remaining.is_empty()
            && remaining.iter().all(|program| program.secrets_read.get())
        {
            self.process.held.set(false);
            let process = Rc::downgrade(&self.process);
            meridian_loop::idle(move || {
                if let Some(process) = process.upgrade()
                    && process.process.borrow().is_none()
                    && !process.instances().is_empty()
                {
                    process.spawn();
                }
            });
        }
        let last = RUNNING_FROM.with_borrow_mut(|running| {
            let folder = &self.process.manifest.folder;
            let count = running.get_mut(folder).map(|count| {
                *count -= 1;
                *count
            });
            if count == Some(0) {
                running.remove(folder);
            }
            count == Some(0)
        });
        // What an update moved it from may be left unused.
        if last {
            let panel = config::get::<groups::Panel>();
            meridian_loop::spawn(remove_unused_checkouts(panel));
        }
    }
}

fn cut(text: &str, most: usize) -> &str {
    text.char_indices()
        .nth(most)
        .map_or(text, |(at, _)| &text[..at])
}

fn spoken(name: &str, label: &str, broken: bool) -> String {
    if label.is_empty() || broken {
        name.to_owned()
    } else {
        tr!("applet-label", applet = name, label = label)
    }
}

#[cfg(test)]
mod tests;
