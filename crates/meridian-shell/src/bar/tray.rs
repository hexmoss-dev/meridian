//! The tray: the icons apps show in the bar through `StatusNotifierItem`,
//! served the `org.kde.StatusNotifierWatcher` they register with. An icon's
//! menu, com.canonical.dbusmenu, shows as the bar's other menus do, and
//! puts the icon behind the chevron or brings it back; icons their app says
//! are passive stay behind it too. An icon is kept behind the chevron by
//! its app, found from the process that owns it, as some apps give their
//! icon another id each time they run.

mod item;
mod monochrome;
mod watcher;

use meridian_locale::tr;
use std::{cell::RefCell, rc::Rc};

use meridian_config::groups;
use meridian_loop::bus::{self, Properties};
use meridian_toolkit::{
    Align, MENU_PADDING, Sender, Side, Spring, View, Widget, WidgetAccess, WidgetInput,
    WidgetLayout, icon, menu_card, row, style::Style,
};
use serde::Serialize;
use serde_json::{Value, json};
use zbus::{Connection, DynamicType, Variant};

use self::{
    item::{Caller, DBUSMENU, Described, Icon, Item, Owner, TrayFace, describe, key, menu_items},
    watcher::{
        ITEM, MAX_ITEMS, MAX_ITEMS_PER_SENDER, Served, WATCHER, WATCHER_PATH, caller_of,
        follow_item, parse_item, send_token, serve, tell_tray_add, tell_tray_remove,
    },
};
#[cfg(test)]
use self::{
    item::{
        LARGEST_PIXMAP, MAX_MENU_DEPTH, MAX_MENU_ITEMS, MAX_TEXT_BYTES, adapt_pixmap,
        described_items, has_symbolic_stem, icon_of, pixels_of, tooltip_of, without_mnemonics,
    },
    watcher::{item_owner_matches, refusal, reserve_registration},
};
use super::{
    Bars, Message, Spot,
    applets::{BarSurface, ICON, MENU_GAP, bar_button},
};
use crate::{
    apps::Face,
    config,
    program::{Picked, described_menu},
};

/// The widest an icon's menu gets before long labels are cut short.
const MENU_WIDTH: f32 = 260.0;
const CHEVRON_ITEM: &str = "chevron";
const SIDES: f32 = 6.0;
const BEHIND_SPACING: f32 = 2.0;
const BEHIND_BUTTON: f32 = 24.0;

#[derive(Debug, Clone)]
pub(super) enum Event {
    Registered(String, String),
    Read(u64, u64, String, Caller, Described),
    ReadFailed(u64, String),
    OwnerChanged(String, String),
    Changed(String),
    Gone(String),
    Pressed(Spot, String, u32),
    Scrolled(String, i32),
    Chevron(Spot),
    MenuRead(u64, Spot, String, Vec<Value>),
    Menu(Picked),
    MenuClosed,
}

struct OpenMenu {
    key: String,
    items: Vec<Value>,
    shown: Vec<usize>,
}

pub(super) struct Tray {
    served: Rc<RefCell<Option<Served>>>,
    _serving: meridian_loop::Task,
    registered: Rc<RefCell<Vec<(String, String)>>>,
    items: Vec<Item>,
    behind_shown: bool,
    menu: Option<OpenMenu>,
    menu_request: u64,
}

impl Tray {
    /// Takes the watcher's name, unless another tray has it. The watcher is
    /// served before the name is asked for: apps already running register
    /// the moment the name is had again, as when the shell starts again.
    pub fn new(sender: &Sender<Message>) -> Self {
        let registered: Rc<RefCell<Vec<(String, String)>>> = Rc::default();
        let served: Rc<RefCell<Option<_>>> = Rc::default();
        let (told, read, kept) = (sender.clone(), Rc::clone(&registered), Rc::clone(&served));
        let serving = meridian_loop::Task::start(async move {
            if let Err(error) = serve(&told, &read, &kept).await {
                tracing::warn!("the tray cannot be served: {error}");
            }
        });
        Self {
            served,
            _serving: serving,
            registered,
            items: Vec::new(),
            behind_shown: false,
            menu: None,
            menu_request: 0,
        }
    }

    fn connection(&self) -> Option<Connection> {
        self.served
            .borrow()
            .as_ref()
            .map(|served| served.connection.clone())
    }

    fn dbus_proxy(&self) -> Option<zbus::fdo::DBusProxy<'static>> {
        self.served
            .borrow()
            .as_ref()
            .map(|served| served.dbus.clone())
    }

    fn next_menu_request(&mut self) -> u64 {
        self.menu_request = self.menu_request.wrapping_add(1);
        self.menu_request
    }

    fn accepts_menu_request(&self, request: u64) -> bool {
        request == self.menu_request
    }

    /// Lets go of what shows of it.
    pub fn closed(&mut self) {
        self.behind_shown = false;
        self.menu = None;
        self.next_menu_request();
    }

    fn item(&self, key: &str) -> Option<&Item> {
        self.items.iter().find(|item| item.key() == key)
    }

    fn behind(item: &Item) -> bool {
        if item.described.passive {
            return true;
        }
        let (app, id) = (item.kept_as(), &item.described.id);
        config::get::<groups::Panel>()
            .hidden_tray_items
            .iter()
            .any(|kept| kept.as_str() == app || kept == id)
    }

    fn emit(&self, signal: &str, key: &str) {
        if let Some(served) = &*self.served.borrow() {
            served.outbox.signal(WATCHER_PATH, WATCHER, signal, &(key,));
        }
    }

    fn call(&self, item: &Item, method: &str, body: impl Serialize + DynamicType + 'static) {
        if let Some(connection) = self.connection() {
            let (service, path, method) =
                (item.service.clone(), item.path.clone(), method.to_owned());
            meridian_loop::spawn(async move {
                let _ = connection
                    .call_method(
                        Some(service.as_str()),
                        path.as_str(),
                        Some(ITEM),
                        method.as_str(),
                        &body,
                    )
                    .await;
            });
        }
    }

    fn chevron_item(item: &Item) -> Option<Value> {
        if item.described.passive || item.kept_as().is_empty() {
            return None;
        }
        let label = if Self::behind(item) {
            tr!("show")
        } else {
            tr!("hide")
        };
        Some(json!({"id": CHEVRON_ITEM, "label": label}))
    }

    fn keep_behind(item: &Item, behind: bool) {
        let (app, id) = (item.kept_as(), item.described.id.clone());
        config::change::<groups::Panel>(move |panel| {
            panel
                .hidden_tray_items
                .retain(|kept| *kept != app && *kept != id);
            if behind {
                panel.hidden_tray_items.push(app);
            }
        });
    }
}

impl Bars {
    pub(super) fn tray_heard(&mut self, event: Event) {
        match event {
            Event::Registered(sender, registered) => self.register(&sender, &registered),
            Event::Read(owner_generation, read_generation, key, caller, described) => {
                self.described(owner_generation, read_generation, &key, caller, described);
            }
            Event::ReadFailed(read_generation, key) => self.read_failed(read_generation, &key),
            Event::OwnerChanged(key, owner) => self.owner_changed(&key, owner),
            Event::Changed(key) => self.read_icon(&key),
            Event::Gone(key) => self.icon_gone(&key),
            Event::Pressed(spot, key, button) => self.icon_pressed(spot, &key, button),
            Event::Scrolled(key, delta) => {
                if let Some(item) = self.tray.item(&key) {
                    self.tray.call(item, "Scroll", (delta, "vertical"));
                }
            }
            Event::Chevron(spot) => {
                if self.open.as_ref() == Some(&spot) && self.tray.behind_shown {
                    self.menu_closed();
                } else {
                    self.open(spot);
                    self.tray.behind_shown = true;
                }
            }
            Event::MenuRead(request, spot, key, items) => {
                self.show_icon_menu(request, spot, key, items);
            }
            Event::Menu(Picked::Submenu(shown)) => {
                if let Some(menu) = &mut self.tray.menu {
                    menu.shown = shown;
                }
            }
            Event::Menu(Picked::Chose(id, _)) => self.icon_menu_chose(&id),
            // The items read from an icon's menu carry no URI.
            Event::Menu(Picked::Open(_)) => {}
            // Behind the chevron, its card stays.
            Event::MenuClosed if self.tray.behind_shown => {
                self.tray.menu = None;
                self.tray.next_menu_request();
            }
            Event::MenuClosed => self.menu_closed(),
        }
    }

    fn register(&mut self, sender: &str, registered: &str) {
        let Ok((service, path)) = parse_item(sender, registered) else {
            return;
        };
        let key = key(&service, &path);
        if self.tray.item(&key).is_some() {
            return;
        }
        let Some(connection) = self.tray.connection() else {
            self.tray
                .registered
                .borrow_mut()
                .retain(|(kept, _)| kept != &key);
            return;
        };
        // Registrations answered before the first of them is taken.
        if self.tray.items.len() >= MAX_ITEMS {
            tracing::debug!("{key} is not shown: the tray holds {MAX_ITEMS} icons");
            self.tray
                .registered
                .borrow_mut()
                .retain(|(kept, _)| kept != &key);
            return;
        }
        if self
            .tray
            .items
            .iter()
            .filter(|item| item.sender == sender)
            .count()
            >= MAX_ITEMS_PER_SENDER
        {
            tracing::debug!(
                "{key} is not shown: {sender} holds {MAX_ITEMS_PER_SENDER} icons already"
            );
            self.tray
                .registered
                .borrow_mut()
                .retain(|(kept, _)| kept != &key);
            return;
        }
        let told = self.sender.clone();
        let (followed, gone) = ((service.clone(), path.clone()), key.clone());
        let following = self.sender.spawn(async move {
            follow_item(&connection, followed, &told, &gone).await;
            Message::Tray(Event::Gone(gone))
        });
        let initial_owner = service.starts_with(':').then(|| service.clone());
        self.tray.items.push(Item {
            sender: sender.to_owned(),
            service,
            path,
            owner: initial_owner,
            owner_generation: 0,
            read_generation: 0,
            reading: false,
            reread: false,
            app: Owner::Unasked,
            described: Described::default(),
            face: None,
            _following: following,
        });
        {
            let mut registered = self.tray.registered.borrow_mut();
            if !registered.iter().any(|(existing, _)| existing == &key) {
                registered.push((key.clone(), sender.to_owned()));
            }
        }
        self.tray.emit("StatusNotifierItemRegistered", &key);
        self.read_icon(&key);
    }

    fn owner_changed(&mut self, key: &str, owner: String) {
        let changed = self
            .tray
            .items
            .iter_mut()
            .find(|item| item.key() == key)
            .is_some_and(|item| item.set_owner(owner));
        if changed {
            self.read_icon(key);
        }
    }

    fn read_icon(&mut self, key: &str) {
        let (Some(connection), Some(dbus)) = (self.tray.connection(), self.tray.dbus_proxy())
        else {
            return;
        };
        let Some(item) = self.tray.items.iter_mut().find(|item| item.key() == key) else {
            return;
        };
        let Some((owner_generation, read_generation)) = item.begin_read() else {
            return;
        };
        let (service, path, known) = (item.service.clone(), item.path.clone(), item.app.clone());
        let theme = config::get::<groups::Themes>().icons;
        let (told, key) = (self.sender.clone(), key.to_owned());
        meridian_loop::spawn(async move {
            let caller = match known {
                Owner::Asked(caller) => caller,
                Owner::Unasked => caller_of(&dbus, &service).await,
            };
            let reply = connection
                .call_method(
                    Some(service.as_str()),
                    path.as_str(),
                    Some(bus::PROPERTIES),
                    "GetAll",
                    &(ITEM,),
                )
                .await
                .and_then(|reply| reply.body().deserialize::<(Properties,)>());
            match reply {
                Ok((properties,)) => {
                    let described = describe(&properties, theme, caller.allow_host_paths).await;
                    told.send(Message::Tray(Event::Read(
                        owner_generation,
                        read_generation,
                        key,
                        caller,
                        described,
                    )));
                }
                // Gone before the tray heard it go.
                Err(error)
                    if bus::error_name(&error).is_some_and(|name| {
                        name.as_str() == "org.freedesktop.DBus.Error.ServiceUnknown"
                    }) =>
                {
                    told.send(Message::Tray(Event::Gone(key)));
                }
                Err(_) => {
                    told.send(Message::Tray(Event::ReadFailed(read_generation, key)));
                }
            }
        });
    }

    fn read_failed(&mut self, read_generation: u64, key: &str) {
        let reread = self
            .tray
            .items
            .iter_mut()
            .find(|item| item.key() == key)
            .is_some_and(|item| item.finish_read(read_generation));
        if reread {
            self.read_icon(key);
        }
    }

    fn described(
        &mut self,
        owner_generation: u64,
        read_generation: u64,
        key: &str,
        caller: Caller,
        described: Described,
    ) {
        let Some(item) = self.tray.items.iter_mut().find(|item| item.key() == key) else {
            return;
        };
        let accepted = item.accepts_read(owner_generation, read_generation);
        let reread = item.finish_read(read_generation);
        if accepted {
            let face = match &described.icon {
                Icon::None => None,
                Icon::Named(name) => Some(TrayFace::Plain(Face::Named(name.clone()))),
                Icon::File(file) => Some(TrayFace::Plain(Face::Picture(file.clone()))),
                Icon::Pixels(width, height, pixels) => self
                    .shell
                    .display
                    .image_from_pixels(*width, *height, width * 4, pixels)
                    .map(|image| TrayFace::Plain(Face::Image(image))),
                Icon::Monochrome {
                    width,
                    height,
                    mask,
                    overlay,
                } => self
                    .shell
                    .display
                    .image_from_pixels(*width, *height, width * 4, mask)
                    .map(|mask| {
                        let overlay = overlay.as_deref().and_then(|pixels| {
                            self.shell
                                .display
                                .image_from_pixels(*width, *height, width * 4, pixels)
                        });
                        TrayFace::Monochrome { mask, overlay }
                    }),
            };
            let caller_changed =
                !matches!(&item.app, Owner::Asked(existing) if *existing == caller);
            if item.apply_read(owner_generation, read_generation, caller, described, face)
                && caller_changed
                && let Owner::Asked(caller) = &item.app
            {
                tell_tray_add(key, caller);
            }
        }
        if reread {
            self.read_icon(key);
        }
    }

    fn icon_gone(&mut self, key: &str) {
        let Some(at) = self.tray.items.iter().position(|item| item.key() == key) else {
            return;
        };
        self.tray.items.remove(at);
        tell_tray_remove(key);
        self.tray
            .registered
            .borrow_mut()
            .retain(|(kept, _)| kept != key);
        self.tray.emit("StatusNotifierItemUnregistered", key);
        if self.tray.menu.as_ref().is_some_and(|menu| menu.key == key) {
            self.tray.menu = None;
            if !self.tray.behind_shown {
                self.menu_closed();
            }
        }
        if self.tray.behind_shown && !self.tray.items.iter().any(Tray::behind) {
            self.menu_closed();
        }
    }

    fn icon_pressed(&mut self, spot: Spot, key: &str, button: u32) {
        let Some(item) = self.tray.item(key) else {
            return;
        };
        match button {
            1 if !item.described.is_menu => self.activate(spot, item),
            2 => self.secondary_activate(item),
            _ => self.read_icon_menu(spot, key),
        }
    }

    fn secondary_activate(&self, item: &Item) {
        let Some(connection) = self.tray.connection() else {
            return;
        };
        let (service, path) = (item.service.clone(), item.path.clone());
        let token = self.shell.display.activation_token(None);
        meridian_loop::spawn(async move {
            send_token(&connection, &service, &path, token).await;
            let _ = connection
                .call_method(
                    Some(service.as_str()),
                    path.as_str(),
                    Some(ITEM),
                    "SecondaryActivate",
                    &(0i32, 0i32),
                )
                .await;
        });
    }

    fn activate(&self, spot: Spot, item: &Item) {
        let Some(connection) = self.tray.connection() else {
            return;
        };
        let (told, key, has_menu) = (
            self.sender.clone(),
            item.key(),
            item.described.menu.is_some(),
        );
        let (service, path) = (item.service.clone(), item.path.clone());
        let token = self.shell.display.activation_token(None);
        meridian_loop::spawn(async move {
            send_token(&connection, &service, &path, token).await;
            let reply = connection
                .call_method(
                    Some(service.as_str()),
                    path.as_str(),
                    Some(ITEM),
                    "Activate",
                    &(0i32, 0i32),
                )
                .await;
            if reply.is_err() && has_menu {
                told.send(Message::Tray(Event::Pressed(spot, key, 3)));
            }
        });
    }

    fn read_icon_menu(&mut self, spot: Spot, key: &str) {
        let (Some(connection), Some(item)) = (self.tray.connection(), self.tray.item(key)) else {
            return;
        };
        let (service, menu) = (item.service.clone(), item.described.menu.clone());
        let request = self.tray.next_menu_request();
        let (told, key) = (self.sender.clone(), key.to_owned());
        meridian_loop::spawn(async move {
            let items = match menu {
                Some(path) => menu_items(&connection, &service, &path).await,
                None => Vec::new(),
            };
            told.send(Message::Tray(Event::MenuRead(request, spot, key, items)));
        });
    }

    fn show_icon_menu(&mut self, request: u64, spot: Spot, key: String, mut items: Vec<Value>) {
        if !self.tray.accepts_menu_request(request) {
            return;
        }
        let Some(item) = self.tray.item(&key) else {
            return;
        };
        let behind = Tray::behind(item);
        items.extend(Tray::chevron_item(item));
        if items.is_empty() {
            return;
        }
        let in_card = behind && self.tray.behind_shown && self.open.as_ref() == Some(&spot);
        if !in_card {
            self.open(spot);
        }
        self.tray.menu = Some(OpenMenu {
            key,
            items,
            shown: Vec::new(),
        });
    }

    fn icon_menu_chose(&mut self, id: &str) {
        let Some(menu) = self.tray.menu.as_ref() else {
            return;
        };
        let Some(item) = self.tray.item(&menu.key) else {
            return;
        };
        if id == CHEVRON_ITEM {
            Tray::keep_behind(item, !Tray::behind(item));
        } else if let (Ok(id), Some(menu_path), Some(connection)) = (
            id.parse::<i32>(),
            item.described.menu.clone(),
            self.tray.connection(),
        ) {
            let (service, item_path) = (item.service.clone(), item.path.clone());
            let token = self.shell.display.activation_token(None);
            meridian_loop::spawn(async move {
                send_token(&connection, &service, &item_path, token).await;
                let clicked = (id, "clicked", Variant::from(0i32), 0u32);
                let _ = connection
                    .call_method(
                        Some(service.as_str()),
                        menu_path.as_str(),
                        Some(DBUSMENU),
                        "Event",
                        &clicked,
                    )
                    .await;
            });
        }
        self.menu_closed();
    }

    pub(super) fn tray_view(
        &self,
        style: &Style,
        surface: BarSurface,
        spot: &Spot,
    ) -> Option<View<Message>> {
        let tray = &self.tray;
        let (behind, shown): (Vec<&Item>, Vec<&Item>) = tray
            .items
            .iter()
            .filter(|item| item.face.is_some())
            .partition(|item| Tray::behind(item));
        if behind.is_empty() && shown.is_empty() {
            return None;
        }
        let open = self.open.as_ref() == Some(spot);
        let mut buttons = Vec::new();
        if !behind.is_empty() {
            let showing = open && tray.behind_shown;
            let mut chevron = bar_button(
                surface,
                icon("pan-down-symbolic", ICON)
                    .align(Align::Center, Align::Center)
                    .into(),
                SIDES,
                showing,
                Self::button_height(),
            )
            .on_press(Message::Tray(Event::Chevron(spot.clone())))
            .opens_menu()
            .tooltip(tr!("more-icons"));
            if showing {
                let icons = behind
                    .iter()
                    .map(|item| self.icon_button(style, BarSurface::OnGlass, spot, item, true));
                let card = crate::motion::apply_card_pose(
                    menu_card(row(icons).spacing(BEHIND_SPACING)),
                    style.motion_style,
                    crate::motion::SurfaceAnchor::Top,
                    Spring::SWIFT,
                );
                chevron = chevron
                    .popover(Side::Bottom, card)
                    .popover_offset(0.0, self.menu_gap(spot))
                    .on_popover_dismissed(Message::MenuClosed);
            }
            buttons.push(chevron.key(CHEVRON_ITEM));
        }
        buttons.extend(
            shown
                .iter()
                .map(|item| self.icon_button(style, surface, spot, item, false)),
        );
        Some(row(buttons).into())
    }

    fn icon_button(
        &self,
        style: &Style,
        surface: BarSurface,
        spot: &Spot,
        item: &Item,
        behind: bool,
    ) -> View<Message> {
        let key = item.key();
        let menu = self
            .tray
            .menu
            .as_ref()
            .filter(|menu| menu.key == key && self.open.as_ref() == Some(spot));
        let face = item
            .face
            .as_ref()
            .map_or_else(meridian_toolkit::empty, |face| face.view(ICON))
            .align(Align::Center, Align::Center);
        let pressed = |button| Message::Tray(Event::Pressed(spot.clone(), key.clone(), button));
        let secondary = pressed(3);
        let scrolled = key.clone();
        let tall = if behind {
            BEHIND_BUTTON
        } else {
            Self::button_height()
        };
        let mut button = bar_button(surface, face, SIDES, menu.is_some(), tall)
            .on_press(pressed(1))
            .on_middle_press(pressed(2))
            .on_touch_long_press(pressed(3))
            .on_secondary_press(move |_, _| secondary.clone())
            .on_wheel(move |_, dy| {
                // A notch is 120, as the wheel counts.
                let delta = (-dy * 120.0).round() as i32;
                Message::Tray(Event::Scrolled(scrolled.clone(), delta))
            })
            .opens_menu_with(pressed(3))
            .key(key);
        if !item.described.tooltip.is_empty() {
            button = button.tooltip(item.described.tooltip.clone());
        }
        let Some(menu) = menu else {
            return button;
        };
        let card = crate::motion::apply_card_pose(
            described_menu(&menu.items, &menu.shown, Some(MENU_WIDTH), &|picked| {
                Message::Tray(Event::Menu(picked))
            }),
            style.motion_style,
            crate::motion::SurfaceAnchor::Top,
            Spring::SWIFT,
        );
        let below = if behind || self.is_left_out(spot) {
            MENU_PADDING + MENU_GAP
        } else {
            MENU_GAP
        };
        button
            .popover(Side::Bottom, card)
            .popover_offset(0.0, below)
            .on_popover_dismissed(Message::Tray(Event::MenuClosed))
    }
}

#[cfg(test)]
mod tests;
