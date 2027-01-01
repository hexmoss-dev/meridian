//! The bar across the top of each display, its applets in three lanes as
//! the layout in the panel's settings places them: out of the box Search,
//! Workspace Squares and Global Menu on the left; Privacy Indicators, the
//! tray, the keyboard layout, Network, Bluetooth, Volume, Battery, Control
//! Center and Notification Center on the right.

mod actions;
mod applets;
mod clock;
pub(crate) mod connectivity;
pub(crate) mod control_center;
pub(crate) mod dots;
mod look;
mod notices;
mod placement;
mod privacy;
mod switcher;
mod tray;
mod workspace_bars;
mod workspace_squares;

pub(crate) fn thickness() -> i32 {
    look::current_thickness()
}

use std::{
    collections::{HashMap, HashSet},
    rc::Rc,
};

use meridian_applets::{Lane, Placement};
use meridian_config::groups;
use meridian_control::Layouts;
use meridian_toolkit::{
    Context, Placed, Sender, Subscription, Timer,
    canvas::Color,
    style::Choices,
    subscription,
    surface::{Component, Output, Running, Surface},
};
use wayland_client::protocol::wl_surface::WlSurface;

use self::{
    applets::{
        Choice,
        global_menu::{GlobalMenuEvent, GlobalMenuState},
    },
    control_center::Center,
    notices::Notices,
    privacy::Privacy,
    tray::Tray,
};
use crate::{
    Shell, config, monitor, now_playing,
    program::{self, Enabled},
    system_monitor,
    wayland::{Change, ListenerId},
};

pub struct Bar {
    app: Running<Bars>,
    listeners: Listeners,
    shell: Rc<Shell>,
    application: crate::actions::Actions,
}

struct Listeners {
    wayland: ListenerId,
    apps: u64,
    connectivity: u64,
    _enabled: Rc<Enabled>,
    _meridian: Option<meridian_control::Follower>,
    _recording: crate::screenshot::Following,
    _privacy: privacy::Following,
    _following: [config::Following; 6],
}

impl Bar {
    /// A bar on each display, made as one is plugged in and gone as it is
    /// unplugged, with the app actions its menus run.
    pub fn install(
        shell: &Rc<Shell>,
        application: &crate::actions::Actions,
        local_probe: meridian_pages::Probe,
    ) -> Self {
        let app = Running::new(&shell.display, |sender| {
            Bars::new(sender, shell, application, local_probe)
        });
        let sender = app.sender();
        actions::add_actions(application, &sender);
        let listeners = follow(shell, &sender);
        Self {
            app,
            listeners,
            shell: Rc::clone(shell),
            application: application.clone(),
        }
    }
}

impl Drop for Bar {
    fn drop(&mut self) {
        self.shell.wayland.disconnect(self.listeners.wayland);
        self.shell.apps.disconnect(self.listeners.apps);
        self.shell
            .connectivity
            .unsubscribe(self.listeners.connectivity);
        for name in actions::ACTIONS.iter().chain([&actions::BRIGHTNESS_OSD]) {
            self.application.remove(name);
        }
        self.app.with(|bars| bars.shell.wayland.keep_awake(false));
    }
}

fn follow(shell: &Rc<Shell>, sender: &Sender<Message>) -> Listeners {
    let told = sender.clone();
    let wayland = shell.wayland.connect_changed(move |change| match change {
        Change::Windows => told.send(Message::Windows),
        Change::Workspaces => told.send(Message::Workspaces),
        Change::AppMenu => told.send(Message::AppMenu),
        Change::Moved | Change::Pictures | Change::Copied => {}
    });
    let told = sender.clone();
    let apps = shell
        .apps
        .connect_changed(move || told.send(Message::Windows));
    let told = sender.clone();
    shell
        .display
        .on_outputs(move |outputs| told.send(Message::Outputs(outputs.to_vec())));
    let told = sender.clone();
    let enabled = Enabled::new(move || told.send(Message::Settings));
    sender.send(Message::Enabled(Rc::clone(&enabled)));
    let told = sender.clone();
    let meridian = meridian_control::follow(
        &["on-screen-keyboard", "keyboard-layout", "overview"],
        move |event| match event["event"].as_str() {
            Some("on-screen-keyboard") => {
                told.send(Message::Keyboard(
                    event["available"] == true,
                    event["shown"] == true,
                ));
            }
            Some("keyboard-layout") => {
                told.send(Message::Layouts(Layouts::told(event)));
            }
            Some("overview") => {
                told.send(Message::Overview(event["open"] == true));
            }
            _ => {}
        },
    );
    let told = sender.clone();
    let recording = shell
        .screenshots
        .follow_recording(move |recording| told.send(Message::Recording(recording)));
    let privacy = privacy::follow(sender);
    let told = sender.clone();
    let panel = config::follow::<groups::Panel>(move |_| told.send(Message::Settings));
    let told = sender.clone();
    // For the battery's levels.
    let power = config::follow::<groups::Power>(move |_| told.send(Message::Room));
    let told = sender.clone();
    // For the room kept around tiles.
    let windows = config::follow::<groups::Windows>(move |_| told.send(Message::Room));
    let told = sender.clone();
    let toggles = config::follow::<groups::Toggles>(move |_| told.send(Message::Quiet));
    let told = sender.clone();
    let connectivity_cfg = config::follow::<groups::Connectivity>(move |_| {
        told.send(Message::Connectivity(connectivity::BarEvent::Changed));
    });
    let told = sender.clone();
    let motion_cfg = config::follow::<groups::Motion>(move |_| told.send(Message::Motion));
    let told = sender.clone();
    let connectivity = shell
        .connectivity
        .subscribe(move |_| told.send(Message::Connectivity(connectivity::BarEvent::Changed)));
    Listeners {
        wayland,
        apps,
        connectivity,
        _enabled: enabled,
        _meridian: meridian,
        _recording: recording,
        _privacy: privacy,
        _following: [panel, power, windows, toggles, connectivity_cfg, motion_cfg],
    }
}

#[derive(Clone)]
enum Message {
    Windows,
    AppMenu,
    Workspaces,
    Settings,
    Motion,
    Room,
    Tick,
    Quiet,
    Enabled(Rc<Enabled>),
    Outputs(Vec<Output>),
    Made(String, WlSurface),
    Shown,
    Covered(String, bool),
    Behind(String, f32),
    ShadeSettle(String),
    Tint(String, Option<Color>),
    Keyboard(bool, bool),
    Layouts(Layouts),
    Overview(bool),
    Recording(bool),
    Recorded,
    Privacy(Privacy),
    Readings,
    NowPlaying(now_playing::Event),
    Program(String, program::Event),
    Pressed(String, String),
    Middle(String, String),
    Secondary(String, String),
    LeftOut(String, Lane, usize, Vec<String>),
    More(String, Lane),
    Wheel(String, meridian_toolkit::ScrollDelta),
    WheelEnd(String),
    WheelHover(String, bool),
    Rested(String, String),
    Switcher(switcher::Event),
    WorkspaceIndicator(workspace_bars::WorkspaceIndicator, workspace_bars::Event),
    WorkspaceIndicatorTick(workspace_bars::WorkspaceIndicator),
    MenuClosed,
    Chose(Choice),
    GlobalMenu(GlobalMenuEvent),
    Tray(tray::Event),
    Notifications,
    Notices(notices::NoticesEvent),
    Connectivity(connectivity::BarEvent),
    Card(CardPlace),
    Center(control_center::Event),
    Action(String, bool),
    BrightnessShown(f64),
}

#[derive(Clone)]
enum CardPlace {
    Button(Spot, Placed),
    Surface(Placed),
    Frame(Placed),
    Body(Placed),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Spot {
    output: String,
    instance: String,
}

impl Spot {
    fn more(output: &str, lane: Lane) -> Self {
        Self {
            output: output.to_owned(),
            instance: format!("#more-{}", lane.name()),
        }
    }
}

#[derive(Default)]
struct OutputShade {
    tracker: crate::edge::ShadeTracker,
    timer: Option<Timer>,
}

struct Bars {
    sender: Sender<Message>,
    shell: Rc<Shell>,
    application: crate::actions::Actions,
    enabled: Option<Rc<Enabled>>,
    outputs: Vec<Output>,
    placed: HashMap<String, Vec<Placement>>,
    covered: HashSet<String>,
    shades: HashMap<String, OutputShade>,
    tints: HashMap<String, Color>,
    kept_on: Option<String>,
    surfaces: HashMap<String, WlSurface>,
    now: Option<meridian_time::ZonedDateTime>,
    tick: Option<ClockTick>,
    keyboard: (bool, bool),
    layouts: Layouts,
    recording: bool,
    privacy: Privacy,
    open: Option<Spot>,
    open_seq: u64,
    global_menu: GlobalMenuState,
    window_menu: Option<crate::wayland::Window>,
    left_out: HashMap<(String, Lane, usize), Vec<String>>,
    lane_revisions: HashMap<(String, Lane), u64>,
    monitors: HashMap<String, system_monitor::Choice>,
    readings: Option<monitor::Following>,
    looks: HashMap<String, now_playing::Look>,
    playback: now_playing::Playback<Message>,
    programs: HashMap<String, program::Applet<Message>>,
    notices: Notices,
    card_buttons: HashMap<Spot, Placed>,
    card_surface: Option<Placed>,
    card_frame: Option<Placed>,
    card_placed: Option<Placed>,
    tray: Tray,
    center: Center,
    switcher: switcher::Switcher,
    workspace_bars: workspace_bars::WorkspaceBars,
    workspace_bars_tick: Option<Timer>,
    workspace_squares: workspace_squares::WorkspaceSquares,
    workspace_squares_tick: Option<Timer>,
    wheels: dots::Wheels,
    connectivity_edge_hovered: Option<String>,
}

fn is_framed_card_applet(kind: &str, program_popup: Option<program::Popup>) -> bool {
    matches!(
        kind,
        "control-center"
            | "clock"
            | "bluetooth"
            | "network"
            | "volume"
            | "battery"
            | "now-playing"
            | "system-monitor"
    ) || program_popup == Some(program::Popup::Card)
}

fn merge_detected_availability(
    current: meridian_pages::Availability,
    detected: meridian_pages::Availability,
) -> meridian_pages::Availability {
    current.merge(detected)
}

const fn should_probe_bus_availability(
    current: meridian_pages::Availability,
    local_probe: &meridian_pages::Probe,
) -> bool {
    current
        .merge(meridian_pages::Availability::from_probe(local_probe))
        .needs_bus_probe()
}

fn follow_availability(
    shell: &Rc<Shell>,
    sender: &Sender<Message>,
    local_probe: meridian_pages::Probe,
) {
    let changed = sender.clone();
    let shell_streams = Rc::downgrade(shell);
    shell.streams.follow(move || {
        let changed_async = changed.clone();
        let shell_async = shell_streams.clone();
        meridian_loop::spawn(async move {
            if let Ok(installed) =
                meridian_loop::off_thread(meridian_pages::streaming_installed).await
                && let Some(shell) = shell_async.upgrade()
                && shell.update_availability(|avail| avail.streaming = installed)
            {
                changed_async.send(Message::Center(control_center::Event::Changed));
            }
        });
        changed.send(Message::Center(control_center::Event::Changed));
    });
    if !should_probe_bus_availability(shell.availability.get(), &local_probe) {
        return;
    }
    let changed = sender.clone();
    let shell_probe = Rc::downgrade(shell);
    meridian_loop::spawn(async move {
        let bus = meridian_loop::bus::system().await.ok();
        let detected = meridian_pages::Availability::detect_with(local_probe, bus.as_ref()).await;
        if let Some(shell) = shell_probe.upgrade()
            && shell.update_availability(|avail| {
                *avail = merge_detected_availability(*avail, detected);
            })
        {
            changed.send(Message::Center(control_center::Event::Changed));
        }
    });
}

impl Bars {
    fn new(
        sender: Sender<Message>,
        shell: &Rc<Shell>,
        application: &crate::actions::Actions,
        local_probe: meridian_pages::Probe,
    ) -> Self {
        let mut panel = Self::panel();
        if meridian_applets::migrate_status_applets(&mut panel) {
            config::change::<groups::Panel>(|kept| {
                meridian_applets::migrate_status_applets(kept);
            });
        }
        sender.send(Message::Settings);
        sender.send(Message::Tick);
        let tray = Tray::new(&sender);
        let mut center = Center::new(&sender, &shell.display);
        center.maybe_place_connectivity(&sender);
        let changed = sender.clone();
        shell
            .notifications
            .follow(move || changed.send(Message::Notifications));
        follow_availability(shell, &sender, local_probe);
        let playback =
            now_playing::Playback::new(&shell.media, &shell.display, &sender, Message::NowPlaying);
        Self {
            sender,
            shell: Rc::clone(shell),
            application: application.clone(),
            enabled: None,
            outputs: shell.display.outputs(),
            placed: HashMap::new(),
            covered: HashSet::new(),
            shades: HashMap::new(),
            tints: HashMap::new(),
            kept_on: None,
            surfaces: HashMap::new(),
            now: None,
            tick: None,
            keyboard: (false, false),
            layouts: Layouts::default(),
            recording: shell.screenshots.recording(),
            privacy: Privacy::default(),
            open: None,
            open_seq: 0,
            global_menu: GlobalMenuState::default(),
            window_menu: None,
            left_out: HashMap::new(),
            lane_revisions: HashMap::new(),
            monitors: HashMap::new(),
            readings: None,
            looks: HashMap::new(),
            playback,
            programs: HashMap::new(),
            notices: Notices::default(),
            card_buttons: HashMap::new(),
            card_surface: None,
            card_frame: None,
            card_placed: None,
            tray,
            center,
            switcher: switcher::Switcher::default(),
            workspace_bars: workspace_bars::WorkspaceBars::default(),
            workspace_bars_tick: None,
            workspace_squares: workspace_squares::WorkspaceSquares::default(),
            workspace_squares_tick: None,
            wheels: dots::Wheels::default(),
            connectivity_edge_hovered: None,
        }
    }

    fn panel() -> groups::Panel {
        config::get()
    }

    fn tick(&mut self) {
        let now = meridian_time::now();
        match clock_schedule(Self::panel().clock_seconds, now.subsec_nanosecond()) {
            ClockSchedule::EachMinute => {
                if !matches!(self.tick, Some(ClockTick::EachMinute(_))) {
                    self.tick = Some(ClockTick::EachMinute(
                        self.sender.each_minute(Message::Tick),
                    ));
                }
            }
            ClockSchedule::After(wait) => {
                self.tick = Some(ClockTick::EachSecond(
                    self.sender.after(wait, Message::Tick),
                ));
            }
        }
        self.now = Some(now);
    }

    fn quiet() -> bool {
        config::get::<groups::Toggles>().do_not_disturb
    }

    fn set_quiet(quiet: bool) {
        config::change(move |toggles: &mut groups::Toggles| toggles.do_not_disturb = quiet);
    }

    fn menu_closed(&mut self) {
        self.close_global_menu();
        self.window_menu = None;
        self.tray.closed();
        let Some(open) = self.open.take() else {
            return;
        };
        self.card_surface = None;
        self.card_frame = None;
        self.card_placed = None;
        self.shell
            .open_card
            .close_bar_card(self.shell.wayland.popup());
        self.shell.notifications.hide_banners(false);
        self.center_closed();
        self.notices_closed();
        if self.looks.contains_key(&open.instance) {
            self.playback.closed();
        }
        if let Some(applet) = self.programs.get_mut(&open.instance) {
            applet.closed();
        }
    }

    fn open(&mut self, spot: Spot) {
        self.menu_closed();
        if self.looks.contains_key(&spot.instance) {
            self.playback.opened();
        }
        if matches!(
            meridian_applets::kind(&spot.instance),
            "window" | "global-menu"
        ) {
            self.window_menu = self.focused();
        }
        let output = spot.output.clone();
        self.open_seq = self.open_seq.wrapping_add(1);
        self.open = Some(spot);
        self.shell.open_card.set_bar_menu_open(true);
        if self.framed_card_open() {
            self.shell.open_card.set_center_open(Some(output));
        }
        if self.notification_center_open() {
            self.notices_opened();
        }
        if self.center_open() {
            self.check_made();
            self.refresh_torch();
        }
        if self.network_open() {
            self.open_network_scan();
        }
        if self.notification_center_open() {
            // Out of the Notification Center's way while it is open.
            self.shell.notifications.hide_banners(true);
        }
    }

    pub(super) fn notification_center_open(&self) -> bool {
        self.open
            .as_ref()
            .is_some_and(|open| meridian_applets::kind(&open.instance) == "clock")
    }

    pub(super) fn framed_card_open(&self) -> bool {
        let Some(open) = self.open.as_ref() else {
            return false;
        };
        let kind = meridian_applets::kind(&open.instance);
        let program_popup = self
            .programs
            .get(&open.instance)
            .and_then(program::Applet::open_popup);
        is_framed_card_applet(kind, program_popup)
    }

    pub(super) fn open_notification_center(&mut self, output: Option<&str>) {
        if let Some(spot) = self.applet_spot("clock", output)
            && self.open.as_ref() != Some(&spot)
        {
            self.open(spot);
        }
    }

    pub(super) fn applet_spot(&self, kind: &str, output: Option<&str>) -> Option<Spot> {
        let on = |name: &str| output.is_none_or(|output| output == name);
        self.outputs
            .iter()
            .filter(|shown| on(&shown.name))
            .find_map(|output| {
                self.placed.get(&output.name)?.iter().find_map(|placement| {
                    (placement.kind() == kind).then(|| Spot {
                        output: output.name.clone(),
                        instance: placement.instance.clone(),
                    })
                })
            })
    }

    fn card_place(&mut self, place: CardPlace) {
        match place {
            CardPlace::Button(spot, placed) => {
                self.card_buttons.insert(spot, placed);
            }
            CardPlace::Surface(placed) => self.card_surface = Some(placed),
            CardPlace::Frame(placed) => self.card_frame = Some(placed),
            CardPlace::Body(placed) => self.card_placed = Some(placed),
        }
        self.tell_card_place();
    }

    fn tell_card_place(&self) {
        if !self.framed_card_open() {
            return;
        }
        let Some((spot, surface, card)) = self
            .open
            .as_ref()
            .zip(self.card_surface)
            .zip(self.card_placed)
            .map(|((spot, surface), card)| (spot, surface, card))
        else {
            return;
        };
        let Some(button) = self.card_buttons.get(spot) else {
            return;
        };
        let frame = self.card_frame.unwrap_or(Placed {
            x: 0.0,
            y: 0.0,
            width: 0.0,
            height: 0.0,
        });
        self.shell.open_card.set(Some((
            spot.output.clone(),
            control_center::card_place_rect(*button, surface, frame, card),
        )));
    }

    fn now_playing(&mut self, event: now_playing::Event) {
        if let Some(song) = self.playback.update(event) {
            self.song_went_on(song);
        }
        if self
            .open
            .as_ref()
            .is_some_and(|open| self.looks.contains_key(&open.instance) && !self.shows_playing())
        {
            self.menu_closed();
        }
    }

    fn shows_playing(&self) -> bool {
        self.looks.values().any(|look| self.playback.shows(*look))
    }

    fn program_heard(&mut self, instance: &str, event: program::Event) {
        if matches!(event, program::Event::Show) {
            if let Some(spot) = self.program_spot(instance) {
                self.press_program(spot, 1);
            }
            return;
        }
        let Some(applet) = self.programs.get_mut(instance) else {
            return;
        };
        if !applet.update(event)
            && self
                .open
                .as_ref()
                .is_some_and(|open| open.instance == instance)
        {
            self.menu_closed();
        }
    }

    fn update_state(&mut self, message: Message) {
        match message {
            Message::Windows | Message::AppMenu => {
                self.sync_global_menu_state();
                self.sync_workspace_indicators();
            }
            Message::Workspaces => self.sync_workspace_indicators(),
            Message::Room
            | Message::Quiet
            | Message::Recorded
            | Message::Readings
            | Message::Notifications
            | Message::Motion
            | Message::Connectivity(_)
            | Message::Behind(_, _)
            | Message::ShadeSettle(_)
            | Message::Wheel(_, _)
            | Message::WheelEnd(_)
            | Message::WheelHover(_, _)
            | Message::Switcher(_)
            | Message::WorkspaceIndicator(_, _)
            | Message::WorkspaceIndicatorTick(_)
            | Message::Center(_) => {}
            Message::Settings => {
                let panel = Self::panel();
                for applet in self.programs.values() {
                    applet.program().take_settings(&panel);
                }
                // The clock ticks each second while it tells the seconds.
                self.tick();
                self.place();
            }
            Message::Tick => self.tick(),
            Message::Enabled(enabled) => {
                self.enabled = Some(enabled);
                self.place();
            }
            Message::Outputs(outputs) => self.outputs(outputs),
            Message::Made(output, surface) => self.made(output, &surface),
            Message::Shown => program::shell_shown(),
            Message::Tint(output, Some(color)) => {
                self.tints.insert(output, color);
            }
            Message::Tint(output, None) => {
                self.tints.remove(&output);
            }
            Message::Covered(output, covered) => {
                if covered {
                    self.covered.insert(output);
                } else {
                    self.covered.remove(&output);
                }
                self.tell_visible();
            }
            Message::Keyboard(available, shown) => self.keyboard = (available, shown),
            Message::Layouts(layouts) => self.layouts = layouts,
            Message::Overview(open) => self.overview_changed(open),
            Message::Recording(recording) => self.recording = recording,
            Message::Privacy(privacy) => {
                self.privacy = privacy;
                if !self.privacy.stoppable()
                    && self
                        .open
                        .as_ref()
                        .is_some_and(|open| meridian_applets::kind(&open.instance) == "privacy")
                {
                    self.menu_closed();
                }
            }
            Message::NowPlaying(event) => self.now_playing(event),
            Message::Program(instance, event) => self.program_heard(&instance, event),
            Message::Pressed(output, instance) => self.pressed(Spot { output, instance }),
            Message::Middle(output, instance) => self.middle(Spot { output, instance }),
            Message::Secondary(output, instance) => {
                self.press_program(Spot { output, instance }, 3);
            }
            Message::Rested(output, name) => dots::go_to(&self.shell.wayland, &output, &name),
            Message::LeftOut(output, lane, run, left) => self.left_out(&output, lane, run, left),
            Message::More(output, lane) => self.more(&output, lane),
            Message::MenuClosed => self.menu_closed(),
            Message::Chose(choice) => self.chose(choice),
            Message::GlobalMenu(event) => self.global_menu_heard(event),
            Message::Tray(event) => self.tray_heard(event),
            Message::Notices(event) => self.notices_heard(event),
            Message::Card(place) => self.card_place(place),
            Message::Action(name, confirmed) => self.run_action(&name, confirmed),
            Message::BrightnessShown(level) => {
                self.show_level("display-brightness-symbolic", level, 1.0);
            }
        }
    }
}

impl Component for Bars {
    type Message = Message;

    fn choices(&self, session: Choices) -> Choices {
        session.for_shell()
    }

    fn subscriptions(&self, _: &Context) -> Vec<Subscription<Message>> {
        (self.recording.then(|| {
            subscription::every(std::time::Duration::from_secs(1)).map(|_| Message::Recorded)
        }))
        .into_iter()
        .collect()
    }

    fn update_changed(&mut self, message: Message) -> bool {
        match message {
            Message::Switcher(event) => self.switcher_heard(event),
            Message::WorkspaceIndicator(which, event) => {
                self.workspace_indicator_heard(which, event)
            }
            Message::WorkspaceIndicatorTick(which) => self.workspace_indicator_tick(which),
            Message::Motion => self.workspace_motion_changed(),
            Message::Center(event) => self.center_heard(event),
            Message::Connectivity(event) => self.connectivity_bar_heard(event),
            Message::Behind(output, light) => self.behind(output, light),
            Message::ShadeSettle(output) => self.shade_settle(&output),
            Message::Wheel(output, delta) => {
                self.wheels.step(&self.shell.wayland, &output, delta);
                false
            }
            Message::WheelEnd(output) => {
                self.wheels.reset(&output);
                false
            }
            Message::WheelHover(output, inside) => {
                if !inside {
                    self.wheels.reset(&output);
                }
                false
            }
            other => {
                self.update_state(other);
                true
            }
        }
    }

    fn update(&mut self, message: Message) {
        let _ = self.update_changed(message);
    }

    fn view(&self, cx: &Context) -> Vec<Surface<Message>> {
        let style = cx.style();
        let chips = self
            .outputs
            .iter()
            .filter(|output| self.covered.contains(&output.name))
            .filter_map(|output| self.privacy_chip(style, output));
        self.outputs
            .iter()
            .map(|output| self.strip(style, output))
            .chain(chips)
            .collect()
    }
}

#[expect(dead_code, reason = "timers are held for their drop")]
enum ClockTick {
    EachMinute(Timer),
    EachSecond(Timer),
}

#[derive(Debug, PartialEq, Eq)]
enum ClockSchedule {
    EachMinute,
    After(std::time::Duration),
}

fn clock_schedule(clock_seconds: bool, subsec_nanos: i32) -> ClockSchedule {
    if clock_seconds {
        let into_second = u64::try_from(subsec_nanos / 1_000_000).unwrap_or(0);
        // A little past the turn, so that it has turned when the time is read.
        ClockSchedule::After(std::time::Duration::from_millis(
            1000_u64.saturating_sub(into_second) + 10,
        ))
    } else {
        ClockSchedule::EachMinute
    }
}

#[cfg(test)]
mod tests;
