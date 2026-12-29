use std::{collections::HashMap, rc::Rc};

use meridian_toolkit::{
    Context,
    surface::{Component, Surface},
    testing::Driver,
};

use super::*;

struct Empty;
impl Component for Empty {
    type Message = Shown;
    fn update(&mut self, _: Shown) {}
    fn view(&self, _: &Context) -> Vec<Surface<Shown>> {
        Vec::new()
    }
}

#[test]
fn shortcuts_resolves_app_names_from_cached_map_without_disk_lookup() {
    let driver = Driver::new(|_| Empty);
    let mut page = Shortcuts {
        sender: driver.sender(),
        catalog: AppCatalog::new(),
        app_names: Rc::default(),
        recording: None,
        editing: None,
    };
    assert_eq!(page.app_name("org.example.Demo"), "org.example.Demo");

    let ui = Ui::default();
    let names = HashMap::from([
        ("org.example.Demo.desktop".to_owned(), "Demo App".to_owned()),
        ("org.example.Demo".to_owned(), "Demo App".to_owned()),
    ]);
    page.update(&ui, &Shown::Shortcuts(Message::AppNames(Rc::new(names))));
    assert_eq!(page.app_name("org.example.Demo"), "Demo App");
    assert_eq!(page.app_name("org.example.Demo.desktop"), "Demo App");
}

#[test]
fn replace_accelerator_moves_chord_atomically_between_holders() {
    let minimize_index = ACTIONS
        .iter()
        .position(|action| action.key == "minimize")
        .expect("minimize action");
    let mut kept = Kept {
        apps: vec![
            AppShortcut {
                app_id: "org.example.Pulse".to_owned(),
                id: "play".to_owned(),
                description: "Play / Restart".to_owned(),
                accelerator: String::new(),
            },
            AppShortcut {
                app_id: "org.example.Pulse".to_owned(),
                id: "pause".to_owned(),
                description: "Pause / Unpause".to_owned(),
                accelerator: "<Control><Alt>p".to_owned(),
            },
        ],
        ..Kept::default()
    };

    // Moving a desktop action's chord to an app shortcut updates both in one mutation.
    replace_accelerator(
        &mut kept,
        Holder::Action(minimize_index),
        Holder::App(0),
        "<Super>h",
    );
    assert_eq!(kept.of("minimize"), Vec::<String>::new());
    assert_eq!(kept.apps[0].accelerator, "<Super>h");

    // Moving one app shortcut's chord to another app shortcut updates both in one mutation.
    replace_accelerator(&mut kept, Holder::App(1), Holder::App(0), "<Control><Alt>p");
    assert_eq!(kept.apps[1].accelerator, "");
    assert_eq!(kept.apps[0].accelerator, "<Control><Alt>p");
}
