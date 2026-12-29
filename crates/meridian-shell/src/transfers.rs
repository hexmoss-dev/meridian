//! Active file transfers reported over the session bus at
//! `org.hexmoss.meridian.Transfers`, shown by the dock's Transfers applet.

mod parse;
pub(crate) mod view;

use std::{
    cell::{Cell, RefCell},
    path::{Path, PathBuf},
    rc::{Rc, Weak},
    time::{Duration, Instant},
};

use futures_util::StreamExt;
use meridian_config::groups;
use meridian_loop::bus::{self, Properties, Refusal, Return};
#[cfg(test)]
use meridian_toolkit::{Paint, column, paint};
use zbus::{MatchRule, MessageStream, message::Message};

use self::parse::parse_transfer;
#[cfg(test)]
use self::parse::truncate_utf8;
#[cfg(test)]
use self::view::{
    BADGE_MIN, CARD_MAX_WIDTH, CARD_MIN_WIDTH, ICON_RATIO, RING_INSET, RING_STROKE_RATIO,
    TILE_ACCENT, TILE_ON_ACCENT, TilePalette, tile_center, tile_palette, tile_size,
    tile_spinner_scale,
};
pub use self::view::{card, tile, tooltip};
use crate::{actions::Actions, config};

pub const PATH: &str = "/org/hexmoss/meridian/Transfers";
pub const INTERFACE: &str = "org.hexmoss.meridian.Transfers";
pub const APPLET_ID: &str = "transfers";

/// Caps one transfer identifier; sufficient for UUIDs or decimal counters without
/// unbounded D-Bus map keys.
const MAX_ID_BYTES: usize = 128;
/// Bounds title and detail labels reshaped on every progress update.
const MAX_TEXT_BYTES: usize = 512;
/// Bounds desktop application identifiers stored for activation tokens.
const MAX_APP_ID_BYTES: usize = 256;
/// Caps unique target paths attached to a transfer for mount-matching before eject.
const MAX_TARGETS_PER_JOB: usize = 16;
/// Caps byte length of one serialized target URI or absolute path.
const MAX_TARGET_BYTES: usize = 4096;
/// Caps concurrent entries one D-Bus connection can register.
const MAX_JOBS_PER_SENDER: usize = 32;
/// Caps total rows kept and rendered across all reporting applications.
const MAX_TOTAL_JOBS: usize = 128;
/// Caps progress-only redraw notifications to 20 Hz during rapid bursts.
const PROGRESS_COALESCE: Duration = Duration::from_millis(50);
/// Application ID managed internally by the shell's Connectivity bridge so
/// external D-Bus reports never duplicate or leak finished items.
const INTERNAL_MANAGED_APP_ID: &str = "org.hexmoss.meridian.Connect";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum InternalAction {
    Cancel,
    Open,
}

type InternalHandler = Rc<dyn Fn(&str, InternalAction)>;

const INTROSPECTION: &str = r#"<node><interface name="org.hexmoss.meridian.Transfers">
  <method name="Report">
    <arg name="id" type="s" direction="in"/>
    <arg name="info" type="a{sv}" direction="in"/>
    <arg name="shown" type="b" direction="out"/>
  </method>
  <method name="Remove">
    <arg name="id" type="s" direction="in"/>
  </method>
  <signal name="Pause">
    <arg name="id" type="s"/>
  </signal>
  <signal name="Resume">
    <arg name="id" type="s"/>
  </signal>
  <signal name="Cancel">
    <arg name="id" type="s"/>
  </signal>
  <signal name="Open">
    <arg name="id" type="s"/>
    <arg name="activation_token" type="s"/>
  </signal>
</interface></node>"#;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransferState {
    Running,
    Waiting,
    Paused,
    Done,
    Cancelled,
    Failed,
}

impl TransferState {
    pub fn is_active(self) -> bool {
        matches!(self, Self::Running | Self::Waiting | Self::Paused)
    }

    fn from_wire(value: &str) -> Option<Self> {
        match value {
            "running" => Some(Self::Running),
            "waiting" => Some(Self::Waiting),
            "paused" => Some(Self::Paused),
            "done" => Some(Self::Done),
            "cancelled" => Some(Self::Cancelled),
            "failed" => Some(Self::Failed),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TransferKey {
    pub sender: String,
    pub id: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Transfer {
    pub key: TransferKey,
    pub title: String,
    pub detail: String,
    pub progress: Option<f32>,
    pub state: TransferState,
    pub pausable: bool,
    pub cancellable: bool,
    pub can_open: bool,
    pub app_id: Option<String>,
    pub targets: Vec<PathBuf>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Summary {
    pub total: usize,
    pub active: usize,
    pub progress: Option<f32>,
    pub waiting: bool,
    pub paused: bool,
    pub failed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ChangeKind {
    None,
    Progress,
    Immediate,
}

fn progress_percent(progress: Option<f32>) -> Option<u8> {
    progress.map(|fraction| (fraction.clamp(0.0, 1.0) * 100.0).round() as u8)
}

fn visible_change(previous: &Transfer, next: &Transfer) -> ChangeKind {
    if previous.state != next.state
        || previous.pausable != next.pausable
        || previous.cancellable != next.cancellable
        || previous.can_open != next.can_open
        || previous.targets != next.targets
    {
        return ChangeKind::Immediate;
    }
    if previous.title != next.title
        || previous.detail != next.detail
        || progress_percent(previous.progress) != progress_percent(next.progress)
    {
        return ChangeKind::Progress;
    }
    ChangeKind::None
}

#[derive(Default)]
struct Registry {
    entries: Vec<Transfer>,
}

impl Registry {
    fn report(
        &mut self,
        sender: &str,
        id: String,
        info: &Properties,
    ) -> Result<ChangeKind, Refusal> {
        let entry = parse_transfer(sender, id, info)?;
        if let Some(existing) = self.entries.iter_mut().find(|kept| kept.key == entry.key) {
            let change = visible_change(existing, &entry);
            if change == ChangeKind::None {
                existing.app_id = entry.app_id;
                return Ok(ChangeKind::None);
            }
            *existing = entry;
            return Ok(change);
        }
        let by_sender = self
            .entries
            .iter()
            .filter(|kept| kept.key.sender == sender)
            .count();
        if by_sender >= MAX_JOBS_PER_SENDER || self.entries.len() >= MAX_TOTAL_JOBS {
            return Err((
                bus::error::LIMITS_EXCEEDED,
                "too many active transfers".to_owned(),
            ));
        }
        self.entries.push(entry);
        Ok(ChangeKind::Immediate)
    }

    fn remove(&mut self, sender: &str, id: &str) -> bool {
        let before = self.entries.len();
        self.entries
            .retain(|kept| !(kept.key.sender == sender && kept.key.id == id));
        self.entries.len() != before
    }

    fn remove_sender(&mut self, sender: &str) -> bool {
        let before = self.entries.len();
        self.entries.retain(|kept| kept.key.sender != sender);
        self.entries.len() != before
    }

    fn replace_sender(&mut self, sender: &str, mut next: Vec<Transfer>) -> ChangeKind {
        let others = self
            .entries
            .iter()
            .filter(|kept| kept.key.sender != sender)
            .count();
        let limit = MAX_JOBS_PER_SENDER.min(MAX_TOTAL_JOBS.saturating_sub(others));
        next.truncate(limit);
        let prev: Vec<&Transfer> = self
            .entries
            .iter()
            .filter(|kept| kept.key.sender == sender)
            .collect();
        let change = sender_change(&prev, &next);
        if change == ChangeKind::None {
            return ChangeKind::None;
        }
        self.entries.retain(|kept| kept.key.sender != sender);
        self.entries.extend(next);
        change
    }

    fn summary(&self) -> Summary {
        let mut active = 0usize;
        let mut paused_active = 0usize;
        let mut determinate = 0usize;
        let mut sum = 0.0_f64;
        let mut waiting = false;
        let mut failed = false;
        for entry in &self.entries {
            if entry.state.is_active() {
                active += 1;
                if entry.state == TransferState::Paused {
                    paused_active += 1;
                }
                if let Some(fraction) = entry.progress {
                    sum += f64::from(fraction);
                    determinate += 1;
                }
            }
            if entry.state == TransferState::Waiting {
                waiting = true;
            }
            if entry.state == TransferState::Failed {
                failed = true;
            }
        }
        let progress = if determinate > 0 {
            Some((sum / determinate as f64).clamp(0.0, 1.0) as f32)
        } else if active == 0 && !self.entries.is_empty() {
            Some(1.0)
        } else {
            None
        };
        Summary {
            total: self.entries.len(),
            active,
            progress,
            waiting,
            paused: active > 0 && paused_active == active,
            failed,
        }
    }

    fn can_pause(&self, key: &TransferKey) -> bool {
        self.entries.iter().any(|entry| {
            &entry.key == key && entry.pausable && entry.state == TransferState::Running
        })
    }

    fn can_resume(&self, key: &TransferKey) -> bool {
        self.entries.iter().any(|entry| {
            &entry.key == key && entry.pausable && entry.state == TransferState::Paused
        })
    }

    fn can_cancel(&self, key: &TransferKey) -> bool {
        self.entries
            .iter()
            .any(|entry| &entry.key == key && entry.cancellable && entry.state.is_active())
    }

    fn active_for_mounts(&self, mounts: &[PathBuf]) -> Vec<Transfer> {
        if mounts.is_empty() {
            return Vec::new();
        }
        self.entries
            .iter()
            .filter(|entry| entry.state.is_active() && entry_touches_mounts(entry, mounts))
            .cloned()
            .collect()
    }
}

pub fn entry_touches_mounts(entry: &Transfer, mounts: &[PathBuf]) -> bool {
    entry
        .targets
        .iter()
        .any(|target| path_on_mounts(target, mounts))
}

fn path_on_mounts(target: &Path, mounts: &[PathBuf]) -> bool {
    mounts
        .iter()
        .any(|mount| !mount.as_os_str().is_empty() && target.starts_with(mount))
}

type Changed = Rc<dyn Fn()>;

#[derive(Default)]
struct Notifier {
    followers: RefCell<Vec<(u64, Changed)>>,
    next_follower: Cell<u64>,
    last_notified: Cell<Option<Instant>>,
    pending: RefCell<Option<meridian_loop::Source>>,
}

impl Notifier {
    fn follow(&self, changed: impl Fn() + 'static) -> u64 {
        let id = self.next_follower.get();
        self.next_follower.set(id + 1);
        self.followers.borrow_mut().push((id, Rc::new(changed)));
        id
    }

    fn unfollow(&self, id: u64) {
        self.followers.borrow_mut().retain(|(kept, _)| *kept != id);
    }

    fn emit(&self) {
        let followers: Vec<Changed> = self
            .followers
            .borrow()
            .iter()
            .map(|(_, changed)| Rc::clone(changed))
            .collect();
        for changed in followers {
            changed();
        }
    }

    fn notify(self: &Rc<Self>, kind: ChangeKind, coalesce: Duration) {
        match kind {
            ChangeKind::None => {}
            ChangeKind::Immediate => {
                self.pending.borrow_mut().take();
                self.last_notified.set(Some(Instant::now()));
                self.emit();
            }
            ChangeKind::Progress => {
                let now = Instant::now();
                let remaining = self
                    .last_notified
                    .get()
                    .and_then(|last| coalesce.checked_sub(now.saturating_duration_since(last)))
                    .filter(|delay| !delay.is_zero());
                let Some(delay) = remaining else {
                    self.pending.borrow_mut().take();
                    self.last_notified.set(Some(now));
                    self.emit();
                    return;
                };
                if self.pending.borrow().is_some() {
                    return;
                }
                let weak = Rc::downgrade(self);
                let timer = meridian_loop::after(delay, move || {
                    if let Some(notifier) = weak.upgrade() {
                        notifier.pending.borrow_mut().take();
                        notifier.last_notified.set(Some(Instant::now()));
                        notifier.emit();
                    }
                });
                self.pending.replace(Some(timer));
            }
        }
    }
}

pub struct Transfers {
    registry: RefCell<Registry>,
    notifier: Rc<Notifier>,
    dock_placed: Rc<Cell<bool>>,
    _dock_config: Option<config::Following>,
    actions: Option<Actions>,
    internal_handlers: RefCell<Vec<(String, InternalHandler)>>,
    watching: RefCell<Option<meridian_loop::Task>>,
}

impl Transfers {
    pub fn serve(application: &Actions) -> Rc<Self> {
        let dock_placed = Rc::new(Cell::new(dock_applet_placed_in(
            &config::get::<groups::Dock>(),
        )));
        let placed_flag = Rc::clone(&dock_placed);
        let dock_config = config::follow::<groups::Dock>(move |dock| {
            placed_flag.set(dock_applet_placed_in(&dock));
        });
        let transfers = Rc::new(Self {
            registry: RefCell::default(),
            notifier: Rc::default(),
            dock_placed,
            _dock_config: Some(dock_config),
            actions: Some(application.clone()),
            internal_handlers: RefCell::default(),
            watching: RefCell::default(),
        });
        let weak = Rc::downgrade(&transfers);
        application.serve(PATH, INTROSPECTION, move |actions, call| {
            let answered = match weak.upgrade() {
                Some(transfers) => transfers.handle_call(&call, || transfers.dock_placed.get()),
                None => Err((bus::error::FAILED, "shell is shutting down".to_owned())),
            };
            actions.reply(&call, answered);
        });
        let weak = Rc::downgrade(&transfers);
        let connection = application.connection().clone();
        let watching = meridian_loop::Task::start(watch_disconnects(weak, connection));
        transfers.watching.replace(Some(watching));
        transfers
    }

    #[cfg(test)]
    pub(crate) fn detached() -> Rc<Self> {
        Rc::new(Self {
            registry: RefCell::default(),
            notifier: Rc::default(),
            dock_placed: Rc::new(Cell::new(true)),
            _dock_config: None,
            actions: None,
            internal_handlers: RefCell::default(),
            watching: RefCell::default(),
        })
    }

    pub(crate) fn register_internal_handler(
        &self,
        sender: &str,
        handler: impl Fn(&str, InternalAction) + 'static,
    ) {
        let mut handlers = self.internal_handlers.borrow_mut();
        handlers.retain(|(existing, _)| existing != sender);
        handlers.push((sender.to_owned(), Rc::new(handler)));
    }

    pub(crate) fn replace_internal(&self, sender: &str, entries: Vec<Transfer>) {
        let change = self.registry.borrow_mut().replace_sender(sender, entries);
        self.notifier.notify(change, PROGRESS_COALESCE);
    }

    fn dispatch_internal(&self, key: &TransferKey, action: InternalAction) -> bool {
        let handler = self
            .internal_handlers
            .borrow()
            .iter()
            .find(|(sender, _)| sender == &key.sender)
            .map(|(_, handler)| Rc::clone(handler));
        if let Some(handler) = handler {
            handler(&key.id, action);
            true
        } else {
            false
        }
    }

    pub fn follow(&self, changed: impl Fn() + 'static) -> u64 {
        self.notifier.follow(changed)
    }

    pub fn unfollow(&self, id: u64) {
        self.notifier.unfollow(id);
    }

    pub fn is_empty(&self) -> bool {
        self.registry.borrow().entries.is_empty()
    }

    pub fn entries(&self) -> Vec<Transfer> {
        self.registry.borrow().entries.clone()
    }

    pub fn active_for_mounts(&self, mounts: &[PathBuf]) -> Vec<Transfer> {
        self.registry.borrow().active_for_mounts(mounts)
    }

    pub fn summary(&self) -> Summary {
        self.registry.borrow().summary()
    }

    pub fn app_id(&self, key: &TransferKey) -> Option<String> {
        self.registry
            .borrow()
            .entries
            .iter()
            .find(|entry| &entry.key == key)
            .and_then(|entry| entry.app_id.clone())
    }

    pub fn pause(&self, key: &TransferKey) {
        if self.registry.borrow().can_pause(key)
            && let Some(actions) = &self.actions
        {
            actions.signal_to(Some(&key.sender), PATH, INTERFACE, "Pause", &(&key.id,));
        }
    }

    pub fn resume(&self, key: &TransferKey) {
        if self.registry.borrow().can_resume(key)
            && let Some(actions) = &self.actions
        {
            actions.signal_to(Some(&key.sender), PATH, INTERFACE, "Resume", &(&key.id,));
        }
    }

    pub fn cancel(&self, key: &TransferKey) {
        if !self.registry.borrow().can_cancel(key) {
            return;
        }
        if self.dispatch_internal(key, InternalAction::Cancel) {
            return;
        }
        if let Some(actions) = &self.actions {
            actions.signal_to(Some(&key.sender), PATH, INTERFACE, "Cancel", &(&key.id,));
        }
    }

    pub fn open(&self, key: &TransferKey, activation_token: &str) {
        let allowed = self
            .registry
            .borrow()
            .entries
            .iter()
            .any(|entry| &entry.key == key && entry.can_open);
        if !allowed {
            return;
        }
        if self.dispatch_internal(key, InternalAction::Open) {
            return;
        }
        if let Some(actions) = &self.actions {
            actions.signal_to(
                Some(&key.sender),
                PATH,
                INTERFACE,
                "Open",
                &(&key.id, activation_token),
            );
        }
    }

    fn handle_call(
        &self,
        call: &Message,
        is_shown: impl FnOnce() -> bool,
    ) -> Result<Return, Refusal> {
        let (reply, change) = dispatch(&mut self.registry.borrow_mut(), call, is_shown)?;
        self.notifier.notify(change, PROGRESS_COALESCE);
        Ok(reply.into_return())
    }

    fn sender_left(&self, sender: &str) {
        if self.registry.borrow_mut().remove_sender(sender) {
            self.notifier
                .notify(ChangeKind::Immediate, PROGRESS_COALESCE);
        }
    }
}

fn dock_applet_placed_in(dock: &groups::Dock) -> bool {
    meridian_applets::dock_applets(dock)
        .iter()
        .any(|instance| meridian_applets::kind(instance) == APPLET_ID)
}

#[derive(Debug, PartialEq, Eq)]
enum Reply {
    Shown(bool),
    Empty,
}

impl Reply {
    fn into_return(self) -> Return {
        match self {
            Self::Shown(shown) => Return::with((shown,)),
            Self::Empty => Return::empty(),
        }
    }
}

fn dispatch(
    registry: &mut Registry,
    call: &Message,
    is_shown: impl FnOnce() -> bool,
) -> Result<(Reply, ChangeKind), Refusal> {
    let header = call.header();
    if let Some(interface) = header.interface()
        && interface.as_str() != INTERFACE
    {
        return Err((
            bus::error::UNKNOWN_INTERFACE,
            format!("unknown interface {interface}"),
        ));
    }
    let sender = header
        .sender()
        .map(zbus::names::UniqueName::as_str)
        .ok_or_else(|| (bus::error::ACCESS_DENIED, "missing sender".to_owned()))?;
    match header.member().map(zbus::names::MemberName::as_str) {
        Some("Report") => {
            let (id, info) = bus::args::<(String, Properties)>(call)?;
            if bus::get::<String>(&info, "app-id").as_deref() == Some(INTERNAL_MANAGED_APP_ID) {
                return Ok((Reply::Shown(is_shown()), ChangeKind::None));
            }
            let change = registry.report(sender, id, &info)?;
            Ok((Reply::Shown(is_shown()), change))
        }
        Some("Remove") => {
            let (id,) = bus::args::<(String,)>(call)?;
            let change = if registry.remove(sender, &id) {
                ChangeKind::Immediate
            } else {
                ChangeKind::None
            };
            Ok((Reply::Empty, change))
        }
        Some(member) => Err((
            bus::error::UNKNOWN_METHOD,
            format!("unknown method {member}"),
        )),
        None => Err((bus::error::UNKNOWN_METHOD, "missing method".to_owned())),
    }
}

async fn watch_disconnects(weak: Weak<Transfers>, connection: zbus::Connection) {
    let Ok(rule) = MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .sender("org.freedesktop.DBus")
        .path("/org/freedesktop/DBus")
        .interface("org.freedesktop.DBus")
        .member("NameOwnerChanged")
        .arg(2, "")
        .build()
    else {
        return;
    };
    let Ok(mut stream) = MessageStream::for_match_rule(rule, &connection, None).await else {
        tracing::warn!("transfers cannot follow disconnecting clients");
        return;
    };
    while let Some(message) = stream.next().await {
        let Some(transfers) = weak.upgrade() else {
            return;
        };
        let Ok(message) = message else {
            continue;
        };
        if let Some((name, _, new_owner)) = bus::body::<(String, String, String)>(&message)
            && new_owner.is_empty()
        {
            transfers.sender_left(&name);
        }
    }
}

fn sender_change(previous: &[&Transfer], next: &[Transfer]) -> ChangeKind {
    if previous.len() != next.len() {
        return ChangeKind::Immediate;
    }
    let mut kind = ChangeKind::None;
    for (before, after) in previous.iter().zip(next) {
        if before.key != after.key {
            return ChangeKind::Immediate;
        }
        match visible_change(before, after) {
            ChangeKind::Immediate => return ChangeKind::Immediate,
            ChangeKind::Progress => kind = ChangeKind::Progress,
            ChangeKind::None => {}
        }
    }
    kind
}

#[cfg(test)]
mod tests;
