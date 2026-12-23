//! Another machine's display on a workspace of its own, after the last of
//! the session's: shown as it opens, with the input while it is, and ended
//! or connected again only by asking the client showing it.

use std::time::Duration;

use crate::support;
use meridian::{
    config::BackendKind,
    control::{
        Fake, KeyAction, PointerAction, Request, Response, Switch, TouchAction, WindowInfo,
        WorkspaceTarget,
    },
    settings::WorkspaceCount,
};
use support::{
    RED, SIZE, Session, Solid, assert_color, close_to,
    heard::{Gesturing, Heard, Pointing, Touching},
    solid::Running,
    stream_workspace::MeridianStreamWorkspaceV1,
    toplevels::{Listed, list},
    wait_until,
};
use wayland_client::{Connection, Proxy};

const ACCENT: [u8; 3] = [0x0F, 0x8B, 0x8D];
const RED_LOST: [u8; 3] = [107, 0, 0];

fn workspaces(session: &Session) -> (usize, usize) {
    match session.request(Request::Workspaces(None)) {
        Response::Workspaces { count, active } => (count, active),
        other => panic!("workspaces: {other:?}"),
    }
}

fn stream(session: &Session) -> (Running, WindowInfo, MeridianStreamWorkspaceV1) {
    let (client, window) = session.open_window(Solid::new("stream", 0xFF0000).streaming("Desk"));
    let Heard::StreamWorkspace(workspace) =
        client.heard().wait_for("the stream workspace", |heard| {
            matches!(heard, Heard::StreamWorkspace(_))
        })
    else {
        unreachable!()
    };
    client.heard().wait_for("its workspace shown", |heard| {
        *heard == Heard::StreamShown(true)
    });
    session.settle();
    (client, window, workspace)
}

fn flush(proxy: &impl Proxy) {
    let backend = proxy.backend().upgrade().expect("the client is connected");
    Connection::from_backend(backend)
        .flush()
        .expect("the request sent");
}

#[test]
fn a_stream_opens_shown_on_a_workspace_after_the_last() {
    let session = Session::start();
    let (_other, other) = session.open_window(Solid::new("other", 0x0000FF).size(300, 200));
    let (count, _) = workspaces(&session);
    let (client, window, _workspace) = stream(&session);
    assert_eq!(workspaces(&session), (count + 1, count + 1));
    assert_eq!(session.window(window.id).workspace as usize, count + 1);
    assert_color(&session.screenshot(), (SIZE.0 / 2, SIZE.1 / 2), RED);

    session.request(Request::Workspaces(Some(1)));
    client.heard().wait_for("its workspace hidden", |heard| {
        *heard == Heard::StreamShown(false)
    });
    // The session's own workspaces come and go ahead of it.
    let (_third, third) = session.open_window(Solid::new("third", 0x0000FF).size(300, 200));
    session.request(Request::MoveToWorkspace {
        window: third.id,
        workspace: meridian::control::WorkspaceTarget::Number(2),
    });
    session.settle();
    assert_eq!(workspaces(&session).0, count + 2);
    assert_eq!(session.window(window.id).workspace as usize, count + 2);
    assert_eq!(session.window(other.id).workspace, 1);
}

#[test]
fn a_stream_is_not_listed_as_an_app_s_window() {
    let session = Session::start();
    let listing = list(session.connect());
    let (_client, _window, _workspace) = stream(&session);
    let _after = session.open(Solid::new("after", 0x0000FF));
    let app = |heard: &Listed| match heard {
        Listed::Toplevel { app_id, .. } => Some(app_id.clone()),
        _ => None,
    };
    listing.heard().wait_for("the window after it", |heard| {
        app(heard).as_deref() == Some("after")
    });
    assert!(
        !listing
            .heard()
            .heard()
            .iter()
            .any(|heard| app(heard).as_deref() == Some("stream"))
    );
}

#[test]
fn a_window_opening_over_a_stream_goes_to_the_workspace_shown_before() {
    let session = Session::start();
    let (_client, window, _workspace) = stream(&session);
    let (_other, other) = session.open_window(Solid::new("other", 0x0000FF).size(300, 200));
    assert_eq!(session.window(other.id).workspace, 1);
    assert_ne!(session.window(window.id).workspace, 1);
}

#[test]
fn closing_a_stream_asks_its_client_and_leaves_it_open() {
    let session = Session::start();
    let (client, window, _workspace) = stream(&session);
    session.request(Request::Close(window.id));
    client.heard().wait_for("the ask to disconnect", |heard| {
        *heard == Heard::DisconnectAsked
    });
    session.settle();
    assert!(
        session
            .windows()
            .iter()
            .any(|listed| listed.id == window.id)
    );
}

#[test]
fn a_stream_thrown_down_in_the_overview_asks_its_client() {
    let session = Session::start();
    let (client, window, _workspace) = stream(&session);
    // Super goes to the other machine; the way out opens the overview.
    session.key("Super_L", KeyAction::Tap);
    session.settle();
    assert!(!overview_active(&session));
    session.chord(&["Super_L", "Insert"]);
    wait_until(|| overview_active(&session), "the overview open");
    session.settle();
    let card = session.window(window.id);
    let middle = (SIZE.0 / 2, SIZE.1 / 2);
    session.drag(middle, (middle.0, SIZE.1 - 2));
    client.heard().wait_for("the ask to disconnect", |heard| {
        *heard == Heard::DisconnectAsked
    });
    session.settle();
    assert_eq!(session.window(window.id).workspace, card.workspace);
}

fn lost(session: &Session, workspace: &MeridianStreamWorkspaceV1) -> ((i32, i32), (i32, i32)) {
    workspace.set_lost(
        "Desk cannot be reached".to_owned(),
        "Close".to_owned(),
        "Connect".to_owned(),
    );
    flush(workspace);
    wait_until(
        || close_to(session.screenshot().pixel(8, 8), RED_LOST),
        "the picture darkened",
    );
    let shot = &session.screenshot();
    let accent = |y| (0..SIZE.0).filter(move |&x| close_to(shot.pixel(x, y), ACCENT));
    let rows: Vec<i32> = (0..SIZE.1)
        .filter(|&y| accent(y).next().is_some())
        .collect();
    let (Some(&top), Some(&bottom)) = (rows.first(), rows.last()) else {
        panic!("no button in the accent");
    };
    assert!(top > SIZE.1 / 2 - 40, "the button at {top}");
    let y = i32::midpoint(top, bottom);
    let (Some(left), Some(right)) = (accent(y).next(), accent(y).next_back()) else {
        unreachable!()
    };
    // Left of it, past its edge and the darkened room between them.
    let darkened = |x: &i32| close_to(shot.pixel(*x, y), RED_LOST);
    let mut leftward = (0..left).rev().skip_while(|x| !darkened(x));
    let Some(close_right) = leftward.find(|x| !darkened(x)) else {
        panic!("no button left of the one in the accent");
    };
    let close_left = (0..close_right)
        .rev()
        .find(darkened)
        .expect("the darkened picture left of the buttons");
    // Wider than a letter, and in neither the accent nor the picture.
    assert!(close_right - close_left > 40, "{close_left}..{close_right}");
    let plain = shot.pixel(close_left + 8, y);
    assert!(
        !close_to(plain, ACCENT) && !close_to(plain, RED_LOST),
        "the button closing it is {plain:?}"
    );
    (
        (i32::midpoint(close_left, close_right), y),
        (i32::midpoint(left, right), y),
    )
}

#[test]
fn a_lost_stream_is_darkened_and_its_button_in_the_accent_asks_to_connect() {
    let session = Session::start();
    let (client, _window, workspace) = stream(&session);
    let (_, connect) = lost(&session, &workspace);
    let mark = client.heard().mark();
    session.click(connect.0, connect.1);
    client
        .heard()
        .wait_since(mark, "the ask to connect", |heard| {
            *heard == Heard::ConnectAsked
        });

    workspace.set_connected();
    flush(&workspace);
    wait_until(
        || close_to(session.screenshot().pixel(8, 8), [0xFF, 0, 0]),
        "the picture bright again",
    );
}

#[test]
fn a_lost_stream_s_close_button_ends_it() {
    let session = Session::start();
    let (client, _window, workspace) = stream(&session);
    let (close, _) = lost(&session, &workspace);
    let mark = client.heard().mark();
    session.click(close.0, close.1);
    client
        .heard()
        .wait_since(mark, "the stream ended", |heard| *heard == Heard::Ended);
    assert!(
        !client.heard().heard()[mark..].contains(&Heard::ConnectAsked),
        "asked to connect as well"
    );
}

#[test]
fn the_way_out_by_the_keyboard_leaves_a_lost_stream_too() {
    let session = Session::start();
    let (_client, _window, workspace) = stream(&session);
    lost(&session, &workspace);
    session.chord(&["Super_L", "Escape"]);
    wait_until(|| overview_active(&session), "the overview open");
}

#[test]
fn five_fingers_up_a_stream_open_the_overview() {
    let session = Session::start();
    session.request(Request::Fake(Fake::Touchscreen(true)));
    let (_client, _window, _workspace) = stream(&session);
    swipe_five(&session, (0.0, -40.0));
    wait_until(|| overview_active(&session), "the overview open");
}

#[test]
fn five_fingers_up_a_lost_stream_open_the_overview_too() {
    let session = Session::start();
    session.request(Request::Fake(Fake::Touchscreen(true)));
    let (_client, _window, workspace) = stream(&session);
    lost(&session, &workspace);
    swipe_five(&session, (0.0, -40.0));
    wait_until(|| overview_active(&session), "the overview open");
}

fn swipe_five(session: &Session, (dx, dy): (f64, f64)) {
    let at = |finger: u32, step: u32| {
        (
            200.0 + 60.0 * f64::from(finger) + dx * f64::from(step),
            500.0 + dy * f64::from(step),
        )
    };
    for finger in 0..5 {
        let (x, y) = at(finger, 0);
        session.request(Request::Touch(TouchAction::Down { finger, x, y }));
    }
    for step in 1..=10 {
        for finger in 0..5 {
            let (x, y) = at(finger, step);
            session.request(Request::Touch(TouchAction::Move { finger, x, y }));
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    for finger in 0..5 {
        session.request(Request::Touch(TouchAction::Up { finger }));
    }
}

#[test]
fn super_with_the_wheel_over_a_stream_goes_to_the_other_machine() {
    let session = Session::start();
    let (client, _window, _workspace) = stream(&session);
    let shown = workspaces(&session);
    let mark = client.heard().mark();
    session.key("Super_L", KeyAction::Press);
    session.request(Request::Pointer(PointerAction::Scroll {
        dx: 0.0,
        dy: -120.0,
    }));
    session.key("Super_L", KeyAction::Release);
    client.heard().wait_since(mark, "the wheel", |heard| {
        matches!(heard, Heard::Pointer(Pointing::Axis { vertical: true, .. }))
    });
    session.settle();
    assert_eq!(workspaces(&session), shown);
}

#[test]
fn five_fingers_across_a_stream_go_to_the_workspace_before_it() {
    let session = Session::start();
    session.request(Request::Fake(Fake::Touchscreen(true)));
    let (client, _window, _workspace) = stream(&session);
    let mark = client.heard().mark();
    let (count, shown) = workspaces(&session);
    swipe_five(&session, (50.0, 0.0));
    wait_until(
        || workspaces(&session) == (count, shown - 1),
        "the workspace before shown",
    );
    session.settle();
    let leaked: Vec<_> = client
        .heard()
        .heard()
        .into_iter()
        .skip(mark)
        .filter(|heard| matches!(heard, Heard::Touch(_)))
        .collect();
    assert!(leaked.is_empty(), "five-finger swipe leaked: {leaked:?}");
    assert!(!overview_active(&session));
}

#[test]
fn super_and_control_with_the_wheel_leave_a_stream() {
    let session = Session::start();
    let (_client, _window, _workspace) = stream(&session);
    let (count, shown) = workspaces(&session);
    session.key("Super_L", KeyAction::Press);
    session.key("Control_L", KeyAction::Press);
    session.request(Request::Pointer(PointerAction::Scroll {
        dx: 0.0,
        dy: -120.0,
    }));
    session.key("Control_L", KeyAction::Release);
    session.key("Super_L", KeyAction::Release);
    wait_until(
        || workspaces(&session) == (count, shown - 1),
        "the workspace before shown",
    );
}

#[test]
fn a_stream_given_up_leaves_its_window_on_the_session_s_workspace() {
    let session = Session::start();
    let (_client, window, workspace) = stream(&session);
    workspace.destroy();
    flush(&workspace);
    wait_until(
        || session.window(window.id).workspace == 1,
        "the window on the first workspace",
    );
    // An empty one after it, as after any window.
    assert_eq!(workspaces(&session), (2, 1));
    session.settle();
    assert_color(&session.screenshot(), (SIZE.0 / 2, SIZE.1 / 2), RED);
}

#[test]
fn a_stream_s_card_shows_nothing_of_what_is_under_it() {
    let session = Session::start();
    let _stream = stream(&session);
    session.chord(&["Super_L", "Insert"]);
    wait_until(|| overview_active(&session), "the overview open");
    session.settle();
    let shot = session.screenshot();
    let x = SIZE.0 / 2;
    let edge = (0..SIZE.1 / 2)
        .rev()
        .find(|&y| shot.pixel(x, y) != RED)
        .expect("the top of the picture");
    let ring = (0..edge)
        .rev()
        .find(|&y| close_to(shot.pixel(x, y), ACCENT))
        .expect("the ring over the picture");
    let backdrop = shot.pixel(x, ring - 4);
    // No shadow between the ring and the picture, and the picture's edge
    // mixed with the backdrop alone, as far as it covers its pixel.
    for y in ring + 1..edge {
        assert_eq!(
            shot.pixel(x, y),
            backdrop,
            "between the ring and the picture at {y}"
        );
    }
    let [red, green, _] = shot.pixel(x, edge);
    let backdrop_share = f64::from(green) / f64::from(backdrop[1]);
    let expected_red = 255.0 * (1.0 - backdrop_share) + f64::from(backdrop[0]) * backdrop_share;
    assert!(
        (f64::from(red) - expected_red).abs() < 12.0,
        "the edge at {edge} is {red}, {green} (expected red near {expected_red:.1} over {backdrop:?})"
    );
}

fn overview_active(session: &Session) -> bool {
    match session.request(Request::Overview(None)) {
        Response::Overview { active, .. } => active,
        other => panic!("overview: {other:?}"),
    }
}

const CLOSE: [u8; 3] = [235, 235, 235];

#[test]
fn a_stream_s_button_ending_it_shows_while_the_pointer_is_over_its_picture() {
    let session = Session::configured(|config| config.desktop.look.dark = true);
    let _stream = stream(&session);
    session.chord(&["Super_L", "Insert"]);
    wait_until(|| overview_active(&session), "the overview open");
    session.settle();
    // Its picture in the strip, red as the stream is.
    let shot = session.screenshot();
    let red: Vec<(i32, i32)> = (0..SIZE.0)
        .flat_map(|x| (0..110).map(move |y| (x, y)))
        .filter(|&(x, y)| shot.pixel(x, y) == RED)
        .collect();
    let right = red.iter().map(|&(x, _)| x).max().expect("its picture");
    let top = red.iter().map(|&(_, y)| y).min().expect("its picture");
    let (left, bottom) = (red[0].0, red.iter().map(|&(_, y)| y).max().unwrap());
    // Under the cross in the middle of the button.
    let button = (right + 4, top + 3);
    let pointer_to = |(x, y): (i32, i32)| {
        session.request(Request::Pointer(meridian::control::PointerAction::MoveTo {
            x: f64::from(x),
            y: f64::from(y),
        }));
        session.settle();
    };
    assert!(
        !close_to(shot.pixel(button.0, button.1), CLOSE),
        "shown at first"
    );
    pointer_to((i32::midpoint(left, right), i32::midpoint(top, bottom)));
    assert_color(&session.screenshot(), button, CLOSE);
    pointer_to((SIZE.0 / 2, SIZE.1 / 2));
    let shot = session.screenshot();
    assert!(
        !close_to(shot.pixel(button.0, button.1), CLOSE),
        "shown away from it"
    );
}

const DOCK_HEIGHT: i32 = 100;

#[test]
fn a_stream_s_chip_stays_above_the_dock() {
    let session = Session::start();
    let dock = session.open(Solid::new("dock", 0x3060C0).size(300, DOCK_HEIGHT).layered(
        support::solid::Layered {
            anchor: wayland_protocols_wlr::layer_shell::v1::client::zwlr_layer_surface_v1::Anchor::Bottom,
            ..support::solid::Layered::default()
        },
    ));
    dock.heard()
        .wait_for("the dock drawn", |heard| *heard == Heard::Drawn);
    session.request(Request::DockReach(DOCK_HEIGHT));
    let _stream = stream(&session);
    session.chord(&["Super_L", "Insert"]);
    wait_until(|| overview_active(&session), "the overview open");
    session.settle();
    let shot = session.screenshot();
    let (x, above) = (SIZE.0 / 2 - 30, SIZE.1 - DOCK_HEIGHT - 1);
    let backdrop = shot.pixel(x, above);
    let chip = backdrop.map(|channel| (f64::from(channel) * 0.4).round() as u8);
    assert!(
        (0..above).any(|y| close_to(shot.pixel(x, y), chip)),
        "no chip over the dock"
    );
    assert_eq!(
        shot.pixel(x, above),
        shot.pixel(x + 200, above),
        "the chip reaches the dock"
    );
}

const END: [u8; 3] = [217, 51, 51];

fn thrown(session: &Session) -> (Running, (i32, i32), (i32, i32)) {
    let (client, _window, workspace) = stream(session);
    workspace.set_end_question(
        "Disconnect from Desk?".to_owned(),
        "Cancel".to_owned(),
        "Disconnect".to_owned(),
    );
    flush(&workspace);
    session.chord(&["Super_L", "Insert"]);
    wait_until(|| overview_active(session), "the overview open");
    session.settle();
    let middle = (SIZE.0 / 2, SIZE.1 / 2);
    session.drag(middle, (middle.0, SIZE.1 - 2));
    wait_until(
        || session.screenshot().pixel(middle.0, middle.1) != RED,
        "the card away",
    );
    session.settle();
    let shot = session.screenshot();
    let found: Vec<(i32, i32)> = (0..SIZE.0)
        .flat_map(|x| (130..SIZE.1).map(move |y| (x, y)))
        .filter(|&(x, y)| close_to(shot.pixel(x, y), END))
        .collect();
    let (xs, ys): (Vec<i32>, Vec<i32>) = found.into_iter().unzip();
    let span = |all: &[i32]| {
        let ends = (all.iter().min().copied(), all.iter().max().copied());
        let (Some(least), Some(most)) = ends else {
            panic!("no button");
        };
        (least, most)
    };
    let ((left, right), (top, bottom)) = (span(&xs), span(&ys));
    let y = i32::midpoint(top, bottom);
    let backdrop = shot.pixel(0, y);
    let keep_color = backdrop.map(|channel| (f64::from(channel) * 0.88).round() as u8);
    // The button keeping it is beside it, on its left.
    let keep: Vec<i32> = (0..left)
        .filter(|&x| close_to(shot.pixel(x, y), keep_color))
        .collect();
    let keep = span(&keep);
    (
        client,
        (i32::midpoint(keep.0, keep.1), y),
        (i32::midpoint(left, right), y),
    )
}

#[test]
fn a_stream_s_card_thrown_down_asks_in_its_place_and_comes_back_kept() {
    let session = Session::start();
    let (client, keep, _end) = thrown(&session);
    let mark = client.heard().mark();
    session.click(keep.0, keep.1);
    wait_until(
        || session.screenshot().pixel(SIZE.0 / 2, SIZE.1 / 2) == RED,
        "the card back",
    );
    session.settle();
    assert!(
        !client
            .heard()
            .heard()
            .iter()
            .skip(mark)
            .any(|heard| matches!(heard, Heard::DisconnectAsked | Heard::Ended)),
        "the stream ended"
    );
}

#[test]
fn a_stream_ended_in_its_card_s_place_tells_its_client() {
    let session = Session::start();
    let (client, _keep, end) = thrown(&session);
    let mark = client.heard().mark();
    session.click(end.0, end.1);
    client
        .heard()
        .wait_since(mark, "the stream ended", |heard| *heard == Heard::Ended);
}

#[test]
fn staggered_five_finger_swipe_leaks_no_touch_to_stream() {
    let session = Session::start();
    session.request(Request::Fake(Fake::Touchscreen(true)));
    let (client, _window, _workspace) = stream(&session);
    let mark = client.heard().mark();
    let (count, shown) = workspaces(&session);
    for finger in 0..5 {
        session.request(Request::Touch(TouchAction::Down {
            finger,
            x: 200.0 + 60.0 * f64::from(finger),
            y: 500.0,
        }));
        if finger < 4 {
            std::thread::sleep(Duration::from_millis(25));
        }
    }
    for step in 1..=10 {
        for finger in 0..5 {
            session.request(Request::Touch(TouchAction::Move {
                finger,
                x: 200.0 + 60.0 * f64::from(finger) + 50.0 * f64::from(step),
                y: 500.0,
            }));
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    for finger in 0..5 {
        session.request(Request::Touch(TouchAction::Up { finger }));
    }
    wait_until(
        || workspaces(&session) == (count, shown - 1),
        "the workspace before shown",
    );
    session.settle();
    let leaked: Vec<_> = client
        .heard()
        .heard()
        .into_iter()
        .skip(mark)
        .filter(|heard| matches!(heard, Heard::Touch(_)))
        .collect();
    assert!(
        leaked.is_empty(),
        "staggered five-finger swipe leaked: {leaked:?}"
    );
}

#[test]
fn slow_staggered_five_finger_swipe_cancels_delivered_stream_touches() {
    let session = Session::start();
    session.request(Request::Fake(Fake::Touchscreen(true)));
    let (client, _window, _workspace) = stream(&session);
    let (count, shown) = workspaces(&session);
    session.request(Request::Touch(TouchAction::Down {
        finger: 0,
        x: 200.0,
        y: 500.0,
    }));
    std::thread::sleep(Duration::from_millis(180));
    for finger in 1..5 {
        session.request(Request::Touch(TouchAction::Down {
            finger,
            x: 200.0 + 60.0 * f64::from(finger),
            y: 500.0,
        }));
    }
    for step in 1..=10 {
        for finger in 0..5 {
            session.request(Request::Touch(TouchAction::Move {
                finger,
                x: 200.0 + 60.0 * f64::from(finger) + 50.0 * f64::from(step),
                y: 500.0,
            }));
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    for finger in 0..5 {
        session.request(Request::Touch(TouchAction::Up { finger }));
    }
    wait_until(
        || workspaces(&session) == (count, shown - 1),
        "the workspace before shown",
    );
    client.heard().wait_for("the touches cancelled", |heard| {
        *heard == Heard::Touch(Touching::Cancel)
    });
}

#[test]
fn five_finger_settling_spread_over_stream_does_not_exit_fullscreen() {
    let session = Session::start();
    session.request(Request::Fake(Fake::Touchscreen(true)));
    let (_client, window, _workspace) = stream(&session);
    session.fullscreen(window.id, meridian::control::Switch::On);
    session.settle();
    assert!(session.window(window.id).fullscreen);

    let center = (480.0, 320.0);
    let offsets = [
        (-80.0, 20.0),
        (-40.0, -40.0),
        (0.0, -50.0),
        (40.0, -40.0),
        (80.0, 10.0),
    ];
    for (finger, &(dx, dy)) in offsets.iter().enumerate() {
        session.request(Request::Touch(TouchAction::Down {
            finger: finger as u32,
            x: center.0 + dx,
            y: center.1 + dy,
        }));
    }
    // Hand settling pulls thumb and pinky inward before lifting or swiping.
    for step in 1..=6 {
        let scale = 1.0 - 0.08 * f64::from(step);
        for (finger, &(dx, dy)) in offsets.iter().enumerate() {
            session.request(Request::Touch(TouchAction::Move {
                finger: finger as u32,
                x: center.0 + dx * scale,
                y: center.1 + dy * scale,
            }));
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    for finger in 0..5 {
        session.request(Request::Touch(TouchAction::Up { finger }));
    }
    session.settle();
    assert!(
        session.window(window.id).fullscreen,
        "five-finger settling over stream exited fullscreen"
    );
}

fn stream_gestures_since(client: &Running, mark: usize) -> Vec<Gesturing> {
    client
        .heard()
        .heard()
        .split_off(mark)
        .into_iter()
        .filter_map(|heard| match heard {
            Heard::Gesture(gesture) => Some(gesture),
            _ => None,
        })
        .collect()
}

#[test]
fn touchpad_three_and_four_finger_gestures_reach_active_stream() {
    let session = Session::start();
    let (client, window) = session.open_window(
        Solid::new("stream", 0xFF0000)
            .streaming("Desk")
            .hearing_gestures(),
    );
    client.heard().wait_for("its workspace shown", |heard| {
        *heard == Heard::StreamShown(true)
    });
    session.fullscreen(window.id, meridian::control::Switch::On);
    session.request(Request::Pointer(PointerAction::MoveTo {
        x: f64::from(SIZE.0 / 2),
        y: f64::from(SIZE.1 / 2),
    }));
    session.settle();
    let (shown, mark) = (workspaces(&session), client.heard().mark());

    for action in [
        PointerAction::Swipe {
            fingers: 3,
            dx: 200.0,
            dy: 0.0,
        },
        PointerAction::Swipe {
            fingers: 4,
            dx: 120.0,
            dy: 0.0,
        },
        PointerAction::Pinch {
            fingers: 3,
            scale: 0.5,
            rotation: 0.0,
        },
    ] {
        session.request(Request::Pointer(action));
    }
    client
        .heard()
        .wait_since(mark, "three-finger pinch end", |heard| {
            *heard == Heard::Gesture(Gesturing::PinchEnd { cancelled: false })
        });
    session.settle();

    let gestures = stream_gestures_since(&client, mark);
    assert!(gestures.contains(&Gesturing::SwipeBegin { fingers: 3 }));
    assert!(gestures.contains(&Gesturing::SwipeBegin { fingers: 4 }));
    assert!(gestures.contains(&Gesturing::PinchBegin { fingers: 3 }));
    assert_eq!(workspaces(&session), shown);
    assert!(session.window(window.id).fullscreen && !overview_active(&session));

    session.request(Request::Pointer(PointerAction::Swipe {
        fingers: 5,
        dx: 0.0,
        dy: -240.0,
    }));
    wait_until(
        || overview_active(&session),
        "five-finger swipe opens overview",
    );
}

#[test]
fn three_fingers_reach_active_stream_even_when_other_output_has_focus() {
    let session = Session::configured(|config| {
        config.backend = BackendKind::Headless { outputs: 2 };
    });
    session.request(Request::Fake(Fake::Touchscreen(true)));
    let (stream_client, _stream_win, _workspace) = stream(&session);

    // Focus a regular window on the second output while the first still shows the stream.
    session.request(Request::Pointer(PointerAction::MoveTo {
        x: f64::from(SIZE.0 + SIZE.0 / 2),
        y: f64::from(SIZE.1 / 2),
    }));
    let (_other, other_win) = session.open_window(Solid::new("other", 0x0000FF).size(300, 200));
    session.focus(other_win.id);
    session.settle();

    let mark = stream_client.heard().mark();
    for finger in 0..3 {
        session.request(Request::Touch(TouchAction::Down {
            finger,
            x: 200.0 + 60.0 * f64::from(finger),
            y: 300.0,
        }));
    }
    for step in 1..=6 {
        for finger in 0..3 {
            session.request(Request::Touch(TouchAction::Move {
                finger,
                x: 200.0 + 60.0 * f64::from(finger),
                y: 300.0 - 30.0 * f64::from(step),
            }));
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    for finger in 0..3 {
        session.request(Request::Touch(TouchAction::Up { finger }));
    }
    session.settle();

    assert!(
        !overview_active(&session),
        "three fingers on stream output opened overview when other output had keyboard focus"
    );
    stream_client
        .heard()
        .wait_since(mark, "three-finger touch on stream", |heard| {
            matches!(heard, Heard::Touch(Touching::Down { .. }))
        });
}

#[test]
fn touchpad_three_finger_swipe_reaches_stream_after_touch_hides_pointer() {
    let session = Session::start();
    session.request(Request::Fake(Fake::Touchscreen(true)));
    let (client, window) = session.open_window(
        Solid::new("stream", 0xFF0000)
            .streaming("Desk")
            .hearing_gestures(),
    );
    client.heard().wait_for("its workspace shown", |heard| {
        *heard == Heard::StreamShown(true)
    });
    session.fullscreen(window.id, meridian::control::Switch::On);
    session.request(Request::Pointer(PointerAction::MoveTo {
        x: f64::from(SIZE.0 / 2),
        y: f64::from(SIZE.1 / 2),
    }));
    session.settle();

    // A touch tap puts the pointer away and clears pointer focus.
    session.request(Request::Touch(TouchAction::Down {
        finger: 1,
        x: f64::from(SIZE.0 / 2),
        y: f64::from(SIZE.1 / 2),
    }));
    session.request(Request::Touch(TouchAction::Up { finger: 1 }));
    session.settle();

    let mark = client.heard().mark();
    session.request(Request::Pointer(PointerAction::Swipe {
        fingers: 3,
        dx: 200.0,
        dy: 0.0,
    }));
    client
        .heard()
        .wait_since(mark, "three-finger swipe end after touch", |heard| {
            *heard == Heard::Gesture(Gesturing::SwipeEnd { cancelled: false })
        });
    let gestures = stream_gestures_since(&client, mark);
    assert!(
        gestures.contains(&Gesturing::SwipeBegin { fingers: 3 }),
        "touchpad gesture dropped after touch hid pointer: {gestures:?}"
    );
}

#[test]
fn stream_overview_chip_and_close_button_use_glass_when_enabled() {
    let run = |dark: bool, glass: bool| {
        let session = Session::configured(|config| {
            config.desktop.look.dark = dark;
            config.desktop.glass = glass;
        });
        let _stream = stream(&session);
        session.chord(&["Super_L", "Insert"]);
        wait_until(|| overview_active(&session), "overview open");
        session.settle();
        let shot = session.screenshot();
        let red: Vec<(i32, i32)> = (0..SIZE.0)
            .flat_map(|x| (0..110).map(move |y| (x, y)))
            .filter(|&(x, y)| shot.pixel(x, y) == RED)
            .collect();
        let right = red.iter().map(|&(x, _)| x).max().expect("strip thumb");
        let top = red.iter().map(|&(_, y)| y).min().expect("strip thumb");
        let (left, bottom) = (red[0].0, red.iter().map(|&(_, y)| y).max().unwrap());
        session.request(Request::Pointer(PointerAction::MoveTo {
            x: f64::from(i32::midpoint(left, right)),
            y: f64::from(i32::midpoint(top, bottom)),
        }));
        session.settle();
        let hovered = session.screenshot();
        let close_px = hovered.pixel(right + 4, top + 3);
        let chip_y = (SIZE.1 / 2..SIZE.1)
            .find(|&y| hovered.pixel(SIZE.0 / 2, y) != RED)
            .expect("below card")
            + 24;
        let chip_px = hovered.pixel(SIZE.0 / 2, chip_y.min(SIZE.1 - 1));
        (close_px, chip_px)
    };

    let (plain_close, _) = run(true, false);
    let (dark_glass_close, dark_glass_chip) = run(true, true);
    let (light_glass_close, light_glass_chip) = run(false, true);

    assert!(
        close_to(plain_close, CLOSE),
        "glass-off close stays solid gray: {plain_close:?}"
    );
    assert!(
        !close_to(dark_glass_close, CLOSE),
        "dark glass stream close button must replace solid gray: {dark_glass_close:?}"
    );
    assert!(
        dark_glass_close[0] < light_glass_close[0],
        "dark glass close button should be darker than light glass: dark={dark_glass_close:?}, light={light_glass_close:?}"
    );
    assert!(
        dark_glass_chip != light_glass_chip,
        "stream chip should adapt between dark and light glass: dark={dark_glass_chip:?}, light={light_glass_chip:?}"
    );
}

#[test]
fn stream_isolation_for_sticky_scratchpad_and_window_moves() {
    let session = Session::configured(|config| {
        config.desktop.workspaces = WorkspaceCount::Fixed(2);
    });
    let (_stays, _stays_win) = session.open_window(Solid::new("stays", 0x00FF00).size(300, 200));
    let (_other, other) = session.open_window(Solid::new("other", 0x0000FF).size(300, 200));
    let (stream_client, stream_win, stream_ws) = stream(&session);
    assert_eq!(workspaces(&session), (3, 3));
    assert_eq!(session.window(stream_win.id).workspace, 3);

    // Direct CLI/control moves onto a stream or out of a stream fail with an error.
    let ask = |request| session.ask(request).recv().expect("control reply");
    assert!(matches!(
        ask(Request::MoveToWorkspace {
            window: other.id,
            workspace: WorkspaceTarget::Number(3),
        }),
        Response::Error(_)
    ));
    assert_eq!(session.window(other.id).workspace, 1);
    assert!(matches!(
        ask(Request::MoveToWorkspace {
            window: stream_win.id,
            workspace: WorkspaceTarget::Number(1),
        }),
        Response::Error(_)
    ));
    assert_eq!(session.window(stream_win.id).workspace, 3);

    // Stream windows cannot be made sticky.
    session.request(Request::Sticky(stream_win.id, Switch::On));
    session.settle();
    assert!(!session.window(stream_win.id).sticky);

    // Move shortcuts target ordinary workspaces only and never push onto a stream.
    session.request(Request::Workspaces(Some(1)));
    session.focus(other.id);
    session.settle();
    session.chord(&["Super_L", "Shift_L", "End"]);
    session.settle();
    assert_eq!(session.window(other.id).workspace, 2);
    assert_eq!(workspaces(&session), (3, 2));

    let mark = stream_client.heard().mark();
    session.chord(&["Super_L", "Shift_L", "Page_Down"]);
    session.settle();
    assert_eq!(session.window(other.id).workspace, 2);
    assert_eq!(workspaces(&session), (3, 2));
    assert!(
        !stream_client.heard().heard()[mark..].contains(&Heard::StreamShown(true)),
        "moving past the last ordinary workspace switched onto the stream"
    );

    // Un-sticking an ordinary window while viewing a stream returns it to an ordinary workspace.
    session.request(Request::Sticky(other.id, Switch::On));
    session.request(Request::Workspaces(Some(3)));
    session.settle();
    session.request(Request::Sticky(other.id, Switch::Off));
    session.settle();
    let unstuck = session.window(other.id);
    assert!(!unstuck.sticky);
    assert!(
        unstuck.workspace >= 1 && unstuck.workspace <= 2,
        "unstuck window landed on stream workspace: {unstuck:?}"
    );

    // Moving a stream window into the scratchpad is rejected.
    lost(&session, &stream_ws);
    session.chord(&["Super_L", "Shift_L", "grave"]);
    session.settle();
    assert_eq!(session.window(stream_win.id).workspace, 3);
}

fn stream_strip_thumb(session: &Session) -> (i32, i32) {
    let shot = session.screenshot();
    let ring: Vec<(i32, i32)> = (0..SIZE.0)
        .flat_map(|x| (0..115).map(move |y| (x, y)))
        .filter(|&(x, y)| close_to(shot.pixel(x, y), ACCENT))
        .collect();
    let left = ring.iter().map(|&(x, _)| x).min().expect("stream thumb");
    let right = ring.iter().map(|&(x, _)| x).max().expect("stream thumb");
    let top = ring.iter().map(|&(_, y)| y).min().expect("stream thumb");
    let bottom = ring.iter().map(|&(_, y)| y).max().expect("stream thumb");
    (i32::midpoint(left, right), i32::midpoint(top, bottom))
}

#[test]
fn sticky_window_hides_on_stream_workspace_and_is_excluded_from_stream_overview_card() {
    let session = Session::start();
    // Anchor keeps workspace 1 occupied (and trailing workspace 2 alive) once `blue` becomes sticky.
    let (_anchor, anchor) = session.open_window(Solid::new("anchor", 0x00FF00).size(100, 100));
    session.move_window(anchor.id, 600, 400);
    let (blue_client, blue) = session.open_window(
        Solid::new("sticky", 0x0000FF)
            .size(300, 200)
            .hearing_pointer(),
    );
    session.move_window(blue.id, 100, 100);
    session.request(Request::Sticky(blue.id, Switch::On));
    session.settle();
    let blue = session.window(blue.id);
    let blue_rgb = [0x00, 0x00, 0xFF];
    assert_color(&session.screenshot(), blue.center(), blue_rgb);

    // Visible on ordinary workspace 2.
    session.request(Request::Workspaces(Some(2)));
    session.settle();
    assert_color(&session.screenshot(), blue.center(), blue_rgb);

    // Hidden while viewing a stream workspace, and clicks pass through to the stream.
    let (_stream_client, _stream_win, _stream_ws) = stream(&session);
    assert_color(&session.screenshot(), blue.center(), RED);
    let mark = blue_client.heard().mark();
    let (cx, cy) = blue.center();
    session.click(cx, cy);
    session.settle();
    assert!(
        !blue_client.heard().heard()[mark..]
            .iter()
            .any(|heard| matches!(heard, Heard::Pointer(Pointing::Button { .. }))),
        "hidden sticky window received pointer input on stream workspace"
    );

    // Excluded from the stream card in Overview.
    session.chord(&["Super_L", "Insert"]);
    wait_until(|| overview_active(&session), "overview open");
    session.settle();
    let places = match session.request(Request::Overview(None)) {
        Response::Overview { places, .. } => places,
        other => panic!("overview: {other:?}"),
    };
    assert!(
        places.iter().all(|place| place.id != blue.id),
        "sticky window appeared on stream overview card: {places:?}"
    );
    session.key("Escape", KeyAction::Tap);
    wait_until(|| !overview_active(&session), "overview closed");

    // Reappears on ordinary workspaces.
    session.request(Request::Workspaces(Some(1)));
    session.settle();
    assert_color(&session.screenshot(), blue.center(), blue_rgb);
}

#[test]
fn selecting_stream_in_overview_defers_stream_shown_until_overview_closes() {
    let session = Session::start();
    let (_other, _) = session.open_window(Solid::new("other", 0x0000FF).size(300, 200));
    let (client, _window, _workspace) = stream(&session);
    assert_eq!(workspaces(&session), (3, 3));

    session.request(Request::Workspaces(Some(1)));
    client.heard().wait_for("its workspace hidden", |heard| {
        *heard == Heard::StreamShown(false)
    });
    session.settle();

    let mark = client.heard().mark();
    session.chord(&["Super_L", "s"]);
    wait_until(|| overview_active(&session), "overview open");
    session.settle();

    // Click the stream's accented thumbnail in the overview strip.
    let thumb = stream_strip_thumb(&session);
    session.click(thumb.0, thumb.1);
    wait_until(
        || workspaces(&session).1 == 3,
        "stream selected in overview",
    );
    session.settle();
    assert!(overview_active(&session));
    assert!(
        !client.heard().heard()[mark..].contains(&Heard::StreamShown(true)),
        "StreamShown(true) fired while overview was still open"
    );

    session.key("Escape", KeyAction::Tap);
    wait_until(|| !overview_active(&session), "overview closed");
    client
        .heard()
        .wait_since(mark, "StreamShown(true) after closing overview", |heard| {
            *heard == Heard::StreamShown(true)
        });
}

#[test]
fn lost_stream_suspends_shortcut_inhibition_and_accepts_three_and_five_finger_swipes() {
    let session = Session::start();
    let (_other, _) = session.open_window(Solid::new("other", 0x0000FF).size(300, 200));
    let (client, _window, workspace) = stream(&session);
    client
        .heard()
        .wait_for("shortcuts inhibited on live stream", |heard| {
            *heard == Heard::ShortcutsInhibited(true)
        });

    let mark = client.heard().mark();
    lost(&session, &workspace);
    client
        .heard()
        .wait_since(mark, "shortcuts uninhibited while lost", |heard| {
            *heard == Heard::ShortcutsInhibited(false)
        });

    // Standard desktop shortcuts work without pressing Super+Escape first.
    session.chord(&["Super_L", "s"]);
    wait_until(|| overview_active(&session), "Super+S opens overview");
    session.key("Escape", KeyAction::Tap);
    wait_until(|| !overview_active(&session), "Escape closes overview");

    // Three-finger touchpad swipe leaves the lost stream.
    let (count, shown) = workspaces(&session);
    session.request(Request::Pointer(PointerAction::Swipe {
        fingers: 3,
        dx: 600.0,
        dy: 0.0,
    }));
    wait_until(
        || workspaces(&session) == (count, shown - 1),
        "three-finger swipe leaves lost stream",
    );

    // Five-finger touchpad swipe also works while lost.
    session.request(Request::Workspaces(Some(shown)));
    session.settle();
    session.request(Request::Pointer(PointerAction::Swipe {
        fingers: 5,
        dx: 0.0,
        dy: -240.0,
    }));
    wait_until(
        || overview_active(&session),
        "five-finger swipe opens overview on lost stream",
    );
    session.key("Escape", KeyAction::Tap);
    wait_until(|| !overview_active(&session), "overview closed");

    // Reconnecting restores shortcut inhibition.
    let reconnect_mark = client.heard().mark();
    workspace.set_connected();
    flush(&workspace);
    client.heard().wait_since(
        reconnect_mark,
        "shortcuts re-inhibited after reconnect",
        |heard| *heard == Heard::ShortcutsInhibited(true),
    );
}

#[test]
fn overview_drag_of_ordinary_window_cannot_drop_onto_stream_workspace() {
    let session = Session::start();
    let (_other, other) = session.open_window(Solid::new("other", 0x0000FF).size(300, 200));
    let (_stream_client, stream_win, _stream_ws) = stream(&session);
    session.request(Request::Workspaces(Some(1)));
    session.settle();

    session.chord(&["Super_L", "s"]);
    wait_until(|| overview_active(&session), "overview open");
    session.settle();

    let places = match session.request(Request::Overview(None)) {
        Response::Overview { places, .. } => places,
        other => panic!("overview: {other:?}"),
    };
    let card = places
        .iter()
        .find(|place| place.id == other.id)
        .expect("ordinary window place");
    let thumb = stream_strip_thumb(&session);

    session.drag(card.center(), thumb);
    session.settle();
    assert_eq!(session.window(other.id).workspace, 1);
    assert_eq!(session.window(stream_win.id).workspace, 3);
}

#[test]
fn two_streams_closing_second_returns_to_ordinary_workspace_and_refocuses() {
    let session = Session::start();
    let (_other, other) = session.open_window(Solid::new("other", 0x0000FF).size(300, 200));
    let (_first_client, _first_win, _first_ws) = stream(&session);
    let (second_client, _second_win, _second_ws) = stream(&session);
    assert_eq!(workspaces(&session), (4, 4));

    drop(second_client);
    wait_until(|| workspaces(&session).0 == 3, "second stream removed");
    session.settle();
    assert_eq!(workspaces(&session), (3, 1));
    wait_until(
        || session.window(other.id).focused,
        "ordinary window refocused after closing active stream",
    );
}

#[test]
fn stream_opens_on_fullscreen_target_output_and_restores_on_remap() {
    let session = Session::configured(|config| {
        config.backend = BackendKind::Headless { outputs: 2 };
    });
    let outputs = session.outputs();
    let second = outputs[1].name.clone();
    // Pointer stays on output 0 while the stream requests fullscreen on output 1.
    session.request(Request::Pointer(PointerAction::MoveTo {
        x: f64::from(SIZE.0 / 2),
        y: f64::from(SIZE.1 / 2),
    }));
    session.settle();

    let (client, _win) = session.open_window(
        Solid::new("stream", 0xFF0000)
            .streaming("Desk")
            .fullscreen_on(&second),
    );
    client.heard().wait_for("its workspace shown", |heard| {
        *heard == Heard::StreamShown(true)
    });
    session.settle();

    let rows = match session.request(Request::WorkspaceList) {
        Response::WorkspaceList(rows) => rows,
        other => panic!("workspace list: {other:?}"),
    };
    let first_row = rows
        .iter()
        .find(|row| row.output == outputs[0].name)
        .expect("first output row");
    let second_row = rows
        .iter()
        .find(|row| row.output == second)
        .expect("second output row");
    assert_eq!(first_row.streams, 0);
    assert_eq!((second_row.streams, second_row.active), (1, 2));
    drop(client);
    wait_until(
        || match session.request(Request::WorkspaceList) {
            Response::WorkspaceList(rows) => rows.iter().all(|row| row.streams == 0),
            _ => false,
        },
        "first stream closed",
    );

    // Unmapping and remapping an existing stream surface restores its stream workspace.
    remap_client::verify_unmap_and_remap(&session);
}

mod remap_client {
    use wayland_client::{
        Connection, Dispatch, Proxy, QueueHandle,
        globals::{GlobalListContents, registry_queue_init},
        protocol::{wl_buffer, wl_compositor, wl_registry, wl_surface},
    };
    use wayland_protocols::wp::{
        single_pixel_buffer::v1::client::wp_single_pixel_buffer_manager_v1,
        viewporter::client::{wp_viewport, wp_viewporter},
    };
    use wayland_protocols::xdg::shell::client::{xdg_surface, xdg_toplevel, xdg_wm_base};

    use super::{MeridianStreamWorkspaceV1, SIZE, Session, support, workspaces};

    #[derive(Default)]
    struct RemapClient {
        configured: Option<u32>,
        shown: Vec<bool>,
    }

    impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for RemapClient {
        fn event(
            _: &mut Self,
            _: &wl_registry::WlRegistry,
            _: wl_registry::Event,
            _: &GlobalListContents,
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }

    impl Dispatch<xdg_wm_base::XdgWmBase, ()> for RemapClient {
        fn event(
            _: &mut Self,
            base: &xdg_wm_base::XdgWmBase,
            event: xdg_wm_base::Event,
            (): &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            if let xdg_wm_base::Event::Ping { serial } = event {
                base.pong(serial);
            }
        }
    }

    impl Dispatch<xdg_surface::XdgSurface, ()> for RemapClient {
        fn event(
            state: &mut Self,
            _: &xdg_surface::XdgSurface,
            event: xdg_surface::Event,
            (): &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            if let xdg_surface::Event::Configure { serial } = event {
                state.configured = Some(serial);
            }
        }
    }

    impl Dispatch<MeridianStreamWorkspaceV1, ()> for RemapClient {
        fn event(
            state: &mut Self,
            _: &MeridianStreamWorkspaceV1,
            event: support::stream_workspace::meridian_stream_workspace_v1::Event,
            (): &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            if let support::stream_workspace::meridian_stream_workspace_v1::Event::Shown { shown } =
                event
            {
                state.shown.push(shown != 0);
            }
        }
    }

    macro_rules! ignore_remap {
        ($($iface:ty),* $(,)?) => {$(
            impl Dispatch<$iface, ()> for RemapClient {
                fn event(
                    _: &mut Self,
                    _: &$iface,
                    _: <$iface as Proxy>::Event,
                    (): &(),
                    _: &Connection,
                    _: &QueueHandle<Self>,
                ) {}
            }
        )*};
    }

    ignore_remap!(
        wl_compositor::WlCompositor,
        wl_surface::WlSurface,
        wl_buffer::WlBuffer,
        xdg_toplevel::XdgToplevel,
        wp_single_pixel_buffer_manager_v1::WpSinglePixelBufferManagerV1,
        wp_viewporter::WpViewporter,
        wp_viewport::WpViewport,
        support::stream_workspace::MeridianStreamWorkspacesV1,
    );

    pub(super) fn verify_unmap_and_remap(session: &Session) {
        let connection = Connection::from_socket(session.connect()).expect("wayland connection");
        let (globals, mut queue) =
            registry_queue_init::<RemapClient>(&connection).expect("globals");
        let handle = queue.handle();
        let compositor: wl_compositor::WlCompositor =
            globals.bind(&handle, 1..=6, ()).expect("wl_compositor");
        let wm_base: xdg_wm_base::XdgWmBase =
            globals.bind(&handle, 1..=6, ()).expect("xdg_wm_base");
        let single_pixel: wp_single_pixel_buffer_manager_v1::WpSinglePixelBufferManagerV1 = globals
            .bind(&handle, 1..=1, ())
            .expect("wp_single_pixel_buffer_manager_v1");
        let viewporter: wp_viewporter::WpViewporter =
            globals.bind(&handle, 1..=1, ()).expect("wp_viewporter");
        let streams: support::stream_workspace::MeridianStreamWorkspacesV1 = globals
            .bind(&handle, 1..=1, ())
            .expect("meridian_stream_workspaces_v1");

        let surface = compositor.create_surface(&handle, ());
        let viewport = viewporter.get_viewport(&surface, &handle, ());
        viewport.set_destination(SIZE.0, SIZE.1);
        let xdg_surface = wm_base.get_xdg_surface(&surface, &handle, ());
        let toplevel = xdg_surface.get_toplevel(&handle, ());
        let _stream_ws = streams.get_stream_workspace(&toplevel, "Remap".to_owned(), &handle, ());
        toplevel.set_fullscreen(None);
        surface.commit();

        let mut state = RemapClient::default();
        let buffer = single_pixel.create_u32_rgba_buffer(u32::MAX, 0, 0, u32::MAX, &handle, ());
        while state.configured.is_none() {
            queue.roundtrip(&mut state).expect("initial configure");
        }
        xdg_surface.ack_configure(state.configured.take().expect("initial serial"));
        surface.attach(Some(&buffer), 0, 0);
        surface.commit();
        queue.roundtrip(&mut state).expect("initial map roundtrip");
        assert_eq!(state.shown, [true]);

        // Unmap removes the stream workspace.
        surface.attach(None, 0, 0);
        surface.commit();
        queue.roundtrip(&mut state).expect("unmap roundtrip");
        assert_eq!(workspaces(session), (1, 1));

        // Remapping the same stream surface restores its stream workspace.
        surface.commit();
        while state.configured.is_none() {
            queue.roundtrip(&mut state).expect("remap configure");
        }
        xdg_surface.ack_configure(state.configured.take().expect("remap serial"));
        surface.attach(Some(&buffer), 0, 0);
        surface.commit();
        queue.roundtrip(&mut state).expect("remap roundtrip");
        assert_eq!(workspaces(session), (2, 2));
        assert_eq!(state.shown, [true, true]);
    }
}
