//! Bluetooth on the card and the bar, from `BlueZ` over D-Bus: a tile
//! switching the adapter, a page of the paired devices to connect and
//! disconnect, with their battery when they tell it, and an icon while an
//! adapter is present. Pairing new devices is left to Settings.

use meridian_locale::tr;
use std::rc::Rc;

use futures_util::StreamExt;
use meridian_loop::bus::Objects;
use meridian_services::bluez::{self, Device, SERVICE};
use meridian_toolkit::{
    Align, Sender, View, Widget, WidgetAccess, WidgetInput, WidgetLayout, style::Style, switch,
};
use zbus::Connection;

use super::{
    Event, Page,
    controls::{Switchable, switch_tile},
    parts::{choice_sized, page},
    view::STATUS_CARD_WIDTH,
};
use crate::{
    bar::{
        Bars, Message, Spot,
        applets::{BarSurface, ICON_SIDES, status_symbol},
    },
    control_center::layout::Size,
};

#[derive(Clone)]
pub(in crate::bar) enum BluetoothEvent {
    Connected(Connection, Rc<Objects>),
    Changed(Rc<Objects>),
    Switch,
    PowerFailed(u64),
    Device(String),
    Open,
}

struct Shown {
    adapter: String,
    powered: bool,
    devices: Vec<Device>,
}

impl Shown {
    fn connected(&self) -> impl Iterator<Item = &Device> {
        self.devices.iter().filter(|device| device.connected)
    }
}

pub(super) struct Bluetooth {
    sender: Sender<Message>,
    connection: Option<Connection>,
    objects: Rc<Objects>,
    switched: Option<(u64, bool)>,
    switch_gen: u64,
    shown: Option<Shown>,
    _following: meridian_loop::Task,
}

fn heard(heard: BluetoothEvent) -> Message {
    Message::Center(Event::Bluetooth(heard))
}

impl Bluetooth {
    pub(super) fn new(sender: &Sender<Message>) -> Self {
        let told = sender.clone();
        let following = meridian_loop::Task::start(async move {
            let followed = async {
                let connection = meridian_loop::bus::system().await?;
                let objects =
                    meridian_loop::bus::watch_objects(&connection, SERVICE, "/", false).await?;
                zbus::Result::Ok((connection, objects))
            };
            let (connection, objects) = match followed.await {
                Ok(followed) => followed,
                Err(error) => {
                    tracing::warn!("cannot watch {SERVICE}: {error}");
                    return;
                }
            };
            let mut objects = Box::pin(objects);
            let Some(now) = objects.next().await else {
                return;
            };
            told.send(heard(BluetoothEvent::Connected(connection, Rc::new(now))));
            while let Some(now) = objects.next().await {
                told.send(heard(BluetoothEvent::Changed(Rc::new(now))));
            }
        });
        Self {
            sender: sender.clone(),
            connection: None,
            objects: Rc::default(),
            switched: None,
            switch_gen: 0,
            shown: None,
            _following: following,
        }
    }

    fn shown(&self) -> Option<&Shown> {
        self.shown.as_ref()
    }

    fn read(&self) -> Option<Shown> {
        let snap = bluez::snapshot_from_objects(&self.objects);
        let adapter = snap.adapter?;
        let mut devices: Vec<Device> = snap
            .devices
            .into_iter()
            .filter(|device| device.paired)
            .collect();
        devices.sort_by(|a, b| a.name.cmp(&b.name));
        Some(Shown {
            powered: self.switched.map_or(snap.powered, |(_, on)| on),
            adapter,
            devices,
        })
    }

    fn apply_objects(&mut self, objects: Rc<Objects>) {
        self.objects = objects;
        let snap = bluez::snapshot_from_objects(&self.objects);
        if snap.adapter.is_none()
            || self
                .switched
                .is_some_and(|(_, wanted)| snap.powered == wanted)
        {
            self.switched = None;
        }
        self.shown = self.read();
    }

    pub(super) fn shows(&self) -> bool {
        self.shown().is_some()
    }

    pub(super) fn powered(&self) -> bool {
        self.shown().is_some_and(|shown| shown.powered)
    }

    pub(super) fn set_powered(&mut self, on: bool) {
        if let (Some(shown), Some(connection)) = (&self.shown, &self.connection) {
            let adapter = shown.adapter.clone();
            let connection = connection.clone();
            let sender = self.sender.clone();
            self.switch_gen = self.switch_gen.wrapping_add(1);
            let token = self.switch_gen;
            self.switched = Some((token, on));
            meridian_loop::spawn(async move {
                if let Err(error) = bluez::set_powered_checked(&connection, &adapter, on).await {
                    tracing::warn!("BlueZ refused Powered: {error}");
                    sender.send(heard(BluetoothEvent::PowerFailed(token)));
                }
            });
        }
        self.shown = self.read();
    }

    pub(super) fn power_failed(&mut self, token: u64) {
        if self.switched.is_some_and(|(current, _)| current == token) {
            self.switched = None;
            self.shown = self.read();
        }
    }
}

impl Bars {
    pub(in crate::bar) fn bluetooth_open(&self) -> bool {
        self.open
            .as_ref()
            .is_some_and(|open| meridian_applets::kind(&open.instance) == "bluetooth")
    }

    pub(super) fn bluetooth_heard(&mut self, event: BluetoothEvent) {
        let bluetooth = &mut self.center.bluetooth;
        match event {
            BluetoothEvent::Connected(connection, objects) => {
                bluetooth.connection = Some(connection);
                bluetooth.apply_objects(objects);
                // `BlueZ` switches its adapters on as the computer starts.
                if self.center.airplane && bluetooth.powered() {
                    bluetooth.set_powered(false);
                }
                if bluetooth.shows() {
                    self.shell
                        .update_availability(|avail| avail.bluetooth = true);
                } else if self.bluetooth_open() {
                    self.menu_closed();
                }
            }
            BluetoothEvent::Changed(objects) => {
                bluetooth.apply_objects(objects);
                if bluetooth.shows() {
                    self.shell
                        .update_availability(|avail| avail.bluetooth = true);
                } else if self.bluetooth_open() {
                    self.menu_closed();
                }
            }
            BluetoothEvent::Switch => bluetooth.set_powered(!bluetooth.powered()),
            BluetoothEvent::PowerFailed(token) => bluetooth.power_failed(token),
            // Connecting can take a while; the list follows once `BlueZ`
            // says.
            BluetoothEvent::Device(path) => {
                let connected = bluetooth
                    .shown
                    .as_ref()
                    .and_then(|shown| shown.devices.iter().find(|device| device.path == path))
                    .map(|device| device.connected);
                if let (Some(connected), Some(connection)) = (connected, &bluetooth.connection) {
                    bluez::set_connected(connection, &path, !connected);
                }
            }
            BluetoothEvent::Open => self.turn_to(Page::Bluetooth),
        }
    }

    pub(super) fn bluetooth_view(&self, size: Size) -> View<Message> {
        let Some(shown) = self.center.bluetooth.shown() else {
            return meridian_toolkit::empty();
        };
        let connected: Vec<&Device> = shown.connected().collect();
        let subtitle = match (shown.powered, connected.as_slice()) {
            (false, _) => tr!("off"),
            (true, [one]) => one.name.clone(),
            (true, []) => tr!("on"),
            (true, many) => tr!("count-connected", count = many.len()),
        };
        switch_tile(
            super::controls::CARD_TILES,
            &Switchable {
                tinted: super::Center::tints(),
                icon: if shown.powered {
                    "bluetooth-symbolic"
                } else {
                    "bluetooth-disabled-symbolic"
                },
                title: tr!("bluetooth"),
                subtitle,
                on: shown.powered,
                waiting: false,
            },
            size,
            heard(BluetoothEvent::Switch),
            heard(BluetoothEvent::Open),
        )
    }

    pub(super) fn bluetooth_page(&self, style: &Style, back: Option<Message>) -> View<Message> {
        let compact = back.is_none();
        let shown = self.center.bluetooth.shown();
        let powered = shown.as_ref().is_some_and(|shown| shown.powered);
        let list = shown
            .iter()
            .filter(|shown| shown.powered)
            .flat_map(|shown| &shown.devices)
            .map(|device| {
                let text = match device.battery {
                    Some(level) if device.connected => tr!(
                        "device-level",
                        device = &device.name,
                        level = &level.to_string()
                    ),
                    _ => device.name.clone(),
                };
                let icon = device.icon_name("bluetooth-active-symbolic");
                choice_sized(
                    style,
                    Some(&icon),
                    &text,
                    device.connected,
                    compact,
                    heard(BluetoothEvent::Device(device.path.clone())),
                )
                .key(("bt", device.path.clone()))
            })
            .collect();
        page(
            &tr!("bluetooth"),
            Some(
                switch(powered)
                    .on_press(heard(BluetoothEvent::Switch))
                    .align(Align::End, Align::Center),
            ),
            back,
            list,
        )
    }

    pub(in crate::bar) fn bluetooth_applet_view(
        &self,
        style: &Style,
        surface: BarSurface,
        spot: &Spot,
    ) -> Option<View<Message>> {
        if !self.shell.availability.get().bluetooth {
            return None;
        }
        let shown = self.center.bluetooth.shown()?;
        let icon = bluetooth_bar_icon(shown.powered, shown.connected().next().is_some());
        let button = self
            .button(
                surface,
                spot,
                status_symbol(icon, !shown.powered),
                ICON_SIDES,
            )
            .tooltip(tr!("bluetooth"));
        Some(self.opening_card(style, spot, button, || {
            self.status_card(
                &spot.output,
                STATUS_CARD_WIDTH,
                self.bluetooth_page(style, None),
            )
        }))
    }
}

fn bluetooth_bar_icon(powered: bool, connected: bool) -> &'static str {
    if !powered {
        "bluetooth-disabled-symbolic"
    } else if connected {
        "bluetooth-active-symbolic"
    } else {
        "bluetooth-symbolic"
    }
}

#[cfg(test)]
mod tests;
