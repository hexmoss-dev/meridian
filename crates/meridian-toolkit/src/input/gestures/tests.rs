use std::time::Instant;

use crate::{
    Finger, Modifiers, Widget, WidgetInput, WidgetLayout,
    draw::drawn,
    input::{Fingers, Frame, WindowAsk, keyed_center},
    seat::Input,
    view::Key,
};

#[test]
fn dragging_pressable_control_inside_window_handle_does_not_move_window() {
    let bar = crate::row![
        crate::button("Clear").on_press(()).key("btn"),
        crate::empty().min_size(80.0, 40.0).key("bg"),
    ]
    .spacing(8.0)
    .window_handle();
    let mut root = drawn(bar, 300.0, 50.0);
    let btn_pt = keyed_center(&root, Frame::SURFACE, Key::of("btn")).expect("button center");
    let bg_pt = keyed_center(&root, Frame::SURFACE, Key::of("bg")).expect("bg center");

    let mut fingers = Fingers::default();
    let now = Instant::now();
    let mut told = Vec::new();
    let mut lifts = Vec::new();

    let _ = fingers.take(
        &mut root,
        &Input::Down {
            by: Finger::Pointer,
            x: btn_pt.0,
            y: btn_pt.1,
            keys: Modifiers::default(),
        },
        now,
        now,
        &mut told,
        &mut lifts,
    );
    let _ = fingers.take(
        &mut root,
        &Input::Moved {
            by: Finger::Pointer,
            x: btn_pt.0 + 12.0,
            y: btn_pt.1,
        },
        now,
        now,
        &mut told,
        &mut lifts,
    );
    assert_eq!(
        fingers.asks,
        [],
        "dragging past NEAR on a pressable control inside window_handle must not start WindowAsk::Move"
    );
    let _ = fingers.take(
        &mut root,
        &Input::Up {
            by: Finger::Pointer,
        },
        now,
        now,
        &mut told,
        &mut lifts,
    );

    let _ = fingers.take(
        &mut root,
        &Input::Down {
            by: Finger::Pointer,
            x: bg_pt.0,
            y: bg_pt.1,
            keys: Modifiers::default(),
        },
        now,
        now,
        &mut told,
        &mut lifts,
    );
    let _ = fingers.take(
        &mut root,
        &Input::Moved {
            by: Finger::Pointer,
            x: bg_pt.0 + 12.0,
            y: bg_pt.1,
        },
        now,
        now,
        &mut told,
        &mut lifts,
    );
    assert_eq!(
        fingers.asks,
        vec![WindowAsk::Move],
        "dragging empty space inside window_handle must still start WindowAsk::Move"
    );
}

#[test]
fn touch_on_control_inside_zero_overflow_vertical_scroll_dispatches_vertical_drag() {
    use crate::{Axis, Phase, empty, scroll};

    let make_scroll = |content_height: f32| {
        scroll(
            Axis::Down,
            crate::column![
                empty()
                    .min_size(120.0, 100.0)
                    .on_touch(|touch| Some((touch.phase, touch.y.round() as i32))),
                empty().min_size(120.0, (content_height - 100.0).max(0.0)),
            ],
        )
    };

    // Zero-overflow vertical scroll (120 <= 200, most == 0.0): vertical touch drag must not defer or scroll.
    let mut flat = drawn(make_scroll(120.0), 200.0, 200.0);
    let mut fingers = Fingers::default();
    let now = Instant::now();
    let mut told = Vec::new();
    let mut lifts = Vec::new();
    let _ = fingers.take(
        &mut flat,
        &Input::Down {
            by: Finger::Touch(1),
            x: 60.0,
            y: 40.0,
            keys: Modifiers::default(),
        },
        now,
        now,
        &mut told,
        &mut lifts,
    );
    let _ = fingers.take(
        &mut flat,
        &Input::Moved {
            by: Finger::Touch(1),
            x: 60.0,
            y: 70.0,
        },
        now,
        now,
        &mut told,
        &mut lifts,
    );
    let _ = fingers.take(
        &mut flat,
        &Input::Up {
            by: Finger::Touch(1),
        },
        now,
        now,
        &mut told,
        &mut lifts,
    );
    assert_eq!(
        told,
        vec![(Phase::Down, 40), (Phase::Moved, 70), (Phase::Up, 70)],
        "vertical touch drag inside zero-overflow Scroll must deliver Down, Moved, and Up"
    );

    // Overflowing vertical scroll (600 > 200, most > 0.0): vertical touch drag still defers and scrolls.
    let mut tall = drawn(make_scroll(600.0), 200.0, 200.0);
    let mut tall_fingers = Fingers::default();
    let mut tall_told = Vec::new();
    let _ = tall_fingers.take(
        &mut tall,
        &Input::Down {
            by: Finger::Touch(2),
            x: 60.0,
            y: 40.0,
            keys: Modifiers::default(),
        },
        now,
        now,
        &mut tall_told,
        &mut lifts,
    );
    let _ = tall_fingers.take(
        &mut tall,
        &Input::Moved {
            by: Finger::Touch(2),
            x: 60.0,
            y: 70.0,
        },
        now,
        now,
        &mut tall_told,
        &mut lifts,
    );
    assert_eq!(
        tall_told,
        [],
        "overflowing vertical scroll must still defer touch down and take vertical drag"
    );
}
