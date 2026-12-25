use std::time::Instant;

use crate::{
    cursor::{CursorIcon, CursorImage},
    geometry::Point,
    grabs::{Edges, FingerGrab, MoveGrab},
    pointer::BTN_LEFT,
    seat::events::{ButtonState, InputTime},
    serial::Serial,
    settings::{Animations, TileGaps, WindowButton},
    shell::tests::{TestClient, WindowSpec, headless_state},
    state::State,
    tiling::{Fit, Snap, Snapping, Tile},
    titlebar::Titlebar,
    window::WindowId,
};

fn arm_snap_layouts(state: &mut State, id: WindowId) {
    let frame = state.shell.window(id).expect("window").frame();
    let button = Titlebar::button_area(
        &state.shell.desktop.look,
        frame.size.w,
        true,
        WindowButton::Maximize,
    )
    .expect("maximize button");
    let hover = Point::from((
        f64::from(frame.loc.x) + button.loc.x + button.size.w / 2.0,
        f64::from(frame.loc.y) + button.loc.y + button.size.h / 2.0,
    ));
    state.snap_layouts_hover(hover);
}

#[test]
fn vt_pause_cancels_active_move_and_resize_grabs_and_clears_pressed() {
    let (mut event_loop, mut state) = headless_state((800, 600), None);
    state.shell.desktop.behaviour.snap_layouts = true;
    state.shell.desktop.look.buttons.right = vec![WindowButton::Close, WindowButton::Maximize];
    let output = state.shell.outputs[0].clone();

    let (client, id) = TestClient::spawn_window(
        &mut event_loop,
        &mut state,
        WindowSpec {
            app_id: "vt.pause",
            size: (300, 200),
            min_size: None,
            max_size: None,
        },
    );
    state.shell.window_mut(id).expect("window").decorated = true;
    state.move_to(id, (100, 100).into());
    let frame = state.shell.window(id).expect("window").frame();

    arm_snap_layouts(&mut state, id);
    assert!(state.shell.snap_layouts.is_some());

    let time = InputTime::now();
    state.pointer_button_motion(BTN_LEFT, ButtonState::Pressed, Serial::next(), time);
    state.start_resize(
        id,
        Edges {
            right: true,
            ..Edges::default()
        },
        Serial::next(),
        (400.0, 200.0).into(),
    );
    state.pressed_button = Some((id, WindowButton::Close));
    state.shell.snapping = Some(Snapping::new(
        id,
        output.clone(),
        Snap::Tile(Tile::LEFT),
        TileGaps::default(),
        frame,
        Instant::now(),
        Animations::default(),
    ));
    state.hold_window_by_finger(
        0,
        FingerGrab::Move(MoveGrab {
            start: (200.0, 150.0).into(),
            window: id,
            origin: frame.loc,
            unfill: false,
            by_touch: true,
        }),
    );

    state.pause_session_input();

    assert!(state.seat.pointer.grab().is_none());
    assert_eq!(state.seat.pointer.pressed(), &[] as &[u32]);
    assert!(!state.seat.touch.holds_window());
    assert!(state.pressed_button.is_none());
    assert!(state.shell.snapping.is_none());
    assert!(state.shell.snap_layouts.is_none());
    assert_eq!(
        state.shell.cursor.shown(),
        CursorImage::Named(CursorIcon::Default)
    );

    // A move grab near an edge must not commit a snap when paused.
    state.start_move(id, Serial::next(), (200.0, 120.0).into(), false);
    state.shell.snapping = Some(Snapping::new(
        id,
        output,
        Snap::Tile(Tile::LEFT),
        TileGaps::default(),
        frame,
        Instant::now(),
        Animations::default(),
    ));
    state.pause_session_input();
    assert!(state.seat.pointer.grab().is_none());
    assert!(state.shell.snapping.is_none());
    assert_eq!(state.shell.window(id).expect("window").fit, Fit::Floating);

    client.finish(&mut event_loop, &mut state);
}
