use std::time::{Duration, Instant};

use meridian_toolkit::{
    Context, Widget, WidgetLayout, empty,
    style::{Choices, SWITCH_SETTLE, Scheme, Style},
    surface::{Component, Surface, WindowOptions, window},
    testing::Driver,
};

use super::{ATTACHED_RADIUS, Edge, Shade, ShadeTracker, across, attached, text_on};

#[test]
fn a_colour_chosen_has_the_text_most_seen_on_it() {
    let light = text_on([0.0, 0.0, 0.0, 1.0]);
    assert!(
        light[..3].iter().all(|&channel| channel > 0.94),
        "{light:?}"
    );
    assert!(light[3] >= 0.90, "{light:?}");
    let dark = text_on([1.0, 1.0, 0.8, 1.0]);
    assert!(dark[..3].iter().all(|&channel| channel < 0.14), "{dark:?}");
    assert!(dark[3] >= 0.85, "{dark:?}");
}

#[test]
fn plateless_shade_tracker_enforces_hysteresis_and_settle_cooldown() {
    let t0 = Instant::now();
    let mut tracker = ShadeTracker::new();
    assert_eq!(tracker.shade(), Shade::Dark);

    // Mid-band below threshold stays dark and seeds the hysteresis band.
    assert_eq!(tracker.update_at(165.0 / 255.0, t0), (false, None));
    assert_eq!(tracker.shade(), Shade::Dark);

    // Crossing 166 flips to light immediately with no pending wake.
    let t1 = t0 + Duration::from_millis(50);
    assert_eq!(tracker.update_at(166.0 / 255.0, t1), (true, None));
    assert_eq!(tracker.shade(), Shade::Light);

    // Inside hysteresis band (139..=165) holds light without flicker.
    assert_eq!(
        tracker.update_at(139.0 / 255.0, t1 + Duration::from_millis(100)),
        (false, None)
    );
    assert_eq!(tracker.shade(), Shade::Light);

    // Reversal within SWITCH_SETTLE is deferred with a wake duration and
    // cancels if the backdrop returns bright before 500 ms.
    let (changed, wake) = tracker.update_at(138.0 / 255.0, t1 + Duration::from_millis(100));
    assert!(!changed);
    assert_eq!(wake, Some(Duration::from_millis(400)));
    assert_eq!(tracker.shade(), Shade::Light);
    assert_eq!(
        tracker.update_at(200.0 / 255.0, t1 + Duration::from_millis(200)),
        (false, None)
    );

    // Sustained reversal commits via tick_at once SWITCH_SETTLE elapses.
    let (changed, wake) = tracker.update_at(138.0 / 255.0, t1 + Duration::from_millis(250));
    assert!(!changed);
    assert_eq!(wake, Some(Duration::from_millis(250)));
    assert_eq!(
        tracker.tick_at(t1 + Duration::from_millis(499)),
        (false, Some(Duration::from_millis(1)))
    );
    assert_eq!(tracker.shade(), Shade::Light);
    assert_eq!(tracker.tick_at(t1 + SWITCH_SETTLE), (true, None));
    assert_eq!(tracker.shade(), Shade::Dark);
}

#[test]
fn across_uses_unified_glass_fill_and_attached_respects_shadows() {
    struct EdgeProbe(Choices);
    impl Component for EdgeProbe {
        type Message = ();
        fn choices(&self, _session: Choices) -> Choices {
            self.0
        }
        fn update(&mut self, (): ()) {}
        fn view(&self, cx: &Context) -> Vec<Surface<()>> {
            let bar = across(cx.style(), Edge::Bottom, empty())
                .min_size(200.0, 48.0)
                .key("across-bar");
            let hung = attached(cx.style(), Edge::Top, ATTACHED_RADIUS, 36.0, empty())
                .min_size(200.0, 36.0)
                .key("attached-bar");
            vec![window(
                "edge-probe",
                WindowOptions::new(),
                meridian_toolkit::column![bar, hung],
            )]
        }
    }

    let dark_glass_choices = Choices {
        scheme: Scheme::Dark,
        glass: true,
        shadows: false,
        ..Choices::default()
    };
    let dark_driver = Driver::with_size(320.0, 160.0, move |_| EdgeProbe(dark_glass_choices));
    assert_eq!(dark_driver.drawn_background_of_key("across-bar"), None);
    assert_eq!(
        dark_driver
            .drawn_glass_of_key("across-bar")
            .expect("dark across glass")
            .frost,
        2
    );

    let light_glass_choices = Choices {
        scheme: Scheme::Light,
        glass: true,
        shadows: false,
        ..Choices::default()
    };
    let light_style = Style::new(light_glass_choices);
    let light_driver = Driver::with_size(320.0, 160.0, move |_| EdgeProbe(light_glass_choices));
    let light_bg = light_driver
        .drawn_background_of_key("across-bar")
        .expect("light across cool glass sheen");
    assert_eq!(
        light_bg.color,
        light_style.glass(meridian_toolkit::style::Tier::Bar).fill
    );
    assert_eq!(
        light_driver
            .drawn_glass_of_key("across-bar")
            .expect("light across glass")
            .frost,
        2
    );

    let opaque_choices = Choices {
        scheme: Scheme::Dark,
        glass: false,
        shadows: true,
        ..Choices::default()
    };
    let opaque_style = Style::new(opaque_choices);
    let opaque_driver = Driver::with_size(320.0, 160.0, move |_| EdgeProbe(opaque_choices));
    let opaque_bg = opaque_driver
        .drawn_background_of_key("across-bar")
        .expect("opaque across fill");
    assert_eq!(opaque_bg.color, opaque_style.dialog.background);
}
