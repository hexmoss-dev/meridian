use meridian_locale::tr;
use meridian_modem::{State, Technology};
use meridian_services::nm::{Link, SIGNAL_ICONS};
use meridian_tailscale::Tailnet;
use meridian_toolkit::{
    Align, Font, View, WidgetAccess, WidgetInput, WidgetLayout, WidgetMotion, label, row,
    style::Style, switch, symbol,
};

use super::{MOBILE_TYPES, NetworkEvent, heard, link_shown, modem_shown, primary_icon};
use crate::{
    bar::{
        Bars, Message,
        applets::ICON,
        control_center::{
            Center, Event,
            controls::{CARD_TILES, Switchable, switch_tile},
            parts::{choice, heading, page},
        },
    },
    control_center::layout::Size,
};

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
        let link_shown = link_shown(snapshot);
        let subtitle = if let Some(link) = link_shown {
            link.status()
        } else if !snapshot.wifi_on {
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
        } else if snapshot.wifi_on {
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
                waiting: link_shown.map_or(snapshot.wifi_coming_up, Link::coming_up),
            },
            size,
            heard(NetworkEvent::Switch),
            heard(NetworkEvent::Open),
        )
    }

    pub(in crate::bar::control_center) fn network_page(&self, style: &Style) -> View<Message> {
        let network = &self.center.network;
        let snapshot = &network.snapshot;
        let mut list = Vec::new();
        let (wired, mobile): (Vec<&Link>, Vec<&Link>) =
            snapshot.links.iter().partition(|link| link.wired());
        for (title, links) in [(tr!("wired"), wired), (tr!("mobile"), mobile)] {
            if links.is_empty() {
                continue;
            }
            list.push(heading(&title, None));
            list.extend(links.into_iter().map(|link| {
                let text = if link.on() {
                    link.status()
                } else {
                    link.title()
                };
                choice(
                    style,
                    Some(link.icon()),
                    &text,
                    link.on(),
                    heard(NetworkEvent::Link(link.path.clone())),
                )
            }));
        }
        self.vpn_choices(style, &mut list);
        if snapshot.wifi_device.is_some() {
            let switch = link_shown(snapshot).is_some().then(|| {
                switch(snapshot.wifi_on)
                    .tooltip(tr!("wi-fi"))
                    .on_press(heard(NetworkEvent::WifiSwitch))
                    .align(Align::End, Align::Center)
            });
            list.push(heading(&tr!("wi-fi"), switch));
            if snapshot.wifi_on {
                list.extend(snapshot.points.iter().map(|point| {
                    choice(
                        style,
                        Some(SIGNAL_ICONS[point.bars]),
                        &point.ssid,
                        point.path == snapshot.active_point,
                        heard(NetworkEvent::Join(point.path.clone())),
                    )
                }));
            }
        }
        page(
            &tr!("network"),
            Some(
                switch(network.on())
                    .on_press(heard(NetworkEvent::Switch))
                    .align(Align::End, Align::Center),
            ),
            Message::Center(Event::Back),
            list,
        )
    }

    fn vpn_choices(&self, style: &Style, list: &mut Vec<View<Message>>) {
        let snapshot = &self.center.network.snapshot;
        if !snapshot.vpns.is_empty() || snapshot.tailnet.is_some() {
            list.push(heading(&tr!("vpn"), None));
        }
        list.extend(snapshot.vpns.iter().map(|vpn| {
            choice(
                style,
                Some("network-vpn-symbolic"),
                &vpn.name,
                vpn.active.is_some(),
                heard(NetworkEvent::Vpn(vpn.path.clone())),
            )
        }));
        let Some(tailnet) = &snapshot.tailnet else {
            return;
        };
        let running = tailnet.running();
        list.push(choice(
            style,
            Some("network-mesh-symbolic"),
            "Tailscale",
            running,
            heard(NetworkEvent::Tailscale),
        ));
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
        list.push(heading(&tr!("exit-node"), None));
        let choices = std::iter::once((None, tr!("none"))).chain(
            offered
                .iter()
                .map(|node| (Some(node.id.clone()), node.name.clone())),
        );
        list.extend(choices.map(|(id, name)| {
            let chosen = tailnet.exit_node == id;
            choice(
                style,
                None,
                &name,
                chosen,
                heard(NetworkEvent::ExitNode(id)),
            )
        }));
    }

    pub(in crate::bar::control_center) fn network_indicators(&self) -> Vec<View<Message>> {
        let network = &self.center.network;
        let snapshot = &network.snapshot;
        let active = network.active_point();
        let wifi_in_use = snapshot.primary == "802-11-wireless";
        let mut indicators = Vec::new();
        let modem = self.modem_indicator();
        // A modem's own signal stands for the connection over it.
        let primary = primary_icon(&snapshot.primary)
            .filter(|_| modem.is_none() || !MOBILE_TYPES.contains(&snapshot.primary.as_str()));
        let shown = primary.or_else(|| {
            if let (true, Some(active)) = (wifi_in_use, active) {
                Some(SIGNAL_ICONS[active.bars])
            } else if snapshot.wifi_on && snapshot.wifi_device.is_some() {
                Some("network-wireless-offline-symbolic")
            } else if !snapshot.links.is_empty() {
                Some("network-wired-disconnected-symbolic")
            } else {
                None
            }
        });
        if let Some(shown) = shown {
            let up = primary.is_some() || (wifi_in_use && active.is_some());
            let coming_up = snapshot.wifi_coming_up || snapshot.links.iter().any(Link::coming_up);
            indicators.push(
                symbol(shown, ICON)
                    .pulses(!up && coming_up)
                    .align(Align::Center, Align::Center),
            );
        }
        indicators.extend(modem);
        let through = if snapshot.tunnel_up {
            Some("network-vpn-symbolic")
        } else if snapshot.tailnet.as_ref().is_some_and(Tailnet::exiting) {
            Some("network-mesh-symbolic")
        } else {
            None
        };
        indicators.extend(
            through.map(|through| symbol(through, ICON).align(Align::Center, Align::Center)),
        );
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
