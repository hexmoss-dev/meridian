use meridian_toolkit::{
    Align, Context, Placed, View, WidgetLayout,
    surface::{Component, Surface, WindowOptions, window},
    testing::Driver,
};

use super::*;

#[test]
fn name_pill_and_spinner_badge_lay_out_with_explicit_squircle_dimensions() {
    #[derive(Clone)]
    enum Msg {
        Pill(Placed),
        Badge(Placed),
    }
    struct Probe {
        pill: Option<Placed>,
        badge: Option<Placed>,
    }
    impl Component for Probe {
        type Message = Msg;
        fn update(&mut self, msg: Msg) {
            match msg {
                Msg::Pill(placed) => self.pill = Some(placed),
                Msg::Badge(placed) => self.badge = Some(placed),
            }
        }
        fn view(&self, _: &Context) -> Vec<Surface<Msg>> {
            let content: View<Msg> = meridian_toolkit::col![
                name_pill("Files")
                    .align(Align::Start, Align::Start)
                    .on_placed(Msg::Pill),
                spinner_badge(48.0)
                    .align(Align::Start, Align::Start)
                    .on_placed(Msg::Badge),
            ]
            .into();
            vec![window("dock-items", WindowOptions::default(), content)]
        }
    }

    let driver = Driver::with_size(200.0, 200.0, |_| Probe {
        pill: None,
        badge: None,
    });
    let (pill, badge) = driver.with(|probe| (probe.pill, probe.badge));
    let pill = pill.expect("name_pill laid out");
    let badge = badge.expect("spinner_badge laid out");
    assert!(pill.height >= NAME_HEIGHT - 0.01);
    assert!(meridian_toolkit::style::control_radius(NAME_HEIGHT) < NAME_HEIGHT / 2.0 - 0.01);
    let expected_badge = (48.0 * BADGE_SIZE).round().max(18.0);
    assert!((badge.width - expected_badge).abs() < 0.01);
    assert!((badge.height - expected_badge).abs() < 0.01);
    assert!(meridian_toolkit::style::control_radius(expected_badge) < expected_badge / 2.0 - 0.01);
}

#[test]
fn spinner_badge_does_not_nest_glass_inside_dock() {
    use meridian_toolkit::{
        Widget,
        style::{Choices, Scheme},
    };

    struct BadgeHarness(Choices);

    impl Component for BadgeHarness {
        type Message = ();

        fn choices(&self, _session: Choices) -> Choices {
            self.0
        }

        fn update(&mut self, (): ()) {}

        fn view(&self, _: &Context) -> Vec<Surface<()>> {
            vec![window(
                "dock-badge",
                WindowOptions::default(),
                spinner_badge(48.0).key("badge"),
            )]
        }
    }

    let choices = Choices {
        scheme: Scheme::Dark,
        glass: true,
        ..Choices::default()
    };
    let driver = Driver::with_size(100.0, 100.0, move |_| BadgeHarness(choices));
    let bg = driver
        .drawn_background_of_key("badge")
        .expect("spinner badge fill");
    assert!(
        bg.border.is_some() && bg.color[3] >= 0.70,
        "spinner_badge inside glass dock must paint an opaque/inset pill instead of nested Tier::Bar glass: {bg:?}"
    );
}
