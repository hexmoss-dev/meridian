//! The Control Center: the status icons at the end of the bar and the card
//! they open, of the battery, a screenshot, Settings, locking and the power
//! menu over the controls. The volume comes from meridian-daemon, the power
//! mode from power-profiles-daemon and the battery from `UPower`, all over
//! D-Bus; each part is left out while its service is missing. A button can
//! open a page of its own in place of the card: what is shown fades out,
//! the card takes the page's height, and the page grows out of what opened
//! it as it fades in; going back, it shrinks into it as it fades out.

mod airplane;
mod battery;
mod bluetooth;
pub(crate) mod connectivity;
pub(crate) mod controls;
mod custom;
pub(crate) mod editing;
mod hdr;
mod media;
mod network;
mod parts;
mod sound;
mod stream;
mod torch;
mod view;

use std::{rc::Rc, time::Duration};

use meridian_config::groups;
use meridian_services::audio::{self, CallQueue, HeldSlider, KeySoundPace, SliderPace};
use meridian_toolkit::{Charge, Drag, Insets, Placed, Sender, Spring, Timer, Tint};

use self::{
    airplane::AIRPLANE_MODE,
    controls::{AUTO_BRIGHTNESS, MOBILE_DATA},
    sound::{KeyStep, Slider},
};
use super::{Bars, Message};
use crate::{
    apps, config,
    control_center::{
        bus,
        layout::Size,
        osd::{self, Osd},
    },
    motion,
    wayland::Rect,
};

/// Matches the compositor's outer screen-edge inset for layer popups so the
/// card aligns to display borders without double-padding; the bottom keeps
/// extra room for the card's downward shadow.
pub(super) const CARD_EDGE_MARGIN: f32 = 12.0;
const CARD_BOTTOM_MARGIN: f32 = 16.0;
const CARD_PADDING: Insets = Insets {
    top: 12.0,
    right: 12.0,
    bottom: 12.0,
    left: 12.0,
};
pub(crate) const CARD_ACROSS: f32 = 380.0;
pub(crate) const CARD_RADIUS: f32 = 18.5;
#[cfg(test)]
pub(crate) const TILE_RADIUS: f32 =
    CARD_RADIUS - CARD_PADDING.left / meridian_toolkit::style::CONTINUOUS;
const TURN: Spring = Spring::QUICK;
const CARD_FADE: Spring = Spring::SWIFT;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Page {
    Card,
    Power,
    Outputs,
    Inputs,
    Gallery,
    Network,
    Mobile,
    Bluetooth,
    Stream,
    Connectivity,
    Hdr,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Service {
    Audio,
    Privacy,
    Backlight,
    Power,
    Supply,
    Profiles,
    Sensors,
}

#[derive(Clone)]
pub(super) enum Event {
    Connected(Service, bus::Watched),
    Changed,
    Open(Page),
    Back,
    Faded,
    Screenshot,
    Shoot(String),
    Run(&'static str),
    Escape,
    Raise,
    Pressed(String),
    PowerMode(&'static str),
    Held(&'static str),
    Slide(Slider, f64, bool),
    SliderFlush,
    SliderSettled,
    Wheel(Slider, f32),
    Mute,
    InputMute,
    Output(String),
    Input(String),
    Edit,
    Step(String),
    Dragged(String, Drag),
    TakeOff(String),
    ControlPlaced(String, Placed),
    GridPlaced(Placed),
    AddPlaced(Placed),
    ResetPlaced(Placed),
    Reset,
    Disarm,
    PressedAt(f32, f32),
    PutBack(String),
    TilesTurned(usize),
    EdgeTurn,
    Network(network::NetworkEvent),
    Bluetooth(bluetooth::BluetoothEvent),
    Stream(stream::StreamEvent),
    Connectivity(connectivity::ConnectivityEvent),
    HdrSwitch(String),
    HdrLost,
    Custom(custom::CustomEvent),
    Torch(torch::TorchEvent),
    LightProbed(u64),
    OsdSlid(osd::Sets, f64, bool),
}

#[derive(Default)]
struct Services {
    audio: Option<bus::Watched>,
    privacy: Option<bus::Watched>,
    backlight: Option<bus::Watched>,
    power: Option<bus::Watched>,
    supply: Option<bus::Watched>,
    profiles: Option<bus::Watched>,
    sensors: Option<bus::Watched>,
}

impl Services {
    fn of(&mut self, service: Service) -> &mut Option<bus::Watched> {
        match service {
            Service::Audio => &mut self.audio,
            Service::Privacy => &mut self.privacy,
            Service::Backlight => &mut self.backlight,
            Service::Power => &mut self.power,
            Service::Supply => &mut self.supply,
            Service::Profiles => &mut self.profiles,
            Service::Sensors => &mut self.sensors,
        }
    }
}

pub(super) struct Center {
    services: Services,
    page: Page,
    leaving: Option<Page>,
    faded: Option<Timer>,
    shooting: Option<meridian_loop::Task>,
    _connecting: Vec<meridian_loop::Task>,
    _following: [config::Following; 8],
    held: Option<HeldSlider<Slider>>,
    held_settle: Option<Timer>,
    slider_pace: SliderPace<Slider>,
    slider_flush: Option<Timer>,
    key_sound: KeySoundPace,
    audio_queue: Option<CallQueue>,
    light_probe: LightProbe,
    light_probe_gen: u64,
    key_volume: KeyStep,
    osd: Rc<Osd>,
    editing: editing::Editing,
    tile_page: usize,
    network: network::Network,
    bluetooth: bluetooth::Bluetooth,
    airplane: bool,
    hdr: Option<hdr::Hdr>,
    custom: custom::Custom,
    torch: Option<torch::Torch>,
    torch_task: Option<meridian_loop::Task>,
    connectivity_place_checked: bool,
}

impl Center {
    pub(super) fn new(sender: &Sender<Message>, display: &meridian_toolkit::Display) -> Self {
        let connecting = connect(sender);
        let changed = sender.clone();
        let following = [
            config::follow::<groups::ControlCenter>(move |_| {
                changed.send(Message::Center(Event::Changed));
            }),
            {
                let changed = sender.clone();
                config::follow::<groups::Sound>(move |_| {
                    changed.send(Message::Center(Event::Changed));
                })
            },
            {
                let changed = sender.clone();
                config::follow::<groups::Displays>(move |_| {
                    changed.send(Message::Center(Event::Changed));
                })
            },
            {
                let changed = sender.clone();
                config::follow::<groups::Toggles>(move |_| {
                    changed.send(Message::Center(Event::Changed));
                })
            },
            {
                let changed = sender.clone();
                config::follow::<groups::Performance>(move |_| {
                    changed.send(Message::Center(Event::Changed));
                })
            },
            {
                let changed = sender.clone();
                config::follow::<groups::Motion>(move |_| {
                    changed.send(Message::Center(Event::Changed));
                })
            },
            {
                let changed = sender.clone();
                config::follow::<groups::Glass>(move |_| {
                    changed.send(Message::Center(Event::Changed));
                })
            },
            {
                let changed = sender.clone();
                config::follow::<groups::Appearance>(move |_| {
                    changed.send(Message::Center(Event::Changed));
                })
            },
        ];
        let changed = sender.clone();
        display.on_touchscreen(move |_| changed.send(Message::Center(Event::Changed)));
        let airplane = config::get::<groups::Toggles>().airplane_mode;
        Self {
            services: Services::default(),
            page: Page::Card,
            leaving: None,
            faded: None,
            shooting: None,
            _connecting: connecting,
            _following: following,
            held: None,
            held_settle: None,
            slider_pace: SliderPace::default(),
            slider_flush: None,
            key_sound: KeySoundPace::default(),
            audio_queue: None,
            light_probe: LightProbe::Unprobed,
            light_probe_gen: 0,
            key_volume: KeyStep::default(),
            osd: {
                let slid = sender.clone();
                Osd::new(display, move |sets, value, held| {
                    slid.send(Message::Center(Event::OsdSlid(sets, value, held)));
                })
            },
            editing: editing::Editing::default(),
            tile_page: 0,
            network: network::Network::new(sender),
            bluetooth: bluetooth::Bluetooth::new(sender),
            airplane,
            hdr: hdr::Hdr::new(sender),
            custom: custom::Custom::new(sender),
            torch: None,
            torch_task: Some(torch::Torch::probe(sender)),
            connectivity_place_checked: false,
        }
    }

    fn reset(&mut self) {
        self.page = Page::Card;
        self.leaving = None;
        self.faded = None;
        self.held = None;
        self.held_settle = None;
        self.slider_pace.clear_all();
        self.slider_flush = None;
        self.tile_page = 0;
        self.editing.end();
        self.network.set_watching_strengths(false);
    }

    pub(super) fn showing_network(&self) -> bool {
        self.page == Page::Network
    }

    pub(super) fn top_row_backed() -> bool {
        config::get::<groups::ControlCenter>().top_row_glass
    }

    fn light_sensor(&self) -> bool {
        let sensors = self.services.sensors.as_ref();
        bus::owned(sensors) && bus::flag(sensors, "HasAmbientLight")
    }

    fn place_auto_brightness(&self) {
        Self::place_once(
            AUTO_BRIGHTNESS,
            |center| &mut center.auto_brightness_placed,
            self.light_sensor(),
            |layout| (layout.iter()).position(|(id, _)| id == "display" || id == "sound"),
        );
    }

    /// Puts Mobile Data on the controls the first time a modem is seen, as
    /// Automatic Brightness is: after the sliders, which the default has at
    /// the end of its first page, so that nothing on that page moves.
    fn place_mobile_data(&self) {
        Self::place_once(
            MOBILE_DATA,
            |center| &mut center.mobile_data_placed,
            self.network.mobile_shows(),
            |layout| {
                (layout.iter())
                    .rposition(|(id, _)| id == "display" || id == "sound")
                    .map(|at| at + 1)
            },
        );
    }

    fn place_airplane_mode(&self) {
        Self::place_once(
            AIRPLANE_MODE,
            |center| &mut center.airplane_mode_placed,
            self.network.mobile_shows(),
            |layout| {
                (layout.iter())
                    .position(|(id, _)| id == MOBILE_DATA)
                    .map(|at| at + 1)
            },
        );
    }

    fn place_once(
        id: &str,
        placed: fn(&mut groups::ControlCenter) -> &mut bool,
        seen: bool,
        before: impl Fn(&[(String, Size)]) -> Option<usize>,
    ) {
        if *placed(&mut config::get()) || !seen {
            return;
        }
        let mut layout = Self::layout();
        if !layout.iter().any(|(kept, _)| kept == id) {
            let at = before(&layout).unwrap_or(layout.len());
            layout.insert(at, (id.to_owned(), Size::Medium));
            Self::keep(&layout);
        }
        config::change::<groups::ControlCenter>(move |center| *placed(center) = true);
    }

    fn battery(&self) -> Option<(f64, u32)> {
        let power = self.services.power.as_ref();
        let percentage: f64 = bus::cached(power, "Percentage")?;
        bus::flag(power, "IsPresent")
            .then(|| (percentage, bus::cached(power, "State").unwrap_or_default()))
    }

    fn time_left(&self) -> Option<String> {
        let power = self.services.power.as_ref();
        let (_, state) = self.battery()?;
        // Plugged in and held at a limit to its charge, a battery can be
        // told discharging at a trickle, with an estimate of months.
        let on_battery = bus::flag(self.services.supply.as_ref(), "OnBattery");
        let seconds: i64 = match state {
            CHARGING => bus::cached(power, "TimeToFull"),
            DISCHARGING | PENDING_DISCHARGE if on_battery => bus::cached(power, "TimeToEmpty"),
            _ => None,
        }
        .filter(|&seconds| seconds > 0)?;
        let minutes = (seconds + 30) / 60;
        Some(format!("{}:{:02}", minutes / 60, minutes % 60))
    }

    fn saving(&self) -> bool {
        bus::cached::<String>(self.services.profiles.as_ref(), "ActiveProfile").as_deref()
            == Some("power-saver")
    }

    fn volume(&self) -> Option<(f64, bool)> {
        let audio = self.services.audio.as_ref();
        if !(bus::owned(audio) && bus::flag(audio, "Available")) {
            return None;
        }
        let volume: f64 = bus::cached(audio, "Volume")?;
        let muted: bool = bus::cached(audio, "Muted")?;
        Some((volume, muted || volume <= 0.0))
    }
}

fn connect(sender: &Sender<Message>) -> Vec<meridian_loop::Task> {
    let wanted = [
        (
            Service::Audio,
            bus::Bus::Session,
            audio::DAEMON,
            audio::PATH,
            audio::INTERFACE,
            true,
        ),
        (
            Service::Privacy,
            bus::Bus::Session,
            "org.hexmoss.meridian.Daemon",
            "/org/hexmoss/meridian/Privacy",
            "org.hexmoss.meridian.Privacy",
            true,
        ),
        (
            Service::Backlight,
            bus::Bus::Session,
            "org.hexmoss.meridian.Daemon",
            "/org/hexmoss/meridian/Brightness",
            "org.hexmoss.meridian.Brightness",
            true,
        ),
        (
            Service::Power,
            bus::Bus::System,
            meridian_services::upower::SERVICE,
            meridian_services::upower::DISPLAY_DEVICE,
            meridian_services::upower::DEVICE,
            false,
        ),
        (
            Service::Supply,
            bus::Bus::System,
            meridian_services::upower::SERVICE,
            meridian_services::upower::PATH,
            meridian_services::upower::SERVICE,
            false,
        ),
        (
            Service::Profiles,
            bus::Bus::System,
            meridian_services::upower::PROFILES,
            meridian_services::upower::PROFILES_PATH,
            meridian_services::upower::PROFILES,
            true,
        ),
        (
            Service::Sensors,
            bus::Bus::System,
            "net.hadess.SensorProxy",
            "/net/hadess/SensorProxy",
            "net.hadess.SensorProxy",
            false,
        ),
    ];
    wanted
        .into_iter()
        .map(|(service, bus, name, path, interface, start)| {
            let sender = sender.clone();
            meridian_loop::Task::start(async move {
                let changed = sender.clone();
                let changed = move |_: &bus::Watched| changed.send(Message::Center(Event::Changed));
                if let Some(watched) =
                    bus::watch(bus, (name, path, interface), start, changed).await
                {
                    sender.send(Message::Center(Event::Connected(service, watched)));
                }
            })
        })
        .collect()
}

fn percent(level: f64) -> String {
    format!("{}%", level.round())
}

/// Where the bar writes the battery's percentage: beside it or inside it.
/// `UPower`'s states of a battery: charging, running the computer, full,
/// kept from charging while plugged in, as by a limit to its charge, and
/// about to run the computer.
const CHARGING: u32 = 1;
const DISCHARGING: u32 = 2;
const FULLY_CHARGED: u32 = 4;
const PENDING_CHARGE: u32 = 5;
const PENDING_DISCHARGE: u32 = 6;

impl Bars {
    fn ask_for_light_sensor(&mut self) {
        let Some(sensors) = self.center.services.sensors.clone() else {
            return;
        };
        let owned = bus::owned(Some(&sensors));
        let has_ambient_light = bus::flag(Some(&sensors), "HasAmbientLight");
        let LightAction::Probe(generation) = step_light_probe(
            &mut self.center.light_probe,
            &mut self.center.light_probe_gen,
            owned,
            has_ambient_light,
        ) else {
            return;
        };
        let sender = self.sender.clone();
        meridian_loop::spawn(async move {
            probe_light_sensor(&sensors).await;
            sender.send(Message::Center(Event::LightProbed(generation)));
        });
    }

    fn charge(&self, written: bool) -> Option<(f64, Charge)> {
        let (percentage, state) = self.center.battery()?;
        let power = config::get::<groups::Power>();
        let tint = Tint::of(
            percentage,
            matches!(state, CHARGING | FULLY_CHARGED | PENDING_CHARGE),
            self.center.saving(),
            f64::from(power.low_battery_level),
            f64::from(power.critical_battery_level),
        );
        let charge = Charge::new((percentage / 100.0) as f32)
            .charging(state == CHARGING)
            .tint(tint)
            .written(written);
        Some((percentage, charge))
    }

    pub(super) fn center_heard(&mut self, event: Event) -> bool {
        match event {
            Event::Network(heard) => return self.network_heard(heard),
            Event::Connected(service, watched) => {
                if service == Service::Audio {
                    self.center.audio_queue = Some(CallQueue::on(watched.connection().clone()));
                }
                if service == Service::Sensors {
                    self.center.light_probe = LightProbe::Unprobed;
                    self.center.light_probe_gen = self.center.light_probe_gen.wrapping_add(1);
                }
                *self.center.services.of(service) = Some(watched);
                self.ask_for_light_sensor();
                self.center.place_auto_brightness();
            }
            Event::Changed => {
                self.ask_for_light_sensor();
                self.center.place_auto_brightness();
                self.follow_airplane_mode();
                if (self.volume_open() && self.center.volume().is_none())
                    || (self.battery_open() && self.center.battery().is_none())
                {
                    self.menu_closed();
                }
            }
            Event::Open(page) => self.turn_to(page),
            Event::Back => self.turn_to(Page::Card),
            Event::Faded => self.page_faded(),
            Event::Screenshot => return self.start_screenshot(),
            Event::Shoot(output) => {
                self.center.shooting = None;
                self.shell.screenshots.open(Some(output));
            }
            Event::Run(action) => {
                self.menu_closed();
                self.run_action(action, false);
            }
            Event::Escape => self.escape_pressed(),
            Event::Raise => self.media_raised(),
            Event::Pressed(id) => self.control_pressed(&id),
            Event::PowerMode(mode) => self.center.set_power_mode(mode),
            Event::Held(page) => {
                self.menu_closed();
                apps::open_settings_page(page);
            }
            Event::Slide(slider, value, held) => {
                self.slide(slider, value, held);
            }
            Event::SliderFlush => self.flush_sliders(),
            Event::SliderSettled => self.slider_settled(),
            Event::Wheel(slider, notches) => self.wheel(&slider, notches),
            Event::Mute => self.toggle_mute(false),
            Event::InputMute => self.toggle_mute(true),
            Event::Output(name) => self.choose_device(&name, false),
            Event::Input(name) => self.choose_device(&name, true),
            Event::Edit => self.edit(),
            Event::Step(id) => self.step(&id),
            Event::Dragged(id, drag) => self.dragged(&id, drag),
            Event::TakeOff(id) => Self::take_off(&id),
            Event::ControlPlaced(id, placed) => self.center.editing.placed(id, placed),
            Event::GridPlaced(placed) => self.center.editing.grid = Some(placed),
            Event::AddPlaced(placed) => self.center.editing.add = Some(placed),
            Event::ResetPlaced(placed) => self.center.editing.reset = Some(placed),
            Event::Reset => self.reset_pressed(),
            Event::Disarm => self.center.editing.armed = None,
            Event::PressedAt(x, y) => self.pressed_at(x, y),
            Event::PutBack(id) => self.put_back(&id),
            Event::TilesTurned(page) => self.center.tile_page = page,
            Event::EdgeTurn => self.edge_turn(),
            Event::Bluetooth(heard) => self.bluetooth_heard(heard),
            Event::Stream(heard) => self.stream_heard(heard),
            Event::Connectivity(heard) => self.connectivity_heard(heard),
            Event::HdrSwitch(name) => {
                if let Some(hdr) = &self.center.hdr {
                    hdr.switch(&name);
                }
            }
            Event::HdrLost => self.center.hdr = None,
            Event::Custom(heard) => self.custom_heard(heard),
            Event::Torch(heard) => return self.torch_heard(heard),
            Event::LightProbed(generation) => {
                finish_light_probe(&mut self.center.light_probe, generation);
                self.center.place_auto_brightness();
            }
            Event::OsdSlid(sets, value, held) => self.osd_slid(sets, value, held),
        }
        true
    }

    fn escape_pressed(&mut self) {
        match escape_action(
            self.center.page,
            self.center.editing.on,
            self.center.editing.armed.is_some(),
        ) {
            EscapeAction::Disarm => self.center.editing.armed = None,
            EscapeAction::BackToCard => self.turn_to(Page::Card),
            EscapeAction::ExitEdit => self.edit(),
            EscapeAction::Close => self.menu_closed(),
        }
    }

    fn start_screenshot(&mut self) -> bool {
        let Some(open) = self.open.clone() else {
            return false;
        };
        self.menu_closed();
        // Wait for the closed card to unmap on the compositor and finish
        // fading before freezing the display for the screenshot tool.
        let wayland = Rc::clone(&self.shell.wayland);
        let sender = self.sender.clone();
        let wait = motion::settles(CARD_FADE);
        self.center.shooting = Some(meridian_loop::Task::start(async move {
            wayland.caught_up().await;
            wayland.caught_up().await;
            if !wait.is_zero() {
                meridian_loop::sleep(wait).await;
            }
            wayland.caught_up().await;
            sender.send(Message::Center(Event::Shoot(open.output)));
        }));
        true
    }

    fn turn_to(&mut self, page: Page) {
        let center = &mut self.center;
        let turn = apply_page_turn(
            &mut center.page,
            &mut center.leaving,
            page,
            motion::lingers(TURN),
        );
        match turn {
            PageTurn::Unchanged => return,
            PageTurn::Immediate => center.faded = None,
            PageTurn::Fade(wait) => {
                center.faded = Some(self.sender.after(wait, Message::Center(Event::Faded)));
            }
        }
        center.network.set_watching_strengths(page == Page::Network);
    }

    fn page_faded(&mut self) {
        if self.center.leaving.take().is_some() {
            self.center.faded = None;
        }
    }

    pub(super) fn open_center(&mut self, output: Option<&str>) {
        if let Some(spot) = self.applet_spot("control-center", output)
            && self.open.as_ref() != Some(&spot)
        {
            self.open(spot);
        }
    }

    pub(super) fn center_closed(&mut self) {
        self.center.reset();
    }
}

pub(super) fn card_place_rect(
    button: Placed,
    surface: Placed,
    frame: Placed,
    card: Placed,
) -> Rect {
    Rect {
        x: (button.x + surface.x + (card.x - frame.x)) as i32,
        y: (button.y + surface.y + (card.y - frame.y)) as i32,
        width: card.width as i32,
        height: card.height as i32,
    }
}

#[derive(Debug, PartialEq, Eq)]
enum PageTurn {
    Unchanged,
    Immediate,
    Fade(Duration),
}

fn apply_page_turn(
    current: &mut Page,
    leaving: &mut Option<Page>,
    target: Page,
    linger: Duration,
) -> PageTurn {
    if target == *current {
        return PageTurn::Unchanged;
    }
    let previous = leaving.unwrap_or(*current);
    *current = target;
    if linger.is_zero() || previous == target {
        *leaving = None;
        return PageTurn::Immediate;
    }
    *leaving = Some(previous);
    PageTurn::Fade(linger)
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum LightProbe {
    #[default]
    Unprobed,
    Claiming(u64),
    Done,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LightAction {
    None,
    Probe(u64),
}

fn step_light_probe(
    probe: &mut LightProbe,
    generation: &mut u64,
    owned: bool,
    has_ambient_light: bool,
) -> LightAction {
    if !owned {
        if *probe != LightProbe::Unprobed {
            *generation = generation.wrapping_add(1);
            *probe = LightProbe::Unprobed;
        }
        return LightAction::None;
    }
    if has_ambient_light {
        *probe = LightProbe::Done;
        return LightAction::None;
    }
    if *probe != LightProbe::Unprobed {
        return LightAction::None;
    }
    *generation = generation.wrapping_add(1);
    let current = *generation;
    *probe = LightProbe::Claiming(current);
    LightAction::Probe(current)
}

fn finish_light_probe(probe: &mut LightProbe, generation: u64) {
    if *probe == LightProbe::Claiming(generation) {
        *probe = LightProbe::Done;
    }
}

async fn probe_light_sensor(sensors: &bus::Watched) {
    if let Err(error) = sensors.ask::<()>("ClaimLight", &()).await {
        tracing::debug!("the light sensor was not claimed: {error}");
        return;
    }
    if let Ok(has) = sensors.read("HasAmbientLight").await {
        sensors.told("HasAmbientLight", has);
    }
    sensors.call("ReleaseLight", ());
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EscapeAction {
    Disarm,
    BackToCard,
    ExitEdit,
    Close,
}

fn escape_action(page: Page, editing_on: bool, reset_armed: bool) -> EscapeAction {
    if reset_armed {
        EscapeAction::Disarm
    } else if page != Page::Card {
        EscapeAction::BackToCard
    } else if editing_on {
        EscapeAction::ExitEdit
    } else {
        EscapeAction::Close
    }
}
#[cfg(test)]
mod tests;
