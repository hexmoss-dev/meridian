//! Shared `BlueZ` D-Bus constants, `GetManagedObjects` snapshot parsing, and
//! `Device1` / `Adapter1` client helpers.

use meridian_locale::tr;
use meridian_loop::bus::{self, Objects, Properties, get, owned};
use zbus::Connection;

pub const SERVICE: &str = "org.bluez";
pub const ADAPTER: &str = "org.bluez.Adapter1";
pub const DEVICE: &str = "org.bluez.Device1";
pub const BATTERY: &str = "org.bluez.Battery1";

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

/// Parses `BlueZ` adapter and device state from an `ObjectManager` object map.
pub fn snapshot_from_objects(objects: &Objects) -> Snapshot {
    let mut snapshot = Snapshot::default();
    let mut adapters: Vec<(String, &Properties)> = objects
        .iter()
        .filter_map(|(path, interfaces)| Some((path.to_string(), interfaces.get(ADAPTER)?)))
        .collect();
    adapters.sort_by(|a, b| a.0.cmp(&b.0));
    if let Some((path, adapter)) = adapters.first() {
        snapshot.name = get(adapter, "Alias").unwrap_or_default();
        snapshot.powered = get(adapter, "Powered").unwrap_or(false);
        snapshot.discovering = get(adapter, "Discovering").unwrap_or(false);
        snapshot.discoverable = get(adapter, "Discoverable").unwrap_or(false);
        snapshot.adapter = Some(path.clone());
    }
    for (path, interfaces) in objects {
        let Some(device) = interfaces.get(DEVICE) else {
            continue;
        };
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

/// Calls `Connect` or `Disconnect` on `org.bluez.Device1` at `device`.
pub fn set_connected(connection: &Connection, device: &str, connect: bool) {
    let method = if connect { "Connect" } else { "Disconnect" };
    bus::call(connection, (SERVICE, device, DEVICE), method, ());
}

/// Pairs `path`, marks it trusted so it reconnects automatically, and connects it.
///
/// # Errors
/// Returns the failing D-Bus method name and error.
pub async fn pair_and_connect(
    connection: &Connection,
    path: &str,
) -> Result<(), (&'static str, Box<zbus::Error>)> {
    connection
        .call_method(Some(SERVICE), path, Some(DEVICE), "Pair", &())
        .await
        .map_err(|error| ("Pair", Box::new(error)))?;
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
mod tests {
    use std::collections::HashMap;

    use meridian_loop::bus::{Objects, object_path, owned};

    use super::{ADAPTER, BATTERY, DEVICE, snapshot_from_objects};

    fn props<const N: usize>(
        entries: [(&str, zbus::zvariant::OwnedValue); N],
    ) -> super::Properties {
        entries
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v))
            .collect()
    }

    #[test]
    fn snapshot_picks_first_sorted_adapter_and_filters_unnamed_nearby_devices() {
        let mut objects: Objects = HashMap::new();
        objects.insert(
            object_path("/org/bluez/hci1"),
            HashMap::from([(
                ADAPTER.to_owned(),
                props([("Alias", owned("Second")), ("Powered", owned(false))]),
            )]),
        );
        objects.insert(
            object_path("/org/bluez/hci0"),
            HashMap::from([(
                ADAPTER.to_owned(),
                props([
                    ("Alias", owned("Laptop")),
                    ("Powered", owned(true)),
                    ("Discoverable", owned(true)),
                ]),
            )]),
        );
        objects.insert(
            object_path("/org/bluez/hci0/dev_1"),
            HashMap::from([
                (
                    DEVICE.to_owned(),
                    props([
                        ("Alias", owned("Headphones")),
                        ("Icon", owned("audio-headphones")),
                        ("Paired", owned(true)),
                        ("Connected", owned(true)),
                    ]),
                ),
                (BATTERY.to_owned(), props([("Percentage", owned(85_u8))])),
            ]),
        );
        objects.insert(
            object_path("/org/bluez/hci0/dev_2"),
            HashMap::from([(
                DEVICE.to_owned(),
                props([("Alias", owned("AA:BB:CC")), ("Paired", owned(false))]),
            )]),
        );
        objects.insert(
            object_path("/org/bluez/hci0/dev_3"),
            HashMap::from([(
                DEVICE.to_owned(),
                props([
                    ("Alias", owned("Keyboard")),
                    ("Name", owned("Keyboard")),
                    ("Paired", owned(false)),
                ]),
            )]),
        );

        let snap = snapshot_from_objects(&objects);
        assert_eq!(snap.adapter.as_deref(), Some("/org/bluez/hci0"));
        assert_eq!(snap.name, "Laptop");
        assert!(snap.powered && snap.discoverable);
        assert_eq!(snap.devices.len(), 2);
        assert_eq!(
            (snap.devices[0].name.as_str(), snap.devices[0].battery),
            ("Headphones", Some(85))
        );
        assert_eq!(
            snap.devices[0].icon_name("bluetooth-symbolic"),
            "audio-headphones-symbolic"
        );
        assert_eq!(snap.devices[1].name, "Keyboard");
        assert_eq!(
            snap.devices[1].icon_name("bluetooth-symbolic"),
            "bluetooth-symbolic"
        );
    }
}
