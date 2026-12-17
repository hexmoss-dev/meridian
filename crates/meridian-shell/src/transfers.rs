//! Active file transfers reported over the session bus at
//! `io.github.meridian_de.Transfers`, shown by the dock's Transfers applet.

use std::{
    cell::{Cell, RefCell},
    f32::consts::FRAC_PI_2,
    path::{Path, PathBuf},
    rc::{Rc, Weak},
    time::{Duration, Instant},
};

use futures_util::StreamExt;
use meridian_config::groups;
use meridian_locale::tr;
use meridian_loop::bus::{self, Properties, Refusal, Return};
use meridian_toolkit::{
    Align, Axis, Font, Insets, Paint, Segment, Trace, View, Widget, WidgetInput, WidgetLayout,
    WidgetLook, button, column, icon, icon_button, label, overlay, paint, path, progress, row,
    scroll, spinner, style::DIM,
};
use zbus::{MatchRule, MessageStream, message::Message};

use crate::{actions::Actions, config};

pub const PATH: &str = "/io/github/meridian_de/Transfers";
pub const INTERFACE: &str = "io.github.meridian_de.Transfers";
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

const CARD_MIN_WIDTH: f32 = 300.0;
const CARD_MAX_WIDTH: f32 = 360.0;
const LIST_MAX_HEIGHT: f32 = 320.0;
const TILE_RATIO: f32 = 52.0 / 64.0;
const RING_TRACK_ALPHA: f32 = 0.28;
const RING_INSET: f32 = 0.16;
const RING_STROKE_RATIO: f32 = 0.08;
const ICON_RATIO: f32 = 0.40;
/// Intrinsic layout size of `meridian_toolkit::spinner()`.
const SPINNER_INTRINSIC: f32 = 16.0;
const PAUSED_BORDER: f32 = 1.0;
const BADGE_MIN: f32 = 16.0;
const BADGE_BORDER: f32 = 1.5;
const BADGE_PADDING: Insets = Insets {
    top: 1.0,
    right: 5.0,
    bottom: 1.0,
    left: 5.0,
};
const TILE_ACCENT: Paint = Paint::styled(|style| Paint::Color(style.accent.button));
const TILE_ON_ACCENT: Paint = Paint::Color([1.0; 4]);

const INTROSPECTION: &str = r#"<node><interface name="io.github.meridian_de.Transfers">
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

fn parse_progress(info: &Properties) -> Result<Option<f32>, Refusal> {
    if !info.contains_key("progress") {
        return Ok(None);
    }
    let value = bus::get::<f64>(info, "progress").ok_or_else(|| {
        (
            bus::error::INVALID_ARGS,
            "progress must be a double".to_owned(),
        )
    })?;
    if !value.is_finite() {
        return Err((
            bus::error::INVALID_ARGS,
            "progress must be finite".to_owned(),
        ));
    }
    Ok((value >= 0.0).then_some((value.clamp(0.0, 1.0)) as f32))
}

fn parse_state(info: &Properties) -> Result<TransferState, Refusal> {
    if !info.contains_key("state") {
        return Ok(TransferState::Running);
    }
    let raw = bus::get::<String>(info, "state").ok_or_else(|| {
        (
            bus::error::INVALID_ARGS,
            "state must be a string".to_owned(),
        )
    })?;
    TransferState::from_wire(&raw)
        .ok_or_else(|| (bus::error::INVALID_ARGS, format!("unknown state {raw}")))
}

fn decode_target_path(raw: &str) -> Option<PathBuf> {
    if raw.is_empty() || raw.len() > MAX_TARGET_BYTES {
        return None;
    }
    if let Some(path) = meridian_desktop::exec::path_of_uri(raw) {
        return path.is_absolute().then_some(path);
    }
    (raw.starts_with('/') && !raw.as_bytes().contains(&0)).then(|| PathBuf::from(raw))
}

fn parse_targets(info: &Properties) -> Result<Vec<PathBuf>, Refusal> {
    if !info.contains_key("targets") {
        return Ok(Vec::new());
    }
    let raw_targets = bus::get::<Vec<String>>(info, "targets").ok_or_else(|| {
        (
            bus::error::INVALID_ARGS,
            "targets must be an array of strings".to_owned(),
        )
    })?;
    let mut targets = Vec::new();
    for raw in raw_targets {
        if targets.len() >= MAX_TARGETS_PER_JOB {
            break;
        }
        if let Some(path) = decode_target_path(&raw)
            && !targets.contains(&path)
        {
            targets.push(path);
        }
    }
    Ok(targets)
}

fn parse_transfer(sender: &str, id: String, info: &Properties) -> Result<Transfer, Refusal> {
    if sender.is_empty() || id.is_empty() || id.len() > MAX_ID_BYTES {
        return Err((
            bus::error::INVALID_ARGS,
            format!("transfer id must be 1..={MAX_ID_BYTES} bytes"),
        ));
    }
    let title = bus::get::<String>(info, "title")
        .map(|text| truncate_utf8(&text, MAX_TEXT_BYTES))
        .filter(|text| !text.trim().is_empty())
        .ok_or_else(|| (bus::error::INVALID_ARGS, "title is required".to_owned()))?;
    let detail = bus::get::<String>(info, "detail")
        .map(|text| truncate_utf8(&text, MAX_TEXT_BYTES))
        .unwrap_or_default();
    let progress = parse_progress(info)?;
    let state = parse_state(info)?;
    let pausable = bus::get::<bool>(info, "pausable").unwrap_or(false);
    let cancellable = bus::get::<bool>(info, "cancellable").unwrap_or(true);
    let can_open = bus::get::<bool>(info, "can-open").unwrap_or(false);
    let app_id = bus::get::<String>(info, "app-id")
        .map(|text| truncate_utf8(&text, MAX_APP_ID_BYTES))
        .filter(|text| !text.trim().is_empty());
    let targets = parse_targets(info)?;
    Ok(Transfer {
        key: TransferKey {
            sender: sender.to_owned(),
            id,
        },
        title,
        detail,
        progress,
        state,
        pausable,
        cancellable,
        can_open,
        app_id,
        targets,
    })
}

fn truncate_utf8(text: &str, limit: usize) -> String {
    if text.len() <= limit {
        return text.to_owned();
    }
    let mut end = limit;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_owned()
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
    _dock_config: config::Following,
    actions: Actions,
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
            _dock_config: dock_config,
            actions: application.clone(),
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
        if self.registry.borrow().can_pause(key) {
            self.actions
                .signal_to(Some(&key.sender), PATH, INTERFACE, "Pause", &(&key.id,));
        }
    }

    pub fn resume(&self, key: &TransferKey) {
        if self.registry.borrow().can_resume(key) {
            self.actions
                .signal_to(Some(&key.sender), PATH, INTERFACE, "Resume", &(&key.id,));
        }
    }

    pub fn cancel(&self, key: &TransferKey) {
        if self.registry.borrow().can_cancel(key) {
            self.actions
                .signal_to(Some(&key.sender), PATH, INTERFACE, "Cancel", &(&key.id,));
        }
    }

    pub fn open(&self, key: &TransferKey, activation_token: &str) {
        let allowed = self
            .registry
            .borrow()
            .entries
            .iter()
            .any(|entry| &entry.key == key && entry.can_open);
        if allowed {
            self.actions.signal_to(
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
        .and_then(|rule| rule.path("/org/freedesktop/DBus"))
        .and_then(|rule| rule.interface("org.freedesktop.DBus"))
        .and_then(|rule| rule.member("NameOwnerChanged"))
        .and_then(|rule| rule.arg(2, ""))
        .map(zbus::match_rule::Builder::build)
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

pub fn tooltip(summary: &Summary) -> String {
    let base = match summary.active {
        0 | 1 => tr!("transfers"),
        count => tr!("count-transfer", count = count),
    };
    let pct = summary
        .progress
        .map(|fraction| (fraction.clamp(0.0, 1.0) * 100.0).round() as u32);
    match (summary.paused, pct) {
        (true, Some(pct)) => format!("{base} · {} · {pct}%", tr!("paused")),
        (true, None) => format!("{base} · {}", tr!("paused")),
        (false, Some(pct)) => format!("{base} · {pct}%"),
        (false, None) => base,
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct TilePalette {
    background: Paint,
    foreground: Paint,
    progress_alpha: f32,
    border: Option<(f32, Paint)>,
}

fn tile_palette(summary: &Summary) -> TilePalette {
    if summary.waiting {
        TilePalette {
            background: paint::WARNING,
            foreground: paint::ON_WARNING,
            progress_alpha: 1.0,
            border: None,
        }
    } else if summary.failed && summary.active == 0 {
        TilePalette {
            background: paint::ERROR,
            foreground: paint::ON_ERROR,
            progress_alpha: 1.0,
            border: None,
        }
    } else if summary.paused {
        TilePalette {
            background: paint::CARD,
            foreground: paint::ON_CARD,
            progress_alpha: DIM,
            border: Some((PAUSED_BORDER, paint::CARD_RIM)),
        }
    } else {
        TilePalette {
            background: TILE_ACCENT,
            foreground: TILE_ON_ACCENT,
            progress_alpha: 1.0,
            border: None,
        }
    }
}

fn tile_size(size: f32) -> f32 {
    (size * TILE_RATIO).round()
}

fn count_badge<M: 'static>(count: usize) -> View<M> {
    overlay![
        label(count.to_string())
            .font(Font::SMALL.bold().tabular())
            .margin(BADGE_PADDING)
            .align(Align::Center, Align::Center)
    ]
    .min_size(BADGE_MIN, BADGE_MIN)
    .radius(meridian_toolkit::style::control_radius(BADGE_MIN))
    .background(TILE_ACCENT)
    .foreground(TILE_ON_ACCENT)
    .border(BADGE_BORDER, paint::CARD)
    .align(Align::End, Align::End)
    .into()
}

fn tile_spinner_scale(icon_size: f32) -> f32 {
    (icon_size / SPINNER_INTRINSIC).min(1.0)
}

fn tile_center<M: 'static>(summary: &Summary, icon_size: f32) -> View<M> {
    if summary.paused {
        icon("media-playback-pause-symbolic", icon_size)
            .align(Align::Center, Align::Center)
            .into()
    } else if summary.progress.is_none() && summary.active > 0 {
        let spin = spinner()
            .min_size(icon_size, icon_size)
            .align(Align::Center, Align::Center);
        let scale = tile_spinner_scale(icon_size);
        if scale < 1.0 { spin.scale(scale) } else { spin }
    } else {
        icon("file-transfer-symbolic", icon_size)
            .align(Align::Center, Align::Center)
            .into()
    }
}

pub fn tile<M: 'static>(summary: &Summary, size: f32) -> View<M> {
    let palette = tile_palette(summary);
    let inner = tile_size(size);
    let stroke = (inner * RING_STROKE_RATIO).clamp(2.0, 5.0);
    let icon_size = (inner * ICON_RATIO).round();
    let track = path(
        arc_segments(1.0),
        Trace::Line(stroke, Paint::Foreground(RING_TRACK_ALPHA)),
    )
    .min_size(inner, inner);
    let mut tile_layers: Vec<View<M>> = vec![track.into()];
    if let Some(fraction) = summary.progress
        && fraction > 0.005
    {
        let arc = path(
            arc_segments(fraction),
            Trace::Line(stroke, Paint::Foreground(palette.progress_alpha)),
        )
        .min_size(inner, inner);
        tile_layers.push(arc.into());
    }
    tile_layers.push(tile_center(summary, icon_size));
    let body = overlay(tile_layers)
        .min_size(inner, inner)
        .radius(meridian_toolkit::style::control_radius(inner))
        .background(palette.background)
        .foreground(palette.foreground)
        .when_some(palette.border, |view, (width, rim)| view.border(width, rim))
        .align(Align::Center, Align::Center);
    let mut layers: Vec<View<M>> = vec![body.into()];
    if summary.active > 1 {
        layers.push(count_badge(summary.active));
    }
    overlay(layers).min_size(size, size).into()
}

pub fn card<M: Clone + 'static>(
    entries: &[Transfer],
    on_pause: impl Fn(TransferKey) -> M + 'static,
    on_resume: impl Fn(TransferKey) -> M + 'static,
    on_cancel: impl Fn(TransferKey) -> M + 'static,
    on_open: impl Fn(TransferKey) -> M + 'static,
) -> View<M> {
    let openable = entries.iter().find(|entry| entry.can_open);
    let mut header_parts: Vec<View<M>> = vec![
        label(tr!("transfers"))
            .font(Font::HEADING)
            .align(Align::Start, Align::Center)
            .expand_width()
            .into(),
    ];
    if let Some(first) = openable {
        header_parts.push(
            button(tr!("open"))
                .flat()
                .small()
                .on_press(on_open(first.key.clone()))
                .into(),
        );
    }
    let rows: Vec<View<M>> = entries
        .iter()
        .map(|entry| transfer_row(entry, &on_pause, &on_resume, &on_cancel, &on_open))
        .collect();
    let list = scroll(Axis::Down, column(rows).spacing(8.0)).max_content_size(LIST_MAX_HEIGHT);
    column![row(header_parts).spacing(8.0), list]
        .spacing(10.0)
        .min_size(CARD_MIN_WIDTH, 0.0)
        .max_width(CARD_MAX_WIDTH)
        .into()
}

fn transfer_row<M: Clone + 'static>(
    entry: &Transfer,
    on_pause: &impl Fn(TransferKey) -> M,
    on_resume: &impl Fn(TransferKey) -> M,
    on_cancel: &impl Fn(TransferKey) -> M,
    on_open: &impl Fn(TransferKey) -> M,
) -> View<M> {
    let mut heading: Vec<View<M>> = vec![
        label(&entry.title)
            .font(Font::HEADING)
            .ellipsize()
            .align(Align::Start, Align::Center)
            .expand_width()
            .into(),
    ];
    heading.extend(row_actions(entry, on_pause, on_resume, on_cancel));
    let mut lines: Vec<View<M>> = vec![row(heading).spacing(8.0).into(), transfer_meter(entry)];
    if !entry.detail.is_empty() {
        lines.push(
            label(&entry.detail)
                .font(Font::SMALL)
                .opacity(DIM)
                .ellipsize()
                .align(Align::Start, Align::Center)
                .expand_width()
                .into(),
        );
    }
    let row_view = overlay![column(lines).spacing(6.0).margin(Insets::all(6.0))]
        .radius(10.0)
        .key(("transfer", entry.key.sender.clone(), entry.key.id.clone()));
    if entry.can_open {
        row_view
            .hover_background(paint::LIST_ROW_HOVER)
            .on_press(on_open(entry.key.clone()))
            .into()
    } else {
        row_view.into()
    }
}

fn row_actions<M: Clone + 'static>(
    entry: &Transfer,
    on_pause: &impl Fn(TransferKey) -> M,
    on_resume: &impl Fn(TransferKey) -> M,
    on_cancel: &impl Fn(TransferKey) -> M,
) -> Vec<View<M>> {
    let mut buttons = Vec::new();
    if entry.pausable && entry.state == TransferState::Running {
        buttons.push(
            icon_button("media-playback-pause-symbolic", tr!("pause"))
                .flat()
                .small()
                .on_press(on_pause(entry.key.clone()))
                .into(),
        );
    } else if entry.pausable && entry.state == TransferState::Paused {
        buttons.push(
            icon_button("media-playback-start-symbolic", tr!("resume"))
                .flat()
                .small()
                .on_press(on_resume(entry.key.clone()))
                .into(),
        );
    }
    if entry.cancellable && entry.state.is_active() {
        buttons.push(
            icon_button("process-stop-symbolic", tr!("cancel"))
                .flat()
                .small()
                .on_press(on_cancel(entry.key.clone()))
                .into(),
        );
    }
    buttons
}

fn transfer_meter<M: 'static>(entry: &Transfer) -> View<M> {
    match entry.state {
        TransferState::Running => match entry.progress {
            Some(fraction) => progress(paint::ACCENT, fraction),
            None => spinner().align(Align::Start, Align::Center),
        },
        TransferState::Waiting => match entry.progress {
            Some(fraction) => progress(paint::WARNING_TEXT, fraction),
            None => spinner().align(Align::Start, Align::Center),
        },
        TransferState::Paused => match entry.progress {
            Some(fraction) => progress(Paint::Foreground(DIM), fraction),
            None => icon("media-playback-pause-symbolic", 16.0)
                .opacity(DIM)
                .align(Align::Start, Align::Center)
                .into(),
        },
        TransferState::Done => progress(paint::ACCENT, 1.0),
        TransferState::Cancelled => icon("action-unavailable-symbolic", 16.0)
            .opacity(DIM)
            .align(Align::Start, Align::Center)
            .into(),
        TransferState::Failed => icon("dialog-error-symbolic", 16.0)
            .foreground(paint::ERROR_TEXT)
            .align(Align::Start, Align::Center)
            .into(),
    }
}

/// Normalized cubic-Bezier circular arc starting at 12 o'clock clockwise.
fn arc_segments(fraction: f32) -> Vec<Segment> {
    let fraction = fraction.clamp(0.0, 1.0);
    if fraction <= 0.0 {
        return Vec::new();
    }
    let radius = 0.5 - RING_INSET;
    let center = 0.5;
    let total = fraction * std::f32::consts::TAU;
    let pieces = ((total / FRAC_PI_2).ceil() as usize).clamp(1, 4);
    let step = total / pieces as f32;
    let handle = (4.0 / 3.0) * (step / 4.0).tan();
    let point = |angle: f32| (center + radius * angle.cos(), center + radius * angle.sin());
    let start_angle = -FRAC_PI_2;
    let (sx, sy) = point(start_angle);
    let mut segments = Vec::with_capacity(pieces + 2);
    segments.push(Segment::Move(sx, sy));
    for idx in 0..pieces {
        let a0 = start_angle + idx as f32 * step;
        let a1 = a0 + step;
        let (x0, y0) = point(a0);
        let (x1, y1) = point(a1);
        let c1x = x0 - radius * handle * a0.sin();
        let c1y = y0 + radius * handle * a0.cos();
        let c2x = x1 + radius * handle * a1.sin();
        let c2y = y1 - radius * handle * a1.cos();
        segments.push(Segment::Cubic(c1x, c1y, c2x, c2y, x1, y1));
    }
    if fraction >= 1.0 {
        segments.push(Segment::Close);
    }
    segments
}

#[cfg(test)]
mod tests {
    use meridian_toolkit::{
        Align, Context, Placed, View, WidgetLayout,
        surface::{Component, Surface, WindowOptions, window},
        testing::Driver,
    };
    use zbus::zvariant::Value;

    use super::*;

    fn props(pairs: &[(&str, Value<'_>)]) -> Properties {
        pairs
            .iter()
            .map(|(key, value)| ((*key).to_owned(), bus::owned(value.clone())))
            .collect()
    }

    #[test]
    fn report_enforces_caller_isolation_and_updates_in_place() {
        let mut reg = Registry::default();
        let a = props(&[
            ("title", Value::from("Copying A")),
            ("progress", Value::from(0.25)),
        ]);
        let b = props(&[
            ("title", Value::from("Copying B")),
            ("progress", Value::from(0.75)),
        ]);
        reg.report(":1.10", "1".into(), &a).unwrap();
        reg.report(":1.20", "1".into(), &b).unwrap();
        assert_eq!(reg.entries.len(), 2);

        assert!(reg.remove(":1.20", "1"));
        assert!(!reg.remove(":1.20", "1"));
        assert_eq!(reg.entries.len(), 1);
        assert_eq!(reg.entries[0].key.sender, ":1.10");

        let updated = props(&[
            ("title", Value::from("Copying A")),
            ("detail", Value::from("50 MB of 100 MB")),
            ("progress", Value::from(0.5)),
        ]);
        reg.report(":1.10", "1".into(), &updated).unwrap();
        assert_eq!(reg.entries.len(), 1);
        assert_eq!(reg.entries[0].progress, Some(0.5));
        assert_eq!(reg.entries[0].detail, "50 MB of 100 MB");
    }

    #[test]
    fn report_rejects_invalid_args_non_finite_progress_and_limits() {
        let mut reg = Registry::default();
        let valid = props(&[("title", Value::from("Copy"))]);
        assert_eq!(
            reg.report(":1.1", String::new(), &valid).unwrap_err().0,
            bus::error::INVALID_ARGS
        );
        assert_eq!(
            reg.report(":1.1", "x".repeat(MAX_ID_BYTES + 1), &valid)
                .unwrap_err()
                .0,
            bus::error::INVALID_ARGS
        );
        assert_eq!(
            reg.report(":1.1", "1".into(), &Properties::new())
                .unwrap_err()
                .0,
            bus::error::INVALID_ARGS
        );
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let p = props(&[
                ("title", Value::from("Copy")),
                ("progress", Value::from(bad)),
            ]);
            assert_eq!(
                reg.report(":1.1", "1".into(), &p).unwrap_err().0,
                bus::error::INVALID_ARGS
            );
        }
        let bad_state = props(&[
            ("title", Value::from("Copy")),
            ("state", Value::from("unknown")),
        ]);
        assert_eq!(
            reg.report(":1.1", "1".into(), &bad_state).unwrap_err().0,
            bus::error::INVALID_ARGS
        );

        let negative = props(&[
            ("title", Value::from("Preparing")),
            ("progress", Value::from(-1.0)),
        ]);
        reg.report(":1.1", "indet".into(), &negative).unwrap();
        assert_eq!(reg.entries[0].progress, None);

        let over = props(&[
            ("title", Value::from("Clamp")),
            ("progress", Value::from(2.5)),
        ]);
        reg.report(":1.1", "over".into(), &over).unwrap();
        assert_eq!(reg.entries[1].progress, Some(1.0));

        for idx in 2..MAX_JOBS_PER_SENDER {
            reg.report(":1.1", format!("j{idx}"), &valid).unwrap();
        }
        assert_eq!(
            reg.report(":1.1", "too-many".into(), &valid).unwrap_err().0,
            bus::error::LIMITS_EXCEEDED
        );
    }

    #[test]
    fn remove_sender_clears_only_disconnected_client_and_updates_summary() {
        let mut reg = Registry::default();
        let a = props(&[
            ("title", Value::from("A")),
            ("progress", Value::from(0.2)),
            ("state", Value::from("running")),
        ]);
        let b = props(&[
            ("title", Value::from("B")),
            ("progress", Value::from(0.8)),
            ("state", Value::from("waiting")),
        ]);
        reg.report(":1.1", "a".into(), &a).unwrap();
        reg.report(":1.2", "b".into(), &b).unwrap();
        let summary = reg.summary();
        assert_eq!(summary.active, 2);
        assert!(summary.waiting);
        assert!((summary.progress.unwrap() - 0.5).abs() < 1e-4);

        assert!(reg.remove_sender(":1.2"));
        assert!(!reg.remove_sender(":1.2"));
        let summary = reg.summary();
        assert_eq!(summary.active, 1);
        assert!(!summary.waiting);
        assert!((summary.progress.unwrap() - 0.2).abs() < 1e-4);
    }

    #[test]
    fn dispatch_returns_shown_flag_and_rejects_unknown_members() {
        let mut reg = Registry::default();
        let report = Message::method_call(PATH, "Report")
            .unwrap()
            .interface(INTERFACE)
            .unwrap()
            .sender(":1.42")
            .unwrap()
            .build(&("job-1", props(&[("title", Value::from("Copy"))])))
            .unwrap();
        let (reply, change) = dispatch(&mut reg, &report, || true).unwrap();
        assert_eq!(change, ChangeKind::Immediate);
        assert_eq!(reply, Reply::Shown(true));

        let (reply, change) = dispatch(&mut reg, &report, || false).unwrap();
        assert_eq!(change, ChangeKind::None);
        assert_eq!(reply, Reply::Shown(false));

        let remove = Message::method_call(PATH, "Remove")
            .unwrap()
            .interface(INTERFACE)
            .unwrap()
            .sender(":1.42")
            .unwrap()
            .build(&("job-1",))
            .unwrap();
        assert_eq!(
            dispatch(&mut reg, &remove, || true).unwrap(),
            (Reply::Empty, ChangeKind::Immediate)
        );
        assert_eq!(
            dispatch(&mut reg, &remove, || true).unwrap(),
            (Reply::Empty, ChangeKind::None)
        );

        let unknown = Message::method_call(PATH, "Pause")
            .unwrap()
            .interface(INTERFACE)
            .unwrap()
            .sender(":1.42")
            .unwrap()
            .build(&())
            .unwrap();
        assert_eq!(
            dispatch(&mut reg, &unknown, || true).unwrap_err().0,
            bus::error::UNKNOWN_METHOD
        );
    }

    #[test]
    fn truncate_utf8_preserves_multibyte_boundaries() {
        let text = "ф".repeat(400);
        let cut = truncate_utf8(&text, MAX_TEXT_BYTES);
        assert!(cut.len() <= MAX_TEXT_BYTES);
        assert!(cut.len() >= MAX_TEXT_BYTES - 2);
    }

    #[test]
    fn card_caps_width_with_long_titles_and_details() {
        #[derive(Clone)]
        enum Msg {
            Placed(Placed),
            Act,
        }
        struct Probe {
            entries: Vec<Transfer>,
            placed: Option<Placed>,
        }
        impl Component for Probe {
            type Message = Msg;
            fn update(&mut self, msg: Msg) {
                if let Msg::Placed(placed) = msg {
                    self.placed = Some(placed);
                }
            }
            fn view(&self, _: &Context) -> Vec<Surface<Msg>> {
                let view: View<Msg> = crate::program::applet_card(card(
                    &self.entries,
                    |_| Msg::Act,
                    |_| Msg::Act,
                    |_| Msg::Act,
                    |_| Msg::Act,
                ))
                .align(Align::Start, Align::Start)
                .on_placed(Msg::Placed);
                vec![window("transfers-probe", WindowOptions::default(), view)]
            }
        }
        let long = "a".repeat(250);
        let entries = vec![Transfer {
            key: TransferKey {
                sender: ":1.1".into(),
                id: "1".into(),
            },
            title: format!("Copying “{long}.tar.zst” to “{long}”"),
            detail: format!("120 MB of 400 MB, 5 seconds left ({long})"),
            progress: Some(0.3),
            state: TransferState::Running,
            pausable: true,
            cancellable: true,
            can_open: true,
            app_id: Some("org.example.Files".into()),
            targets: Vec::new(),
        }];
        let driver = Driver::with_size(1200.0, 800.0, |_| Probe {
            entries,
            placed: None,
        });
        let width = driver
            .with(|probe| probe.placed)
            .expect("card laid out")
            .width;
        assert!(
            width <= CARD_MAX_WIDTH + 30.0,
            "transfers card must stay capped, got {width}px"
        );
    }

    #[test]
    fn report_deduplicates_identical_and_sub_percent_progress_updates() {
        let mut reg = Registry::default();
        let initial = props(&[
            ("title", Value::from("Copying Archive")),
            ("detail", Value::from("50 MB of 100 MB")),
            ("progress", Value::from(0.500)),
        ]);
        assert_eq!(
            reg.report(":1.1", "job".into(), &initial).unwrap(),
            ChangeKind::Immediate
        );

        // Identical repeat produces no change.
        assert_eq!(
            reg.report(":1.1", "job".into(), &initial).unwrap(),
            ChangeKind::None
        );

        // Sub-percent progress jitter within the same rounded percent skips redraw.
        let jitter = props(&[
            ("title", Value::from("Copying Archive")),
            ("detail", Value::from("50 MB of 100 MB")),
            ("progress", Value::from(0.504)),
        ]);
        assert_eq!(
            reg.report(":1.1", "job".into(), &jitter).unwrap(),
            ChangeKind::None
        );

        // Crossing into the next percent triggers a coalescable progress update.
        let next_percent = props(&[
            ("title", Value::from("Copying Archive")),
            ("detail", Value::from("50 MB of 100 MB")),
            ("progress", Value::from(0.506)),
        ]);
        assert_eq!(
            reg.report(":1.1", "job".into(), &next_percent).unwrap(),
            ChangeKind::Progress
        );

        // State change notifies immediately.
        let done = props(&[
            ("title", Value::from("Copying Archive")),
            ("detail", Value::from("50 MB of 100 MB")),
            ("progress", Value::from(1.0)),
            ("state", Value::from("done")),
        ]);
        assert_eq!(
            reg.report(":1.1", "job".into(), &done).unwrap(),
            ChangeKind::Immediate
        );
    }

    #[test]
    fn rapid_progress_bursts_coalesce_and_immediate_flushes_pending_timer() {
        let mut running = meridian_loop::Loop::new().expect("event loop");
        let notifier = Rc::new(Notifier::default());
        let calls = Rc::new(Cell::new(0_u32));
        let calls_cb = Rc::clone(&calls);
        let _id = notifier.follow(move || calls_cb.set(calls_cb.get() + 1));

        let coalesce = Duration::from_millis(25);
        // Burst of 10 rapid progress updates emits once immediately and once after coalesce.
        for _ in 0..10 {
            notifier.notify(ChangeKind::Progress, coalesce);
        }
        assert_eq!(calls.get(), 1);
        assert!(notifier.pending.borrow().is_some());

        let notifier_check = Rc::clone(&notifier);
        let calls_check = Rc::clone(&calls);
        let _finish = meridian_loop::after(Duration::from_millis(90), move || {
            assert_eq!(calls_check.get(), 2);
            assert!(notifier_check.pending.borrow().is_none());

            // Arm a new coalesced progress update, then immediately flush with a state change.
            notifier_check.notify(ChangeKind::Progress, coalesce);
            assert_eq!(calls_check.get(), 3);
            notifier_check.notify(ChangeKind::Progress, coalesce);
            assert_eq!(calls_check.get(), 3);
            assert!(notifier_check.pending.borrow().is_some());

            notifier_check.notify(ChangeKind::Immediate, coalesce);
            assert_eq!(calls_check.get(), 4);
            assert!(notifier_check.pending.borrow().is_none());
            meridian_loop::quit();
        });

        running.run().expect("run loop");
        assert_eq!(calls.get(), 4);
    }

    #[test]
    fn dock_applet_placed_tracks_dock_configuration() {
        let mut dock = groups::Dock::default();
        assert!(dock_applet_placed_in(&dock));
        dock.applets = vec![("center".to_owned(), "apps".to_owned())];
        assert!(!dock_applet_placed_in(&dock));
        dock.applets
            .push(("center".to_owned(), APPLET_ID.to_owned()));
        assert!(dock_applet_placed_in(&dock));
    }

    #[test]
    fn report_accepts_paused_state_and_tracks_active_summary() {
        let mut reg = Registry::default();
        let paused = props(&[
            ("title", Value::from("Copying archive")),
            ("progress", Value::from(0.45)),
            ("state", Value::from("paused")),
            ("pausable", Value::from(true)),
        ]);
        assert_eq!(
            reg.report(":1.1", "1".into(), &paused).unwrap(),
            ChangeKind::Immediate
        );
        assert_eq!(reg.entries[0].state, TransferState::Paused);
        assert!(reg.entries[0].pausable);
        assert!(reg.entries[0].state.is_active());
        let summary = reg.summary();
        assert_eq!(summary.active, 1);
        assert!(summary.paused);
        assert!(INTROSPECTION.contains(r#"<signal name="Pause">"#));
        assert!(INTROSPECTION.contains(r#"<signal name="Resume">"#));

        // Adding a running transfer clears the all-paused summary flag.
        let running = props(&[
            ("title", Value::from("Extracting")),
            ("progress", Value::from(0.55)),
            ("state", Value::from("running")),
        ]);
        reg.report(":1.1", "2".into(), &running).unwrap();
        let mixed = reg.summary();
        assert_eq!(mixed.active, 2);
        assert!(!mixed.paused);

        // Once the second transfer finishes, the remaining active one is paused again.
        let done = props(&[
            ("title", Value::from("Extracting")),
            ("progress", Value::from(1.0)),
            ("state", Value::from("done")),
        ]);
        reg.report(":1.1", "2".into(), &done).unwrap();
        let paused_again = reg.summary();
        assert_eq!(paused_again.active, 1);
        assert!(paused_again.paused);
    }

    #[test]
    fn pausable_change_triggers_immediate_update() {
        let mut reg = Registry::default();
        let initial = props(&[
            ("title", Value::from("Copying archive")),
            ("progress", Value::from(0.45)),
            ("state", Value::from("running")),
        ]);
        assert_eq!(
            reg.report(":1.1", "1".into(), &initial).unwrap(),
            ChangeKind::Immediate
        );
        assert!(!reg.entries[0].pausable);
        let now_pausable = props(&[
            ("title", Value::from("Copying archive")),
            ("progress", Value::from(0.45)),
            ("state", Value::from("running")),
            ("pausable", Value::from(true)),
        ]);
        assert_eq!(
            reg.report(":1.1", "1".into(), &now_pausable).unwrap(),
            ChangeKind::Immediate
        );
        assert!(reg.entries[0].pausable);
    }

    #[test]
    fn pause_resume_and_cancel_gating_respects_state_and_pausable() {
        let mut reg = Registry::default();
        let key = |id: &str| TransferKey {
            sender: ":1.1".into(),
            id: id.into(),
        };
        let report_one = |reg: &mut Registry, id: &str, state: &str, pausable: bool| {
            let p = props(&[
                ("title", Value::from("Job")),
                ("state", Value::from(state)),
                ("pausable", Value::from(pausable)),
            ]);
            reg.report(":1.1", id.into(), &p).unwrap();
        };

        report_one(&mut reg, "run-no", "running", false);
        assert!(!reg.can_pause(&key("run-no")));
        assert!(!reg.can_resume(&key("run-no")));
        assert!(reg.can_cancel(&key("run-no")));

        report_one(&mut reg, "run-yes", "running", true);
        assert!(reg.can_pause(&key("run-yes")));
        assert!(!reg.can_resume(&key("run-yes")));
        assert!(reg.can_cancel(&key("run-yes")));

        report_one(&mut reg, "paused-yes", "paused", true);
        assert!(!reg.can_pause(&key("paused-yes")));
        assert!(reg.can_resume(&key("paused-yes")));
        assert!(reg.can_cancel(&key("paused-yes")));

        report_one(&mut reg, "paused-no", "paused", false);
        assert!(!reg.can_pause(&key("paused-no")));
        assert!(!reg.can_resume(&key("paused-no")));
        assert!(reg.can_cancel(&key("paused-no")));

        report_one(&mut reg, "wait-yes", "waiting", true);
        assert!(!reg.can_pause(&key("wait-yes")));
        assert!(!reg.can_resume(&key("wait-yes")));
        assert!(reg.can_cancel(&key("wait-yes")));

        report_one(&mut reg, "done-yes", "done", true);
        assert!(!reg.can_pause(&key("done-yes")));
        assert!(!reg.can_resume(&key("done-yes")));
        assert!(!reg.can_cancel(&key("done-yes")));
    }

    #[test]
    fn tooltip_includes_paused_state_when_all_active_are_paused() {
        let single_det = Summary {
            total: 1,
            active: 1,
            progress: Some(0.45),
            waiting: false,
            paused: true,
            failed: false,
        };
        assert_eq!(
            tooltip(&single_det),
            format!("{} · {} · 45%", tr!("transfers"), tr!("paused"))
        );

        let single_indet = Summary {
            progress: None,
            ..single_det.clone()
        };
        assert_eq!(
            tooltip(&single_indet),
            format!("{} · {}", tr!("transfers"), tr!("paused"))
        );

        let multi = Summary {
            total: 2,
            active: 2,
            progress: Some(0.45),
            waiting: false,
            paused: true,
            failed: false,
        };
        assert_eq!(
            tooltip(&multi),
            format!(
                "{} · {} · 45%",
                tr!("count-transfer", count = 2),
                tr!("paused")
            )
        );
    }

    fn sample_transfer(id: &str, state: TransferState, progress: Option<f32>) -> Transfer {
        Transfer {
            key: TransferKey {
                sender: ":1.1".into(),
                id: id.into(),
            },
            title: format!("Transfer {id}"),
            detail: String::new(),
            progress,
            state,
            pausable: true,
            cancellable: true,
            can_open: false,
            app_id: None,
            targets: Vec::new(),
        }
    }

    #[test]
    fn card_and_tile_lay_out_paused_and_pausable_entries() {
        #[derive(Clone)]
        enum Msg {
            Placed(Placed),
            Act,
        }
        struct Probe(Vec<Transfer>, Summary, Option<Placed>);
        impl Component for Probe {
            type Message = Msg;
            fn update(&mut self, msg: Msg) {
                if let Msg::Placed(placed) = msg {
                    self.2 = Some(placed);
                }
            }
            fn view(&self, _: &Context) -> Vec<Surface<Msg>> {
                let card_view = crate::program::applet_card(card(
                    &self.0,
                    |_| Msg::Act,
                    |_| Msg::Act,
                    |_| Msg::Act,
                    |_| Msg::Act,
                ));
                let view: View<Msg> = column(vec![tile(&self.1, 48.0), card_view])
                    .spacing(8.0)
                    .align(Align::Start, Align::Start)
                    .on_placed(Msg::Placed)
                    .into();
                vec![window("transfers-paused", WindowOptions::default(), view)]
            }
        }
        let entries = vec![
            sample_transfer("1", TransferState::Running, Some(0.45)),
            sample_transfer("2", TransferState::Paused, None),
        ];
        let summary = Summary {
            total: 2,
            active: 2,
            progress: None,
            waiting: false,
            paused: true,
            failed: false,
        };
        let driver = Driver::with_size(800.0, 600.0, |_| Probe(entries, summary, None));
        let placed = driver.with(|probe| probe.2).expect("paused card laid out");
        assert!(placed.width >= CARD_MIN_WIDTH && placed.height > 0.0);
    }

    fn resolve_paint(paint: Paint, style: &meridian_toolkit::style::Style) -> [f32; 4] {
        match paint {
            Paint::Color(color) => color,
            Paint::Styled { of, opacity } => {
                meridian_toolkit::style::alpha(resolve_paint(of(style), style), opacity)
            }
            Paint::Foreground(_) => panic!("unexpected relative foreground paint"),
            _ => panic!("unsupported paint variant"),
        }
    }

    fn composite_over(fg: [f32; 4], bg: [f32; 4]) -> [f32; 4] {
        let a = fg[3];
        [
            fg[0] * a + bg[0] * (1.0 - a),
            fg[1] * a + bg[1] * (1.0 - a),
            fg[2] * a + bg[2] * (1.0 - a),
            1.0,
        ]
    }

    fn sample_summary(
        active: usize,
        progress: Option<f32>,
        waiting: bool,
        paused: bool,
        failed: bool,
    ) -> Summary {
        Summary {
            total: active.max(1),
            active,
            progress,
            waiting,
            paused,
            failed,
        }
    }

    #[test]
    fn tile_palette_selects_state_paints() {
        let active = sample_summary(1, Some(0.5), false, false, false);
        let waiting = sample_summary(1, Some(0.5), true, false, false);
        let paused = sample_summary(1, Some(0.5), false, true, false);
        let failed = sample_summary(0, Some(0.5), false, false, true);
        let failed_with_active = sample_summary(1, Some(0.5), false, false, true);

        assert_eq!(
            tile_palette(&active),
            TilePalette {
                background: TILE_ACCENT,
                foreground: TILE_ON_ACCENT,
                progress_alpha: 1.0,
                border: None,
            }
        );
        assert_eq!(tile_palette(&failed_with_active), tile_palette(&active));
        assert_eq!(
            tile_palette(&waiting),
            TilePalette {
                background: paint::WARNING,
                foreground: paint::ON_WARNING,
                progress_alpha: 1.0,
                border: None,
            }
        );
        assert_eq!(
            tile_palette(&failed),
            TilePalette {
                background: paint::ERROR,
                foreground: paint::ON_ERROR,
                progress_alpha: 1.0,
                border: None,
            }
        );
        assert_eq!(
            tile_palette(&paused),
            TilePalette {
                background: paint::CARD,
                foreground: paint::ON_CARD,
                progress_alpha: DIM,
                border: Some((PAUSED_BORDER, paint::CARD_RIM)),
            }
        );
    }

    #[test]
    fn tile_palette_meets_wcag_contrast_in_light_and_dark() {
        use meridian_toolkit::style::{Choices, Scheme, Style, alpha, contrast_ratio};

        let states = [
            ("active", sample_summary(1, Some(0.5), false, false, false)),
            ("waiting", sample_summary(1, Some(0.5), true, false, false)),
            ("paused", sample_summary(1, Some(0.5), false, true, false)),
            ("failed", sample_summary(0, Some(0.5), false, false, true)),
        ];
        for scheme in [Scheme::Light, Scheme::Dark] {
            for preset in meridian_accent::NAMED {
                let style = Style::new(Choices {
                    scheme,
                    accent: preset.color,
                    ..Choices::default()
                });
                for (name, summary) in &states {
                    let palette = tile_palette(summary);
                    let bg = resolve_paint(palette.background, &style);
                    let fg = resolve_paint(palette.foreground, &style);
                    let ratio = contrast_ratio(bg, composite_over(fg, bg));
                    assert!(
                        ratio >= 4.5,
                        "{name} contrast {ratio:.2} < 4.5 in {scheme:?} ({})",
                        preset.name
                    );
                    let arc_ratio =
                        contrast_ratio(bg, composite_over(alpha(fg, palette.progress_alpha), bg));
                    assert!(
                        arc_ratio >= 4.5,
                        "{name} arc contrast {arc_ratio:.2} < 4.5 in {scheme:?} ({})",
                        preset.name
                    );
                }
            }
        }
    }

    #[derive(Clone)]
    enum TileProbeMsg {
        Placed(Placed),
    }

    struct TileProbe<F>(F, Option<Placed>);

    impl<F: Fn() -> View<TileProbeMsg>> Component for TileProbe<F> {
        type Message = TileProbeMsg;
        fn update(&mut self, TileProbeMsg::Placed(placed): TileProbeMsg) {
            self.1 = Some(placed);
        }
        fn view(&self, _: &Context) -> Vec<Surface<TileProbeMsg>> {
            let view = (self.0)()
                .align(Align::Start, Align::Start)
                .on_placed(TileProbeMsg::Placed);
            vec![window("transfers-tile", WindowOptions::default(), view)]
        }
    }

    #[test]
    fn tile_geometry_and_spinner_clear_ring_across_dock_sizes() {
        let indeterminate = sample_summary(1, None, false, false, false);
        for size in [32.0_f32, 40.0, 48.0, 64.0, 96.0] {
            let inner = tile_size(size);
            let stroke = (inner * RING_STROKE_RATIO).clamp(2.0, 5.0);
            let icon_size = (inner * ICON_RATIO).round();
            let ring_inner_radius = (0.5 - RING_INSET) * inner - stroke / 2.0;
            assert_eq!(inner, (size * (52.0 / 64.0)).round());
            assert!(meridian_toolkit::style::control_radius(inner) < inner / 2.0 - 0.01);
            assert!(RING_INSET * inner > stroke / 2.0 + 1.0);
            assert!(ring_inner_radius > icon_size * 0.5);

            let summary = indeterminate.clone();
            let driver = Driver::with_size(200.0, 200.0, |_| {
                TileProbe(move || tile_center(&summary, icon_size), None)
            });
            let placed = driver.with(|probe| probe.1).expect("spinner laid out");
            let visual_side = placed.width.max(placed.height) * tile_spinner_scale(icon_size);
            assert!(
                visual_side * 0.5 < ring_inner_radius,
                "scaled spinner ({visual_side}px) must clear inner ring ({:.2}px) at {size}",
                ring_inner_radius * 2.0
            );
            assert!((visual_side - icon_size).abs() < 0.01);
        }
        assert!(meridian_toolkit::style::control_radius(BADGE_MIN) < BADGE_MIN / 2.0 - 0.01);
    }

    #[test]
    fn tile_lays_out_all_states_and_multi_badge() {
        let cases = [
            (
                "active",
                sample_summary(1, Some(0.65), false, false, false),
                None,
            ),
            (
                "indeterminate",
                sample_summary(1, None, false, false, false),
                None,
            ),
            (
                "waiting",
                sample_summary(1, Some(0.4), true, false, false),
                None,
            ),
            (
                "paused",
                sample_summary(1, Some(0.3), false, true, false),
                None,
            ),
            (
                "failed",
                sample_summary(0, Some(0.8), false, false, true),
                None,
            ),
            (
                "multi",
                sample_summary(3, Some(0.5), false, false, false),
                Some("3"),
            ),
        ];
        for (name, summary, expected_badge) in cases {
            let driver = Driver::with_size(200.0, 200.0, |_| {
                TileProbe(move || tile(&summary, 48.0), None)
            });
            let placed = driver
                .with(|probe| probe.1)
                .unwrap_or_else(|| panic!("{name} tile laid out"));
            assert!(placed.width >= 48.0 && placed.height >= 48.0);
            if let Some(badge) = expected_badge {
                assert!(driver.shows(badge), "{name} tile missing badge {badge}");
            }
        }
    }

    #[test]
    fn report_parses_file_uri_and_path_targets_with_bounds_and_rejects_bad_type() {
        let mut reg = Registry::default();
        let bad_type = props(&[
            ("title", Value::from("Copy")),
            ("targets", Value::from("not-an-array")),
        ]);
        assert_eq!(
            reg.report(":1.1", "bad".into(), &bad_type).unwrap_err().0,
            bus::error::INVALID_ARGS
        );

        let mut many: Vec<String> = (0..20)
            .map(|i| format!("file:///run/media/alice/USB/dir{i}"))
            .collect();
        many.insert(0, "file:///run/media/alice/USB/dir0".to_owned());
        many.insert(1, "/run/media/alice/USB/raw%20path".to_owned());
        many.insert(2, "relative/path".to_owned());
        many.insert(3, format!("/{}", "a".repeat(5000)));
        let valid = props(&[
            ("title", Value::from("Copying")),
            ("targets", Value::from(many)),
        ]);
        reg.report(":1.1", "ok".into(), &valid).unwrap();
        let targets = &reg.entries[0].targets;
        assert_eq!(targets.len(), 16);
        assert_eq!(targets[0], PathBuf::from("/run/media/alice/USB/dir0"));
        assert_eq!(targets[1], PathBuf::from("/run/media/alice/USB/raw%20path"));
    }

    #[test]
    fn active_for_mounts_matches_component_boundaries_and_active_states_only() {
        let mut reg = Registry::default();
        let make = |title: &str, state: &str, target: &str| {
            props(&[
                ("title", Value::from(title)),
                ("state", Value::from(state)),
                ("targets", Value::from(vec![target.to_owned()])),
            ])
        };
        reg.report(
            ":1.1",
            "1".into(),
            &make("Copy", "running", "file:///run/media/alice/USB/Photos"),
        )
        .unwrap();
        reg.report(
            ":1.1",
            "2".into(),
            &make("Paused", "paused", "file:///run/media/alice/USB"),
        )
        .unwrap();
        reg.report(
            ":1.1",
            "3".into(),
            &make("Other", "running", "file:///run/media/alice/USB2/Photos"),
        )
        .unwrap();
        reg.report(
            ":1.1",
            "4".into(),
            &make("Done", "done", "file:///run/media/alice/USB/Old"),
        )
        .unwrap();

        let matched = reg.active_for_mounts(&[PathBuf::from("/run/media/alice/USB")]);
        let ids: Vec<&str> = matched.iter().map(|entry| entry.key.id.as_str()).collect();
        assert_eq!(ids, vec!["1", "2"]);
    }

    #[test]
    fn report_preserves_non_utf8_percent_encoded_file_uri_targets() {
        use std::{ffi::OsStr, os::unix::ffi::OsStrExt};

        let mut reg = Registry::default();
        let raw_path = Path::new(OsStr::from_bytes(b"/run/media/alice/USB/\xFFdir"));
        let uri = meridian_desktop::exec::uri_of_path(raw_path);
        let info = props(&[
            ("title", Value::from("Copy")),
            ("targets", Value::from(vec![uri])),
        ]);
        reg.report(":1.1", "raw".into(), &info).unwrap();
        assert_eq!(reg.entries[0].targets, vec![raw_path.to_path_buf()]);
        assert_eq!(
            reg.active_for_mounts(&[PathBuf::from("/run/media/alice/USB")])
                .len(),
            1
        );
    }
}
