use crate::support;
use meridian::control::{PenAction, Request, WindowInfo};

use support::{
    BTN_LEFT, Heard, Session, Solid, frame,
    heard::{Penning, Pointing},
    solid::Running,
};

const BTN_RIGHT: u32 = 0x111;
const BTN_STYLUS: u32 = 0x14b;

fn pen(session: &Session, action: PenAction) {
    session.request(Request::Pen(action));
}

fn open(session: &Session, solid: Solid) -> (Running, WindowInfo) {
    let (client, window) = session.open_window(solid.size(300, 200));
    session.move_window(window.id, 200, 150);
    session.settle();
    (client, session.window(window.id))
}

fn pens(heard: &[Heard]) -> Vec<Penning> {
    heard
        .iter()
        .filter_map(|heard| match heard {
            Heard::Pen(Penning::Motion(..)) => None,
            Heard::Pen(penning) => Some(penning.clone()),
            _ => None,
        })
        .collect()
}

fn buttons(heard: &[Heard]) -> Vec<(u32, bool)> {
    heard
        .iter()
        .filter_map(|heard| match heard {
            Heard::Pointer(Pointing::Button { button, pressed }) => Some((*button, *pressed)),
            _ => None,
        })
        .collect()
}

#[test]
fn a_pen_draws_in_a_window_that_takes_tablets() {
    let session = Session::start();
    let (client, window) = open(
        &session,
        Solid::new("canvas", 0xFFFFFF)
            .hearing_pen()
            .hearing_pointer(),
    );
    let (x, y) = window.center();
    let (x, y) = (f64::from(x), f64::from(y));
    pen(&session, PenAction::Near { x, y });
    pen(&session, PenAction::Tip(true));
    pen(
        &session,
        PenAction::MoveTo {
            x: x + 10.0,
            y: y + 5.0,
            pressure: 0.5,
        },
    );
    pen(&session, PenAction::Tip(false));
    pen(&session, PenAction::Away);
    let heard = client.heard();
    heard.wait_for("the pen gone", |heard| *heard == Heard::Pen(Penning::Out));
    let all = heard.heard();
    assert_eq!(
        pens(&all),
        [
            Penning::In,
            Penning::Down,
            Penning::Pressure(32767),
            Penning::Up,
            Penning::Out
        ]
    );
    assert!(
        all.iter()
            .any(|heard| matches!(heard, Heard::Pen(Penning::Motion(..)))),
        "no motion heard: {all:?}"
    );
    assert_eq!(buttons(&all), [], "the tip clicked as well");
}

#[test]
fn a_pen_clicks_in_a_window_that_takes_no_tablets() {
    let session = Session::start();
    let (client, window) = open(&session, Solid::new("plain", 0xFFFFFF).hearing_pointer());
    let (x, y) = window.center();
    pen(
        &session,
        PenAction::Near {
            x: f64::from(x),
            y: f64::from(y),
        },
    );
    pen(&session, PenAction::Tip(true));
    pen(&session, PenAction::Tip(false));
    pen(
        &session,
        PenAction::Button {
            button: BTN_STYLUS,
            pressed: true,
        },
    );
    pen(
        &session,
        PenAction::Button {
            button: BTN_STYLUS,
            pressed: false,
        },
    );
    let heard = client.heard();
    heard.wait_for("the right button let go", |heard| {
        *heard
            == Heard::Pointer(Pointing::Button {
                button: BTN_RIGHT,
                pressed: false,
            })
    });
    assert_eq!(
        buttons(&heard.heard()),
        [
            (BTN_LEFT, true),
            (BTN_LEFT, false),
            (BTN_RIGHT, true),
            (BTN_RIGHT, false)
        ]
    );
}

#[test]
fn a_pen_on_the_titlebar_moves_the_window_of_a_client_that_takes_tablets() {
    let session = Session::start();
    let (_client, window) = open(&session, Solid::new("canvas", 0xFFFFFF).hearing_pen());
    let (x, y, width, height) = frame(&window);
    let (x0, y0) = (f64::from(x + 100), f64::from(y + 20));
    pen(&session, PenAction::Near { x: x0, y: y0 });
    pen(&session, PenAction::Tip(true));
    pen(
        &session,
        PenAction::MoveTo {
            x: x0 + 120.0,
            y: y0 + 60.0,
            pressure: 0.3,
        },
    );
    pen(&session, PenAction::Tip(false));
    session.settle();
    assert_eq!(
        frame(&session.window(window.id)),
        (x + 120, y + 60, width, height)
    );
}

#[test]
fn a_stroke_carried_past_the_window_stays_its_own() {
    let session = Session::start();
    let (client, window) = open(&session, Solid::new("canvas", 0xFFFFFF).hearing_pen());
    let (x, y) = window.center();
    let (x, y) = (f64::from(x), f64::from(y));
    pen(&session, PenAction::Near { x, y });
    pen(&session, PenAction::Tip(true));
    let beyond = f64::from(window.x + window.width) + 100.0;
    pen(
        &session,
        PenAction::MoveTo {
            x: beyond,
            y,
            pressure: 0.5,
        },
    );
    pen(&session, PenAction::Tip(false));
    pen(&session, PenAction::Away);
    let heard = client.heard();
    heard.wait_for("the pen gone", |heard| *heard == Heard::Pen(Penning::Out));
    let all = heard.heard();
    assert_eq!(
        pens(&all),
        [
            Penning::In,
            Penning::Down,
            Penning::Pressure(32767),
            Penning::Up,
            Penning::Out
        ]
    );
    assert!(
        all.iter().any(|heard| matches!(
            heard,
            Heard::Pen(Penning::Motion(along, _)) if *along > f64::from(window.width)
        )),
        "no motion heard past the window: {all:?}"
    );
}

#[test]
fn session_lock_cancels_active_tablet_stroke_and_blocks_motion_while_locked() {
    use support::locker::Locker;

    let session = Session::start();
    let (client, window) = open(&session, Solid::new("canvas", 0xFFFFFF).hearing_pen());
    let (cx, cy) = window.center();
    let (x, y) = (f64::from(cx), f64::from(cy));
    pen(&session, PenAction::Near { x, y });
    pen(&session, PenAction::Tip(true));
    pen(
        &session,
        PenAction::Button {
            button: BTN_STYLUS,
            pressed: true,
        },
    );
    client
        .heard()
        .wait_for("pen tip down", |heard| *heard == Heard::Pen(Penning::Down));
    client.heard().wait_for("stylus pressed", |heard| {
        *heard
            == Heard::Pen(Penning::Button {
                button: BTN_STYLUS,
                pressed: true,
            })
    });

    let mark = client.heard().mark();
    let locker = Locker::lock(session.connect(), 0xC01C28);
    locker.wait_locked();
    client
        .heard()
        .wait_since(mark, "pen proximity out on lock", |heard| {
            *heard == Heard::Pen(Penning::Out)
        });
    let on_lock = pens(&client.heard().heard().split_off(mark));
    assert!(
        on_lock.contains(&Penning::Button {
            button: BTN_STYLUS,
            pressed: false,
        }),
        "expected stylus button released on lock: {on_lock:?}"
    );
    assert!(
        on_lock.contains(&Penning::Up),
        "expected pen tip up on lock: {on_lock:?}"
    );

    let after_lock = client.heard().mark();
    pen(
        &session,
        PenAction::MoveTo {
            x: x + 20.0,
            y: y + 10.0,
            pressure: 0.5,
        },
    );
    session.settle();
    let leaked: Vec<Heard> = client.heard().heard().split_off(after_lock);
    assert!(
        !leaked.iter().any(|heard| matches!(heard, Heard::Pen(_))),
        "pen events reached unlocked window while locked: {leaked:?}"
    );
    locker.unlock();
}

#[test]
fn destroying_held_tablet_surface_releases_buttons_before_entering_next() {
    let session = Session::start();
    let (first_client, first_win) = session.open_window(
        Solid::new("first-canvas", 0xFFFFFF)
            .size(250, 200)
            .hearing_pen(),
    );
    session.move_window(first_win.id, 80, 150);
    let (second_client, second_win) = session.open_window(
        Solid::new("second-canvas", 0xFFFFFF)
            .size(250, 200)
            .hearing_pen(),
    );
    session.move_window(second_win.id, 420, 150);
    session.settle();
    let first_win = session.window(first_win.id);
    let second_win = session.window(second_win.id);

    let (fx, fy) = first_win.center();
    pen(
        &session,
        PenAction::Near {
            x: f64::from(fx),
            y: f64::from(fy),
        },
    );
    pen(
        &session,
        PenAction::Button {
            button: BTN_STYLUS,
            pressed: true,
        },
    );
    first_client
        .heard()
        .wait_for("first stylus press", |heard| {
            *heard
                == Heard::Pen(Penning::Button {
                    button: BTN_STYLUS,
                    pressed: true,
                })
        });

    // Destroy the held surface while the stylus button is still down.
    drop(first_client);
    support::wait_until(
        || session.windows().iter().all(|w| w.id != first_win.id),
        "first canvas closed",
    );

    let (sx, sy) = second_win.center();
    pen(
        &session,
        PenAction::MoveTo {
            x: f64::from(sx),
            y: f64::from(sy),
            pressure: 0.0,
        },
    );
    pen(
        &session,
        PenAction::Button {
            button: BTN_STYLUS,
            pressed: true,
        },
    );
    second_client
        .heard()
        .wait_for("fresh stylus press on second canvas", |heard| {
            *heard
                == Heard::Pen(Penning::Button {
                    button: BTN_STYLUS,
                    pressed: true,
                })
        });
}
