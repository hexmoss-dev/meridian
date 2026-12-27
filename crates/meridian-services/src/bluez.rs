//! Shared `BlueZ` D-Bus constants, `GetManagedObjects` snapshot parsing, and
//! `Device1` / `Adapter1` client helpers.

use meridian_locale::tr;
use meridian_loop::bus::{self, Objects, Properties, get, owned, path_of};
use zbus::Connection;

pub const SERVICE: &str = "org.bluez";
pub const ADAPTER: &str = "org.bluez.Adapter1";
pub const DEVICE: &str = "org.bluez.Device1";
pub const BATTERY: &str = "org.bluez.Battery1";
const ALREADY_EXISTS: &str = "org.bluez.Error.AlreadyExists";

/// A paired or nearby `BlueZ` device parsed from `ObjectManager` properties.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Device {
    pub path: String,
    pub name: String,
    pub icon: Option<String>,
    pub address: String,
    pub paired: bool,
    pub connected: bool,
    pub trusted: bool,
    pub battery: Option<u8>,
}

impl Device {
    pub fn kind(&self) -> String {
        match self.icon.as_deref().unwrap_or_default() {
            "audio-headphones" => tr!("headphones"),
            "audio-headset" => tr!("headset"),
            "audio-card" => tr!("speaker"),
            "input-keyboard" => tr!("keyboard"),
            "input-mouse" => tr!("mouse"),
            "input-gaming" => tr!("game-controller"),
            "input-tablet" => tr!("tablet"),
            "phone" => tr!("phone"),
            "computer" => tr!("computer"),
            "camera-photo" | "camera-video" => tr!("camera"),
            "printer" => tr!("printer"),
            _ => tr!("device"),
        }
    }

    pub fn icon_name(&self, fallback: &str) -> String {
        self.icon
            .as_deref()
            .filter(|name| !name.is_empty())
            .map_or_else(|| fallback.to_owned(), |name| format!("{name}-symbolic"))
    }
}

/// First sorted `BlueZ` adapter and discovered/paired devices.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Snapshot {
    pub adapter: Option<String>,
    pub name: String,
    pub powered: bool,
    pub discovering: bool,
    pub discoverable: bool,
    pub devices: Vec<Device>,
}

fn belongs_to_adapter(device_path: &str, device: &Properties, adapter: &str) -> bool {
    let explicit = path_of(device, "Adapter");
    if !explicit.is_empty() && explicit != "/" {
        return explicit == adapter;
    }
    device_path
        .strip_prefix(adapter)
        .is_some_and(|rest| rest.starts_with('/'))
}

/// Parses `BlueZ` adapter and device state from an `ObjectManager` object map.
pub fn snapshot_from_objects(objects: &Objects) -> Snapshot {
    let mut snapshot = Snapshot::default();
    let mut adapters: Vec<(String, &Properties)> = objects
        .iter()
        .filter_map(|(path, interfaces)| Some((path.to_string(), interfaces.get(ADAPTER)?)))
        .collect();
    adapters.sort_by(|a, b| {
        let powered = |adapter: &Properties| get::<bool>(adapter, "Powered").unwrap_or(false);
        powered(b.1).cmp(&powered(a.1)).then_with(|| a.0.cmp(&b.0))
    });
    if let Some((path, adapter)) = adapters.first() {
        snapshot.name = get(adapter, "Alias").unwrap_or_default();
        snapshot.powered = get(adapter, "Powered").unwrap_or(false);
        snapshot.discovering = get(adapter, "Discovering").unwrap_or(false);
        snapshot.discoverable = get(adapter, "Discoverable").unwrap_or(false);
        snapshot.adapter = Some(path.clone());
    }
    let Some(selected_adapter) = snapshot.adapter.as_deref() else {
        return snapshot;
    };
    for (path, interfaces) in objects {
        let Some(device) = interfaces.get(DEVICE) else {
            continue;
        };
        if !belongs_to_adapter(path.as_str(), device, selected_adapter) {
            continue;
        }
        let paired: bool = get(device, "Paired").unwrap_or(false);
        // Nearby devices without a name are only known by address and skipped.
        let Some(name) =
            get::<String>(device, "Alias").filter(|_| paired || device.contains_key("Name"))
        else {
            continue;
        };
        snapshot.devices.push(Device {
            path: path.to_string(),
            name,
            icon: get(device, "Icon"),
            address: get(device, "Address").unwrap_or_default(),
            paired,
            connected: get(device, "Connected").unwrap_or(false),
            trusted: get(device, "Trusted").unwrap_or(false),
            battery: interfaces
                .get(BATTERY)
                .and_then(|battery| get(battery, "Percentage")),
        });
    }
    snapshot
        .devices
        .sort_by_cached_key(|device| (!device.connected, device.name.to_lowercase()));
    snapshot
}

/// Calls `GetManagedObjects` on `org.bluez` `/` and parses the snapshot.
pub async fn snapshot(connection: &Connection) -> Snapshot {
    let objects = connection
        .call_method(
            Some(SERVICE),
            "/",
            Some(bus::OBJECT_MANAGER),
            "GetManagedObjects",
            &(),
        )
        .await
        .and_then(|reply| reply.body().deserialize::<(Objects,)>())
        .map(|(objects,)| objects)
        .unwrap_or_default();
    snapshot_from_objects(&objects)
}

/// Sets `org.bluez.Adapter1.Powered` on `adapter`.
pub fn set_powered(connection: &Connection, adapter: &str, on: bool) {
    bus::set_property(
        connection,
        (SERVICE, adapter, ADAPTER),
        "Powered",
        owned(on),
    );
}

/// Sets `org.bluez.Adapter1.Powered` on `adapter` and returns the D-Bus result.
///
/// # Errors
/// Returns the D-Bus error when `BlueZ` refuses the property change.
pub async fn set_powered_checked(
    connection: &Connection,
    adapter: &str,
    on: bool,
) -> zbus::Result<()> {
    connection
        .call_method(
            Some(SERVICE),
            adapter,
            Some(bus::PROPERTIES),
            "Set",
            &(ADAPTER, "Powered", owned(on)),
        )
        .await?;
    Ok(())
}

/// Calls `Connect` or `Disconnect` on `org.bluez.Device1` at `device`.
pub fn set_connected(connection: &Connection, device: &str, connect: bool) {
    let method = if connect { "Connect" } else { "Disconnect" };
    bus::call(connection, (SERVICE, device, DEVICE), method, ());
}

/// Calls `Connect` or `Disconnect` on `org.bluez.Device1` at `device` and
/// returns the D-Bus result.
///
/// # Errors
/// Returns the D-Bus error when `BlueZ` refuses the call.
pub async fn set_connected_checked(
    connection: &Connection,
    device: &str,
    connect: bool,
) -> zbus::Result<()> {
    let method = if connect { "Connect" } else { "Disconnect" };
    connection
        .call_method(Some(SERVICE), device, Some(DEVICE), method, &())
        .await?;
    Ok(())
}

/// Pairs `path`, marks it trusted so it reconnects automatically, and connects it.
///
/// # Errors
/// Returns the failing D-Bus method name and error.
pub async fn pair_and_connect(
    connection: &Connection,
    path: &str,
) -> Result<(), (&'static str, Box<zbus::Error>)> {
    if let Err(error) = connection
        .call_method(Some(SERVICE), path, Some(DEVICE), "Pair", &())
        .await
        && !matches!(
            &error,
            zbus::Error::MethodError(name, _, _) if name.as_str() == ALREADY_EXISTS
        )
    {
        return Err(("Pair", Box::new(error)));
    }
    connection
        .call_method(
            Some(SERVICE),
            path,
            Some(bus::PROPERTIES),
            "Set",
            &(DEVICE, "Trusted", owned(true)),
        )
        .await
        .map_err(|error| ("Set", Box::new(error)))?;
    connection
        .call_method(Some(SERVICE), path, Some(DEVICE), "Connect", &())
        .await
        .map_err(|error| ("Connect", Box::new(error)))?;
    Ok(())
}

#[cfg(test)]
mod tests;
