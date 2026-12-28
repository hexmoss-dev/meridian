use std::collections::HashMap;

use meridian_loop::bus::{Objects, object_path, owned};
use meridian_services::bluez::ADAPTER;
use meridian_toolkit::{
    Context,
    surface::{Component, Surface},
    testing::Driver,
};

use super::*;

struct Harness(Bluetooth);

impl Component for Harness {
    type Message = Message;

    fn update(&mut self, message: Self::Message) {
        match message {
            Message::Center(Event::Bluetooth(BluetoothEvent::PowerFailed(token))) => {
                self.0.power_failed(token);
            }
            Message::Center(Event::Bluetooth(BluetoothEvent::Switch)) => {
                let next = !self.0.powered();
                self.0.switch_gen = self.0.switch_gen.wrapping_add(1);
                self.0.switched = Some((self.0.switch_gen, next));
                self.0.shown = self.0.read();
            }
            _ => {}
        }
    }

    fn view(&self, _: &Context) -> Vec<Surface<Self::Message>> {
        Vec::new()
    }
}

fn adapter_objects(powered: bool) -> Rc<Objects> {
    let mut objects = Objects::new();
    objects.insert(
        object_path("/org/bluez/hci0"),
        HashMap::from([(
            ADAPTER.to_owned(),
            HashMap::from([
                ("Alias".to_owned(), owned("Laptop")),
                ("Powered".to_owned(), owned(powered)),
            ]),
        )]),
    );
    Rc::new(objects)
}

#[test]
fn power_failed_reverts_matching_generation_and_preserves_newer_toggle() {
    let mut driver = Driver::new(|sender| {
        let mut bluetooth = Bluetooth {
            sender,
            connection: None,
            objects: adapter_objects(false),
            switched: Some((1, true)),
            switch_gen: 1,
            shown: None,
            _following: meridian_loop::Task::start(std::future::pending::<()>()),
        };
        bluetooth.shown = bluetooth.read();
        Harness(bluetooth)
    });

    assert!(driver.with(|h| h.0.powered()));

    // Matching token reverts optimistic power override back to snapshot (false).
    driver.send(heard(BluetoothEvent::PowerFailed(1)));
    assert!(driver.with(|h| !h.0.powered() && h.0.switched.is_none()));

    // Newer generation override survives a stale failure event.
    driver.send(heard(BluetoothEvent::Switch));
    assert!(driver.with(|h| h.0.powered() && h.0.switched == Some((2, true))));

    driver.send(heard(BluetoothEvent::PowerFailed(1)));
    assert!(driver.with(|h| h.0.powered() && h.0.switched == Some((2, true))));

    driver.send(heard(BluetoothEvent::PowerFailed(2)));
    assert!(driver.with(|h| !h.0.powered() && h.0.switched.is_none()));
}

#[test]
fn bluetooth_bar_icon_covers_off_idle_and_connected_states() {
    assert_eq!(
        bluetooth_bar_icon(false, false),
        "bluetooth-disabled-symbolic"
    );
    assert_eq!(
        bluetooth_bar_icon(false, true),
        "bluetooth-disabled-symbolic"
    );
    assert_eq!(bluetooth_bar_icon(true, false), "bluetooth-symbolic");
    assert_eq!(bluetooth_bar_icon(true, true), "bluetooth-active-symbolic");
}

#[test]
fn intermediate_changed_keeps_switched_until_adapter_reaches_wanted_power_or_disappears() {
    let driver = Driver::new(|sender| {
        let mut bluetooth = Bluetooth {
            sender,
            connection: None,
            objects: adapter_objects(true),
            switched: None,
            switch_gen: 0,
            shown: None,
            _following: meridian_loop::Task::start(std::future::pending::<()>()),
        };
        bluetooth.shown = bluetooth.read();
        Harness(bluetooth)
    });
    let mut bluetooth = driver.with(|h| Bluetooth {
        sender: h.0.sender.clone(),
        connection: None,
        objects: adapter_objects(true),
        switched: Some((1, false)),
        switch_gen: 1,
        shown: None,
        _following: meridian_loop::Task::start(std::future::pending::<()>()),
    });
    bluetooth.shown = bluetooth.read();
    assert!(!bluetooth.powered());

    // Intermediate BlueZ signal still reporting Powered=true must not bounce switch back on.
    bluetooth.apply_objects(adapter_objects(true));
    assert!(!bluetooth.powered());
    assert_eq!(bluetooth.switched, Some((1, false)));

    // Once BlueZ reports Powered=false, the optimistic override reconciles cleanly.
    bluetooth.apply_objects(adapter_objects(false));
    assert!(!bluetooth.powered());
    assert_eq!(bluetooth.switched, None);

    // Turning back on holds true across stale Powered=false, and clears if adapter disappears.
    bluetooth.switched = Some((2, true));
    bluetooth.shown = bluetooth.read();
    bluetooth.apply_objects(adapter_objects(false));
    assert!(bluetooth.powered());
    assert_eq!(bluetooth.switched, Some((2, true)));

    bluetooth.apply_objects(Rc::default());
    assert!(!bluetooth.shows());
    assert_eq!(bluetooth.switched, None);
}

#[test]
fn disabled_status_symbol_applies_disabled_icon_opacity() {
    use crate::bar::applets::{DISABLED_ICON_OPACITY, status_icon_opacity};

    assert!((status_icon_opacity(false) - 1.0).abs() < 1e-6);
    assert!((status_icon_opacity(true) - DISABLED_ICON_OPACITY).abs() < 1e-6);
}
