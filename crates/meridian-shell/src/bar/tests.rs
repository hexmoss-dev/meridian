use std::time::Duration;

use super::{
    ClockSchedule, clock_schedule, merge_detected_availability, should_probe_bus_availability,
};

#[test]
fn clock_uses_wall_clock_minutes_when_seconds_are_hidden() {
    assert_eq!(
        clock_schedule(false, 250_000_000),
        ClockSchedule::EachMinute
    );
    assert_eq!(
        clock_schedule(true, 250_000_000),
        ClockSchedule::After(Duration::from_millis(760))
    );
}

#[test]
fn detected_availability_merge_keeps_live_confirmed_flags() {
    let live = meridian_pages::Availability {
        streaming: true,
        bluetooth: true,
        wifi: false,
    };
    let detected = meridian_pages::Availability {
        streaming: false,
        bluetooth: false,
        wifi: true,
    };
    assert_eq!(
        merge_detected_availability(live, detected),
        meridian_pages::Availability::all()
    );
}

#[test]
fn local_probe_availability_skips_bus_probe_only_when_bluetooth_and_wifi_confirmed() {
    use std::{
        future::Future,
        pin::pin,
        task::{Context, Poll, Waker},
    };

    let full_probe = meridian_pages::Probe {
        stream_binary: true,
        bluez_unit: true,
        bluetooth_adapter: true,
        nm_unit: true,
        wireless_interface: true,
        ..meridian_pages::Probe::default()
    };
    let seeded = meridian_pages::Availability::from_probe(&full_probe);
    assert_eq!(seeded, meridian_pages::Availability::all());
    assert!(!should_probe_bus_availability(seeded, &full_probe));

    let wired_probe = meridian_pages::Probe {
        stream_unit: true,
        bluez_unit: true,
        bluetooth_adapter: true,
        nm_unit: true,
        ..meridian_pages::Probe::default()
    };
    let wired_seeded = meridian_pages::Availability::from_probe(&wired_probe);
    assert!(should_probe_bus_availability(wired_seeded, &wired_probe));
    assert!(!should_probe_bus_availability(
        meridian_pages::Availability {
            wifi: true,
            ..wired_seeded
        },
        &wired_probe
    ));

    let mut future = pin!(meridian_pages::Availability::detect_with(wired_probe, None));
    let mut cx = Context::from_waker(Waker::noop());
    let Poll::Ready(detected) = future.as_mut().poll(&mut cx) else {
        panic!("detect_with without a bus must resolve immediately");
    };
    assert_eq!(
        merge_detected_availability(wired_seeded, detected),
        wired_seeded
    );
}

#[test]
fn transparent_bar_surface_selects_glass_hover_only_without_underlying_plate() {
    use super::applets::BarSurface;
    use crate::edge::Look;

    assert_eq!(
        BarSurface::resolve(true, Look::Transparent, false),
        BarSurface::GlassHover
    );
    assert_eq!(
        BarSurface::resolve(true, Look::AppColor, false),
        BarSurface::GlassHover
    );
    assert_eq!(
        BarSurface::resolve(true, Look::AppColor, true),
        BarSurface::Plain
    );
    assert_eq!(
        BarSurface::resolve(true, Look::FloatingBar, false),
        BarSurface::OnGlass
    );
    assert_eq!(
        BarSurface::resolve(true, Look::Floating, false),
        BarSurface::OnGlass
    );
    assert_eq!(
        BarSurface::resolve(true, Look::Scheme, false),
        BarSurface::OnGlass
    );
    assert_eq!(
        BarSurface::resolve(false, Look::Transparent, false),
        BarSurface::Plain
    );
}

#[test]
fn bar_glass_hover_shows_pill_fill_on_hover_and_open_only() {
    use meridian_toolkit::{
        Context, Widget, WidgetLayout, WidgetLook, empty,
        style::{Choices, Style},
        surface::{Component, Surface, WidgetMaterial, WindowOptions, window},
        testing::Driver,
    };

    struct BarPillProbe {
        open: bool,
        choices: Choices,
    }

    impl Component for BarPillProbe {
        type Message = ();
        fn choices(&self, _session: Choices) -> Choices {
            self.choices
        }
        fn update(&mut self, (): ()) {}
        fn view(&self, _cx: &Context) -> Vec<Surface<()>> {
            let pill = empty()
                .min_size(40.0, 24.0)
                .radius(12.0)
                .bar_glass_hover(self.open)
                .key("pill");
            vec![window("bar-pill-probe", WindowOptions::new(), pill)]
        }
    }

    let glass_choices = Choices {
        glass: true,
        ..Choices::default()
    };
    let glass_style = Style::new(glass_choices);
    let mut closed = Driver::with_size(80.0, 32.0, move |_| BarPillProbe {
        open: false,
        choices: glass_choices,
    });
    assert!(closed.drawn_background_of_key("pill").is_none());

    closed.pointer_move(20.0, 12.0);
    let hovered = closed
        .drawn_background_of_key("pill")
        .expect("hovered bar pill fill");
    assert!(hovered.color[3] > 0.0);

    let opened = Driver::with_size(80.0, 32.0, move |_| BarPillProbe {
        open: true,
        choices: glass_choices,
    });
    let open_bg = opened
        .drawn_background_of_key("pill")
        .expect("open bar pill fill");
    assert!(open_bg.color[3] > 0.0);

    let opaque_choices = Choices {
        glass: false,
        ..Choices::default()
    };
    let opaque_style = Style::new(opaque_choices);
    let opaque = Driver::with_size(80.0, 32.0, move |_| BarPillProbe {
        open: true,
        choices: opaque_choices,
    });
    let opaque_bg = opaque
        .drawn_background_of_key("pill")
        .expect("opaque open bar pill fill");
    assert!(
        (opaque_bg.color[3] - opaque_style.controls(false).pressed).abs() < 1e-4
            && (open_bg.color[3] - glass_style.controls(true).pressed).abs() < 1e-4
    );
}

#[test]
fn workspace_wheel_uses_60px_continuous_threshold_dominant_axis_and_reset() {
    use meridian_toolkit::{ScrollDelta, ScrollSource};

    let mut wheel = super::dots::Wheel::default();

    // Continuous touchpad scroll below 60 px does not switch workspaces.
    assert_eq!(
        wheel.push(ScrollDelta::new(0.0, 45.0).source(ScrollSource::Finger)),
        0
    );
    // Reset on scroll end or pointer leave discards partial residue.
    wheel.reset();
    assert_eq!(
        wheel.push(ScrollDelta::new(0.0, 45.0).source(ScrollSource::Finger)),
        0
    );
    assert_eq!(
        wheel.push(ScrollDelta::new(0.0, 20.0).source(ScrollSource::Finger)),
        1
    );

    // Dominant axis selects horizontal when |dx| > |dy|.
    wheel.reset();
    assert_eq!(
        wheel.push(ScrollDelta::new(-65.0, 10.0).source(ScrollSource::Finger)),
        -1
    );

    // High-resolution discrete notches (15/120 = 0.125) accumulate to 1 full step.
    wheel.reset();
    for _ in 0..7 {
        assert_eq!(
            wheel.push(ScrollDelta::new(0.0, 15.0 / 120.0).notches(true)),
            0
        );
    }
    assert_eq!(
        wheel.push(ScrollDelta::new(0.0, 15.0 / 120.0).notches(true)),
        1
    );
}
#[test]
fn output_disconnect_prunes_covered_tints_and_overflow_maps() {
    use std::collections::{HashMap, HashSet};

    use meridian_applets::Lane;

    let mut covered = HashSet::from(["DP-1".to_owned(), "HDMI-A-1".to_owned()]);
    let mut tints = HashMap::from([
        ("DP-1".to_owned(), [0.1, 0.2, 0.3, 1.0]),
        ("HDMI-A-1".to_owned(), [0.4, 0.5, 0.6, 1.0]),
    ]);
    let mut left_out = HashMap::from([
        (("DP-1".to_owned(), Lane::End, 0), vec!["clock".to_owned()]),
        (
            ("HDMI-A-1".to_owned(), Lane::Start, 0),
            vec!["apps".to_owned()],
        ),
    ]);

    super::placement::retain_output_maps(&["DP-1"], &mut covered, &mut tints, &mut left_out);

    assert!(covered.contains("DP-1") && !covered.contains("HDMI-A-1"));
    assert!(tints.contains_key("DP-1") && !tints.contains_key("HDMI-A-1"));
    assert!(left_out.contains_key(&("DP-1".to_owned(), Lane::End, 0)));
    assert!(!left_out.contains_key(&("HDMI-A-1".to_owned(), Lane::Start, 0)));
}

#[test]
fn bar_pill_touch_hit_slop_covers_bar_margin_only_for_touch() {
    use meridian_toolkit::{
        Align, Context, WidgetInput, WidgetLayout, label, overlay,
        surface::{Component, Surface, WindowOptions, window},
        testing::Driver,
    };

    use super::{
        Message,
        applets::{BarSurface, bar_button},
    };

    struct PillHarness {
        pressed: usize,
    }

    impl Component for PillHarness {
        type Message = Message;

        fn update(&mut self, msg: Message) {
            if matches!(msg, Message::MenuClosed) {
                self.pressed += 1;
            }
        }

        fn view(&self, _cx: &Context) -> Vec<Surface<Message>> {
            let pill = bar_button(BarSurface::Plain, label("12:00").into(), 12.0, false, 24.0)
                .on_press(Message::MenuClosed);
            let bar = overlay![pill].align(Align::Fill, Align::Fill);
            vec![window("bar-slop", WindowOptions::default(), bar)]
        }
    }

    let mut driver = Driver::with_size(120.0, 32.0, |_| PillHarness { pressed: 0 });
    // Pill height is 24 px with 4 px top/bottom margin inside the 32 px bar.
    // y = 1.0 sits in the top margin outside the visual pill box.
    driver.click_at(24.0, 1.0);
    assert_eq!(
        driver.with(|s| s.pressed),
        0,
        "pointer click in top bar margin must not hit 24 px pill"
    );

    let now = std::time::Instant::now();
    driver.touch_down(1, 24.0, 1.0, now);
    driver.touch_up(1, now);
    assert_eq!(
        driver.with(|s| s.pressed),
        1,
        "touch tap in top bar margin must hit 24 px pill via touch_hit_slop"
    );
}
