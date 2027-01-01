//! Network: the links other than Wi-Fi (cables, phones sharing their
//! connection over USB or Bluetooth, mobile modems that have no page of
//! their own for want of `ModemManager`), the VPNs set up,
//! brought up and down, removed and imported, Tailscale and the virtual
//! networks libvirt keeps; and `NetworkManager` as the Wi-Fi page reads it
//! too.

use meridian_locale::tr;
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
};

use futures_util::future::{join_all, join3};
use meridian_loop::bus::object_path;
use meridian_modem::Gsm;
use meridian_services::nm::{
    self, ACTIVE, AccessPoint, DEVICE, Link, LinkKind, MANAGER, PATH, SERVICE, UNAVAILABLE,
    VPN_TYPES,
};
use meridian_toolkit::{
    Align, Sender, View, Widget, WidgetInput, WidgetLayout, card_list, icon, list_row, row,
    section, sections, switch,
};
use serde::Serialize;
use zbus::{Connection, DynamicType, OwnedVariant};

use crate::{
    applets::flat_button,
    bus::{self, Properties, get, path_of, paths_of},
    config,
    connection_details::{self, Details, InUse},
    rows::{SUFFIX_SPACING, row_button},
    tailscale::Tailscale,
    virtual_networks::VirtualNetworks,
    window::{Asked, Message as Shown, Page, Preload, Ui},
};
use meridian_config::groups;
use meridian_toolkit::files;

/// A Wi-Fi network joined before.
#[derive(Debug, Clone, PartialEq)]
pub struct Known {
    pub path: String,
    pub name: String,
    pub ssid: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq)]
struct Vpn {
    path: String,
    name: String,
    active: Option<String>,
}

#[derive(Debug, Default)]
pub struct Snapshot {
    links: Vec<Link>,
    pub wifi_device: Option<String>,
    pub wifi_on: bool,
    pub active_point: String,
    /// The strongest of each name, the one in use first.
    pub points: Vec<AccessPoint>,
    pub known: Vec<Known>,
    vpns: Vec<Vpn>,
    /// The connections over a modem saved.
    pub gsm: Vec<Gsm>,
}

impl Snapshot {
    /// The device of the modem at the path `modem` in `ModemManager`, and
    /// its state.
    pub fn modem_device(&self, modem: &str) -> Option<(&str, u32)> {
        (self.links.iter())
            .find(|link| link.kind == LinkKind::Mobile && link.udi == modem)
            .map(|link| (link.path.as_str(), link.state))
    }
}

/// `NetworkManager` as a page follows it: on the system bus, and what it
/// said when last read.
pub struct Nm {
    connection: RefCell<Option<Connection>>,
    pub snapshot: RefCell<Snapshot>,
    pub loaded: Cell<bool>,
}

impl Nm {
    /// Follows `NetworkManager`, the window drawn again after every read.
    pub fn follow(sender: &Sender<Shown>) -> Rc<Self> {
        let nm = Rc::new(Self {
            connection: RefCell::default(),
            snapshot: RefCell::default(),
            loaded: Cell::new(false),
        });
        let (weak, sender) = (Rc::downgrade(&nm), sender.clone());
        bus::follow(SERVICE, move |connection, running| {
            let Some(nm) = weak.upgrade() else {
                return;
            };
            nm.connection.replace(Some(connection.clone()));
            let (connection, weak, sender) =
                (connection.clone(), Rc::downgrade(&nm), sender.clone());
            meridian_loop::spawn(async move {
                let snapshot = if running {
                    snapshot(&connection).await
                } else {
                    Snapshot::default()
                };
                if let Some(nm) = weak.upgrade() {
                    nm.snapshot.replace(snapshot);
                    nm.loaded.set(true);
                    sender.send(Shown::Refresh);
                }
            });
        });
        nm
    }

    pub fn connection(&self) -> Option<Connection> {
        self.connection.borrow().clone()
    }

    #[cfg(test)]
    pub(crate) fn unloaded() -> Rc<Self> {
        Rc::new(Self {
            connection: RefCell::default(),
            snapshot: RefCell::default(),
            loaded: Cell::new(false),
        })
    }

    pub fn call(
        &self,
        path: &str,
        interface: &str,
        method: &str,
        body: impl Serialize + DynamicType + Send + Sync + 'static,
    ) {
        if let Some(connection) = self.connection.borrow().as_ref() {
            meridian_loop::bus::call(connection, (SERVICE, path, interface), method, body);
        }
    }

    pub fn call_or_toast(
        &self,
        sender: &Sender<Shown>,
        path: &str,
        interface: &str,
        method: &str,
        body: impl Serialize + DynamicType + Send + Sync + 'static,
        failure: String,
    ) {
        let Some(connection) = self.connection.borrow().clone() else {
            return;
        };
        let (path, interface, method) = (path.to_owned(), interface.to_owned(), method.to_owned());
        let sender = sender.clone();
        meridian_loop::spawn(async move {
            if let Err(error) = connection
                .call_method(
                    Some(SERVICE),
                    path.as_str(),
                    Some(interface.as_str()),
                    method.as_str(),
                    &body,
                )
                .await
            {
                tracing::warn!("{interface} {method} failed: {error}");
                if !meridian_loop::bus::is_polkit_dismissed(&error) {
                    sender.send(Shown::Toast(failure));
                }
            }
        });
    }

    pub fn set(&self, path: &str, interface: &str, name: &str, value: OwnedVariant) {
        if let Some(connection) = self.connection.borrow().as_ref() {
            meridian_loop::bus::set_property(connection, (SERVICE, path, interface), name, value);
        }
    }
}

#[derive(Clone)]
pub enum Message {
    /// Whether `nmcli` is installed for VPN configuration imports.
    CanImport(bool),
    /// A link brought up, or taken down, by its device.
    Link(String, bool),
    /// A VPN brought up by its saved connection, or taken down by its
    /// active one.
    Vpn(String, Option<String>),
    Import,
    /// Importing a VPN failed, telling this.
    NotImported(String),
    Tailscale(crate::tailscale::Message),
    VirtualNetworks(crate::virtual_networks::Message),
}

struct Network {
    sender: Sender<Shown>,
    nm: Rc<Nm>,
    imports: bool,
    details: Option<Details>,
    shown: bool,
    tailscale: Tailscale,
    virtual_networks: VirtualNetworks,
}

pub(crate) fn has_nmcli() -> bool {
    meridian_desktop::entry::find_program("nmcli").is_some()
}

pub fn page(sender: &Sender<Shown>, nm: Rc<Nm>, preload: &Preload) -> Box<dyn Page> {
    let imports = preload.nmcli().unwrap_or(false);
    if preload.nmcli().is_none() && !preload.local_fs_pending() {
        let told = sender.clone();
        meridian_loop::spawn(async move {
            let available = meridian_loop::off_thread(has_nmcli).await.unwrap_or(false);
            told.send(Shown::Network(Message::CanImport(available)));
        });
    }
    Box::new(Network {
        sender: sender.clone(),
        nm,
        imports,
        details: None,
        shown: false,
        tailscale: Tailscale::follow(sender),
        virtual_networks: VirtualNetworks::default(),
    })
}

impl Page for Network {
    fn update(&mut self, ui: &Ui, message: &Shown) {
        match message {
            Shown::Network(message) => self.network(message),
            _ => Details::told(
                &mut self.details,
                self.shown,
                &self.nm,
                ui,
                &self.sender,
                message,
            ),
        }
    }

    fn showing(&mut self, shown: bool) {
        self.shown = shown;
        if shown {
            self.virtual_networks.read(&self.sender);
        }
    }

    fn view(&self, ui: &Ui) -> View<Shown> {
        let snapshot = self.nm.snapshot.borrow();
        // A modem `ModemManager` tells of has the Mobile Network page.
        let links: Vec<&Link> = (snapshot.links.iter())
            .filter(|link| {
                link.kind != LinkKind::Mobile
                    || !ui.modems().iter().any(|modem| modem.path == link.udi)
            })
            .collect();
        let mut groups: Vec<View<_>> = vec![
            section("")
                .rows([config::switch::<groups::Toggles>(
                    |toggles| &mut toggles.airplane_mode,
                    "airplane-mode",
                    tr!("airplane-mode"),
                    tr!("wi-fi-bluetooth-and-mobile-networks"),
                )])
                .key("airplane")
                .into(),
        ];
        if !links.is_empty() {
            groups.push(
                section("")
                    .rows(links.into_iter().map(link_row))
                    .key("links")
                    .into(),
            );
        }
        if !snapshot.vpns.is_empty() || self.imports {
            let import = self.imports.then(|| {
                flat_button(
                    None,
                    Some(tr!("import")),
                    &tr!("a-wireguard-or-openvpn-configuration"),
                    Shown::Network(Message::Import),
                )
                .key("import")
            });
            groups.push(
                match import {
                    Some(import) => section(tr!("vpn")).suffix(import),
                    None => section(tr!("vpn")),
                }
                .contents(
                    (!snapshot.vpns.is_empty())
                        .then(|| card_list(snapshot.vpns.iter().map(vpn_row))),
                )
                .key("vpn")
                .into(),
            );
        }
        groups.extend(self.tailscale.group());
        groups.extend(self.virtual_networks.group(ui));
        sections(groups).into()
    }

    fn dialog(&self, ui: &Ui) -> Option<View<Shown>> {
        self.details.as_ref()?.view(ui)
    }
}

impl Network {
    fn network(&mut self, message: &Message) {
        match message {
            &Message::CanImport(imports) => self.imports = imports,
            Message::Link(device, on) => self.set_link_on(device, *on),
            Message::Vpn(saved, None) => self.nm.call_or_toast(
                &self.sender,
                PATH,
                MANAGER,
                "ActivateConnection",
                (object_path(saved), object_path("/"), object_path("/")),
                tr!("could-not-change-network"),
            ),
            Message::Vpn(_, Some(active)) => self.nm.call_or_toast(
                &self.sender,
                PATH,
                MANAGER,
                "DeactivateConnection",
                (object_path(active),),
                tr!("could-not-change-network"),
            ),
            Message::Import => import_vpn(&self.sender),
            Message::NotImported(told) => {
                self.sender.send(Shown::Ask(Rc::new(Asked::failure(
                    tr!("the-vpn-was-not-imported"),
                    told.trim(),
                ))));
            }
            Message::Tailscale(message) => self.tailscale.update(&self.sender, message),
            Message::VirtualNetworks(message) => self.virtual_networks.update(message),
        }
    }

    fn set_link_on(&self, device: &str, on: bool) {
        if on {
            self.nm.call_or_toast(
                &self.sender,
                PATH,
                MANAGER,
                "ActivateConnection",
                (object_path("/"), object_path(device), object_path("/")),
                tr!("could-not-change-network"),
            );
        } else {
            self.nm.call_or_toast(
                &self.sender,
                device,
                DEVICE,
                "Disconnect",
                (),
                tr!("could-not-change-network"),
            );
        }
    }
}

/// A button that shows the details of the connection saved at `path`.
pub fn details_button(path: &str, title: &str, in_use: Option<InUse>) -> View<Shown> {
    row_button(
        "view-more-symbolic",
        &tr!("details"),
        Shown::Details(connection_details::Message::Open(
            path.to_owned(),
            title.to_owned(),
            in_use,
        )),
    )
    .key("details")
}

fn link_row(link: &Link) -> View<Shown> {
    // A port with no cable in it has nothing to bring up.
    let sensitive = link.on() || link.state > UNAVAILABLE;
    let mut suffixes = Vec::new();
    if let Some(saved) = &link.saved {
        let in_use = InUse::Device {
            device: link.path.clone(),
        };
        suffixes.push(details_button(saved, &link.title(), Some(in_use)));
    }
    suffixes.push(
        switch(link.on())
            .enabled(sensitive)
            .align(Align::Center, Align::Center)
            .key("switch"),
    );
    list_row(link.title())
        .subtitle(link.status())
        .prefix(icon(link.icon(), 16.0))
        .suffix(row(suffixes).spacing(SUFFIX_SPACING))
        .on_press_maybe(
            sensitive.then(|| Shown::Network(Message::Link(link.path.clone(), !link.on()))),
        )
        .key(link.path.clone())
        .into()
}

fn vpn_row(vpn: &Vpn) -> View<Shown> {
    let in_use = (vpn.active.clone()).map(|active| InUse::Vpn { active });
    list_row(vpn.name.clone())
        .prefix(icon("network-vpn-symbolic", 16.0))
        .suffix(
            row![
                details_button(&vpn.path, &vpn.name, in_use),
                switch(vpn.active.is_some())
                    .align(Align::Center, Align::Center)
                    .key("switch"),
            ]
            .spacing(SUFFIX_SPACING),
        )
        .on_press(Shown::Network(Message::Vpn(
            vpn.path.clone(),
            vpn.active.clone(),
        )))
        .key(vpn.path.clone())
        .into()
}

async fn properties(connection: &Connection, path: &str, interface: &str) -> Properties {
    bus::properties(connection, SERVICE, path, interface).await
}

async fn snapshot(connection: &Connection) -> Snapshot {
    let manager = properties(connection, PATH, MANAGER).await;
    let device_paths = paths_of(&manager, "Devices");
    let active_paths = paths_of(&manager, "ActiveConnections");
    let (devices, saved, active_connections) = join3(
        nm::read_devices(connection, &device_paths),
        nm::saved_connections(connection),
        read_active_connections(connection, &active_paths),
    )
    .await;
    let mut snapshot = Snapshot {
        wifi_on: get(&manager, "WirelessEnabled").unwrap_or(false),
        links: devices.links,
        known: known(&saved),
        gsm: Gsm::among(&saved),
        vpns: vpns(&saved, active_connections),
        ..Snapshot::default()
    };
    if let Some((path, _)) = devices.wifi_device {
        let (active_point, in_reach) = nm::read_access_points(connection, &path).await;
        snapshot.active_point = active_point;
        snapshot.points = nm::strongest_access_points(&in_reach, &snapshot.active_point);
        snapshot.wifi_device = Some(path);
    }
    snapshot
}

fn import_vpn(sender: &Sender<Shown>) {
    let sender = sender.clone();
    meridian_loop::spawn(async move {
        let chosen = files::open(
            files::Asked::new(tr!("import-a-vpn"))
                .filter(tr!("vpn-configurations"), ["*.conf", "*.ovpn"]),
        )
        .await;
        let path = match chosen {
            Ok(paths) => match paths.into_iter().next() {
                Some(path) => path,
                None => return,
            },
            Err(error) => {
                tracing::warn!("no VPN chosen: {error}");
                return;
            }
        };
        let kind = if path
            .extension()
            .is_some_and(|extension| extension == "conf")
        {
            "wireguard"
        } else {
            "openvpn"
        };
        let told = run_nmcli_import(kind, &path).await;
        if let Some(told) = told {
            sender.send(Shown::Network(Message::NotImported(told)));
        }
    });
}

// Bounds nmcli import wait time and captured error text.
const NMCLI_IMPORT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15);
const MAX_NMCLI_STDERR_BYTES: usize = 64 * 1024;

async fn run_nmcli_import(kind: &str, path: &std::path::Path) -> Option<String> {
    use futures_util::AsyncReadExt as _;

    let mut child = match async_process::Command::new("nmcli")
        .args(["connection", "import", "type", kind, "file"])
        .arg(path)
        .stdout(async_process::Stdio::null())
        .stderr(async_process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()
    {
        Ok(child) => child,
        Err(error) => return Some(error.to_string()),
    };
    let Some(stderr) = child.stderr.take() else {
        return Some("missing nmcli stderr".to_owned());
    };
    let work = async {
        let mut buf = Vec::new();
        let _ = stderr
            .take(MAX_NMCLI_STDERR_BYTES as u64)
            .read_to_end(&mut buf)
            .await;
        let status = child.status().await?;
        Ok::<_, std::io::Error>((status, buf))
    };
    match meridian_loop::within(NMCLI_IMPORT_TIMEOUT, work).await {
        Some(Ok((status, _))) if status.success() => None,
        Some(Ok((_, stderr))) => Some(String::from_utf8_lossy(&stderr).into_owned()),
        Some(Err(error)) => Some(error.to_string()),
        None => Some("timed out importing VPN configuration".to_owned()),
    }
}

async fn read_active_connections(
    connection: &Connection,
    actives: &[String],
) -> HashMap<String, String> {
    join_all(actives.iter().map(|active| async move {
        let props = properties(connection, active, ACTIVE).await;
        (path_of(&props, "Connection"), active.clone())
    }))
    .await
    .into_iter()
    .collect()
}

fn vpns(
    saved: &[(String, HashMap<String, Properties>)],
    mut up: HashMap<String, String>,
) -> Vec<Vpn> {
    let mut vpns: Vec<Vpn> = saved
        .iter()
        .filter_map(|(path, settings)| {
            let about = settings.get("connection")?;
            let kind: String = get(about, "type")?;
            VPN_TYPES.contains(&kind.as_str()).then(|| Vpn {
                path: path.clone(),
                name: get(about, "id").unwrap_or_else(|| tr!("vpn")),
                active: up.remove(path),
            })
        })
        .collect();
    vpns.sort_by_cached_key(|vpn| vpn.name.to_lowercase());
    vpns
}

fn known(saved: &[(String, HashMap<String, Properties>)]) -> Vec<Known> {
    let mut known: Vec<Known> = saved
        .iter()
        .filter_map(|(path, settings)| {
            let ssid = settings
                .get("802-11-wireless")
                .and_then(|wireless| get::<Vec<u8>>(wireless, "ssid"))?;
            let name = settings
                .get("connection")
                .and_then(|connection| get::<String>(connection, "id"))
                .unwrap_or_else(|| String::from_utf8_lossy(&ssid).into_owned());
            Some(Known {
                path: path.clone(),
                name,
                ssid,
            })
        })
        .collect();
    known.sort_by_cached_key(|known| known.name.to_lowercase());
    known
}
