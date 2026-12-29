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
fn privacy_chip_room_clears_magnetic_fan_and_stack_lift_top_travel() {
    use meridian_motion::MotionStyle;

    let room = super::applets::CHIP_ROOM;
    let fan = crate::motion::pill_pose(MotionStyle::MagneticFan, crate::motion::SurfaceAnchor::Top);
    let tilt_overhang = 50.0 * fan.turn.abs().to_radians().sin();
    assert!(
        room.top >= fan.offset.1.abs() + tilt_overhang + 2.0,
        "CHIP_ROOM.top ({}) must clear MagneticFan top travel + bank ({})",
        room.top,
        fan.offset.1.abs() + tilt_overhang
    );

    let lift = crate::motion::pill_pose(MotionStyle::StackLift, crate::motion::SurfaceAnchor::Top);
    let lift_reach = lift.offset.1.abs() + lift.lift * 1.4;
    assert!(
        room.top >= lift_reach + 2.0,
        "CHIP_ROOM.top ({}) must clear StackLift top travel + detach impulse ({lift_reach})",
        room.top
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

#[test]
fn once_built_ins_are_deduplicated_per_output_not_across_outputs() {
    use meridian_applets::{EVERY_DISPLAY, Lane, Placement};
    use meridian_config::groups::Panel;

    let mut panel = Panel::default();
    meridian_applets::set_layout(
        &mut panel,
        EVERY_DISPLAY,
        &[
            Placement::new(Lane::End, "tray"),
            Placement::new(Lane::End, "tray#2"),
            Placement::new(Lane::End, "control-center"),
            Placement::new(Lane::End, "now-playing"),
        ],
    );
    let placed = super::placement::place_outputs(&["DP-1", "HDMI-A-1"], &panel, |_| false);
    for output in ["DP-1", "HDMI-A-1"] {
        let instances: Vec<&str> = placed[output]
            .iter()
            .map(|placement| placement.instance.as_str())
            .collect();
        assert_eq!(
            instances,
            vec!["tray", "control-center", "now-playing"],
            "once built-ins must appear once on {output} without being stripped by DP-1"
        );
    }
}

#[test]
fn layout_edit_clears_stale_left_out_entries_and_bumps_changed_lane_revision() {
    use std::collections::HashMap;

    use meridian_applets::{Lane, Placement};

    use super::Spot;

    let previous = HashMap::from([(
        "DP-1".to_owned(),
        vec![
            Placement::new(Lane::Start, "search"),
            Placement::new(Lane::End, "system-monitor"),
            Placement::new(Lane::End, "space"),
            Placement::new(Lane::End, "custom#1"),
        ],
    )]);
    // Remove the space and move custom#1 to Start while leaving Start/End changed.
    let current = HashMap::from([(
        "DP-1".to_owned(),
        vec![
            Placement::new(Lane::Start, "search"),
            Placement::new(Lane::End, "system-monitor"),
            Placement::new(Lane::End, "control-center"),
        ],
    )]);
    let mut left_out = HashMap::from([
        (
            ("DP-1".to_owned(), Lane::Start, 0),
            vec!["search".to_owned()],
        ),
        (
            ("DP-1".to_owned(), Lane::End, 1),
            vec!["custom#1".to_owned()],
        ),
    ]);
    let mut revisions = HashMap::new();
    let more_end = Spot::more("DP-1", Lane::End);

    let open_changed = super::placement::sync_lane_overflow(
        &previous,
        &current,
        &mut left_out,
        &mut revisions,
        Some(&more_end),
    );

    assert!(
        open_changed,
        "changing a lane invalidates its open More spot"
    );
    assert!(
        !left_out.contains_key(&("DP-1".to_owned(), Lane::End, 1)),
        "stale run index must be cleared when lane layout changes"
    );
    assert_eq!(
        left_out.get(&("DP-1".to_owned(), Lane::Start, 0)),
        Some(&vec!["search".to_owned()]),
        "untouched lane must keep its overflow entries"
    );
    assert_eq!(revisions.get(&("DP-1".to_owned(), Lane::End)), Some(&1));
    assert!(!revisions.contains_key(&("DP-1".to_owned(), Lane::Start)));
    assert!(
        !super::placement::spot_is_placed(&current, &left_out, &more_end),
        "Spot::more must not stay placed once its lane has no left-out items"
    );
}

#[test]
fn program_state_has_popup_only_with_card_menu_or_broken_state() {
    use serde_json::json;

    use crate::program::State;

    let empty = State::default();
    assert!(!empty.has_popup());

    let with_card = State {
        card: Some(json!({"widgets": []})),
        ..State::default()
    };
    assert!(with_card.has_popup());

    let with_menu = State {
        menu: vec![json!({"id": "a", "label": "A"})],
        ..State::default()
    };
    assert!(with_menu.has_popup());

    let broken = State {
        broken: Some("stopped".to_owned()),
        ..State::default()
    };
    assert!(broken.has_popup());
}

#[test]
fn bumping_overflow_run_key_re_emits_same_overflow_indices_after_replacement() {
    use meridian_toolkit::{
        Align, Context, Widget, WidgetLayout, centered_row, empty, row,
        surface::{Component, Surface, WindowOptions, window},
        testing::Driver,
    };

    #[derive(Clone)]
    enum Msg {
        Replace,
        Left(Vec<usize>),
    }

    struct OverflowHarness {
        revision: u64,
        reported: Vec<Vec<usize>>,
    }

    impl Component for OverflowHarness {
        type Message = Msg;

        fn update(&mut self, msg: Msg) {
            match msg {
                Msg::Replace => self.revision += 1,
                Msg::Left(left) => self.reported.push(left),
            }
        }

        fn view(&self, _cx: &Context) -> Vec<Surface<Msg>> {
            let run = row![
                empty().min_size(60.0, 20.0),
                empty().min_size(60.0, 20.0).overflow_priority(1),
                empty().min_size(20.0, 20.0).overflow_indicator(),
            ]
            .on_overflow(Msg::Left)
            .key(("end", 0usize, self.revision));
            let bar = centered_row(
                empty().min_size(40.0, 20.0),
                empty().min_size(40.0, 20.0),
                row![run].align(Align::End, Align::Center),
            );
            vec![window("overflow-key", WindowOptions::default(), bar)]
        }
    }

    let mut driver = Driver::with_size(170.0, 32.0, |_| OverflowHarness {
        revision: 0,
        reported: Vec::new(),
    });
    assert_eq!(driver.with(|s| s.reported.clone()), vec![vec![1]]);

    driver.send(Msg::Replace);
    assert_eq!(
        driver.with(|s| s.reported.clone()),
        vec![vec![1], vec![1]],
        "bumping the run key must re-emit on_overflow even when the same index overflows"
    );
}
