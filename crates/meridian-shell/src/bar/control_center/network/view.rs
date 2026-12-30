use meridian_locale::tr;
use meridian_modem::{State, Technology};
use meridian_services::nm::{AccessPoint, Link, SIGNAL_ICONS, UNAVAILABLE};
use meridian_tailscale::Tailnet;
use meridian_toolkit::{
    Align, Font, View, Widget, WidgetAccess, WidgetInput, WidgetLayout, WidgetMotion, label, row,
    style::Style, switch, symbol,
};

use super::{
    MOBILE_TYPES, NetworkEvent, Snapshot, heard, link_shown, mobile, modem_shown, primary_icon,
};
use crate::{
    bar::{
        Bars, Message, Spot,
        applets::{BarSurface, ICON, ICON_SIDES, PROGRAM_SIDES, status_symbol},
        control_center::{
            Center,
            controls::{CARD_TILES, Switchable, switch_tile},
            parts::{choice, choice_sized, heading, page, section_heading},
            view::STATUS_CARD_WIDTH,
        },
    },
    control_center::layout::Size,
};

const INDICATOR_SPACING: f32 = 6.0;

const MOBILE_SIGNAL_ICONS: [&str; 5] = [
    "network-cellular-signal-none-symbolic",
    "network-cellular-signal-weak-symbolic",
    "network-cellular-signal-ok-symbolic",
    "network-cellular-signal-good-symbolic",
    "network-cellular-signal-excellent-symbolic",
];
/// The letters before a modem's bars, small so that they take little of
/// the bar, and how far they are from the bars.
const LETTERS_FONT: Font = Font::HEADING.size(7.0);
const LETTERS_SPACING: f32 = 1.0;

impl Bars {
    pub(in crate::bar::control_center) fn network_view(&self, size: Size) -> View<Message> {
        let network = &self.center.network;
        let snapshot = &network.snapshot;
        let wifi_on = network.effective_wifi_on();
        let link_shown = link_shown(snapshot);
        let subtitle = if let Some(link) = link_shown {
            link.status()
        } else if !wifi_on {
            tr!("off")
        } else {
            network
                .active_point()
                .map_or_else(|| tr!("not-connected"), |point| point.ssid.clone())
        };
        let subtitle = if snapshot.tunnel_up {
            format!("{subtitle} · VPN")
        } else if snapshot.tailnet.as_ref().is_some_and(Tailnet::exiting) {
            format!("{subtitle} · Tailscale")
        } else {
            subtitle
        };
        let icon = if let Some(link) = link_shown {
            link.icon()
        } else if wifi_on {
            "network-wireless-symbolic"
        } else {
            "network-wireless-disabled-symbolic"
        };
        switch_tile(
            CARD_TILES,
            &Switchable {
                tinted: Center::tints(),
                icon,
                title: link_shown.map_or_else(|| tr!("wi-fi"), Link::title),
                subtitle,
                on: network.on(),
                waiting: link_shown.map_or(wifi_on && snapshot.wifi_coming_up, Link::coming_up),
            },
            size,
            heard(NetworkEvent::Switch),
            heard(NetworkEvent::Open),
        )
    }

    pub(in crate::bar::control_center) fn network_page(
        &self,
        style: &Style,
        back: Option<Message>,
    ) -> View<Message> {
        let compact = back.is_none();
        let network = &self.center.network;
        let has_non_mobile = network.shows(self.shell.availability.get().wifi);
        let include_mobile = compact && network.mobile_shows();
        let mobile_primary = include_mobile && !has_non_mobile;
        let mut list = Vec::new();
        link_choices(&network.snapshot, style, compact, &mut list);
        if include_mobile {
            self.mobile_section(style, !mobile_primary, compact, &mut list);
        }
        if !compact {
            vpn_choices(&network.snapshot, style, &mut list);
        }
        wifi_choices(
            &network.snapshot,
            network.effective_wifi_on(),
            style,
            compact,
            &mut list,
        );
        let toggle = if mobile_primary {
            switch(network.data_on())
                .on_press(mobile::heard(mobile::MobileEvent::Switch))
                .align(Align::End, Align::Center)
        } else {
            switch(network.on())
                .on_press(heard(NetworkEvent::Switch))
                .align(Align::End, Align::Center)
        };
        page(&tr!("network"), Some(toggle), back, list)
    }

    fn mobile_section(
        &self,
        style: &Style,
        with_switch: bool,
        compact: bool,
        list: &mut Vec<View<Message>>,
    ) {
        let network = &self.center.network;
        let toggle = with_switch.then(|| {
            switch(network.data_on())
                .tooltip(tr!("mobile-data"))
                .on_press(mobile::heard(mobile::MobileEvent::Switch))
                .align(Align::End, Align::Center)
        });
        list.push(section_heading(&tr!("mobile-data"), toggle, compact).key(("section", "mobile")));
        list.extend(self.mobile_choices(style, false, compact));
    }

    pub(in crate::bar) fn network_applet_view(
        &self,
        style: &Style,
        surface: BarSurface,
        spot: &Spot,
    ) -> Option<View<Message>> {
        let available = self.shell.availability.get();
        let network = &self.center.network;
        let has_non_mobile = network.shows(available.wifi);
        let has_mobile = network.mobile_shows();
        if !(has_non_mobile || has_mobile) {
            return None;
        }
        let indicators = self.network_bar_indicators();
        let sides = if indicators.len() > 1 {
            PROGRAM_SIDES
        } else {
            ICON_SIDES
        };
        let button = self
            .button(
                surface,
                spot,
                row(indicators).spacing(INDICATOR_SPACING).into(),
                sides,
            )
            .tooltip(tr!("network"));
        Some(self.opening_card(style, spot, button, || {
            let content = match standalone_network_popover(has_non_mobile, has_mobile) {
                NetworkPopover::MobileOnly => self.mobile_page(style, None),
                NetworkPopover::Network => self.network_page(style, None),
            };
            self.status_card(&spot.output, STATUS_CARD_WIDTH, content)
        }))
    }

    fn network_bar_indicators(&self) -> Vec<View<Message>> {
        let network = &self.center.network;
        let snapshot = &network.snapshot;
        let wifi_on = network.effective_wifi_on();
        let mut indicators = Vec::new();
        if self.center.airplane {
            indicators.push(status_symbol("airplane-mode-symbolic", false));
        }
        let modem = self.modem_indicator();
        if let Some((shown, up)) = primary_bar_icon(
            snapshot,
            wifi_on,
            network.active_point(),
            modem.is_some(),
            self.center.airplane,
        ) {
            let coming_up =
                (wifi_on && snapshot.wifi_coming_up) || snapshot.links.iter().any(Link::coming_up);
            indicators.push(status_symbol(shown, !up && !coming_up).pulses(!up && coming_up));
        }
        indicators.extend(modem);
        if indicators.is_empty() && network.mobile_shows() {
            indicators.push(status_symbol("network-cellular-disabled-symbolic", true));
        }
        let through = if snapshot.tunnel_up {
            Some("network-vpn-symbolic")
        } else if snapshot.tailnet.as_ref().is_some_and(Tailnet::exiting) {
            Some("network-mesh-symbolic")
        } else {
            None
        };
        indicators.extend(through.map(|through| status_symbol(through, false)));
        indicators
    }

    fn modem_indicator(&self) -> Option<View<Message>> {
        let network = &self.center.network;
        let (shown, carries) = modem_shown(&network.modems, &network.snapshot.modem_links)?;
        let modem = &shown.modem;
        let registered = modem.state == State::Registered;
        let letters = match (registered, modem.roaming, carries) {
            (false, _, _) | (true, false, false) => None,
            (true, true, _) => Some("R"),
            (true, false, true) => modem.technology.map(Technology::letters),
        };
        let bars = symbol(
            MOBILE_SIGNAL_ICONS[if registered { shown.bars } else { 0 }],
            ICON,
        )
        .pulses(!registered)
        .align(Align::Center, Align::Center);
        let letters = letters.map(|letters| {
            label(letters)
                .font(LETTERS_FONT)
                .align(Align::Start, Align::Start)
        });
        Some(
            row![..letters, bars]
                .spacing(LETTERS_SPACING)
                .align(Align::Center, Align::Center)
                .into(),
        )
    }
}

#[cfg(test)]
pub(super) fn network_page_sections(
    snapshot: &Snapshot,
    wifi_on: bool,
    style: &Style,
    in_control_center: bool,
) -> Vec<View<Message>> {
    let compact = !in_control_center;
    let mut list = Vec::new();
    link_choices(snapshot, style, compact, &mut list);
    if in_control_center {
        vpn_choices(snapshot, style, &mut list);
    }
    wifi_choices(snapshot, wifi_on, style, compact, &mut list);
    list
}

fn link_choices(snapshot: &Snapshot, style: &Style, compact: bool, list: &mut Vec<View<Message>>) {
    let (wired, mobile_links): (Vec<&Link>, Vec<&Link>) = snapshot
        .links
        .iter()
        .filter(|link| !compact || !link.wired() || link.state > UNAVAILABLE)
        .partition(|link| link.wired());
    for (section, title, links) in [
        ("wired", tr!("wired"), wired),
        ("mobile-links", tr!("mobile"), mobile_links),
    ] {
        if links.is_empty() {
            continue;
        }
        list.push(section_heading(&title, None, compact).key(("section", section)));
        list.extend(links.into_iter().map(|link| {
            let text = if link.on() {
                link.status()
            } else {
                link.title()
            };
            choice_sized(
                style,
                Some(link.icon()),
                &text,
                link.on(),
                compact,
                heard(NetworkEvent::Link(link.path.clone())),
            )
            .key(("link", link.path.clone()))
        }));
    }
}

fn wifi_choices(
    snapshot: &Snapshot,
    wifi_on: bool,
    style: &Style,
    compact: bool,
    list: &mut Vec<View<Message>>,
) {
    if snapshot.wifi_device.is_none() {
        return;
    }
    let toggle = link_shown(snapshot).is_some().then(|| {
        switch(wifi_on)
            .tooltip(tr!("wi-fi"))
            .on_press(heard(NetworkEvent::WifiSwitch))
            .align(Align::End, Align::Center)
    });
    list.push(section_heading(&tr!("wi-fi"), toggle, compact).key(("section", "wi-fi")));
    if wifi_on {
        list.extend(snapshot.points.iter().map(|point| {
            choice_sized(
                style,
                Some(SIGNAL_ICONS[point.bars]),
                &point.ssid,
                point.path == snapshot.active_point,
                compact,
                heard(NetworkEvent::Join(point.path.clone())),
            )
            .key(("wifi", point.ssid.clone()))
        }));
    }
}

fn vpn_choices(snapshot: &Snapshot, style: &Style, list: &mut Vec<View<Message>>) {
    if !snapshot.vpns.is_empty() || snapshot.tailnet.is_some() {
        list.push(heading(&tr!("vpn"), None).key(("section", "vpn")));
    }
    list.extend(snapshot.vpns.iter().map(|vpn| {
        choice(
            style,
            Some("network-vpn-symbolic"),
            &vpn.name,
            vpn.active.is_some(),
            heard(NetworkEvent::Vpn(vpn.path.clone())),
        )
        .key(("vpn", vpn.path.clone()))
    }));
    let Some(tailnet) = &snapshot.tailnet else {
        return;
    };
    let running = tailnet.running();
    list.push(
        choice(
            style,
            Some("network-mesh-symbolic"),
            "Tailscale",
            running,
            heard(NetworkEvent::Tailscale),
        )
        .key("tailscale"),
    );
    if !running {
        return;
    }
    let offered: Vec<_> = tailnet
        .exit_nodes
        .iter()
        .filter(|node| node.online || tailnet.exit_node.as_ref() == Some(&node.id))
        .collect();
    if offered.is_empty() {
        return;
    }
    list.push(heading(&tr!("exit-node"), None).key(("section", "exit-node")));
    let choices = std::iter::once((None, tr!("none"))).chain(
        offered
            .iter()
            .map(|node| (Some(node.id.clone()), node.name.clone())),
    );
    list.extend(choices.map(|(id, name)| {
        let chosen = tailnet.exit_node == id;
        let key = ("exit-node", id.clone());
        choice(
            style,
            None,
            &name,
            chosen,
            heard(NetworkEvent::ExitNode(id)),
        )
        .key(key)
    }));
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum NetworkPopover {
    MobileOnly,
    Network,
}

pub(super) fn standalone_network_popover(has_non_mobile: bool, has_mobile: bool) -> NetworkPopover {
    if !has_non_mobile && has_mobile {
        NetworkPopover::MobileOnly
    } else {
        NetworkPopover::Network
    }
}

/// Resolves the primary connection icon and whether that connection is up.
/// Wi-Fi takes priority whenever Wi-Fi is enabled and connected, even when
/// Ethernet also holds `NetworkManager`'s primary route.
pub(super) fn primary_bar_icon(
    snapshot: &Snapshot,
    wifi_on: bool,
    active: Option<&AccessPoint>,
    modem_shown: bool,
    airplane: bool,
) -> Option<(&'static str, bool)> {
    if wifi_on && let Some(active) = active {
        return Some((SIGNAL_ICONS[active.bars], true));
    }
    if let Some(icon) = primary_icon(&snapshot.primary)
        .filter(|_| !modem_shown || !MOBILE_TYPES.contains(&snapshot.primary.as_str()))
    {
        return Some((icon, true));
    }
    if let Some(link) = snapshot.links.iter().find(|link| link.on()) {
        return Some((link.icon(), true));
    }
    if airplane {
        return None;
    }
    if snapshot.wifi_device.is_some() {
        let icon = if wifi_on {
            "network-wireless-offline-symbolic"
        } else {
            "network-wireless-disabled-symbolic"
        };
        return Some((icon, false));
    }
    if !snapshot.links.is_empty() {
        return Some(("network-wired-disconnected-symbolic", false));
    }
    None
}
