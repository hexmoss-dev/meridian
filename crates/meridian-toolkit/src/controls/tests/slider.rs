use meridian_style::{Choices, Scheme, Style};

use super::{
    app_style, collect_scales, feed_input, glass_nodes, live_glass_of, rectangles,
    scrolled_slider_page, style,
};
use crate::{
    WidgetLayout,
    draw::drawn_edits,
    view::{View, empty},
};

#[test]
fn a_balance_slid_near_its_middle_rests_there() {
    let at = |x: f32| {
        super::super::share_at(
            &crate::view::Touch {
                finger: crate::view::Finger::Pointer,
                phase: crate::view::Phase::Moved,
                x,
                y: 10.0,
                from_x: x,
                from_y: 10.0,
                width: 220.0,
                height: 20.0,
                set_from: None,
                modifiers: crate::view::Modifiers::default(),
                clicks: 1,
            },
            Some(0.5),
            super::super::SLIDER_KNOB,
        )
    };
    assert_eq!(at(110.0 + super::super::PARK - 1.0), 0.5, "near the middle");
    assert_eq!(at(110.0 - super::super::PARK + 1.0), 0.5);
    assert!(
        at(110.0 + super::super::PARK + 2.0) > 0.5,
        "slid on past it"
    );
    assert!(at(110.0 - super::super::PARK - 2.0) < 0.5);
}

#[test]
fn a_slider_fills_its_thin_track_to_its_knob_and_a_volume_is_lit_as_loud_as_heard() {
    let dark = style(false);
    let drawn = |level| {
        rectangles(&drawn_edits(
            super::super::volume_slider::<()>(0.5, 1.0, level, |_, _| ()).styled_in(&dark),
            228.0,
            32.0,
        ))
    };
    let silent = drawn(0.0);
    let track = silent[0];
    assert_eq!((track.rect.width, track.rect.height), (228.0, 4.0));
    // The knob's middle travels 208 along, from 10 in.
    let filled: f32 = (silent.iter())
        .filter(|rectangle| rectangle.color == dark.accent.background)
        .map(|rectangle| rectangle.rect.width)
        .sum();
    assert_eq!(filled, 114.0);
    assert!(
        silent
            .iter()
            .any(|rectangle| (rectangle.rect.width, rectangle.rect.height) == (20.0, 20.0)),
        "a knob 20 across: {silent:?}"
    );
    let lit = |drawn: &[meridian_canvas::Rectangle]| {
        (drawn.iter())
            .filter(|rectangle| rectangle.color == super::super::LEVEL_LIGHT)
            .map(|rectangle| rectangle.rect.width)
            .collect::<Vec<_>>()
    };
    assert!(
        lit(&silent).iter().all(|&width| width == 0.0),
        "no light in silence: {silent:?}"
    );
    assert_eq!(lit(&drawn(0.25)), [57.0]);
}

#[test]
fn slider_knob_scales_with_corner_size_while_window_buttons_stay_circular() {
    let knob_radius = |corner_scale, simple_corners| {
        let styled = Style::new(Choices {
            corner_scale,
            simple_corners,
            ..Choices::default()
        });
        let edits = drawn_edits(
            super::super::slider(0.5, |_, _| ()).styled_in(&styled),
            200.0,
            super::super::SLIDER,
        );
        rectangles(&edits)
            .into_iter()
            .find(|rect| (rect.rect.width - super::super::SLIDER_KNOB).abs() < 0.5)
            .expect("slider knob")
            .radii[0]
    };
    let base = meridian_style::control_radius(super::super::SLIDER_KNOB);
    let max_squircle = (super::super::SLIDER_KNOB / 2.0) / meridian_style::CONTINUOUS;
    assert_eq!(knob_radius(0.0, false), 0.0);
    assert!((knob_radius(0.5, false) - base * 0.5).abs() < 1e-4);
    assert!((knob_radius(1.0, false) - base).abs() < 1e-4);
    assert!((knob_radius(1.5, false) - max_squircle).abs() < 1e-4);
    assert!((knob_radius(2.0, false) - max_squircle).abs() < 1e-4);
    assert!((knob_radius(2.0, true) - super::super::SLIDER_KNOB / 2.0).abs() < 1e-4);

    let square = Style::new(Choices {
        corner_scale: 0.0,
        ..Choices::default()
    });
    let close = crate::window_buttons::window_buttons(
        &[crate::WindowButton::Close],
        crate::WindowState::default(),
        &(),
    );
    let close_rect = rectangles(&drawn_edits(close.styled_in(&square), 40.0, 28.0))[0];
    assert_eq!(close_rect.radii, [crate::window_buttons::CIRCLE / 2.0; 4]);
}

#[test]
fn switch_and_slider_scale_by_density_and_slider_has_touch_only_hit_slop() {
    use crate::{
        WidgetLayout,
        draw::drawn,
        input::Fingers,
        seat::Input,
        view::{Align, Finger, Insets, Modifiers},
    };
    use std::time::Instant;

    for tier in meridian_style::Density::ALL {
        let expected = tier.metrics();
        crate::density::with_density(tier, || {
            let sw = super::super::switch::<()>(true);
            assert_eq!(
                sw.layout.least,
                [expected.switch_width, expected.switch_height]
            );

            let sl = super::super::slider(0.5, |v, _| v);
            assert_eq!(sl.layout.least[1], expected.slider_height);
        });
    }

    // Slider centered in a 60 px host (y = 14..46 at Default height 32):
    // y = 9 is 5 px above the visual slider, inside 8 px touch slop.
    let host = crate::overlay![
        super::super::slider(0.0, |v, _| v)
            .align(Align::Fill, Align::Center)
            .margin(Insets {
                left: 10.0,
                right: 10.0,
                ..Insets::default()
            })
    ];
    let mut root = drawn(host, 200.0, 60.0);
    let mut fingers = Fingers::default();
    let now = Instant::now();
    let keys = Modifiers::default();

    let mut pointer_told = Vec::new();
    fingers.take(
        &mut root,
        &Input::Down {
            by: Finger::Pointer,
            x: 100.0,
            y: 9.0,
            keys,
        },
        now,
        now,
        &mut pointer_told,
        &mut Vec::new(),
    );
    assert!(
        pointer_told.is_empty(),
        "pointer press outside slider visual bounds must not hit touch-only slop"
    );

    let mut touch_told = Vec::new();
    fingers.take(
        &mut root,
        &Input::Down {
            by: Finger::Touch(0),
            x: 100.0,
            y: 9.0,
            keys,
        },
        now,
        now,
        &mut touch_told,
        &mut Vec::new(),
    );
    assert!(
        !touch_told.is_empty(),
        "touch press inside slider touch slop must engage the slider"
    );
}

#[test]
fn slider_emits_clear_optical_lens_only_while_held_with_app_glass() {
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
    for app_glass in [true, false] {
        let styled = app_style(app_glass, Scheme::Light);
        let mut root = Node::new(super::super::slider(0.4, |v, held| (v, held)).styled_in(&styled));
        let mut typesetter = meridian_text::Typesetter::default();
        let mut ids = Ids::default();
        let mut edits = Vec::new();
        root.allocate(area, &mut typesetter);
        drawn_with(&mut root, &mut typesetter, &mut ids, &mut edits);
        assert!(
            glass_nodes(&edits).is_empty(),
            "slider at rest must emit zero glass nodes (app_glass={app_glass})"
        );

        let mut fingers = Fingers::default();
        let t0 = Instant::now();
        let mut told = Vec::new();
        feed_input(
            &mut fingers,
            &mut root,
            &Input::Down {
                by: Finger::Pointer,
                x: 80.0,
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
                x: 180.0,
                y: 22.0,
            },
            t0 + Duration::from_millis(16),
            &mut told,
        );
        fingers.mark(&mut root);
        edits.clear();
        drawn_with(&mut root, &mut typesetter, &mut ids, &mut edits);

        let live = live_glass_of(&root);
        if app_glass {
            assert_eq!(live.len(), 1, "active slider drag must emit one clear lens");
            assert_eq!(live[0].frost, 0, "slider optical lens must have frost == 0");
            assert!(!live[0].behind_window);
            let mut scales = Vec::new();
            collect_scales(&root, &mut scales);
            assert!(
                scales
                    .iter()
                    .any(|&(sx, sy)| sx > 1.55 && sy > 1.0 && sx > sy + 0.3),
                "held slider lens must widen into an elongated horizontal capsule: {scales:?}"
            );
        } else {
            assert_eq!(
                live.len(),
                0,
                "slider with app_glass off must emit zero glass"
            );
        }

        feed_input(
            &mut fingers,
            &mut root,
            &Input::Up {
                by: Finger::Pointer,
            },
            t0 + Duration::from_millis(32),
            &mut told,
        );
        fingers.mark(&mut root);
        edits.clear();
        drawn_with(&mut root, &mut typesetter, &mut ids, &mut edits);
        assert_eq!(
            live_glass_of(&root).len(),
            0,
            "releasing slider must drop all glass nodes (app_glass={app_glass})"
        );
    }
}

#[test]
fn level_slider_emits_clear_optical_lens_only_while_held_with_app_glass() {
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
    for app_glass in [true, false] {
        let styled = app_style(app_glass, Scheme::Light);
        let mut root = Node::new(
            super::super::level_slider(
                (empty(), "Volume".to_owned()),
                None,
                (0.5, 1.0),
                44.0,
                |v, held| (v, held),
            )
            .styled_in(&styled),
        );
        let mut typesetter = meridian_text::Typesetter::default();
        let mut ids = Ids::default();
        let mut edits = Vec::new();
        root.allocate(area, &mut typesetter);
        drawn_with(&mut root, &mut typesetter, &mut ids, &mut edits);
        assert!(
            glass_nodes(&edits).is_empty(),
            "level_slider at rest must emit zero glass nodes"
        );

        let mut fingers = Fingers::default();
        let t0 = Instant::now();
        let mut told = Vec::new();
        feed_input(
            &mut fingers,
            &mut root,
            &Input::Down {
                by: Finger::Touch(1),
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
                by: Finger::Touch(1),
                x: 165.0,
                y: 22.0,
            },
            t0 + Duration::from_millis(16),
            &mut told,
        );
        fingers.mark(&mut root);
        edits.clear();
        drawn_with(&mut root, &mut typesetter, &mut ids, &mut edits);
        let live = live_glass_of(&root);
        if app_glass {
            assert_eq!(
                live.len(),
                1,
                "active level_slider touch drag must emit one lens"
            );
            assert_eq!(live[0].frost, 0);
        } else {
            assert_eq!(
                live.len(),
                0,
                "level_slider with app_glass off must emit zero glass"
            );
        }

        feed_input(
            &mut fingers,
            &mut root,
            &Input::Up {
                by: Finger::Touch(1),
            },
            t0 + Duration::from_millis(32),
            &mut told,
        );
        fingers.mark(&mut root);
        edits.clear();
        drawn_with(&mut root, &mut typesetter, &mut ids, &mut edits);
        assert_eq!(
            live_glass_of(&root).len(),
            0,
            "releasing level_slider must drop all glass nodes"
        );
    }
}

#[test]
fn touch_scroll_starting_on_slider_leaves_value_unchanged() {
    use std::time::{Duration, Instant};

    use crate::{
        draw::drawn_with,
        input::Fingers,
        seat::Input,
        tree::Shown,
        view::{Finger, Modifiers},
    };

    let (mut root, _, mut typesetter, mut ids) = scrolled_slider_page(0.5);
    let mut edits = Vec::new();
    let mut fingers = Fingers::default();
    let mut now = Instant::now();
    let mut told = Vec::new();

    // Start touch far left of the 0.5 knob so any premature Down shifts the value.
    feed_input(
        &mut fingers,
        &mut root,
        &Input::Down {
            by: Finger::Touch(10),
            x: 80.0,
            y: 124.0,
            keys: Modifiers::default(),
        },
        now,
        &mut told,
    );
    fingers.mark(&mut root);
    edits.clear();
    drawn_with(&mut root, &mut typesetter, &mut ids, &mut edits);
    assert!(
        told.is_empty(),
        "touch down on scrolled slider must defer before scroll disambiguates: {told:?}"
    );
    assert_eq!(live_glass_of(&root).len(), 0);

    for dy in [16.0_f32, 60.0] {
        now += Duration::from_millis(16);
        feed_input(
            &mut fingers,
            &mut root,
            &Input::Moved {
                by: Finger::Touch(10),
                x: 80.0,
                y: 124.0 - dy,
            },
            now,
            &mut told,
        );
        fingers.mark(&mut root);
        edits.clear();
        drawn_with(&mut root, &mut typesetter, &mut ids, &mut edits);
        assert!(
            told.is_empty(),
            "vertical touch scroll starting on slider must emit zero value changes: {told:?}"
        );
        assert_eq!(live_glass_of(&root).len(), 0);
    }

    let offset = match &root.shown {
        Shown::Scroll(scrolled) => scrolled.offset,
        _ => panic!("expected Scroll root"),
    };
    assert!(
        offset > 10.0,
        "expected vertical scroll offset > 10: {offset}"
    );

    now += Duration::from_millis(16);
    feed_input(
        &mut fingers,
        &mut root,
        &Input::Up {
            by: Finger::Touch(10),
        },
        now,
        &mut told,
    );
    assert!(
        told.is_empty(),
        "scroll release must not change slider: {told:?}"
    );

    // Cancelled deferred touch emits nothing.
    now += Duration::from_millis(32);
    feed_input(
        &mut fingers,
        &mut root,
        &Input::Down {
            by: Finger::Touch(11),
            x: 80.0,
            y: 124.0,
            keys: Modifiers::default(),
        },
        now,
        &mut told,
    );
    feed_input(&mut fingers, &mut root, &Input::Cancelled, now, &mut told);
    assert!(
        told.is_empty(),
        "cancelled deferred touch must emit nothing: {told:?}"
    );
}

#[test]
fn scrolled_slider_touch_horizontal_drag_updates_and_activates_lens() {
    use std::time::{Duration, Instant};

    use crate::{
        draw::drawn_with,
        input::Fingers,
        seat::Input,
        view::{Finger, Modifiers},
    };

    let (mut root, _, mut typesetter, mut ids) = scrolled_slider_page(0.5);
    let mut edits = Vec::new();
    let mut fingers = Fingers::default();
    let mut now = Instant::now();
    let mut told = Vec::new();

    feed_input(
        &mut fingers,
        &mut root,
        &Input::Down {
            by: Finger::Touch(12),
            x: 120.0,
            y: 124.0,
            keys: Modifiers::default(),
        },
        now,
        &mut told,
    );
    assert_eq!(told, []);
    now += Duration::from_millis(16);
    feed_input(
        &mut fingers,
        &mut root,
        &Input::Moved {
            by: Finger::Touch(12),
            x: 240.0,
            y: 124.0,
        },
        now,
        &mut told,
    );
    fingers.mark(&mut root);
    edits.clear();
    drawn_with(&mut root, &mut typesetter, &mut ids, &mut edits);
    assert_eq!(told.len(), 2, "expected Down then Moved: {told:?}");
    assert!(told[0].1 && told[1].1 && told[1].0 > told[0].0);
    assert_eq!(live_glass_of(&root).len(), 1);
    now += Duration::from_millis(16);
    feed_input(
        &mut fingers,
        &mut root,
        &Input::Up {
            by: Finger::Touch(12),
        },
        now,
        &mut told,
    );
    assert_eq!(told.len(), 3);
    assert!(!told[2].1);
    fingers.mark(&mut root);
    edits.clear();
    drawn_with(&mut root, &mut typesetter, &mut ids, &mut edits);
    assert_eq!(live_glass_of(&root).len(), 0);
}

#[test]
fn scrolled_slider_supports_clean_touch_tap_and_pointer_click() {
    use std::time::{Duration, Instant};

    use crate::{
        draw::drawn_with,
        input::Fingers,
        seat::Input,
        view::{Finger, Modifiers},
    };

    let (mut root, _, mut typesetter, mut ids) = scrolled_slider_page(0.5);
    let mut edits = Vec::new();
    let mut fingers = Fingers::default();
    let mut now = Instant::now();
    let mut told = Vec::new();

    feed_input(
        &mut fingers,
        &mut root,
        &Input::Down {
            by: Finger::Touch(13),
            x: 250.0,
            y: 124.0,
            keys: Modifiers::default(),
        },
        now,
        &mut told,
    );
    assert_eq!(told, []);
    now += Duration::from_millis(16);
    feed_input(
        &mut fingers,
        &mut root,
        &Input::Up {
            by: Finger::Touch(13),
        },
        now,
        &mut told,
    );
    assert_eq!(told.len(), 2, "tap must emit Down then Up: {told:?}");
    assert!(told[0].1 && !told[1].1);
    assert!(
        told[1].0 > 0.65,
        "tap near right side must jump slider value: {:?}",
        told[1]
    );

    told.clear();
    now += Duration::from_millis(32);
    feed_input(
        &mut fingers,
        &mut root,
        &Input::Down {
            by: Finger::Pointer,
            x: 250.0,
            y: 124.0,
            keys: Modifiers::default(),
        },
        now,
        &mut told,
    );
    fingers.mark(&mut root);
    edits.clear();
    drawn_with(&mut root, &mut typesetter, &mut ids, &mut edits);
    assert_eq!(told.len(), 1, "pointer click must emit on Down: {told:?}");
    assert!(told[0].1 && told[0].0 > 0.65);
    assert_eq!(live_glass_of(&root).len(), 1);
    feed_input(
        &mut fingers,
        &mut root,
        &Input::Up {
            by: Finger::Pointer,
        },
        now,
        &mut told,
    );
}

#[test]
fn canceled_slider_touch_restores_initial_value() {
    use std::time::Instant;

    use crate::{
        draw::{Ids, drawn_with},
        input::Fingers,
        seat::Input,
        tree::{Node, Place},
        view::{Finger, Modifiers},
    };

    let styled = app_style(true, Scheme::Light);
    let area = Place {
        x: 0.0,
        y: 0.0,
        width: 320.0,
        height: 40.0,
    };
    let mut root = Node::new(
        super::super::slider(0.5, |value, held| (value, held))
            .min_size(320.0, 40.0)
            .styled_in(&styled),
    );
    let mut typesetter = meridian_text::Typesetter::default();
    let mut ids = Ids::default();
    let mut edits = Vec::new();
    root.allocate(area, &mut typesetter);
    drawn_with(&mut root, &mut typesetter, &mut ids, &mut edits);

    let mut fingers = Fingers::default();
    let now = Instant::now();
    let mut told = Vec::new();
    feed_input(
        &mut fingers,
        &mut root,
        &Input::Down {
            by: Finger::Touch(14),
            x: 260.0,
            y: 20.0,
            keys: Modifiers::default(),
        },
        now,
        &mut told,
    );
    assert_eq!(told.len(), 1);
    assert!(told[0].0 > 0.7 && told[0].1);

    feed_input(&mut fingers, &mut root, &Input::Cancelled, now, &mut told);
    assert_eq!(told.len(), 2);
    assert!(!told[1].1, "cancel must clear held");
    assert!(
        (told[1].0 - 0.5).abs() < 1e-4,
        "cancel must restore initial value 0.5: {:?}",
        told[1]
    );
}

#[test]
fn overdrive_slider_and_level_bar_preserve_normal_fill_identity_across_unity() {
    use crate::{
        draw::{Ids, drawn_with},
        tree::{Node, Place},
        view::Key,
    };

    fn keyed_id<M>(node: &Node<M>, key: Key) -> Option<meridian_canvas::NodeId> {
        if node.key == Some(key) {
            return node.sent.group.as_ref().map(|(id, _)| *id);
        }
        node.children.iter().find_map(|child| keyed_id(child, key))
    }

    let styled = app_style(false, Scheme::Dark);
    let area = Place {
        x: 0.0,
        y: 0.0,
        width: 240.0,
        height: 40.0,
    };
    let mut typesetter = meridian_text::Typesetter::default();
    let mut ids = Ids::default();
    let mut gone = Vec::new();
    let mut edits = Vec::new();

    let mut bar = Node::new(View::from(super::super::level_bar::<()>(0.8, 1.5)).styled_in(&styled));
    bar.allocate(area, &mut typesetter);
    drawn_with(&mut bar, &mut typesetter, &mut ids, &mut edits);
    let normal_before = keyed_id(&bar, Key::of("normal")).expect("level_bar normal fill");
    bar.update(
        View::from(super::super::level_bar::<()>(1.2, 1.5)).styled_in(&styled),
        &mut gone,
    );
    bar.allocate(area, &mut typesetter);
    edits.clear();
    drawn_with(&mut bar, &mut typesetter, &mut ids, &mut edits);
    assert_eq!(
        keyed_id(&bar, Key::of("normal")),
        Some(normal_before),
        "level_bar normal fill must keep its NodeId when overdrive mounts"
    );
    assert!(keyed_id(&bar, Key::of("overdrive")).is_some());

    let mut slider =
        Node::new(super::super::volume_slider(0.8, 1.5, 0.3, |_, _| ()).styled_in(&styled));
    slider.allocate(area, &mut typesetter);
    edits.clear();
    drawn_with(&mut slider, &mut typesetter, &mut ids, &mut edits);
    let accent_before = keyed_id(&slider, Key::of(("accent", "fill"))).expect("slider accent fill");
    slider.update(
        super::super::volume_slider(1.2, 1.5, 0.3, |_, _| ()).styled_in(&styled),
        &mut gone,
    );
    slider.allocate(area, &mut typesetter);
    edits.clear();
    drawn_with(&mut slider, &mut typesetter, &mut ids, &mut edits);
    assert_eq!(
        keyed_id(&slider, Key::of(("accent", "fill"))),
        Some(accent_before),
        "volume_slider accent fill must keep its NodeId when overdrive mounts"
    );
    assert!(keyed_id(&slider, Key::of(("overdrive", "fill"))).is_some());
}

#[test]
fn slider_knob_ring_and_shadow_are_pure_neutral_in_light_and_dark() {
    for scheme in [Scheme::Light, Scheme::Dark] {
        let style = Style::new(Choices {
            scheme,
            shadows: true,
            ..Choices::default()
        });
        let view = super::super::slider(0.5, |_, _| ()).styled_in(&style);
        let root = crate::draw::drawn_in_style(view, &style, 280.0, 40.0);
        let mut knobs = Vec::new();
        collect_styled_knobs(&root, &mut knobs);
        assert!(!knobs.is_empty(), "{scheme:?}: expected slider knob node");
        for (border, shadow) in knobs {
            assert_eq!(
                &border[..3],
                &[0.0, 0.0, 0.0],
                "{scheme:?}: slider knob border must be pure neutral: {border:?}"
            );
            assert_eq!(
                &shadow[..3],
                &[0.0, 0.0, 0.0],
                "{scheme:?}: slider knob shadow must be pure neutral: {shadow:?}"
            );
        }
    }
}

fn collect_styled_knobs<M>(node: &crate::tree::Node<M>, found: &mut Vec<([f32; 4], [f32; 4])>) {
    if let (Some((_, crate::view::Paint::Color(border))), Some(shadow)) =
        (node.look.border, node.look.box_shadow)
    {
        found.push((border, shadow.color));
    }
    for child in &node.children {
        collect_styled_knobs(child, found);
    }
}

#[test]
fn slider_knob_fill_follows_glass_dark_ink_polarity() {
    let light_on_dark = Style::new(Choices {
        scheme: Scheme::Light,
        glass: true,
        ..Choices::default()
    })
    .for_glass_polarity(false);
    let dark_on_light = Style::new(Choices {
        scheme: Scheme::Dark,
        glass: true,
        ..Choices::default()
    })
    .for_glass_polarity(true);

    for style in [&light_on_dark, &dark_on_light] {
        let edits = drawn_edits(
            super::super::slider(0.5, |_, _| ()).styled_in(style),
            200.0,
            super::super::SLIDER,
        );
        let knob = rectangles(&edits)
            .into_iter()
            .find(|rect| (rect.rect.width - super::super::SLIDER_KNOB).abs() < 0.5)
            .expect("slider knob");
        assert_eq!(knob.color, style.glass_knob());
        assert_ne!(knob.color, style.knob());
    }
}

#[test]
fn opaque_page_slider_knob_ignores_surface_glass_dark_ink() {
    let light_app_flipped = app_style(true, Scheme::Light).for_glass_polarity(false);
    let dark_app_flipped = app_style(true, Scheme::Dark).for_glass_polarity(true);

    for (name, styled, expected_ring, expected_shadow) in [
        ("light-app", &light_app_flipped, 0.2_f32, 0.14_f32),
        ("dark-app", &dark_app_flipped, 0.35_f32, 0.3_f32),
    ] {
        let edits = drawn_edits(
            super::super::slider(0.5, |_, _| ()).styled_in(styled),
            200.0,
            super::super::SLIDER,
        );
        let knob = rectangles(&edits)
            .into_iter()
            .find(|rect| (rect.rect.width - super::super::SLIDER_KNOB).abs() < 0.5)
            .expect("slider knob");
        assert_eq!(
            knob.color,
            styled.knob(),
            "{name}: opaque-page slider knob must follow style.knob(), not glass_knob()"
        );
        let border = knob.border.expect("slider knob ring");
        assert!(
            (border.color[3] - expected_ring).abs() < 1e-4,
            "{name}: slider knob ring alpha {} must match scheme ({expected_ring})",
            border.color[3]
        );

        let with_shadows = Style::new(Choices {
            scheme: styled.scheme,
            app: true,
            glass: true,
            glass_apps: true,
            shadows: true,
            ..Choices::default()
        })
        .for_glass_polarity(styled.glass_dark_ink());
        let root = crate::draw::drawn_in_style(
            super::super::slider(0.5, |_, _| ()).styled_in(&with_shadows),
            &with_shadows,
            200.0,
            super::super::SLIDER,
        );
        let mut knobs = Vec::new();
        collect_styled_knobs(&root, &mut knobs);
        assert_eq!(knobs.len(), 1);
        assert!(
            (knobs[0].1[3] - expected_shadow).abs() < 1e-4,
            "{name}: slider knob shadow alpha {} must match scheme ({expected_shadow})",
            knobs[0].1[3]
        );
    }
}

#[test]
fn non_finite_slider_progress_and_width_fraction_sanitize_to_zero() {
    fn assert_all_shares_finite<M>(node: &crate::tree::Node<M>) {
        if let Some(share) = node.layout.share {
            assert!(
                share.is_finite() && (0.0..=1.0).contains(&share),
                "layout share must be finite in 0..=1, got {share}"
            );
        }
        assert!(node.place.width.is_finite() && node.place.height.is_finite());
        for child in &node.children {
            assert_all_shares_finite(child);
        }
    }

    let style = app_style(false, Scheme::Dark);
    let view: View<()> = View::from(crate::column![
        super::super::slider(f32::NAN, |_, _| ()),
        super::super::volume_slider(f32::INFINITY, f32::INFINITY, f32::NAN, |_, _| ()),
        super::super::level_slider(
            (crate::empty(), "Vol".to_owned()),
            None,
            (f32::NAN, 0.0),
            36.0,
            |_, _| (),
        ),
        super::super::level(
            (crate::empty(), "Lvl".to_owned()),
            (f32::INFINITY, f32::INFINITY),
            36.0,
            |_, _| (),
        ),
        super::super::progress(crate::paint::ACCENT, f32::NAN),
        crate::empty().width_fraction(f32::NAN),
    ])
    .styled_in(&style);
    let root = crate::draw::drawn_in_style(view, &style, 280.0, 240.0);
    assert_all_shares_finite(&root);
}
