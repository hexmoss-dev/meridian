//! Bluetooth, from `BlueZ`: the adapter switched on and off and named; the
//! devices paired, with their battery, connected, renamed, trusted and
//! forgotten; and, while the page is shown, the computer visible to others
//! and the devices nearby, looked for and paired.

use meridian_locale::tr;
use std::{collections::HashMap, rc::Rc};

use meridian_toolkit::{
    Align, Sender, Spring, View, Widget, WidgetAccess, WidgetInput, WidgetLayout, WidgetMotion,
    card_list, dialog, icon, list_row, section, sections, switch, switch_row,
};
use serde::Serialize;
use zbus::{
    Connection,
    zvariant::{DynamicType, OwnedValue},
};

use meridian_loop::bus::object_path;
use meridian_services::bluez::{self, ADAPTER, DEVICE, Device, SERVICE, Snapshot};

use crate::{
    bus::{self, owned},
    rows::{group, property_row, row_button, text_row},
    window::{Message as Shown, Page, Preload, Ui},
};

const DIALOG_WIDTH: f32 = 420.0;
const NAME: &str = "bluetooth:name";

#[derive(Clone)]
pub enum Message {
    Read(Connection, Rc<Snapshot>),
    Powered(bool),
    /// The computer renamed, as typed.
    Name(String),
    /// A paired device connected, or disconnected, by its path.
    Connect(String, bool),
    Pair(String),
    Details(String),
    CloseDetails,
    /// A device renamed, by its path, as typed.
    Rename(String, String),
    Trust(String, bool),
    Forget(String),
}

struct Bluetooth {
    connection: Option<Connection>,
    snapshot: Rc<Snapshot>,
    loaded: bool,
    shown: bool,
    activated: bool,
    doing: HashMap<String, String>,
    details: Option<String>,
    /// Whether the computer was last asked to be visible or not, so that
    /// a refusal is not asked again.
    asked_visible: Option<bool>,
}

pub(crate) fn follow_passive(sender: &Sender<Shown>, wrap: fn(Connection, Rc<Snapshot>) -> Shown) {
    let told = sender.clone();
    bus::follow(SERVICE, move |connection, running| {
        let (connection, told) = (connection.clone(), told.clone());
        meridian_loop::spawn(async move {
            let snapshot = if running {
                bluez::snapshot(&connection).await
            } else {
                Snapshot::default()
            };
            told.send(wrap(connection, Rc::new(snapshot)));
        });
    });
}

pub fn page(sender: &Sender<Shown>, preload: &Preload) -> Box<dyn Page> {
    let preloaded = preload.bluetooth();
    let loaded = preloaded.is_some();
    let (connection, snapshot) = match preloaded {
        Some((connection, snapshot)) => (Some(connection), snapshot),
        None => (None, Rc::default()),
    };
    if !preload.bluez_following() {
        follow_passive(sender, |connection, snapshot| {
            Shown::Bluetooth(Message::Read(connection, snapshot))
        });
    }
    Box::new(Bluetooth {
        connection,
        snapshot,
        loaded,
        shown: false,
        activated: false,
        doing: HashMap::new(),
        details: None,
        asked_visible: None,
    })
}

fn told(message: Message) -> Shown {
    Shown::Bluetooth(message)
}

impl Page for Bluetooth {
    fn update(&mut self, _: &Ui, message: &Shown) {
        let message = match message {
            Shown::Bluetooth(message) => message,
            Shown::Escape if self.details.is_some() => &Message::CloseDetails,
            _ => return,
        };
        match message {
            Message::Read(connection, snapshot) => {
                self.connection = Some(connection.clone());
                self.snapshot = Rc::clone(snapshot);
                self.loaded = true;
                self.doing.clear();
                if self.details.as_ref().is_some_and(|path| {
                    !snapshot
                        .devices
                        .iter()
                        .any(|device| device.paired && &device.path == path)
                }) {
                    self.details = None;
                }
                if self.activated {
                    self.look_around();
                }
            }
            &Message::Powered(on) => {
                if let (Some(connection), Some(adapter)) =
                    (&self.connection, self.snapshot.adapter.as_deref())
                {
                    bluez::set_powered(connection, adapter, on);
                }
            }
            Message::Name(name) => {
                if let Some(adapter) = self.snapshot.adapter.clone() {
                    self.set(&adapter, ADAPTER, "Alias", owned(name.trim()));
                }
            }
            Message::Connect(path, on) => {
                self.doing.insert(
                    path.clone(),
                    if *on {
                        tr!("connecting")
                    } else {
                        tr!("disconnecting")
                    },
                );
                if let Some(connection) = &self.connection {
                    bluez::set_connected(connection, path, *on);
                }
            }
            Message::Pair(path) => {
                self.doing.insert(path.clone(), tr!("pairing"));
                self.pair(path);
            }
            Message::Details(path) => self.details = Some(path.clone()),
            Message::CloseDetails => self.details = None,
            Message::Rename(path, name) => {
                self.set(path, DEVICE, "Alias", owned(name.trim()));
            }
            Message::Trust(path, on) => self.set(path, DEVICE, "Trusted", owned(on)),
            Message::Forget(path) => {
                self.details = None;
                if let Some(adapter) = self.snapshot.adapter.clone() {
                    self.call(&adapter, ADAPTER, "RemoveDevice", (object_path(path),));
                }
            }
        }
    }

    fn showing(&mut self, shown: bool) {
        self.shown = shown;
        if shown {
            self.activated = true;
        }
        if self.activated {
            self.look_around();
        }
    }

    fn view(&self, ui: &Ui) -> View<Shown> {
        let snapshot = &self.snapshot;
        let present = self.loaded && snapshot.adapter.is_some();
        let described = if self.loaded {
            match (present, snapshot.powered, snapshot.discoverable) {
                (false, _, _) => tr!("no-bluetooth-adapter"),
                (true, false, _) => tr!("bluetooth-is-off"),
                (true, true, true) => {
                    tr!("visible-as-name-while-this-page", name = &snapshot.name)
                }
                (true, true, false) => tr!("bluetooth-named", name = &snapshot.name),
            }
        } else {
            String::new()
        };
        let header = switch(self.loaded && snapshot.powered)
            .accessible_name(tr!("bluetooth"))
            .enabled(present)
            .on_press(told(Message::Powered(!snapshot.powered)))
            .align(Align::Center, Align::Center)
            .key("switch");
        let (paired, nearby): (Vec<&Device>, Vec<&Device>) = snapshot
            .devices
            .iter()
            .filter(|_| snapshot.powered)
            .partition(|device| device.paired);
        let mut groups: Vec<View<_>> = vec![
            section(tr!("bluetooth"))
                .description(described)
                .suffix(header)
                .contents(
                    (!paired.is_empty())
                        .then(|| card_list(paired.iter().map(|device| self.paired_row(device)))),
                )
                .key("bluetooth")
                .into(),
        ];
        if present {
            groups.push(
                group(
                    "",
                    "",
                    [text_row(ui, NAME, tr!("name"), &snapshot.name, |name| {
                        told(Message::Name(name))
                    })],
                )
                .key("name"),
            );
        }
        if !nearby.is_empty() {
            groups.push(
                group(
                    tr!("nearby-devices"),
                    tr!("looked-for-while-this-page-is"),
                    nearby.iter().map(|device| self.nearby_row(device)),
                )
                .key("nearby"),
            );
        }
        sections(groups).into()
    }

    fn dialog(&self, ui: &Ui) -> Option<View<Shown>> {
        let path = self.details.as_ref()?;
        let device = self
            .snapshot
            .devices
            .iter()
            .find(|device| &device.path == path)?;
        let mut about = vec![
            text_row(
                ui,
                &format!("bluetooth:device:{path}"),
                tr!("name"),
                &device.name,
                {
                    let path = path.clone();
                    move |name| told(Message::Rename(path.clone(), name))
                },
            ),
            property_row(tr!("type"), device.kind()).key("kind"),
            property_row(tr!("address"), device.address.clone()).key("address"),
        ];
        if let Some(level) = device.battery {
            about.push(property_row(tr!("battery"), format!("{level}%")).key("battery"));
        }
        let content = sections([
            group("", "", about).key("about"),
            group(
                "",
                "",
                [
                    switch_row(
                        tr!("connected"),
                        device.connected,
                        told(Message::Connect(path.clone(), !device.connected)),
                    )
                    .key("connected"),
                    switch_row(
                        tr!("connect-automatically"),
                        device.trusted,
                        told(Message::Trust(path.clone(), !device.trusted)),
                    )
                    .subtitle(tr!("without-being-asked-whenever-it-is"))
                    .key("trusted"),
                ],
            )
            .key("joining"),
            View::from(
                meridian_toolkit::button(tr!("forget-this-device"))
                    .large()
                    .destructive(),
            )
            .on_press(told(Message::Forget(path.clone())))
            .align(Align::Center, Align::Center)
            .key("forget"),
        ])
        .scrolled()
        .max_content_size(ui.dialog_room());
        Some(
            dialog(device.name.clone(), told(Message::CloseDetails), content)
                .width(DIALOG_WIDTH)
                .into(),
        )
    }
}

impl Bluetooth {
    fn look_around(&mut self) {
        let (Some(connection), Some(adapter)) = (&self.connection, &self.snapshot.adapter) else {
            return;
        };
        let wanted = self.shown && self.snapshot.powered;
        if wanted != self.snapshot.discovering {
            let method = if wanted {
                "StartDiscovery"
            } else {
                "StopDiscovery"
            };
            meridian_loop::bus::call(connection, (SERVICE, adapter, ADAPTER), method, ());
        }
        // Once visible, asked again when BlueZ's own timeout hides it.
        if wanted == self.snapshot.discoverable {
            self.asked_visible = None;
        } else if self.asked_visible.replace(wanted) != Some(wanted) {
            meridian_loop::bus::set_property(
                connection,
                (SERVICE, adapter, ADAPTER),
                "Discoverable",
                owned(wanted),
            );
        }
    }

    fn call(
        &self,
        path: &str,
        interface: &str,
        method: &str,
        body: impl Serialize + DynamicType + Send + Sync + 'static,
    ) {
        if let Some(connection) = &self.connection {
            meridian_loop::bus::call(connection, (SERVICE, path, interface), method, body);
        }
    }

    fn set(&self, path: &str, interface: &str, name: &str, value: OwnedValue) {
        if let Some(connection) = &self.connection {
            meridian_loop::bus::set_property(connection, (SERVICE, path, interface), name, value);
        }
    }

    fn pair(&self, path: &str) {
        let Some(connection) = self.connection.clone() else {
            return;
        };
        let path = path.to_owned();
        meridian_loop::spawn(async move {
            if let Err((method, error)) = bluez::pair_and_connect(&connection, &path).await {
                tracing::warn!("BlueZ refused {method}: {error}");
            }
        });
    }

    fn paired_row(&self, device: &Device) -> View<Shown> {
        let subtitle = self.doing.get(&device.path).cloned().unwrap_or_else(|| {
            match (device.connected, device.battery) {
                (true, Some(level)) => tr!("connected-battery-level", level = &level.to_string()),
                (true, None) => tr!("connected"),
                (false, _) => tr!("not-connected"),
            }
        });
        list_row(device.name.clone())
            .subtitle(subtitle)
            .prefix(device_icon(device))
            .suffix(row_button(
                "view-more-symbolic",
                &tr!("details"),
                told(Message::Details(device.path.clone())),
            ))
            .on_press(told(Message::Connect(
                device.path.clone(),
                !device.connected,
            )))
            .key(device.path.clone())
            .into()
    }

    fn nearby_row(&self, device: &Device) -> View<Shown> {
        list_row(device.name.clone())
            .subtitle(self.doing.get(&device.path).cloned().unwrap_or_default())
            .prefix(device_icon(device))
            .on_press(told(Message::Pair(device.path.clone())))
            .fade_transition(Spring::QUICK)
            .key(device.path.clone())
            .into()
    }
}

fn device_icon(device: &Device) -> View<Shown> {
    icon(device.icon_name("bluetooth-symbolic"), 16.0).into()
}

#[cfg(test)]
mod tests {
    use meridian_toolkit::{App, Body, Context, Page as ToolkitPage, testing::AppDriver};

    use super::*;

    struct BluetoothHarness {
        page: Bluetooth,
        ui: Ui,
    }

    impl App for BluetoothHarness {
        type Message = Shown;

        fn update(&mut self, message: Self::Message) {
            if matches!(message, Shown::Refresh) {
                self.page.loaded = true;
            }
            self.page.update(&self.ui, &message);
        }

        fn body(&self, _cx: &Context) -> Body<Self::Message> {
            Body::page(ToolkitPage::new(self.page.view(&self.ui)))
        }
    }

    #[test]
    fn unloaded_bluetooth_does_not_show_no_adapter_copy() {
        let mut app = AppDriver::new(|_| BluetoothHarness {
            page: Bluetooth {
                connection: None,
                snapshot: Rc::default(),
                loaded: false,
                shown: false,
                activated: false,
                doing: HashMap::new(),
                details: None,
                asked_visible: None,
            },
            ui: Ui::default(),
        });
        assert!(!app.shows("No Bluetooth adapter"));

        app.send(Shown::Refresh);
        assert!(app.shows("No Bluetooth adapter"));
    }
}
