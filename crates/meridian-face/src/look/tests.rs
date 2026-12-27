use meridian_toolkit::{
    Context, Role, WidgetAccess, WidgetInput, label,
    surface::{Component, Surface, WindowOptions, window},
    testing::Driver,
};

use super::{menu, menu_row};

struct MenuProbe {
    picked: Vec<usize>,
}

impl Component for MenuProbe {
    type Message = usize;

    fn update(&mut self, index: usize) {
        self.picked.push(index);
    }

    fn view(&self, _cx: &Context) -> Vec<Surface<usize>> {
        let rows = ["First", "Second", "Third"]
            .into_iter()
            .enumerate()
            .map(|(index, name)| {
                menu_row(label(name).into())
                    .accessible_name(name)
                    .on_press(index)
            })
            .collect();
        vec![window("menu-probe", WindowOptions::default(), menu(rows))]
    }
}

#[test]
fn face_menu_exposes_menu_item_roles_and_arrow_navigation() {
    let mut driver = Driver::with_size(400.0, 300.0, |_| MenuProbe { picked: Vec::new() });
    driver.press_as(Role::MenuItem, "Second");
    assert_eq!(driver.with(|probe| probe.picked.clone()), vec![1]);

    // Arrow navigation moves across items from focused item and wraps.
    driver.focus("First");
    driver.shortcut("Down");
    driver.shortcut("Return");
    driver.shortcut("Up");
    driver.shortcut("Up");
    driver.shortcut("Return");
    assert_eq!(driver.with(|probe| probe.picked.clone()), vec![1, 1, 2]);
}
