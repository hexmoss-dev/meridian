//! The bar of apps at the bottom of a display: Show Apps, the apps pinned
//! to it and the others that have windows open, then the windows
//! minimized, then the applets, the folders, the drives plugged in and the
//! Trash. Clicking an app starts it or brings its windows forward.

mod built_ins;
mod devices;
mod hiding;
mod interaction;
mod items;
mod layout;
mod menus;
mod programs;
mod refresh;
mod shuffle;
mod stack;
mod trash;
pub(crate) mod view;

use std::{
    cell::RefCell,
    collections::HashMap,
    rc::Rc,
    time::{Duration, Instant},
};

use meridian_applets::Placement;
use meridian_config::groups;
use meridian_toolkit::{
    Context, Sender, Timer,
    style::Choices,
    surface::{Component, Output, Running, Surface},
};
use wayland_client::protocol::wl_surface::WlSurface;

#[cfg(test)]
use self::interaction::{
    bounce_leaps_for, bounce_remaining_for, dock_wheel_blocked, windows_to_activate, zoom_remaining,
};
use self::{
    hiding::Visibility,
    items::{Item, Kind},
    layout::{Laid, Piece, Sizing, Span},
    menus::Choice,
    shuffle::{Gap, Landing, Taken},
    stack::Folder,
};
use crate::{
    Shell, apps, config,
    edge::{Edge, Look},
    monitor, now_playing,
    program::{self, Enabled},
    room,
    search_card::SearchCard,
    system_monitor,
    transfers::TransferKey,
    wayland::{Change, ListenerId, Rect},
};

const WINDOW_KEY: &str = "window:";
const MINIMIZED_KEY: &str = "minimized:";
const STACK_KEY: &str = "stack:";
const LAUNCHER_KEY: &str = "launcher:";
const TRASH_KEY: &str = "trash:";
const LINE_KEY: &str = "line:";
const SPACE_KEY: &str = "space:";
const APPLET_KEY: &str = "applet:";
const PROGRAM_KEY: &str = "program:";
const BOUNCE_HEIGHT: f32 = 0.4;
const BOUNCE: Duration = Duration::from_millis(700);
const ROW_ABOVE: f32 = 4.0;
const ROW_BESIDE: f32 = 8.0;
const ROW_BELOW: f32 = 8.0;
const ISLAND_GAP: f32 = 8.0;

pub struct Dock {
    app: Running<Row>,
    listeners: Listeners,
    shell: Rc<Shell>,
}

struct Listeners {
    wayland: ListenerId,
    apps: u64,
    _following: [config::Following; 3],
    _enabled: Rc<Enabled>,
    devices: devices::DeviceWatch,
    _trash: trash::Following,
}

impl Dock {
    /// The dock, on the display the compositor puts panels on, opening the
    /// apps on `search`'s card.
    pub fn install(
        shell: &Rc<Shell>,
        application: &crate::actions::Actions,
        search: &Rc<SearchCard>,
    ) -> Self {
        if !shell.wayland.manages_windows() {
            tracing::warn!(
                "the compositor does not let the dock manage windows, so it only starts apps"
            );
        }
        let app = Running::new(&shell.display, |sender| {
            Row::new(sender, shell, Rc::clone(search))
        });
        let sender = app.sender();
        search.connect_shown(move |shown| sender.send(Message::OverApps(shown)));
        add_actions(application, &app.sender());
        let listeners = follow(shell, &app.sender());
        Self {
            app,
            listeners,
            shell: Rc::clone(shell),
        }
    }
}

impl Drop for Dock {
    fn drop(&mut self) {
        let listeners = &mut self.listeners;
        self.shell.wayland.disconnect(listeners.wayland);
        self.shell.apps.disconnect(listeners.apps);
        listeners.devices.disconnect(&self.shell);
        if let Some(id) = self.app.with(|row| row.transfers_following) {
            self.shell.transfers.unfollow(id);
        }
        if self
            .app
            .with(|row| row.told_reach.is_some_and(|reach| reach > 0))
        {
            meridian_control::tell("dock-reach 0");
        }
    }
}

fn add_actions(application: &crate::actions::Actions, sender: &Sender<Message>) {
    let told = sender.clone();
    application.add("overview", Some("b"), move |open| {
        if let Some(open) = open.and_then(|open| bool::try_from(open).ok()) {
            told.send(Message::Overview(open));
        }
    });
    let told = sender.clone();
    application.add("reveal-dock", None, move |_| {
        told.send(Message::RevealAWhile);
    });
    let told = sender.clone();
    application.add("dismiss-dock", None, move |_| {
        told.send(Message::DismissDock);
    });
    let told = sender.clone();
    application.add("dock-risen", Some("d"), move |rise| {
        if let Some(rise) = rise.and_then(|rise| f64::try_from(rise).ok()) {
            told.send(Message::Risen(rise as f32));
        }
    });
}

fn follow(shell: &Rc<Shell>, sender: &Sender<Message>) -> Listeners {
    let told = sender.clone();
    let wayland = shell.wayland.connect_changed(move |change| match change {
        Change::Windows => told.send(Message::Windows),
        Change::Moved => told.send(Message::Moved),
        Change::Pictures => told.send(Message::Pictures),
        Change::Workspaces | Change::Copied | Change::AppMenu => {}
    });
    let told = sender.clone();
    let apps = shell
        .apps
        .connect_changed(move || told.send(Message::Refresh));
    let told = sender.clone();
    shell
        .display
        .on_outputs(move |outputs| told.send(Message::Outputs(outputs.to_vec())));
    let told = sender.clone();
    let dock = config::follow::<groups::Dock>(move |_| told.send(Message::Settings));
    let told = sender.clone();
    // For the room kept around tiles.
    let windows = config::follow::<groups::Windows>(move |_| told.send(Message::Refresh));
    let told = sender.clone();
    let enabled = Enabled::new(move || told.send(Message::Refresh));
    sender.send(Message::Enabled(Rc::clone(&enabled)));
    let told = sender.clone();
    let kept = RefCell::new(config::get::<groups::Panel>().applet_settings);
    let panel = config::follow::<groups::Panel>(move |panel| {
        if *kept.borrow() != panel.applet_settings {
            kept.replace(panel.applet_settings);
            told.send(Message::AppletSettings);
        }
    });
    let told = sender.clone();
    shell
        .open_card
        .follow(move || told.send(Message::CardMoved));
    Listeners {
        wayland,
        apps,
        _following: [dock, panel, windows],
        _enabled: enabled,
        devices: devices::watch(shell, sender),
        _trash: trash::watch(sender),
    }
}

#[derive(Clone)]
enum Message {
    Windows,
    Moved,
    CardMoved,
    Pictures,
    Refresh,
    Settings,
    AppletSettings,
    Enabled(Rc<Enabled>),
    TrashFull(bool),
    Readings,
    NowPlaying(now_playing::Event),
    Transfers,
    PauseTransfer(TransferKey),
    ResumeTransfer(TransferKey),
    CancelTransfer(TransferKey),
    OpenTransfer(TransferKey),
    Program(String, program::Event),
    AppletSized(String, f32),
    FolderRead(String, Rc<stack::Read>),
    FolderChanged(String),
    Reread(String),
    Outputs(Vec<Output>),
    OnOutput(String),
    Made(WlSurface),
    Sized(f32, f32),
    Shown,
    Covered(bool),
    Behind(f32),
    ShadeSettle,
    /// What came onto the dock since it was last told is to show.
    Arrived,
    Pointer(Option<f32>),
    Zoomed,
    Hovered(String, bool),
    Pressed(String),
    Secondary(String),
    Middle(String),
    Wheel(meridian_toolkit::ScrollDelta),
    WheelEnd,
    MenuClosed,
    Chose(String, Choice),
    Overview(bool),
    RevealAWhile,
    DismissDock,
    Risen(f32),
    OverApps(bool),
    HideNow,
    Closed(String),
    Landed(String),
    WaitedFor(String),
    Lifted(String, f32, f32),
    Ended,
    PutBack,
    CarriedOver(bool, f32, f32),
    CarriedOff,
    Dropped(meridian_toolkit::DropData, f32, f32),
    Rested(String),
    FileDragged(meridian_toolkit::DragPhase),
    Device(devices::DeviceMessage),
}

struct Row {
    sender: Sender<Message>,
    shell: Rc<Shell>,
    search: Rc<SearchCard>,
    settings: groups::Dock,
    look: Look,
    has_apps: bool,
    enabled: Option<Rc<Enabled>>,
    row: Vec<Item>,
    folders: HashMap<String, Folder>,
    trash_full: bool,
    minimized_order: Vec<u32>,
    shown_here: Vec<u32>,
    outputs: Vec<Output>,
    output: Option<String>,
    surface: Option<WlSurface>,
    surface_size: Option<(Edge, f32, f32)>,
    sent: HashMap<u32, Rect>,
    told_reach: Option<i32>,
    told_clear: Option<(Edge, i32)>,
    shown: bool,
    covered: bool,
    shade: crate::edge::ShadeTracker,
    shade_timer: Option<Timer>,
    arriving: bool,
    fit: f32,
    grown: f32,
    pointer: Option<f32>,
    zoom: bool,
    zooming: Option<Timer>,
    zoom_moved: Option<Instant>,
    under: Option<String>,
    hovered: Option<String>,
    menu: Option<String>,
    grid_open: bool,
    visibility: Visibility,
    revealed: bool,
    sunk: f32,
    following: bool,
    hide_timer: Option<Timer>,
    pointer_inside: bool,
    drag_inside: bool,
    in_overview: bool,
    over_apps: bool,
    /// The Control Center's card reaches the plate, which gives way to it
    /// whatever it does otherwise.
    under_card: bool,
    under_popup: bool,
    timers: HashMap<String, Timer>,
    taken: Option<Taken>,
    lifts: u64,
    gap: Option<Gap>,
    landing: Option<Landing>,
    drop_target: Option<String>,
    monitors: HashMap<String, system_monitor::Choice>,
    readings: Option<monitor::Following>,
    looks: HashMap<String, now_playing::Look>,
    playback: Option<now_playing::Playback<Message>>,
    transfers_following: Option<u64>,
    programs: HashMap<String, program::Applet<Message>>,
    busy_devices: devices::BusyDevices,
    device_prompts: devices::DevicePrompts,
    pending_removals: devices::PendingRemovals,
    wheel: crate::bar::dots::Wheel,
}

impl Row {
    fn new(sender: Sender<Message>, shell: &Rc<Shell>, search: Rc<SearchCard>) -> Self {
        sender.send(Message::Refresh);
        sender.send(Message::Settings);
        let settings: groups::Dock = config::get();
        let look = Look::named(settings.style.name(), &settings.solid_color);
        let has_apps = meridian_applets::dock_layout(&settings)
            .iter()
            .any(|placement| placement.instance == "apps");
        let mut row = Self {
            sender,
            shell: Rc::clone(shell),
            search,
            settings,
            look,
            has_apps,
            enabled: None,
            row: Vec::new(),
            folders: HashMap::new(),
            trash_full: false,
            minimized_order: Vec::new(),
            shown_here: Vec::new(),
            outputs: shell.display.outputs(),
            output: None,
            surface: None,
            surface_size: None,
            sent: HashMap::new(),
            told_reach: None,
            told_clear: None,
            shown: false,
            covered: false,
            shade: crate::edge::ShadeTracker::new(),
            shade_timer: None,
            arriving: false,
            fit: 1.0,
            grown: 1.0,
            pointer: None,
            zoom: false,
            zooming: None,
            zoom_moved: None,
            under: None,
            hovered: None,
            menu: None,
            grid_open: false,
            visibility: Visibility::Always,
            revealed: true,
            sunk: 0.0,
            following: false,
            hide_timer: None,
            pointer_inside: false,
            drag_inside: false,
            in_overview: false,
            over_apps: false,
            under_card: false,
            under_popup: false,
            timers: HashMap::new(),
            taken: None,
            lifts: 0,
            gap: None,
            landing: None,
            drop_target: None,
            monitors: HashMap::new(),
            readings: None,
            looks: HashMap::new(),
            playback: None,
            transfers_following: None,
            programs: HashMap::new(),
            busy_devices: devices::BusyDevices::default(),
            device_prompts: devices::DevicePrompts::default(),
            pending_removals: devices::PendingRemovals::default(),
            wheel: crate::bar::dots::Wheel::default(),
        };
        row.refresh();
        row
    }

    fn settings(&self) -> &groups::Dock {
        &self.settings
    }

    fn reload_settings(&mut self) {
        self.settings = config::get();
        self.look = Look::named(self.settings.style.name(), &self.settings.solid_color);
        self.has_apps = meridian_applets::dock_layout(&self.settings)
            .iter()
            .any(|placement| placement.instance == "apps");
    }

    fn placements(&self) -> Vec<Placement> {
        meridian_applets::dock_layout(self.settings())
    }

    fn applets(&self) -> Vec<String> {
        self.placements()
            .into_iter()
            .map(|placement| placement.instance)
            .collect()
    }

    fn has_applet(&self, kind: &str) -> bool {
        if kind == "apps" {
            return self.has_apps;
        }
        self.applets().iter().any(|placed| placed == kind)
    }

    fn unpin(key: &str) {
        let mut ids = apps::pinned();
        ids.retain(|id| id != key);
        apps::set_pinned(&ids);
    }

    fn icon_size(&self) -> f32 {
        self.settings().icon_size as f32
    }

    fn bounce_height(&self) -> f32 {
        (self.icon_size() * BOUNCE_HEIGHT).ceil()
    }

    /// Icons are drawn this large and scaled down at rest, so that
    /// magnified ones stay sharp.
    fn image_size(&self) -> f32 {
        let icon = self.icon_size();
        let settings = self.settings();
        if settings.magnification {
            let scale = settings.magnification_scale as f32;
            icon.max(128.0_f32.min((icon * scale).round()))
        } else {
            icon
        }
    }

    fn factor(&self) -> f32 {
        self.image_size() / self.icon_size()
    }

    fn sizing(&self) -> Sizing {
        Sizing {
            icon: self.icon_size(),
            image: self.image_size(),
            fit: self.fit,
            grown: self.grown,
            pointer: self.pointer.filter(|_| self.zoom),
            bounce: self.bounce_height(),
            trailing: if self.gap == Some(Gap::End) { 1.0 } else { 0.0 },
        }
    }

    fn pieces(&self) -> Vec<Piece> {
        self.pieces_with(false)
    }

    fn resting_laid(&self) -> Laid {
        let pieces = self.pieces_with(true);
        let sizing = Sizing {
            pointer: None,
            trailing: 0.0,
            ..self.sizing()
        };
        layout::lay_out(&pieces, &sizing, self.span())
    }

    fn pieces_with(&self, resting: bool) -> Vec<Piece> {
        let (image, factor) = (self.image_size(), self.factor());
        let islands = self.look() == Look::Floating;
        self.row
            .iter()
            .map(|item| {
                let (mut width, height) = item.size(image, factor);
                // Islands part where a line or a Space is, each island
                // padded inside its own plate.
                if islands && item.kind == Kind::Line {
                    width = ISLAND_GAP + 2.0 * layout::PLATE_PADDING;
                } else if islands && item.kind == Kind::Space {
                    width += 2.0 * layout::PLATE_PADDING;
                }
                let (room, gap, after) = if resting {
                    (1.0, 0.0, 0.0)
                } else {
                    self.room_of(item)
                };
                Piece {
                    width,
                    height,
                    fixed: matches!(item.kind, Kind::Line | Kind::Space),
                    room,
                    gap,
                    after,
                    lane: item.lane,
                }
            })
            .collect()
    }

    fn display(&self) -> Option<&Output> {
        self.outputs
            .iter()
            .find(|output| Some(&output.name) == self.output.as_ref())
            .or_else(|| self.outputs.first())
    }

    pub(super) fn edge(&self) -> Edge {
        let portrait = self
            .display()
            .is_some_and(|output| output.height > output.width);
        let settings = self.settings();
        let edge = if portrait {
            settings.edge_portrait
        } else {
            settings.edge_landscape
        };
        match edge {
            groups::DockEdge::Left => Edge::Left,
            groups::DockEdge::Right => Edge::Right,
            groups::DockEdge::Bottom => Edge::Bottom,
        }
    }

    fn length(&self) -> f32 {
        let (width, height) = self.display().map_or((0.0, 0.0), |output| {
            (output.width as f32, output.height as f32)
        });
        match (self.edge(), self.surface_size) {
            (edge @ (Edge::Left | Edge::Right), Some((along, _, laid)))
                if along == edge && laid > 0.0 =>
            {
                laid
            }
            (Edge::Left | Edge::Right, _) => height,
            (Edge::Top | Edge::Bottom, _) => width,
        }
    }

    fn in_dock_terms(&self, x: f32, y: f32) -> (f32, f32) {
        let thickness = self.height(&self.laid());
        match self.edge() {
            Edge::Left => (y, thickness - x),
            Edge::Right => (y, x),
            Edge::Top | Edge::Bottom => (x, y),
        }
    }

    fn laid(&self) -> Laid {
        let pieces = self.pieces();
        self.laid_with(&pieces)
    }

    fn laid_with(&self, pieces: &[Piece]) -> Laid {
        layout::lay_out(pieces, &self.sizing(), self.span())
    }

    /// Whether the dock spans its whole edge: always as a bar along it, as
    /// set otherwise.
    fn whole_edge(&self) -> bool {
        matches!(self.look(), Look::Scheme | Look::Solid(_)) || self.settings().whole_edge
    }

    /// Where the plate's ends are on a dock along its whole edge: at the
    /// display's ends for a bar, otherwise in line with tiled windows.
    fn whole_ends(&self) -> (f32, f32) {
        let width = self.length();
        if matches!(self.look(), Look::Scheme | Look::Solid(_)) {
            (0.0, width)
        } else {
            let beside = room::beside(ROW_BELOW);
            (beside, (width - beside).max(beside))
        }
    }

    fn span(&self) -> Span {
        if self.whole_edge() {
            let (start, end) = self.whole_ends();
            Span {
                start: start + layout::PLATE_PADDING,
                end: end - layout::PLATE_PADDING,
                whole: true,
            }
        } else {
            Span {
                start: 0.0,
                end: self.length(),
                whole: false,
            }
        }
    }

    fn height(&self, laid: &Laid) -> f32 {
        ROW_ABOVE
            + laid.headroom
            + laid.rest_height
            + 2.0 * layout::PLATE_PADDING
            + self.row_below()
    }

    fn look(&self) -> Look {
        self.look
    }

    /// How far the plate is from the bottom edge: clear of it while it
    /// floats, at it otherwise.
    fn row_below(&self) -> f32 {
        if self.look().floats() { ROW_BELOW } else { 0.0 }
    }

    fn fit(&mut self) {
        let width = if self.whole_edge() {
            let (start, end) = self.whole_ends();
            end - start
        } else {
            self.length() - 2.0 * ROW_BESIDE
        };
        (self.fit, self.grown) = if width > 0.0 {
            let whole = Sizing {
                fit: 1.0,
                grown: 1.0,
                ..self.sizing()
            };
            layout::fit_into(&self.pieces(), &whole, width)
        } else {
            (1.0, 1.0)
        };
    }

    /// The surface laid out `width` by `height`: on a side, its height is
    /// how long the dock's edge is, so the icons are fitted again.
    fn sized(&mut self, width: f32, height: f32) {
        let sized = Some((self.edge(), width, height));
        if sized != self.surface_size {
            self.surface_size = sized;
            self.fit();
        }
    }

    fn item(&self, key: &str) -> Option<&Item> {
        self.row.iter().find(|item| item.key == key)
    }

    fn item_mut(&mut self, key: &str) -> Option<&mut Item> {
        self.row.iter_mut().find(|item| item.key == key)
    }

    fn windows_of(&self, item: &Item) -> Vec<crate::wayland::Window> {
        let mut windows: Vec<_> = item
            .windows
            .iter()
            .filter_map(|id| self.shell.wayland.window(*id))
            .collect();
        // Most recently focused first; never focused ones newest first.
        windows.sort_by(|a, b| {
            b.last_active
                .cmp(&a.last_active)
                .then_with(|| b.id.cmp(&a.id))
        });
        windows
    }

    fn settle(&mut self) {
        let pieces = self.pieces();
        let laid = self.laid_with(&pieces);
        let height = self.height(&laid);
        let bottom = height - self.row_below() - layout::PLATE_PADDING;
        let resting = bottom - laid.rest_height - layout::PLATE_PADDING;
        // How far in from its edge the plate reaches: the apps' card keeps
        // clear of it on any edge, the compositor only along the bottom.
        let edge = self.edge();
        let along_bottom = edge == Edge::Bottom;
        let depth = (height - resting).round().max(0.0) as i32;
        if self.told_clear.replace((edge, depth)) != Some((edge, depth)) {
            self.search.keep_clear_of_dock(edge, depth as f32);
        }
        let reach = if along_bottom { depth } else { 0 };
        if self.surface.is_some() && self.told_reach.replace(reach) != Some(reach) {
            meridian_control::tell(&format!("dock-reach {reach}"));
        }
        let shown = (height - resting - self.sunk).round() as i32;
        let plate = self
            .output
            .clone()
            .filter(|_| self.surface.is_some() && shown > 0 && along_bottom)
            .map(|output| (output, shown));
        self.shell.screenshots.dock_shows(plate);
        self.send_rectangles(&pieces, &laid, bottom);
    }

    fn behind(&mut self, light: f32) -> bool {
        let (changed, wake) =
            self.shade
                .update_at(crate::edge::shell_scheme(), light, Instant::now());
        match wake {
            Some(wait) => {
                if self.shade_timer.is_none() {
                    self.shade_timer = Some(self.sender.after(wait, Message::ShadeSettle));
                }
            }
            None => self.shade_timer = None,
        }
        changed
    }

    fn shade_settle(&mut self) -> bool {
        self.shade_timer = None;
        let (changed, wake) = self
            .shade
            .tick_at(crate::edge::shell_scheme(), Instant::now());
        if let Some(wait) = wake {
            self.shade_timer = Some(self.sender.after(wait, Message::ShadeSettle));
        }
        changed
    }
}

impl Component for Row {
    type Message = Message;

    fn choices(&self, session: Choices) -> Choices {
        session.for_shell()
    }

    fn update_changed(&mut self, message: Message) -> bool {
        let (changed, full_settle) = match message {
            Message::Moved => (self.window_moved(), true),
            Message::Pointer(at) => self.pointed(at),
            Message::Zoomed => (self.zoomed(), false),
            Message::Hovered(key, over) => (self.hovered(key, over), false),
            Message::Behind(light) => (self.behind(light), false),
            Message::ShadeSettle => (self.shade_settle(), false),
            Message::Wheel(delta) => {
                self.step(delta);
                return false;
            }
            Message::WheelEnd => {
                self.wheel.reset();
                return false;
            }
            Message::FileDragged(phase) if phase != meridian_toolkit::DragPhase::Began => {
                return false;
            }
            other => {
                self.update(other);
                return true;
            }
        };
        if changed && full_settle {
            self.settle();
        }
        changed
    }

    fn update(&mut self, message: Message) {
        match message {
            Message::Windows => {
                self.refresh();
                self.keep_clear();
            }
            Message::Moved => {
                if !self.window_moved() {
                    return;
                }
            }
            Message::Pictures => self.show_pictures(),
            Message::Refresh => {
                self.reload_settings();
                self.refresh();
            }
            Message::Settings => {
                self.reload_settings();
                self.refresh();
                self.apply_visibility();
            }
            Message::AppletSettings => self.applet_settings_changed(),
            Message::Readings => self.readings_came(),
            Message::NowPlaying(event) => self.now_playing(event),
            Message::Transfers => self.transfers_changed(),
            Message::PauseTransfer(key) => self.pause_transfer(&key),
            Message::ResumeTransfer(key) => self.resume_transfer(&key),
            Message::CancelTransfer(key) => self.cancel_transfer(&key),
            Message::OpenTransfer(key) => self.open_transfer(&key),
            Message::Program(key, event) => self.program_heard(&key, event),
            Message::AppletSized(key, width) => self.applet_sized(&key, width),
            Message::Enabled(enabled) => {
                self.enabled = Some(enabled);
                self.refresh();
            }
            Message::TrashFull(full) => {
                self.trash_full = full;
                self.refresh();
            }
            Message::FolderRead(key, read) => self.folder_read(&key, read),
            Message::FolderChanged(key) => self.folder_changed(&key),
            Message::Reread(key) => self.read_folder_now(&key),
            Message::Outputs(outputs) => {
                self.outputs = outputs;
                if let Some(playback) = self.playback.as_mut() {
                    playback.set_outputs(&self.outputs);
                }
            }
            Message::OnOutput(output) => {
                self.output = Some(output);
            }
            Message::Sized(width, height) => self.sized(width, height),
            Message::Made(surface) => {
                self.surface = Some(surface);
                self.sent.clear();
            }
            Message::Shown => {
                self.shown = true;
                crate::program::shell_shown();
            }
            Message::Behind(light) => {
                let _ = self.behind(light);
            }
            Message::ShadeSettle => {
                let _ = self.shade_settle();
            }
            Message::Covered(covered) => {
                self.covered = covered;
                apply_covered_hover(covered, &mut self.hovered, &mut self.under);
                for applet in self.programs.values() {
                    applet.program().set_visible(!covered);
                }
            }
            Message::Arrived => {
                self.arriving = false;
                for item in &mut self.row {
                    item.coming = false;
                }
            }
            other => self.update_interaction(other),
        }
        self.settle();
    }

    fn view(&self, cx: &Context) -> Vec<Surface<Message>> {
        let style = cx.style();
        vec![self.surface_view(style)]
    }
}

fn apply_covered_hover(covered: bool, hovered: &mut Option<String>, under: &mut Option<String>) {
    if covered {
        *hovered = None;
        *under = None;
    }
}

#[cfg(test)]
mod tests;
