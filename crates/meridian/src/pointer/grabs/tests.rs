use std::{rc::Rc, time::Duration};

use calloop::EventLoop;

use wayland_protocols::xdg::shell::server::xdg_toplevel::ResizeEdge;

use super::*;
use crate::{
    cursor::{CursorIcon, CursorImage},
    geometry::Size,
    grabs::FingerGrab,
    layers::usable_area,
    seat::events::InputTime,
    settings::{TileGaps, WindowBorder, WindowButton},
    shell::tests::{TestClient, WindowSpec, headless_state, headless_state_stacked},
    xwayland::{Shared as X11Shared, X11Window, wm::Geometry as X11Geometry},
};

fn hover_maximize(state: &mut State, id: WindowId) {
    let frame = state.shell.window(id).expect("window").frame();
    let button = Titlebar::button_area(
        &state.shell.desktop.look,
        frame.size.w,
        true,
        WindowButton::Maximize,
    )
    .expect("maximize button");
    let point = Point::from((
        f64::from(frame.loc.x) + button.loc.x + button.size.w / 2.0,
        f64::from(frame.loc.y) + button.loc.y + button.size.h / 2.0,
    ));
    state.snap_layouts_hover(point);
}

fn spawn_tiled(
    event_loop: &mut EventLoop<'static, State>,
    state: &mut State,
    output: &Output,
    app_id: &'static str,
    tile: Tile,
    decorated: bool,
) -> (TestClient, WindowId) {
    let (client, id) = TestClient::spawn_window(
        event_loop,
        state,
        WindowSpec {
            app_id,
            size: (300, 200),
            min_size: None,
            max_size: None,
        },
    );
    state.shell.window_mut(id).expect("window").decorated = decorated;
    state.tile(id, output, tile);
    let asked = state
        .shell
        .window(id)
        .expect("window")
        .asked_size()
        .expect("asked");
    client.ack_and_commit(event_loop, state, (asked.w, asked.h));
    (client, id)
}

fn add_test_x11_window(
    event_loop: &mut EventLoop<'static, State>,
    state: &mut State,
    size: (i32, i32),
) -> (TestClient, WindowId) {
    let (raw_client, surface) = TestClient::spawn_raw_surface(event_loop, state, size);
    let shared = Rc::new(X11Shared::new());
    let x11 = X11Window::new(
        1,
        &shared,
        false,
        X11Geometry {
            x: 100,
            y: 100,
            width: size.0.cast_unsigned(),
            height: size.1.cast_unsigned(),
        },
        Box::default(),
    );
    let id = state.shell.next_window_id();
    let workspace = state.ordinary_workspace();
    let mut window = Window::new_x11(id, x11, surface, workspace);
    window.mapped = true;
    window.placed = true;
    window.location = (100, 100).into();
    window.surfaces_committed();
    state.shell.windows.push(window);
    (raw_client, id)
}

#[test]
fn unmap_cancels_active_pointer_resize_grab_and_snap_layouts() {
    let (mut event_loop, mut state) = headless_state((800, 600), None);
    state.shell.desktop.behaviour.snap_layouts = true;
    state.shell.desktop.behaviour.tile_gaps = TileGaps { inner: 8, outer: 8 };
    state.shell.desktop.look.buttons.right = vec![WindowButton::Close, WindowButton::Maximize];
    let output = state.shell.outputs[0].clone();

    let (client_a, a) = spawn_tiled(
        &mut event_loop,
        &mut state,
        &output,
        "grab.a",
        Tile::LEFT,
        true,
    );
    let (client_b, b) = spawn_tiled(
        &mut event_loop,
        &mut state,
        &output,
        "grab.b",
        Tile::RIGHT,
        true,
    );

    hover_maximize(&mut state, a);
    assert!(state.shell.snap_layouts.is_some());
    state.start_resize(
        a,
        Edges {
            right: true,
            ..Edges::default()
        },
        Serial::next(),
        (400.0, 300.0).into(),
    );
    assert!(matches!(
        state.seat.pointer.grab(),
        Some(PointerGrab::Resize(grab)) if grab.window == a && !grab.neighbours.is_empty()
    ));

    client_a.unmap(&mut event_loop, &mut state);
    assert!(state.seat.pointer.grab().is_none());
    assert!(state.shell.snap_layouts.is_none());
    assert_eq!(
        state.shell.cursor.shown(),
        CursorImage::Named(CursorIcon::Default)
    );
    assert!(!state.shell.window(b).expect("b").resizing());

    let b_before_motion = state.shell.window(b).expect("b").asked_size();
    state.pointer_motion(None, (480.0, 300.0).into(), InputTime::now());
    assert_eq!(
        state.shell.window(b).expect("b").asked_size(),
        b_before_motion
    );

    client_a.finish(&mut event_loop, &mut state);
    client_b.finish(&mut event_loop, &mut state);
}

#[test]
fn close_cancels_touch_resize_grab_and_prunes_closed_neighbours() {
    let (mut event_loop, mut state) = headless_state((800, 600), None);
    state.shell.desktop.behaviour.snap_layouts = true;
    state.shell.desktop.behaviour.tile_gaps = TileGaps { inner: 8, outer: 8 };
    state.shell.desktop.look.buttons.right = vec![WindowButton::Close, WindowButton::Maximize];
    let output = state.shell.outputs[0].clone();

    let (client_b, b) = spawn_tiled(
        &mut event_loop,
        &mut state,
        &output,
        "grab.b",
        Tile::RIGHT,
        true,
    );
    let (client_c, c) = spawn_tiled(
        &mut event_loop,
        &mut state,
        &output,
        "grab.c",
        Tile::LEFT,
        true,
    );

    hover_maximize(&mut state, c);
    assert!(state.shell.snap_layouts.is_some());
    let finger_grab = state
        .resize_grab(
            c,
            Edges {
                right: true,
                ..Edges::default()
            },
            (400.0, 300.0).into(),
        )
        .expect("coupled resize grab");
    assert_eq!(finger_grab.neighbours.len(), 1);
    state.shell.cursor.hold(Some(finger_grab.edges.cursor()));
    state.hold_window_by_finger(0, FingerGrab::Resize(finger_grab));

    client_c.finish(&mut event_loop, &mut state);
    assert!(!state.seat.touch.holds_window());
    assert!(state.shell.snap_layouts.is_none());
    assert_eq!(
        state.shell.cursor.shown(),
        CursorImage::Named(CursorIcon::Default)
    );
    assert!(!state.shell.window(b).expect("b").resizing());

    // Closing a coupled neighbour removes only that neighbour from the active resize grab.
    let (client_d, d) = spawn_tiled(
        &mut event_loop,
        &mut state,
        &output,
        "grab.d",
        Tile::LEFT,
        false,
    );
    state.start_resize(
        d,
        Edges {
            right: true,
            ..Edges::default()
        },
        Serial::next(),
        (400.0, 300.0).into(),
    );
    assert!(matches!(
        state.seat.pointer.grab(),
        Some(PointerGrab::Resize(grab)) if grab.neighbours.iter().any(|&(other, ..)| other == b)
    ));
    client_b.finish(&mut event_loop, &mut state);
    assert!(matches!(
        state.seat.pointer.grab(),
        Some(PointerGrab::Resize(grab)) if grab.window == d && grab.neighbours.is_empty()
    ));
    state.unset_pointer_grab(InputTime::now());
    client_d.finish(&mut event_loop, &mut state);
}

#[test]
fn single_axis_locked_windows_strip_locked_resize_edges() {
    let (mut event_loop, mut state) = headless_state((1200, 900), None);
    let bottom_only = Edges {
        bottom: true,
        ..Edges::default()
    };
    let right_only = Edges {
        right: true,
        ..Edges::default()
    };

    let (width_locked_client, width_locked) = TestClient::spawn_window(
        &mut event_loop,
        &mut state,
        WindowSpec {
            app_id: "fixed.width",
            size: (360, 400),
            min_size: Some((360, 300)),
            max_size: Some((360, 720)),
        },
    );
    state.move_to(width_locked, (100, 100).into());
    assert_eq!(state.resize_target_at((462.0, 300.0).into(), 8), None);
    assert_eq!(state.resize_target_at((98.0, 300.0).into(), 8), None);
    assert_eq!(state.resize_target_at((462.0, 490.0).into(), 8), None);
    assert_eq!(
        state.resize_target_at((280.0, 502.0).into(), 8),
        Some((width_locked, bottom_only))
    );
    assert_eq!(
        state.resize_target_at((462.0, 502.0).into(), 8),
        Some((width_locked, bottom_only))
    );
    assert!(state.resized_edges(width_locked, right_only).is_none());
    assert_eq!(
        state
            .resized_edges(
                width_locked,
                Edges {
                    right: true,
                    bottom: true,
                    ..Edges::default()
                }
            )
            .map(|(edges, _)| edges),
        Some(bottom_only)
    );
    width_locked_client.finish(&mut event_loop, &mut state);

    let (height_locked_client, height_locked) = TestClient::spawn_window(
        &mut event_loop,
        &mut state,
        WindowSpec {
            app_id: "fixed.height",
            size: (400, 360),
            min_size: Some((300, 360)),
            max_size: Some((720, 360)),
        },
    );
    state.move_to(height_locked, (100, 100).into());
    assert_eq!(state.resize_target_at((300.0, 98.0).into(), 8), None);
    assert_eq!(state.resize_target_at((300.0, 462.0).into(), 8), None);
    assert_eq!(
        state.resize_target_at((502.0, 280.0).into(), 8),
        Some((height_locked, right_only))
    );
    assert_eq!(
        state.resize_target_at((502.0, 98.0).into(), 8),
        Some((height_locked, right_only))
    );
    height_locked_client.finish(&mut event_loop, &mut state);
}

#[test]
fn free_tile_edge_resize_clamps_to_usable_area() {
    const BORDER: i32 = 2;
    let (mut event_loop, mut state) = headless_state((800, 600), None);
    state.shell.desktop.behaviour.tile_gaps = TileGaps { inner: 8, outer: 8 };
    state.shell.desktop.look.border = Some(WindowBorder {
        width: BORDER,
        colors: None,
    });
    let output = state.shell.outputs[0].clone();

    let (client, id) = spawn_tiled(
        &mut event_loop,
        &mut state,
        &output,
        "tile.clamp",
        Tile::LEFT,
        false,
    );
    let grab = state
        .resize_grab(
            id,
            Edges {
                right: true,
                ..Edges::default()
            },
            (396.0, 300.0).into(),
        )
        .expect("free tile resize grab");
    assert_eq!(grab.neighbours, Vec::new());
    state.resize_held(&grab, (1100.0, 300.0).into());
    let asked_frame = state.shell.window(id).expect("window").asked_frame();
    assert_eq!(asked_frame.loc.x + asked_frame.size.w, 800 - 8 - BORDER);
    state.end_resize(id, &[]);

    state.tile(id, &output, Tile::RIGHT);
    let asked = state
        .shell
        .window(id)
        .expect("window")
        .asked_size()
        .expect("asked");
    client.ack_and_commit(&mut event_loop, &mut state, (asked.w, asked.h));
    let grab = state
        .resize_grab(
            id,
            Edges {
                left: true,
                ..Edges::default()
            },
            (404.0, 300.0).into(),
        )
        .expect("free left tile resize grab");
    state.resize_held(&grab, (-300.0, 300.0).into());
    let asked_frame = state.shell.window(id).expect("window").asked_frame();
    assert_eq!(asked_frame.loc.x, 8 + BORDER);
    state.end_resize(id, &[]);
    client.finish(&mut event_loop, &mut state);
}

#[test]
fn tiled_window_resize_anchor_expires_when_client_rounds_size() {
    let (mut event_loop, mut state) = headless_state((800, 600), None);
    state.shell.desktop.behaviour.tile_gaps = TileGaps { inner: 8, outer: 8 };
    let output = state.shell.outputs[0].clone();

    let (client, id) = spawn_tiled(
        &mut event_loop,
        &mut state,
        &output,
        "tile.rounding",
        Tile::RIGHT,
        false,
    );
    let grab = state
        .resize_grab(
            id,
            Edges {
                left: true,
                ..Edges::default()
            },
            (404.0, 300.0).into(),
        )
        .expect("left edge resize grab");
    state.resize_held(&grab, (384.0, 300.0).into());
    state.end_resize(id, &[]);

    let final_asked = state
        .shell
        .window(id)
        .expect("window")
        .asked_size()
        .expect("asked");
    client.ack_and_commit(
        &mut event_loop,
        &mut state,
        (final_asked.w - 4, final_asked.h),
    );
    assert!(!state.shell.window(id).expect("window").resize_settled());
    assert!(
        state
            .shell
            .window(id)
            .expect("window")
            .resize_anchor
            .is_some()
    );

    let expired_at = Instant::now() + Duration::from_secs(3);
    assert!(
        state
            .shell
            .window(id)
            .expect("window")
            .resize_expired(expired_at)
    );
    state.shell.window_mut(id).expect("window").resize_ended =
        Instant::now().checked_sub(Duration::from_secs(3));
    let surface = state.shell.window(id).expect("window").wl_surface().clone();
    state.toplevel_committed(&surface, None);
    assert!(
        state
            .shell
            .window(id)
            .expect("window")
            .resize_anchor
            .is_none()
    );

    client.finish(&mut event_loop, &mut state);
}

#[test]
fn x11_unfill_for_drag_uses_floating_size_and_keeps_resize_anchor() {
    let (mut event_loop, mut state) = headless_state((1920, 1080), None);
    state.shell.desktop.behaviour.edge_tiling = true;
    state.shell.desktop.behaviour.tile_gaps = TileGaps { inner: 8, outer: 8 };

    let (raw_client, id) = add_test_x11_window(&mut event_loop, &mut state, (800, 600));
    state.set_maximized(id, true);
    raw_client.commit_buffer(&mut event_loop, &mut state, id, (1904, 1064));
    assert_eq!(
        state.shell.window(id).expect("x11").geometry().size,
        Size::from((1904, 1064))
    );

    let mut grab = state
        .move_grab(id, (960.0, 28.0).into(), false)
        .expect("move grab");
    assert!(grab.unfill);
    state.drag_window(&mut grab, (960.0, 48.0).into());
    assert_eq!(
        state.shell.window(id).expect("x11").target_frame().size,
        Size::from((800, 600))
    );
    assert!(!state.shell.window(id).expect("x11").caught_up());
    assert_eq!(grab.origin.x, 560);

    // Stale repaint at maximized size must preserve window.floating.
    raw_client.commit_buffer(&mut event_loop, &mut state, id, (1904, 1064));
    assert!(state.shell.window(id).expect("x11").floating.is_some());

    // Committing the floating size clears floating once caught up.
    raw_client.commit_buffer(&mut event_loop, &mut state, id, (800, 600));
    assert!(state.shell.window(id).expect("x11").caught_up());
    assert!(state.shell.window(id).expect("x11").floating.is_none());

    // Ending a top-left resize keeps resize_anchor until X11 commits the final size.
    state.move_to(id, (200, 200).into());
    let resize = state
        .resize_grab(
            id,
            Edges {
                left: true,
                top: true,
                ..Edges::default()
            },
            (200.0, 200.0).into(),
        )
        .expect("x11 resize grab");
    state.resize_held(&resize, (150.0, 160.0).into());
    state.end_resize(id, &[]);

    raw_client.commit_buffer(&mut event_loop, &mut state, id, (800, 600));
    assert!(!state.shell.window(id).expect("x11").resize_settled());
    assert!(state.shell.window(id).expect("x11").resize_anchor.is_some());
    assert_eq!(
        state.shell.window(id).expect("x11").location,
        Point::from((200, 200))
    );

    raw_client.commit_buffer(&mut event_loop, &mut state, id, (850, 640));
    assert!(state.shell.window(id).expect("x11").resize_settled());
    assert!(state.shell.window(id).expect("x11").resize_anchor.is_none());
    assert_eq!(
        state.shell.window(id).expect("x11").location,
        Point::from((150, 160))
    );

    raw_client.finish(&mut event_loop, &mut state);
}

#[test]
fn edge_drag_snap_preview_and_drop_respect_can_tile_window() {
    let (mut event_loop, mut state) = headless_state((960, 640), None);
    state.shell.desktop.behaviour.edge_tiling = true;
    let output = state.shell.outputs[0].clone();

    let (locked_client, locked) = TestClient::spawn_window(
        &mut event_loop,
        &mut state,
        WindowSpec {
            app_id: "snap.locked",
            size: (360, 400),
            min_size: Some((360, 300)),
            max_size: Some((360, 720)),
        },
    );
    let mut grab = state
        .move_grab(locked, (200.0, 200.0).into(), false)
        .expect("locked move grab");
    state.drag_window(&mut grab, (0.0, 320.0).into());
    assert!(state.shell.snapping.is_none());
    state.drop_window(locked, grab.origin);
    assert_eq!(
        state.shell.window(locked).expect("locked").fit,
        Fit::Floating
    );
    locked_client.finish(&mut event_loop, &mut state);

    let (wide_client, wide) = TestClient::spawn_window(
        &mut event_loop,
        &mut state,
        WindowSpec {
            app_id: "snap.wide",
            size: (600, 400),
            min_size: Some((600, 300)),
            max_size: None,
        },
    );
    let mut grab = state
        .move_grab(wide, (300.0, 200.0).into(), false)
        .expect("wide move grab");
    state.drag_window(&mut grab, (0.0, 320.0).into());
    assert!(state.shell.snapping.is_none());
    state.drag_window(&mut grab, (480.0, 0.0).into());
    assert_eq!(
        state.shell.snapping.as_ref().map(|snapping| snapping.snap),
        Some(Snap::Maximize)
    );
    let frame = state.shell.window(wide).expect("wide").frame();
    state.shell.snapping = Some(Snapping::new(
        wide,
        output,
        Snap::Tile(Tile::LEFT),
        TileGaps::default(),
        frame,
        Instant::now(),
        state.shell.desktop.animations,
    ));
    state.drop_window(wide, grab.origin);
    assert_eq!(state.shell.window(wide).expect("wide").fit, Fit::Floating);
    wide_client.finish(&mut event_loop, &mut state);

    let (tall_client, tall) = TestClient::spawn_window(
        &mut event_loop,
        &mut state,
        WindowSpec {
            app_id: "snap.tall",
            size: (400, 420),
            min_size: Some((300, 400)),
            max_size: None,
        },
    );
    let mut grab = state
        .move_grab(tall, (200.0, 200.0).into(), false)
        .expect("tall move grab");
    state.drag_window(&mut grab, (0.0, 320.0).into());
    assert_eq!(
        state.shell.snapping.as_ref().map(|snapping| snapping.snap),
        Some(Snap::Tile(Tile::LEFT))
    );
    state.drag_window(&mut grab, (0.0, 0.0).into());
    assert!(state.shell.snapping.is_none());
    tall_client.finish(&mut event_loop, &mut state);
}

#[test]
fn resize_target_and_touch_respect_scratchpad_glass_and_switcher() {
    let (mut event_loop, mut state) = headless_state((800, 600), None);
    let (client_a, a) = TestClient::spawn_window(
        &mut event_loop,
        &mut state,
        WindowSpec {
            app_id: "behind.a",
            size: (300, 200),
            min_size: None,
            max_size: None,
        },
    );
    let (client_b, b) = TestClient::spawn_window(
        &mut event_loop,
        &mut state,
        WindowSpec {
            app_id: "pad.b",
            size: (200, 150),
            min_size: None,
            max_size: None,
        },
    );
    state.move_to(a, (50, 50).into());
    state.move_to(b, (500, 350).into());
    state.focus(Some(b));
    state.move_to_scratchpad();
    state.toggle_scratchpad();
    assert!(state.shell.workspaces.scratchpad().is_some());

    // Hovering near the border of desktop window A behind scratchpad glass must
    // not offer a resize target.
    let frame_a = state.shell.window(a).expect("a").frame();
    let edge_a = Point::from((f64::from(frame_a.loc.x - 2), f64::from(frame_a.loc.y + 40)));
    assert!(
        state.resize_target_at(edge_a, 10).is_none(),
        "desktop window behind scratchpad glass must not be resizable"
    );

    // Tapping empty scratchpad glass stays on the glass without falling
    // through to desktop windows underneath.
    let glass_pt = Point::from((10.0, 10.0));
    assert!(state.scratchpad_glass_at(glass_pt));
    assert!(
        matches!(
            state.finger_at(glass_pt),
            crate::touch::Finger::ScratchpadGlass { .. }
        ),
        "touch on scratchpad glass must not fall through past glass"
    );

    // Closing scratchpad and opening switcher must block touch delivery to windows.
    state.toggle_scratchpad();
    state.switch_windows(
        false,
        false,
        crate::settings::Modifiers {
            alt: true,
            ..crate::settings::Modifiers::default()
        },
    );
    std::thread::sleep(std::time::Duration::from_millis(130));
    assert!(state.switcher_shown());
    let inside_a = Point::from((f64::from(frame_a.loc.x + 80), f64::from(frame_a.loc.y + 80)));
    assert!(
        matches!(state.finger_at(inside_a), crate::touch::Finger::Pointer),
        "touch while Switcher is open must route to Pointer, not underlying windows"
    );

    client_b.finish(&mut event_loop, &mut state);
    client_a.finish(&mut event_loop, &mut state);
}

fn spawn_floating_with_top_bars(
    outputs: usize,
    app_id: &'static str,
    modal: bool,
    decorated: bool,
) -> (
    EventLoop<'static, State>,
    State,
    TestClient,
    TestClient,
    WindowId,
) {
    let (mut event_loop, mut state) = headless_state_stacked(outputs, (800, 600));
    let bars = TestClient::spawn_top_bars(&mut event_loop, &mut state, (800, 32));
    for (index, output) in state.shell.outputs.iter().enumerate() {
        let expected_y = i32::try_from(index).expect("output index") * 600 + 32;
        assert_eq!(usable_area(output).loc.y, expected_y);
    }
    let spec = WindowSpec {
        app_id,
        size: (300, 200),
        min_size: None,
        max_size: None,
    };
    let (client, id) = if modal {
        TestClient::spawn_modal_window(&mut event_loop, &mut state, spec)
    } else {
        TestClient::spawn_window(&mut event_loop, &mut state, spec)
    };
    state.shell.window_mut(id).expect("window").decorated = decorated;
    (event_loop, state, bars, client, id)
}

#[test]
fn floating_pointer_top_edge_resizes_clamp_below_top_panel() {
    let (mut event_loop, mut state, bars, client, id) =
        spawn_floating_with_top_bars(1, "float.top", false, true);
    let titlebar = state.shell.window(id).expect("window").titlebar_height();
    let cases = [
        (ResizeEdge::Top, (350.0, 100.0), (350.0, 10.0), 200, 300),
        (ResizeEdge::TopLeft, (200.0, 100.0), (120.0, 10.0), 120, 380),
        (
            ResizeEdge::TopRight,
            (500.0, 100.0),
            (580.0, 10.0),
            200,
            380,
        ),
    ];
    for (edge, start, to, expected_x, expected_w) in cases {
        client.ack_and_commit(&mut event_loop, &mut state, (300, 200));
        state.move_to(id, (200, 100).into());
        state.start_resize(id, edge.into(), Serial::next(), start.into());
        state.pointer_motion(None, to.into(), InputTime::now());
        let asked_frame = state.shell.window(id).expect("window").asked_frame();
        assert_eq!(asked_frame.loc, (expected_x, 32).into());
        assert_eq!(asked_frame.size, (expected_w, 268 + titlebar).into());

        state.unset_pointer_grab(InputTime::now());
        let asked = state
            .shell
            .window(id)
            .expect("window")
            .asked_size()
            .expect("asked");
        client.ack_and_commit(&mut event_loop, &mut state, (asked.w, asked.h));
        let window = state.shell.window(id).expect("window");
        assert_eq!(window.location, (expected_x, 32).into());
        assert_eq!(window.frame().size, (expected_w, 268 + titlebar).into());
    }

    client.finish(&mut event_loop, &mut state);
    bars.finish(&mut event_loop, &mut state);
}

#[test]
fn floating_touch_top_edge_resize_clamps_below_top_panel() {
    let (mut event_loop, mut state, bars, client, id) =
        spawn_floating_with_top_bars(1, "float.touch", false, false);
    state.move_to(id, (200, 100).into());

    let grab = state
        .resize_grab(id, ResizeEdge::Top.into(), (350.0, 100.0).into())
        .expect("touch resize grab");
    state.hold_window_by_finger(0, FingerGrab::Resize(grab));
    state.touch_motion_of(0, (350.0, 5.0).into(), InputTime::now());
    let asked_frame = state.shell.window(id).expect("window").asked_frame();
    assert_eq!(asked_frame.loc.y, 32);
    assert_eq!(asked_frame.size.h, 268);

    state.touch_up_of(0, InputTime::now());
    let asked = state
        .shell
        .window(id)
        .expect("window")
        .asked_size()
        .expect("asked");
    client.ack_and_commit(&mut event_loop, &mut state, (asked.w, asked.h));
    assert_eq!(state.shell.window(id).expect("window").location.y, 32);

    client.finish(&mut event_loop, &mut state);
    bars.finish(&mut event_loop, &mut state);
}

#[test]
fn centered_modal_top_and_bottom_resizes_clamp_below_top_panel() {
    let (mut event_loop, mut state, bars, client, id) =
        spawn_floating_with_top_bars(1, "modal.resize", true, false);
    assert!(state.shell.window(id).expect("window").modal());

    for (edge, start, to) in [
        (ResizeEdge::Top, (350.0, 100.0), (350.0, 10.0)),
        (ResizeEdge::Bottom, (350.0, 300.0), (350.0, 400.0)),
    ] {
        client.ack_and_commit(&mut event_loop, &mut state, (300, 200));
        state.move_to(id, (200, 100).into());
        let grab = state
            .resize_grab(id, edge.into(), start.into())
            .expect("modal resize grab");
        assert!(grab.edges.centred);
        state.resize_held(&grab, to.into());
        let asked_frame = state.shell.window(id).expect("window").asked_frame();
        assert_eq!(asked_frame.loc.y, 32);
        assert_eq!(asked_frame.size.h, 336);

        state.end_resize(id, &[]);
        let asked = state
            .shell
            .window(id)
            .expect("window")
            .asked_size()
            .expect("asked");
        client.ack_and_commit(&mut event_loop, &mut state, (asked.w, asked.h));
        assert_eq!(state.shell.window(id).expect("window").location.y, 32);
    }

    // Shrinking a centered modal from its bottom moves the top edge downward freely.
    client.ack_and_commit(&mut event_loop, &mut state, (300, 200));
    state.move_to(id, (200, 100).into());
    let shrink = state
        .resize_grab(id, ResizeEdge::Bottom.into(), (350.0, 300.0).into())
        .expect("modal shrink grab");
    state.resize_held(&shrink, (350.0, 270.0).into());
    assert_eq!(
        state.shell.window(id).expect("window").asked_frame().loc.y,
        130
    );
    state.end_resize(id, &[]);

    client.finish(&mut event_loop, &mut state);
    bars.finish(&mut event_loop, &mut state);
}

#[test]
fn floating_top_resize_clamps_taller_rounded_client_commit() {
    for (app_id, modal, edge, start, to, expected_asked_h) in [
        (
            "float.round",
            false,
            ResizeEdge::Top,
            (350.0, 60.0),
            (350.0, 32.0),
            228,
        ),
        (
            "modal.round",
            true,
            ResizeEdge::Bottom,
            (350.0, 260.0),
            (350.0, 288.0),
            256,
        ),
    ] {
        let (mut event_loop, mut state, bars, client, id) =
            spawn_floating_with_top_bars(1, app_id, modal, false);
        state.move_to(id, (200, 60).into());

        let grab = state
            .resize_grab(id, edge.into(), start.into())
            .expect("resize grab");
        assert_eq!(grab.edges.centred, modal);
        state.resize_held(&grab, to.into());
        let asked = state
            .shell
            .window(id)
            .expect("window")
            .asked_size()
            .expect("asked");
        assert_eq!(asked.h, expected_asked_h);

        // Client rounds height upward (e.g., terminal grid or min_size) past the panel.
        client.ack_and_commit(&mut event_loop, &mut state, (asked.w, asked.h + 24));
        assert_eq!(state.shell.window(id).expect("window").location.y, 32);

        state.end_resize(id, &[]);
        client.ack_and_commit(&mut event_loop, &mut state, (asked.w, asked.h + 24));
        assert_eq!(state.shell.window(id).expect("window").location.y, 32);

        client.finish(&mut event_loop, &mut state);
        bars.finish(&mut event_loop, &mut state);
    }
}

#[test]
fn floating_top_resize_crosses_stacked_monitor_seam_and_clamps_outer_top() {
    let (mut event_loop, mut state, bars, client, id) =
        spawn_floating_with_top_bars(2, "float.stacked", false, false);
    state.move_to(id, (200, 700).into());

    let grab = state
        .resize_grab(id, ResizeEdge::Top.into(), (350.0, 700.0).into())
        .expect("stacked top resize grab");
    state.resize_held(&grab, (350.0, 610.0).into());
    assert_eq!(
        state.shell.window(id).expect("window").asked_frame().loc.y,
        610
    );

    state.resize_held(&grab, (350.0, 540.0).into());
    assert_eq!(
        state.shell.window(id).expect("window").asked_frame().loc.y,
        540
    );
    client.ack_and_commit(&mut event_loop, &mut state, (300, 360));
    assert_eq!(state.shell.window(id).expect("window").location.y, 540);

    // Dragging past the upper monitor's top panel clamps at y = 32.
    state.resize_held(&grab, (350.0, 10.0).into());
    assert_eq!(
        state.shell.window(id).expect("window").asked_frame().loc.y,
        32
    );
    state.resize_held(&grab, (350.0, -40.0).into());
    assert_eq!(
        state.shell.window(id).expect("window").asked_frame().loc.y,
        32
    );

    state.end_resize(id, &[]);
    let asked = state
        .shell
        .window(id)
        .expect("window")
        .asked_size()
        .expect("asked");
    client.ack_and_commit(&mut event_loop, &mut state, (asked.w, asked.h));
    assert_eq!(state.shell.window(id).expect("window").location.y, 32);

    client.finish(&mut event_loop, &mut state);
    bars.finish(&mut event_loop, &mut state);
}

#[test]
fn floating_horizontal_and_bottom_resize_remain_unrestricted() {
    let (mut event_loop, mut state, bars, client, id) =
        spawn_floating_with_top_bars(1, "float.unrestricted", false, false);

    for (edge, start, to, expected_loc, expected_size) in [
        (
            ResizeEdge::Left,
            (200.0, 200.0),
            (-100.0, 200.0),
            (-100, 100),
            (600, 200),
        ),
        (
            ResizeEdge::Right,
            (500.0, 200.0),
            (1050.0, 200.0),
            (200, 100),
            (850, 200),
        ),
        (
            ResizeEdge::Bottom,
            (350.0, 300.0),
            (350.0, 850.0),
            (200, 100),
            (300, 750),
        ),
    ] {
        state.move_to(id, (200, 100).into());
        let grab = state
            .resize_grab(id, edge.into(), start.into())
            .expect("resize grab");
        state.resize_held(&grab, to.into());
        let asked_frame = state.shell.window(id).expect("window").asked_frame();
        assert_eq!(asked_frame.loc, expected_loc.into());
        assert_eq!(asked_frame.size, expected_size.into());
        state.end_resize(id, &[]);
    }

    client.finish(&mut event_loop, &mut state);
    bars.finish(&mut event_loop, &mut state);
}
