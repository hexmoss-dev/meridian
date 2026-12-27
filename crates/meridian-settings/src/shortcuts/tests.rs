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
