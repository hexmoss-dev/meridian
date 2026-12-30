//! Mobile data on the card, while `ModemManager` tells of a modem: a tile
//! switching whether the connection for its SIM comes up by itself, with
//! the operator and what the modem reaches it over under its name; and a
//! page where data on another operator's network is allowed. A SIM with no
//! connection saved for it gets one, to its operator's first access point
//! for the internet, with data on and none abroad.

use meridian_locale::tr;
use std::collections::HashMap;

use futures_util::StreamExt;
use meridian_loop::bus::{object_path, owned};
use meridian_modem::{Gsm, Modem, State};
use meridian_toolkit::{
    Align, View, Widget, WidgetInput, WidgetLayout, empty, style::Style, switch,
};
use serde::Serialize;
use zbus::{Connection, zvariant::DynamicType};

use super::{
    CONNECTION, DEVICE, Link, MANAGER, Network, PATH, SETTINGS, SETTINGS_PATH, UNAVAILABLE, call,
    call_checked, modem_shown,
};
use crate::{
    apps,
    bar::{
        Bars, Message,
        control_center::{
            Page,
            controls::{Switchable, switch_tile},
            parts::{choice_sized, page, section_heading},
        },
    },
    control_center::layout::Size,
    notify,
};

const ON_ICON: &str = "network-cellular-signal-excellent-symbolic";
const OFF_ICON: &str = "network-cellular-disabled-symbolic";
const SETTINGS_PAGE: &str = "mobile-network";

#[derive(Clone, Copy)]
pub(in crate::bar) enum MobileEvent {
    Switch,
    SwitchFailed(u64),
    Roaming,
    Unlock,
    Open,
}

pub(super) fn heard(heard: MobileEvent) -> Message {
    super::heard(super::NetworkEvent::Mobile(heard))
}

async fn tell_no_access_point(operator: String) {
    if let Err(error) = tell_no_access_point_on(operator).await {
        tracing::warn!("a SIM without an access point was not told of: {error}");
    }
}

async fn tell_no_access_point_on(operator: String) -> zbus::Result<()> {
    // MobileEvent from before it is shown, until it is pressed or gone. What is
    // done with others while it is posted cannot be done with it.
    let mut heard = Box::pin(notify::follow().await?);
    let body = if operator.is_empty() {
        tr!("no-access-point-is-known-for")
    } else {
        tr!("no-access-point-is-known-for-2", operator = &operator)
    };
    let open = tr!("open-settings");
    let posted = async {
        notify::post(notify::Notice {
            app: &tr!("mobile-network"),
            replaces: 0,
            icon: "network-cellular-offline-symbolic",
            summary: &tr!("mobile-data-is-not-set-up"),
            body: &body,
            actions: &["default", open.as_str()],
            hints: HashMap::new(),
        })
        .await
    };
    let shown = meridian_loop::bus::draining(posted, &mut heard, drop).await?;
    while let Some(heard) = heard.next().await {
        match heard {
            notify::Event::Invoked(id, _) if id == shown => {
                apps::open_settings_page(SETTINGS_PAGE);
                break;
            }
            notify::Event::Closed(id) if id == shown => break,
            _ => {}
        }
    }
    Ok(())
}

fn status(modem: &Modem, on: bool) -> String {
    match modem.state {
        State::NoSim => tr!("no-sim"),
        State::Unusable => tr!("unavailable"),
        State::Locked => tr!("sim-locked"),
        State::Off => tr!("off"),
        _ if !on => tr!("off"),
        State::Searching => tr!("searching"),
        State::Registered => {
            let over = if modem.roaming {
                Some(tr!("roaming"))
            } else {
                modem.technology.map(|over| over.name().to_owned())
            };
            let told: Vec<String> = [
                Some(modem.operator.clone()).filter(|operator| !operator.is_empty()),
                over,
            ]
            .into_iter()
            .flatten()
            .collect();
            if told.is_empty() {
                tr!("connected")
            } else {
                told.join(" · ")
            }
        }
    }
}

async fn apply_data_on(
    connection: &Connection,
    gsm_path: &str,
    updated: impl Serialize + DynamicType + zbus::Type,
    action: Option<(String, bool, bool)>,
) -> zbus::Result<()> {
    call_checked(connection, gsm_path, CONNECTION, "Update", (updated,)).await?;
    match action {
        Some((link_path, true, activate)) => {
            call_checked(
                connection,
                &link_path,
                "org.freedesktop.DBus.Properties",
                "Set",
                (DEVICE, "Autoconnect", owned(true)),
            )
            .await?;
            if activate {
                call_checked(
                    connection,
                    PATH,
                    MANAGER,
                    "ActivateConnection",
                    (
                        object_path(gsm_path),
                        object_path(&link_path),
                        object_path("/"),
                    ),
                )
                .await?;
            }
        }
        Some((link_path, false, _)) => {
            call_checked(connection, &link_path, DEVICE, "Disconnect", ()).await?;
        }
        None => {}
    }
    Ok(())
}

impl Network {
    pub(in crate::bar::control_center) fn mobile_shows(&self) -> bool {
        !self.modems.is_empty()
    }

    pub(super) fn tile_modem(&self) -> Option<&Modem> {
        modem_shown(&self.modems, &self.snapshot.modem_links)
            .map(|(shown, _)| shown)
            .or(self.modems.first())
            .map(|mobile| &mobile.modem)
    }

    pub(super) fn data_connection(&self) -> Option<&Gsm> {
        let sim = self.tile_modem()?.sim.as_ref();
        Gsm::for_sim(&self.snapshot.gsm, sim.map(|sim| sim.iccid.as_str()))
    }

    fn data_link(&self) -> Option<&Link> {
        let modem = self.tile_modem()?;
        (self.snapshot.modem_links.iter()).find(|link| link.udi == modem.path)
    }

    pub(super) fn raw_data_on(&self) -> bool {
        self.data_connection().is_some_and(Gsm::comes_up)
    }

    pub(super) fn data_on(&self) -> bool {
        self.data_switched
            .map_or_else(|| self.raw_data_on(), |(_, on)| on)
    }

    fn set_data_on(&mut self, on: bool) {
        let (Some(gsm), Some(connection)) = (self.data_connection(), self.connection.clone())
        else {
            return;
        };
        let gsm_path = gsm.path.clone();
        let updated = gsm.with("connection", "autoconnect", Some(owned(on)));
        // Taken down just now, the device may still be read as up.
        let taken_down = self.data_switched.is_some_and(|(_, prev)| !prev);
        let action = match self.data_link() {
            // A device taken down by hand stays down until it is asked,
            // and one with no network yet until it is let come up again.
            Some(link) if on => {
                let down = !link.on() && !link.coming_up();
                Some((
                    link.path.clone(),
                    true,
                    link.state > UNAVAILABLE && (down || taken_down),
                ))
            }
            Some(link) if link.state > UNAVAILABLE => Some((link.path.clone(), false, false)),
            _ => None,
        };
        self.data_switch_gen = self.data_switch_gen.wrapping_add(1);
        let token = self.data_switch_gen;
        self.data_switched = Some((token, on));
        let sender = self.sender.clone();
        meridian_loop::spawn(async move {
            if let Err(error) = apply_data_on(&connection, &gsm_path, updated, action).await {
                tracing::warn!("NetworkManager refused: {error}");
                sender.send(heard(MobileEvent::SwitchFailed(token)));
            }
        });
    }

    pub(super) fn data_switch_failed(&mut self, token: u64) -> bool {
        if self
            .data_switched
            .is_some_and(|(current, _)| current == token)
        {
            self.data_switched = None;
            return true;
        }
        false
    }

    fn switch_roaming(&self) {
        if let Some(gsm) = self.data_connection() {
            self.call(
                &gsm.path,
                CONNECTION,
                "Update",
                (gsm.with("gsm", "home-only", Some(owned(gsm.roams()))),),
            );
        }
    }
}

impl Bars {
    pub(super) fn set_up_mobile_data(&mut self) {
        let network = &mut self.center.network;
        if !network.snapshot.read || network.data_connection().is_some() {
            return;
        }
        let sim = network
            .tile_modem()
            .filter(|modem| {
                matches!(
                    modem.state,
                    State::Off | State::Searching | State::Registered
                )
            })
            .and_then(|modem| modem.sim.clone())
            .filter(|sim| !sim.iccid.is_empty() && !sim.operator_code.is_empty());
        let (Some(connection), Some(sim)) = (network.connection.clone(), sim) else {
            return;
        };
        if !network.set_up.insert(sim.iccid.clone()) {
            return;
        }
        meridian_loop::spawn(async move {
            let (code, operator) = (sim.operator_code.clone(), sim.operator.clone());
            let points = meridian_loop::off_thread(move || {
                meridian_modem::installed_access_points(&code, &operator)
            })
            .await
            .unwrap_or_default();
            match points.first() {
                Some(point) => call(
                    &connection,
                    SETTINGS_PATH,
                    SETTINGS,
                    "AddConnection",
                    (Gsm::settings_for(&sim, point, &tr!("mobile-data")),),
                ),
                None => tell_no_access_point(sim.operator).await,
            }
        });
    }

    pub(super) fn mobile_heard(&mut self, event: MobileEvent) {
        let network = &mut self.center.network;
        match event {
            MobileEvent::Switch => network.set_data_on(!network.data_on()),
            MobileEvent::SwitchFailed(token) => {
                network.data_switch_failed(token);
            }
            MobileEvent::Roaming => network.switch_roaming(),
            // Asked once the card is gone, which would otherwise take the
            // focus back.
            MobileEvent::Unlock => {
                network.sim_lock.ask_again();
                self.menu_closed();
                self.check_sim_lock();
            }
            MobileEvent::Open => self.turn_to(Page::Mobile),
        }
    }

    pub(in crate::bar::control_center) fn mobile_view(&self, size: Size) -> View<Message> {
        let network = &self.center.network;
        let Some(modem) = network.tile_modem() else {
            return empty();
        };
        let on = network.data_on();
        switch_tile(
            crate::bar::control_center::controls::CARD_TILES,
            &Switchable {
                tinted: super::super::Center::tints(),
                icon: if on { ON_ICON } else { OFF_ICON },
                title: tr!("mobile-data"),
                subtitle: status(modem, on),
                on,
                waiting: on && network.data_link().is_some_and(Link::coming_up),
            },
            size,
            heard(MobileEvent::Switch),
            heard(MobileEvent::Open),
        )
    }

    pub(super) fn mobile_choices(
        &self,
        style: &Style,
        include_status: bool,
        compact: bool,
    ) -> Vec<View<Message>> {
        let network = &self.center.network;
        let mut list: Vec<View<Message>> = if include_status {
            network
                .tile_modem()
                .map(|modem| {
                    section_heading(&status(modem, true), None, compact).key("mobile-status")
                })
                .into_iter()
                .collect()
        } else {
            Vec::new()
        };
        if network
            .tile_modem()
            .is_some_and(|modem| modem.state == State::Locked)
        {
            list.push(
                choice_sized(
                    style,
                    Some("system-lock-screen-symbolic"),
                    &tr!("unlock-sim-2"),
                    false,
                    compact,
                    heard(MobileEvent::Unlock),
                )
                .key("mobile-unlock"),
            );
        }
        list.extend(network.data_connection().map(|gsm| {
            choice_sized(
                style,
                None,
                &tr!("data-while-roaming"),
                gsm.roams(),
                compact,
                heard(MobileEvent::Roaming),
            )
            .key("mobile-roaming")
        }));
        list
    }

    pub(in crate::bar::control_center) fn mobile_page(
        &self,
        style: &Style,
        back: Option<Message>,
    ) -> View<Message> {
        let compact = back.is_none();
        let network = &self.center.network;
        page(
            &tr!("mobile-data"),
            Some(
                switch(network.data_on())
                    .on_press(heard(MobileEvent::Switch))
                    .align(Align::End, Align::Center),
            ),
            back,
            self.mobile_choices(style, true, compact),
        )
    }
}

#[cfg(test)]
mod tests;
