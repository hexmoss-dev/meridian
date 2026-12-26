//! Shared `NetworkManager` D-Bus constants, snapshot readers, Wi-Fi join
//! helpers, and signal-bar calculation.

use std::{collections::HashMap, future::Future};

use futures_util::{StreamExt, future::join, stream};
use meridian_locale::tr;
use meridian_loop::bus::{self, Properties, get, object_path, owned, path_of, paths_of};
use zbus::{Connection, zvariant::OwnedObjectPath};

pub const SERVICE: &str = "org.freedesktop.NetworkManager";
pub const PATH: &str = "/org/freedesktop/NetworkManager";
pub const MANAGER: &str = "org.freedesktop.NetworkManager";
pub const DEVICE: &str = "org.freedesktop.NetworkManager.Device";
pub const WIRED: &str = "org.freedesktop.NetworkManager.Device.Wired";
pub const WIRELESS: &str = "org.freedesktop.NetworkManager.Device.Wireless";
pub const BLUETOOTH: &str = "org.freedesktop.NetworkManager.Device.Bluetooth";
pub const ACCESS_POINT: &str = "org.freedesktop.NetworkManager.AccessPoint";
pub const ACTIVE: &str = "org.freedesktop.NetworkManager.Connection.Active";
pub const SETTINGS_PATH: &str = "/org/freedesktop/NetworkManager/Settings";
pub const SETTINGS: &str = "org.freedesktop.NetworkManager.Settings";
pub const CONNECTION: &str = "org.freedesktop.NetworkManager.Settings.Connection";
pub const IP4_CONFIG: &str = "org.freedesktop.NetworkManager.IP4Config";
pub const IP6_CONFIG: &str = "org.freedesktop.NetworkManager.IP6Config";

pub const ETHERNET: u32 = 1;
pub const WIFI: u32 = 2;
pub const BLUETOOTH_DEVICE: u32 = 5;
pub const MODEM: u32 = 8;
pub const UNAVAILABLE: u32 = 20;
pub const PREPARING: u32 = 40;
pub const ACTIVATED: u32 = 100;
pub const DEACTIVATING: u32 = 110;
pub const VPN_TYPES: [&str; 2] = ["vpn", "wireguard"];

pub const AP_PRIVACY: u32 = 0x1;
pub const AP_SEC_KEY_MGMT_PSK: u32 = 0x100;
pub const AP_SEC_KEY_MGMT_802_1X: u32 = 0x200;
pub const AP_SEC_KEY_MGMT_SAE: u32 = 0x400;
pub const AP_SEC_KEY_MGMT_OWE: u32 = 0x800;
pub const AP_SEC_KEY_MGMT_OWE_TM: u32 = 0x1000;

// Stays well below dbus-daemon's default 128 pending replies per connection.
const MAX_IN_FLIGHT_CALLS: usize = 16;

/// Minimum signal strength for each bar, with hysteresis margin so a signal
/// hovering at a boundary does not flicker icons.
pub const SIGNAL_STEPS: [u8; 4] = [6, 31, 56, 81];
pub const SIGNAL_MARGIN: u8 = 5;
pub const SIGNAL_ICONS: [&str; 5] = [
    "network-wireless-signal-none-symbolic",
    "network-wireless-signal-weak-symbolic",
    "network-wireless-signal-ok-symbolic",
    "network-wireless-signal-good-symbolic",
    "network-wireless-signal-excellent-symbolic",
];

/// Security mode of a `NetworkManager` Wi-Fi access point from its
/// `Flags`, `WpaFlags`, and `RsnFlags` properties.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WifiSecurity {
    Open,
    Psk,
    Sae,
    Enterprise,
}

impl WifiSecurity {
    #[must_use]
    pub fn from_ap_flags(flags: u32, wpa: u32, rsn: u32) -> Self {
        if flags & AP_PRIVACY == 0 && wpa == 0 && rsn == 0 {
            return Self::Open;
        }
        let combined = wpa | rsn;
        let has_psk = combined & AP_SEC_KEY_MGMT_PSK != 0;
        let has_sae = rsn & AP_SEC_KEY_MGMT_SAE != 0;
        let has_eap = combined & AP_SEC_KEY_MGMT_802_1X != 0;
        if !has_psk
            && !has_sae
            && !has_eap
            && rsn & (AP_SEC_KEY_MGMT_OWE | AP_SEC_KEY_MGMT_OWE_TM) != 0
        {
            return Self::Open;
        }
        if has_eap && !has_psk && !has_sae {
            return Self::Enterprise;
        }
        if has_sae && !has_psk {
            return Self::Sae;
        }
        Self::Psk
    }

    #[must_use]
    pub fn is_secured(self) -> bool {
        self != Self::Open
    }

    #[must_use]
    pub fn key_mgmt(self) -> Option<&'static str> {
        match self {
            Self::Open => None,
            Self::Psk => Some("wpa-psk"),
            Self::Sae => Some("sae"),
            Self::Enterprise => Some("wpa-eap"),
        }
    }
}

/// A non-Wi-Fi network link kind as shown in the shell and Settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkKind {
    Ethernet,
    /// A cable adapter or a phone sharing its connection over USB.
    UsbEthernet,
    /// A phone sharing its connection over Bluetooth, by its name.
    Bluetooth(String),
    Mobile,
}

impl LinkKind {
    pub fn title(&self) -> String {
        match self {
            Self::Ethernet => tr!("wired"),
            Self::UsbEthernet => tr!("usb-ethernet"),
            Self::Bluetooth(name) => name.clone(),
            Self::Mobile => tr!("mobile-broadband"),
        }
    }

    pub fn icon(&self) -> &'static str {
        match self {
            Self::Ethernet | Self::UsbEthernet => "network-wired-symbolic",
            Self::Bluetooth(_) => "bluetooth-active-symbolic",
            Self::Mobile => "network-cellular-connected-symbolic",
        }
    }

    pub fn status(&self, state: u32, connection: Option<&str>) -> String {
        match (state, connection) {
            (ACTIVATED, Some(connection)) => connection.to_owned(),
            (ACTIVATED, None) => tr!("connected"),
            (PREPARING..ACTIVATED, _) => tr!("connecting"),
            (DEACTIVATING, _) => tr!("disconnecting"),
            (..=UNAVAILABLE, _) if *self == Self::Ethernet => tr!("cable-unplugged"),
            (..=UNAVAILABLE, _) => tr!("unavailable"),
            _ => tr!("disconnected"),
        }
    }
}

/// A managed non-Wi-Fi device read from `NetworkManager`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    pub path: String,
    pub udi: String,
    pub kind: LinkKind,
    pub state: u32,
    pub connection: Option<String>,
    pub saved: Option<String>,
}

impl Link {
    pub fn wired(&self) -> bool {
        matches!(self.kind, LinkKind::Ethernet | LinkKind::UsbEthernet)
    }

    pub fn on(&self) -> bool {
        self.state == ACTIVATED
    }

    pub fn coming_up(&self) -> bool {
        coming_up(self.state)
    }

    pub fn title(&self) -> String {
        self.kind.title()
    }

    pub fn icon(&self) -> &'static str {
        self.kind.icon()
    }

    pub fn status(&self) -> String {
        self.kind.status(self.state, self.connection.as_deref())
    }
}

/// A Wi-Fi access point read from `NetworkManager`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccessPoint {
    pub path: String,
    pub ssid: String,
    pub strength: u8,
    pub bars: usize,
    pub security: WifiSecurity,
}

/// Managed non-Wi-Fi links and the highest-ranked managed Wi-Fi device.
#[derive(Debug, Default)]
pub struct Devices {
    pub links: Vec<Link>,
    pub wifi_device: Option<(String, u32)>,
}

pub fn coming_up(state: u32) -> bool {
    (PREPARING..ACTIVATED).contains(&state)
}

pub fn state_rank(state: u32) -> u8 {
    match state {
        ACTIVATED => 3,
        _ if coming_up(state) => 2,
        _ if state > UNAVAILABLE => 1,
        _ => 0,
    }
}

pub fn signal_bars(strength: u8) -> usize {
    SIGNAL_STEPS
        .iter()
        .filter(|step| strength >= **step)
        .count()
}

pub fn signal_bars_from(shown: usize, strength: u8) -> usize {
    let least = shown.checked_sub(1).map_or(0, |below| SIGNAL_STEPS[below]);
    let next = SIGNAL_STEPS.get(shown).copied();
    let held = strength.saturating_add(SIGNAL_MARGIN) > least
        && next.is_none_or(|next| strength < next.saturating_add(SIGNAL_MARGIN));
    if held { shown } else { signal_bars(strength) }
}

pub fn signal_icon(strength: u8) -> &'static str {
    SIGNAL_ICONS[signal_bars(strength)]
}

/// Builds the `802-11-wireless-security` settings dictionary for joining an
/// access point via `AddAndActivateConnection`.
pub fn join_settings(
    security: WifiSecurity,
    password: Option<&str>,
) -> HashMap<String, Properties> {
    let mut settings = HashMap::new();
    if let Some(password) = password {
        let key_mgmt = security.key_mgmt().unwrap_or("wpa-psk");
        settings.insert(
            "802-11-wireless-security".to_owned(),
            HashMap::from([
                ("key-mgmt".to_owned(), owned(key_mgmt)),
                ("psk".to_owned(), owned(password)),
            ]),
        );
    }
    settings
}

/// Calls `AddAndActivateConnection` on `NetworkManager` to join `access_point`
/// on `device`.
pub fn add_and_activate(
    connection: &Connection,
    device: &str,
    access_point: &str,
    security: WifiSecurity,
    password: Option<&str>,
) {
    let settings = join_settings(security, password);
    bus::call(
        connection,
        (SERVICE, PATH, MANAGER),
        "AddAndActivateConnection",
        (settings, object_path(device), object_path(access_point)),
    );
}

enum ReadDevice {
    Wifi(String, u32),
    Link(Link),
}

async fn read_device(connection: &Connection, path: &str) -> Option<ReadDevice> {
    let device = bus::properties(connection, SERVICE, path, DEVICE).await;
    if !get(&device, "Managed").unwrap_or(false) {
        return None;
    }
    let state: u32 = get(&device, "State").unwrap_or(0);
    let udi: String = get(&device, "Udi").unwrap_or_default();
    let device_type = get::<u32>(&device, "DeviceType").unwrap_or(0);
    if device_type == WIFI {
        return Some(ReadDevice::Wifi(path.to_owned(), state));
    }
    let (kind, (active_id, saved)) = join(
        link_kind(connection, path, device_type, &udi),
        active_connection(connection, &device, state),
    )
    .await;
    let kind = kind?;
    Some(ReadDevice::Link(Link {
        path: path.to_owned(),
        udi,
        kind,
        state,
        connection: active_id,
        saved,
    }))
}

/// Reads managed non-Wi-Fi links and selects the best managed Wi-Fi device
/// across `device_paths`.
pub async fn read_devices(connection: &Connection, device_paths: &[String]) -> Devices {
    let read: Vec<Option<ReadDevice>> = stream::iter(device_paths)
        .map(|path| read_device(connection, path))
        .buffered(MAX_IN_FLIGHT_CALLS)
        .collect()
        .await;
    let mut devices = Devices::default();
    for entry in read.into_iter().flatten() {
        match entry {
            ReadDevice::Wifi(path, state) => {
                if devices
                    .wifi_device
                    .as_ref()
                    .is_none_or(|&(_, best)| state_rank(state) > state_rank(best))
                {
                    devices.wifi_device = Some((path, state));
                }
            }
            ReadDevice::Link(link) => devices.links.push(link),
        }
    }
    devices
}

async fn link_kind(
    connection: &Connection,
    path: &str,
    device_type: u32,
    udi: &str,
) -> Option<LinkKind> {
    match device_type {
        ETHERNET if udi.contains("/usb") => Some(LinkKind::UsbEthernet),
        ETHERNET => Some(LinkKind::Ethernet),
        BLUETOOTH_DEVICE => {
            let bluetooth = bus::properties(connection, SERVICE, path, BLUETOOTH).await;
            Some(LinkKind::Bluetooth(
                get::<String>(&bluetooth, "Name")
                    .filter(|name| !name.is_empty())
                    .unwrap_or_else(|| tr!("bluetooth-tethering")),
            ))
        }
        MODEM => Some(LinkKind::Mobile),
        _ => None,
    }
}

fn non_root_path(path: String) -> Option<String> {
    (!path.is_empty() && path != "/").then_some(path)
}

fn decode_ssid(raw: &[u8]) -> Option<String> {
    if raw.is_empty() || raw.iter().all(|&byte| byte == 0) {
        return None;
    }
    let cleaned: String = String::from_utf8_lossy(raw)
        .chars()
        .filter(|ch| !ch.is_control())
        .collect();
    (!cleaned.is_empty()).then_some(cleaned)
}

async fn map_bounded<T, U, F>(
    items: impl IntoIterator<Item = T>,
    work: impl FnMut(T) -> F,
) -> Vec<U>
where
    F: Future<Output = Option<U>>,
{
    stream::iter(items)
        .map(work)
        .buffer_unordered(MAX_IN_FLIGHT_CALLS)
        .filter_map(std::future::ready)
        .collect()
        .await
}

async fn active_connection(
    connection: &Connection,
    device: &Properties,
    state: u32,
) -> (Option<String>, Option<String>) {
    if state != ACTIVATED {
        return (None, None);
    }
    let Some(active_path) = non_root_path(path_of(device, "ActiveConnection")) else {
        return (None, None);
    };
    let active = bus::properties(connection, SERVICE, &active_path, ACTIVE).await;
    (
        get(&active, "Id"),
        non_root_path(path_of(&active, "Connection")),
    )
}

/// Reads the active access point path and all visible access points for the
/// wireless device at `wireless_path`.
pub async fn read_access_points(
    connection: &Connection,
    wireless_path: &str,
) -> (String, Vec<AccessPoint>) {
    let wireless = bus::properties(connection, SERVICE, wireless_path, WIRELESS).await;
    let active_point = path_of(&wireless, "ActiveAccessPoint");
    let point_paths = paths_of(&wireless, "AccessPoints");
    let in_reach = map_bounded(point_paths, |point_path| async move {
        let point = bus::properties(connection, SERVICE, &point_path, ACCESS_POINT).await;
        let ssid = decode_ssid(&get::<Vec<u8>>(&point, "Ssid")?)?;
        let flag = |key: &str| get::<u32>(&point, key).unwrap_or(0);
        let strength = get(&point, "Strength").unwrap_or(0);
        Some(AccessPoint {
            path: point_path,
            ssid,
            strength,
            bars: signal_bars(strength),
            security: WifiSecurity::from_ap_flags(
                flag("Flags"),
                flag("WpaFlags"),
                flag("RsnFlags"),
            ),
        })
    })
    .await;
    (active_point, in_reach)
}

/// Deduplicates `in_reach` by non-empty SSID, keeping `active` first and
/// otherwise the strongest signal per SSID.
pub fn strongest_access_points(in_reach: &[AccessPoint], active: &str) -> Vec<AccessPoint> {
    let mut sorted: Vec<&AccessPoint> = in_reach.iter().collect();
    sorted.sort_by(|a, b| {
        let is_active = |point: &AccessPoint| point.path == active;
        is_active(b)
            .cmp(&is_active(a))
            .then(b.strength.cmp(&a.strength))
    });
    let mut points: Vec<AccessPoint> = Vec::new();
    for point in sorted {
        if !point.ssid.is_empty()
            && !point.ssid.chars().all(char::is_control)
            && !points.iter().any(|seen| seen.ssid == point.ssid)
        {
            points.push(point.clone());
        }
    }
    points
}

/// Lists all saved `NetworkManager` connection settings dictionaries keyed by
/// connection object path.
pub async fn saved_connections(
    connection: &Connection,
) -> Vec<(String, HashMap<String, Properties>)> {
    let listed = connection
        .call_method(
            Some(SERVICE),
            SETTINGS_PATH,
            Some(SETTINGS),
            "ListConnections",
            &(),
        )
        .await
        .and_then(|reply| reply.body().deserialize::<(Vec<OwnedObjectPath>,)>());
    let Ok((paths,)) = listed else {
        return Vec::new();
    };
    map_bounded(paths, |path| async move {
        let settings = connection
            .call_method(
                Some(SERVICE),
                path.as_str(),
                Some(CONNECTION),
                "GetSettings",
                &(),
            )
            .await
            .and_then(|reply| reply.body().deserialize::<(HashMap<String, Properties>,)>());
        settings
            .ok()
            .map(|(settings,)| (path.to_string(), settings))
    })
    .await
}

#[cfg(test)]
mod tests;
