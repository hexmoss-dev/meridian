//! Picking a color or a window off the screen: the pixel or the window
//! clicked next, the click reaching no window.

use crate::support;
use std::time::Duration;

use meridian::control::{KeyAction, PointerAction, Request, Response, WindowMatch};

use support::{Heard, Session, Solid, toplevels, wait_until};

const PATIENCE: Duration = Duration::from_secs(10);

#[test]
fn the_pixel_clicked_is_the_colour_picked() {
    let session = Session::start();
    let (client, window) =
        session.open_window(Solid::new("red", 0xFF0000).size(300, 200).with_input());
    session.move_window(window.id, 200, 150);
    session.settle();
    let picked = session.ask(Request::PickColor);
    session.click(350, 300);
    assert_eq!(
        picked.recv_timeout(PATIENCE).unwrap(),
        Response::Color([0xFF, 0, 0])
    );
    session.settle();
    assert!(
        !client
            .heard()
            .heard()
            .iter()
            .any(|heard| matches!(heard, Heard::Pressed { .. })),
        "the window heard the click"
    );
}

#[test]
fn a_loupe_shows_the_pixels_around_the_pointer_while_picking() {
    // Too small to reach where the loupe goes, down and right of it.
    let session = Session::start();
    let (_client, window) = session.open_window(Solid::new("red", 0xFF0000).size(60, 60));
    session.move_window(window.id, 320, 270);
    session.settle();
    let inside = |image: &meridian::control::Image| image.pixel(405, 405);
    assert_ne!(inside(&session.screenshot()), [0xFF, 0, 0]);
    let picked = session.ask(Request::PickColor);
    // Under the titlebar.
    session.request(Request::Pointer(PointerAction::MoveTo {
        x: 350.0,
        y: 340.0,
    }));
    session.settle();
    let shown = session.screenshot();
    assert_eq!(inside(&shown), [0xFF, 0, 0]);
    // The pixel picked, in the middle, ringed dark then light.
    assert_eq!(shown.pixel(434, 430), [0, 0, 0]);
    assert_eq!(shown.pixel(436, 430), [0xFF, 0xFF, 0xFF]);
    session.key("Escape", KeyAction::Tap);
    assert!(matches!(
        picked.recv_timeout(PATIENCE).unwrap(),
        Response::Error(_)
    ));
    session.settle();
    assert_ne!(inside(&session.screenshot()), [0xFF, 0, 0]);
}

#[test]
fn near_the_corner_the_loupe_goes_up_and_left_of_the_pointer() {
    let session = Session::start();
    let (_client, window) = session.open_window(Solid::new("red", 0xFF0000).size(80, 80));
    session.move_window(window.id, 880, 560);
    session.settle();
    let _picked = session.ask(Request::PickColor);
    session.request(Request::Pointer(PointerAction::MoveTo {
        x: 920.0,
        y: 620.0,
    }));
    session.settle();
    assert_eq!(session.screenshot().pixel(790, 490), [0xFF, 0, 0]);
}

#[test]
fn escape_gives_up() {
    let session = Session::start();
    let picked = session.ask(Request::PickColor);
    session.key("Escape", KeyAction::Tap);
    assert!(matches!(
        picked.recv_timeout(PATIENCE).unwrap(),
        Response::Error(_)
    ));
}

#[test]
fn another_button_gives_up_and_the_pointer_is_the_windows_again() {
    const BTN_RIGHT: u32 = 0x111;
    let session = Session::start();
    let (client, window) =
        session.open_window(Solid::new("red", 0xFF0000).size(300, 200).with_input());
    session.move_window(window.id, 200, 150);
    session.settle();
    let picked = session.ask(Request::PickColor);
    session.request(Request::Pointer(PointerAction::MoveTo {
        x: 350.0,
        y: 300.0,
    }));
    session.request(Request::Pointer(PointerAction::Press(BTN_RIGHT)));
    session.request(Request::Pointer(PointerAction::Release(BTN_RIGHT)));
    assert!(matches!(
        picked.recv_timeout(PATIENCE).unwrap(),
        Response::Error(_)
    ));
    let mark = client.heard().mark();
    session.click(350, 300);
    client.heard().wait_since(mark, "the click after", |heard| {
        matches!(heard, Heard::Pressed { .. })
    });
}

#[test]
fn the_window_clicked_is_the_window_picked() {
    let session = Session::start();
    let (client, window) =
        session.open_window(Solid::new("red", 0xFF0000).size(300, 200).with_input());
    session.move_window(window.id, 200, 150);
    session.settle();
    let picked = session.ask(Request::PickWindow);
    session.click(350, 300);
    match picked.recv_timeout(PATIENCE).unwrap() {
        Response::Window(picked) => assert_eq!(picked.id, window.id),
        other => panic!("not the window: {other:?}"),
    }
    let picked = session.ask(Request::PickWindow);
    session.click(20, 20);
    assert_eq!(
        picked.recv_timeout(PATIENCE).unwrap(),
        Response::Error("there is no window under the pointer".to_owned())
    );
    session.settle();
    assert!(
        !client
            .heard()
            .heard()
            .iter()
            .any(|heard| matches!(heard, Heard::Pressed { .. })),
        "the window heard the click"
    );
}

#[test]
fn super_escape_kills_the_clicked_window_without_delivering_the_click() {
    let session = Session::start();
    let (target_client, target) =
        session.open_window(Solid::new("target", 0xFF0000).size(300, 200).with_input());
    session.move_window(target.id, 100, 120);
    let (survivor_client, survivor) =
        session.open_window(Solid::new("survivor", 0x00FF00).size(300, 200).with_input());
    session.move_window(survivor.id, 520, 120);
    session.settle();

    session.chord(&["Super_L", "Escape"]);
    session.click(250, 240);
    wait_until(
        || {
            session
                .windows()
                .iter()
                .all(|window| window.id != target.id)
        },
        "killed window closes",
    );
    assert!(
        !target_client
            .heard()
            .heard()
            .iter()
            .any(|heard| matches!(heard, Heard::Pressed { .. })),
        "the killed window received the kill click"
    );
    assert!(
        session
            .windows()
            .iter()
            .any(|window| window.id == survivor.id),
        "unrelated window should stay open"
    );

    let mark = survivor_client.heard().mark();
    session.click(650, 240);
    survivor_client
        .heard()
        .wait_since(mark, "click after kill mode", |heard| {
            matches!(heard, Heard::Pressed { .. })
        });
}

#[test]
fn super_escape_cancel_with_escape_or_right_click_restores_input() {
    const BTN_RIGHT: u32 = 0x111;
    let session = Session::start();
    let (client, window) =
        session.open_window(Solid::new("keep", 0xFF0000).size(300, 200).with_input());
    session.move_window(window.id, 200, 150);
    session.settle();

    // Cancel with Escape.
    session.chord(&["Super_L", "Escape"]);
    session.key("Escape", KeyAction::Tap);
    let mark = client.heard().mark();
    session.click(350, 300);
    client
        .heard()
        .wait_since(mark, "click after Escape cancel", |heard| {
            matches!(heard, Heard::Pressed { .. })
        });
    assert!(session.windows().iter().any(|item| item.id == window.id));

    // Cancel with right-click over the window.
    session.chord(&["Super_L", "Escape"]);
    let before_right = client.heard().mark();
    session.request(Request::Pointer(PointerAction::MoveTo {
        x: 350.0,
        y: 300.0,
    }));
    session.request(Request::Pointer(PointerAction::Press(BTN_RIGHT)));
    session.request(Request::Pointer(PointerAction::Release(BTN_RIGHT)));
    session.settle();
    assert!(
        !client.heard().heard()[before_right..]
            .iter()
            .any(|heard| matches!(heard, Heard::Pressed { .. })),
        "right-click cancel leaked to the window"
    );
    assert!(session.windows().iter().any(|item| item.id == window.id));

    let after_right = client.heard().mark();
    session.click(350, 300);
    client
        .heard()
        .wait_since(after_right, "click after right-click cancel", |heard| {
            matches!(heard, Heard::Pressed { .. })
        });

    // Clicking empty desktop exits kill mode without killing any window.
    session.chord(&["Super_L", "Escape"]);
    session.click(20, 20);
    session.settle();
    assert!(session.windows().iter().any(|item| item.id == window.id));
    let after_empty = client.heard().mark();
    session.click(350, 300);
    client
        .heard()
        .wait_since(after_empty, "click after empty desktop click", |heard| {
            matches!(heard, Heard::Pressed { .. })
        });
}

#[test]
fn window_kill_matches_by_foreign_toplevel_identifier() {
    let session = Session::start();
    let list = toplevels::list(session.connect());
    let (_target_client, target) = session.open_window(Solid::new("kill-me", 0xFF0000));
    let (_survivor_client, survivor) = session.open_window(Solid::new("keep-me", 0x00FF00));
    session.settle();

    let identifier = match list.heard().wait_for("target listed", |item| {
        matches!(
            item,
            toplevels::Listed::Toplevel { app_id, .. } if app_id == "kill-me"
        )
    }) {
        toplevels::Listed::Toplevel { identifier, .. } => identifier,
        other => panic!("unexpected toplevel event: {other:?}"),
    };

    let matched = match session.request(Request::Windows(Some(WindowMatch::Identifier(
        identifier.clone(),
    )))) {
        Response::Windows(windows) => windows,
        other => panic!("unexpected response: {other:?}"),
    };
    assert_eq!(matched.len(), 1);
    assert_eq!(matched[0].id, target.id);

    assert_eq!(
        session.request(Request::Kill(matched[0].id)),
        Response::Done
    );
    wait_until(
        || {
            session
                .windows()
                .iter()
                .all(|window| window.id != target.id)
        },
        "target window removed after kill",
    );
    assert!(
        session
            .windows()
            .iter()
            .any(|window| window.id == survivor.id),
        "survivor window should remain mapped"
    );
}
