//! Connectivity tile and subpage in the Control Center: toggles Connectivity,
//! lists online paired peers, and opens the Connectivity Shelf or Settings.

use std::collections::HashSet;

use meridian_config::groups;
use meridian_locale::tr;
use meridian_toolkit::{
    Align, Font, Insets, Sender, View, WidgetInput, WidgetLayout, WidgetLook, label,
    style::{DIM, Style},
    switch,
};

use super::{
    Event, Page,
    controls::{Switchable, switch_tile_with_opacity},
    parts::{choice, heading, page},
};
use crate::{
    apps,
    bar::{Bars, Message, applets::DISABLED_ICON_OPACITY},
    config,
    connectivity_shelf::model::{ConnectSnapshot, TransportKind, summarize},
    control_center::layout::{self, Size},
    state,
};

pub(super) const CONTROL_ID: &str = "connectivity";
const PLACED_STATE_FILE: &str = "connectivity-tile-placed.json";

#[derive(Clone, Copy)]
pub(in crate::bar) enum ConnectivityEvent {
    Switch,
    Open,
    OpenShelf,
    OpenSettings,
    PlacementChecked(bool),
}

fn heard(event: ConnectivityEvent) -> Message {
    Message::Center(Event::Connectivity(event))
}

pub(crate) fn should_auto_place_connectivity(
    already_placed: bool,
    enabled: bool,
    current_layout: &[(String, Size)],
) -> bool {
    if already_placed || current_layout.iter().any(|(id, _)| id == CONTROL_ID) {
        return false;
    }
    let default_layout = layout::read(groups::ControlCenter::default().layout);
    enabled || current_layout == default_layout.as_slice()
}

pub(crate) fn connectivity_icon_opacity(enabled: bool) -> f32 {
    if enabled { 1.0 } else { DISABLED_ICON_OPACITY }
}

pub(crate) fn device_kind_icon(kind: &str) -> &'static str {
    match meridian_paired::DeviceKind::parse(kind).unwrap_or_default() {
        meridian_paired::DeviceKind::Desktop => "video-display-symbolic",
        meridian_paired::DeviceKind::Laptop => "computer-symbolic",
        meridian_paired::DeviceKind::Tablet => "tablet-symbolic",
        meridian_paired::DeviceKind::Phone => "phone-symbolic",
    }
}

pub(crate) fn connectivity_tile_subtitle(
    snapshot: &ConnectSnapshot,
    dismissed: &HashSet<String>,
) -> String {
    let summary = summarize(snapshot, dismissed);
    let awaiting = summary.ask_count + usize::from(snapshot.pairing_prompt.is_some());
    if !snapshot.enabled {
        tr!("off")
    } else if summary.active_count > 0 {
        let percent = (summary.progress * 100.0).round() as u32;
        tr!(
            "connectivity-shelf-active",
            count = summary.active_count,
            percent = percent
        )
    } else if awaiting > 0 {
        tr!("connectivity-shelf-awaiting", count = awaiting)
    } else if summary.online_devices == 1 {
        snapshot
            .online_devices()
            .first()
            .map_or_else(|| tr!("on"), |device| device.name.clone())
    } else if summary.online_devices > 1 {
        tr!(
            "connectivity-shelf-peers-online",
            count = summary.online_devices
        )
    } else {
        tr!("connectivity-shelf-no-peers")
    }
}

impl super::Center {
    pub(in crate::bar) fn maybe_place_connectivity(&mut self, sender: &Sender<Message>) {
        if self.connectivity_place_checked {
            return;
        }
        self.connectivity_place_checked = true;
        let sender = sender.clone();
        meridian_loop::spawn(async move {
            let already_placed = state::read::<bool>(PLACED_STATE_FILE).await;
            sender.send(heard(ConnectivityEvent::PlacementChecked(already_placed)));
        });
    }
}

impl Bars {
    pub(super) fn connectivity_heard(&mut self, event: ConnectivityEvent) {
        match event {
            ConnectivityEvent::Switch => {
                let next = !config::get::<groups::Connectivity>().enabled;
                config::change::<groups::Connectivity>(move |connectivity| {
                    connectivity.enabled = next;
                });
                crate::connectivity_shelf::client::sync_service_unit(next);
            }
            ConnectivityEvent::Open => self.turn_to(Page::Connectivity),
            ConnectivityEvent::OpenShelf => {
                let output = self.open.as_ref().map(|spot| spot.output.clone());
                self.menu_closed();
                self.shell.connectivity.open_shelf(output);
            }
            ConnectivityEvent::OpenSettings => {
                self.menu_closed();
                apps::open_settings_page("connectivity");
            }
            ConnectivityEvent::PlacementChecked(already_placed) => {
                let enabled = config::get::<groups::Connectivity>().enabled;
                let mut layout = super::Center::layout();
                if should_auto_place_connectivity(already_placed, enabled, &layout) {
                    layout.push((CONTROL_ID.to_owned(), Size::Medium));
                    super::Center::keep(&layout);
                    state::write(PLACED_STATE_FILE, &true);
                } else if !already_placed && !enabled {
                    // Re-check once Connectivity is enabled on a custom layout.
                    self.center.connectivity_place_checked = false;
                }
            }
        }
    }

    pub(super) fn connectivity_view(&self, size: Size) -> View<Message> {
        let snapshot = self.shell.connectivity.snapshot();
        let dismissed = self.shell.connectivity.dismissed();
        let summary = summarize(&snapshot, &dismissed);
        let subtitle = connectivity_tile_subtitle(&snapshot, &dismissed);
        switch_tile_with_opacity(
            super::controls::CARD_TILES,
            &Switchable {
                tinted: super::Center::tints(),
                icon: "network-mesh-symbolic",
                title: tr!("connectivity-shelf-title"),
                subtitle,
                on: snapshot.enabled,
                waiting: summary.active_count > 0,
            },
            connectivity_icon_opacity(snapshot.enabled),
            size,
            heard(ConnectivityEvent::Switch),
            heard(ConnectivityEvent::Open),
        )
    }

    pub(super) fn connectivity_page(&self, style: &Style) -> View<Message> {
        let snapshot = self.shell.connectivity.snapshot();
        let shelf_open = self.shell.connectivity.shelf_open();
        let mut list = Vec::new();
        if snapshot.enabled {
            list.push(choice(
                style,
                Some("file-transfer-symbolic"),
                &tr!("connectivity-shelf-open"),
                shelf_open,
                heard(ConnectivityEvent::OpenShelf),
            ));
            list.push(heading(&tr!("connectivity-shelf-paired-devices"), None));
            append_device_rows(style, &snapshot.devices, &mut list);
        }
        list.push(choice(
            style,
            Some("emblem-system-symbolic"),
            &tr!("connectivity-shelf-settings"),
            false,
            heard(ConnectivityEvent::OpenSettings),
        ));
        page(
            &tr!("connectivity-shelf-title"),
            Some(
                switch(snapshot.enabled)
                    .on_press(heard(ConnectivityEvent::Switch))
                    .align(Align::End, Align::Center),
            ),
            Some(Message::Center(Event::Back)),
            list,
        )
    }
}

fn append_device_rows(
    style: &Style,
    devices: &[crate::connectivity_shelf::model::PairedDeviceInfo],
    list: &mut Vec<View<Message>>,
) {
    if devices.is_empty() {
        list.push(
            label(tr!("connectivity-shelf-no-paired"))
                .font(Font::SMALL)
                .opacity(DIM)
                .margin(Insets {
                    top: 4.0,
                    right: 10.0,
                    bottom: 4.0,
                    left: 10.0,
                })
                .align(Align::Start, Align::Center)
                .into(),
        );
        return;
    }
    for device in devices {
        let subtitle = match device.transport {
            TransportKind::Lan => format!("{} · LAN", device.name),
            TransportKind::Tailscale => format!("{} · Tailscale", device.name),
            TransportKind::Offline => {
                format!("{} · {}", device.name, tr!("connectivity-shelf-offline"))
            }
        };
        list.push(choice(
            style,
            Some(device_kind_icon(&device.kind)),
            &subtitle,
            device.online,
            heard(ConnectivityEvent::OpenShelf),
        ));
    }
}
