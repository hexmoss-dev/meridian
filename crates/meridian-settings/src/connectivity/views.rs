//! Landing page sections and level-2 subpage views for Connectivity.

use std::rc::Rc;

use meridian_config::groups;
use meridian_locale::tr;
use meridian_paired::Size;
use meridian_toolkit::{
    Align, Steps, View, Widget, WidgetInput, WidgetLayout, WidgetLook, button, card_list,
    combo_row, icon, list_row, row, section, sections, spin_row, style::DIM, switch_row,
};

use super::{
    Connectivity, DEVICE_NAME_FIELD, DEVICE_SUBPAGE_PREFIX, Message, SUBPAGE_CLIPBOARD,
    SUBPAGE_FILE_SHARING, SUBPAGE_SHELF, SUBPAGE_STREAMING,
    backend::{
        DEFAULT_CONNECT_PORT, DiscoveredDevice, PairedDevice, TransportKind,
        clipboard_policy_index, clipboard_size_choices, display_path, file_policy_index,
    },
};
use crate::{
    rows::{SUFFIX_SPACING, property_row, row_button, subpage_row, text_row},
    streaming::{self, Streaming},
    window::{Message as Shown, SubpageView, Ui},
};

impl Connectivity {
    pub(super) fn landing_view(&self, ui: &Ui) -> View<Shown> {
        let mut items = vec![self.overview_section(ui), self.paired_devices_section()];
        if let Some(nearby) = self.nearby_devices_section() {
            items.push(nearby);
        }
        items.push(self.features_section(ui));
        sections(items).into()
    }

    fn overview_section(&self, ui: &Ui) -> View<Shown> {
        let enabled = self.state.config.enabled;
        let mut rows: Vec<View<Shown>> = vec![
            switch_row(
                tr!("enable-connectivity"),
                enabled,
                Shown::Connectivity(Message::SetEnabled(!enabled)),
            )
            .subtitle(tr!("connectivity-description"))
            .key("connectivity-enabled")
            .into(),
            text_row(
                ui,
                DEVICE_NAME_FIELD,
                tr!("device-name"),
                &self.state.effective_device_name(),
                |name| Shown::Connectivity(Message::SetDeviceName(name)),
            ),
        ];
        if let Some(addresses) = self.state.formatted_addresses() {
            rows.push(
                property_row(tr!("connectivity-addresses"), addresses)
                    .key("connectivity-addresses"),
            );
        }
        rows.push(Self::discovery_row(enabled));
        section(tr!("connectivity"))
            .rows(rows)
            .key("connectivity-overview")
            .into()
    }

    fn discovery_row(enabled: bool) -> View<Shown> {
        let discovery = if enabled {
            tr!("connectivity-discoverable")
        } else {
            tr!("off")
        };
        let mut item = list_row(tr!("connectivity-discovery")).subtitle(discovery);
        if enabled {
            item = item.suffix(
                row_button(
                    "view-refresh-symbolic",
                    &tr!("connectivity-refresh-discovery"),
                    Shown::Connectivity(Message::RefreshDiscovery),
                )
                .key("refresh-discovery"),
            );
        }
        item.key("connectivity-status").into()
    }

    fn paired_devices_section(&self) -> View<Shown> {
        let group = section(tr!("connectivity-paired-devices"))
            .suffix(self.pairing_header_actions())
            .key("paired-devices");
        if self.state.devices.is_empty() {
            return group
                .description(tr!("connectivity-no-paired-devices"))
                .into();
        }
        let rows: Vec<View<Shown>> = self.state.devices.iter().map(paired_device_row).collect();
        group.contents(Some(card_list(rows))).into()
    }

    fn pairing_header_actions(&self) -> View<Shown> {
        let enabled = self.state.config.enabled;
        row([
            row_button(
                "list-add-symbolic",
                &tr!("pair-a-device-2"),
                Shown::Connectivity(Message::StartPairing),
            )
            .enabled(enabled)
            .key("connectivity-pair"),
            row_button(
                "network-workgroup-symbolic",
                &tr!("connectivity-pair-by-address-2"),
                Shown::Connectivity(Message::OpenPairByAddress),
            )
            .enabled(enabled)
            .key("connectivity-pair-address"),
        ])
        .spacing(SUFFIX_SPACING)
        .align(Align::End, Align::Center)
        .into()
    }

    fn nearby_devices_section(&self) -> Option<View<Shown>> {
        if !self.state.config.enabled {
            return None;
        }
        let rows: Vec<View<Shown>> = self
            .state
            .unpaired_discovered()
            .map(discovered_device_row)
            .collect();
        if rows.is_empty() {
            return None;
        }
        Some(
            section(tr!("nearby-devices"))
                .suffix(
                    row_button(
                        "view-refresh-symbolic",
                        &tr!("connectivity-refresh-discovery"),
                        Shown::Connectivity(Message::RefreshDiscovery),
                    )
                    .key("nearby-refresh"),
                )
                .contents(Some(card_list(rows)))
                .key("nearby-devices")
                .into(),
        )
    }

    fn features_section(&self, ui: &Ui) -> View<Shown> {
        let destination = display_path(&self.state.receive_dir_path());
        let shelf_on = self.state.config.shelf_auto_show || self.state.config.shelf_hover_edge;
        let mut rows = vec![
            subpage_row(
                tr!("connectivity-file-sharing"),
                destination,
                SUBPAGE_FILE_SHARING,
                "file-sharing-link",
            ),
            subpage_row(
                tr!("clipboard"),
                self.clipboard_summary(),
                SUBPAGE_CLIPBOARD,
                "clipboard-link",
            ),
            subpage_row(
                tr!("connectivity-shelf"),
                on_off_label(shelf_on),
                SUBPAGE_SHELF,
                "shelf-link",
            ),
        ];
        if ui.availability().streaming {
            let subtitle = self
                .streaming
                .as_ref()
                .and_then(Streaming::allowed_status)
                .map_or_else(String::new, on_off_label);
            rows.push(subpage_row(
                tr!("streaming"),
                subtitle,
                SUBPAGE_STREAMING,
                "streaming-link",
            ));
        }
        section("").rows(rows).key("connectivity-features").into()
    }

    fn clipboard_summary(&self) -> String {
        if self.state.clipboard.locked {
            return tr!("connectivity-clipboard-locked");
        }
        let count = self.state.clipboard_enabled_count();
        let base = if count == 0 {
            tr!("connectivity-clipboard-per-device")
        } else {
            tr!("connectivity-clipboard-devices-count", count = count)
        };
        if let Some(peer) = self.state.clipboard.last_sync_peer.as_deref() {
            let synced = tr!("connectivity-clipboard-last-synced", device = peer);
            format!("{base} · {synced}")
        } else {
            base
        }
    }

    pub(super) fn file_sharing_subpage(&self) -> SubpageView {
        let destination_row = self.destination_folder_row();
        let mut groups_view: Vec<View<Shown>> = vec![
            section(tr!("connectivity-file-sharing"))
                .description(tr!("connectivity-file-sharing-description"))
                .rows([destination_row])
                .key("file-sharing")
                .into(),
        ];
        if let Some(devices) = self.file_sharing_devices_section() {
            groups_view.push(devices);
        }
        SubpageView::new(tr!("connectivity-file-sharing"), sections(groups_view))
    }

    fn destination_folder_row(&self) -> View<Shown> {
        let destination = display_path(&self.state.receive_dir_path());
        let mut suffixes = vec![row_button(
            "folder-open-symbolic",
            &tr!("choose-a-folder"),
            Shown::Connectivity(Message::ChooseDestination),
        )];
        if self.state.has_custom_receive_dir() {
            suffixes.push(
                row_button(
                    "edit-undo-symbolic",
                    &tr!("connectivity-reset-destination"),
                    Shown::Connectivity(Message::ResetDestination),
                )
                .key("reset-destination"),
            );
        }
        list_row(tr!("connectivity-destination-folder"))
            .subtitle(destination)
            .suffixes(suffixes)
            .on_press(Shown::Connectivity(Message::ChooseDestination))
            .key("file-sharing-destination")
            .into()
    }

    fn file_sharing_devices_section(&self) -> Option<View<Shown>> {
        if self.state.devices.is_empty() {
            return None;
        }
        let choices = file_policy_labels();
        let rows: Vec<View<Shown>> = self
            .state
            .devices
            .iter()
            .map(|device| {
                let id = device.id.clone();
                combo_row(
                    device.name.clone(),
                    &choices,
                    file_policy_index(device.file_sharing),
                    move |at| Shown::Connectivity(Message::SetDeviceFileSharing(id.clone(), at)),
                )
                .key(("file-policy", device.id.clone()))
                .into()
            })
            .collect();
        Some(
            section(tr!("connectivity-paired-devices"))
                .rows(rows)
                .key("file-sharing-devices")
                .into(),
        )
    }

    pub(super) fn clipboard_subpage(&self) -> SubpageView {
        let mut groups_view: Vec<View<Shown>> = vec![self.clipboard_settings_section()];
        if let Some(devices) = self.clipboard_devices_section() {
            groups_view.push(devices);
        }
        SubpageView::new(tr!("clipboard"), sections(groups_view))
    }

    fn clipboard_settings_section(&self) -> View<Shown> {
        let text_only = !self.state.config.clipboard_images;
        let offered = clipboard_size_choices(self.state.config.clipboard_max_mib);
        let size_labels: Vec<String> = offered
            .iter()
            .map(|size| tr!("connectivity-size-mib", size = &size.to_string()))
            .collect();
        let chosen_size = offered
            .iter()
            .position(|&size| size == self.state.config.clipboard_max_mib)
            .unwrap_or(2);
        let rows: Vec<View<Shown>> = vec![
            property_row(tr!("connectivity-clipboard-sync"), self.clipboard_summary())
                .key("clipboard-sync"),
            switch_row(
                tr!("connectivity-clipboard-text-only"),
                text_only,
                Shown::Connectivity(Message::SetClipboardTextOnly(!text_only)),
            )
            .subtitle(tr!("connectivity-clipboard-text-only-subtitle"))
            .key("clipboard-text-only")
            .into(),
            combo_row(
                tr!("connectivity-clipboard-max-size"),
                &size_labels,
                chosen_size,
                |at| Shown::Connectivity(Message::SetClipboardMaxSize(at)),
            )
            .key("clipboard-max-size")
            .into(),
        ];
        section(tr!("clipboard")).rows(rows).key("clipboard").into()
    }

    fn clipboard_devices_section(&self) -> Option<View<Shown>> {
        if self.state.devices.is_empty() {
            return None;
        }
        let choices = clipboard_policy_labels();
        let rows: Vec<View<Shown>> = self
            .state
            .devices
            .iter()
            .map(|device| {
                let id = device.id.clone();
                combo_row(
                    device.name.clone(),
                    &choices,
                    clipboard_policy_index(device.clipboard),
                    move |at| Shown::Connectivity(Message::SetDeviceClipboard(id.clone(), at)),
                )
                .key(("clipboard-policy", device.id.clone()))
                .into()
            })
            .collect();
        Some(
            section(tr!("connectivity-paired-devices"))
                .rows(rows)
                .key("clipboard-devices")
                .into(),
        )
    }

    pub(super) fn shelf_subpage(&self) -> SubpageView {
        let cfg = &self.state.config;
        let dwell_steps = Steps::new(
            f64::from(*groups::Connectivity::SHELF_DWELL_MS.start()),
            f64::from(*groups::Connectivity::SHELF_DWELL_MS.end()),
            50.0,
        );
        let rows: Vec<View<Shown>> = vec![
            switch_row(
                tr!("connectivity-shelf-auto-show"),
                cfg.shelf_auto_show,
                Shown::Connectivity(Message::SetShelfAutoShow(!cfg.shelf_auto_show)),
            )
            .subtitle(tr!("connectivity-shelf-auto-show-subtitle"))
            .key("shelf-on-receive")
            .into(),
            switch_row(
                tr!("connectivity-shelf-top-hover"),
                cfg.shelf_hover_edge,
                Shown::Connectivity(Message::SetShelfTopHover(!cfg.shelf_hover_edge)),
            )
            .subtitle(tr!("connectivity-shelf-top-hover-subtitle"))
            .key("shelf-on-hover")
            .into(),
            spin_row(
                tr!("connectivity-shelf-dwell"),
                f64::from(cfg.shelf_dwell_ms),
                dwell_steps,
                |value| {
                    Shown::Connectivity(Message::SetShelfDwellMs(value.round().max(0.0) as u32))
                },
            )
            .subtitle(tr!("connectivity-shelf-dwell-subtitle"))
            .enabled(cfg.shelf_hover_edge)
            .key("shelf-dwell-ms")
            .into(),
        ];
        let content = sections([section(tr!("connectivity-shelf"))
            .description(tr!("connectivity-shelf-description"))
            .rows(rows)
            .key("shelf")]);
        SubpageView::new(tr!("connectivity-shelf"), content)
    }

    pub(super) fn device_subpage(&self, ui: &Ui, id: &str) -> Option<SubpageView> {
        let device = self.state.device(id)?;
        let mut body_sections: Vec<View<Shown>> = vec![device_capabilities_section(ui, device)];
        if ui.availability().streaming {
            body_sections.push(self.device_streaming_section(device));
        }
        let forget = button(tr!("connectivity-forget-device"))
            .large()
            .destructive()
            .on_press(Shown::Both(Rc::from([
                Shown::Connectivity(Message::ForgetDevice(device.id.clone())),
                Shown::PopSubpage,
            ])))
            .align(Align::Center, Align::Center)
            .key("forget-device");
        body_sections.push(forget.into());
        let subtitle = device_status_subtitle(device);
        Some(SubpageView::new(device.name.clone(), sections(body_sections)).subtitle(subtitle))
    }

    fn device_streaming_section(&self, device: &PairedDevice) -> View<Shown> {
        let panel = self.effective_panel();
        let size_id = device.id.clone();
        let sizes: Vec<String> = Size::ALL
            .iter()
            .map(|&size| streaming::size_name(size, panel.as_ref()))
            .collect();
        let size_at = Size::ALL
            .iter()
            .position(|&size| size == device.stream_size)
            .unwrap_or(0);
        let offered = streaming::rates(panel.map_or(60_000, |p| p.millihertz));
        let rates = streaming::rate_names(&offered);
        let rate_at = device
            .stream_millihertz
            .and_then(|asked| offered.iter().position(|&rate| rate == asked))
            .map_or(0, |at| at + 1);
        let rate_id = device.id.clone();
        let rows: Vec<View<Shown>> = vec![
            combo_row(tr!("size"), &sizes, size_at, move |at| {
                Shown::Connectivity(Message::SetDeviceStreamSize(size_id.clone(), at))
            })
            .key("device-stream-size")
            .into(),
            combo_row(tr!("refresh-rate"), &rates, rate_at, move |at| {
                Shown::Connectivity(Message::SetDeviceStreamRate(rate_id.clone(), at))
            })
            .key("device-stream-rate")
            .into(),
            device_quality_row(device),
        ];
        section(tr!("streaming"))
            .rows(rows)
            .key("device-streaming-options")
            .into()
    }
}

fn device_capabilities_section(ui: &Ui, device: &PairedDevice) -> View<Shown> {
    let file_choices = file_policy_labels();
    let clipboard_choices = clipboard_policy_labels();
    let file_id = device.id.clone();
    let clipboard_id = device.id.clone();
    let mut rows: Vec<View<Shown>> = vec![
        combo_row(
            tr!("connectivity-file-sharing"),
            &file_choices,
            file_policy_index(device.file_sharing),
            move |at| Shown::Connectivity(Message::SetDeviceFileSharing(file_id.clone(), at)),
        )
        .key("device-file-sharing")
        .into(),
        combo_row(
            tr!("connectivity-clipboard-direction"),
            &clipboard_choices,
            clipboard_policy_index(device.clipboard),
            move |at| Shown::Connectivity(Message::SetDeviceClipboard(clipboard_id.clone(), at)),
        )
        .key("device-clipboard")
        .into(),
    ];
    if ui.availability().streaming {
        let allow = device.allow_streaming;
        rows.push(
            switch_row(
                tr!("connectivity-allow-streaming"),
                allow,
                Shown::Connectivity(Message::SetDeviceStreaming(device.id.clone(), !allow)),
            )
            .subtitle(tr!("connectivity-allow-streaming-subtitle"))
            .key("device-allow-streaming")
            .into(),
        );
    }
    section("").rows(rows).key("device-capabilities").into()
}

fn device_quality_row(device: &PairedDevice) -> View<Shown> {
    match device.stream_qualities {
        Some(true) => {
            let names: Vec<String> = streaming::QUALITIES
                .into_iter()
                .map(streaming::quality_name)
                .collect();
            let chosen = streaming::QUALITIES
                .iter()
                .position(|&quality| quality == device.stream_quality)
                .unwrap_or(0);
            let id = device.id.clone();
            combo_row(tr!("quality"), &names, chosen, move |at| {
                Shown::Connectivity(Message::SetDeviceStreamQuality(id.clone(), at))
            })
            .key("device-stream-quality")
            .into()
        }
        offered => list_row(tr!("quality"))
            .subtitle(if offered.is_some() {
                tr!("the-pcs-encoder-has-one-quality")
            } else {
                tr!("automatic-until-the-pc-tells-what")
            })
            .key("device-stream-quality")
            .into(),
    }
}

fn device_status_subtitle(device: &PairedDevice) -> String {
    let status = match device.transport {
        TransportKind::Lan => tr!("local-network"),
        TransportKind::Tailscale => "Tailscale".to_owned(),
        TransportKind::Offline => tr!("connectivity-device-offline"),
    };
    let address = device.primary_address();
    if address.is_empty() {
        status
    } else {
        format!("{status} · {address}")
    }
}

fn paired_device_row(device: &PairedDevice) -> View<Shown> {
    let subpage = format!("{DEVICE_SUBPAGE_PREFIX}{}", device.id);
    list_row(device.name.clone())
        .subtitle(device_status_subtitle(device))
        .prefix(icon("computer-symbolic", 24.0))
        .suffix(
            icon("go-next-symbolic", 16.0)
                .opacity(DIM)
                .align(Align::Center, Align::Center),
        )
        .on_press(Shown::PushSubpage(subpage))
        .key(("paired-device", device.id.clone()))
        .into()
}

fn discovered_device_row(peer: &DiscoveredDevice) -> View<Shown> {
    let subtitle = if peer.port == DEFAULT_CONNECT_PORT {
        peer.address.clone()
    } else {
        format!("{}:{}", peer.address, peer.port)
    };
    let name = if peer.name.is_empty() {
        peer.address.clone()
    } else {
        peer.name.clone()
    };
    list_row(name.clone())
        .subtitle(subtitle)
        .prefix(icon("computer-symbolic", 24.0))
        .suffix(
            button(tr!("connectivity-pair"))
                .on_press(Shown::Connectivity(Message::RequestPairPeer {
                    name,
                    address: peer.address.clone(),
                    port: peer.port,
                }))
                .key(("pair-discovered", peer.id.clone())),
        )
        .key(("discovered-device", peer.id.clone()))
        .into()
}

fn file_policy_labels() -> [String; 3] {
    [
        tr!("connectivity-accept-ask"),
        tr!("connectivity-accept-auto"),
        tr!("off"),
    ]
}

fn clipboard_policy_labels() -> [String; 4] {
    [
        tr!("off"),
        tr!("connectivity-direction-send"),
        tr!("connectivity-direction-receive"),
        tr!("connectivity-direction-both"),
    ]
}

fn on_off_label(on: bool) -> String {
    if on { tr!("on") } else { tr!("off") }
}
