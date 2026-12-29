use std::time::{Duration, Instant};

use crate::{
    cursor::{CursorIcon, CursorImage, LaunchEvent, STARTUP_GRACE, STARTUP_TIMEOUT},
    geometry::{Point, Rectangle, Size},
    grabs::{Edges, MoveGrab, ResizeGrab},
    seat::{events::InputTime, pointer::PointerGrab},
    serial::Serial,
    shell::tests::{TestClient, WindowSpec, headless_state},
};

use super::Token;

fn dispatch_until(
    event_loop: &mut calloop::EventLoop<'static, crate::state::State>,
    state: &mut crate::state::State,
    timeout: Duration,
    mut condition: impl FnMut(&crate::state::State) -> bool,
) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if condition(state) {
            return true;
        }
        state
            .turn(event_loop, Some(Duration::from_millis(10)))
            .expect("turn");
    }
    condition(state)
}

#[test]
fn fast_toplevel_map_inside_grace_window_never_shows_progress_cursor() {
    let (mut event_loop, mut state) = headless_state((1280, 720), None);
    let started = Instant::now();
    state.begin_activation_launch(
        "tok-fast".to_owned(),
        Some("org.example.FastApp".to_owned()),
        started,
    );
    assert_eq!(
        state.shell.cursor.shown(),
        CursorImage::Named(CursorIcon::Default),
        "progress cursor stays inactive during grace window"
    );
    assert_eq!(
        state.startup_cursor.timer_deadline(),
        Some(started + STARTUP_GRACE)
    );

    let (client, _window) = TestClient::spawn_window(
        &mut event_loop,
        &mut state,
        WindowSpec {
            app_id: "org.example.FastApp",
            size: (640, 480),
            min_size: None,
            max_size: None,
        },
    );

    assert_eq!(state.startup_cursor.len(), 0);
    assert_eq!(state.startup_cursor.timer_deadline(), None);
    assert_eq!(
        state.shell.cursor.shown(),
        CursorImage::Named(CursorIcon::Default)
    );

    client.finish(&mut event_loop, &mut state);
}

#[test]
fn grace_timer_activates_progress_and_toplevel_map_or_activation_clears_it() {
    let (mut event_loop, mut state) = headless_state((1280, 720), None);
    let t0 = Instant::now();
    state.begin_activation_launch(
        "tok-slow".to_owned(),
        Some("org.example.SlowApp".to_owned()),
        t0,
    );
    assert_eq!(
        state.shell.cursor.shown(),
        CursorImage::Named(CursorIcon::Default)
    );

    // Let the single calloop timer transition across the 120 ms grace boundary.
    assert!(
        dispatch_until(&mut event_loop, &mut state, Duration::from_secs(1), |s| {
            s.shell.cursor.shown() == CursorImage::Named(CursorIcon::Progress)
        }),
        "calloop grace timer must switch cursor to Progress without polling"
    );
    assert_eq!(
        state.startup_cursor.timer_deadline(),
        Some(t0 + STARTUP_TIMEOUT),
        "timer must reschedule directly to the bounded expiry deadline"
    );

    // Mapping the matching toplevel clears Progress immediately.
    let (client, window) = TestClient::spawn_window(
        &mut event_loop,
        &mut state,
        WindowSpec {
            app_id: "org.example.SlowApp",
            size: (640, 480),
            min_size: None,
            max_size: None,
        },
    );
    assert_eq!(
        state.shell.cursor.shown(),
        CursorImage::Named(CursorIcon::Default)
    );
    assert_eq!(state.startup_cursor.timer_deadline(), None);

    // Consuming an xdg-activation token via State::activate also clears Progress immediately.
    let surface = state
        .shell
        .window(window)
        .expect("mapped window")
        .toplevel()
        .expect("xdg toplevel")
        .wl_surface()
        .clone();
    let t1 = Instant::now();
    state.activation.given.push_back(Token {
        name: "tok-activate".to_owned(),
        made: t1,
        for_input: true,
        had_serial: true,
        layer_press: None,
        app_id: Some("org.example.SlowApp".to_owned()),
    });
    state.begin_activation_launch(
        "tok-activate".to_owned(),
        Some("org.example.SlowApp".to_owned()),
        t1,
    );
    state.sync_startup_cursor(t1 + STARTUP_GRACE);
    assert_eq!(
        state.shell.cursor.shown(),
        CursorImage::Named(CursorIcon::Progress)
    );

    state.activate("tok-activate", &surface);
    assert_eq!(
        state.shell.cursor.shown(),
        CursorImage::Named(CursorIcon::Default)
    );
    assert_eq!(state.startup_cursor.len(), 0);

    client.finish(&mut event_loop, &mut state);
}

#[test]
fn spawned_process_early_exit_and_failure_clear_progress_before_timeout() {
    let (mut event_loop, mut state) = headless_state((1280, 720), None);
    state.spawn_app("true", "quick-exit");
    assert_eq!(state.startup_cursor.len(), 1);

    assert!(
        dispatch_until(&mut event_loop, &mut state, Duration::from_secs(2), |s| {
            s.startup_cursor.len() == 0
        }),
        "pidfd exit watch must clear pending startup launch promptly when child exits"
    );
    assert_eq!(
        state.shell.cursor.shown(),
        CursorImage::Named(CursorIcon::Default)
    );
    assert_eq!(state.startup_cursor.timer_deadline(), None);

    // Explicit LaunchEvent::Failed clears immediately even after Progress is showing.
    let t0 = Instant::now();
    let failed_id = state.begin_spawner_launch(Some("broken-app".to_owned()), t0);
    state.sync_startup_cursor(t0 + STARTUP_GRACE);
    assert_eq!(
        state.shell.cursor.shown(),
        CursorImage::Named(CursorIcon::Progress)
    );
    let tx = state
        .startup_cursor
        .events_sender()
        .expect("startup launch channel");
    tx.send(LaunchEvent::Failed { id: failed_id })
        .expect("send failure");
    assert!(
        dispatch_until(&mut event_loop, &mut state, Duration::from_secs(1), |s| {
            s.startup_cursor.len() == 0
        }),
        "LaunchEvent::Failed must clear Progress immediately"
    );
    assert_eq!(
        state.shell.cursor.shown(),
        CursorImage::Named(CursorIcon::Default)
    );
}

#[test]
fn bounded_timeout_clears_progress_and_interactive_grabs_are_not_clobbered() {
    let (mut event_loop, mut state) = headless_state((1280, 720), None);
    let (client, window) = TestClient::spawn_window(
        &mut event_loop,
        &mut state,
        WindowSpec {
            app_id: "org.example.Existing",
            size: (640, 480),
            min_size: None,
            max_size: None,
        },
    );

    let t0 = Instant::now();
    state.begin_activation_launch(
        "tok-stuck".to_owned(),
        Some("org.example.NeverMaps".to_owned()),
        t0,
    );
    state.sync_startup_cursor(t0 + STARTUP_GRACE);
    assert_eq!(
        state.shell.cursor.shown(),
        CursorImage::Named(CursorIcon::Progress)
    );

    // Interactive Move grab suppresses Progress without losing the pending launch.
    state.set_pointer_grab(
        PointerGrab::Move(MoveGrab {
            start: Point::from((100.0, 100.0)),
            window,
            origin: Point::from((50, 50)),
            unfill: false,
            by_touch: false,
        }),
        Serial::next(),
        true,
    );
    assert_eq!(
        state.shell.cursor.shown(),
        CursorImage::Named(CursorIcon::Default)
    );
    state.unset_pointer_grab(InputTime::now());
    state.sync_startup_cursor(t0 + STARTUP_GRACE + Duration::from_millis(10));
    assert_eq!(
        state.shell.cursor.shown(),
        CursorImage::Named(CursorIcon::Progress)
    );

    // Interactive Resize grab and resize-edge cursor hold take precedence over Progress.
    state.shell.cursor.hold(Some(CursorIcon::SeResize));
    state.set_pointer_grab(
        PointerGrab::Resize(ResizeGrab {
            start: Point::from((200.0, 200.0)),
            window,
            edges: Edges {
                right: true,
                bottom: true,
                ..Edges::default()
            },
            grabbed: Rectangle::new(Point::from((50, 50)), Size::from((640, 480))),
            neighbours: Vec::new(),
        }),
        Serial::next(),
        true,
    );
    assert_eq!(
        state.shell.cursor.shown(),
        CursorImage::Named(CursorIcon::SeResize)
    );
    state.shell.cursor.hold(None);
    state.unset_pointer_grab(InputTime::now());
    state.sync_startup_cursor(t0 + STARTUP_GRACE + Duration::from_millis(20));
    assert_eq!(
        state.shell.cursor.shown(),
        CursorImage::Named(CursorIcon::Progress)
    );

    // Color/window picker grab keeps Crosshair and restores Progress on cancel.
    state.start_kill_window();
    assert_eq!(
        state.shell.cursor.shown(),
        CursorImage::Named(CursorIcon::Crosshair)
    );
    state.give_up_pick(InputTime::now());
    state.sync_startup_cursor(t0 + STARTUP_GRACE + Duration::from_millis(30));
    assert_eq!(
        state.shell.cursor.shown(),
        CursorImage::Named(CursorIcon::Progress)
    );

    // Advancing past the 8 s timeout clears Progress and removes the timer.
    state.sync_startup_cursor(t0 + STARTUP_TIMEOUT);
    assert_eq!(
        state.shell.cursor.shown(),
        CursorImage::Named(CursorIcon::Default)
    );
    assert_eq!(state.startup_cursor.len(), 0);
    assert_eq!(state.startup_cursor.timer_deadline(), None);

    client.finish(&mut event_loop, &mut state);
}

#[test]
fn reduced_motion_setting_freezes_startup_progress_animation() {
    let (_event_loop, mut state) = headless_state((1280, 720), None);
    let started = Instant::now()
        .checked_sub(STARTUP_GRACE)
        .expect("past grace window");
    state.begin_activation_launch("tok-reduced".to_owned(), None, started);
    state.sync_startup_cursor(Instant::now());
    assert_eq!(
        state.shell.cursor.shown(),
        CursorImage::Named(CursorIcon::Progress)
    );

    let mut reduced_desktop = state.shell.desktop.clone();
    reduced_desktop.animations.reduced = true;
    state.apply_desktop(reduced_desktop);
    assert!(!state.shell.cursor.animated());
    assert_eq!(
        state.shell.cursor.shown(),
        CursorImage::Named(CursorIcon::Progress)
    );

    let mut disabled_desktop = state.shell.desktop.clone();
    disabled_desktop.animations.reduced = false;
    disabled_desktop.animations.enabled = false;
    state.apply_desktop(disabled_desktop);
    assert!(!state.shell.cursor.animated());
    assert_eq!(
        state.shell.cursor.shown(),
        CursorImage::Named(CursorIcon::Progress)
    );
}
