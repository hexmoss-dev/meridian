use meridian_canvas::{Edit, NodeData};
use meridian_style::{Choices, Scheme, Style};

use super::{
    app_style, assert_lens_count, feed_input, glass_nodes, live_glass_of, nodes, rectangles,
    scrolled_lens_page, style,
};
use crate::{
    WidgetLayout,
    draw::drawn_edits,
    view::{View, empty},
};

#[test]
fn a_battery_is_filled_as_far_as_it_is_charged_in_the_colour_of_its_tint() {
    let style = style(false);
    let charge = |level, tint, written| super::super::Charge {
        level,
        charging: false,
        tint,
        written,
    };
    let height = 20.0;
    let inner = |across: f32| across * height - 2.0 * super::super::BATTERY_INSET;
    let edits = drawn_edits(
        super::super::battery::<()>(&charge(0.3, super::super::Tint::Critical, false), height)
            .styled_in(&style),
        100.0,
        height,
    );
    let fill = rectangles(&edits)
        .into_iter()
        .find(|rectangle| rectangle.color == style.error.color)
        .expect("a fill in red");
    let plain = inner(super::super::BATTERY_BODY.0);
    assert!((fill.rect.width - 0.3 * plain).abs() < 0.01, "{fill:?}");

    let edits = drawn_edits(
        super::super::battery::<()>(&charge(0.8, super::super::Tint::Plugged, true), height)
            .styled_in(&style),
        100.0,
        height,
    );
    let faint = meridian_style::alpha(style.success.color, super::super::BATTERY_UNDER_WRITING);
    let fill = rectangles(&edits)
        .into_iter()
        .find(|rectangle| rectangle.color == faint)
        .expect("a faint green fill under the percentage");
    let written = inner(super::super::BATTERY_WRITTEN_ACROSS);
    assert!((fill.rect.width - 0.8 * written).abs() < 0.01, "{fill:?}");
    assert!(
        nodes(&edits)
            .iter()
            .any(|node| matches!(node, NodeData::Text(_)))
    );
}

#[test]
fn a_battery_on_its_charger_is_green_and_otherwise_red_nearly_empty_and_amber_low() {
    use super::super::Tint;
    assert_eq!(Tint::of(3.0, true, true, 20.0, 5.0), Tint::Plugged);
    assert_eq!(Tint::of(5.0, false, false, 20.0, 5.0), Tint::Critical);
    assert_eq!(Tint::of(4.0, false, true, 20.0, 5.0), Tint::Critical);
    assert_eq!(Tint::of(20.0, false, false, 20.0, 5.0), Tint::Low);
    assert_eq!(Tint::of(70.0, false, true, 20.0, 5.0), Tint::Low);
    assert_eq!(Tint::of(21.0, false, false, 20.0, 5.0), Tint::Plain);
}

#[test]
fn a_level_fills_its_share_and_past_1_in_red() {
    let dark = style(false);
    let rectangles = |level, top| {
        let edits = drawn_edits(
            View::from(super::super::level_bar::<()>(level, top)).styled_in(&dark),
            100.0,
            6.0,
        );
        nodes(&edits)
            .into_iter()
            .filter_map(|node| match node {
                NodeData::Rectangle(rectangle) => Some(*rectangle),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let expected = (meridian_style::control_radius(super::super::LEVEL) * dark.corner_scale)
        .min(super::super::LEVEL / (2.0 * meridian_style::CONTINUOUS));
    let normal = rectangles(0.5, 1.0);
    assert_eq!(normal.len(), 2);
    assert_eq!(normal[0].color[3], 0.15);
    assert_eq!(normal[1].rect.width, 50.0);
    assert_eq!(normal[1].radii, [expected; 4]);
    let louder = rectangles(1.5, 2.0);
    assert_eq!(louder[1].color, dark.destructive.background);
    assert_eq!(louder[1].rect.width, 75.0);
    assert_eq!(louder[2].rect.width, 50.0);
    assert_eq!(louder[2].radii, [expected, 0.0, 0.0, expected]);
}

#[test]
fn a_level_fills_its_share_softly_and_red_past_normal() {
    let dark = style(false);
    let drawn = |value| {
        let level = super::super::level_slider(
            (empty(), "Volume".to_owned()),
            None,
            (value, 1.5),
            52.0,
            |_, _| (),
        );
        rectangles(&drawn_edits(level.styled_in(&dark), 150.0, 52.0))
    };
    let widths = |drawn: &[meridian_canvas::Rectangle], color: [f32; 4]| {
        drawn
            .iter()
            .filter(|rectangle| rectangle.color == color)
            .map(|rectangle| rectangle.rect.width)
            .collect::<Vec<_>>()
    };
    let quieter = drawn(0.75);
    assert_eq!(widths(&quieter, dark.accent.soft), [75.0]);
    assert_eq!(widths(&quieter, dark.destructive.soft), [] as [f32; 0]);
    assert!(
        quieter
            .iter()
            .all(|rectangle| rectangle.rect.height == 52.0),
        "the bar and its fill alone, no mark across it: {quieter:?}"
    );
    let louder = drawn(1.2);
    assert_eq!(widths(&louder, dark.destructive.soft), [120.0]);
    assert_eq!(widths(&louder, dark.accent.soft), [] as [f32; 0]);
    let silent: f32 = widths(&drawn(0.0), dark.accent.soft).iter().sum();
    assert_eq!(silent, 0.0, "nothing filled at none");
}

#[test]
fn level_fill_keeps_squircle_radii_at_compact_heights() {
    for (scale, expected) in [
        (1.0_f32, meridian_style::control_radius(20.0)),
        (1.5_f32, 20.0 / (2.0 * meridian_style::CONTINUOUS)),
    ] {
        let styled = Style::new(Choices {
            corner_scale: scale,
            ..Choices::default()
        });
        let view = super::super::level_slider(
            (empty(), "Volume".to_owned()),
            None,
            (0.5, 1.0),
            20.0,
            |_, _| (),
        )
        .styled_in(&styled);
        let node = crate::draw::drawn(view, 150.0, 20.0);
        let bar = &node.children[0];
        let drawn_r = bar.look.drawn_radii(bar.place.width, bar.place.height)[0];
        assert!(
            (drawn_r - expected).abs() < 1e-4,
            "scale={scale}: expected squircle radius {expected}, got {drawn_r}"
        );
    }
}

#[test]
fn a_switch_grows_its_knob_on_and_rings_its_track_off() {
    let dark = style(false);
    let drawn = |on, corner_scale, simple_corners| {
        let styled = Style::new(Choices {
            scheme: Scheme::Dark,
            glass: false,
            corner_scale,
            simple_corners,
            ..Choices::default()
        });
        drawn_edits(
            super::super::switch::<()>(on).styled_in(&styled),
            40.0,
            24.0,
        )
    };
    let knob_group = |edits: &[Edit]| {
        nodes(edits)
            .into_iter()
            .filter_map(|node| match node {
                NodeData::Group(group) => Some((group.translation.x, group.scale)),
                _ => None,
            })
            .next_back()
            .expect("the knob's group")
    };
    let on_edits = drawn(true, 1.0, false);
    let on = rectangles(&on_edits);
    assert_eq!(on[0].color, dark.accent.background);
    assert_eq!(on[1].color, [1.0; 4]);
    assert_eq!(on[1].rect.width, super::super::SWITCH_KNOB_ON);
    let (on_x, on_scale) = knob_group(&on_edits);
    assert_eq!(on_x, 19.0);
    assert_eq!((on_scale.x, on_scale.y), (1.0, 1.0));

    let off_edits = drawn(false, 1.0, false);
    let off = rectangles(&off_edits);
    let ring = off[0].border.expect("a ring round the track");
    assert_eq!(ring.width, 1.5);
    assert_eq!(off[1].rect.width, super::super::SWITCH_KNOB_ON);
    assert_eq!(off[1].color[3], 0.55, "a dim knob");
    let (off_x, off_scale) = knob_group(&off_edits);
    assert_eq!(off_x, 7.0);
    let expected_scale = super::super::SWITCH_KNOB_OFF / super::super::SWITCH_KNOB_ON;
    assert!((off_scale.x - expected_scale).abs() < 1e-4);

    let track_base = meridian_style::control_radius(super::super::SWITCH.1);
    let expected_knob = track_base - 3.0 / meridian_style::CONTINUOUS;
    assert!((on[0].radii[0] - track_base).abs() < 1e-4);
    assert!((on[1].radii[0] - expected_knob).abs() < 1e-4);
    assert_eq!(on[1].radii, off[1].radii);

    let square = rectangles(&drawn(true, 0.0, false));
    assert_eq!(square[0].radii, [0.0; 4]);
    assert_eq!(square[1].radii, [0.0; 4]);
    let largest = rectangles(&drawn(true, 2.0, false));
    assert!(
        (largest[0].radii[0] - (super::super::SWITCH.1 / 2.0) / meridian_style::CONTINUOUS).abs()
            < 1e-4
    );
    assert!(
        (largest[1].radii[0] - (super::super::SWITCH_KNOB_ON / 2.0) / meridian_style::CONTINUOUS)
            .abs()
            < 1e-4
    );
    let simple_largest = rectangles(&drawn(true, 2.0, true));
    assert!((simple_largest[0].radii[0] - super::super::SWITCH.1 / 2.0).abs() < 1e-4);
    assert!((simple_largest[1].radii[0] - super::super::SWITCH_KNOB_ON / 2.0).abs() < 1e-4);
}

#[test]
fn level_bar_exposes_progress_indicator_role_and_value() {
    use crate::access::{self, Role};

    let dark = style(true);
    let root = crate::draw::drawn(
        View::from(super::super::level_bar::<()>(0.75, 1.5)).styled_in(&dark),
        200.0,
        20.0,
    );
    let tree = access::tree(&root, (Role::Window, ""), None, &[]);
    let bars: Vec<_> = tree
        .nodes
        .iter()
        .filter(|(_, node)| node.role() == accesskit::Role::ProgressIndicator)
        .map(|(_, node)| node)
        .collect();
    assert_eq!(bars.len(), 1, "LevelBar must expose ProgressIndicator role");
    assert_eq!(bars[0].numeric_value(), Some(0.75));
    assert_eq!(bars[0].min_numeric_value(), Some(0.0));
    assert_eq!(bars[0].max_numeric_value(), Some(1.5));

    let nan_root = crate::draw::drawn(
        View::from(super::super::level_bar::<()>(f32::NAN, 1.0)).styled_in(&dark),
        200.0,
        20.0,
    );
    let nan_tree = access::tree(&nan_root, (Role::Window, ""), None, &[]);
    let nan_bar = nan_tree
        .nodes
        .iter()
        .find_map(|(_, node)| (node.role() == accesskit::Role::ProgressIndicator).then_some(node))
        .expect("LevelBar ProgressIndicator");
    assert_eq!(nan_bar.numeric_value(), Some(0.0));
    assert_eq!(nan_bar.max_numeric_value(), Some(1.0));
}

fn drag_control_live_glass(view: View<(f32, bool)>, style: &Style) -> Vec<meridian_canvas::Glass> {
    use std::time::{Duration, Instant};

    use crate::{
        draw::{Ids, drawn_with},
        input::Fingers,
        seat::Input,
        tree::{Node, Place},
        view::{Finger, Modifiers},
    };

    let area = Place {
        x: 0.0,
        y: 0.0,
        width: 240.0,
        height: 44.0,
    };
    let mut root = Node::new(view.styled_in(style));
    let mut typesetter = meridian_text::Typesetter::default();
    let mut ids = Ids::default();
    let mut edits = Vec::new();
    root.allocate(area, &mut typesetter);
    drawn_with(&mut root, &mut typesetter, &mut ids, &mut edits);
    assert!(live_glass_of(&root).is_empty(), "rest must emit zero glass");

    let mut fingers = Fingers::default();
    let t0 = Instant::now();
    let mut told = Vec::new();
    feed_input(
        &mut fingers,
        &mut root,
        &Input::Down {
            by: Finger::Pointer,
            x: 100.0,
            y: 22.0,
            keys: Modifiers::default(),
        },
        t0,
        &mut told,
    );
    feed_input(
        &mut fingers,
        &mut root,
        &Input::Moved {
            by: Finger::Pointer,
            x: 165.0,
            y: 22.0,
        },
        t0 + Duration::from_millis(16),
        &mut told,
    );
    fingers.mark(&mut root);
    edits.clear();
    drawn_with(&mut root, &mut typesetter, &mut ids, &mut edits);
    live_glass_of(&root)
}

#[test]
fn shell_level_slider_activates_optical_lens_with_glass_while_osd_and_switch_stay_solid() {
    use crate::WidgetInput;

    for (glass_enabled, glass_apps) in [(true, true), (true, false), (false, true)] {
        let shell_style = Style::new(Choices {
            app: false,
            glass: glass_enabled,
            glass_apps,
            ..Choices::default()
        });
        let slider_live = drag_control_live_glass(
            super::super::level_slider(
                (empty(), "Volume".to_owned()),
                None,
                (0.5, 1.0),
                44.0,
                |v, held| (v, held),
            ),
            &shell_style,
        );
        assert_eq!(
            slider_live.len(),
            usize::from(glass_enabled),
            "control-center level_slider (glass={glass_enabled}, apps={glass_apps})"
        );
        if glass_enabled {
            assert_eq!(slider_live[0].frost, 0);
            assert!(
                slider_live[0].rect.width > slider_live[0].rect.height,
                "shell level slider lens must form a horizontal capsule: {:?}",
                slider_live[0].rect
            );
        }
    }

    let shell_on = Style::new(Choices {
        app: false,
        glass: true,
        glass_apps: true,
        ..Choices::default()
    });
    for (label, view) in [
        (
            "osd level",
            super::super::level(
                (empty(), "Volume".to_owned()),
                (0.5, 1.0),
                44.0,
                |v, held| (v, held),
            ),
        ),
        (
            "control-center switch",
            super::super::switch(false).on_press((0.0, false)),
        ),
    ] {
        assert!(
            drag_control_live_glass(view, &shell_on).is_empty(),
            "{label} dragged in shell style must emit zero optical glass lenses"
        );
    }
}

#[test]
fn switch_emits_clear_optical_lens_while_pressed_and_toggling_and_zero_at_rest() {
    use std::time::Instant;

    use crate::{
        WidgetInput,
        draw::{Ids, drawn_with},
        input::Fingers,
        seat::Input,
        tree::{Node, Place},
        view::{Finger, Modifiers},
    };

    let area = Place {
        x: 0.0,
        y: 0.0,
        width: 40.0,
        height: 24.0,
    };
    for app_glass in [true, false] {
        let styled = app_style(app_glass, Scheme::Dark);
        let make = |on: bool| super::super::switch(on).on_press(()).styled_in(&styled);
        let mut root = Node::new(make(false));
        let mut typesetter = meridian_text::Typesetter::default();
        let mut ids = Ids::default();
        let mut edits = Vec::new();
        root.allocate(area, &mut typesetter);
        drawn_with(&mut root, &mut typesetter, &mut ids, &mut edits);
        assert!(glass_nodes(&edits).is_empty(), "switch rest must be solid");

        let mut fingers = Fingers::default();
        let now = Instant::now();
        let (mut told, mut gone) = (Vec::new(), Vec::new());
        let down = Input::Down {
            by: Finger::Pointer,
            x: 20.0,
            y: 12.0,
            keys: Modifiers::default(),
        };
        feed_input(&mut fingers, &mut root, &down, now, &mut told);
        fingers.mark(&mut root);
        edits.clear();
        drawn_with(&mut root, &mut typesetter, &mut ids, &mut edits);
        assert_lens_count(&root, app_glass, "pressed switch");

        let up = Input::Up {
            by: Finger::Pointer,
        };
        feed_input(&mut fingers, &mut root, &up, now, &mut told);
        root.update(make(true), &mut gone);
        root.allocate(area, &mut typesetter);
        fingers.mark(&mut root);
        edits.clear();
        drawn_with(&mut root, &mut typesetter, &mut ids, &mut edits);
        assert_lens_count(&root, app_glass, "toggling switch");

        if app_glass {
            let cookie = edits
                .iter()
                .find_map(|edit| match edit {
                    Edit::Animate(a)
                        if a.channel == meridian_canvas::Channel::Opacity && a.cookie != 0 =>
                    {
                        Some(a.cookie)
                    }
                    _ => None,
                })
                .expect("toggle lens flight must emit a settle cookie");
            root.settle(cookie, &mut gone, &mut told);
            edits.clear();
            drawn_with(&mut root, &mut typesetter, &mut ids, &mut edits);
            assert_eq!(
                live_glass_of(&root).len(),
                0,
                "settled switch must be solid"
            );
        }
    }
}

#[test]
fn toggle_group_drags_across_segments_with_clear_optical_lens_and_zero_glass_at_rest() {
    use std::time::{Duration, Instant};

    use crate::{
        draw::{Ids, drawn_with},
        input::Fingers,
        rows::{Toggle, toggle_group},
        seat::Input,
        tree::{Node, Place},
        view::{Finger, Modifiers},
    };

    let area = Place {
        x: 0.0,
        y: 0.0,
        width: 300.0,
        height: 44.0,
    };
    for app_glass in [true, false] {
        let styled = app_style(app_glass, Scheme::Light);
        let make = |chosen: usize| {
            toggle_group(
                [
                    Toggle::text("Day", 0_usize),
                    Toggle::text("Week", 1_usize),
                    Toggle::text("Month", 2_usize),
                ],
                Some(chosen),
            )
            .styled_in(&styled)
        };
        let mut chosen = 0_usize;
        let mut root = Node::new(make(chosen));
        let mut typesetter = meridian_text::Typesetter::default();
        let mut ids = Ids::default();
        let mut edits = Vec::new();
        root.allocate(area, &mut typesetter);
        drawn_with(&mut root, &mut typesetter, &mut ids, &mut edits);
        assert!(glass_nodes(&edits).is_empty(), "toggle_group rest solid");

        let mut fingers = Fingers::default();
        let t0 = Instant::now();
        let (mut told, mut gone) = (Vec::new(), Vec::new());
        let (origin_x, seg_w) = (root.place.x, root.place.width / 3.0);
        let y = root.place.y + root.place.height / 2.0;

        let down = Input::Down {
            by: Finger::Pointer,
            x: origin_x + seg_w * 0.5,
            y,
            keys: Modifiers::default(),
        };
        let moved = Input::Moved {
            by: Finger::Pointer,
            x: origin_x + seg_w * 2.5,
            y,
        };
        feed_input(&mut fingers, &mut root, &down, t0, &mut told);
        feed_input(
            &mut fingers,
            &mut root,
            &moved,
            t0 + Duration::from_millis(16),
            &mut told,
        );
        if let Some(&next) = told.last() {
            chosen = next;
            root.update(make(chosen), &mut gone);
            root.allocate(area, &mut typesetter);
        }
        fingers.mark(&mut root);
        edits.clear();
        drawn_with(&mut root, &mut typesetter, &mut ids, &mut edits);
        assert_eq!(chosen, 2, "dragging across segments must select target");
        assert_lens_count(&root, app_glass, "toggle_group drag");

        let up = Input::Up {
            by: Finger::Pointer,
        };
        feed_input(
            &mut fingers,
            &mut root,
            &up,
            t0 + Duration::from_millis(32),
            &mut told,
        );
        fingers.mark(&mut root);
        edits.clear();
        drawn_with(&mut root, &mut typesetter, &mut ids, &mut edits);
        assert_eq!(live_glass_of(&root).len(), 0, "released toggle_group solid");
    }
}

#[test]
fn touch_scroll_in_scrolled_page_never_flashes_lenses() {
    use std::time::{Duration, Instant};

    use crate::{
        draw::drawn_with,
        input::Fingers,
        seat::Input,
        tree::Shown,
        view::{Finger, Modifiers},
    };

    let (mut root, area, mut typesetter, mut ids) = scrolled_lens_page();
    let mut edits = Vec::new();
    let mut fingers = Fingers::default();
    let mut now = Instant::now();
    let cases = [
        ("empty space", 1_i32, (160.0_f32, 220.0_f32)),
        ("switch row", 2, (160.0, 74.0)),
        ("slider", 3, (160.0, 124.0)),
        ("toggle_group", 4, (60.0, 172.0)),
    ];

    for (name, finger_id, (x, y)) in cases {
        if let Shown::Scroll(scrolled) = &mut root.shown {
            scrolled.offset = 0.0;
            scrolled.glide = None;
        }
        root.allocate(area, &mut typesetter);
        let mut told = Vec::new();
        feed_input(
            &mut fingers,
            &mut root,
            &Input::Down {
                by: Finger::Touch(finger_id),
                x,
                y,
                keys: Modifiers::default(),
            },
            now,
            &mut told,
        );
        fingers.mark(&mut root);
        edits.clear();
        drawn_with(&mut root, &mut typesetter, &mut ids, &mut edits);
        assert_eq!(
            live_glass_of(&root).len(),
            0,
            "touch down on {name} inside Scroll must not flash any optical lens"
        );

        for dy in [16.0_f32, 60.0] {
            now += Duration::from_millis(16);
            feed_input(
                &mut fingers,
                &mut root,
                &Input::Moved {
                    by: Finger::Touch(finger_id),
                    x,
                    y: y - dy,
                },
                now,
                &mut told,
            );
            fingers.mark(&mut root);
            edits.clear();
            drawn_with(&mut root, &mut typesetter, &mut ids, &mut edits);
            assert_eq!(
                live_glass_of(&root).len(),
                0,
                "vertical touch scroll starting on {name} must emit zero optical lenses"
            );
        }
        let offset = match &root.shown {
            Shown::Scroll(scrolled) => scrolled.offset,
            _ => panic!("expected Scroll root"),
        };
        assert!(
            offset > 10.0,
            "vertical touch drag starting on {name} must scroll the page (offset={offset})"
        );

        now += Duration::from_millis(16);
        feed_input(
            &mut fingers,
            &mut root,
            &Input::Up {
                by: Finger::Touch(finger_id),
            },
            now,
            &mut told,
        );
        fingers.mark(&mut root);
        edits.clear();
        drawn_with(&mut root, &mut typesetter, &mut ids, &mut edits);
        assert_eq!(live_glass_of(&root).len(), 0);
    }
}

#[test]
fn scrolled_page_controls_activate_lenses_on_horizontal_touch_and_pointer_press() {
    use std::time::{Duration, Instant};

    use crate::{
        draw::drawn_with,
        input::Fingers,
        seat::Input,
        view::{Finger, Modifiers},
    };

    let (mut root, _, mut typesetter, mut ids) = scrolled_lens_page();
    let mut edits = Vec::new();
    let mut fingers = Fingers::default();
    let mut now = Instant::now();
    let mut told = Vec::new();

    for (label, finger, start, moved_to) in [
        (
            "slider touch",
            Finger::Touch(5),
            (120.0, 124.0),
            Some((180.0, 124.0)),
        ),
        (
            "toggle_group touch",
            Finger::Touch(6),
            (50.0, 172.0),
            Some((170.0, 172.0)),
        ),
        ("switch pointer", Finger::Pointer, (160.0, 74.0), None),
    ] {
        now += Duration::from_millis(32);
        feed_input(
            &mut fingers,
            &mut root,
            &Input::Down {
                by: finger,
                x: start.0,
                y: start.1,
                keys: Modifiers::default(),
            },
            now,
            &mut told,
        );
        if let Some((mx, my)) = moved_to {
            now += Duration::from_millis(16);
            feed_input(
                &mut fingers,
                &mut root,
                &Input::Moved {
                    by: finger,
                    x: mx,
                    y: my,
                },
                now,
                &mut told,
            );
        }
        fingers.mark(&mut root);
        edits.clear();
        drawn_with(&mut root, &mut typesetter, &mut ids, &mut edits);
        assert_eq!(
            live_glass_of(&root).len(),
            1,
            "{label} inside Scroll must activate its optical lens"
        );

        now += Duration::from_millis(16);
        feed_input(
            &mut fingers,
            &mut root,
            &Input::Up { by: finger },
            now,
            &mut told,
        );
        fingers.mark(&mut root);
        edits.clear();
        drawn_with(&mut root, &mut typesetter, &mut ids, &mut edits);
        assert_eq!(live_glass_of(&root).len(), 0);
    }
}

#[test]
fn level_control_fill_tracks_drag_instantly_while_held() {
    use meridian_canvas::Channel;

    use crate::{
        draw::{Ids, drawn_with},
        tree::{Node, Place},
    };

    let styled = app_style(true, Scheme::Dark);
    let build = |value: f32| {
        super::super::level(
            (empty(), "Volume".to_owned()),
            (value, 1.0),
            40.0,
            |v, h| (v, h),
        )
        .min_size(200.0, 40.0)
        .styled_in(&styled)
    };
    let area = Place {
        x: 0.0,
        y: 0.0,
        width: 200.0,
        height: 40.0,
    };
    let mut root = Node::new(build(0.4));
    let mut typesetter = meridian_text::Typesetter::default();
    let mut ids = Ids::default();
    let mut gone = Vec::new();
    let mut edits = Vec::new();
    root.allocate(area, &mut typesetter);
    drawn_with(&mut root, &mut typesetter, &mut ids, &mut edits);

    // Held drag moves fill immediately without lagging on a Bounds spring.
    root.children[0].touched.held = true;
    root.update(build(0.75), &mut gone);
    root.allocate(area, &mut typesetter);
    edits.clear();
    drawn_with(&mut root, &mut typesetter, &mut ids, &mut edits);
    assert!(
        !edits
            .iter()
            .any(|e| matches!(e, Edit::Animate(a) if a.channel == Channel::Bounds)),
        "held level fill must snap immediately without Bounds animation: {edits:?}"
    );

    // Programmatic update while not held keeps smooth Bounds animation.
    root.children[0].touched.held = false;
    root.update(build(0.25), &mut gone);
    root.allocate(area, &mut typesetter);
    edits.clear();
    drawn_with(&mut root, &mut typesetter, &mut ids, &mut edits);
    assert!(
        edits
            .iter()
            .any(|e| matches!(e, Edit::Animate(a) if a.channel == Channel::Bounds)),
        "unheld level update should animate fill bounds"
    );
}
