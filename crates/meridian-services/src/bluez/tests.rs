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
#[test]
fn snapshot_prefers_powered_adapter_and_filters_devices_by_adapter() {
    let mut objects: Objects = HashMap::new();
    objects.insert(
        object_path("/org/bluez/hci0"),
        HashMap::from([(
            ADAPTER.to_owned(),
            props([("Alias", owned("Disabled")), ("Powered", owned(false))]),
        )]),
    );
    objects.insert(
        object_path("/org/bluez/hci1"),
        HashMap::from([(
            ADAPTER.to_owned(),
            props([("Alias", owned("Dongle")), ("Powered", owned(true))]),
        )]),
    );
    objects.insert(
        object_path("/org/bluez/hci0/dev_1"),
        HashMap::from([(
            DEVICE.to_owned(),
            props([
                ("Adapter", owned(object_path("/org/bluez/hci0"))),
                ("Alias", owned("Old Mouse")),
                ("Paired", owned(true)),
            ]),
        )]),
    );
    objects.insert(
        object_path("/org/bluez/hci1/dev_2"),
        HashMap::from([(
            DEVICE.to_owned(),
            props([
                ("Adapter", owned(object_path("/org/bluez/hci1"))),
                ("Alias", owned("USB Headset")),
                ("Paired", owned(true)),
            ]),
        )]),
    );

    let snap = snapshot_from_objects(&objects);
    assert_eq!(snap.adapter.as_deref(), Some("/org/bluez/hci1"));
    assert_eq!(snap.name, "Dongle");
    assert!(snap.powered);
    assert_eq!(snap.devices.len(), 1);
    assert_eq!(snap.devices[0].name, "USB Headset");
}

#[test]
fn pair_and_connect_continues_when_pair_returns_already_exists() {
    let directory = tempfile::tempdir().expect("tempdir");
    let bus = meridian_testing::Bus::start(directory.path());
    let device_xml = format!(
        r#"<node><interface name="{DEVICE}">
            <method name="Pair"/>
            <method name="Connect"/>
            <property name="Trusted" type="b" access="readwrite"/>
        </interface></node>"#
    );
    let device_path = "/org/bluez/hci0/dev_AA_BB_CC";
    let bluez = meridian_testing::Service::builder(super::SERVICE)
        .object_with_properties(
            device_path,
            &device_xml,
            [("Trusted", owned(false))],
            |call, _| match call.method.as_str() {
                "Pair" => Err((
                    "org.bluez.Error.AlreadyExists".to_owned(),
                    "Already Exists".to_owned(),
                )),
                "Connect" => Ok(meridian_testing::Reply::empty()),
                other => Err((
                    "org.freedesktop.DBus.Error.UnknownMethod".to_owned(),
                    other.to_owned(),
                )),
            },
        )
        .start(bus.address());

    let mut running = meridian_loop::Loop::new().expect("loop");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let mut future = std::pin::pin!(async {
        let connection = zbus::connection::Builder::address(bus.address())
            .expect("address")
            .build()
            .await
            .expect("connected");
        super::pair_and_connect(&connection, device_path).await
    });
    let waker = std::task::Waker::noop();
    let outcome = loop {
        if let std::task::Poll::Ready(done) = future
            .as_mut()
            .poll(&mut std::task::Context::from_waker(waker))
        {
            break done;
        }
        assert!(std::time::Instant::now() < deadline, "timed out");
        running
            .turn(Some(std::time::Duration::from_millis(5)))
            .expect("loop turns");
    };
    assert!(outcome.is_ok(), "expected Ok, got {outcome:?}");
    assert_eq!(bluez.calls_to("Set").len(), 1);
    assert_eq!(bluez.calls_to("Connect").len(), 1);
    assert_eq!(
        bluez.properties(device_path).get_as::<bool>("Trusted"),
        Some(true)
    );
}

#[test]
fn checked_helpers_return_errors_when_service_is_missing() {
    use std::{
        pin::pin,
        task::Poll,
        time::{Duration, Instant},
    };

    let dir = tempfile::tempdir().expect("tempdir");
    let bus = meridian_testing::Bus::start(dir.path());
    let mut running = meridian_loop::Loop::new().expect("loop");
    let address = bus.address().to_owned();
    let mut future = pin!(async move {
        let connection = zbus::connection::Builder::address(address.as_str())
            .expect("address")
            .build()
            .await
            .expect("connected");
        let powered = super::set_powered_checked(&connection, "/org/bluez/hci0", true).await;
        let connected =
            super::set_connected_checked(&connection, "/org/bluez/hci0/dev_1", true).await;
        (powered, connected)
    });
    let deadline = Instant::now() + Duration::from_secs(10);
    let waker = std::task::Waker::noop();
    let (powered, connected) = loop {
        if let Poll::Ready(done) = future
            .as_mut()
            .poll(&mut std::task::Context::from_waker(waker))
        {
            break done;
        }
        assert!(Instant::now() < deadline, "timed out");
        running
            .turn(Some(Duration::from_millis(5)))
            .expect("loop turns");
    };
    assert!(powered.is_err());
    assert!(connected.is_err());
}
