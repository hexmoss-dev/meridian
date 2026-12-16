//! The power mode power-profiles-daemon keeps; while `UPower` tells of a
//! battery, how it is, the limit to its charge, its percentage in the top
//! bar and what happens as it runs low; when the computer suspends, when
//! the screen blanks and what the power button does.

mod graph;

use std::{fs, path::Path};

use meridian_locale::{tr, tr_noop};
use meridian_toolkit::{Placed, Widget, WidgetInput};

use meridian_config::groups;
use meridian_toolkit::{Sender, View, list_row, radio, section, sections, switch_row};
use zbus::zvariant::OwnedObjectPath;

use self::graph::{History, HistoryRange};

use crate::{
    bus::{self, Properties, get, owned},
    config,
    rows::{describe_seconds, property_row},
    window::{Message as Shown, Page, Ui},
};

use meridian_services::upower::{
    DEVICE, PATH as UPOWER_PATH, PROFILES, PROFILES_PATH, SERVICE as UPOWER,
};

const MODES: [(&str, &str, &str); 3] = [
    (
        "performance",
        tr_noop!("performance"),
        tr_noop!("fastest-using-the-most-power"),
    ),
    (
        "balanced",
        tr_noop!("balanced"),
        tr_noop!("fast-when-needed-saving-power-otherwise"),
    ),
    (
        "power-saver",
        tr_noop!("power-saver"),
        tr_noop!("slower-and-cooler-for-the-battery"),
    ),
];

const BATTERY: u32 = 2;
const STATES: [(u32, &str); 6] = [
    (1, tr_noop!("charging")),
    (2, tr_noop!("discharging")),
    (3, tr_noop!("empty")),
    (4, tr_noop!("fully-charged")),
    (5, tr_noop!("not-charging")),
    (6, tr_noop!("discharging")),
];
const LOW_LEVELS: [u32; 6] = [10, 15, 20, 25, 30, 40];
const CRITICAL_LEVELS: [u32; 5] = [2, 3, 5, 7, 10];
// Ignore idle sensor noise below 0.05 W that UPower reports when power draw is steady.
const MIN_ENERGY_RATE_WATTS: f64 = 0.05;

/// How the battery stands, as the display device of `UPower` tells it.
#[derive(Clone, Debug, PartialEq)]
pub struct Charge {
    percentage: f64,
    state: u32,
    to_empty: i64,
    to_full: i64,
    energy_rate: f64,
}

/// What the battery itself tells: how much it holds against when it was
/// new, how many times it was charged, and the limit to its charge where
/// it has one.
#[derive(Clone, Debug, PartialEq)]
pub struct Health {
    capacity: f64,
    cycles: i32,
    energy_rate: f64,
    limit: Option<(bool, u32, u32)>,
}

#[derive(Clone)]
pub enum Message {
    Modes {
        offered: Vec<String>,
        active: Option<String>,
    },
    Battery(Option<Charge>),
    OnBattery(bool),
    /// The battery's own device, by its path, and what it tells.
    Device(String, Health),
    SetMode(&'static str),
    ModeResult {
        request: u64,
        applied: Result<String, Option<String>>,
    },
    LimitCharging(bool),
    LimitResult {
        request: u64,
        applied: Result<bool, Option<bool>>,
    },
    LidSwitch(bool),
    HistoryRange(HistoryRange),
    HistoryLoaded {
        request: u64,
        range: HistoryRange,
        history: History,
    },
    GraphPlaced(Placed),
    GraphPointer(Option<(f32, f32)>),
}

#[cfg_attr(test, derive(Clone))]
struct Power {
    sender: Sender<Shown>,
    bus: Option<zbus::Connection>,
    showing: bool,
    offered: Vec<String>,
    active: Option<String>,
    confirmed_active: Option<String>,
    mode_request: u64,
    battery: Option<Charge>,
    last_charge_key: Option<(i32, u32)>,
    on_battery: bool,
    device: Option<(String, Health)>,
    confirmed_limit: Option<bool>,
    limit_request: u64,
    has_lid: bool,
    history_range: HistoryRange,
    history: History,
    history_request: u64,
    history_loaded: bool,
    graph_placed: Option<Placed>,
    graph_pointer: Option<(f32, f32)>,
}

impl Power {
    fn new(sender: &Sender<Shown>, bus: Option<zbus::Connection>) -> Self {
        let history_range = HistoryRange::default();
        Self {
            sender: sender.clone(),
            bus,
            showing: false,
            offered: Vec::new(),
            active: None,
            confirmed_active: None,
            mode_request: 0,
            battery: None,
            last_charge_key: None,
            on_battery: false,
            device: None,
            confirmed_limit: None,
            limit_request: 0,
            has_lid: false,
            history_range,
            history: History::empty(history_range, graph::now_unix()),
            history_request: 0,
            history_loaded: false,
            graph_placed: None,
            graph_pointer: None,
        }
    }
}

pub fn page(sender: &Sender<Shown>) -> Box<dyn Page> {
    follow_power_mode(sender);
    follow_battery(sender);
    follow_on_battery(sender);
    follow_device(sender);
    detect_lid_switch(sender);
    Box::new(Power::new(sender, None))
}

impl Page for Power {
    fn showing(&mut self, shown: bool) {
        self.showing = shown;
        if shown {
            self.refresh_history();
        } else {
            self.graph_pointer = None;
            self.history_request += 1;
        }
    }

    fn update_changed(&mut self, ui: &Ui, message: &Shown) -> bool {
        match message {
            Shown::Power(Message::GraphPointer(pointer)) => {
                return self.apply_graph_pointer(*pointer);
            }
            Shown::Power(Message::GraphPlaced(placed)) => {
                let next = Some(*placed);
                if self.graph_placed == next {
                    return false;
                }
                self.graph_placed = next;
                return true;
            }
            _ => {}
        }
        self.update(ui, message);
        true
    }

    fn update(&mut self, _: &Ui, message: &Shown) {
        let Shown::Power(message) = message else {
            return;
        };
        match message {
            Message::Modes { offered, active } => {
                self.mode_request += 1;
                self.offered.clone_from(offered);
                self.active.clone_from(active);
                self.confirmed_active.clone_from(active);
            }
            Message::Battery(battery) => self.on_battery_changed(battery.as_ref()),
            &Message::OnBattery(on_battery) => self.on_battery = on_battery,
            Message::Device(device, health) => self.on_device_changed(device, health),
            &Message::LimitCharging(on) => self.request_limit(on),
            Message::LimitResult { request, applied } if *request == self.limit_request => {
                self.apply_limit_result(*applied);
            }
            &Message::SetMode(mode) => self.request_mode(mode),
            Message::ModeResult { request, applied } if *request == self.mode_request => {
                self.apply_mode_result(applied);
            }
            &Message::LidSwitch(has_lid) => self.has_lid = has_lid,
            &Message::HistoryRange(range) => self.select_history_range(range),
            Message::HistoryLoaded {
                request,
                range,
                history,
            } => self.apply_history(*request, *range, history),
            &Message::GraphPlaced(placed) => self.graph_placed = Some(placed),
            &Message::GraphPointer(pointer) => {
                let _ = self.apply_graph_pointer(pointer);
            }
            Message::LimitResult { .. } | Message::ModeResult { .. } => {}
        }
    }

    fn view(&self, _: &Ui) -> View<Shown> {
        self.view_for(meridian_device::current().handheld())
    }
}

impl Power {
    fn view_for(&self, handheld: bool) -> View<Shown> {
        let mut groups = Vec::new();
        if !self.offered.is_empty() {
            groups.push(self.power_mode_section());
        }
        if let Some(charge) = &self.battery {
            groups.push(
                section(tr!("battery"))
                    .rows(self.battery_rows(charge))
                    .key("battery")
                    .into(),
            );
            groups.push(
                section(tr!("battery-history"))
                    .content(graph::view(
                        &self.history,
                        self.history_range,
                        self.graph_placed,
                        self.graph_pointer,
                    ))
                    .key("battery-history")
                    .into(),
            );
            groups.push(self.low_battery_section());
        }
        groups.push(Self::screen_section(handheld));
        if !handheld {
            groups.push(self.suspend_section());
        }
        groups.push(self.button_or_wake_section(handheld));
        sections(groups).into()
    }
    fn apply_graph_pointer(&mut self, pointer: Option<(f32, f32)>) -> bool {
        let was = graph::hovered_sample(&self.history, self.graph_placed, self.graph_pointer);
        let next = graph::hovered_sample(&self.history, self.graph_placed, pointer);
        self.graph_pointer = pointer;
        was != next
    }
    fn power_mode_section(&self) -> View<Shown> {
        let rows = MODES
            .iter()
            .filter(|(mode, ..)| self.offered.iter().any(|offered| offered == mode))
            .map(|&(mode, title, subtitle)| {
                list_row(tr!(title))
                    .subtitle(tr!(subtitle))
                    .prefix(radio(self.active.as_deref() == Some(mode)))
                    .on_press(Shown::Power(Message::SetMode(mode)))
                    .key(mode)
            });
        section(tr!("power-mode")).rows(rows).key("mode").into()
    }

    fn low_battery_section(&self) -> View<Shown> {
        let mut rows = vec![config::number_choices::<groups::Power>(
            |power| &mut power.low_battery_level,
            "low-battery-level",
            tr!("low-at"),
            tr!("a-notification-warns-of-it"),
            &LOW_LEVELS,
            percentage,
        )];
        if self.offered.iter().any(|mode| mode == "power-saver") {
            rows.push(config::switch::<groups::Power>(
                |power| &mut power.low_battery_power_saver,
                "low-battery-power-saver",
                tr!("power-saver-when-low"),
                tr!("until-the-computer-is-plugged-in"),
            ));
        }
        rows.push(config::number_choices::<groups::Power>(
            |power| &mut power.critical_battery_level,
            "critical-battery-level",
            tr!("critical-at"),
            tr!("a-notification-warns-again"),
            &CRITICAL_LEVELS,
            percentage,
        ));
        section(tr!("low-battery"))
            .description(tr!("while-the-computer-runs-on-its"))
            .rows(rows)
            .key("low")
            .into()
    }

    fn screen_section(handheld: bool) -> View<Shown> {
        let blank_delays: &[u32] = if handheld {
            &[15, 30, 60, 120, 300, 600, 1800, 0]
        } else {
            &[60, 120, 180, 240, 300, 480, 600, 720, 900, 0]
        };
        section(tr!("screen"))
            .rows([config::number_choices::<groups::Power>(
                |power| &mut power.blank_screen_delay,
                "idle-delay",
                tr!("blank-screen-delay"),
                tr!("how-long-without-input-before-the"),
                blank_delays,
                delay,
            )])
            .key("blank")
            .into()
    }

    fn suspend_section(&self) -> View<Shown> {
        let delays = [300u32, 600, 900, 1200, 1800, 2700, 3600, 0];
        let mut rows = Vec::new();
        if self.battery.is_some() {
            rows.push(config::number_choices::<groups::Power>(
                |power| &mut power.idle_suspend_on_battery,
                "idle-suspend-on-battery",
                tr!("on-battery"),
                "",
                &delays,
                delay,
            ));
        }
        rows.push(config::number_choices::<groups::Power>(
            |power| &mut power.idle_suspend_plugged_in,
            "idle-suspend-plugged-in",
            tr!("plugged-in"),
            "",
            &delays,
            delay,
        ));
        section(tr!("automatic-suspend"))
            .description(tr!("how-long-without-input-before-the-2"))
            .rows(rows)
            .key("suspend")
            .into()
    }

    fn button_or_wake_section(&self, handheld: bool) -> View<Shown> {
        // A tablet's button turns the screen off and on.
        if handheld {
            let mut rows = vec![config::switch::<groups::DeviceSettings>(
                |device| &mut device.double_tap_to_wake,
                "double-tap-to-wake",
                tr!("double-tap-to-wake"),
                tr!("two-quick-taps-on-the-dark"),
            )];
            if self.has_lid {
                rows.push(config::switch::<groups::Power>(
                    |power| &mut power.sleep_on_cover_close,
                    "sleep-on-cover-close",
                    tr!("sleep-on-cover-close"),
                    tr!("turn-off-the-screen-when-the-cover-closes"),
                ));
            }
            section("").rows(rows).key("wake").into()
        } else {
            let mut rows = vec![config::choices::<groups::Power, _>(
                |power| &mut power.power_button,
                "power-button",
                tr!("power-button"),
                "",
                vec![
                    (groups::PowerButton::PowerOff, tr!("power-off")),
                    (groups::PowerButton::Suspend, tr!("suspend")),
                ],
            )];
            if self.has_lid {
                rows.push(config::choices::<groups::Power, _>(
                    |power| &mut power.lid_close,
                    "lid-close",
                    tr!("lid-close"),
                    "",
                    vec![
                        (groups::LidClose::Suspend, tr!("suspend")),
                        (groups::LidClose::Lock, tr!("lock")),
                        (groups::LidClose::Nothing, tr!("do-nothing")),
                    ],
                ));
            }
            section("").rows(rows).key("button").into()
        }
    }
    fn request_mode(&mut self, mode: &'static str) {
        // Offered once the service is there.
        if self.active.as_deref() == Some(mode) || self.offered.is_empty() {
            return;
        }
        self.mode_request += 1;
        self.active = Some(mode.to_owned());
        set_mode(
            self.bus.clone(),
            self.sender.clone(),
            self.mode_request,
            mode,
        );
    }

    fn request_limit(&mut self, on: bool) {
        let Some((device, health)) = &mut self.device else {
            return;
        };
        let Some(limit) = &mut health.limit else {
            return;
        };
        self.limit_request += 1;
        limit.0 = on;
        limit_charging(
            self.bus.clone(),
            self.sender.clone(),
            self.limit_request,
            device,
            on,
        );
    }

    fn apply_mode_result(&mut self, applied: &Result<String, Option<String>>) {
        match applied {
            Ok(mode) => self.confirmed_active = Some(mode.clone()),
            Err(Some(actual)) => {
                self.confirmed_active = Some(actual.clone());
                self.active = Some(actual.clone());
            }
            Err(None) => self.active.clone_from(&self.confirmed_active),
        }
    }

    fn apply_limit_result(&mut self, applied: Result<bool, Option<bool>>) {
        match applied {
            Ok(on) => self.confirmed_limit = Some(on),
            Err(actual) => {
                if let Some(actual) = actual {
                    self.confirmed_limit = Some(actual);
                }
                if let (Some(reverted), Some((_, health))) =
                    (actual.or(self.confirmed_limit), &mut self.device)
                    && let Some(limit) = &mut health.limit
                {
                    limit.0 = reverted;
                }
            }
        }
    }

    fn on_battery_changed(&mut self, battery: Option<&Charge>) {
        let next_key = battery.map(|charge| (charge.percentage.round() as i32, charge.state));
        self.battery = battery.cloned();
        if next_key == self.last_charge_key {
            return;
        }
        self.last_charge_key = next_key;
        if self.battery.is_some() {
            self.refresh_history();
        } else {
            self.history_request += 1;
            self.history_loaded = false;
            self.graph_pointer = None;
            self.history = History::empty(self.history_range, graph::now_unix());
        }
    }

    fn on_device_changed(&mut self, device: &str, health: &Health) {
        let path_changed = self
            .device
            .as_ref()
            .is_none_or(|(current, _)| current != device);
        self.limit_request += 1;
        self.confirmed_limit = health.limit.map(|(on, ..)| on);
        self.device = Some((device.to_owned(), health.clone()));
        if path_changed || !self.history_loaded {
            self.refresh_history();
        }
    }

    fn select_history_range(&mut self, range: HistoryRange) {
        if self.history_range == range {
            return;
        }
        self.history_range = range;
        self.graph_pointer = None;
        self.history_loaded = false;
        self.history = History::empty(range, graph::now_unix());
        self.refresh_history();
    }

    fn apply_history(&mut self, request: u64, range: HistoryRange, history: &History) {
        if !self.showing || request != self.history_request || range != self.history_range {
            return;
        }
        self.history = history.clone();
        self.history_loaded = true;
    }

    fn refresh_history(&mut self) {
        if !self.showing {
            return;
        }
        let Some((device, _)) = &self.device else {
            return;
        };
        self.history_request += 1;
        let live = self
            .battery
            .as_ref()
            .map(|charge| (charge.percentage, charge.state));
        fetch_history(
            self.bus.clone(),
            self.sender.clone(),
            self.history_request,
            device,
            self.history_range,
            live,
        );
    }

    fn battery_rows(&self, charge: &Charge) -> Vec<View<Shown>> {
        let mut rows = vec![
            property_row(tr!("charge"), describe_charge(charge, self.on_battery)).key("charge"),
        ];
        if let Some(power_rate) = self.energy_rate_text(charge) {
            rows.push(property_row(tr!("power-rate"), power_rate).key("power-rate"));
        }
        self.append_device_rows(&mut rows);
        Self::append_percentage_rows(&mut rows);
        rows
    }

    fn energy_rate_text(&self, charge: &Charge) -> Option<String> {
        let rate = if charge.energy_rate.is_finite() && charge.energy_rate > MIN_ENERGY_RATE_WATTS {
            charge.energy_rate
        } else {
            self.device
                .as_ref()
                .map_or(0.0, |(_, health)| health.energy_rate)
        };
        describe_energy_rate(rate, charge.state)
    }

    fn append_device_rows(&self, rows: &mut Vec<View<Shown>>) {
        let Some((_, health)) = &self.device else {
            return;
        };
        if health.capacity > 0.0 {
            rows.push(
                property_row(
                    tr!("health"),
                    tr!(
                        "percent-of-what-it-held-new",
                        percent = &format!("{}%", health.capacity.round())
                    ),
                )
                .key("health"),
            );
        }
        if health.cycles > 0 {
            rows.push(property_row(tr!("charge-cycles"), health.cycles.to_string()).key("cycles"));
        }
        if let Some((on, start, end)) = health.limit {
            rows.push(
                switch_row(
                    tr!("limit-charging"),
                    on,
                    Shown::Power(Message::LimitCharging(!on)),
                )
                .subtitle(tr!(
                    "stops-at-end-and-starts-again",
                    end = &format!("{end}%"),
                    start = &format!("{start}%")
                ))
                .key("limit")
                .into(),
            );
        }
    }

    fn append_percentage_rows(rows: &mut Vec<View<Shown>>) {
        rows.push(config::switch::<groups::Panel>(
            |panel| &mut panel.battery_percentage,
            "show-battery-percentage",
            tr!("show-battery-percentage"),
            tr!("in-the-top-bar"),
        ));
        if config::get::<groups::Panel>().battery_percentage {
            rows.push(config::choices::<groups::Panel, _>(
                |panel| &mut panel.battery_percentage_place,
                "battery-percentage-place",
                tr!("percentage"),
                "",
                vec![
                    (
                        groups::BatteryPercentagePlace::Beside,
                        tr!("beside-the-battery"),
                    ),
                    (
                        groups::BatteryPercentagePlace::Inside,
                        tr!("inside-the-battery"),
                    ),
                ],
            ));
        }
    }
}

fn describe_energy_rate(rate: f64, state: u32) -> Option<String> {
    if !rate.is_finite() || rate <= MIN_ENERGY_RATE_WATTS {
        return None;
    }
    let watts = format!("{rate:.1}");
    if state == 1 {
        Some(tr!("watts-charging", watts = &watts))
    } else {
        Some(tr!("watts", watts = &watts))
    }
}

fn describe_charge(charge: &Charge, on_battery: bool) -> String {
    let mut parts = vec![format!("{}%", charge.percentage.round())];
    if let Some((_, state)) = STATES.iter().find(|(state, _)| *state == charge.state) {
        parts.push(tr!(*state));
    }
    let left = match charge.state {
        1 if charge.to_full > 0 => Some(tr!("time-to-full", time = &describe_time(charge.to_full))),
        2 | 6 if on_battery && charge.to_empty > 0 => {
            Some(tr!("time-left", time = &describe_time(charge.to_empty)))
        }
        _ => None,
    };
    parts.extend(left);
    parts.join(" · ")
}

fn describe_time(seconds: i64) -> String {
    let minutes = (seconds + 30) / 60;
    let (hours, minutes) = (minutes / 60, minutes % 60);
    if hours > 0 && minutes == 0 {
        tr!("hours-h", hours = &hours.to_string())
    } else if hours > 0 {
        tr!(
            "hours-h-minutes-min",
            hours = &hours.to_string(),
            minutes = &minutes.to_string()
        )
    } else {
        tr!("minutes-min", minutes = &minutes.to_string())
    }
}

fn percentage(level: u32) -> String {
    format!("{level}%")
}

fn delay(seconds: u32) -> String {
    if seconds == 0 {
        tr!("never")
    } else {
        describe_seconds(seconds)
    }
}

fn follow_power_mode(sender: &Sender<Shown>) {
    let sender = sender.clone();
    bus::watch((PROFILES, PROFILES_PATH, PROFILES), true, move |profiles| {
        let offered: Vec<String> = get::<Vec<Properties>>(profiles, "Profiles")
            .unwrap_or_default()
            .iter()
            .filter_map(|profile| get(profile, "Profile"))
            .collect();
        let active = get(profiles, "ActiveProfile");
        sender.send(Shown::Power(Message::Modes { offered, active }));
    });
}

async fn connection_or_system(bus: Option<zbus::Connection>) -> zbus::Result<zbus::Connection> {
    match bus {
        Some(connection) => Ok(connection),
        None => meridian_loop::bus::system().await,
    }
}

fn set_mode(
    bus: Option<zbus::Connection>,
    sender: Sender<Shown>,
    request: u64,
    mode: &'static str,
) {
    meridian_loop::spawn(async move {
        let applied = apply_mode(bus, mode).await;
        sender.send(Shown::Power(Message::ModeResult { request, applied }));
    });
}

async fn apply_mode(
    bus: Option<zbus::Connection>,
    mode: &'static str,
) -> Result<String, Option<String>> {
    let connection = match connection_or_system(bus).await {
        Ok(connection) => connection,
        Err(error) => {
            tracing::warn!("the power mode was not set to {mode}: {error}");
            return Err(None);
        }
    };
    let set = connection
        .call_method(
            Some(PROFILES),
            PROFILES_PATH,
            Some("org.freedesktop.DBus.Properties"),
            "Set",
            &(PROFILES, "ActiveProfile", owned(mode)),
        )
        .await;
    if let Err(error) = set {
        tracing::warn!("the power mode was not set to {mode}: {error}");
        let properties = bus::properties(&connection, PROFILES, PROFILES_PATH, PROFILES).await;
        return Err(get::<String>(&properties, "ActiveProfile"));
    }
    Ok(mode.to_owned())
}

fn limit_charging(
    bus: Option<zbus::Connection>,
    sender: Sender<Shown>,
    request: u64,
    device: &str,
    on: bool,
) {
    let device = device.to_owned();
    meridian_loop::spawn(async move {
        let applied = apply_limit(bus, &device, on).await;
        sender.send(Shown::Power(Message::LimitResult { request, applied }));
    });
}

async fn apply_limit(
    bus: Option<zbus::Connection>,
    device: &str,
    on: bool,
) -> Result<bool, Option<bool>> {
    let connection = match connection_or_system(bus).await {
        Ok(connection) => connection,
        Err(error) => {
            tracing::warn!("the battery's charge limit was not turned {on}: {error}");
            return Err(None);
        }
    };
    if let Err(error) = ask_limit(&connection, device, on).await {
        tracing::warn!("the battery's charge limit was not turned {on}: {error}");
        let properties = bus::properties(&connection, UPOWER, device, DEVICE).await;
        return Err(get::<bool>(&properties, "ChargeThresholdEnabled"));
    }
    Ok(on)
}

async fn ask_limit(connection: &zbus::Connection, device: &str, on: bool) -> zbus::Result<()> {
    let names = (UPOWER, device, DEVICE);
    meridian_loop::bus::ask_authorized(connection, names, "EnableChargeThreshold", &(on,)).await
}

fn follow_device(sender: &Sender<Shown>) {
    let sender = sender.clone();
    meridian_loop::spawn(async move {
        let Ok(connection) = meridian_loop::bus::system().await else {
            return;
        };
        // Not started for the asking: without it there is no battery.
        if !connection
            .call_method(
                Some("org.freedesktop.DBus"),
                "/org/freedesktop/DBus",
                Some("org.freedesktop.DBus"),
                "NameHasOwner",
                &(UPOWER,),
            )
            .await
            .and_then(|reply| reply.body().deserialize::<(bool,)>())
            .is_ok_and(|(owned,)| owned)
        {
            return;
        }
        let Ok((paths,)) = connection
            .call_method(
                Some(UPOWER),
                UPOWER_PATH,
                Some(UPOWER),
                "EnumerateDevices",
                &(),
            )
            .await
            .and_then(|reply| reply.body().deserialize::<(Vec<OwnedObjectPath>,)>())
        else {
            return;
        };
        for path in paths {
            let device = bus::properties(&connection, UPOWER, path.as_str(), DEVICE).await;
            let battery = get::<u32>(&device, "Type") == Some(BATTERY)
                && get::<bool>(&device, "PowerSupply") == Some(true);
            if !battery {
                continue;
            }
            let (sender, path) = (sender.clone(), path.to_string());
            let at = path.clone();
            bus::watch((UPOWER, &at, DEVICE), false, move |device| {
                if device.is_empty() {
                    return;
                }
                let percent = |name| get::<u32>(device, name).unwrap_or_default();
                let limit = get::<bool>(device, "ChargeThresholdSupported")
                    .filter(|&supported| supported)
                    .map(|_| {
                        (
                            get(device, "ChargeThresholdEnabled").unwrap_or(false),
                            percent("ChargeStartThreshold"),
                            percent("ChargeEndThreshold"),
                        )
                    });
                let health = Health {
                    capacity: get(device, "Capacity").unwrap_or_default(),
                    cycles: get(device, "ChargeCycles").unwrap_or_default(),
                    energy_rate: get(device, "EnergyRate").unwrap_or_default(),
                    limit,
                };
                sender.send(Shown::Power(Message::Device(path.clone(), health)));
            });
            return;
        }
    });
}

fn follow_battery(sender: &Sender<Shown>) {
    let sender = sender.clone();
    bus::watch(
        (
            UPOWER,
            "/org/freedesktop/UPower/devices/DisplayDevice",
            DEVICE,
        ),
        false,
        move |battery| {
            let present = get(battery, "IsPresent").unwrap_or(false);
            let charge = present.then(|| Charge {
                percentage: get(battery, "Percentage").unwrap_or_default(),
                state: get(battery, "State").unwrap_or_default(),
                to_empty: get(battery, "TimeToEmpty").unwrap_or_default(),
                to_full: get(battery, "TimeToFull").unwrap_or_default(),
                energy_rate: get(battery, "EnergyRate").unwrap_or_default(),
            });
            sender.send(Shown::Power(Message::Battery(charge)));
        },
    );
}

fn fetch_history(
    bus: Option<zbus::Connection>,
    sender: Sender<Shown>,
    request: u64,
    device: &str,
    range: HistoryRange,
    live: Option<(f64, u32)>,
) {
    let device = device.to_owned();
    meridian_loop::spawn(async move {
        let raw = query_history(bus, &device, range).await;
        let now = graph::now_unix();
        let history = match raw {
            Some(samples) => graph::sanitize(samples, range, now, live),
            None => History::empty(range, now),
        };
        sender.send(Shown::Power(Message::HistoryLoaded {
            request,
            range,
            history,
        }));
    });
}

async fn query_history(
    bus: Option<zbus::Connection>,
    device: &str,
    range: HistoryRange,
) -> Option<Vec<(u32, f64, u32)>> {
    let connection = connection_or_system(bus).await.ok()?;
    let timespan = u32::try_from(range.query_timespan_secs()).unwrap_or(u32::MAX);
    let reply = connection
        .call_method(
            Some(UPOWER),
            device,
            Some(DEVICE),
            "GetHistory",
            &("charge", timespan, range.query_resolution()),
        )
        .await
        .inspect_err(|error| tracing::debug!("battery history unavailable for {device}: {error}"))
        .ok()?;
    reply
        .body()
        .deserialize::<(Vec<(u32, f64, u32)>,)>()
        .inspect_err(|error| tracing::debug!("invalid battery history from {device}: {error}"))
        .ok()
        .map(|(samples,)| samples)
}

fn follow_on_battery(sender: &Sender<Shown>) {
    let sender = sender.clone();
    bus::watch((UPOWER, UPOWER_PATH, UPOWER), false, move |upower| {
        let on_battery = get(upower, "OnBattery").unwrap_or(false);
        sender.send(Shown::Power(Message::OnBattery(on_battery)));
    });
}

#[derive(serde::Deserialize)]
struct InputDevices {
    devices: Vec<InputDevice>,
}

#[derive(serde::Deserialize)]
struct InputDevice {
    kinds: Vec<String>,
}

fn detect_lid_switch(sender: &Sender<Shown>) {
    let sender = sender.clone();
    meridian_loop::spawn(async move {
        let has_lid = match meridian_control::ask_json::<InputDevices>(&["input"]).await {
            Ok(listed) => listed
                .devices
                .iter()
                .any(|device| device.kinds.iter().any(|kind| kind == "lid")),
            Err(_) => {
                meridian_loop::off_thread(|| sysfs_has_lid_switch_in(Path::new("/sys/class/input")))
                    .await
                    .unwrap_or(false)
            }
        };
        sender.send(Shown::Power(Message::LidSwitch(has_lid)));
    });
}

fn sysfs_has_lid_switch_in(input_dir: &Path) -> bool {
    let Ok(entries) = fs::read_dir(input_dir) else {
        return false;
    };
    entries.flatten().any(|entry| {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            return false;
        };
        if !name.starts_with("event") {
            return false;
        }
        fs::read_to_string(entry.path().join("device/capabilities/sw"))
            .is_ok_and(|caps| has_sw_lid_capability(&caps))
    })
}

fn has_sw_lid_capability(capabilities_sw: &str) -> bool {
    capabilities_sw
        .split_whitespace()
        .last()
        .and_then(|word| u64::from_str_radix(word, 16).ok())
        .is_some_and(|bits| bits & 1 != 0)
}

#[cfg(test)]
mod tests {
    use meridian_toolkit::{App, Body, Context, Page as ToolkitPage, testing::AppDriver};

    use super::*;

    struct PowerHarness {
        page: Power,
        ui: Ui,
        ignore_results: bool,
    }

    impl App for PowerHarness {
        type Message = Shown;

        fn update(&mut self, message: Self::Message) {
            if let Shown::Show(ref name) = message {
                self.page.showing(name == "power");
                return;
            }
            if self.ignore_results
                && matches!(
                    message,
                    Shown::Power(Message::ModeResult { .. } | Message::LimitResult { .. })
                )
            {
                return;
            }
            self.page.update(&self.ui, &message);
        }

        fn body(&self, _cx: &Context) -> Body<Self::Message> {
            Body::page(ToolkitPage::new(self.page.view(&self.ui)))
        }
    }

    fn held_at_its_limit() -> Charge {
        Charge {
            percentage: 81.0,
            state: 2,
            to_empty: 7_948_800,
            to_full: 0,
            energy_rate: 0.0,
        }
    }

    #[test]
    fn the_time_left_is_told_while_the_computer_runs_on_the_battery() {
        assert_eq!(
            describe_charge(&held_at_its_limit(), true),
            "81% · Discharging · 2208 h left"
        );
        assert_eq!(describe_time(5_400), "1 h 30 min");
    }

    #[test]
    fn no_time_left_is_told_while_plugged_in() {
        assert_eq!(
            describe_charge(&held_at_its_limit(), false),
            "81% · Discharging"
        );
    }

    struct FakeProfiles {
        active: String,
        reject: bool,
    }

    #[zbus::interface(name = "org.freedesktop.UPower.PowerProfiles")]
    impl FakeProfiles {
        #[zbus(property)]
        fn active_profile(&self) -> String {
            self.active.clone()
        }

        #[zbus(property)]
        fn set_active_profile(&mut self, profile: String) -> zbus::fdo::Result<()> {
            if self.reject {
                return Err(zbus::fdo::Error::AccessDenied("denied".to_owned()));
            }
            self.active = profile;
            Ok(())
        }
    }

    struct FakeBattery {
        limit_enabled: bool,
        reject: bool,
        history: Vec<(u32, f64, u32)>,
        history_calls: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    }

    #[zbus::interface(name = "org.freedesktop.UPower.Device")]
    impl FakeBattery {
        #[zbus(property)]
        fn charge_threshold_enabled(&self) -> bool {
            self.limit_enabled
        }

        fn enable_charge_threshold(&mut self, enabled: bool) -> zbus::fdo::Result<()> {
            if self.reject {
                return Err(zbus::fdo::Error::AccessDenied("polkit canceled".to_owned()));
            }
            self.limit_enabled = enabled;
            Ok(())
        }

        fn get_history(
            &self,
            kind: &str,
            timespan: u32,
            resolution: u32,
        ) -> zbus::fdo::Result<Vec<(u32, f64, u32)>> {
            if kind != "charge" || timespan == 0 || resolution == 0 {
                return Err(zbus::fdo::Error::InvalidArgs(
                    "invalid history query".to_owned(),
                ));
            }
            self.history_calls
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(self.history.clone())
        }
    }

    fn fake_power_bus(
        device_path: &str,
        active: &str,
        limit_enabled: bool,
    ) -> (
        tempfile::TempDir,
        meridian_testing::Bus,
        zbus::Connection,
        zbus::Connection,
    ) {
        let (dir, bus, server, client, _) =
            fake_power_bus_with_history(device_path, active, limit_enabled, Vec::new());
        (dir, bus, server, client)
    }

    fn fake_power_bus_with_history(
        device_path: &str,
        active: &str,
        limit_enabled: bool,
        history: Vec<(u32, f64, u32)>,
    ) -> (
        tempfile::TempDir,
        meridian_testing::Bus,
        zbus::Connection,
        zbus::Connection,
        std::sync::Arc<std::sync::atomic::AtomicUsize>,
    ) {
        let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let dir = tempfile::tempdir().expect("tempdir");
        let bus = meridian_testing::Bus::start(dir.path());
        let (server, client) = zbus::block_on(async {
            let server = zbus::connection::Builder::address(bus.address())
                .expect("server address")
                .serve_at(
                    PROFILES_PATH,
                    FakeProfiles {
                        active: active.to_owned(),
                        reject: true,
                    },
                )
                .expect("serve profiles")
                .serve_at(
                    device_path,
                    FakeBattery {
                        limit_enabled,
                        reject: true,
                        history,
                        history_calls: std::sync::Arc::clone(&calls),
                    },
                )
                .expect("serve battery")
                .name(PROFILES)
                .expect("profiles bus name")
                .name(UPOWER)
                .expect("upower bus name")
                .build()
                .await
                .expect("server connection");
            let client = zbus::connection::Builder::address(bus.address())
                .expect("client address")
                .build()
                .await
                .expect("client connection");
            (server, client)
        });
        (dir, bus, server, client, calls)
    }

    #[test]
    fn failed_set_mode_reverts_optimistic_active_mode() {
        let mut app = AppDriver::new(|sender| PowerHarness {
            page: Power::new(&sender, None),
            ui: Ui::default(),
            ignore_results: false,
        });
        app.send(Shown::Power(Message::Modes {
            offered: vec![
                "performance".to_owned(),
                "balanced".to_owned(),
                "power-saver".to_owned(),
            ],
            active: Some("balanced".to_owned()),
        }));
        app.send(Shown::Power(Message::SetMode("invalid-test-mode")));
        app.run_until("active power mode reverted", |driver| {
            driver.with(|harness| harness.page.active.as_deref() == Some("balanced"))
        });
    }

    #[test]
    fn failed_limit_charging_reverts_optimistic_switch() {
        let mut app = AppDriver::new(|sender| PowerHarness {
            page: Power::new(&sender, None),
            ui: Ui::default(),
            ignore_results: false,
        });
        app.send(Shown::Power(Message::Device(
            "/org/freedesktop/UPower/devices/battery_TEST_NONEXISTENT".to_owned(),
            Health {
                capacity: 95.0,
                cycles: 10,
                energy_rate: 0.0,
                limit: Some((false, 75, 80)),
            },
        )));
        app.send(Shown::Power(Message::LimitCharging(true)));
        app.run_until("charge limit reverted", |driver| {
            driver.with(|harness| {
                harness
                    .page
                    .device
                    .as_ref()
                    .and_then(|(_, health)| health.limit)
                    .is_some_and(|(on, ..)| !on)
            })
        });
    }

    #[test]
    fn rejected_dbus_calls_requery_actual_daemon_state() {
        let device_path = "/org/freedesktop/UPower/devices/battery_BAT0";
        let (dir, bus, server, client) = fake_power_bus(device_path, "power-saver", false);
        let mut app = AppDriver::new(|sender| PowerHarness {
            page: Power::new(&sender, Some(client)),
            ui: Ui::default(),
            ignore_results: false,
        });
        app.send(Shown::Power(Message::Modes {
            offered: vec![
                "performance".to_owned(),
                "balanced".to_owned(),
                "power-saver".to_owned(),
            ],
            active: Some("balanced".to_owned()),
        }));
        app.send(Shown::Power(Message::SetMode("performance")));
        app.run_until("active mode synced from daemon", |driver| {
            driver.with(|harness| harness.page.active.as_deref() == Some("power-saver"))
        });

        app.send(Shown::Power(Message::Device(
            device_path.to_owned(),
            Health {
                capacity: 98.0,
                cycles: 12,
                energy_rate: 0.0,
                limit: Some((false, 75, 80)),
            },
        )));
        app.send(Shown::Power(Message::LimitCharging(true)));
        app.run_until("charge limit synced from daemon", |driver| {
            driver.with(|harness| {
                harness
                    .page
                    .device
                    .as_ref()
                    .and_then(|(_, health)| health.limit)
                    .is_some_and(|(on, ..)| !on)
            })
        });
        drop((server, bus, dir));
    }

    #[test]
    fn stale_mode_failure_does_not_overwrite_newer_choice() {
        let (dir, bus, server, client) = fake_power_bus(
            "/org/freedesktop/UPower/devices/battery_BAT0",
            "balanced",
            false,
        );
        let mut app = AppDriver::new(|sender| PowerHarness {
            page: Power::new(&sender, Some(client)),
            ui: Ui::default(),
            ignore_results: true,
        });
        app.send(Shown::Power(Message::Modes {
            offered: vec![
                "performance".to_owned(),
                "balanced".to_owned(),
                "power-saver".to_owned(),
            ],
            active: Some("balanced".to_owned()),
        }));
        app.send(Shown::Power(Message::SetMode("performance")));
        let first = app.with(|harness| harness.page.mode_request);
        app.send(Shown::Power(Message::SetMode("power-saver")));
        let second = app.with(|harness| harness.page.mode_request);

        let ui = Ui::default();
        let stale = Shown::Power(Message::ModeResult {
            request: first,
            applied: Err(Some("balanced".to_owned())),
        });
        let latest = Shown::Power(Message::ModeResult {
            request: second,
            applied: Err(None),
        });
        app.with(|harness| assert_eq!(harness.page.active.as_deref(), Some("power-saver")));
        // Deliver out-of-order results directly so the background fake bus cannot race.
        let mut page = app.with(|harness| harness.page.clone());
        page.update(&ui, &stale);
        assert_eq!(page.active.as_deref(), Some("power-saver"));
        page.update(&ui, &latest);
        assert_eq!(page.active.as_deref(), Some("balanced"));
        drop((server, bus, dir));
    }

    #[test]
    fn stale_limit_failure_does_not_overwrite_newer_choice() {
        let (dir, bus, server, client) = fake_power_bus(
            "/org/freedesktop/UPower/devices/battery_BAT0",
            "balanced",
            false,
        );
        let mut app = AppDriver::new(|sender| PowerHarness {
            page: Power::new(&sender, Some(client)),
            ui: Ui::default(),
            ignore_results: true,
        });
        app.send(Shown::Power(Message::Device(
            "/org/freedesktop/UPower/devices/battery_BAT0".to_owned(),
            Health {
                capacity: 95.0,
                cycles: 10,
                energy_rate: 0.0,
                limit: Some((false, 75, 80)),
            },
        )));
        app.send(Shown::Power(Message::LimitCharging(true)));
        let first = app.with(|harness| harness.page.limit_request);
        app.send(Shown::Power(Message::LimitCharging(false)));
        let second = app.with(|harness| harness.page.limit_request);

        let ui = Ui::default();
        let mut page = app.with(|harness| harness.page.clone());
        page.update(
            &ui,
            &Shown::Power(Message::LimitResult {
                request: first,
                applied: Err(Some(true)),
            }),
        );
        assert_eq!(
            page.device.as_ref().and_then(|(_, health)| health.limit),
            Some((false, 75, 80))
        );
        page.update(
            &ui,
            &Shown::Power(Message::LimitResult {
                request: second,
                applied: Ok(false),
            }),
        );
        assert_eq!(page.confirmed_limit, Some(false));
        page.update(
            &ui,
            &Shown::Power(Message::LimitResult {
                request: second,
                applied: Err(Some(true)),
            }),
        );
        assert_eq!(
            page.device.as_ref().and_then(|(_, health)| health.limit),
            Some((true, 75, 80))
        );
        drop((server, bus, dir));
    }

    #[test]
    fn sw_lid_capability_matches_bit_zero_of_lowest_word() {
        assert!(has_sw_lid_capability("1\n"));
        assert!(has_sw_lid_capability("3"));
        assert!(has_sw_lid_capability("10 1"));
        assert!(!has_sw_lid_capability("0"));
        assert!(!has_sw_lid_capability("2"));
        assert!(!has_sw_lid_capability("10 0"));
        assert!(!has_sw_lid_capability(""));
        assert!(!has_sw_lid_capability("not-hex"));
    }

    #[test]
    fn sysfs_lid_scanner_checks_event_devices() {
        let dir = tempfile::tempdir().expect("tempdir");
        let tablet_mode = dir.path().join("event2/device/capabilities");
        fs::create_dir_all(&tablet_mode).expect("tablet mode dir");
        fs::write(tablet_mode.join("sw"), "2\n").expect("write tablet mode");
        assert!(!sysfs_has_lid_switch_in(dir.path()));

        let lid = dir.path().join("event3/device/capabilities");
        fs::create_dir_all(&lid).expect("lid dir");
        fs::write(lid.join("sw"), "1\n").expect("write lid");
        assert!(sysfs_has_lid_switch_in(dir.path()));
    }

    struct DevicePowerHarness {
        page: Power,
        ui: Ui,
        handheld: bool,
    }

    impl App for DevicePowerHarness {
        type Message = Shown;

        fn update(&mut self, message: Self::Message) {
            self.page.update(&self.ui, &message);
        }

        fn body(&self, _cx: &Context) -> Body<Self::Message> {
            Body::page(ToolkitPage::new(self.page.view_for(self.handheld)))
        }
    }

    #[test]
    fn automatic_suspend_section_is_hidden_on_handhelds_and_shown_on_desktop() {
        let desktop = AppDriver::new(|sender| DevicePowerHarness {
            page: Power::new(&sender, None),
            ui: Ui::default(),
            handheld: false,
        });
        assert!(desktop.shows(&tr!("automatic-suspend")));
        assert!(desktop.shows(&tr!("plugged-in")));
        assert!(desktop.shows(&tr!("power-button")));
        assert!(!desktop.shows(&tr!("double-tap-to-wake")));

        let handheld = AppDriver::new(|sender| DevicePowerHarness {
            page: Power::new(&sender, None),
            ui: Ui::default(),
            handheld: true,
        });
        assert!(!handheld.shows(&tr!("automatic-suspend")));
        assert!(!handheld.shows(&tr!("plugged-in")));
        assert!(!handheld.shows(&tr!("power-button")));
        assert!(handheld.shows(&tr!("double-tap-to-wake")));
    }

    #[test]
    fn lid_and_cover_rows_follow_device_kind_and_switch_presence() {
        let lid_label = tr!("lid-close");
        let cover_label = tr!("sleep-on-cover-close");
        let power_button = tr!("power-button");
        let double_tap = tr!("double-tap-to-wake");

        let mut laptop = AppDriver::new(|sender| DevicePowerHarness {
            page: Power::new(&sender, None),
            ui: Ui::default(),
            handheld: false,
        });
        assert!(laptop.shows(&power_button));
        assert!(!laptop.shows(&lid_label));
        assert!(!laptop.shows(&cover_label));

        laptop.send(Shown::Power(Message::LidSwitch(true)));
        assert!(laptop.shows(&lid_label));
        assert!(!laptop.shows(&cover_label));

        let mut tablet = AppDriver::new(|sender| DevicePowerHarness {
            page: Power::new(&sender, None),
            ui: Ui::default(),
            handheld: true,
        });
        assert!(tablet.shows(&double_tap));
        assert!(!tablet.shows(&lid_label));
        assert!(!tablet.shows(&cover_label));

        tablet.send(Shown::Power(Message::LidSwitch(true)));
        assert!(tablet.shows(&cover_label));
        assert!(!tablet.shows(&lid_label));
    }

    #[test]
    fn energy_rate_formatting_guards_bounds_and_charging_sign() {
        assert_eq!(describe_energy_rate(4.24, 2).as_deref(), Some("4.2 W"));
        assert_eq!(describe_energy_rate(18.5, 1).as_deref(), Some("+18.5 W"));
        assert_eq!(describe_energy_rate(0.0, 2), None);
        assert_eq!(describe_energy_rate(0.05, 2), None);
        assert_eq!(describe_energy_rate(-1.2, 2), None);
        assert_eq!(describe_energy_rate(f64::NAN, 1), None);
        assert_eq!(describe_energy_rate(f64::INFINITY, 2), None);
    }

    #[test]
    fn history_fetches_lazily_while_showing_and_ignores_stale_replies() {
        let device_path = "/org/freedesktop/UPower/devices/battery_BAT0";
        let now = u32::try_from(graph::now_unix()).unwrap_or(1_000_000);
        let samples = vec![(now - 3_600, 62.0, 2), (now - 1_800, 74.0, 1)];
        let (dir, bus, server, client, calls) =
            fake_power_bus_with_history(device_path, "balanced", false, samples);

        let mut app = AppDriver::new(|sender| PowerHarness {
            page: Power::new(&sender, Some(client)),
            ui: Ui::default(),
            ignore_results: false,
        });
        app.send(Shown::Power(Message::Device(
            device_path.to_owned(),
            Health {
                capacity: 95.0,
                cycles: 10,
                energy_rate: 6.4,
                limit: None,
            },
        )));
        app.send(Shown::Power(Message::Battery(Some(Charge {
            percentage: 74.0,
            state: 1,
            to_empty: 0,
            to_full: 1_800,
            energy_rate: 18.5,
        }))));
        // Page is not active yet: no GetHistory D-Bus query is issued.
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 0);

        app.send(Shown::Show("power".to_owned()));
        app.run_until("history loaded while showing", |driver| {
            driver.with(|harness| harness.page.history.has_data())
        });
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert!(app.shows("Battery History"));
        assert!(app.shows("+18.5 W"));
        assert!(!app.shows("Not enough history yet"));

        let previous_request = app.with(|harness| harness.page.history_request);
        app.send(Shown::Power(Message::HistoryRange(HistoryRange::Week)));
        app.run_until("week range loaded", |driver| {
            driver.with(|harness| {
                harness.page.history_range == HistoryRange::Week && harness.page.history_loaded
            })
        });
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 2);

        // Stale reply from an older request must not overwrite active history.
        let stale_empty = History::empty(HistoryRange::Week, u64::from(now));
        app.send(Shown::Power(Message::HistoryLoaded {
            request: previous_request,
            range: HistoryRange::Week,
            history: stale_empty,
        }));
        assert!(app.with(|harness| harness.page.history.has_data()));

        // Switching away stops further fetches on battery updates.
        app.send(Shown::Show("other".to_owned()));
        app.send(Shown::Power(Message::Battery(Some(Charge {
            percentage: 75.0,
            state: 1,
            to_empty: 0,
            to_full: 1_700,
            energy_rate: 18.5,
        }))));
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 2);
        drop((server, bus, dir));
    }

    #[test]
    fn battery_graph_renders_empty_state_with_battery_and_hides_without_battery() {
        let mut app = AppDriver::new(|sender| PowerHarness {
            page: Power::new(&sender, None),
            ui: Ui::default(),
            ignore_results: false,
        });
        // Desktop without a battery hides the history section cleanly.
        assert!(!app.shows("Battery History"));
        assert!(!app.shows("Power Rate"));

        app.send(Shown::Power(Message::Battery(Some(Charge {
            percentage: 55.0,
            state: 2,
            to_empty: 7_200,
            to_full: 0,
            energy_rate: 0.0,
        }))));
        assert!(app.shows("Battery History"));
        assert!(app.shows("24 Hours"));
        assert!(app.shows("7 Days"));
        assert!(app.shows("Not enough history yet"));
        assert!(!app.shows("Power Rate"));

        app.send(Shown::Power(Message::Battery(Some(Charge {
            percentage: 54.0,
            state: 2,
            to_empty: 7_100,
            to_full: 0,
            energy_rate: 4.2,
        }))));
        assert!(app.shows("Power Rate"));
        assert!(app.shows("4.2 W"));
        assert!(app.shows("Now"));

        // Switching to 7 Days without a physical device updates the x-axis immediately.
        app.send(Shown::Power(Message::HistoryRange(HistoryRange::Week)));
        assert!(app.shows("Today"));
        assert!(!app.shows("Now"));
    }

    #[test]
    fn failed_history_fetch_clears_stale_range_data() {
        let now = graph::now_unix();
        let day_history = graph::sanitize(
            vec![
                (u32::try_from(now - 3_600).unwrap_or(100), 65.0, 2),
                (u32::try_from(now - 1_800).unwrap_or(200), 75.0, 1),
            ],
            HistoryRange::Day,
            now,
            None,
        );
        let mut app = AppDriver::new(|sender| PowerHarness {
            page: Power::new(&sender, None),
            ui: Ui::default(),
            ignore_results: false,
        });
        app.send(Shown::Show("power".to_owned()));
        app.send(Shown::Power(Message::Device(
            "/org/freedesktop/UPower/devices/battery_TEST_NONEXISTENT".to_owned(),
            Health {
                capacity: 95.0,
                cycles: 10,
                energy_rate: 0.0,
                limit: None,
            },
        )));
        app.send(Shown::Power(Message::Battery(Some(Charge {
            percentage: 75.0,
            state: 1,
            to_empty: 0,
            to_full: 1_800,
            energy_rate: 0.0,
        }))));
        let request = app.with(|harness| harness.page.history_request);
        app.send(Shown::Power(Message::HistoryLoaded {
            request,
            range: HistoryRange::Day,
            history: day_history,
        }));
        assert!(app.with(|harness| harness.page.history.has_data()));

        // Switching to 7 Days against a nonexistent device resolves to empty week history.
        app.send(Shown::Power(Message::HistoryRange(HistoryRange::Week)));
        app.run_until("failed week fetch resolves to empty history", |driver| {
            driver.with(|harness| {
                harness.page.history_range == HistoryRange::Week && harness.page.history_loaded
            })
        });
        assert!(!app.with(|harness| harness.page.history.has_data()));
        assert!(app.shows("Not enough history yet"));
        assert!(app.shows("Today"));
    }

    #[test]
    fn graph_pointer_skips_redraw_when_hovered_sample_is_unchanged() {
        let now = 100_000;
        let history = graph::sanitize(
            vec![(13_600, 20.0, 2), (56_800, 60.0, 1), (100_000, 95.0, 2)],
            HistoryRange::Day,
            now,
            None,
        );
        let driver = AppDriver::new(|sender| PowerHarness {
            page: Power::new(&sender, None),
            ui: Ui::default(),
            ignore_results: false,
        });
        let ui = Ui::default();
        let mut page = Power::new(&driver.sender(), None);
        page.history = history;

        let rect = Placed {
            x: 100.0,
            y: 20.0,
            width: 400.0,
            height: 140.0,
        };
        assert!(page.update_changed(&ui, &Shown::Power(Message::GraphPlaced(rect))));
        assert!(!page.update_changed(&ui, &Shown::Power(Message::GraphPlaced(rect))));

        // Outside the plot area while already None triggers no rebuild.
        assert!(!page.update_changed(&ui, &Shown::Power(Message::GraphPointer(None))));
        assert!(!page.update_changed(
            &ui,
            &Shown::Power(Message::GraphPointer(Some((50.0, 80.0))))
        ));
        assert!(!page.update_changed(
            &ui,
            &Shown::Power(Message::GraphPointer(Some((300.0, 5.0))))
        ));

        // Entering the middle sample bucket triggers one rebuild; jitter inside it does not.
        assert!(page.update_changed(
            &ui,
            &Shown::Power(Message::GraphPointer(Some((300.0, 80.0))))
        ));
        assert!(!page.update_changed(
            &ui,
            &Shown::Power(Message::GraphPointer(Some((305.0, 92.0))))
        ));

        // Crossing into the newest sample bucket triggers a rebuild; jitter inside it does not.
        assert!(page.update_changed(
            &ui,
            &Shown::Power(Message::GraphPointer(Some((490.0, 80.0))))
        ));
        assert!(!page.update_changed(
            &ui,
            &Shown::Power(Message::GraphPointer(Some((495.0, 82.0))))
        ));

        // Leaving the plot clears the hovered sample once; repeated None does not rebuild.
        assert!(page.update_changed(&ui, &Shown::Power(Message::GraphPointer(None))));
        assert!(!page.update_changed(&ui, &Shown::Power(Message::GraphPointer(None))));
    }

    #[test]
    fn power_omits_daemon_backed_controls_when_ppd_and_upower_are_absent() {
        let mut app = AppDriver::with_size(800.0, 900.0, |sender| PowerHarness {
            page: Power::new(&sender, None),
            ui: Ui::default(),
            ignore_results: false,
        });
        assert!(!app.shows("Power Mode"));
        assert!(!app.shows("Battery"));
        assert!(!app.shows("Power Saver When Low"));
        assert!(app.shows("Blank Screen Delay"));

        // Battery without power-profiles-daemon shows low-battery thresholds without power saver.
        app.send(Shown::Power(Message::Battery(Some(Charge {
            percentage: 60.0,
            state: 2,
            to_empty: 3600,
            to_full: 0,
            energy_rate: 0.0,
        }))));
        assert!(app.shows("Low At"));
        assert!(app.shows("Critical At"));
        assert!(!app.shows("Power Saver When Low"));

        // Adding power-saver profile restores the Power Saver When Low control.
        app.send(Shown::Power(Message::Modes {
            offered: vec!["power-saver".to_owned(), "balanced".to_owned()],
            active: Some("balanced".to_owned()),
        }));
        assert!(app.shows("Power Mode"));
        assert!(app.shows("Power Saver When Low"));
    }
}
