use crate::support;
use std::{
    thread,
    time::{Duration, Instant},
};

use meridian::{
    control::{Image, Request, Switch, WorkspaceTarget},
    settings::{Animations, MinimizeEffect},
};

use meridian_testing::Window;
use support::{
    BACKGROUND, Decorations, Heard, Session, Solid, assert_color, close_to, solid::Running,
    toplevels::Iconic, wait_until,
};

const TITLEBAR: i32 = 40;
/// Short enough that each step starts before the last one's animation ends.
const OVERLAP: Duration = Duration::from_millis(60);

fn animated(speed: f64) -> Session {
    Session::configured(|config| {
        config.desktop.animations = Animations {
            enabled: true,
            speed,
            ..Animations::default()
        };
    })
}

fn play(session: &Session) -> Image {
    let _framed_client = session.open(Solid::new("framed", 0xFF0000).size(320, 220));
    let framed = session.wait_window("framed");
    let _rounded_client = session.open(
        Solid::new("rounded", 0x0000FF)
            .decorations(Decorations::Rounded)
            .with_modal_child(),
    );
    session.wait_count(3);
    session.settle();
    session.request(Request::Move {
        window: framed.id,
        x: 40,
        y: 40,
    });
    let blocked = session
        .windows()
        .into_iter()
        .find(|window| window.app_id == "rounded" && window.parent == 0)
        .expect("the blocked window");
    for id in [framed.id, blocked.id] {
        for (step, switch) in [
            (Request::Maximize as fn(_, _) -> _, Switch::On),
            (Request::Maximize, Switch::Off),
            (Request::Minimize, Switch::On),
            (Request::Minimize, Switch::Off),
            (Request::Maximize, Switch::On),
            (Request::Minimize, Switch::On),
            (Request::Minimize, Switch::Off),
            (Request::Maximize, Switch::Off),
        ] {
            session.request(step(id, switch));
            thread::sleep(OVERLAP);
        }
    }
    session.focus(framed.id);
    session.settle();
    session.screenshot()
}

#[test]
fn animations_end_where_they_would_have_without() {
    let animated = play(&animated(1.0));
    let still = play(&Session::start());
    let differing = animated
        .pixels
        .as_chunks::<4>()
        .0
        .iter()
        .zip(still.pixels.as_chunks::<4>().0.iter())
        .filter(|(a, b)| a[..3] != b[..3])
        .count();
    assert_eq!(differing, 0);
}

#[test]
fn windows_can_go_away_mid_animation() {
    let session = animated(1.0);
    for (app_id, step) in [
        ("minimized", Request::Minimize as fn(_, _) -> _),
        ("maximized", Request::Maximize),
    ] {
        let client = session.open(Solid::new(app_id, 0xFF0000));
        let window = session.wait_window(app_id);
        session.request(step(window.id, Switch::On));
        thread::sleep(OVERLAP);
        session.screenshot();
        client.kill();
    }
    let _client = session.open(Solid::new("closed", 0xFF0000));
    let window = session.wait_window("closed");
    session.request(Request::Close(window.id));
    session.screenshot();
    session.wait_count(0);
    session.settle();
    assert!(session.alive());
    let (width, height) = session.size;
    assert_eq!(
        session.screenshot().pixel(width / 2, height / 2),
        BACKGROUND
    );
}

fn closing(speed: f64) -> [u8; 3] {
    let session = animated(speed);
    let _client = session.open(Solid::new("closed", 0xFF0000).size(320, 220));
    let window = session.wait_window("closed");
    session.settle();
    session.request(Request::Close(window.id));
    thread::sleep(Duration::from_millis(150));
    session
        .screenshot()
        .pixel(window.x + window.width / 2, window.y + window.height / 2)
}

#[test]
fn they_play_at_the_speed_set() {
    let [red, green, _] = closing(0.25);
    assert!(
        i32::from(red) - i32::from(green) > 40,
        "a quarter as fast, the window was already gone"
    );
    assert_eq!(closing(4.0), BACKGROUND);
}

#[test]
fn a_window_opens_at_once() {
    let session = animated(0.25);
    let _client = session.open(Solid::new("opened", 0xFF0000).size(320, 220));
    let window = session.wait_window("opened");
    let image = session.screenshot();
    for (x, y) in [
        (window.x + window.width / 2, window.y + window.height / 2),
        (window.x + 3, window.y + window.height / 2),
    ] {
        assert_eq!(image.pixel(x, y), [0xFF, 0, 0], "at {x}, {y}");
    }
}

#[test]
fn a_window_closed_fades_where_it_is() {
    let session = animated(0.25);
    let _client = session.open(Solid::new("closed", 0xFF0000).size(320, 220));
    let window = session.wait_window("closed");
    session.settle();
    session.request(Request::Close(window.id));
    thread::sleep(Duration::from_millis(250));
    let image = session.screenshot();
    let reddish = |x: i32, y: i32| {
        let [red, green, _] = image.pixel(x, y);
        i32::from(red) - i32::from(green)
    };
    let (middle, edge) = (
        reddish(window.x + window.width / 2, window.y + window.height / 2),
        reddish(window.x + 2, window.y + window.height / 2),
    );
    assert!(
        middle > 30 && middle < 240,
        "{middle} in the middle, not half faded"
    );
    assert!((edge - middle).abs() <= 8, "{edge} at its edge: it shrank");
}

#[test]
fn a_window_closed_on_another_workspace_is_not_seen_closing_here() {
    let session = animated(0.25);
    let _client = session.open(Solid::new("away", 0xFF0000).size(320, 220));
    let window = session.wait_window("away");
    session.request(Request::MoveToWorkspace {
        window: window.id,
        workspace: WorkspaceTarget::Number(2),
    });
    session.request(Request::Workspaces(Some(1)));
    session.settle();
    let middle = (window.x + window.width / 2, window.y + window.height / 2);
    assert_eq!(session.screenshot().pixel(middle.0, middle.1), BACKGROUND);
    session.request(Request::Close(window.id));
    thread::sleep(Duration::from_millis(150));
    assert_eq!(session.screenshot().pixel(middle.0, middle.1), BACKGROUND);
}

#[test]
fn a_window_whose_client_quits_on_close_is_seen_closing() {
    let session = animated(0.25);
    let client = session.open(Solid::new("closed", 0xFF0000).size(320, 220));
    let window = session.wait_window("closed");
    session.settle();
    session.request(Request::Close(window.id));
    drop(client);
    session.wait_count(0);
    let [red, green, _] = session
        .screenshot()
        .pixel(window.x + window.width / 2, window.y + window.height / 2);
    assert!(
        i32::from(red) - i32::from(green) > 40,
        "the window was gone at once"
    );
}

#[test]
fn a_window_maximized_shows_as_it_was_while_its_client_catches_up() {
    let session = meridian_testing::Session::builder().animated(0.25).start();
    let compositor = session.compositor();
    let window = Window::open(compositor, "reshaped");
    window.paint(0xFF0000);
    // Past the way it opens.
    thread::sleep(Duration::from_millis(1200));
    compositor.settle();
    let info = compositor.wait_window("reshaped");
    let middle = (info.x + info.width / 2, info.y + info.height / 2);
    compositor.maximize(info.id, true);
    // What the client draws at its new size.
    window.paint(0x0000FF);
    let [red, _, blue] = compositor.screenshot().pixel(middle.0, middle.1);
    assert!(red > 180 && blue < 90, "{:?}", [red, blue]);
    thread::sleep(Duration::from_millis(1200));
    compositor.settle();
    let [red, _, blue] = compositor.screenshot().pixel(middle.0, middle.1);
    assert!(red < 10 && blue > 245, "{:?}", [red, blue]);
}

#[test]
fn a_maximized_window_grows_only_once_its_app_has_drawn_the_new_size() {
    let session = animated(0.25);
    let red = [0xFF, 0x00, 0x00];
    let (_client, window) =
        session.open_window(Solid::new("reshaped", 0xFF0000).size(300, 200).lagging(30));
    session.settle();
    session.maximize(window.id, Switch::On);
    thread::sleep(Duration::from_millis(300));
    let shot = session.screenshot();
    let x = window.x + window.width / 2;
    let reds: Vec<i32> = (0..session.size.1)
        .filter(|&y| close_to(shot.pixel(x, y), red))
        .collect();
    assert_eq!(
        (reds.first(), reds.last()),
        (
            Some(&(window.y + TITLEBAR)),
            Some(&(window.y + window.height - 1))
        ),
        "moved before its app drew the new size"
    );
    session.settle();
    let below = window.y + window.height + 40;
    assert!(close_to(session.screenshot().pixel(x, below), red));
}

fn titlebar_turning_dark(session: &Session) -> ([u8; 3], [u8; 3]) {
    let _client = session.open(Solid::new("framed", 0xFF0000).size(320, 180));
    let window = session.wait_window("framed");
    session.settle();
    let spot = (window.x + window.width / 2, window.y + TITLEBAR / 2);
    let light = session.screenshot().pixel(spot.0, spot.1);
    session.change_settings(|desktop| desktop.look.dark = true);
    let switched = session.screenshot().pixel(spot.0, spot.1);
    session.settle();
    let dark = session.screenshot().pixel(spot.0, spot.1);
    assert!(light.iter().all(|&channel| channel >= 220), "{light:02x?}");
    assert!(dark.iter().all(|&channel| channel < 80), "{dark:02x?}");
    (light, switched)
}

#[test]
fn a_new_style_fades_in_over_the_old_one() {
    let (light, switched) = titlebar_turning_dark(&animated(0.5));
    assert_eq!(switched, light, "the old style was not held");
}

fn fade_of(session: &Session, spot: (i32, i32), to_dark: bool) -> Duration {
    let before = session.screenshot().pixel(spot.0, spot.1);
    let started = Instant::now();
    session.change_settings(|desktop| desktop.look.dark = to_dark);
    wait_until(
        || session.screenshot().pixel(spot.0, spot.1) != before,
        "the titlebar changing",
    );
    started.elapsed()
}

#[test]
fn a_new_style_fades_as_soon_as_what_is_in_sight_has_drawn_it() {
    // At this pace an app that draws nothing is waited for a good second.
    let session = animated(0.2);
    let _client = session.open(Solid::new("drawing", 0xFF0000).size(320, 180).playing());
    let window = session.wait_window("drawing");
    let spot = (window.x + window.width / 2, window.y + TITLEBAR / 2);
    let after = fade_of(&session, spot, true);
    assert!(after < Duration::from_millis(700), "{after:?}");
}

#[test]
fn a_new_style_and_its_own_wallpaper_fade_in_as_one() {
    let session = animated(0.2);
    let pictures = tempfile::tempdir().unwrap();
    let (red, blue) = (
        pictures.path().join("red.png"),
        pictures.path().join("blue.png"),
    );
    support::write_png(&red, 10, 10, |_, _| [0xFF, 0x00, 0x00, 0xFF]);
    support::write_png(&blue, 10, 10, |_, _| [0x00, 0x00, 0xFF, 0xFF]);
    session.change_settings(|desktop| {
        desktop.look.wallpaper.picture = format!("file://{}", red.display());
        desktop.look.wallpaper.dark_picture = format!("file://{}", blue.display());
    });
    // Drawing all the while, the window lets the picture fade at once.
    let _client = session.open(Solid::new("drawing", 0x00FF00).size(320, 180).playing());
    let window = session.wait_window("drawing");
    thread::sleep(Duration::from_millis(500));
    let titlebar = (window.x + window.width / 2, window.y + TITLEBAR / 2);
    let desktop = (session.size.0 - 10, session.size.1 - 10);
    wait_until(
        || {
            close_to(
                session.screenshot().pixel(desktop.0, desktop.1),
                [0xFF, 0, 0],
            )
        },
        "the light style's wallpaper",
    );
    let light = session.screenshot().pixel(titlebar.0, titlebar.1);
    session.change_settings(|desktop| desktop.look.dark = true);
    // How far each has gone from the light style toward the dark, 0 to 1,
    // the titlebar going to a dark gray.
    let gone = || {
        let shot = session.screenshot();
        let bar = shot.pixel(titlebar.0, titlebar.1);
        let [_, _, wallpaper] = shot.pixel(desktop.0, desktop.1);
        (
            f64::from(light[0].saturating_sub(bar[0])) / f64::from(light[0].saturating_sub(40)),
            f64::from(wallpaper) / 255.0,
        )
    };
    let mut seen = 0;
    let started = Instant::now();
    while seen < 3 && started.elapsed() < Duration::from_secs(10) {
        let (bar, wallpaper) = gone();
        if (0.2..0.8).contains(&bar) {
            assert!(
                (bar - wallpaper).abs() < 0.15,
                "the titlebar {bar:.2} of the way, the wallpaper {wallpaper:.2}"
            );
            seen += 1;
        }
    }
    assert!(seen > 0, "never caught halfway");
}

#[test]
fn an_app_that_ignored_the_style_is_not_waited_for_again() {
    let session = animated(0.2);
    let (_client, window) = session.open_window(Solid::new("silent", 0xFF0000).size(320, 180));
    session.settle();
    let spot = (window.x + window.width / 2, window.y + TITLEBAR / 2);
    let first = fade_of(&session, spot, true);
    assert!(first >= Duration::from_secs(1), "{first:?}");
    session.settle();
    let second = fade_of(&session, spot, false);
    assert!(second < Duration::from_millis(700), "{second:?}");
}

#[test]
fn without_animations_a_new_style_shows_at_once() {
    let (_, switched) = titlebar_turning_dark(&Session::start());
    assert!(
        switched.iter().all(|&channel| channel < 80),
        "{switched:02x?}"
    );
}

#[test]
fn a_titlebar_goes_over_to_its_new_focus_rather_than_switching() {
    let session = Session::configured(|config| config.desktop.look.dark = true);
    let _first_client = session.open(Solid::new("first", 0xFF0000).size(320, 180));
    let first = session.wait_window("first");
    let _second_client = session.open(Solid::new("second", 0x0000FF).size(200, 120));
    let second = session.wait_window("second");
    session.request(Request::Move {
        window: second.id,
        x: 20,
        y: 20,
    });
    session.request(Request::Move {
        window: first.id,
        x: 400,
        y: 300,
    });
    session.settle();
    let first = session.window(first.id);
    // The circle of Close, 14 wide and 18 in from the edge, beside its
    // symbol: the bar keeps its color, its buttons dim without the focus.
    let spot = (first.x + first.width - 18 - 7 + 5, first.y + TITLEBAR / 2);
    let bar = || session.screenshot().pixel(spot.0, spot.1)[0];
    let behind = bar();
    session.change_settings(|desktop| {
        desktop.animations = Animations {
            enabled: true,
            speed: 0.1,
            ..Animations::default()
        };
    });
    session.focus(first.id);
    let changing = bar();
    session.settle();
    let in_use = bar();
    assert!(in_use >= behind + 8, "{behind} behind, {in_use} in use");
    assert!(
        changing + 4 <= in_use,
        "{changing} as the focus changed, {in_use} in use"
    );
}

const RED: [u8; 3] = [0xFF, 0x00, 0x00];
const MENU: [u8; 3] = [0xF0, 0xF0, 0xF0];

fn window_with_its_menu_open(session: &Session) -> (Running, (i32, i32)) {
    window_with_menu_open(session, Solid::new("app", 0xFF0000).with_menu())
}

fn window_with_menu_open(session: &Session, solid: Solid) -> (Running, (i32, i32)) {
    let (client, window) = session.open_window(solid);
    session.move_window(window.id, 100, 100);
    session.settle();
    session.click(300, 300);
    client
        .heard()
        .wait_for("the menu", |heard| *heard == Heard::PopupShown);
    session.settle();
    let menu = (100, 100 + TITLEBAR + 20);
    assert_color(&session.screenshot(), (menu.0 + 60, menu.1 + 40), MENU);
    session.change_settings(|desktop| {
        desktop.animations = Animations {
            enabled: true,
            speed: 0.1,
            ..Animations::default()
        };
    });
    (client, menu)
}

fn press_beside(session: &Session) {
    session.click(20, session.size.1 - 20);
}

#[test]
fn a_menu_of_a_window_fades_out_rather_than_going_at_once() {
    let session = Session::start();
    let (_client, menu) = window_with_its_menu_open(&session);
    let inside = || session.screenshot().pixel(menu.0 + 60, menu.1 + 40);
    press_beside(&session);
    wait_until(|| inside() != MENU, "the menu to close");
    let going = inside();
    assert!(!close_to(going, RED), "{going:02x?}");
    session.settle();
    assert_color(&session.screenshot(), (menu.0 + 60, menu.1 + 40), RED);
}

#[test]
fn a_menu_its_client_keeps_a_while_after_it_is_dismissed_fades_out_from_then() {
    let session = Session::start();
    let solid = Solid::new("app", 0xFF0000).keeping_dismissed_menu();
    let (client, menu) = window_with_menu_open(&session, solid);
    let inside = || session.screenshot().pixel(menu.0 + 60, menu.1 + 40);
    press_beside(&session);
    client.heard().wait_for("the menu dismissed", |heard| {
        *heard == Heard::PopupDismissed
    });
    wait_until(|| inside() != MENU, "the menu to close");
    let going = inside();
    assert!(!close_to(going, RED), "{going:02x?}");
    session.settle();
    assert_color(&session.screenshot(), (menu.0 + 60, menu.1 + 40), RED);
}

#[test]
fn a_menu_fades_out_where_it_is() {
    let session = Session::start();
    let (_client, menu) = window_with_its_menu_open(&session);
    press_beside(&session);
    let mut fading = 0;
    wait_until(
        || {
            let image = session.screenshot();
            let middle = image.pixel(menu.0 + 60, menu.1 + 40);
            if middle != MENU && !close_to(middle, RED) {
                fading += 1;
                // Its last rows fade as its middle does, and nothing of it
                // shows past its first.
                let last = image.pixel(menu.0 + 60, menu.1 + 78);
                assert!(close_to(last, middle), "{last:02x?} under {middle:02x?}");
                assert_color(&image, (menu.0 + 60, menu.1 - 3), RED);
            }
            close_to(middle, RED)
        },
        "the menu to go",
    );
    assert!(fading > 2, "caught fading {fading} times");
}

#[test]
fn a_menu_fading_out_stays_with_its_window_under_one_raised_over_it() {
    let session = Session::start();
    let (_other_client, other) = session.open_window(Solid::new("other", 0x00FF00));
    // Over the right half of the menu.
    session.move_window(other.id, 160, 60);
    let (_client, menu) = window_with_its_menu_open(&session);
    let pixel = |x| session.screenshot().pixel(menu.0 + x, menu.1 + 40);
    assert_eq!(pixel(90), MENU);
    press_beside(&session);
    wait_until(|| pixel(30) != MENU, "the menu to close");
    session.focus(other.id);
    assert_color(
        &session.screenshot(),
        (menu.0 + 90, menu.1 + 40),
        [0, 0xFF, 0],
    );
    let going = pixel(30);
    assert!(!close_to(going, RED), "{going:02x?}");
}

fn calm() -> Session {
    Session::configured(|config| {
        config.desktop.animations = Animations {
            enabled: true,
            speed: 0.25,
            reduced: true,
            ..Animations::default()
        };
    })
}

#[test]
fn with_reduced_motion_a_window_minimizing_fades_where_it_is() {
    let session = calm();
    let _client = session.open(Solid::new("faded", 0xFF0000).size(320, 220));
    let window = session.wait_window("faded");
    session.settle();
    session.request(Request::Minimize(window.id, Switch::On));
    thread::sleep(Duration::from_millis(300));
    let shot = session.screenshot();
    for (x, y) in [
        (window.x + 3, window.y + window.height / 2),
        (window.x + window.width - 4, window.y + window.height / 2),
        (window.x + window.width / 2, window.y + window.height - 4),
    ] {
        let color = shot.pixel(x, y);
        assert!(
            color != BACKGROUND && color != [0xFF, 0, 0],
            "{color:02x?} at ({x}, {y}) is not the window half faded"
        );
    }
    session.settle();
    assert_eq!(
        session
            .screenshot()
            .pixel(window.x + window.width / 2, window.y + window.height / 2),
        BACKGROUND
    );
}

#[test]
fn re_minimizing_during_unbend_glass_tail_still_bends_with_magic_lamp() {
    let speed = 0.25;
    let session = Session::configured(|config| {
        config.desktop.animations = Animations {
            enabled: true,
            speed,
            minimize: MinimizeEffect::MagicLamp,
            reduced: false,
        };
    });
    let color = [0x30, 0x60, 0xC0];
    let iconic = Iconic::new(&session, 0x3060C0);
    session.settle();

    session.minimize(iconic.window.id, Switch::On);
    session.settle();
    assert!(session.window(iconic.window.id).minimized);

    let t0 = Instant::now();
    let bend_len = meridian_motion::Animated::let_go(
        0.0,
        0.0,
        1.0,
        meridian_motion::Spring::SLOW.at_speed(speed),
        t0,
    )
    .ends()
    .duration_since(t0);

    let unbend_started = Instant::now();
    session.minimize(iconic.window.id, Switch::Off);
    // Wait past the bend handoff into the ~480 ms glass-fade tail (at 0.25x speed)
    // and force a frame so `finish_animations` clears `window.lamp`.
    let into_tail = unbend_started + bend_len + Duration::from_millis(180);
    if let Some(wait) = into_tail.checked_duration_since(Instant::now()) {
        thread::sleep(wait);
    }
    let _ = session.screenshot();

    assert!(
        iconic.seen_bent(&session, true, color),
        "re-minimizing during the unbend glass-fade tail must still bend with Magic Lamp"
    );
}

fn find_warped_green_row(shot: &Image, width: i32) -> Option<(i32, i32, i32)> {
    let is_green = |px: [u8; 3]| px[1] > 180 && px[0] < 60 && px[2] < 80;
    for y in (60..420).step_by(4) {
        let mut first = None;
        let mut last = 0;
        let mut count = 0;
        for x in 0..width {
            if is_green(shot.pixel(x, y)) {
                first.get_or_insert(x);
                last = x;
                count += 1;
            }
        }
        if let Some(start) = first
            && count >= 60
            && last - start + 1 >= 60
            && count * 10 >= (last - start + 1) * 8
        {
            return Some((y, start, last));
        }
    }
    None
}

fn open_live_sidebar_window(
    session: &Session,
) -> (support::canvas::Painted, meridian::control::WindowInfo) {
    use std::num::NonZeroU32;

    use meridian_canvas::{Contrast, Edit, Glass, Group, NodeData, NodeId, Rect, Rectangle};

    let node_id = |n: u32| NodeId(NonZeroU32::new(n).expect("non-zero node id"));
    let rect_node = |x: f32, y: f32, width: f32, height: f32, color: [f32; 4]| {
        NodeData::Rectangle(Rectangle {
            rect: Rect {
                x,
                y,
                width,
                height,
            },
            radii: [0.0; 4],
            color,
            bottom: None,
            border: None,
        })
    };
    let mut win = support::canvas::Painted::window(session.connect(), "lamp-live-sidebar", 0);
    win.edit(&[
        Edit::Size {
            width: 480,
            height: 280,
        },
        Edit::Node {
            id: node_id(1),
            node: NodeData::Group(Group::default()),
        },
        Edit::Node {
            id: node_id(2),
            node: rect_node(0.0, 0.0, 480.0, 280.0, [0.10, 0.12, 0.16, 1.0]),
        },
        Edit::Node {
            id: node_id(3),
            node: NodeData::Glass(Glass {
                rect: Rect {
                    x: 0.0,
                    y: 0.0,
                    width: 240.0,
                    height: 280.0,
                },
                radii: [0.0; 4],
                opacity: 1.0,
                contrast: Contrast::None,
                frost: 4,
                fade: 0.0,
                at_edge: [true; 4],
                behind_window: true,
            }),
        },
        Edit::Node {
            id: node_id(4),
            node: rect_node(0.0, 0.0, 240.0, 280.0, [0.12, 0.14, 0.18, 0.25]),
        },
        Edit::Node {
            id: node_id(5),
            node: rect_node(240.0, 0.0, 240.0, 280.0, [0.10, 0.85, 0.20, 1.0]),
        },
        Edit::Children {
            group: node_id(1),
            children: vec![node_id(2), node_id(3), node_id(4), node_id(5)],
        },
        Edit::Root(Some(node_id(1))),
    ]);
    let info = session.wait_window("lamp-live-sidebar");
    (win, info)
}

fn capture_warped_sidebar_and_page(
    session: &Session,
    label: &str,
    outside_ok: impl Fn([u8; 3]) -> bool,
) -> ([u8; 3], [u8; 3]) {
    let deadline = Instant::now() + Duration::from_secs(4);
    loop {
        assert!(Instant::now() < deadline, "never captured {label}");
        let shot = session.screenshot();
        if let Some((y, gx0, gx1)) = find_warped_green_row(&shot, session.size.0) {
            let width = gx1 - gx0 + 1;
            let sx = gx0 - width / 2;
            let px = gx0 + width / 2;
            if sx >= 0 && outside_ok(shot.pixel(40, y)) {
                return (shot.pixel(sx, y), shot.pixel(px, y));
            }
        }
    }
}

#[test]
fn magic_lamp_behind_window_sidebar_reflects_live_backdrop_changes_mid_animation() {
    use meridian::geometry::Size;
    use support::toplevels::Dock;

    let session = Session::configured(|config| {
        config.output_size = Some(Size::from((800, 500)));
        config.desktop.glass = true;
        config.desktop.animations = Animations {
            enabled: true,
            speed: 0.12,
            minimize: MinimizeEffect::MagicLamp,
            reduced: false,
        };
    });
    let (_blue_c, blue_w) = session.open_window(
        Solid::new("bg-blue", 0x20_40E0)
            .decorations(Decorations::Client)
            .size(800, 500),
    );
    session.move_window(blue_w.id, 0, 0);
    let (_red_c, red_w) = session.open_window(
        Solid::new("bg-red", 0xE0_2020)
            .decorations(Decorations::Client)
            .size(800, 500),
    );
    session.move_window(red_w.id, 0, 0);

    let dock = Dock::with_bar(session.connect());
    let (_win, info) = open_live_sidebar_window(&session);
    session.move_window(info.id, 260, 40);
    wait_until(
        || dock.knows("lamp-live-sidebar"),
        "dock told of lamp-live-sidebar",
    );
    dock.show_icon("lamp-live-sidebar", (100, 4, 40, 40));
    wait_until(
        || session.window(info.id).icon.is_some(),
        "dock icon placed",
    );
    session.settle();

    let rest_sidebar = session.screenshot().pixel(360, 120);
    assert!(
        rest_sidebar[0] > rest_sidebar[2] + 60,
        "resting behind_window sidebar over red backdrop must be reddish: {rest_sidebar:?}"
    );

    session.minimize(info.id, Switch::On);
    let (red_sidebar, red_page) =
        capture_warped_sidebar_and_page(&session, "initial mid-bend frame", |px| px[0] > 160);
    assert!(
        red_sidebar[0] > red_sidebar[2] + 60,
        "warped sidebar before swap must reflect live red backdrop: {red_sidebar:?}"
    );
    assert!(
        red_page[1] > 180 && red_page[0] < 60 && red_page[2] < 80,
        "warped opaque green page must remain green: {red_page:?}"
    );

    session.focus(blue_w.id);
    let (blue_sidebar, blue_page) = capture_warped_sidebar_and_page(
        &session,
        "post-swap mid-bend frame over blue backdrop",
        |px| px[2] > px[0] + 80,
    );
    assert!(
        blue_sidebar[2] > blue_sidebar[0] + 60,
        "warped behind_window sidebar must reflect live blue backdrop mid-animation instead of stale start-frame red: {blue_sidebar:?}"
    );
    assert!(
        blue_page[1] > 180 && blue_page[0] < 60 && blue_page[2] < 80,
        "warped opaque green page must stay unchanged after backdrop swap: {blue_page:?}"
    );
}
