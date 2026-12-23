use std::collections::HashMap;

use meridian_loop::bus::{Objects, object_path, owned};

use super::{ADAPTER, BATTERY, DEVICE, snapshot_from_objects};

fn props<const N: usize>(entries: [(&str, zbus::zvariant::OwnedValue); N]) -> super::Properties {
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
