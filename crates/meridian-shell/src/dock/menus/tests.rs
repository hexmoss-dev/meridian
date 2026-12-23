use meridian_toolkit::{
    Align, Context, MenuItem, Placed, View, WidgetLayout,
    style::Style,
    surface::{Component, Surface, WindowOptions, window},
    testing::Driver,
};
use serde_json::json;

use super::*;
use crate::program::popup_menu;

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
        dock_menu(sections)
    });
    assert!(
        placed.width <= MENU_MAX_WIDTH + 0.5,
        "dock menu must cap long labels at {MENU_MAX_WIDTH} px, got {}",
        placed.width
    );
    let compact = measure_menu(|_| {
        dock_menu(vec![vec![
            MenuItem::new("Open", ProbeMsg::Picked),
            MenuItem::new("Quit", ProbeMsg::Picked),
        ]])
    });
    assert!(
        compact.width < 200.0,
        "compact dock menu must keep natural width, got {}",
        compact.width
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

#[test]
fn app_quit_items_gate_force_quit_on_opt_in_setting() {
    assert!(!meridian_config::groups::Dock::default().show_force_quit);
    assert!(app_quit_items(0, false, Choice::Quit, Choice::ForceQuit).is_empty());
    assert!(app_quit_items(0, true, Choice::Quit, Choice::ForceQuit).is_empty());

    let single_default = app_quit_items(1, false, Choice::Quit, Choice::ForceQuit);
    let single_default_labels: Vec<&str> = single_default.iter().map(MenuItem::label).collect();
    assert_eq!(single_default_labels, ["Quit"]);

    let multiple_default = app_quit_items(3, false, Choice::Quit, Choice::ForceQuit);
    let multiple_default_labels: Vec<&str> = multiple_default.iter().map(MenuItem::label).collect();
    assert_eq!(multiple_default_labels, ["Quit All Windows"]);

    let single_enabled = app_quit_items(1, true, Choice::Quit, Choice::ForceQuit);
    let single_enabled_labels: Vec<&str> = single_enabled.iter().map(MenuItem::label).collect();
    assert_eq!(single_enabled_labels, ["Quit", "Force Quit"]);

    let multiple_enabled = app_quit_items(3, true, Choice::Quit, Choice::ForceQuit);
    let multiple_enabled_labels: Vec<&str> = multiple_enabled.iter().map(MenuItem::label).collect();
    assert_eq!(multiple_enabled_labels, ["Quit All Windows", "Force Quit"]);
}
