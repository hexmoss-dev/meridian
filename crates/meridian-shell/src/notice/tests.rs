use std::path::Path;

use meridian_desktop::{DesktopEntry, KeyFile};

use super::{action_of, resolve_activated, thrown};
use crate::notifications::Activated;

#[test]
fn thrown_accepts_fast_flicks_and_rejects_reversed_drag() {
    let width = 360.0;
    // Slow drag past 1/3 width throws.
    assert!(thrown(130.0, 0.0, width));
    // Short slow drag does not throw.
    assert!(!thrown(60.0, 0.0, width));
    // Short fast flick in drag direction throws via projected coast.
    assert!(thrown(40.0, 800.0, width));
    // Reversing direction mid-drag does not throw via velocity.
    assert!(!thrown(80.0, -1000.0, width));
}

#[test]
fn resolve_activated_matches_entry_and_entry_action() {
    let entry = DesktopEntry::of(
        "org.example.Updates.desktop",
        Path::new("/tmp/org.example.Updates.desktop"),
        KeyFile::parse(
            "[Desktop Entry]\nType=Application\nName=Updates\nDBusActivatable=true\nExec=updates\n",
        ),
    )
    .expect("desktop entry");
    let all = [entry.clone()];

    let action_target = Activated::EntryAction {
        entry: "org.example.Updates".to_owned(),
        action: "show-updates".to_owned(),
    };
    assert_eq!(resolve_activated(&all, &action_target), Some(entry.clone()));
    assert_eq!(action_of(&action_target), Some("show-updates"));

    let entry_target = Activated::Entry("org.example.Updates".to_owned());
    assert_eq!(resolve_activated(&all, &entry_target), Some(entry));
    assert_eq!(action_of(&entry_target), None);
}

#[test]
fn banner_close_button_uses_glass_item_control() {
    use meridian_toolkit::{
        Align, Context, View, Widget, WidgetLayout,
        style::{Choices, Scheme, Style},
        surface::{Component, Surface, WindowOptions, window},
        testing::Driver,
    };

    struct CloseHarness(Choices);

    impl Component for CloseHarness {
        type Message = ();

        fn choices(&self, _session: Choices) -> Choices {
            self.0
        }

        fn update(&mut self, (): ()) {}

        fn view(&self, _: &Context) -> Vec<Surface<()>> {
            let btn: View<()> = super::close("Dismiss".to_owned(), ())
                .align(Align::Start, Align::Start)
                .key("dismiss");
            vec![window("notice-close", WindowOptions::default(), btn)]
        }
    }

    let choices = Choices {
        scheme: Scheme::Dark,
        glass: true,
        ..Choices::default()
    };
    let style = Style::new(choices);
    let mut driver = Driver::with_size(80.0, 80.0, move |_| CloseHarness(choices));
    driver.pointer_move(12.0, 12.0);
    let bg = driver
        .drawn_background_of_key("dismiss")
        .expect("hovered close button background");
    assert!(
        bg.border.is_some(),
        "glass banner close button must carry inset() rim on hover: {bg:?}"
    );
    let expected = style.controls(true).hover;
    assert!(
        (bg.color[3] - expected).abs() < 1e-4,
        "glass banner close button hover alpha {} must match glass hover shade {expected}",
        bg.color[3]
    );
}
