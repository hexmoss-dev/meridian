use meridian_locale::tr;
use meridian_toolkit::{
    Context, Role, column,
    surface::{Component, Surface, WindowOptions, window},
    testing::Driver,
};

use super::*;

#[test]
fn toolbar_control_radius_stays_below_circular_half_height() {
    const {
        assert!(TOOL_RADIUS < TOOL_HEIGHT / 2.0 - 0.01);
    }
}

struct WorkingKeysProbe;

impl Component for WorkingKeysProbe {
    type Message = Message;

    fn update(&mut self, _: Message) {}

    fn view(&self, _cx: &Context) -> Vec<Surface<Message>> {
        let keys = column![
            working_key(&Key::new(Action::Backspace, 4), ""),
            working_key(&Key::new(Action::NextLayout, 4), ""),
            working_key(&Key::new(Action::Page(Page::Controls), 4), ""),
            working_key(&Key::new(Action::Space, 16), ""),
        ];
        vec![window("kbd-keys", WindowOptions::default(), keys)]
    }
}

#[test]
fn working_icon_keys_expose_accessible_names_and_button_roles() {
    let mut driver = Driver::with_size(400.0, 200.0, |_| WorkingKeysProbe);
    assert!(driver.shows(&tr!("delete")));
    assert!(driver.shows(&tr!("keyboard-layout")));
    assert!(driver.shows(&tr!("extra-keys")));
    assert!(driver.shows(&tr!("space")));
    driver.press_as(Role::Button, &tr!("keyboard-layout"));
    driver.press_as(Role::Button, &tr!("extra-keys"));
    driver.press_as(Role::Button, &tr!("space"));
}

struct GridKeysProbe {
    layout_name: &'static str,
}

impl Component for GridKeysProbe {
    type Message = Message;

    fn update(&mut self, _: Message) {}

    fn view(&self, cx: &Context) -> Vec<Surface<Message>> {
        let style = cx.style();
        let modifiers = HashMap::new();
        let keys = column![
            key_view_for(
                Shift::Off,
                &modifiers,
                style,
                &Key::new(Action::Backspace, 4),
                self.layout_name,
                false,
                &[],
                false,
            ),
            key_view_for(
                Shift::Off,
                &modifiers,
                style,
                &Key::new(Action::NextLayout, 4),
                self.layout_name,
                false,
                &[],
                false,
            ),
            key_view_for(
                Shift::Off,
                &modifiers,
                style,
                &Key::new(Action::Page(Page::Controls), 4),
                self.layout_name,
                false,
                &[],
                false,
            ),
            key_view_for(
                Shift::Off,
                &modifiers,
                style,
                &Key::new(Action::Space, 16),
                self.layout_name,
                false,
                &[],
                false,
            ),
        ];
        vec![window("grid-keys", WindowOptions::default(), keys)]
    }
}

#[test]
fn grid_icon_keys_expose_accessible_names() {
    let unnamed = Driver::with_size(400.0, 200.0, |_| GridKeysProbe { layout_name: "" });
    assert!(unnamed.shows(&tr!("delete")));
    assert!(unnamed.shows(&tr!("keyboard-layout")));
    assert!(unnamed.shows(&tr!("extra-keys")));
    assert!(unnamed.shows(&tr!("space")));

    let named = Driver::with_size(400.0, 200.0, |_| GridKeysProbe {
        layout_name: "English",
    });
    assert!(named.shows(&tr!("delete")));
    assert!(named.shows("English"));
    assert!(!named.shows(&tr!("space")));
}
