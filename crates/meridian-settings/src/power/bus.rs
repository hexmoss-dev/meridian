//! Asynchronous D-Bus and control-socket readers and watchers for Power.

use std::{fs, path::Path, rc::Rc};

use futures_util::{
    Stream, StreamExt,
    future::{join, join_all, join3},
};
use meridian_services::upower::{
    DEVICE, PATH as UPOWER_PATH, PROFILES, PROFILES_PATH, SERVICE as UPOWER,
};
use meridian_toolkit::Sender;
use zbus::OwnedObjectPath;

use super::{
    BATTERY, Charge, Health, Message,
    graph::{self, History, HistoryRange},
};
use crate::{
    bus::{self, Properties, get, owned},
    window::Message as Shown,
};

const DISPLAY_DEVICE: &str = "/org/freedesktop/UPower/devices/DisplayDevice";

/// Atomic initial snapshot of `UPower` battery state, device health, and history.
#[derive(Clone, Debug, Default)]
pub struct UpowerSnapshot {
    pub battery: Option<Charge>,
    pub on_battery: bool,
    pub device: Option<(String, Health)>,
    pub history: Option<History>,
}

/// Atomic initial snapshot of power profiles, battery state, history, and lid switch.
#[derive(Clone, Debug)]
pub struct Snapshot {
    pub offered: Vec<String>,
    pub active: Option<String>,
    pub battery: Option<Charge>,
    pub on_battery: bool,
    pub device: Option<(String, Health)>,
    pub history: Option<History>,
    pub has_lid: bool,
    pub profiles_watched: bool,
    pub upower_watched: bool,
}

#[derive(serde::Deserialize)]
struct InputDevices {
    devices: Vec<InputDevice>,
}

#[derive(serde::Deserialize)]
struct InputDevice {
    kinds: Vec<String>,
}

pub(crate) async fn detect_lid_switch_value() -> bool {
    match meridian_control::ask_json::<InputDevices>(&["input"]).await {
        Ok(listed) => listed
            .devices
            .iter()
            .any(|device| device.kinds.iter().any(|kind| kind == "lid")),
        Err(_) => {
            meridian_loop::off_thread(|| sysfs_has_lid_switch_in(Path::new("/sys/class/input")))
                .await
                .unwrap_or(false)
        }
    }
}

pub(crate) fn sysfs_has_lid_switch_in(input_dir: &Path) -> bool {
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

pub(crate) fn has_sw_lid_capability(capabilities_sw: &str) -> bool {
    capabilities_sw
        .split_whitespace()
        .last()
        .and_then(|word| u64::from_str_radix(word, 16).ok())
        .is_some_and(|bits| bits & 1 != 0)
}

fn parse_modes(profiles: &Properties) -> (Vec<String>, Option<String>) {
    let offered: Vec<String> = get::<Vec<Properties>>(profiles, "Profiles")
        .unwrap_or_default()
        .iter()
        .filter_map(|profile| get(profile, "Profile"))
        .collect();
    let active = get(profiles, "ActiveProfile");
    (offered, active)
}

fn parse_charge(battery: &Properties) -> Option<Charge> {
    let present = get(battery, "IsPresent").unwrap_or(false);
    present.then(|| Charge {
        percentage: get(battery, "Percentage").unwrap_or_default(),
        state: get(battery, "State").unwrap_or_default(),
        to_empty: get(battery, "TimeToEmpty").unwrap_or_default(),
        to_full: get(battery, "TimeToFull").unwrap_or_default(),
        energy_rate: get(battery, "EnergyRate").unwrap_or_default(),
    })
}

fn parse_health(device: &Properties) -> Option<Health> {
    if device.is_empty() {
        return None;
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
    Some(Health {
        capacity: get(device, "Capacity").unwrap_or_default(),
        cycles: get(device, "ChargeCycles").unwrap_or_default(),
        energy_rate: get(device, "EnergyRate").unwrap_or_default(),
        limit,
    })
}

type PropStream = std::pin::Pin<Box<dyn Stream<Item = Properties>>>;

async fn watch_initial(
    connection: &zbus::Connection,
    names: (&str, &str, &str),
    start: bool,
) -> Option<(Properties, PropStream)> {
    let stream = meridian_loop::bus::watch_properties(connection, names, start)
        .await
        .inspect_err(|error| tracing::warn!("{} of {} is not followed: {error}", names.2, names.0))
        .ok()?;
    let mut stream: PropStream = Box::pin(stream);
    let initial = stream.next().await.unwrap_or_default();
    Some((initial, stream))
}

async fn find_battery_device(
    connection: &zbus::Connection,
) -> Option<(String, Health, PropStream, Option<Vec<(u32, f64, u32)>>)> {
    let (paths,) = connection
        .call_method(
            Some(UPOWER),
            UPOWER_PATH,
            Some(UPOWER),
            "EnumerateDevices",
            &(),
        )
        .await
        .and_then(|reply| reply.body().deserialize::<(Vec<OwnedObjectPath>,)>())
        .ok()?;
    let inspected = join_all(paths.into_iter().map(|path| async move {
        let props = bus::properties(connection, UPOWER, path.as_str(), DEVICE).await;
        (path, props)
    }))
    .await;
    let found_path = inspected.into_iter().find_map(|(path, device)| {
        let is_battery = get::<u32>(&device, "Type") == Some(BATTERY)
            && get::<bool>(&device, "PowerSupply") == Some(true);
        is_battery.then(|| path.to_string())
    })?;
    let (watched, raw_history) = join(
        watch_initial(connection, (UPOWER, &found_path, DEVICE), false),
        query_history(Some(connection.clone()), &found_path, HistoryRange::Day),
    )
    .await;
    let (initial_props, stream) = watched?;
    let health = parse_health(&initial_props)?;
    Some((found_path, health, stream, raw_history))
}

#[derive(Default)]
struct UpowerStreams {
    display: Option<PropStream>,
    on_battery: Option<PropStream>,
    device: Option<(String, PropStream)>,
}

pub(super) struct LiveStreams {
    profiles: Option<PropStream>,
    upower: UpowerStreams,
}

type WatchInit = Option<(Properties, PropStream)>;
type BatteryInit = (String, Health, PropStream, Option<Vec<(u32, f64, u32)>>);

async fn read_profiles_initial(
    connection: &zbus::Connection,
    start: bool,
) -> (Vec<String>, Option<String>, Option<PropStream>) {
    match watch_initial(connection, (PROFILES, PROFILES_PATH, PROFILES), start).await {
        Some((props, stream)) => {
            let (offered, active) = parse_modes(&props);
            (offered, active, Some(stream))
        }
        None => (Vec::new(), None, None),
    }
}

async fn read_upower_initial(
    connection: &zbus::Connection,
    upower_owned: bool,
) -> (UpowerSnapshot, UpowerStreams) {
    let (display_init, on_battery_init, device_init) = Box::pin(join3(
        watch_initial(connection, (UPOWER, DISPLAY_DEVICE, DEVICE), false),
        watch_initial(connection, (UPOWER, UPOWER_PATH, UPOWER), false),
        async {
            if upower_owned {
                find_battery_device(connection).await
            } else {
                None
            }
        },
    ))
    .await;
    assemble_upower(display_init, on_battery_init, device_init)
}

pub(super) async fn read_initial_snapshot(
    connection: &zbus::Connection,
    only_if_owned: bool,
    preloaded_lid: Option<bool>,
) -> Option<(Snapshot, LiveStreams)> {
    let (profiles_owned, upower_owned) = join(
        bus::name_has_owner(connection, PROFILES),
        bus::name_has_owner(connection, UPOWER),
    )
    .await;
    if only_if_owned && !profiles_owned && !upower_owned {
        return None;
    }
    let watch_profiles = !only_if_owned || profiles_owned;
    let watch_upower = !only_if_owned || upower_owned;
    let ((offered, active, profiles), (upower, upower_streams), has_lid) = Box::pin(join3(
        async {
            if watch_profiles {
                read_profiles_initial(connection, !only_if_owned).await
            } else {
                (Vec::new(), None, None)
            }
        },
        async {
            if watch_upower {
                read_upower_initial(connection, upower_owned).await
            } else {
                (UpowerSnapshot::default(), UpowerStreams::default())
            }
        },
        async {
            match preloaded_lid {
                Some(has_lid) => has_lid,
                None => detect_lid_switch_value().await,
            }
        },
    ))
    .await;
    Some((
        Snapshot {
            offered,
            active,
            battery: upower.battery,
            on_battery: upower.on_battery,
            device: upower.device,
            history: upower.history,
            has_lid,
            profiles_watched: watch_profiles,
            upower_watched: watch_upower,
        },
        LiveStreams {
            profiles,
            upower: upower_streams,
        },
    ))
}

fn assemble_upower(
    display_init: WatchInit,
    on_battery_init: WatchInit,
    device_init: Option<BatteryInit>,
) -> (UpowerSnapshot, UpowerStreams) {
    let (battery, display) = match display_init {
        Some((props, stream)) => (parse_charge(&props), Some(stream)),
        None => (None, None),
    };
    let (on_battery, on_battery_stream) = match on_battery_init {
        Some((props, stream)) => (get(&props, "OnBattery").unwrap_or(false), Some(stream)),
        None => (false, None),
    };
    let live = battery
        .as_ref()
        .map(|charge| (charge.percentage, charge.state));
    let (device, history, device_stream) = match device_init {
        Some((path, health, stream, raw_history)) => {
            let now = graph::now_unix();
            let history = match raw_history {
                Some(samples) => graph::sanitize(samples, HistoryRange::Day, now, live),
                None => History::empty(HistoryRange::Day, now),
            };
            (
                Some((path.clone(), health)),
                Some(history),
                Some((path, stream)),
            )
        }
        None => (None, None, None),
    };
    (
        UpowerSnapshot {
            battery,
            on_battery,
            device,
            history,
        },
        UpowerStreams {
            display,
            on_battery: on_battery_stream,
            device: device_stream,
        },
    )
}

fn spawn_profiles_stream(
    sender: &Sender<Shown>,
    wrap: fn(Message) -> Shown,
    mut stream: PropStream,
) {
    let sender = sender.clone();
    meridian_loop::spawn(async move {
        while let Some(props) = stream.next().await {
            let (offered, active) = parse_modes(&props);
            sender.send(wrap(Message::Modes { offered, active }));
        }
    });
}

fn spawn_upower_streams(
    sender: &Sender<Shown>,
    wrap: fn(Message) -> Shown,
    streams: UpowerStreams,
) {
    if let Some(mut stream) = streams.display {
        let sender = sender.clone();
        meridian_loop::spawn(async move {
            while let Some(props) = stream.next().await {
                sender.send(wrap(Message::Battery(parse_charge(&props))));
            }
        });
    }
    if let Some(mut stream) = streams.on_battery {
        let sender = sender.clone();
        meridian_loop::spawn(async move {
            while let Some(props) = stream.next().await {
                let on_battery = get(&props, "OnBattery").unwrap_or(false);
                sender.send(wrap(Message::OnBattery(on_battery)));
            }
        });
    }
    if let Some((path, mut stream)) = streams.device {
        let sender = sender.clone();
        meridian_loop::spawn(async move {
            while let Some(props) = stream.next().await {
                if let Some(health) = parse_health(&props) {
                    sender.send(wrap(Message::Device(path.clone(), health)));
                }
            }
        });
    }
}

fn spawn_live_streams(sender: &Sender<Shown>, wrap: fn(Message) -> Shown, streams: LiveStreams) {
    if let Some(stream) = streams.profiles {
        spawn_profiles_stream(sender, wrap, stream);
    }
    spawn_upower_streams(sender, wrap, streams.upower);
}

/// Performs one concurrent initial snapshot read and then hands off to live
/// property watches for subsequent changes.
pub(crate) fn follow(
    sender: &Sender<Shown>,
    only_if_owned: bool,
    preloaded_lid: Option<bool>,
    wrap: fn(Message) -> Shown,
    on_skipped: Option<fn() -> Shown>,
) {
    let sender = sender.clone();
    meridian_loop::spawn(async move {
        let Ok(connection) = meridian_loop::bus::system().await else {
            if only_if_owned {
                if let Some(skipped) = on_skipped {
                    sender.send(skipped());
                }
            } else {
                let has_lid = match preloaded_lid {
                    Some(has_lid) => has_lid,
                    None => detect_lid_switch_value().await,
                };
                sender.send(wrap(Message::Snapshot(Rc::new(Snapshot {
                    offered: Vec::new(),
                    active: None,
                    battery: None,
                    on_battery: false,
                    device: None,
                    history: None,
                    has_lid,
                    profiles_watched: true,
                    upower_watched: true,
                }))));
            }
            return;
        };
        let Some((snapshot, streams)) =
            read_initial_snapshot(&connection, only_if_owned, preloaded_lid).await
        else {
            if let Some(skipped) = on_skipped {
                sender.send(skipped());
            }
            return;
        };
        sender.send(wrap(Message::Snapshot(Rc::new(snapshot))));
        spawn_live_streams(&sender, wrap, streams);
    });
}

pub(super) fn follow_profiles(bus: Option<zbus::Connection>, sender: &Sender<Shown>) {
    let sender = sender.clone();
    meridian_loop::spawn(async move {
        let Ok(connection) = connection_or_system(bus).await else {
            return;
        };
        let (offered, active, stream) = read_profiles_initial(&connection, true).await;
        sender.send(Shown::Power(Message::Modes { offered, active }));
        if let Some(stream) = stream {
            spawn_profiles_stream(&sender, Shown::Power, stream);
        }
    });
}

pub(super) fn follow_upower(bus: Option<zbus::Connection>, sender: &Sender<Shown>) {
    let sender = sender.clone();
    meridian_loop::spawn(async move {
        let Ok(connection) = connection_or_system(bus).await else {
            return;
        };
        let upower_owned = bus::name_has_owner(&connection, UPOWER).await;
        let (upower, streams) = read_upower_initial(&connection, upower_owned).await;
        sender.send(Shown::Power(Message::Upower(Rc::new(upower))));
        spawn_upower_streams(&sender, Shown::Power, streams);
    });
}

async fn connection_or_system(bus: Option<zbus::Connection>) -> zbus::Result<zbus::Connection> {
    match bus {
        Some(connection) => Ok(connection),
        None => meridian_loop::bus::system().await,
    }
}

pub(super) fn set_mode(
    bus: Option<zbus::Connection>,
    sender: Sender<Shown>,
    request: u64,
    mode: &'static str,
) {
    meridian_loop::spawn(async move {
        let (outcome, dismissed) = apply_mode(bus, mode).await;
        sender.send(Shown::Power(Message::ModeResult {
            request,
            outcome,
            dismissed,
        }));
    });
}

async fn apply_mode(
    bus: Option<zbus::Connection>,
    mode: &'static str,
) -> (super::ModeOutcome, bool) {
    let connection = match connection_or_system(bus).await {
        Ok(connection) => connection,
        Err(error) => {
            tracing::warn!("the power mode was not set to {mode}: {error}");
            return (super::ModeOutcome::Reverted(None), false);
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
        let dismissed = meridian_loop::bus::is_polkit_dismissed(&error);
        tracing::warn!("the power mode was not set to {mode}: {error}");
        let properties = bus::properties(&connection, PROFILES, PROFILES_PATH, PROFILES).await;
        return (
            super::ModeOutcome::Reverted(get::<String>(&properties, "ActiveProfile")),
            dismissed,
        );
    }
    (super::ModeOutcome::Applied(mode.to_owned()), false)
}

pub(super) fn limit_charging(
    bus: Option<zbus::Connection>,
    sender: Sender<Shown>,
    request: u64,
    device: &str,
    on: bool,
) {
    let device = device.to_owned();
    meridian_loop::spawn(async move {
        let (outcome, dismissed) = apply_limit(bus, &device, on).await;
        sender.send(Shown::Power(Message::LimitResult {
            request,
            outcome,
            dismissed,
        }));
    });
}

async fn apply_limit(
    bus: Option<zbus::Connection>,
    device: &str,
    on: bool,
) -> (super::LimitOutcome, bool) {
    let connection = match connection_or_system(bus).await {
        Ok(connection) => connection,
        Err(error) => {
            tracing::warn!("the battery's charge limit was not turned {on}: {error}");
            return (super::LimitOutcome::Reverted(None), false);
        }
    };
    if let Err(error) = ask_limit(&connection, device, on).await {
        let dismissed = meridian_loop::bus::is_polkit_dismissed(&error);
        tracing::warn!("the battery's charge limit was not turned {on}: {error}");
        let properties = bus::properties(&connection, UPOWER, device, DEVICE).await;
        return (
            super::LimitOutcome::Reverted(get::<bool>(&properties, "ChargeThresholdEnabled")),
            dismissed,
        );
    }
    (super::LimitOutcome::Applied(on), false)
}

async fn ask_limit(connection: &zbus::Connection, device: &str, on: bool) -> zbus::Result<()> {
    let names = (UPOWER, device, DEVICE);
    meridian_loop::bus::ask_authorized(connection, names, "EnableChargeThreshold", &(on,)).await
}

pub(super) fn fetch_history(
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
