use crate::support;
use std::time::{Duration, Instant};

use meridian::{
    WindowId,
    config::BackendKind,
    control::{Fake, KeyAction, PointerAction, Request, Switch},
    geometry::Size,
};

use support::{
    BACKGROUND, BLUE, Decorations, Heard, RED, Session, Solid, assert_color,
    bus::Bus,
    capture::{Capture, Source},
    close_to, displays, frame,
    locker::Locker,
    solid::Running,
    wait_until,
    xdg::{self, Misuse},
};
use wayland_protocols::xdg::{
    decoration::zv1::client::zxdg_toplevel_decoration_v1::Mode,
    shell::client::xdg_positioner::ConstraintAdjustment,
};

#[test]
fn a_new_window_is_focused_and_drawn() {
    let session = Session::start();
    let (_client, window) = session.open_window(Solid::new("red", 0xFF0000).size(300, 200));
    assert!(window.focused);
    // The frame counts the titlebar above the client's own 200 rows.
    assert_eq!((window.width, window.height), (300, 240));
    assert_color(&session.screenshot(), window.center(), RED);
}

#[test]
fn focus_raises() {
    let session = Session::start();
    let (_red_client, red) = session.open_window(Solid::new("red", 0xFF0000));
    let (_blue_client, blue) = session.open_window(Solid::new("blue", 0x0000FF));
    session.request(Request::Move {
        window: blue.id,
        x: red.x + 40,
        y: red.y + 40,
    });
    session.settle();
    let overlap = (red.x + 60, red.y + 100);
    assert_color(&session.screenshot(), overlap, BLUE);

    session.focus(red.id);
    session.settle();
    assert!(session.window(red.id).focused);
    assert_color(&session.screenshot(), overlap, RED);
}

#[test]
fn maximize_fills_the_output_and_comes_back() {
    let session = Session::maximizing();
    let (_client, window) = session.open_window(Solid::new("red", 0xFF0000).size(300, 200));
    session.maximize(window.id, Switch::On);
    session.settle();
    let maximized = session.window(window.id);
    assert!(maximized.maximized);
    let (width, height) = session.size;
    assert_eq!(frame(&maximized), (0, 0, width, height));
    // The client drew at the size it was given, all the way to the corner.
    assert_color(&session.screenshot(), (2, height - 3), RED);

    session.maximize(window.id, Switch::Off);
    session.settle();
    assert_eq!(frame(&session.window(window.id)), frame(&window));
}

#[test]
fn minimize_hides_until_restored() {
    let session = Session::start();
    let (_client, window) = session.open_window(Solid::new("red", 0xFF0000));
    session.minimize(window.id, Switch::On);
    session.settle();
    assert!(session.window(window.id).minimized);
    assert_color(&session.screenshot(), window.center(), BACKGROUND);

    session.minimize(window.id, Switch::Off);
    session.settle();
    let restored = session.window(window.id);
    assert!(!restored.minimized);
    assert!(restored.focused);
    assert_color(&session.screenshot(), window.center(), RED);
}

#[test]
fn closing_asks_the_client() {
    let session = Session::start();
    let (_client, window) = session.open_window(Solid::new("red", 0xFF0000));
    session.request(Request::Close(window.id));
    session.wait_count(0);
    session.settle();
    assert_color(&session.screenshot(), window.center(), BACKGROUND);
}

#[test]
fn closing_the_focused_window_focuses_the_one_used_before() {
    let session = Session::start();
    let (_red_client, red) = session.open_window(Solid::new("red", 0xFF0000));
    let (_blue_client, blue) = session.open_window(Solid::new("blue", 0x0000FF));
    session.request(Request::Close(blue.id));
    session.wait_count(1);
    session.settle();
    assert!(session.window(red.id).focused);
}

#[test]
fn a_client_that_dies_takes_its_window_along() {
    let session = Session::start();
    let (client, window) = session.open_window(Solid::new("red", 0xFF0000));
    client.kill();
    session.wait_count(0);
    session.settle();
    assert_color(&session.screenshot(), window.center(), BACKGROUND);
}

#[test]
fn fullscreen_round_trips_keep_the_window_as_it_was() {
    let session = Session::maximizing();
    let (_client, window) = session.open_window(Solid::new("red", 0xFF0000).size(300, 200));
    let floating = frame(&window);
    let (width, height) = session.size;
    for _ in 0..3 {
        session.fullscreen(window.id, Switch::On);
        session.settle();
        let fullscreen = session.window(window.id);
        assert_eq!(frame(&fullscreen), (0, 0, width, height));
        assert!(fullscreen.fullscreen);
        // No titlebar: the client's own pixels reach the top.
        assert_color(&session.screenshot(), (width / 2, 1), RED);
        session.fullscreen(window.id, Switch::Off);
        session.settle();
        assert_eq!(frame(&session.window(window.id)), floating);
    }

    session.maximize(window.id, Switch::On);
    session.settle();
    let maximized = frame(&session.window(window.id));
    session.fullscreen(window.id, Switch::On);
    session.settle();
    session.fullscreen(window.id, Switch::Off);
    session.settle();
    assert_eq!(frame(&session.window(window.id)), maximized);
    assert!(session.window(window.id).maximized);
    session.maximize(window.id, Switch::Off);
    session.settle();
    assert_eq!(frame(&session.window(window.id)), floating);
}

#[test]
fn going_fullscreen_and_back_never_darkens_the_display() {
    let session = Session::configured(|config| config.desktop.animations.enabled = true);
    let (_client, window) = session.open_window(Solid::new("blue", 0x3060C0).size(300, 200));
    session.settle();
    let (width, height) = session.size;
    let dark = |pixel: [u8; 3]| pixel.iter().all(|&channel| channel < 0x30);
    for switch in [Switch::On, Switch::Off] {
        session.fullscreen(window.id, switch);
        let deadline = Instant::now() + Duration::from_millis(800);
        while Instant::now() < deadline {
            let shot = session.screenshot();
            assert!(!dark(shot.pixel(width - 4, height - 4)), "{switch:?}");
        }
        session.settle();
    }
}

#[test]
fn asked_to_stay_out_of_fullscreen_as_it_maximizes_a_window_grows_without_going_dark() {
    let session = Session::configured(|config| config.desktop.animations.enabled = true);
    let (_client, window) = session.open_window(Solid::new("blue", 0x3060C0).size(300, 200));
    session.settle();
    let (width, height) = session.size;
    let floating = frame(&window);
    let far = if floating.0 + floating.2 / 2 > width / 2 {
        (4, 4)
    } else {
        (width - 4, height - 4)
    };
    let dark = |pixel: [u8; 3]| pixel.iter().all(|&channel| channel < 0x30);
    // As toolkits ask with each change of state.
    session.maximize(window.id, Switch::On);
    session.fullscreen(window.id, Switch::Off);
    let deadline = Instant::now() + Duration::from_millis(800);
    while Instant::now() < deadline {
        let shot = session.screenshot();
        assert!(!dark(shot.pixel(far.0, far.1)), "went dark");
    }
    session.settle();
    let (_, _, grown, _) = frame(&session.window(window.id));
    assert!(grown > floating.2, "not maximized");
}

#[test]
fn a_child_window_stays_above_its_parent() {
    let session = Session::start();
    let _client = session.open(Solid::new("family", 0xFF0000).size(500, 400).with_child());
    session.wait_count(2);
    session.settle();
    let windows = session.windows();
    let parent = windows
        .iter()
        .find(|window| window.parent == 0)
        .expect("the parent");
    let child = windows
        .iter()
        .find(|window| window.parent != 0)
        .expect("the child");
    assert!(!child.modal);

    session.click(parent.x + 30, parent.y + 100);
    session.settle();
    assert!(session.window(parent.id).focused);
    assert_color(&session.screenshot(), child.center(), [0xF0, 0xF0, 0xF0]);
}

#[test]
fn a_surface_reaching_out_of_its_window_is_not_cut_at_the_window_corner() {
    let session = Session::start();
    let (_client, window) = session.open_window(
        Solid::new("menu", 0xFF0000)
            .decorations(Decorations::Client)
            .size(300, 200)
            .with_overhang(0x0000FF),
    );
    session.settle();
    let corner = (window.x + window.width - 1, window.y + window.height - 1);
    assert_color(&session.screenshot(), corner, [0x00, 0x00, 0xFF]);
}

#[test]
fn a_client_drawing_its_own_shadow_has_meridians_instead() {
    const SHADOW: [u8; 3] = [0x20, 0x20, 0x20];
    let session = Session::start();
    for decorations in [Decorations::Client, Decorations::Rounded] {
        let (_client, window) = session.open_window(
            Solid::new("shadowed", 0xFF0000)
                .decorations(decorations)
                .size(300, 200)
                .margin(24)
                .shadow(0x20_20_20),
        );
        session.settle();
        let image = session.screenshot();
        let (x, y) = (window.x, window.y);
        for beside in [(x - 20, y + 100), (x + 150, y + 219), (x - 2, y + 100)] {
            let color = image.pixel(beside.0, beside.1);
            assert!(
                !close_to(color, SHADOW),
                "{decorations:?}: {color:02x?} at {beside:?}"
            );
        }
        let below = image.pixel(x + 150, y + 203);
        assert!(
            below[0] < BACKGROUND[0] - 4,
            "{decorations:?}: {below:02x?}"
        );
        for corner in [(x, y), (x + 299, y), (x, y + 199), (x + 299, y + 199)] {
            let color = image.pixel(corner.0, corner.1);
            assert!(
                !close_to(color, RED) && !close_to(color, SHADOW),
                "{decorations:?}: {color:02x?} at {corner:?}"
            );
        }
        assert_color(&image, (x + 150, y + 100), RED);
        session.request(Request::Close(window.id));
        session.wait_count(0);
    }
}

#[test]
fn a_client_side_frame_is_drawn_where_it_is_reported() {
    let session = Session::start();
    // Clear margins around the content, as toolkits leave for shadows.
    let (_client, window) = session.open_window(
        Solid::new("margins", 0xFF0000)
            .decorations(Decorations::Client)
            .size(300, 200)
            .margin(24),
    );
    assert_eq!((window.width, window.height), (300, 200));
    let image = session.screenshot();
    // Along its edges, clear of its round corners: the 1 px outer edge carries
    // the translucent white inner rim and the next pixel in is pure red.
    let (x, y) = (window.x, window.y);
    let rim = meridian_style::WindowRim::ACTIVE;
    let rimmed = |alpha: f32| {
        [
            0xFF,
            (255.0 * alpha).round() as u8,
            (255.0 * alpha).round() as u8,
        ]
    };
    assert_color(&image, (x + 150, y), rimmed(rim.top));
    assert_color(
        &image,
        (x + 299, y + 100),
        rimmed(f32::midpoint(rim.top, rim.bottom)),
    );
    assert_color(&image, (x + 150, y + 1), RED);
    assert_color(&image, (x + 298, y + 100), RED);
    assert!(!close_to(image.pixel(x + 150, y - 1), RED));
    assert!(!close_to(image.pixel(x + 300, y + 100), RED));
}

#[test]
fn a_window_taking_only_sizes_held_to_takes_its_own_back_from_maximized() {
    let session = Session::maximizing();
    let (_client, window) = session.open_window(
        Solid::new("held", 0xFF0000)
            .size(300, 200)
            .taking_only_held_sizes(),
    );
    session.maximize(window.id, Switch::On);
    session.settle();
    assert!(session.window(window.id).width > 300);
    session.maximize(window.id, Switch::Off);
    session.settle();
    let back = session.window(window.id);
    assert_eq!((back.width, back.height), (window.width, window.height));
}

#[test]
fn a_window_kept_above_stays_over_one_focused_later() {
    let session = Session::start();
    let (_red_client, red) = session.open_window(Solid::new("red", 0xFF0000));
    let (_blue_client, blue) = session.open_window(Solid::new("blue", 0x0000FF));
    session.request(Request::Move {
        window: blue.id,
        x: red.x + 40,
        y: red.y + 40,
    });
    session.request(Request::Above(red.id, Switch::On));
    session.settle();
    let overlap = (red.x + 60, red.y + 100);
    assert!(session.window(red.id).above);
    assert_color(&session.screenshot(), overlap, RED);

    session.focus(blue.id);
    session.settle();
    assert!(session.window(blue.id).focused);
    assert_color(&session.screenshot(), overlap, RED);

    session.request(Request::Above(red.id, Switch::Off));
    session.focus(blue.id);
    session.settle();
    assert_color(&session.screenshot(), overlap, BLUE);
}

#[test]
fn a_sticky_window_shows_on_every_workspace() {
    let session = Session::start();
    let (_red_client, red) = session.open_window(Solid::new("red", 0xFF0000).size(200, 150));
    let (_blue_client, blue) = session.open_window(Solid::new("blue", 0x0000FF).size(200, 150));
    session.request(Request::Move {
        window: red.id,
        x: 20,
        y: 20,
    });
    session.request(Request::Move {
        window: blue.id,
        x: 400,
        y: 300,
    });
    session.request(Request::Sticky(red.id, Switch::On));
    session.request(Request::Workspaces(Some(2)));
    session.settle();
    let shot = session.screenshot();
    assert_color(&shot, (120, 100), RED);
    assert_color(&shot, (500, 380), BACKGROUND);
    assert!(session.window(red.id).sticky);

    // Where it was last seen, it stays.
    session.request(Request::Sticky(red.id, Switch::Off));
    session.settle();
    assert_eq!(session.window(red.id).workspace, 2);
    assert_color(&session.screenshot(), (120, 100), RED);
}

#[test]
fn a_window_is_pictured_alone_with_its_shadow() {
    let session = Session::start();
    let (_red_client, red) = session.open_window(Solid::new("red", 0xFF0000).size(300, 200));
    let (_blue_client, blue) = session.open_window(Solid::new("blue", 0x0000FF).size(300, 200));
    session.move_window(red.id, 100, 100);
    session.move_window(blue.id, 300, 200);
    session.settle();
    // Uncovered by blue, above it.
    let shot = meridian::control::Request::Screenshot(meridian::control::Shot::WindowAt(150, 180));
    let meridian::control::Response::Screenshot {
        image,
        frame: Some([left, top, frame_width, frame_height]),
    } = session.request(shot)
    else {
        panic!("no picture of the window with its frame");
    };
    assert_eq!((frame_width, frame_height), (300, 240));
    let (width, height) = (
        i32::try_from(image.width).unwrap(),
        i32::try_from(image.height).unwrap(),
    );
    // The frame, 300 by 240 with its titlebar, and its shadow around it.
    assert!(width > 300 && height > 240, "{width}x{height}");
    let alpha = |x: i32, y: i32| image.pixels[((y * width + x) * 4 + 3) as usize];
    assert_eq!(alpha(0, 0), 0, "a clear corner");
    assert_color(&image, (width / 2, height / 2 + 20), RED);
    let blue_pixels = (0..height)
        .flat_map(|y| (0..width).map(move |x| (x, y)))
        .filter(|&(x, y)| close_to(image.pixel(x, y), BLUE))
        .count();
    assert_eq!(blue_pixels, 0);
    let shadowed = (0..width / 2).any(|x| (1..255).contains(&alpha(x, height / 2)));
    assert!(shadowed, "no shadow at the side");
    let middle = top + frame_height / 2;
    let inactive = meridian_style::WindowRim::INACTIVE;
    let rim_ch = (255.0 * f32::midpoint(inactive.top, inactive.bottom)).round() as u8;
    assert_color(&image, (left, middle), [0xFF, rim_ch, rim_ch]);
    assert_color(
        &image,
        (left + frame_width - 1, middle),
        [0xFF, rim_ch, rim_ch],
    );
    assert_color(&image, (left + 1, middle), RED);
    assert_color(&image, (left + frame_width - 2, middle), RED);
    assert!(alpha(left - 1, middle) < 255, "the frame starts at {left}");
    assert!(
        alpha(left + frame_width, middle) < 255,
        "the frame ends where told"
    );
}

fn middle(window: &meridian::control::WindowInfo) -> (i32, i32) {
    (window.x + window.width / 2, window.y + window.height / 2)
}

#[track_caller]
fn resized_by_itself(session: &Session, id: meridian::WindowId) -> meridian::control::WindowInfo {
    let before = session.window(id);
    session.type_text("k");
    support::wait_until(
        || {
            let now = session.window(id);
            (now.width, now.height) != (before.width, before.height)
        },
        "the window taking its own size",
    );
    session.settle();
    session.window(id)
}

#[test]
fn a_window_centred_as_it_opened_keeps_its_middle_as_it_resizes_itself() {
    let session = Session::start();
    let (_client, opened) = session.open_window(
        Solid::new("red", 0xFF0000)
            .size(340, 260)
            .resizing_on_keys(&[(200, 120), (500, 400)]),
    );
    let middle_at_first = middle(&opened);
    for _ in 0..2 {
        let now = resized_by_itself(&session, opened.id);
        let (x, y) = middle(&now);
        assert!(
            x.abs_diff(middle_at_first.0) <= 1 && y.abs_diff(middle_at_first.1) <= 1,
            "the middle went from {middle_at_first:?} to {:?} at {}x{}",
            (x, y),
            now.width,
            now.height
        );
    }
}

#[test]
fn a_window_opens_in_the_middle_whatever_its_app_s_last_one_did() {
    let session = Session::start();
    let (width, height) = session.size;
    let middle_of_screen = (width / 2, height / 2);
    let (client, first) = session.open_window(Solid::new("red", 0xFF0000).size(300, 200));
    assert_eq!(middle(&first), middle_of_screen);
    session.move_window(first.id, 100, 80);
    session.settle();
    session.request(Request::Close(first.id));
    drop(client);
    session.wait_count(0);
    let (_client, again) = session.open_window(Solid::new("red", 0xFF0000).size(300, 200));
    session.settle();
    assert_eq!(middle(&session.window(again.id)), middle_of_screen);
}

fn cascading() -> Session {
    Session::configured(|config| config.desktop.behaviour.cascade_windows = true)
}

#[test]
fn cascaded_a_window_opens_a_step_down_and_across_from_the_last() {
    let session = cascading();
    let (width, height) = session.size;
    let (_first_client, first) = session.open_window(Solid::new("red", 0xFF0000).size(300, 200));
    assert_eq!(
        middle(&first),
        (width / 2, height / 2),
        "the first not in the middle"
    );
    let (_second_client, second) = session.open_window(Solid::new("blue", 0x0000FF).size(200, 100));
    assert_eq!((second.x, second.y), (first.x + 40, first.y + 40));
    let (_third_client, third) = session.open_window(Solid::new("green", 0x00FF00).size(300, 200));
    assert_eq!((third.x, third.y), (second.x + 40, second.y + 40));
}

#[test]
fn cascaded_a_window_past_the_edge_wraps_inside_workarea() {
    let session = cascading();
    let (width, height) = session.size;
    let (_first_client, first) = session.open_window(Solid::new("red", 0xFF0000).size(300, 200));
    session.move_window(first.id, width - 320, height - 260);
    session.settle();
    let (_second_client, second) = session.open_window(Solid::new("blue", 0x0000FF).size(300, 200));
    assert!(
        second.x >= 0
            && second.y >= 0
            && second.x + second.width <= width
            && second.y + second.height <= height,
        "wrapped window escaped output: {second:?}"
    );
    assert_ne!(
        (second.x, second.y),
        (width - 320, height - 260),
        "wrapped window must not collide with the front window"
    );
}

#[test]
fn cascaded_ten_windows_respect_workarea_with_distinct_positions_and_modals_stay_on_parent() {
    use support::solid::Layered;
    use wayland_protocols_wlr::layer_shell::v1::client::{
        zwlr_layer_shell_v1::Layer, zwlr_layer_surface_v1::Anchor,
    };

    let session = Session::start();
    let (width, height) = session.size;
    let bar = session.open(
        Solid::new("bar", 0x20_2020)
            .size(width, 36)
            .layered(Layered {
                layer: Layer::Top,
                anchor: Anchor::Top | Anchor::Left | Anchor::Right,
                zone: 36,
                ..Layered::default()
            }),
    );
    bar.heard()
        .wait_for("top bar drawn", |heard| *heard == Heard::Drawn);
    session.settle();

    let mut clients = Vec::new();
    let mut positions = Vec::new();
    for i in 0..10 {
        let name = format!("cascade-{i}");
        let (client, win) = session.open_window(Solid::new(&name, 0x30_60C0).size(360, 220));
        assert!(
            win.x >= 0 && win.y >= 36 && win.x + win.width <= width && win.y + win.height <= height,
            "window {i} at ({}, {}) {}x{} escaped workarea below 36px top bar",
            win.x,
            win.y,
            win.width,
            win.height
        );
        assert!(
            !positions.contains(&(win.x, win.y)),
            "window {i} collided at ({}, {}) with {positions:?}",
            win.x,
            win.y
        );
        positions.push((win.x, win.y));
        clients.push(client);
    }

    let modal_client = session.open(
        Solid::new("parent", 0xFF0000)
            .size(400, 300)
            .with_modal_child(),
    );
    session.wait_count(12);
    session.settle();
    let windows = session.windows();
    let parent = windows
        .iter()
        .find(|w| w.app_id == "parent" && w.parent == 0)
        .expect("parent window");
    let dialog = windows
        .iter()
        .find(|w| w.parent == parent.id.0)
        .expect("modal dialog");
    assert_eq!(
        middle(dialog),
        middle(parent),
        "modal dialog must open centered on its parent, not cascaded"
    );
    drop((bar, modal_client, clients));
}

#[test]
fn cascaded_a_window_steps_from_the_one_in_use() {
    let session = cascading();
    let (_first_client, first) = session.open_window(Solid::new("red", 0xFF0000).size(300, 200));
    session.move_window(first.id, 100, 80);
    let (_second_client, second) = session.open_window(Solid::new("blue", 0x0000FF).size(200, 100));
    session.move_window(second.id, 500, 300);
    session.focus(first.id);
    session.settle();
    let (_third_client, third) = session.open_window(Solid::new("green", 0x00FF00).size(300, 200));
    assert_eq!((third.x, third.y), (140, 120));
}

#[test]
fn cascaded_a_window_stays_inside_as_it_grows() {
    let session = cascading();
    let (_, height) = session.size;
    let (_first_client, first) = session.open_window(Solid::new("red", 0xFF0000).size(300, 200));
    session.move_window(first.id, 300, 200);
    session.settle();
    let (_client, opened) = session.open_window(
        Solid::new("blue", 0x0000FF)
            .size(200, 100)
            .resizing_on_keys(&[(500, 400)]),
    );
    assert_eq!((opened.x, opened.y), (340, 240));
    let grown = resized_by_itself(&session, opened.id);
    assert_eq!((grown.x, grown.y), (340, height - grown.height));
}

#[test]
fn a_maximized_window_resized_takes_that_size_once_put_back() {
    let session = Session::maximizing();
    let (width, height) = session.size;
    let (_client, window) = session.open_window(Solid::new("red", 0xFF0000).size(300, 200));
    session.maximize(window.id, Switch::On);
    session.request(Request::Resize {
        window: window.id,
        width: 400,
        height: 340,
    });
    session.settle();
    assert_eq!(frame(&session.window(window.id)), (0, 0, width, height));
    session.maximize(window.id, Switch::Off);
    session.settle();
    let restored = session.window(window.id);
    assert_eq!((restored.width, restored.height), (400, 340));
}

#[test]
fn a_window_moved_by_hand_keeps_its_top_left_as_it_resizes_itself() {
    let session = Session::start();
    let (_client, opened) = session.open_window(
        Solid::new("red", 0xFF0000)
            .size(340, 260)
            .resizing_on_keys(&[(200, 120)]),
    );
    session.move_window(opened.id, 100, 80);
    session.settle();
    let now = resized_by_itself(&session, opened.id);
    assert_eq!((now.x, now.y), (100, 80));
}

#[test]
fn a_window_maximized_and_restored_keeps_its_top_left_as_it_resizes_itself() {
    let session = Session::maximizing();
    let (_client, opened) = session.open_window(
        Solid::new("red", 0xFF0000)
            .size(340, 260)
            .resizing_on_keys(&[(200, 120)]),
    );
    session.maximize(opened.id, Switch::On);
    session.settle();
    session.maximize(opened.id, Switch::Off);
    session.settle();
    let restored = session.window(opened.id);
    let now = resized_by_itself(&session, opened.id);
    assert_eq!((now.x, now.y), (restored.x, restored.y));
}

#[test]
fn a_window_rounding_its_size_put_back_floats_as_it_then_resizes_itself() {
    let session = Session::maximizing();
    let (_client, opened) = session.open_window(
        Solid::new("red", 0xFF0000)
            .size(300, 200)
            .maximized_at_start()
            .in_cells_of(7)
            .resizing_on_keys(&[(420, 280)]),
    );
    session.maximize(opened.id, Switch::Off);
    session.settle();
    let grown = resized_by_itself(&session, opened.id);
    assert_eq!((grown.width, grown.height), (420, 320));
    session.maximize(opened.id, Switch::On);
    session.settle();
    session.maximize(opened.id, Switch::Off);
    session.settle();
    let restored = session.window(opened.id);
    assert_eq!((restored.width, restored.height), (420, 320));
}

#[test]
fn a_dialog_with_a_parent_keeps_its_top_left_as_it_resizes_itself() {
    let session = Session::start();
    let _client = session.open(
        Solid::new("family", 0xFF0000)
            .size(500, 400)
            .with_child()
            .resizing_on_keys(&[(100, 60)]),
    );
    session.wait_count(2);
    session.settle();
    let child = session
        .windows()
        .into_iter()
        .find(|window| window.parent != 0)
        .expect("the child");
    let now = resized_by_itself(&session, child.id);
    assert_eq!((now.x, now.y), (child.x, child.y));
}

#[test]
fn a_window_opening_larger_than_the_screen_fits_in_it_in_the_middle() {
    let session = Session::start();
    let (width, height) = session.size;
    let (_client, window) = session.open_window(Solid::new("large", 0xFF0000).size(2000, 1500));
    session.settle();
    let window = session.window(window.id);
    assert_eq!((window.width, window.height), (width, height), "{window:?}");
    assert_eq!(middle(&window), (width / 2, height / 2));
}

#[test]
fn maximized_again_before_its_client_shrank_a_window_still_comes_back_to_its_size() {
    let session = Session::maximizing();
    let (_client, window) =
        session.open_window(Solid::new("red", 0xFF0000).size(300, 200).lagging(3));
    session.maximize(window.id, Switch::On);
    session.settle();
    session.maximize(window.id, Switch::Off);
    session.maximize(window.id, Switch::On);
    session.settle();
    session.maximize(window.id, Switch::Off);
    session.settle();
    assert_eq!(frame(&session.window(window.id)), frame(&window));
}

#[test]
fn tiled_straight_from_maximized_a_window_comes_back_to_its_own_size() {
    let session = Session::maximizing();
    let (_client, window) = session.open_window(Solid::new("red", 0xFF0000).size(300, 200));
    session.maximize(window.id, Switch::On);
    session.settle();
    session.chord(&["Super_L", "Left"]);
    session.settle();
    session.chord(&["Super_L", "Down"]);
    session.settle();
    let back = session.window(window.id);
    assert_eq!((back.width, back.height), (window.width, window.height));
}

fn two_thirds(session: &Session) -> (i32, i32, i32, i32) {
    let (width, height) = session.size;
    let (w, h) = (width * 2 / 3, height * 2 / 3);
    ((width - w) / 2, (height - h) / 2, w, h)
}

#[test]
fn a_window_maximized_since_before_it_opened_comes_back_smaller_and_in_the_middle() {
    let session = Session::maximizing();
    let (_client, window) = session.open_window(
        Solid::new("restored", 0xFF0000)
            .size(300, 200)
            .maximized_at_start()
            .keeping_size(),
    );
    session.settle();
    assert!(session.window(window.id).maximized);
    session.maximize(window.id, Switch::Off);
    session.settle();
    let back = session.window(window.id);
    assert!(!back.maximized);
    assert_eq!(frame(&back), two_thirds(&session));
}

#[test]
fn a_window_asked_for_wrongly_ends_its_client() {
    use Misuse::*;
    let session = Session::start();
    for misuse in [
        SecondXdgSurface,
        SurfaceWithBuffer,
        SecondToplevel,
        PopupAfterToplevel,
        IncompletePositioner,
        OwnPopupParent,
        SurfaceBeforeRoleObject,
        WmBaseBeforeSurfaces,
        GeometryBeforeRole,
        ZeroGeometry,
        UnsentConfigure,
        SameConfigureTwice,
        CommitWithoutRole,
        BufferBeforeAck,
        PopupWithoutParent,
        NegativeMinSize,
        MaxUnderMin,
        ZeroSizePositioner,
        NegativeAnchorRect,
        UnknownAnchor,
        UnknownGravity,
        UnknownAdjustment,
        UnknownResizeEdge,
        OwnParent,
        DescendantParent,
        GrabWhenMapped,
        DestroyBeforeChildPopup,
        GrabWithChildPopup,
        SecondDecoration,
        ToplevelBeforeDecoration,
        UnknownMode,
        DecorationAfterBuffer,
        SecondDialog,
        PopupsNestedTooDeep,
    ] {
        let error = xdg::misuse(session.connect(), misuse)
            .unwrap_or_else(|| panic!("{misuse:?} was let through"));
        assert_eq!(
            (error.object_interface.as_str(), error.code),
            xdg::expected(misuse),
            "{misuse:?}: {}",
            error.message
        );
    }
    // A rectangle of no height is a line, which a popup may point at.
    assert!(xdg::anchor_to_a_line(session.connect()).is_none());
    assert!(session.alive());
}

#[test]
fn a_window_its_client_unmaps_is_gone_until_it_maps_again() {
    let session = Session::start();
    let mut window = xdg::Window::new(session.connect(), "unmapped", (300, 200), false);
    let shown = session.wait_window("unmapped");
    session.maximize(shown.id, Switch::On);
    window.unmap();
    session.settle();
    assert!(session.windows().iter().all(|other| other.id != shown.id));
    // The configure sent before it unmapped may still be acked.
    assert!(window.ack_last().is_none());

    window.remap();
    assert_eq!(session.wait_window("unmapped").id, shown.id);
}

#[test]
fn a_popup_sticking_out_of_its_output_is_moved_back_on_it() {
    let session = Session::start();
    let (width, _) = session.size;
    let mut window = xdg::Window::fullscreen(session.connect(), "placing");
    session.wait_window("placing");
    // From the window's right edge, going right: slid back left until its
    // right edge is the output's, and no further.
    let slid = window.popup(
        (width - 10, 10, 10, 10),
        (100, 50),
        ConstraintAdjustment::SlideX,
    );
    assert_eq!(window.placed(&slid), (width - 100, 10, 100, 50));
    // One open from it is kept on the output from where its parent is.
    let nested = window.nested_popup(
        &slid,
        (90, 0, 10, 10),
        (100, 50),
        ConstraintAdjustment::SlideX,
    );
    assert_eq!(window.placed(&nested), (0, 0, 100, 50));
    // Flipped to the left of its anchor, where it fits.
    let flipped = window.popup(
        (width - 10, 10, 10, 10),
        (100, 50),
        ConstraintAdjustment::FlipX | ConstraintAdjustment::SlideX,
    );
    assert_eq!(window.placed(&flipped), (width - 110, 10, 100, 50));
}

#[test]
fn a_popup_unmapped_and_committed_again_is_placed_again() {
    let session = Session::start();
    let mut window = xdg::Window::new(session.connect(), "remapping", (300, 200), false);
    session.wait_window("remapping");
    let popup = window.popup((10, 10, 10, 10), (50, 50), ConstraintAdjustment::empty());
    let placed = window.placed(&popup);
    let again = window
        .remap_popup(&popup)
        .unwrap_or_else(|error| panic!("ended: {}", error.message));
    assert_eq!(again, placed);
}

#[test]
fn the_popups_of_a_window_unmapped_are_dismissed() {
    let session = Session::start();
    let mut window = xdg::Window::new(session.connect(), "dismissing", (300, 200), false);
    session.wait_window("dismissing");
    let popup = window.popup((10, 10, 10, 10), (50, 50), ConstraintAdjustment::empty());
    let nested = window.nested_popup(
        &popup,
        (10, 10, 10, 10),
        (50, 50),
        ConstraintAdjustment::empty(),
    );
    assert!(!window.dismissed(&popup));
    window.unmap();
    assert!(window.dismissed(&nested));
    assert!(window.dismissed(&popup));
}

#[test]
fn a_popup_is_kept_on_the_output_from_where_its_window_is_and_drawn_there() {
    let session = Session::start();
    let (width, _) = session.size;
    let mut window = xdg::Window::new(session.connect(), "moved", (300, 200), false);
    let id = session.wait_window("moved").id;
    session.move_window(id, width - 400, 100);
    session.settle();
    let moved = session.window(id);
    assert_eq!((moved.x, moved.width), (width - 400, 300));
    // Going right from the window's right edge, slid back left until its
    // right edge is the output's.
    let popup = window.popup((290, 10, 10, 10), (200, 50), ConstraintAdjustment::SlideX);
    assert_eq!(window.placed(&popup), (200, 10, 200, 50));
    session.settle();
    let shot = session.screenshot();
    let grey = [0x80; 3];
    assert_color(&shot, (width - 50, moved.y + 35), grey);
    assert_color(&shot, (width - 50, moved.y + 80), BACKGROUND);
}

#[test]
fn a_window_popup_stays_clear_of_a_top_layer_exclusive_zone() {
    use support::{Heard, solid::Layered};
    use wayland_protocols_wlr::layer_shell::v1::client::{
        zwlr_layer_shell_v1::Layer, zwlr_layer_surface_v1::Anchor,
    };
    let session = Session::start();
    let bar = session.open(
        Solid::new("top-bar", 0x3060C0)
            .size(300, 40)
            .layered(Layered {
                layer: Layer::Top,
                anchor: Anchor::Top | Anchor::Left | Anchor::Right,
                zone: 40,
                ..Layered::default()
            }),
    );
    bar.heard()
        .wait_for("top bar drawn", |heard| *heard == Heard::Drawn);
    session.settle();
    let mut window = xdg::Window::new(session.connect(), "under-bar", (300, 200), false);
    let id = session.wait_window("under-bar").id;
    session.move_window(id, 100, 50);
    session.settle();
    // Popup anchored near the top of the window asking to extend above it
    // slides down to stay below the 40 px top panel exclusive zone.
    let popup = window.popup((10, -30, 10, 10), (100, 60), ConstraintAdjustment::SlideY);
    let (_, y, _, _) = window.placed(&popup);
    assert!(
        50 + y >= 40,
        "popup top {} overlaps top panel exclusive zone 40",
        50 + y
    );
}

#[test]
fn a_window_whose_decoration_object_goes_draws_its_own_frame() {
    let session = Session::start();
    let mut window = xdg::Window::new(session.connect(), "undecorated", (300, 200), true);
    let framed = session.wait_window("undecorated");
    // The titlebar over the client's 200 rows.
    assert_eq!(framed.height, 240);
    window.drop_decoration();
    session.settle();
    assert_eq!(session.window(framed.id).height, 200);
}

#[test]
fn a_decoration_object_made_again_is_told_the_mode() {
    let session = Session::start();
    let mut window = xdg::Window::new(session.connect(), "redecorated", (300, 200), true);
    session.wait_window("redecorated");
    assert_eq!(window.decorate_again(), Some(Mode::ServerSide));
}

#[test]
fn a_decoration_object_is_told_the_mode_once() {
    let session = Session::start();
    let mut window = xdg::Window::new(session.connect(), "told once", (300, 200), true);
    let id = session.wait_window("told once").id;
    for switch in [Switch::On, Switch::Off] {
        session.maximize(id, switch);
        window.draw();
        session.settle();
        assert_eq!(session.window(id).maximized, matches!(switch, Switch::On));
    }
    assert_eq!(window.modes_told(), [Mode::ServerSide]);
}

#[test]
fn the_windows_belonging_to_one_unmapped_belong_to_its_parent() {
    let session = Session::start();
    let mut window = xdg::Window::new(session.connect(), "eldest", (300, 200), false);
    let eldest = session.wait_window("eldest");
    let middle = window.child("middle", None);
    let youngest = window.child("youngest", Some(&middle));
    let middle_id = session.wait_window("middle").id;
    assert_eq!(session.wait_window("youngest").parent, middle_id.0);
    window.unmap_child(&middle);
    session.settle();
    assert_eq!(session.wait_window("youngest").parent, eldest.id.0);
    // An unmapped window is as good as no parent.
    window.set_child_parent(&youngest, &middle);
    session.settle();
    assert_eq!(session.wait_window("youngest").parent, 0);
    // Unmapping forgot the parent it had.
    window.remap_child(&middle);
    assert_eq!(session.wait_window("middle").parent, 0);
}

#[test]
fn a_window_is_modal_while_its_dialog_object_says_so() {
    let session = Session::start();
    let mut window = xdg::Window::new(session.connect(), "dialog", (300, 200), false);
    let id = session.wait_window("dialog").id;
    let dialog = window.dialog(true);
    assert!(session.window(id).modal);
    // Its role taken back to how it was made, the dialog object stays.
    window.unmap();
    window.remap();
    assert!(session.wait_window("dialog").modal);
    window.destroy_dialog(&dialog);
    assert!(!session.window(id).modal);
}

const SHELL_ACTIONS_XML: &str = r#"<node><interface name="org.gtk.Actions">
  <method name="Activate">
    <arg type="s" direction="in"/><arg type="av" direction="in"/>
    <arg type="a{sv}" direction="in"/>
  </method>
</interface></node>"#;

const MENU_BTN_LEFT: u32 = 0x110;

fn shell_session() -> (tempfile::TempDir, Bus, meridian_testing::Service, Session) {
    let directory = tempfile::tempdir().expect("a temp dir");
    let bus = Bus::start(directory.path());
    let shell = meridian_testing::Service::builder("org.hexmoss.meridian.Shell")
        .object("/org/hexmoss/meridian/Shell", SHELL_ACTIONS_XML, |_| {
            Ok(meridian_testing::Reply::empty())
        })
        .start(&bus.address);
    let address = bus.address.clone();
    let session = Session::configured(|config| {
        config
            .environment
            .push(("DBUS_SESSION_BUS_ADDRESS".into(), address.into()));
    });
    (directory, bus, shell, session)
}

fn shell_actions(shell: &meridian_testing::Service) -> Vec<String> {
    shell
        .calls_to("Activate")
        .iter()
        .filter_map(|call| {
            call.try_args::<(
                String,
                Vec<zbus::OwnedVariant>,
                std::collections::HashMap<String, zbus::OwnedVariant>,
            )>()
            .ok()
            .map(|(action, _, _)| action)
        })
        .collect()
}

fn flush_shell_actions(
    session: &Session,
    shell: &meridian_testing::Service,
    expected_mutes: usize,
) {
    session.key("XF86AudioMute", KeyAction::Tap);
    wait_until(
        || {
            shell_actions(shell)
                .iter()
                .filter(|action| action.as_str() == "volume-mute")
                .count()
                >= expected_mutes
        },
        "the shell actions flushed",
    );
}

fn window_menu_count(shell: &meridian_testing::Service) -> usize {
    shell_actions(shell)
        .iter()
        .filter(|action| action.as_str() == "window-menu")
        .count()
}

#[test]
fn window_menu_rejects_unowned_serials_and_keeps_pointer_grab() {
    let (_dir, _bus, shell, session) = shell_session();
    let mut victim = xdg::Window::new(session.connect(), "victim", (300, 200), false);
    victim.listen_pointer();
    let victim_id = session.wait_window("victim").id;
    session.move_window(victim_id, 60, 100);

    let mut attacker = xdg::Window::new(session.connect(), "attacker", (300, 200), false);
    attacker.listen_pointer();
    let attacker_id = session.wait_window("attacker").id;
    session.move_window(attacker_id, 460, 100);
    session.settle();

    attacker.show_window_menu(0, 10, 10);
    attacker.show_window_menu(999, 10, 10);
    flush_shell_actions(&session, &shell, 1);
    assert_eq!(window_menu_count(&shell), 0, "forged serial opened menu");

    let victim_info = session.window(victim_id);
    let attacker_info = session.window(attacker_id);
    session.request(Request::Pointer(PointerAction::MoveTo {
        x: f64::from(victim_info.x + 100),
        y: f64::from(victim_info.y + 100),
    }));
    session.request(Request::Pointer(PointerAction::Press(MENU_BTN_LEFT)));
    session.settle();
    let victim_serial = victim.last_press_serial().expect("victim press serial");

    attacker.show_window_menu(victim_serial, 10, 10);
    session.request(Request::Pointer(PointerAction::MoveTo {
        x: f64::from(attacker_info.x + 100),
        y: f64::from(attacker_info.y + 100),
    }));
    session.request(Request::Pointer(PointerAction::Release(MENU_BTN_LEFT)));
    session.settle();
    flush_shell_actions(&session, &shell, 2);
    assert_eq!(window_menu_count(&shell), 0, "stolen serial opened menu");
    assert_eq!(victim.button_releases(), 1, "victim lost pointer grab");

    session.click(attacker_info.x + 100, attacker_info.y + 100);
    session.settle();
    let attacker_serial = attacker.last_press_serial().expect("attacker press serial");
    attacker.show_window_menu(attacker_serial, 20, 30);
    wait_until(
        || window_menu_count(&shell) == 1,
        "valid serial opened menu",
    );
}

#[test]
fn window_menu_is_ignored_when_hidden_or_locked() {
    let (_dir, _bus, shell, session) = shell_session();
    let mut window = xdg::Window::new(session.connect(), "menu-app", (300, 200), false);
    window.listen_pointer();
    let id = session.wait_window("menu-app").id;
    session.move_window(id, 100, 100);
    session.settle();

    let info = session.window(id);
    session.click(info.x + 100, info.y + 100);
    session.settle();
    let serial = window.last_press_serial().expect("press serial");
    window.show_window_menu(serial, 20, 30);
    wait_until(|| window_menu_count(&shell) == 1, "initial menu shown");

    session.minimize(id, Switch::On);
    session.settle();
    window.show_window_menu(serial, 20, 30);
    flush_shell_actions(&session, &shell, 1);
    assert_eq!(window_menu_count(&shell), 1, "minimized window opened menu");

    session.minimize(id, Switch::Off);
    session.settle();
    let locker = Locker::lock(session.connect(), 0xC01C28);
    locker.wait_locked();
    window.show_window_menu(serial, 20, 30);
    flush_shell_actions(&session, &shell, 2);
    assert_eq!(window_menu_count(&shell), 1, "locked session opened menu");
    locker.unlock();
}

#[test]
fn a_popup_with_a_zero_size_anchor_rect_is_placed() {
    let session = Session::start();
    let mut window = xdg::Window::new(session.connect(), "point-menu", (300, 200), false);
    let id = session.wait_window("point-menu").id;
    session.move_window(id, 100, 100);
    session.settle();
    let popup = window.popup((40, 30, 0, 0), (100, 60), ConstraintAdjustment::empty());
    assert_eq!(window.placed(&popup), (40, 30, 100, 60));
    assert!(window.ended().is_none());
}

#[test]
fn fixed_size_window_refuses_maximize_tiling_resize_and_omits_maximize_capability() {
    let session = Session::start();
    let (client, window) = session.open_window(
        Solid::new("fixed-tool", 0x336699)
            .with_input()
            .size(360, 260)
            .min_size(360, 260)
            .max_size(360, 260),
    );
    let id = window.id;
    client
        .heard()
        .wait_for("non-maximizable capability", |heard| {
            matches!(heard, Heard::Maximizable(false))
        });
    session.move_window(id, 180, 140);
    session.settle();
    let initial = session.window(id);

    session.maximize(id, Switch::On);
    session.settle();
    let after_max = session.window(id);
    assert!(!after_max.maximized);
    assert_eq!(
        (after_max.width, after_max.height),
        (initial.width, initial.height)
    );

    session.chord(&["Super_L", "Left"]);
    session.settle();
    let after_tile = session.window(id);
    assert_eq!(
        (after_tile.width, after_tile.height),
        (initial.width, initial.height)
    );

    let right_edge = initial.x + initial.width + 2;
    let mid_y = initial.y + initial.height / 2;
    session.drag((right_edge, mid_y), (right_edge + 120, mid_y));
    session.settle();
    let after_resize = session.window(id);
    assert_eq!(
        (after_resize.width, after_resize.height),
        (initial.width, initial.height)
    );
}

#[test]
fn max_size_below_work_area_omits_maximize_capability_and_allows_bounded_resize() {
    let session = Session::start();
    let (client, window) = session.open_window(
        Solid::new("bounded-tool", 0x339966)
            .with_input()
            .size(360, 260)
            .min_size(240, 200)
            .max_size(500, 400),
    );
    let id = window.id;
    client
        .heard()
        .wait_for("non-maximizable capability", |heard| {
            matches!(heard, Heard::Maximizable(false))
        });
    session.move_window(id, 120, 100);
    session.settle();

    session.maximize(id, Switch::On);
    session.settle();
    assert!(!session.window(id).maximized);

    let before = session.window(id);
    let right_edge = before.x + before.width + 2;
    let mid_y = before.y + before.height / 2;
    session.drag((right_edge, mid_y), (right_edge + 300, mid_y));
    session.settle();
    let after = session.window(id);
    assert!(after.width > before.width);
    assert!(after.width <= 500);
}

#[test]
fn resizable_window_keeps_maximize_capability_tiling_and_resize() {
    let session = Session::start();
    let (client, window) = session.open_window(
        Solid::new("normal-app", 0x996633)
            .with_input()
            .size(360, 260),
    );
    let id = window.id;
    client.heard().wait_for("maximizable capability", |heard| {
        matches!(heard, Heard::Maximizable(true))
    });
    session.move_window(id, 180, 140);
    session.settle();

    session.maximize(id, Switch::On);
    session.settle();
    assert!(session.window(id).maximized);

    session.maximize(id, Switch::Off);
    session.settle();
    assert!(!session.window(id).maximized);

    let floating = session.window(id);
    session.chord(&["Super_L", "Left"]);
    session.settle();
    let tiled = session.window(id);
    assert_ne!(tiled.width, floating.width);

    let (client2, window2) = session.open_window(
        Solid::new("normal-resize", 0x663399)
            .with_input()
            .size(360, 260),
    );
    let id2 = window2.id;
    client2.heard().wait_for("maximizable capability", |heard| {
        matches!(heard, Heard::Maximizable(true))
    });
    session.move_window(id2, 180, 140);
    session.settle();
    let before = session.window(id2);
    let right_edge = before.x + before.width + 2;
    let mid_y = before.y + before.height / 2;
    session.drag((right_edge, mid_y), (right_edge + 100, mid_y));
    session.settle();
    assert!(session.window(id2).width > before.width);
}

fn window_menu_payloads(
    shell: &meridian_testing::Service,
) -> Vec<std::collections::HashMap<String, zbus::OwnedVariant>> {
    shell
        .calls_to("Activate")
        .iter()
        .filter_map(|call| {
            let (action, params, _) = call
                .try_args::<(
                    String,
                    Vec<zbus::OwnedVariant>,
                    std::collections::HashMap<String, zbus::OwnedVariant>,
                )>()
                .ok()?;
            if action != "window-menu" {
                return None;
            }
            let first = params.into_iter().next()?;
            std::collections::HashMap::<String, zbus::OwnedVariant>::try_from(first).ok()
        })
        .collect()
}

fn open_window_menu_with_super_middle(session: &Session, id: WindowId) {
    const MENU_BTN_MIDDLE: u32 = 0x112;
    let info = session.window(id);
    let (x, y) = (
        f64::from(info.x + info.width / 2),
        f64::from(info.y + info.height / 2),
    );
    session.request(Request::Pointer(PointerAction::MoveTo { x, y }));
    session.key("Super_L", KeyAction::Press);
    session.request(Request::Pointer(PointerAction::Press(MENU_BTN_MIDDLE)));
    session.request(Request::Pointer(PointerAction::Release(MENU_BTN_MIDDLE)));
    session.key("Super_L", KeyAction::Release);
    session.settle();
}

#[test]
fn window_menu_reports_can_maximize_for_fixed_bounded_and_resizable_windows() {
    let (_dir, _bus, shell, session) = shell_session();
    let cases = [
        (
            Solid::new("fixed-menu", 0x336699)
                .with_input()
                .size(360, 260)
                .min_size(360, 260)
                .max_size(360, 260),
            false,
        ),
        (
            Solid::new("bounded-menu", 0x339966)
                .with_input()
                .size(360, 260)
                .min_size(240, 200)
                .max_size(500, 400),
            false,
        ),
        (
            Solid::new("resizable-menu", 0x996633)
                .with_input()
                .size(360, 260),
            true,
        ),
    ];

    for (index, (spec, expected)) in cases.into_iter().enumerate() {
        let (_client, window) = session.open_window(spec);
        session.move_window(window.id, 140, 120);
        session.settle();
        open_window_menu_with_super_middle(&session, window.id);
        let target_count = index + 1;
        wait_until(
            || window_menu_payloads(&shell).len() >= target_count,
            "window-menu payload delivered",
        );
        let payloads = window_menu_payloads(&shell);
        let latest = &payloads[target_count - 1];
        let can_maximize = latest
            .get("can-maximize")
            .and_then(|value| value.downcast_ref::<bool>().ok());
        assert_eq!(can_maximize, Some(expected), "case {index}: {latest:?}");
    }
}

#[test]
fn floating_window_clears_constrained_states_and_tiled_window_sets_them() {
    let session = Session::start();
    let (client, win) = session.open_window(
        Solid::new("constrained-test", 0xFF0000)
            .with_input()
            .decorations(Decorations::Client)
            .size(360, 260),
    );
    let latest_states = |since: usize| {
        client.heard().heard()[since..]
            .iter()
            .rev()
            .find_map(|heard| match heard {
                support::Heard::ConfigureStates { tiled, constrained } => {
                    Some((*tiled, *constrained))
                }
                _ => None,
            })
    };
    assert_eq!(
        latest_states(0),
        Some((true, false)),
        "floating client-decorated window must set TILED for shadow suppression without CONSTRAINED"
    );

    let mark = client.heard().mark();
    session.request(Request::Resize {
        window: win.id,
        width: 420,
        height: 300,
    });
    session.settle();
    assert_eq!(
        latest_states(mark),
        Some((true, false)),
        "floating resize must keep CONSTRAINED cleared"
    );

    let mark = client.heard().mark();
    session.chord(&["Super_L", "Left"]);
    session.settle();
    assert_eq!(
        latest_states(mark),
        Some((true, true)),
        "tiled window must set CONSTRAINED states"
    );

    let mark = client.heard().mark();
    session.chord(&["Super_L", "Down"]);
    session.settle();
    assert_eq!(
        latest_states(mark),
        Some((true, false)),
        "untiling window must clear CONSTRAINED states"
    );
}

#[test]
fn floating_self_resize_clears_stale_asked_size_before_later_configures() {
    let session = Session::start();
    let (red_client, red) = session.open_window(
        Solid::new("red", 0xFF0000)
            .decorations(Decorations::Client)
            .size(340, 260)
            .resizing_on_keys(&[(500, 400)]),
    );
    let (_other_client, other) = session.open_window(
        Solid::new("other", 0x0000FF)
            .decorations(Decorations::Client)
            .size(300, 200),
    );
    session.focus(red.id);
    session.settle();

    session.request(Request::Resize {
        window: red.id,
        width: 380,
        height: 300,
    });
    session.settle();
    assert_eq!(
        (session.window(red.id).width, session.window(red.id).height),
        (380, 300)
    );

    let resized = resized_by_itself(&session, red.id);
    assert_eq!((resized.width, resized.height), (500, 400));

    let mark = red_client.heard().mark();
    session.focus(other.id);
    session.settle();
    session.focus(red.id);
    session.settle();

    let configures: Vec<(i32, i32)> = red_client.heard().heard()[mark..]
        .iter()
        .filter_map(|heard| match heard {
            support::Heard::Configured(width, height) => Some((*width, *height)),
            _ => None,
        })
        .collect();
    assert!(
        !configures.is_empty(),
        "focus cycle must emit at least one configure"
    );
    assert!(
        configures.iter().all(|&size| size == (0, 0)),
        "later focus configures must not echo stale asked_size: {configures:?}"
    );
}

#[track_caller]
fn wait_suspended(client: &Running, mark: usize, expected: bool, what: &str) {
    client
        .heard()
        .wait_since(mark, what, |heard| *heard == Heard::Suspended(expected));
}

fn heard_suspended_since(client: &Running, mark: usize, expected: bool) -> bool {
    client.heard().heard()[mark..]
        .iter()
        .any(|heard| *heard == Heard::Suspended(expected))
}

fn configure_count_since(client: &Running, mark: usize) -> usize {
    client.heard().heard()[mark..]
        .iter()
        .filter(|heard| matches!(heard, Heard::Configured(..)))
        .count()
}

#[test]
fn minimized_window_suspends_and_restores_without_redundant_configures() {
    let session = Session::start();
    let (client, window) =
        session.open_window(Solid::new("red", 0xFF0000).with_input().size(300, 200));
    assert!(!heard_suspended_since(&client, 0, true));

    let mark = client.heard().mark();
    session.minimize(window.id, Switch::On);
    session.settle();
    wait_suspended(&client, mark, true, "suspended after minimize");

    let idle_mark = client.heard().mark();
    session.settle();
    assert_eq!(
        configure_count_since(&client, idle_mark),
        0,
        "steady minimized window must not receive redundant configures"
    );

    let mark = client.heard().mark();
    session.minimize(window.id, Switch::Off);
    session.settle();
    wait_suspended(&client, mark, false, "resumed after restore");
}

#[test]
fn off_workspace_window_suspends_while_sticky_window_stays_unsuspended() {
    let session = Session::start();
    let (red_client, _red) =
        session.open_window(Solid::new("red", 0xFF0000).with_input().size(240, 180));
    let (blue_client, blue) =
        session.open_window(Solid::new("blue", 0x0000FF).with_input().size(240, 180));
    session.request(Request::Sticky(blue.id, Switch::On));
    session.settle();

    let red_mark = red_client.heard().mark();
    let blue_mark = blue_client.heard().mark();
    session.request(Request::Workspaces(Some(2)));
    session.settle();
    wait_suspended(
        &red_client,
        red_mark,
        true,
        "off-workspace window suspended",
    );
    session.settle();
    assert!(
        !heard_suspended_since(&blue_client, blue_mark, true),
        "sticky window must stay unsuspended across workspace switches"
    );

    let red_mark = red_client.heard().mark();
    session.request(Request::Workspaces(Some(1)));
    session.settle();
    wait_suspended(&red_client, red_mark, false, "returning window unsuspended");
    assert!(
        !heard_suspended_since(&blue_client, blue_mark, true),
        "sticky window must never suspend on ordinary workspaces"
    );
}

#[test]
fn opaque_fullscreen_cover_suspends_hidden_window_and_uncovers_it() {
    let session = Session::start();
    let (red_client, _red) =
        session.open_window(Solid::new("red", 0xFF0000).with_input().size(300, 200));
    let (blue_client, blue) =
        session.open_window(Solid::new("blue", 0x0000FF).with_input().size(300, 200));
    session.focus(blue.id);
    session.settle();

    let red_mark = red_client.heard().mark();
    let blue_mark = blue_client.heard().mark();
    session.fullscreen(blue.id, Switch::On);
    session.settle();
    wait_suspended(&red_client, red_mark, true, "covered window suspended");
    assert!(
        !heard_suspended_since(&blue_client, blue_mark, true),
        "covering fullscreen window must stay unsuspended"
    );

    let red_mark = red_client.heard().mark();
    session.fullscreen(blue.id, Switch::Off);
    session.settle();
    wait_suspended(&red_client, red_mark, false, "uncovered window resumed");
}

#[test]
fn locked_session_suspends_windows_and_unlock_resumes_them() {
    let session = Session::start();
    let (client, _window) =
        session.open_window(Solid::new("red", 0xFF0000).with_input().size(300, 200));

    let mark = client.heard().mark();
    let locker = Locker::lock(session.connect(), 0xC01C28);
    locker.wait_locked();
    session.settle();
    wait_suspended(&client, mark, true, "window suspended under session lock");

    let mark = client.heard().mark();
    locker.unlock();
    session.settle();
    wait_suspended(&client, mark, false, "window resumed after unlock");
}

#[test]
fn unlit_output_and_vt_switch_suspend_windows_and_resume_them() {
    let session = Session::configured(|config| {
        config.backend = BackendKind::Headless { outputs: 2 };
        config.output_size = Some(Size::from((800, 600)));
    });
    let mut outputs = session.outputs();
    outputs.sort_by_key(|output| output.x);
    let right = outputs[1].name.clone();

    let (left_client, left_win) =
        session.open_window(Solid::new("left", 0xFF0000).with_input().size(300, 200));
    let (right_client, right_win) =
        session.open_window(Solid::new("right", 0x0000FF).with_input().size(300, 200));
    session.move_window(left_win.id, 100, 100);
    session.move_window(right_win.id, 900, 100);
    session.settle();

    let left_mark = left_client.heard().mark();
    let right_mark = right_client.heard().mark();
    assert!(displays::set_power(session.connect(), &right, false));
    session.settle();
    wait_suspended(
        &right_client,
        right_mark,
        true,
        "window on dark output suspended",
    );
    assert!(
        !heard_suspended_since(&left_client, left_mark, true),
        "window on lit output must stay unsuspended when another output goes dark"
    );

    let right_mark = right_client.heard().mark();
    assert!(displays::set_power(session.connect(), &right, true));
    session.settle();
    wait_suspended(
        &right_client,
        right_mark,
        false,
        "window on relit output resumed",
    );

    let left_mark = left_client.heard().mark();
    let right_mark = right_client.heard().mark();
    session.request(Request::Fake(Fake::Away(true)));
    session.settle();
    wait_suspended(&left_client, left_mark, true, "left window suspended away");
    wait_suspended(
        &right_client,
        right_mark,
        true,
        "right window suspended away",
    );

    let left_mark = left_client.heard().mark();
    let right_mark = right_client.heard().mark();
    session.request(Request::Fake(Fake::Away(false)));
    session.settle();
    wait_suspended(
        &left_client,
        left_mark,
        false,
        "left window resumed on return",
    );
    wait_suspended(
        &right_client,
        right_mark,
        false,
        "right window resumed on return",
    );
}

#[test]
fn captured_window_stays_unsuspended_while_hidden_and_suspends_when_capture_ends() {
    let session = Session::start();
    let (client, window) =
        session.open_window(Solid::new("red", 0xFF0000).with_input().size(300, 200));
    let capture = Capture::new(session.connect(), &Source::Window("red"));
    let _ = capture.take();

    let mark = client.heard().mark();
    session.minimize(window.id, Switch::On);
    session.settle();
    client
        .heard()
        .wait_since(mark, "unfocus configure on minimize", |heard| {
            matches!(heard, Heard::Configured(..))
        });
    assert!(
        !heard_suspended_since(&client, mark, true),
        "actively captured window must not suspend while minimized"
    );

    let end_mark = client.heard().mark();
    capture.end();
    drop(capture);
    session.settle();
    wait_suspended(
        &client,
        end_mark,
        true,
        "minimized window suspends after capture ends",
    );
}

#[test]
fn xdg_toplevel_before_v6_receives_no_redundant_configures_when_hidden() {
    let session = Session::start();
    let (legacy_client, _legacy) = session.open_window(
        Solid::new("legacy", 0xFF0000)
            .with_input()
            .xdg_version(5)
            .size(240, 180),
    );
    let (modern_client, modern) =
        session.open_window(Solid::new("modern", 0x0000FF).with_input().size(240, 180));
    session.focus(modern.id);
    session.settle();

    let legacy_mark = legacy_client.heard().mark();
    let modern_mark = modern_client.heard().mark();
    session.request(Request::Workspaces(Some(2)));
    session.settle();
    wait_suspended(&modern_client, modern_mark, true, "v7 client suspended");

    let modern_mark = modern_client.heard().mark();
    session.request(Request::Workspaces(Some(1)));
    session.settle();
    wait_suspended(&modern_client, modern_mark, false, "v7 client resumed");
    session.settle();

    assert_eq!(
        configure_count_since(&legacy_client, legacy_mark),
        0,
        "xdg_toplevel < v6 client must not receive redundant no-op configures for Suspended"
    );
}

#[test]
fn single_axis_fixed_and_oversized_min_windows_refuse_tiling_and_maximize() {
    let session = Session::start();
    // Single-axis fixed width (360) with variable height (300..=720).
    let (docked_client, docked) = session.open_window(
        Solid::new("single-axis-fixed", 0x336699)
            .with_input()
            .decorations(Decorations::Client)
            .size(360, 480)
            .min_size(360, 300)
            .max_size(360, 720),
    );
    docked_client
        .heard()
        .wait_for("non-maximizable capability", |heard| {
            matches!(heard, Heard::Maximizable(false))
        });
    session.move_window(docked.id, 120, 80);
    session.settle();
    let before_docked = session.window(docked.id);
    session.chord(&["Super_L", "Left"]);
    session.settle();
    let after_docked = session.window(docked.id);
    assert_eq!(
        (after_docked.width, after_docked.height),
        (before_docked.width, before_docked.height),
        "single-axis fixed window must not tile into half-screen"
    );
    assert!(!after_docked.maximized);

    // Wide min_size (600) fits maximized (944) on 960x640, but exceeds half tile (468).
    let (_wide_client, wide) = session.open_window(
        Solid::new("wide-min", 0x339966)
            .with_input()
            .decorations(Decorations::Client)
            .size(600, 300)
            .min_size(600, 300),
    );
    session.move_window(wide.id, 100, 100);
    session.settle();
    let before_wide = session.window(wide.id);
    session.chord(&["Super_L", "Left"]);
    session.settle();
    let after_wide = session.window(wide.id);
    assert_eq!(
        (after_wide.width, after_wide.height),
        (before_wide.width, before_wide.height),
        "window whose min_size exceeds tile width must refuse tiling"
    );

    // Min width larger than the 960px display must refuse maximizing too.
    let (huge_client, huge) = session.open_window(
        Solid::new("oversized-min", 0x993366)
            .with_input()
            .decorations(Decorations::Client)
            .size(980, 300)
            .min_size(980, 300),
    );
    huge_client.heard().wait_for(
        "non-maximizable capability for oversized min_size",
        |heard| matches!(heard, Heard::Maximizable(false)),
    );
    session.maximize(huge.id, Switch::On);
    session.settle();
    assert!(!session.window(huge.id).maximized);
}

#[test]
fn made_up_floating_clamps_to_window_size_limits() {
    let session = Session::start();
    let output = session.outputs()[0].name.clone();
    let (client, window) = session.open_window(
        Solid::new("limited-full", 0x2266AA)
            .with_input()
            .decorations(Decorations::Client)
            .size(300, 200)
            .min_size(200, 150)
            .max_size(320, 220)
            .fullscreen_on(&output),
    );
    wait_until(
        || session.window(window.id).fullscreen,
        "window starts fullscreen",
    );
    let mark = client.heard().mark();
    session.fullscreen(window.id, Switch::Off);
    session.settle();
    let configured: Vec<(i32, i32)> = client.heard().heard()[mark..]
        .iter()
        .filter_map(|heard| match heard {
            Heard::Configured(w, h) if *w > 0 && *h > 0 => Some((*w, *h)),
            _ => None,
        })
        .collect();
    assert!(
        configured.last() == Some(&(320, 220)),
        "made_up_floating must clamp to max_size (320, 220), got {configured:?}"
    );
}

#[test]
fn attached_modal_dialog_refuses_maximize_tile_and_fullscreen() {
    let session = Session::start();
    let _client = session.open(
        Solid::new("modal-owner", 0xFF0000)
            .size(400, 300)
            .with_modal_child(),
    );
    session.wait_count(2);
    session.settle();
    let dialog = session
        .windows()
        .into_iter()
        .find(|window| window.parent != 0)
        .expect("attached modal dialog");
    let before = frame(&dialog);

    session.maximize(dialog.id, Switch::On);
    session.settle();
    let after_max = session.window(dialog.id);
    assert!(!after_max.maximized, "attached modal must not maximize");
    assert_eq!(frame(&after_max), before);

    session.focus(dialog.id);
    session.chord(&["Super_L", "Left"]);
    session.settle();
    assert_eq!(
        frame(&session.window(dialog.id)),
        before,
        "attached modal must not tile"
    );

    session.fullscreen(dialog.id, Switch::On);
    session.settle();
    let after_full = session.window(dialog.id);
    assert!(!after_full.fullscreen, "attached modal must not fullscreen");
    assert_eq!(frame(&after_full), before);
}

#[test]
fn multi_hop_tile_maximize_minimize_fullscreen_restores_original_floating_frame() {
    let session = Session::start();
    let (_client, window) = session.open_window(
        Solid::new("multi-hop", 0x4488CC)
            .decorations(Decorations::Client)
            .size(500, 360),
    );
    session.move_window(window.id, 140, 100);
    session.settle();
    let floating = frame(&session.window(window.id));

    // floating -> tile left -> maximize -> minimize -> restore -> unmaximize -> float (Super+Down)
    session.chord(&["Super_L", "Left"]);
    session.settle();
    let tiled_left = frame(&session.window(window.id));
    assert_ne!(tiled_left, floating);

    session.maximize(window.id, Switch::On);
    session.settle();
    assert!(session.window(window.id).maximized);

    session.minimize(window.id, Switch::On);
    session.settle();
    assert!(session.window(window.id).minimized);

    session.minimize(window.id, Switch::Off);
    session.settle();
    assert!(!session.window(window.id).minimized);
    assert!(session.window(window.id).maximized);

    session.maximize(window.id, Switch::Off);
    session.settle();
    assert_eq!(
        frame(&session.window(window.id)),
        tiled_left,
        "unmaximize after restore must return to tile-left"
    );

    session.chord(&["Super_L", "Down"]);
    session.settle();
    assert_eq!(
        frame(&session.window(window.id)),
        floating,
        "Super+Down after restored tile-left must return to original floating rect"
    );

    // Same chain returning to floating via opposite-side Super+Right.
    session.chord(&["Super_L", "Left"]);
    session.settle();
    session.maximize(window.id, Switch::On);
    session.settle();
    session.fullscreen(window.id, Switch::On);
    session.settle();
    session.fullscreen(window.id, Switch::Off);
    session.settle();
    assert!(session.window(window.id).maximized);
    session.maximize(window.id, Switch::Off);
    session.settle();
    assert_eq!(frame(&session.window(window.id)), tiled_left);
    session.chord(&["Super_L", "Right"]);
    session.settle();
    assert_eq!(frame(&session.window(window.id)), floating);

    // floating -> maximize -> fullscreen -> unfullscreen -> unmaximize -> floating
    session.maximize(window.id, Switch::On);
    session.settle();
    session.fullscreen(window.id, Switch::On);
    session.settle();
    session.fullscreen(window.id, Switch::Off);
    session.settle();
    session.maximize(window.id, Switch::Off);
    session.settle();
    assert_eq!(frame(&session.window(window.id)), floating);
}

#[test]
fn destroying_toplevel_with_grabbing_popup_restores_focus_and_releases_grab() {
    let session = Session::start();
    let (first, first_info) = session.open_window(Solid::new("first", 0x2060C0).with_input());
    session.move_window(first_info.id, 40, 80);

    let mut second = xdg::Window::new(session.connect(), "second", (300, 200), false);
    second.listen_pointer();
    let second_info = session.wait_window("second");
    session.move_window(second_info.id, 420, 80);
    session.focus(second_info.id);
    session.settle();

    let second_info = session.window(second_info.id);
    session.click(second_info.x + 80, second_info.y + 80);
    session.settle();
    let serial = second.last_press_serial().expect("second press serial");
    let _popup = second.popup_colored(
        (20, 20, 1, 1),
        (120, 80),
        ConstraintAdjustment::empty(),
        [0x80, 0x80, 0xFF, 0xFF],
        Some(serial),
        None,
    );

    // Destroy second's toplevel without destroying its grabbing popup first.
    let mark = first.heard().mark();
    second.destroy_toplevel();
    session.settle();

    session.key("a", KeyAction::Tap);
    first
        .heard()
        .wait_since(mark, "key reaches first after toplevel destroy", |heard| {
            matches!(
                heard,
                Heard::Key {
                    code: 30,
                    pressed: true
                }
            )
        });

    let first_info = session.window(first_info.id);
    let click_mark = first.heard().mark();
    session.click(first_info.x + 80, first_info.y + 80);
    first
        .heard()
        .wait_since(click_mark, "click reaches first", |heard| {
            matches!(heard, Heard::Pressed { .. })
        });
}

#[test]
fn unmapping_grabbing_popup_releases_grab_and_restores_keyboard_focus() {
    let session = Session::start();
    let (other, other_info) = session.open_window(Solid::new("other", 0x2060C0).with_input());
    session.move_window(other_info.id, 40, 80);

    let mut host = xdg::Window::new(session.connect(), "host", (300, 200), false);
    host.listen_pointer();
    host.listen_keyboard();
    let host_info = session.wait_window("host");
    session.move_window(host_info.id, 420, 80);
    session.focus(host_info.id);
    session.settle();

    let host_info = session.window(host_info.id);
    session.click(host_info.x + 80, host_info.y + 80);
    session.settle();
    let serial = host.last_press_serial().expect("host press serial");
    let popup = host.popup_colored(
        (20, 20, 1, 1),
        (120, 80),
        ConstraintAdjustment::empty(),
        [0x80, 0xFF, 0x80, 0xFF],
        Some(serial),
        None,
    );
    assert!(
        !host.keyboard_focus_on_root(),
        "grabbing popup holds keyboard focus while mapped"
    );

    // Unmap the grabbing popup via null buffer without destroying xdg_popup.
    host.unmap_popup(&popup);
    session.settle();
    assert!(
        host.keyboard_focus_on_root(),
        "unmapping grabbing popup must immediately return keyboard focus to parent"
    );

    // Pointer click on other window must be delivered immediately (no stale menu grab).
    let other_info = session.window(other_info.id);
    let mark = other.heard().mark();
    session.click(other_info.x + 80, other_info.y + 80);
    other
        .heard()
        .wait_since(mark, "click reaches other after popup unmap", |heard| {
            matches!(heard, Heard::Pressed { .. })
        });
}

#[test]
fn unmapping_parent_toplevel_with_grabbing_popup_dismisses_popup_and_releases_grab() {
    let session = Session::start();
    let (first, first_info) = session.open_window(Solid::new("first", 0x2060C0).with_input());
    session.move_window(first_info.id, 40, 80);

    let mut second = xdg::Window::new(session.connect(), "second", (300, 200), false);
    second.listen_pointer();
    let second_info = session.wait_window("second");
    session.move_window(second_info.id, 420, 80);
    session.focus(second_info.id);
    session.settle();

    let second_info = session.window(second_info.id);
    session.click(second_info.x + 80, second_info.y + 80);
    session.settle();
    let serial = second.last_press_serial().expect("second press serial");
    let popup = second.popup_colored(
        (20, 20, 1, 1),
        (120, 80),
        ConstraintAdjustment::empty(),
        [0xFF, 0x80, 0x80, 0xFF],
        Some(serial),
        None,
    );

    let mark = first.heard().mark();
    second.unmap_root();
    session.settle();
    assert!(
        second.dismissed(&popup),
        "unmapping parent toplevel must send popup_done to grabbing child"
    );

    session.key("a", KeyAction::Tap);
    first
        .heard()
        .wait_since(mark, "key reaches first after parent unmap", |heard| {
            matches!(
                heard,
                Heard::Key {
                    code: 30,
                    pressed: true
                }
            )
        });

    let first_info = session.window(first_info.id);
    let hover_mark = first.heard().mark();
    session.request(Request::Pointer(PointerAction::MoveTo {
        x: f64::from(first_info.x + 80),
        y: f64::from(first_info.y + 80),
    }));
    first.heard().wait_since(
        hover_mark,
        "pointer enters first after parent unmap",
        |heard| matches!(heard, Heard::Hovered { .. }),
    );
    let click_mark = first.heard().mark();
    session.click(first_info.x + 80, first_info.y + 80);
    first.heard().wait_since(
        click_mark,
        "click reaches first after parent unmap",
        |heard| matches!(heard, Heard::Pressed { .. }),
    );
}
