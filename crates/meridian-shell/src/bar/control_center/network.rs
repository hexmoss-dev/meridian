//! The network on the card and the bar, from `NetworkManager` over D-Bus:
//! one tile, for a link other than Wi-Fi (a cable, a phone's over USB or
//! Bluetooth, a mobile modem) while it is the one in use or there is no
//! Wi-Fi device, and for Wi-Fi otherwise, whose page has, in sections,
//! every such link, the VPNs set up, Tailscale and its exit nodes, and
//! Wi-Fi with the networks in reach to join, switched on and off there
//! while the tile is for a link; and an icon for the connection in use,
//! with another while the traffic leaves through a VPN or an exit node.
//! A modem `ModemManager` tells of has its signal's bars there too, with
//! the letters of what it reaches its network over while it carries data.
//! Such a modem has a tile of its own (`mobile`) and is no link here.
//! What `NetworkManager` says is read in the background, once for any
//! number of changes close together.

mod bus;
mod mobile;
mod sim_lock;
mod view;

use meridian_locale::tr;
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    rc::Rc,
    time::Duration,
};

use futures_util::StreamExt;
use meridian_loop::bus::{object_path, owned};
use meridian_modem::{Modem, State};
use meridian_services::nm::{
    self, AccessPoint, CONNECTION, DEVICE, Link, LinkKind, MANAGER, PATH, SERVICE, SETTINGS,
    SETTINGS_PATH, UNAVAILABLE, WIRELESS, signal_bars, signal_bars_from, state_rank,
    strongest_access_points,
};
use meridian_tailscale::Tailnet;
use meridian_toolkit::{Sender, Task, Timer};
use serde::Serialize;
use zbus::{Connection, DynamicType, OwnedObjectPath, OwnedVariant};

#[cfg(test)]
use self::bus::should_forward_strength;
use self::bus::{call, call_checked, said, saved_connection, snapshot};
use super::{Event, Page};
use crate::{
    apps,
    bar::{Bars, Message},
    question::{Answer, Question, Typed},
};

const WIRED_TYPES: [&str; 5] = ["802-3-ethernet", "bond", "bridge", "vlan", "pppoe"];
const MOBILE_TYPES: [&str; 2] = ["gsm", "cdma"];
const CONNECTION_ACTIVATING: u32 = 1;
const CONNECTION_ACTIVATED: u32 = 2;
const SETTLE_MSEC: u64 = 100;

#[derive(Debug, Clone, PartialEq)]
pub(in crate::bar) struct Mobile {
    modem: Modem,
    bars: usize,
}

#[derive(Debug, Clone, PartialEq)]
struct Vpn {
    path: String,
    name: String,
    active: Option<(String, u32)>,
}

impl Vpn {
    fn up(&self) -> bool {
        matches!(self.active, Some((_, CONNECTION_ACTIVATED)))
    }
}

fn chosen(links: &[Link]) -> Option<&Link> {
    links.iter().rev().max_by_key(|link| state_rank(link.state))
}

#[derive(Debug, Clone, Default)]
pub(in crate::bar) struct Snapshot {
    read: bool,
    links: Vec<Link>,
    modem_links: Vec<Link>,
    gsm: Vec<meridian_modem::Gsm>,
    wifi_device: Option<String>,
    wifi_on: bool,
    wifi_coming_up: bool,
    primary: String,
    points: Vec<AccessPoint>,
    in_reach: Vec<AccessPoint>,
    active_point: String,
    vpns: Vec<Vpn>,
    tunnel_up: bool,
    tailnet: Option<Tailnet>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum SwitchTarget {
    Wifi,
    Link(String),
}

#[derive(Clone)]
pub(in crate::bar) enum NetworkEvent {
    Connected(Connection),
    Running(bool),
    Changed,
    Modems(Vec<Modem>),
    Mobile(mobile::MobileEvent),
    SimLock(sim_lock::SimLockEvent),
    Strength(String, u8),
    Settled,
    Read(Box<Snapshot>),
    Switch,
    SwitchFailed(u64),
    WifiSwitch,
    WifiSwitchFailed(u64),
    Link(String),
    Vpn(String),
    VpnAsked(String, Option<String>),
    Tailscale,
    ExitNode(Option<String>),
    Refused,
    Join(String),
    Saved(AccessPoint, Option<String>),
    Open,
}

pub(super) struct Network {
    sender: Sender<Message>,
    connection: Option<Connection>,
    running: bool,
    snapshot: Snapshot,
    modems: Vec<Mobile>,
    switched: Option<(u64, SwitchTarget, bool)>,
    switch_gen: u64,
    wifi_switched: Option<(u64, bool)>,
    wifi_switch_gen: u64,
    data_switched: Option<(u64, bool)>,
    data_switch_gen: u64,
    set_up: HashSet<String>,
    sim_lock: sim_lock::SimLock,
    vpn_asked: HashMap<String, bool>,
    settling: Option<Timer>,
    reading: Option<meridian_loop::Task>,
    _starting: meridian_loop::Task,
    _tailscale: Task,
    following: Vec<Task>,
    watch_all_strengths: Rc<Cell<bool>>,
    active_point: Rc<RefCell<String>>,
}

fn heard(heard: NetworkEvent) -> Message {
    Message::Center(Event::Network(heard))
}

impl Network {
    pub(super) fn new(sender: &Sender<Message>) -> Self {
        let reached = sender.clone();
        let starting = meridian_loop::Task::start(async move {
            match meridian_loop::bus::system().await {
                Ok(connection) => reached.send(heard(NetworkEvent::Connected(connection))),
                Err(error) => tracing::warn!("the network is not followed: {error}"),
            }
        });
        let changed = sender.clone();
        Self {
            sender: sender.clone(),
            connection: None,
            running: false,
            snapshot: Snapshot::default(),
            modems: Vec::new(),
            switched: None,
            switch_gen: 0,
            wifi_switched: None,
            wifi_switch_gen: 0,
            data_switched: None,
            data_switch_gen: 0,
            set_up: HashSet::new(),
            sim_lock: sim_lock::SimLock::default(),
            vpn_asked: HashMap::new(),
            settling: None,
            reading: None,
            _starting: starting,
            _tailscale: sender.spawn(async move {
                let mut tailscale = meridian_tailscale::follow();
                while tailscale.next().await.is_some() {
                    changed.send(heard(NetworkEvent::Changed));
                }
                heard(NetworkEvent::Changed)
            }),
            following: Vec::new(),
            watch_all_strengths: Rc::new(Cell::new(false)),
            active_point: Rc::default(),
        }
    }

    pub(super) fn set_watching_strengths(&self, watching: bool) {
        self.watch_all_strengths.set(watching);
    }

    pub(super) fn apply_strength(
        &mut self,
        path: &str,
        strength: u8,
        showing_network_page: bool,
    ) -> bool {
        let snapshot = &mut self.snapshot;
        let Some(point) = snapshot
            .in_reach
            .iter_mut()
            .find(|point| point.path == path)
        else {
            return false;
        };
        let old_bars = point.bars;
        point.strength = strength;
        let new_bars = signal_bars_from(old_bars, strength);
        point.bars = new_bars;
        if !showing_network_page {
            return apply_closed_strength(snapshot, path, strength, old_bars, new_bars);
        }
        let before: Vec<(String, usize)> = snapshot
            .points
            .iter()
            .map(|point| (point.path.clone(), point.bars))
            .collect();
        snapshot.points = strongest_access_points(&snapshot.in_reach, &snapshot.active_point);
        snapshot.points.len() != before.len()
            || snapshot
                .points
                .iter()
                .zip(before.iter())
                .any(|(point, (old_path, old_bars))| {
                    point.path != *old_path || point.bars != *old_bars
                })
    }

    pub(super) fn shows(&self, wifi_available: bool) -> bool {
        (wifi_available && self.snapshot.wifi_device.is_some()) || !self.snapshot.links.is_empty()
    }

    pub(super) fn settings_page(&self) -> &'static str {
        if link_shown(&self.snapshot).is_some() {
            "network"
        } else {
            "wifi"
        }
    }

    fn on(&self) -> bool {
        match &self.switched {
            Some((_, SwitchTarget::Link(path), on))
                if link_shown(&self.snapshot).is_some_and(|link| link.path == *path) =>
            {
                *on
            }
            Some((_, SwitchTarget::Wifi, on)) if link_shown(&self.snapshot).is_none() => *on,
            _ => link_shown(&self.snapshot).map_or_else(|| self.effective_wifi_on(), Link::on),
        }
    }

    pub(super) fn effective_wifi_on(&self) -> bool {
        if let Some((_, on)) = self.wifi_switched {
            return on;
        }
        if let Some((_, SwitchTarget::Wifi, on)) = &self.switched {
            return *on;
        }
        self.snapshot.wifi_on
    }

    fn active_point(&self) -> Option<&AccessPoint> {
        let snapshot = &self.snapshot;
        (snapshot.points.iter()).find(|point| point.path == snapshot.active_point)
    }

    fn modems_told(&mut self, modems: Vec<Modem>) {
        self.modems = modems
            .into_iter()
            .map(|modem| {
                let shown = (self.modems.iter()).find(|shown| shown.modem.path == modem.path);
                Mobile {
                    bars: shown.map_or_else(
                        || signal_bars(modem.signal),
                        |shown| signal_bars_from(shown.bars, modem.signal),
                    ),
                    modem,
                }
            })
            .collect();
    }

    fn sort_modem_links(&mut self) {
        let snapshot = &mut self.snapshot;
        if self.modems.is_empty() {
            snapshot.links.append(&mut snapshot.modem_links);
        } else {
            let (modems, links) = std::mem::take(&mut snapshot.links)
                .into_iter()
                .partition(|link| link.kind == LinkKind::Mobile);
            snapshot.links = links;
            snapshot.modem_links.extend::<Vec<Link>>(modems);
        }
    }

    fn call(
        &self,
        path: &str,
        interface: &str,
        method: &str,
        body: impl Serialize + DynamicType + 'static,
    ) {
        if let Some(connection) = &self.connection {
            call(connection, path, interface, method, body);
        }
    }

    fn set_link_on(&self, link: &Link, on: bool) {
        if on {
            self.call(
                PATH,
                MANAGER,
                "ActivateConnection",
                (object_path("/"), object_path(&link.path), object_path("/")),
            );
        } else {
            self.call(&link.path, DEVICE, "Disconnect", ());
        }
    }

    fn switch_primary(&mut self, on: bool) {
        let Some(connection) = self.connection.clone() else {
            return;
        };
        let link = link_shown(&self.snapshot).map(|link| link.path.clone());
        let target = link
            .as_ref()
            .map_or(SwitchTarget::Wifi, |path| SwitchTarget::Link(path.clone()));
        if matches!(target, SwitchTarget::Wifi) {
            self.wifi_switched = None;
        }
        self.switch_gen = self.switch_gen.wrapping_add(1);
        let token = self.switch_gen;
        self.switched = Some((token, target, on));
        let sender = self.sender.clone();
        meridian_loop::spawn(async move {
            let result = match link {
                Some(path) if on => {
                    call_checked(
                        &connection,
                        PATH,
                        MANAGER,
                        "ActivateConnection",
                        (object_path("/"), object_path(&path), object_path("/")),
                    )
                    .await
                }
                Some(path) => call_checked(&connection, &path, DEVICE, "Disconnect", ()).await,
                None => {
                    call_checked(
                        &connection,
                        PATH,
                        "org.freedesktop.DBus.Properties",
                        "Set",
                        (MANAGER, "WirelessEnabled", owned(on)),
                    )
                    .await
                }
            };
            if let Err(error) = result {
                tracing::warn!("NetworkManager refused: {error}");
                sender.send(heard(NetworkEvent::SwitchFailed(token)));
            }
        });
    }

    fn switch_failed(&mut self, token: u64) -> bool {
        if self
            .switched
            .as_ref()
            .is_some_and(|(current, ..)| *current == token)
        {
            self.switched = None;
            return true;
        }
        false
    }

    fn switch_wifi(&mut self, on: bool) {
        let Some(connection) = self.connection.clone() else {
            return;
        };
        if matches!(self.switched, Some((_, SwitchTarget::Wifi, _))) {
            self.switched = None;
        }
        self.wifi_switch_gen = self.wifi_switch_gen.wrapping_add(1);
        let token = self.wifi_switch_gen;
        self.wifi_switched = Some((token, on));
        let sender = self.sender.clone();
        meridian_loop::spawn(async move {
            let result = call_checked(
                &connection,
                PATH,
                "org.freedesktop.DBus.Properties",
                "Set",
                (MANAGER, "WirelessEnabled", owned(on)),
            )
            .await;
            if let Err(error) = result {
                tracing::warn!("NetworkManager refused: {error}");
                sender.send(heard(NetworkEvent::WifiSwitchFailed(token)));
            }
        });
    }

    fn wifi_switch_failed(&mut self, token: u64) -> bool {
        if self
            .wifi_switched
            .is_some_and(|(current, _)| current == token)
        {
            self.wifi_switched = None;
            return true;
        }
        false
    }

    fn reconcile_switches(&mut self) {
        if !self.running {
            self.switched = None;
            self.wifi_switched = None;
            self.data_switched = None;
            return;
        }
        let primary_settled = match &self.switched {
            Some((_, SwitchTarget::Wifi, wanted)) => {
                self.snapshot.wifi_device.is_none() || self.snapshot.wifi_on == *wanted
            }
            Some((_, SwitchTarget::Link(path), wanted)) => self
                .snapshot
                .links
                .iter()
                .find(|link| link.path == *path)
                .is_none_or(|link| link.on() == *wanted),
            None => false,
        };
        if primary_settled {
            self.switched = None;
        }
        if self.snapshot.wifi_device.is_none()
            || self
                .wifi_switched
                .is_some_and(|(_, wanted)| self.snapshot.wifi_on == wanted)
        {
            self.wifi_switched = None;
        }
        if self.data_connection().is_none()
            || self
                .data_switched
                .is_some_and(|(_, wanted)| self.raw_data_on() == wanted)
        {
            self.data_switched = None;
        }
    }

    fn apply_snapshot(&mut self, mut snapshot: Snapshot) {
        self.reading = None;
        for point in &mut snapshot.in_reach {
            if let Some(shown) = self
                .snapshot
                .in_reach
                .iter()
                .find(|shown| shown.path == point.path)
            {
                point.bars = signal_bars_from(shown.bars, point.strength);
            }
        }
        snapshot.points = strongest_access_points(&snapshot.in_reach, &snapshot.active_point);
        self.active_point.replace(snapshot.active_point.clone());
        self.snapshot = snapshot;
        self.sort_modem_links();
        self.reconcile_switches();
    }

    pub(super) fn wifi_on(&self) -> bool {
        self.snapshot.wifi_device.is_some() && self.effective_wifi_on()
    }

    pub(super) fn set_wifi_on(&mut self, on: bool) {
        self.switch_wifi(on);
    }

    pub(super) fn set_modems_on(&self, on: bool) {
        self.call(
            PATH,
            "org.freedesktop.DBus.Properties",
            "Set",
            (MANAGER, "WwanEnabled", owned(on)),
        );
    }
}

impl Bars {
    pub(in crate::bar) fn network_open(&self) -> bool {
        self.open
            .as_ref()
            .is_some_and(|open| meridian_applets::kind(&open.instance) == "network")
    }

    pub(in crate::bar) fn open_network_scan(&mut self) {
        self.center.network.set_watching_strengths(true);
        if let Some(device) = &self.center.network.snapshot.wifi_device {
            self.center.network.call(
                device,
                WIRELESS,
                "RequestScan",
                (HashMap::<String, OwnedVariant>::new(),),
            );
        }
        self.read_network();
    }

    pub(super) fn network_heard(&mut self, event: NetworkEvent) -> bool {
        match event {
            NetworkEvent::Changed => {
                self.network_changed();
                return false;
            }
            NetworkEvent::Strength(path, strength) => {
                let showing_network =
                    (self.center_open() && self.center.showing_network()) || self.network_open();
                return self
                    .center
                    .network
                    .apply_strength(&path, strength, showing_network);
            }
            NetworkEvent::Settled => {
                self.center.network.settling = None;
                self.read_network();
                return false;
            }
            NetworkEvent::Connected(connection) => self.network_connected(connection),
            NetworkEvent::Running(running) => {
                self.center.network.running = running;
                if !running {
                    self.center.network.reconcile_switches();
                }
                self.network_changed();
            }
            NetworkEvent::Modems(modems) => {
                self.shell.modem.set(!modems.is_empty());
                self.center.network.modems_told(modems);
                self.center.network.sort_modem_links();
                self.center.place_mobile_data();
                self.center.place_airplane_mode();
                self.set_up_mobile_data();
                self.check_sim_lock();
                self.close_network_if_absent();
            }
            NetworkEvent::Mobile(heard) => self.mobile_heard(heard),
            NetworkEvent::SimLock(heard) => self.sim_lock_heard(heard),
            NetworkEvent::Read(snapshot) => self.network_read(*snapshot),
            NetworkEvent::Switch => {
                let network = &mut self.center.network;
                let on = !network.on();
                network.switch_primary(on);
            }
            NetworkEvent::SwitchFailed(token) => {
                return self.center.network.switch_failed(token);
            }
            NetworkEvent::WifiSwitch => {
                let network = &mut self.center.network;
                let on = !network.effective_wifi_on();
                network.switch_wifi(on);
            }
            NetworkEvent::WifiSwitchFailed(token) => {
                return self.center.network.wifi_switch_failed(token);
            }
            NetworkEvent::Link(path) => {
                let network = &self.center.network;
                if let Some(link) = (network.snapshot.links.iter()).find(|link| link.path == path) {
                    network.set_link_on(link, !link.on());
                }
            }
            NetworkEvent::Vpn(path) => self.switch_vpn(&path),
            NetworkEvent::VpnAsked(path, active) => self.vpn_answered(&path, active),
            NetworkEvent::Tailscale => {
                if let Some(tailnet) = &self.center.network.snapshot.tailnet {
                    let running = tailnet.running();
                    self.switch_tailnet(tailnet.operator, async move {
                        meridian_tailscale::set_running(!running).await
                    });
                }
            }
            NetworkEvent::ExitNode(id) => {
                if let Some(tailnet) = &self.center.network.snapshot.tailnet {
                    self.switch_tailnet(tailnet.operator, async move {
                        meridian_tailscale::use_exit_node(id.as_deref()).await
                    });
                }
            }
            NetworkEvent::Refused => {
                self.menu_closed();
                apps::open_settings_page("network");
            }
            NetworkEvent::Join(path) => self.join(&path),
            NetworkEvent::Saved(point, saved) => self.join_saved(point, saved),
            NetworkEvent::Open => {
                self.open_network_scan();
                self.turn_to(Page::Network);
            }
        }
        true
    }

    fn close_network_if_absent(&mut self) {
        if !self.network_open() {
            return;
        }
        let available = self.shell.availability.get();
        if !(self.center.network.shows(available.wifi) || self.center.network.mobile_shows()) {
            self.menu_closed();
        }
    }

    fn network_read(&mut self, snapshot: Snapshot) {
        let has_wifi = snapshot.wifi_device.is_some();
        self.center.network.apply_snapshot(snapshot);
        if has_wifi {
            self.shell.update_availability(|avail| avail.wifi = true);
        }
        self.set_up_mobile_data();
        self.close_network_if_absent();
    }

    fn network_connected(&mut self, connection: Connection) {
        let (told, bus) = (self.sender.clone(), connection.clone());
        let watch_all = Rc::clone(&self.center.network.watch_all_strengths);
        let active_point = Rc::clone(&self.center.network.active_point);
        let said = self.sender.spawn(async move {
            match said(&bus, watch_all, active_point).await {
                Ok(said) => {
                    let mut said = std::pin::pin!(said);
                    while let Some(heard) = said.next().await {
                        told.send(self::heard(heard));
                    }
                }
                Err(error) => tracing::warn!("NetworkManager is not listened to: {error}"),
            }
            heard(NetworkEvent::Changed)
        });
        let (told, bus) = (self.sender.clone(), connection.clone());
        let came_or_went = self.sender.spawn(async move {
            match meridian_loop::bus::presence(&bus, SERVICE).await {
                Ok(presence) => {
                    let mut presence = std::pin::pin!(presence);
                    while let Some(running) = presence.next().await {
                        told.send(heard(NetworkEvent::Running(running)));
                    }
                }
                Err(error) => tracing::warn!("NetworkManager is not followed: {error}"),
            }
            heard(NetworkEvent::Running(false))
        });
        let (told, bus) = (self.sender.clone(), connection.clone());
        let modems = self.sender.spawn(async move {
            match meridian_modem::follow(&bus).await {
                Ok(mut modems) => {
                    while let Some(modems) = modems.next().await {
                        told.send(heard(NetworkEvent::Modems(modems)));
                    }
                }
                Err(error) => tracing::warn!("ModemManager is not followed: {error}"),
            }
            heard(NetworkEvent::Modems(Vec::new()))
        });
        let network = &mut self.center.network;
        network.following = vec![said, came_or_went, modems];
        network.connection = Some(connection);
        // `NetworkManager` keeps the modems off by itself; this is for one
        // that forgot, or was set up anew.
        if self.center.airplane {
            self.center.network.set_modems_on(false);
        }
    }

    fn network_changed(&mut self) {
        let network = &mut self.center.network;
        if network.settling.is_none() {
            network.settling = Some(self.sender.after(
                Duration::from_millis(SETTLE_MSEC),
                heard(NetworkEvent::Settled),
            ));
        }
    }

    fn read_network(&mut self) {
        let network = &mut self.center.network;
        let Some(connection) = network.connection.clone() else {
            return;
        };
        let running = network.running;
        let sender = self.sender.clone();
        // A later read replaces one still going.
        network.reading = Some(meridian_loop::Task::start(async move {
            let snapshot = if running {
                snapshot(&connection).await
            } else {
                Snapshot::default()
            };
            let tailnet = meridian_tailscale::read().await;
            sender.send(heard(NetworkEvent::Read(Box::new(Snapshot {
                tailnet,
                ..snapshot
            }))));
        }));
    }

    /// Asks `tailscaled` for `switched` as the operator, and opens the page
    /// of Settings that tells how to become it otherwise, or once refused.
    fn switch_tailnet(
        &self,
        operator: bool,
        switched: impl Future<Output = Result<(), meridian_tailscale::Error>> + 'static,
    ) {
        if !operator {
            self.sender.send(heard(NetworkEvent::Refused));
            return;
        }
        let sender = self.sender.clone();
        meridian_loop::spawn(async move {
            if let Err(error) = switched.await {
                tracing::warn!("{error}");
                if matches!(
                    error,
                    meridian_tailscale::Error::Refused { status: 403, .. }
                ) {
                    sender.send(heard(NetworkEvent::Refused));
                }
            }
        });
    }

    fn switch_vpn(&mut self, path: &str) {
        let network = &mut self.center.network;
        let Some(vpn) = (network.snapshot.vpns.iter()).find(|vpn| vpn.path == path) else {
            return;
        };
        if let Some((active, _)) = &vpn.active {
            network.call(
                PATH,
                MANAGER,
                "DeactivateConnection",
                (object_path(active),),
            );
            return;
        }
        if let Some(turned_off) = network.vpn_asked.get_mut(path) {
            *turned_off = true;
            return;
        }
        let Some(connection) = network.connection.clone() else {
            return;
        };
        network.vpn_asked.insert(path.to_owned(), false);
        let (sender, path) = (self.sender.clone(), path.to_owned());
        let body = (object_path(&path), object_path("/"), object_path("/"));
        meridian_loop::spawn(async move {
            let reply = connection
                .call_method(
                    Some(SERVICE),
                    PATH,
                    Some(MANAGER),
                    "ActivateConnection",
                    &body,
                )
                .await
                .and_then(|reply| reply.body().deserialize::<(OwnedObjectPath,)>());
            let active = match reply {
                Ok((active,)) => Some(active.to_string()),
                Err(error) => {
                    tracing::warn!("NetworkManager refused: {error}");
                    None
                }
            };
            sender.send(heard(NetworkEvent::VpnAsked(path, active)));
        });
    }

    fn vpn_answered(&mut self, path: &str, active: Option<String>) {
        let network = &mut self.center.network;
        let turned_off = network.vpn_asked.remove(path) == Some(true);
        let Some(active) = active else {
            return;
        };
        if turned_off {
            network.call(
                PATH,
                MANAGER,
                "DeactivateConnection",
                (object_path(&active),),
            );
        } else if let Some(vpn) =
            (network.snapshot.vpns.iter_mut()).find(|vpn| vpn.path == path && vpn.active.is_none())
        {
            vpn.active = Some((active, CONNECTION_ACTIVATING));
        }
    }

    fn join(&self, path: &str) {
        let network = &self.center.network;
        let point = (network.snapshot.points.iter()).find(|point| point.path == path);
        let (Some(connection), Some(point)) = (network.connection.clone(), point.cloned()) else {
            return;
        };
        let sender = self.sender.clone();
        meridian_loop::spawn(async move {
            let saved = saved_connection(&connection, &point.ssid).await;
            sender.send(heard(NetworkEvent::Saved(point, saved)));
        });
    }

    /// Joins `point` on the connection `saved` for it, or on one made for
    /// it, asking for its password first once the card is gone, which
    /// would otherwise take the focus back.
    fn join_saved(&mut self, point: AccessPoint, saved: Option<String>) {
        let network = &self.center.network;
        let (Some(connection), Some(device)) = (
            network.connection.clone(),
            network.snapshot.wifi_device.clone(),
        ) else {
            return;
        };
        if let Some(saved) = saved {
            call(
                &connection,
                PATH,
                MANAGER,
                "ActivateConnection",
                (
                    object_path(&saved),
                    object_path(&device),
                    object_path(&point.path),
                ),
            );
        } else if point.security.is_secured() {
            self.menu_closed();
            let question = Question {
                heading: tr!("wi-fi-password"),
                body: tr!("network-needs-a-password-to-join", network = &point.ssid),
                answer: tr!("join-2"),
                kind: Answer::Suggested,
                answer_by_default: true,
                typed: Typed::Password,
            };
            question.ask(&self.shell.questions, move |password| {
                nm::add_and_activate(
                    &connection,
                    &device,
                    &point.path,
                    point.security,
                    Some(password.as_str()),
                );
            });
        } else {
            nm::add_and_activate(&connection, &device, &point.path, point.security, None);
        }
    }
}

fn modem_shown<'a>(modems: &'a [Mobile], links: &[Link]) -> Option<(&'a Mobile, bool)> {
    let carries =
        |mobile: &Mobile| (links.iter()).any(|link| link.udi == mobile.modem.path && link.on());
    let mut on = (modems.iter())
        .filter(|mobile| matches!(mobile.modem.state, State::Searching | State::Registered));
    let first = on.next()?;
    if carries(first) {
        return Some((first, true));
    }
    Some(
        on.find(|mobile| carries(mobile))
            .map_or((first, false), |mobile| (mobile, true)),
    )
}

fn link_shown(snapshot: &Snapshot) -> Option<&Link> {
    let link = chosen(&snapshot.links)?;
    let in_use = link.on() && snapshot.primary != "802-11-wireless";
    (in_use || snapshot.wifi_device.is_none()).then_some(link)
}

fn primary_icon(primary: &str) -> Option<&'static str> {
    match primary {
        wired if WIRED_TYPES.contains(&wired) => Some("network-wired-symbolic"),
        "bluetooth" => Some("bluetooth-active-symbolic"),
        mobile if MOBILE_TYPES.contains(&mobile) => Some("network-cellular-connected-symbolic"),
        "vpn" | "wireguard" => Some("network-vpn-symbolic"),
        _ => None,
    }
}

fn apply_closed_strength(
    snapshot: &mut Snapshot,
    path: &str,
    strength: u8,
    old_bars: usize,
    new_bars: usize,
) -> bool {
    if path != snapshot.active_point || new_bars == old_bars {
        return false;
    }
    if let Some(shown) = snapshot.points.iter_mut().find(|shown| shown.path == path) {
        shown.strength = strength;
        shown.bars = new_bars;
    }
    snapshot.wifi_on && !snapshot.active_point.is_empty()
}

#[cfg(test)]
mod tests;
