use meridian_toolkit::testing::AppDriver;

use super::{Message, Shown};
use crate::window::Settings;

#[test]
fn color_chooser_cancel_and_escape_clear_hex_draft() {
    let mut app = AppDriver::new(|sender| Settings::new(sender, None));
    for (page, open) in [
        ("panel", Shown::Panel(Message::ChooseColor)),
        ("dock", Shown::Dock(Message::ChooseColor)),
    ] {
        app.send(Shown::Show(page.to_owned()));
        app.send(open.clone());
        let initial = app.value_of("#rrggbb").expect("hex entry");
        let draft = if initial == "#123456" {
            "#654321"
        } else {
            "#123456"
        };
        app.type_into("#rrggbb", draft);
        app.press("Close");

        app.send(open.clone());
        assert_eq!(
            app.value_of("#rrggbb").as_deref(),
            Some(initial.as_str()),
            "{page}: closing the color chooser must clear the hex draft"
        );

        app.type_into("#rrggbb", draft);
        app.send(Shown::Escape);
        app.send(open);
        assert_eq!(
            app.value_of("#rrggbb").as_deref(),
            Some(initial.as_str()),
            "{page}: escaping the color chooser must clear the hex draft"
        );
    }
}
