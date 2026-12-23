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
