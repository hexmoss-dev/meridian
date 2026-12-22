//! Active file transfers reported over the session bus at
//! `org.hexmoss.meridian.Transfers`, shown by the dock's Transfers applet.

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
}

fn tile_palette(summary: &Summary) -> TilePalette {
    if summary.waiting {
        TilePalette {
            background: paint::WARNING,
            foreground: paint::ON_WARNING,
        }
    } else if summary.failed && summary.active == 0 {
        TilePalette {
            background: paint::ERROR,
            foreground: paint::ON_ERROR,
        }
    } else {
        TilePalette {
            background: TILE_ACCENT,
            foreground: TILE_ON_ACCENT,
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
            Trace::Line(stroke, Paint::Foreground(1.0)),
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
mod tests;
