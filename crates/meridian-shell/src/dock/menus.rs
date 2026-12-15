//! The menus of the dock's icons, opened by a secondary click: an app's
//! newest notification while its icon has a dot, its windows, what its
//! desktop entry offers, pinning and quitting; a picture's Restore and
//! Close; a folder's, a drive's and the Trash's own.

use meridian_locale::tr;
use meridian_toolkit::{
    Keystroke, Keysym, MenuItem, View, WidgetInput, WidgetLayout, fitted, headed_menu, menu,
    style::Style,
};

use super::{
    Message, Row, devices,
    items::{Item, Kind},
    trash,
};
use crate::{
    apps::{self, AppChoice},
    notice,
};

/// Maximum width of a dock context menu card, matching the notification head
/// (`notice::MENU_HEAD`) plus menu card padding so long labels ellipsize cleanly.
const MENU_MAX_WIDTH: f32 = 310.0;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Choice {
    Focus(u32),
    Close(u32),
    App(AppChoice),
    Quit,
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
        self.card_shown(&key, true);
        self.hold_for(key);
        self.grid_open = false;
    }

    pub(super) fn hold_for(&mut self, key: String) {
        self.hovered = None;
        self.menu = Some(key);
        self.zoom_to(false);
    }

    pub(super) fn menu_closed(&mut self) {
        self.head_dragged = None;
        if let Some(key) = self.menu.take() {
            self.card_shown(&key, false);
            self.program_closed(&key);
        }
        self.grid_open = false;
        let inside = self.pointer_inside;
        self.zoom_to(inside);
        self.hide_soon();
    }

    pub(super) fn notice_heard(&mut self, heard: notice::Event) {
        if notice::menu_head_heard(&self.shell, heard, &mut self.head_dragged) {
            self.menu_closed();
        }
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

    pub(super) fn menu_of(&self, style: &Style, item: &Item) -> Option<View<Message>> {
        if self.menu.as_ref() != Some(&item.key) {
            return None;
        }
        let escaped = |keystroke: &Keystroke| {
            (keystroke.pressed && keystroke.keysym == Keysym::Escape).then_some(Message::MenuClosed)
        };
        match item.kind {
            Kind::Applet => {
                return self
                    .applet_card(style, item)
                    .map(|card| card.on_key(escaped));
            }
            Kind::Program => {
                return self.program_popup(item).map(|popup| popup.on_key(escaped));
            }
            Kind::Stack if self.grid_open => {
                return self.folder_grid(item).map(|grid| grid.on_key(escaped));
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
        let head = (item.kind == Kind::App)
            .then(|| {
                notice::menu_head(
                    style,
                    &self.shell,
                    &item.key,
                    self.head_dragged,
                    Message::Notice,
                )
            })
            .flatten();
        let menu = dock_menu(head, sections);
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
        let quit = if windows.len() > 1 {
            tr!("quit-all-windows")
        } else {
            tr!("quit")
        };
        let quitting: Vec<MenuItem<Message>> = (!windows.is_empty())
            .then(|| MenuItem::new(quit, chose(Choice::Quit)))
            .into_iter()
            .collect();
        let Some(app) = &item.app else {
            return vec![focusing, quitting];
        };
        let pinned = Some(item.pinned);
        apps::app_menu_items(app, focusing, pinned, quitting, move |choice| {
            chose(Choice::App(choice))
        })
    }
}

fn dock_menu<M: Clone + 'static>(
    head: Option<View<M>>,
    sections: Vec<Vec<MenuItem<M>>>,
) -> View<M> {
    let sections = fitted(MENU_MAX_WIDTH, sections);
    let shown = match head {
        Some(head) => headed_menu(head, sections),
        None => menu(sections),
    };
    shown.max_width(MENU_MAX_WIDTH)
}

#[cfg(test)]
mod tests {
    use meridian_toolkit::{
        Align, Context, MenuItem, Placed, View, WidgetLayout,
        surface::{Component, Surface, WindowOptions, window},
        testing::Driver,
    };
    use serde_json::json;

    use super::*;
    use crate::{
        notifications::{Notice, Stay},
        program::popup_menu,
    };

    #[derive(Clone)]
    enum ProbeMsg {
        Placed(Placed),
        Picked,
    }

    struct MenuProbe<F> {
        build: F,
        placed: Option<Placed>,
    }

    impl<F: Fn(&Style) -> View<ProbeMsg> + 'static> Component for MenuProbe<F> {
        type Message = ProbeMsg;

        fn update(&mut self, message: ProbeMsg) {
            if let ProbeMsg::Placed(placed) = message {
                self.placed = Some(placed);
            }
        }

        fn view(&self, cx: &Context) -> Vec<Surface<ProbeMsg>> {
            let menu_view = (self.build)(cx.style())
                .align(Align::Start, Align::Start)
                .on_placed(ProbeMsg::Placed);
            vec![window("probe", WindowOptions::default(), menu_view)]
        }
    }

    fn measure_menu(build: impl Fn(&Style) -> View<ProbeMsg> + 'static) -> Placed {
        let driver = Driver::with_size(1200.0, 800.0, |_| MenuProbe {
            build,
            placed: None,
        });
        driver
            .with(|probe| probe.placed)
            .expect("menu must be placed")
    }

    #[test]
    fn dock_menu_caps_long_window_titles_and_desktop_actions() {
        let long_title = format!("Window {}", "LongTitleSegment ".repeat(30));
        let long_action = format!("Action {}", "VeryLongDesktopEntryActionLabel ".repeat(25));
        let keyfile = meridian_desktop::KeyFile::parse(&format!(
            "[Desktop Entry]\nType=Application\nName=LongApp\nExec=true\nActions=long;\n\n[Desktop Action long]\nName={long_action}\nExec=true\n"
        ));
        let desktop = meridian_desktop::DesktopEntry::of(
            "org.example.LongActions",
            std::path::Path::new("org.example.LongActions.desktop"),
            keyfile,
        )
        .expect("parse desktop entry");
        let placed = measure_menu(move |_| {
            let lead = vec![MenuItem::new(long_title.clone(), ProbeMsg::Picked)];
            let sections =
                apps::app_menu_items(&desktop, lead, Some(true), Vec::new(), |_| ProbeMsg::Picked);
            dock_menu(None, sections)
        });
        assert!(
            placed.width <= MENU_MAX_WIDTH + 0.5,
            "dock menu must cap long labels at {MENU_MAX_WIDTH} px, got {}",
            placed.width
        );
        let compact = measure_menu(|_| {
            dock_menu(
                None,
                vec![vec![
                    MenuItem::new("Open", ProbeMsg::Picked),
                    MenuItem::new("Quit", ProbeMsg::Picked),
                ]],
            )
        });
        assert!(
            compact.width < 200.0,
            "compact dock menu must keep natural width, got {}",
            compact.width
        );
    }

    #[test]
    fn dock_headed_menu_caps_long_notification_head() {
        let long_notice = Notice {
            id: 1,
            app: "Very Long Application Name That Keeps Going Beyond Normal Menu Width".to_owned(),
            summary: format!("https://example.invalid/{}", "x".repeat(200)),
            body: "Detailed notification body content that stretches far past a popup width "
                .repeat(15),
            body_links: Vec::new(),
            links: Vec::new(),
            icon: String::new(),
            image: None,
            actions: vec![(
                "open".to_owned(),
                "Open Very Long Notification Action Button Label ".repeat(8),
            )],
            code: None,
            time: 0,
            stays: Stay::Usual,
            reply: None,
        };
        let placed = measure_menu(move |style| {
            let head = notice::menu_head_view(style, &long_notice, 4, None, |_| ProbeMsg::Picked);
            dock_menu(
                Some(head),
                vec![vec![MenuItem::new(
                    "Open Another Long Action Label ".repeat(15),
                    ProbeMsg::Picked,
                )]],
            )
        });
        assert!(
            placed.width <= MENU_MAX_WIDTH + 0.5,
            "headed dock menu must cap long notification head at {MENU_MAX_WIDTH} px, got {}",
            placed.width
        );
    }

    #[test]
    fn dock_program_popup_caps_long_item_labels() {
        let long_label = "Program Applet Menu Entry With Extremely Long Label ".repeat(15);
        let items = vec![
            json!({"id": "a", "label": long_label}),
            json!({"id": "b", "label": "Short"}),
        ];
        let placed = measure_menu(move |_| popup_menu(&items, &[], &|_| ProbeMsg::Picked));
        assert!(
            placed.width <= MENU_MAX_WIDTH + 0.5,
            "program popup menu must cap long labels at {MENU_MAX_WIDTH} px, got {}",
            placed.width
        );
    }
}
