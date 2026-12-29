//! The menus of the dock's icons, opened by a secondary click: an app's
//! windows, what its desktop entry offers, pinning and quitting; a
//! picture's Restore and Close; a folder's, a drive's and the Trash's own.

use meridian_locale::tr;
use meridian_toolkit::{
    Keystroke, Keysym, MenuItem, View, WidgetInput, WidgetLayout, fitted, menu,
};

use super::{
    Message, Row, devices,
    items::{Item, Kind},
    trash,
};
use crate::apps::{self, AppChoice};

/// Maximum width of a dock context menu card so long labels ellipsize cleanly.
const MENU_MAX_WIDTH: f32 = 310.0;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Choice {
    Focus(u32),
    Close(u32),
    App(AppChoice),
    Quit,
    ForceQuit,
    Open,
    OpenFile(String),
    EmptyTrash,
    Remove,
    Unlock,
    Mount,
    Lock,
    Eject,
}

impl Row {
    pub(super) fn open_menu(&mut self, key: String) {
        let Some(item) = self.item(&key) else {
            return;
        };
        match item.kind {
            Kind::Launcher | Kind::Line | Kind::Space => return,
            Kind::Program => {
                self.press_program(&key, 3);
                return;
            }
            Kind::Minimized if item.windows.is_empty() => return,
            _ => {}
        }
        self.replace_menu(key, false, |row, key| row.card_shown(key, true));
    }

    pub(super) fn replace_menu(
        &mut self,
        key: String,
        grid_open: bool,
        open: impl FnOnce(&mut Self, &str),
    ) {
        self.dismiss_menu_without_zoom();
        open(self, &key);
        self.hovered = None;
        self.menu_seq = self.menu_seq.wrapping_add(1);
        self.menu = Some(key);
        self.grid_open = grid_open;
    }

    pub(super) fn dismiss_menu_without_zoom(&mut self) {
        if let Some(key) = self.menu.take() {
            self.card_shown(&key, false);
            self.program_closed(&key);
        }
        self.grid_open = false;
    }

    pub(super) fn menu_closed(&mut self) {
        self.dismiss_menu_without_zoom();
        let inside = self.pointer_inside;
        self.zoom_to(inside);
        self.hide_soon();
    }

    pub(super) fn chose(&mut self, key: &str, choice: Choice) {
        self.menu_closed();
        let wayland = &self.shell.wayland;
        match choice {
            Choice::Focus(id) => wayland.activate(id),
            Choice::Close(id) => wayland.close(id),
            Choice::Quit => {
                if let Some(item) = self.item(key) {
                    for window in self.windows_of(item) {
                        self.shell.wayland.close(window.id);
                    }
                }
            }
            Choice::ForceQuit => {
                if let Some(item) = self.item(key) {
                    for window in self.windows_of(item) {
                        self.shell.wayland.force_close(window.id);
                    }
                }
            }
            Choice::App(AppChoice::NewWindow) => self.launch(key, true),
            Choice::App(AppChoice::Run(action)) => {
                if let Some(app) = self.item(key).and_then(|item| item.app.clone()) {
                    apps::run_action(&app, &action);
                }
            }
            Choice::App(AppChoice::Pin(true)) => {
                let mut ids = apps::pinned();
                if !ids.iter().any(|id| id == key) {
                    ids.push(key.to_owned());
                    apps::set_pinned(&ids);
                }
            }
            Choice::App(AppChoice::Pin(false)) => Self::unpin(key),
            Choice::Open => match self.item(key).map(|item| item.kind) {
                Some(Kind::Device) => self.open_device(key),
                Some(Kind::Stack) => {
                    apps::open_uri(key.strip_prefix(super::STACK_KEY).unwrap_or(key));
                }
                Some(Kind::Trash) => self.pressed(key),
                _ => {}
            },
            Choice::OpenFile(uri) => apps::open_uri(&uri),
            Choice::EmptyTrash => trash::empty_trash(&self.shell),
            Choice::Remove => Self::remove_folder(key),
            Choice::Unlock => self.unlock_device(key),
            Choice::Mount => self.mount_device(key),
            Choice::Lock => self.lock_device(key),
            Choice::Eject => self.eject_device(key),
        }
    }

    pub(super) fn menu_of(
        &self,
        item: &Item,
        motion_style: meridian_motion::MotionStyle,
    ) -> Option<View<Message>> {
        if self.menu.as_ref() != Some(&item.key) {
            return None;
        }
        let escaped = |keystroke: &Keystroke| {
            (keystroke.pressed && keystroke.keysym == Keysym::Escape).then_some(Message::MenuClosed)
        };
        match item.kind {
            Kind::Applet => {
                return self.applet_card(item).map(|card| card.on_key(escaped));
            }
            Kind::Program => {
                return self.program_popup(item).map(|popup| popup.on_key(escaped));
            }
            Kind::Stack if self.grid_open => {
                return self
                    .folder_grid(item, motion_style)
                    .map(|grid| grid.on_key(escaped));
            }
            _ => {}
        }
        let key = item.key.clone();
        let chosen = move |choice| Message::Chose(key.clone(), choice);
        let entry = |label: String, choice| MenuItem::new(label, chosen(choice));
        let sections = match item.kind {
            Kind::Trash => vec![vec![
                entry(tr!("open"), Choice::Open),
                entry(tr!("empty-trash"), Choice::EmptyTrash),
            ]],
            Kind::Stack => vec![vec![
                entry(tr!("open"), Choice::Open),
                entry(tr!("remove-from-dock"), Choice::Remove),
            ]],
            Kind::Device => {
                let items: Vec<MenuItem<Message>> = devices::menu_entries(&self.shell, &item.key)
                    .into_iter()
                    .map(|action| match action {
                        devices::DeviceMenuEntry::Open => entry(tr!("open"), Choice::Open),
                        devices::DeviceMenuEntry::Unlock => entry(tr!("unlock"), Choice::Unlock),
                        devices::DeviceMenuEntry::Mount => entry(tr!("mount"), Choice::Mount),
                        devices::DeviceMenuEntry::Lock => entry(tr!("lock"), Choice::Lock),
                        devices::DeviceMenuEntry::Eject => entry(tr!("eject"), Choice::Eject),
                        devices::DeviceMenuEntry::Unmount => entry(tr!("unmount"), Choice::Eject),
                    })
                    .collect();
                if items.is_empty() {
                    return None;
                }
                vec![items]
            }
            Kind::Minimized => {
                let id = *item.windows.first()?;
                vec![vec![
                    entry(tr!("restore"), Choice::Focus(id)),
                    entry(tr!("close"), Choice::Close(id)),
                ]]
            }
            Kind::App => self.app_menu(item),
            Kind::Launcher | Kind::Line | Kind::Space | Kind::Program | Kind::Applet => {
                return None;
            }
        };
        let menu = dock_menu(sections);
        Some(menu.on_key(escaped))
    }

    fn app_menu(&self, item: &Item) -> Vec<Vec<MenuItem<Message>>> {
        let windows = self.windows_of(item);
        let key = item.key.clone();
        let chose = move |choice| Message::Chose(key.clone(), choice);
        let focusing: Vec<MenuItem<Message>> = windows
            .iter()
            .map(|window| {
                let title = if window.title.is_empty() {
                    &window.app_id
                } else {
                    &window.title
                };
                MenuItem::new(title.clone(), chose(Choice::Focus(window.id)))
            })
            .collect();
        let quitting = app_quit_items(
            windows.len(),
            self.settings().show_force_quit,
            chose(Choice::Quit),
            chose(Choice::ForceQuit),
        );
        let Some(app) = &item.app else {
            return vec![focusing, quitting];
        };
        let pinned = Some(item.pinned);
        apps::app_menu_items(app, focusing, pinned, quitting, move |choice| {
            chose(Choice::App(choice))
        })
    }
}

fn app_quit_items<M>(
    window_count: usize,
    show_force_quit: bool,
    quit: M,
    force_quit: M,
) -> Vec<MenuItem<M>> {
    if window_count == 0 {
        return Vec::new();
    }
    let quit_label = if window_count > 1 {
        tr!("quit-all-windows")
    } else {
        tr!("quit")
    };
    let mut items = vec![MenuItem::new(quit_label, quit)];
    if show_force_quit {
        items.push(MenuItem::new(tr!("force-quit"), force_quit).destructive());
    }
    items
}

fn dock_menu<M: Clone + 'static>(sections: Vec<Vec<MenuItem<M>>>) -> View<M> {
    menu(fitted(MENU_MAX_WIDTH, sections)).max_width(MENU_MAX_WIDTH)
}

#[cfg(test)]
mod tests;
