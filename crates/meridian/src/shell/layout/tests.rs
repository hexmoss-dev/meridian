use std::{
    thread,
    time::{Duration, Instant},
};

use crate::{
    geometry::{Point, Size},
    outputs::{
        Change, Mode, Setting,
        tests::{MappedHarness, TestWindowSpec, headless_state_with},
    },
    settings::{Action, Modifiers, Side, TileGaps},
    tiling::Fit,
    titlebar,
};

#[test]
fn lay_and_last_size_clamp_degenerate_usable_area_above_zero() {
    let (mut event_loop, mut state) = headless_state_with(1, (400, 300), false);
    state.shell.desktop.behaviour.tile_gaps = TileGaps::default();
    let output = state.shell.outputs[0].clone();
    let (client, ids) = MappedHarness::spawn(
        &mut state,
        &mut event_loop,
        vec![TestWindowSpec {
            app_id: "org.example.Tiny",
            size: (200, 160),
            decorated: true,
            ..TestWindowSpec::default()
        }],
    );
    let id = ids[0];
    state.remember_window_size(id);

    state
        .configure_outputs(
            vec![(
                output.clone(),
                Setting::Enabled(Change {
                    mode: Some(Mode {
                        size: Size::from((64, titlebar::HEIGHT)),
                        refresh: 60_000,
                    }),
                    ..Change::default()
                }),
            )],
            false,
        )
        .expect("shrink output to titlebar height");

    let saved = state.last_size(id).expect("saved size");
    assert!(
        saved.w >= 1 && saved.h >= 1,
        "last_size must clamp above zero: {saved:?}"
    );

    state.set_maximized(id, true);
    let asked = state
        .shell
        .window(id)
        .expect("window")
        .asked_size()
        .expect("asked size");
    assert!(
        asked.w >= 1 && asked.h >= 1,
        "lay() must clamp configured content size above zero: {asked:?}"
    );

    state
        .configure_outputs(
            vec![(
                output,
                Setting::Enabled(Change {
                    mode: Some(Mode {
                        size: Size::from((64, titlebar::HEIGHT - 16)),
                        refresh: 60_000,
                    }),
                    ..Change::default()
                }),
            )],
            false,
        )
        .expect("shrink output below titlebar height");

    let saved_below = state.last_size(id).expect("saved size below titlebar");
    assert!(
        saved_below.w >= 1 && saved_below.h >= 1,
        "last_size below titlebar height must clamp above zero: {saved_below:?}"
    );
    let asked_below = state
        .shell
        .window(id)
        .expect("window")
        .asked_size()
        .expect("asked size below titlebar");
    assert!(
        asked_below.w >= 1 && asked_below.h >= 1,
        "lay() below titlebar height must clamp above zero: {asked_below:?}"
    );

    let (configures, bounds) = client.sync(&mut state, &mut event_loop);
    for &(w, h) in &configures[0] {
        assert!(w >= 0 && h >= 0, "negative wire configure size: ({w}, {h})");
    }
    assert!(
        configures[0].last().is_some_and(|&(w, h)| w >= 1 && h >= 1),
        "latest maximized wire configure must be positive: {:?}",
        configures[0]
    );
    for &(w, h) in &bounds[0] {
        assert!(w >= 0 && h >= 0, "negative wire bounds: ({w}, {h})");
    }
}

#[test]
fn rapid_toggle_cancels_pending_reshape_and_midflight_preserves_velocity() {
    let (mut event_loop, mut state) = headless_state_with(1, (800, 600), true);
    let (_client, ids) = MappedHarness::spawn(
        &mut state,
        &mut event_loop,
        vec![TestWindowSpec {
            app_id: "org.example.Reshape",
            size: (240, 180),
            ..TestWindowSpec::default()
        }],
    );
    let id = ids[0];
    state.move_to(id, Point::from((120, 100)));
    if let Some(window) = state.shell.window_mut(id) {
        window.motion = None;
    }

    state.set_maximized(id, true);
    assert!(
        state
            .shell
            .window(id)
            .is_some_and(|window| window.pending_reshape.is_some()),
        "maximize should queue a pending reshape"
    );
    state.set_maximized(id, false);
    let window = state.shell.window(id).expect("window");
    assert!(
        window.pending_reshape.is_none(),
        "rapid A -> B -> A round-trip must cancel pending_reshape"
    );
    assert!(
        window.reshape_from.is_none(),
        "rapid A -> B -> A round-trip must clear reshape_from"
    );
    assert!(
        window.reshaped.is_none(),
        "rapid A -> B -> A round-trip must clear reshaped snapshot"
    );

    state.set_maximized(id, true);
    state.shell.play_held_reshape(id);
    thread::sleep(Duration::from_millis(50));
    let mid_rate = {
        let window = state.shell.window(id).expect("window");
        window
            .motion
            .expect("mid-flight reshape motion")
            .rate(Instant::now(), window.target_pose())
    };
    assert!(
        mid_rate[2] > 50.0,
        "expected positive growth velocity mid-flight, got {mid_rate:?}"
    );

    state.set_maximized(id, false);
    state.shell.play_held_reshape(id);
    let window = state.shell.window(id).expect("window");
    let reversed = window.motion.expect("reversed reshape motion");
    let start = Instant::now();
    let target = window.target_pose();
    let initial_width = reversed.pose(start, target).frame.size.w;
    let soon_width = reversed
        .pose(start + Duration::from_millis(10), target)
        .frame
        .size
        .w;
    assert!(
        soon_width > initial_width,
        "mid-flight reshape reversal must carry outward velocity ({initial_width} -> {soon_width})"
    );
}

#[test]
fn tile_shortcut_uses_filling_output_before_client_commits() {
    let (mut event_loop, mut state) = headless_state_with(2, (800, 600), false);
    let second = state.shell.outputs[1].clone();
    let (_client, ids) = MappedHarness::spawn(
        &mut state,
        &mut event_loop,
        vec![TestWindowSpec {
            app_id: "org.example.MultiOutput",
            size: (300, 200),
            ..TestWindowSpec::default()
        }],
    );
    let id = ids[0];
    state.focus(Some(id));
    let window = state.shell.window_mut(id).expect("window");
    window.location = Point::from((100, 100));
    window.fit = Fit::Maximized {
        output: second.clone(),
        from: None,
    };

    state.run_action(Action::Tile(Side::Left), Modifiers::default());
    let window = state.shell.window(id).expect("window");
    assert!(
        matches!(&window.fit, Fit::Tiled { output, .. } if output == &second),
        "Super+Left must tile onto window.filling() output, got {:?}",
        window.fit
    );
}

#[test]
fn sync_window_bounds_sends_wire_bounds_on_rotation_and_workspace_output_move() {
    use crate::geometry::Transform;

    let (mut event_loop, mut state) = headless_state_with(2, (800, 600), false);
    let second = state.shell.outputs[1].clone();
    state
        .configure_outputs(
            vec![(
                second.clone(),
                Setting::Enabled(Change {
                    mode: Some(Mode {
                        size: Size::from((640, 480)),
                        refresh: 60_000,
                    }),
                    ..Change::default()
                }),
            )],
            false,
        )
        .expect("resize second output");

    let (client, ids) = MappedHarness::spawn(
        &mut state,
        &mut event_loop,
        vec![TestWindowSpec {
            app_id: "org.example.BoundsWire",
            size: (300, 200),
            decorated: false,
            ..TestWindowSpec::default()
        }],
    );
    let id = ids[0];
    let second_ws = state
        .shell
        .workspaces
        .row(&second.name())
        .expect("second row")
        .active();
    state.send_to_workspace(id, second_ws);
    let (_, bounds) = client.sync(&mut state, &mut event_loop);
    assert_eq!(
        bounds[0].last().copied(),
        Some((640, 480)),
        "move_between_outputs must update wire configure_bounds: {:?}",
        bounds[0]
    );

    state
        .configure_outputs(
            vec![(
                second,
                Setting::Enabled(Change {
                    transform: Some(Transform::_90),
                    ..Change::default()
                }),
            )],
            false,
        )
        .expect("rotate second output");
    let (_, bounds) = client.sync(&mut state, &mut event_loop);
    assert_eq!(
        bounds[0].last().copied(),
        Some((480, 640)),
        "rotating output must update wire configure_bounds: {:?}",
        bounds[0]
    );
}

#[test]
fn minimize_and_move_cancel_active_move_grab_and_snap_layouts() {
    use crate::{
        grabs::MoveGrab, seat::pointer::PointerGrab, serial::Serial, settings::WindowButton,
        titlebar::Titlebar,
    };

    let (mut event_loop, mut state) = headless_state_with(1, (800, 600), false);
    state.shell.desktop.look.buttons.right = vec![WindowButton::Close, WindowButton::Maximize];
    let (_client, ids) = MappedHarness::spawn(
        &mut state,
        &mut event_loop,
        vec![TestWindowSpec {
            app_id: "org.example.Grabbed",
            size: (300, 200),
            decorated: true,
            ..TestWindowSpec::default()
        }],
    );
    let id = ids[0];
    state.move_to(id, Point::from((120, 100)));

    let open_snap = |state: &mut crate::state::State| {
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
        assert!(state.shell.snap_layouts.is_some());
    };

    open_snap(&mut state);
    state.move_to(id, Point::from((160, 120)));
    assert!(
        state.shell.snap_layouts.is_none(),
        "moving window must dismiss snap_layouts targeting it"
    );

    open_snap(&mut state);
    let origin = state.shell.window(id).expect("window").location;
    state.set_pointer_grab(
        PointerGrab::Move(MoveGrab {
            start: Point::from((200.0, 130.0)),
            window: id,
            origin,
            unfill: false,
            by_touch: false,
        }),
        Serial::next(),
        false,
    );
    assert!(state.seat.pointer.grab().is_some());

    state.set_minimized(id, true);
    assert!(
        state.seat.pointer.grab().is_none(),
        "minimizing a grabbed window must cancel its active move grab"
    );
    assert!(
        state.shell.snap_layouts.is_none(),
        "minimizing a window must dismiss snap_layouts targeting it"
    );
}
