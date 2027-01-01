use super::{gesture::KEYS_EDGE_BAND, *};
use crate::geometry::Rectangle;

#[test]
fn a_finger_is_on_the_top_edge_within_its_band() {
    let area = Rectangle::new((0.0, 100.0).into(), (800.0, 600.0).into());
    assert!(on_edge(area, Edge::Top, (400.0, 105.0).into()));
    assert!(!on_edge(area, Edge::Top, (400.0, 140.0).into()));
    assert!(!on_edge(area, Edge::Top, (400.0, 95.0).into()));
}

#[test]
fn a_finger_is_on_the_bottom_edge_within_its_band() {
    let area = Rectangle::new((0.0, 0.0).into(), (800.0, 600.0).into());
    assert!(on_edge(area, Edge::Bottom, (400.0, 595.0).into()));
    assert!(on_edge(area, Edge::Bottom, (400.0, 600.0).into()));
    assert!(!on_edge(area, Edge::Bottom, (400.0, 560.0).into()));
    assert!(!on_edge(area, Edge::Bottom, (400.0, 5.0).into()));
    // Perpendicular bounds reject touches on neighboring outputs.
    assert!(!on_edge(area, Edge::Bottom, (900.0, 595.0).into()));
    assert!(!on_edge(area, Edge::Bottom, (-10.0, 595.0).into()));
    // Bezel strip excludes touches up inside an always-visible dock's icons.
    assert!(on_edge_within(
        area,
        Edge::Bottom,
        (400.0, 595.0).into(),
        BEZEL_BAND
    ));
    assert!(!on_edge_within(
        area,
        Edge::Bottom,
        (400.0, 585.0).into(),
        BEZEL_BAND
    ));
}

#[test]
fn a_finger_on_a_side_goes_away_from_it_across() {
    let area = Rectangle::new((100.0, 0.0).into(), (800.0, 600.0).into());
    assert!(on_edge(area, Edge::Left, (105.0, 300.0).into()));
    assert!(on_edge(area, Edge::Right, (895.0, 300.0).into()));
    assert!(!on_edge(area, Edge::Right, (105.0, 300.0).into()));
    let start = (895.0, 300.0).into();
    assert_eq!(
        away_from(Edge::Right, start, (855.0, 310.0).into()),
        (40.0, 10.0)
    );
    assert_eq!(
        away_from(Edge::Left, (105.0, 300.0).into(), (145.0, 290.0).into()),
        (40.0, -10.0)
    );
    assert!(on_edge_within(
        area,
        Edge::Left,
        (111.0, 300.0).into(),
        KEYS_EDGE_BAND
    ));
    assert!(!on_edge_within(
        area,
        Edge::Left,
        (113.0, 300.0).into(),
        KEYS_EDGE_BAND
    ));
    assert!(on_edge_within(
        area,
        Edge::Right,
        (889.0, 300.0).into(),
        KEYS_EDGE_BAND
    ));
    assert!(!on_edge_within(
        area,
        Edge::Right,
        (887.0, 300.0).into(),
        KEYS_EDGE_BAND
    ));
}

#[test]
fn classify_fingers_blocks_pinch_when_disallowed_and_ignores_settling_spread() {
    assert_eq!(classify_fingers(4.0, 40.0, 1.30, 0.1, false), None);
    assert_eq!(
        classify_fingers(18.0, 40.0, 1.30, 0.1, false),
        Some(Doing::Swipe)
    );
    assert_eq!(classify_fingers(8.0, 18.0, 1.12, 0.9, true), None);
    assert_eq!(
        classify_fingers(24.0, 18.0, 1.12, 0.95, true),
        Some(Doing::Swipe)
    );
    assert_eq!(
        classify_fingers(0.0, 26.0, 1.35, 0.0, true),
        Some(Doing::Pinch)
    );
    assert_eq!(
        classify_fingers(18.0, 30.0, 0.65, 0.75, true),
        Some(Doing::Pinch)
    );
}

#[test]
fn mid_close_overview_reopen_preserves_progress_and_empty_home_keeps_close_animation() {
    use calloop::EventLoop;

    use crate::{
        config::{BackendKind, Config, SettingsSource},
        geometry::Size,
        gestures::Along,
        settings::Animations,
    };

    let mut event_loop = EventLoop::try_new().expect("event loop");
    let config = Config {
        backend: BackendKind::Headless { outputs: 1 },
        output_size: Some(Size::from((800, 600))),
        settings: SettingsSource::Fixed,
        ..Config::default()
    };
    let mut state = State::new(&config, &mut event_loop, false).expect("headless state");
    state.shell.desktop.animations = Animations {
        enabled: true,
        speed: 0.25,
        ..Animations::default()
    };
    let output = state.shell.outputs[0].clone();

    // Open overview, begin closing it, then catch it mid-close with an upward swipe.
    state.open_overview();
    state.overview_hold(1.0);
    state.overview_let_go(false, 0.0);
    std::thread::sleep(Duration::from_millis(60));
    let mid = state
        .shell
        .overview
        .as_ref()
        .expect("closing overview")
        .progress(Instant::now());
    assert!(
        mid > 0.2 && mid < 1.0,
        "expected mid-close progress, got {mid}"
    );

    let now = InputTime::now();
    assert!(state.swipe_begin_on_screen_along(Some(output.clone()), Along::Opening));
    state.swipe_update_on_screen(Point::from((0.0, -3.0)), now);
    let caught = state
        .shell
        .overview
        .as_ref()
        .expect("reopened held overview")
        .progress(Instant::now());
    assert!(
        caught >= mid - 0.05,
        "mid-close reopen snapped overview progress from {mid} to {caught}"
    );

    // Letting go on an empty workspace and going Home must keep the closing animation intact.
    state.swipe_end_on_screen(true, now);
    state.overview_let_go(false, 0.0);
    assert!(
        state
            .shell
            .overview
            .as_ref()
            .is_some_and(|overview| !overview.active)
    );
    state.go_home_on(Some(&output));
    assert!(
        state
            .shell
            .overview
            .as_ref()
            .is_some_and(|overview| !overview.active),
        "empty-workspace go_home dropped closing overview animation"
    );
}

#[test]
fn top_edge_touch_swipe_opens_connectivity_shelf_and_preserves_fullscreen_two_step_reveal() {
    use calloop::EventLoop;

    use crate::{
        config::{BackendKind, Config, SettingsSource},
        geometry::Size,
        seat::events::InputTime,
    };

    let mut event_loop = EventLoop::try_new().expect("event loop");
    let config = Config {
        backend: BackendKind::Headless { outputs: 1 },
        output_size: Some(Size::from((800, 600))),
        settings: SettingsSource::Fixed,
        ..Config::default()
    };
    let mut state = State::new(&config, &mut event_loop, false).expect("headless state");
    let actions = state.runtime.shell_actions.intercept();
    let now = InputTime::now();

    // Visible panel: single downward swipe from the top edge opens Connectivity Shelf.
    state.touch_down(1, (400.0, 4.0).into(), now);
    state.touch_frame();
    state.touch_moved(1, (400.0, 40.0).into(), now);
    state.touch_frame();
    state.touch_up(1, now);
    state.touch_frame();
    assert_eq!(
        actions.try_recv().ok().map(|(name, _)| name),
        Some("connectivity-shelf"),
        "top-edge swipe with visible bar must activate connectivity-shelf"
    );

    // Over a lowered fullscreen bar reveal: an immediate second top-edge swipe
    // opens Connectivity Shelf instead of Control Center.
    let output = state.shell.outputs[0].clone();
    state.lower_bar(&output, 1.0);
    state.let_go_of_bar(false);
    assert!(state.shell.bar_lowered(&output, Instant::now()).is_some());

    state.touch_down(2, (400.0, 4.0).into(), now);
    state.touch_frame();
    state.touch_moved(2, (400.0, 40.0).into(), now);
    state.touch_frame();
    state.touch_up(2, now);
    state.touch_frame();
    assert_eq!(
        actions.try_recv().ok().map(|(name, _)| name),
        Some("connectivity-shelf"),
        "second top-edge swipe while fullscreen bar is revealed must activate connectivity-shelf"
    );
}
