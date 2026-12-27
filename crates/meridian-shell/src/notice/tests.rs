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

#[test]
fn notice_dismiss_touch_hit_slop_expands_touch_reach_without_changing_pointer_hit_box() {
    use std::{rc::Rc, time::Instant};

    use meridian_toolkit::{
        Context,
        surface::{Component, Surface, WindowOptions, window},
        testing::Driver,
    };

    use crate::notifications::{Notice, Stay};

    #[derive(Clone)]
    struct Msg(super::Event);

    struct NoticeHarness {
        notice: Notice,
        events: Vec<super::Event>,
    }

    impl Component for NoticeHarness {
        type Message = Msg;

        fn update(&mut self, Msg(event): Msg) {
            self.events.push(event);
        }

        fn view(&self, _: &Context) -> Vec<Surface<Msg>> {
            let heard: Rc<dyn Fn(super::Event) -> Msg> = Rc::new(Msg);
            let card = super::view(
                &self.notice,
                super::Shown {
                    banner: true,
                    ..super::Shown::default()
                },
                320.0,
                &heard,
            );
            vec![window("notice", WindowOptions::default(), card)]
        }
    }

    let make_notice = || Notice {
        id: 7,
        app: "Mail".to_owned(),
        icon: String::new(),
        image: None,
        summary: "Message".to_owned(),
        body: "Hello".to_owned(),
        body_links: Vec::new(),
        actions: Vec::new(),
        reply: None,
        code: None,
        links: Vec::new(),
        time: 0,
        stays: Stay::Usual,
    };

    let mut driver = Driver::with_size(320.0, 120.0, |_| NoticeHarness {
        notice: make_notice(),
        events: Vec::new(),
    });
    // Dismiss button sits at x = 320 - 10 - 24 = 286..310, y = 12..36.
    // Tapping inside its top/right card padding (6 px outside the 24x24 visual box)
    // must hit dismiss via touch_hit_slop while a pointer click hits the card.
    let slop_pt = (315.0, 6.0);
    driver.click_at(slop_pt.0, slop_pt.1);
    assert!(
        matches!(
            driver.with(|s| s.events.last().cloned()),
            Some(super::Event::Activate(7, _))
        ),
        "pointer click outside 24x24 dismiss visual bounds must hit card, not dismiss"
    );

    let now = Instant::now();
    driver.touch_down(1, slop_pt.0, slop_pt.1, now);
    driver.touch_up(1, now);
    assert!(
        matches!(
            driver.with(|s| s.events.last().cloned()),
            Some(super::Event::Dismiss(7))
        ),
        "touch tap within 44x44 dismiss touch_hit_slop must dismiss notice"
    );
}
