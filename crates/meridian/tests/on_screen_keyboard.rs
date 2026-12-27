use crate::support;
use std::{num::NonZeroU32, time::Duration};

use meridian::{
    WindowId,
    control::{Event, Fake, KeyAction, Request, Response, Switch, TouchAction},
};
use meridian_canvas::{Contrast, Edit, Glass, Group, NodeData, NodeId, Rect};
use wayland_client::{
    Connection, Dispatch, EventQueue, Proxy, QueueHandle,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{wl_compositor::WlCompositor, wl_registry, wl_surface::WlSurface},
};
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1::{Layer, ZwlrLayerShellV1},
    zwlr_layer_surface_v1::{self, Anchor, KeyboardInteractivity, ZwlrLayerSurfaceV1},
};

use support::{
    BACKGROUND, Decorations, Heard, SIZE, Session, Solid,
    canvas::protocol::{
        meridian_canvas_manager_v1::MeridianCanvasManagerV1, meridian_canvas_v1::MeridianCanvasV1,
    },
    close_to,
    heard::Touching,
    locker::Locker,
    solid::{Layered, Running, TEXT_CURSOR},
    wait_until,
};

const KEYS: u32 = 0x30_A040;
const KEYS_COLOR: [u8; 3] = [0x30, 0xA0, 0x40];
const KEYS_HEIGHT: i32 = 200;
const EDITOR: u32 = 0xFF_FFFF;

fn keyboard(session: &Session) -> Running {
    keyboard_drawn(session, Solid::new("keyboard", KEYS))
}

fn keyboard_drawn(session: &Session, keys: Solid) -> Running {
    session.request(Request::Fake(Fake::Touchscreen(true)));
    let keys = session.open(
        keys.size(0, KEYS_HEIGHT)
            .hearing_pointer()
            .layered(Layered {
                layer: Layer::Overlay,
                anchor: Anchor::Left | Anchor::Right | Anchor::Bottom,
                ..Layered::default()
            }),
    );
    keys.heard()
        .wait_for("the keys drawn", |heard| *heard == Heard::Drawn);
    session.settle();
    keys
}

fn editor(session: &Session) -> (Running, WindowId) {
    let (client, window) = session.open_window(
        Solid::new("editor", EDITOR)
            .size(400, 200)
            .with_newer_text_field()
            .asking_for_keys(),
    );
    session.move_window(window.id, 100, 40);
    session.settle();
    (client, window.id)
}

fn shown(session: &Session) -> bool {
    match session.request(Request::OnScreenKeyboard(None)) {
        Response::OnScreenKeyboard { shown } => shown,
        other => panic!("not the on-screen keyboard: {other:?}"),
    }
}

fn keys_show(session: &Session) -> bool {
    close_to(
        session
            .screenshot()
            .pixel(SIZE.0 / 2, SIZE.1 - KEYS_HEIGHT / 2),
        KEYS_COLOR,
    )
}

fn tap(session: &Session, x: f64, y: f64) {
    session.request(Request::Touch(TouchAction::Down { finger: 1, x, y }));
    session.request(Request::Touch(TouchAction::Up { finger: 1 }));
}

const FLOATING: (i32, i32) = (300, 160);
const FLOATING_MIDDLE: (i32, i32) = (SIZE.0 / 2, SIZE.1 - 60 - FLOATING.1 / 2);

fn floating_keyboard(session: &Session, anchor: Anchor, margin: i32) -> Running {
    session.request(Request::Fake(Fake::Touchscreen(true)));
    let keys = session.open(
        Solid::new("keyboard", KEYS)
            .size(FLOATING.0, FLOATING.1)
            .hearing_pointer()
            .layered(Layered {
                layer: Layer::Overlay,
                anchor,
                margin,
                ..Layered::default()
            }),
    );
    keys.heard()
        .wait_for("the keys drawn", |heard| *heard == Heard::Drawn);
    session.settle();
    keys
}

fn finger_across(session: &Session, (x, y): (f64, f64), to: f64) {
    session.request(Request::Touch(TouchAction::Down { finger: 1, x, y }));
    for step in 1..=8 {
        let x = x + (to - x) * f64::from(step) / 8.0;
        session.request(Request::Touch(TouchAction::Move { finger: 1, x, y }));
    }
}

fn lift(session: &Session) {
    session.request(Request::Touch(TouchAction::Up { finger: 1 }));
}

fn told_floating(events: &std::sync::mpsc::Receiver<Event>) -> Vec<bool> {
    let mut floating = Vec::new();
    while let Ok(event) = events.recv_timeout(Duration::from_millis(300)) {
        if let Event::OnScreenKeyboard { floating: told, .. } = event {
            floating.push(told);
        }
    }
    floating
}

fn keys_at(session: &Session, (x, y): (i32, i32)) -> bool {
    close_to(session.screenshot().pixel(x, y), KEYS_COLOR)
}

#[test]
fn a_finger_in_from_a_side_edge_pulls_the_keys_in_2d_and_drops_where_released() {
    let session = Session::start();
    let _keys = floating_keyboard(&session, Anchor::Bottom, 60);
    let events = session.subscribe(&["on-screen-keyboard"]);
    session.settle();
    let drop_x = 500.0;
    let drop_y = 260.0;
    session.request(Request::Touch(TouchAction::Down {
        finger: 1,
        x: 2.0,
        y: 300.0,
    }));
    for step in 1..=8 {
        let t = f64::from(step) / 8.0;
        session.request(Request::Touch(TouchAction::Move {
            finger: 1,
            x: 2.0 + (drop_x - 2.0) * t,
            y: 300.0 + (drop_y - 300.0) * t,
        }));
    }
    session.settle();
    let expected_left = (drop_x as i32) - FLOATING.0 / 2;
    let expected_top = (drop_y as i32) - 34;
    let expected_center = (
        expected_left + FLOATING.0 / 2,
        expected_top + FLOATING.1 / 2,
    );
    assert!(
        keys_at(&session, (drop_x as i32, drop_y as i32)),
        "the top drag handle not aligned directly under the finger"
    );
    assert!(
        keys_at(&session, expected_center),
        "the keys not tracking 2D under the finger"
    );
    assert!(
        !keys_at(&session, FLOATING_MIDDLE),
        "the keys still at their old default place"
    );
    lift(&session);
    wait_until(
        || keys_at(&session, expected_center),
        "the keys stayed where released",
    );
    assert!(shown(&session), "the keys down");
    let expected_bottom = SIZE.1 - expected_top - FLOATING.1;
    let mut heard = Vec::new();
    while let Ok(event) = events.recv_timeout(Duration::from_millis(300)) {
        heard.push(event);
    }
    assert!(
        heard.iter().any(|event| matches!(
            event,
            Event::OnScreenKeyboard {
                shown: true,
                floating: true,
                placed: Some((left, bottom)),
                ..
            } if *left == expected_left && *bottom == expected_bottom
        )),
        "never told placed=({expected_left}, {expected_bottom}): {heard:?}"
    );
}

#[test]
fn a_finger_pulling_past_threshold_near_edge_clamps_on_screen_at_finger_y() {
    let session = Session::start();
    let _keys = floating_keyboard(&session, Anchor::Bottom, 60);
    session.settle();
    finger_across(&session, (2.0, 220.0), 110.0);
    session.settle();
    assert!(
        keys_at(&session, (200, 220)),
        "the keys did not lead ahead of the finger"
    );
    assert!(
        !keys_at(&session, (280, 220)),
        "the keys reached past their lead"
    );
    lift(&session);
    wait_until(
        || keys_at(&session, (FLOATING.0 / 2, 220)),
        "the keys clamped onto the left edge at finger y",
    );
    assert!(shown(&session), "the keys down");
}

#[test]
fn keys_pulled_in_short_go_back_out() {
    let session = Session::start();
    let _keys = floating_keyboard(&session, Anchor::Bottom, 60);
    let events = session.subscribe(&["on-screen-keyboard"]);
    session.settle();
    finger_across(&session, (f64::from(SIZE.0) - 2.0, 300.0), 900.0);
    session.settle();
    lift(&session);
    wait_until(|| !shown(&session), "the keys down");
    session.settle();
    assert!(
        !keys_at(&session, FLOATING_MIDDLE),
        "the keys at their place"
    );
    let floating = told_floating(&events);
    assert!(
        floating.contains(&true),
        "never told floating: {floating:?}"
    );
    assert_eq!(floating.last(), Some(&false));
}

#[test]
fn keys_pulled_in_show_nothing_until_laid_out_floating() {
    let session = Session::start();
    let _keys = keyboard(&session);
    let events = session.subscribe(&["on-screen-keyboard"]);
    session.settle();
    finger_across(&session, (2.0, 300.0), 600.0);
    session.settle();
    assert!(!keys_show(&session), "the keys along the bottom");
    let heard: Vec<Event> =
        std::iter::from_fn(|| events.recv_timeout(Duration::from_millis(300)).ok()).collect();
    assert!(
        heard.iter().any(|event| matches!(
            event,
            Event::OnScreenKeyboard {
                shown: true,
                floating: true,
                height: 0,
                ..
            }
        )),
        "{heard:?}"
    );
    lift(&session);
    wait_until(|| !shown(&session), "the keys down");
}

#[test]
fn with_the_keys_up_a_side_edge_pulls_nothing() {
    let session = Session::start();
    let _keys = floating_keyboard(&session, Anchor::Bottom, 60);
    session.request(Request::OnScreenKeyboard(Some(Switch::On)));
    let events = session.subscribe(&["on-screen-keyboard"]);
    session.settle();
    finger_across(&session, (2.0, 300.0), 600.0);
    lift(&session);
    session.settle();
    assert!(shown(&session), "the keys down");
    assert!(!told_floating(&events).contains(&true), "told floating");
}

#[test]
fn along_a_dock_at_a_side_that_edge_is_the_dock_s() {
    let session = Session::start();
    let _dock = session.open(Solid::new("dock", 0x24_1F31).size(60, 0).layered(Layered {
        anchor: Anchor::Left | Anchor::Top | Anchor::Bottom,
        ..Layered::default()
    }));
    let _keys = floating_keyboard(&session, Anchor::Bottom, 60);
    session.settle();
    finger_across(&session, (2.0, 300.0), 600.0);
    lift(&session);
    session.settle();
    assert!(!shown(&session), "pulled in along the dock");
    finger_across(&session, (f64::from(SIZE.0) - 2.0, 300.0), 360.0);
    lift(&session);
    wait_until(|| shown(&session), "the keys pulled in from the other side");
}

#[test]
fn pulled_keys_sent_down_partly_off_an_edge_slide_out_past_it() {
    let session = Session::configured(|config| config.desktop.animations.enabled = true);
    let _keys = floating_keyboard(&session, Anchor::Left | Anchor::Bottom, -60);
    session.settle();
    session.request(Request::OnScreenKeyboard(Some(Switch::On)));
    let shown_at = (100, SIZE.1 - 50);
    wait_until(|| keys_at(&session, shown_at), "the keys at their place");
    session.settle();
    session.request(Request::OnScreenKeyboard(Some(Switch::Off)));
    assert!(keys_at(&session, shown_at), "the keys not sliding out");
    wait_until(|| !keys_at(&session, shown_at), "the keys gone");
}

#[test]
fn it_stays_down_until_asked_for() {
    let session = Session::start();
    let _keys = keyboard(&session);
    assert!(!shown(&session));
    assert!(!keys_show(&session), "the keys up by themselves");
}

#[test]
fn text_fields_and_hardware_keys_never_open_or_hide_it_automatically() {
    let session = Session::start();
    let _keys = keyboard(&session);
    let (_editor, _) = editor(&session);
    let (_other, other) = session.open_window(Solid::new("other", 0x3584E4).size(200, 100));
    session.move_window(other.id, 600, 200);
    session.settle();

    tap(&session, 300.0, 140.0);
    session.settle();
    std::thread::sleep(Duration::from_millis(200));
    assert!(!shown(&session), "opened automatically on text-field tap");

    session.request(Request::OnScreenKeyboard(Some(Switch::On)));
    wait_until(|| shown(&session), "the keyboard up when requested");
    session.settle();
    assert!(keys_show(&session));

    session.key("a", KeyAction::Tap);
    session.settle();
    assert!(shown(&session), "hidden automatically by hardware key");

    tap(&session, 700.0, 250.0);
    std::thread::sleep(Duration::from_millis(250));
    session.settle();
    assert!(
        shown(&session),
        "hidden automatically when field lost focus"
    );

    session.request(Request::OnScreenKeyboard(Some(Switch::Off)));
    wait_until(|| !shown(&session), "the keyboard down when requested");
}

#[test]
fn older_text_input_panel_requests_never_open_or_hide_it_automatically() {
    let session = Session::start();
    let _keys = keyboard(&session);
    let (_browser, browser) = session.open_window(
        Solid::new("browser", EDITOR)
            .size(400, 200)
            .with_old_text_field()
            .asking_for_keys(),
    );
    session.move_window(browser.id, 100, 40);
    session.settle();
    tap(&session, 300.0, 140.0);
    session.settle();
    assert!(!shown(&session), "opened automatically for text-input-v1");
    session.request(Request::OnScreenKeyboard(Some(Switch::On)));
    wait_until(|| shown(&session), "the keyboard up when requested");
    session.click(300, 140);
    session.settle();
    assert!(shown(&session), "hidden automatically by text-input-v1");
}

#[test]
fn it_is_brought_up_and_sent_down_as_asked_and_subscribers_hear_the_room_it_takes() {
    let session = Session::start();
    let _keys = keyboard(&session);
    let events = session.subscribe(&["on-screen-keyboard"]);
    session.settle();
    session.request(Request::OnScreenKeyboard(Some(Switch::On)));
    session.settle();
    assert!(keys_show(&session));
    session.request(Request::OnScreenKeyboard(Some(Switch::Toggle)));
    session.settle();
    assert!(!keys_show(&session));
    let mut heard = Vec::new();
    while let Ok(event) = events.recv_timeout(Duration::from_millis(300)) {
        heard.push(event);
    }
    let up = heard.iter().any(|event| {
        matches!(
            event,
            Event::OnScreenKeyboard {
                shown: true,
                available: true,
                output: Some(_),
                height: KEYS_HEIGHT,
                floating: false,
                placed: None,
            }
        )
    });
    let down = heard.contains(&Event::OnScreenKeyboard {
        shown: false,
        available: true,
        output: None,
        height: 0,
        floating: false,
        placed: None,
    });
    assert!(up && down, "{heard:?}");
}

#[test]
fn with_no_keyboard_running_nothing_comes_up() {
    let session = Session::start();
    session.request(Request::OnScreenKeyboard(Some(Switch::On)));
    assert!(!shown(&session));
}

#[test]
fn over_the_lock_screen_it_shows_and_takes_fingers() {
    let session = Session::start();
    let keys = keyboard(&session);
    let locker = Locker::lock(session.connect(), 0xC0_1C28);
    locker.wait_locked();
    session.request(Request::OnScreenKeyboard(Some(Switch::On)));
    session.settle();
    assert!(keys_show(&session), "the keys under the lock screen");
    let mark = keys.heard().mark();
    tap(
        &session,
        f64::from(SIZE.0 / 2),
        f64::from(SIZE.1 - KEYS_HEIGHT / 2),
    );
    keys.heard()
        .wait_since(mark, "the finger on the keys", |heard| {
            matches!(heard, Heard::Touch(Touching::Down { .. }))
        });
}

#[test]
fn a_maximized_window_is_fitted_above_the_keys_and_back() {
    let session = Session::start();
    let _keys = keyboard(&session);
    let (_editor, editor) = editor(&session);
    session.maximize(editor, Switch::On);
    session.settle();
    let full = session.window(editor).height;
    session.request(Request::OnScreenKeyboard(Some(Switch::On)));
    wait_until(
        || session.window(editor).height == full - KEYS_HEIGHT,
        "the window fitted above the keys",
    );
    session.request(Request::OnScreenKeyboard(Some(Switch::Off)));
    wait_until(
        || session.window(editor).height == full,
        "the window filling the display again",
    );
}

#[test]
fn it_is_there_at_once_and_fades_out_taking_no_fingers_as_it_goes() {
    let session = Session::configured(|config| {
        config.desktop.animations.enabled = true;
        config.desktop.animations.speed = 0.1;
    });
    let keys = keyboard(&session);
    session.request(Request::OnScreenKeyboard(Some(Switch::On)));
    assert!(keys_show(&session), "the keys not there at once");

    session.request(Request::OnScreenKeyboard(Some(Switch::Off)));
    std::thread::sleep(Duration::from_millis(500));
    let middle = session
        .screenshot()
        .pixel(SIZE.0 / 2, SIZE.1 - KEYS_HEIGHT / 2);
    assert!(
        !close_to(middle, KEYS_COLOR) && middle != [0, 0, 0] && middle[1] > 0x20,
        "the keys not part way faded: {middle:?}"
    );
    tap(
        &session,
        f64::from(SIZE.0 / 2),
        f64::from(SIZE.1 - KEYS_HEIGHT / 2),
    );
    std::thread::sleep(Duration::from_millis(200));
    assert!(
        !keys
            .heard()
            .heard()
            .iter()
            .any(|heard| matches!(heard, Heard::Touch(_))),
        "the keys took a finger going down"
    );
    wait_until(|| !keys_show(&session), "the keys gone");
}

#[test]
fn a_floating_window_moves_up_to_keep_its_cursor_above_the_keys_and_back() {
    let session = Session::start();
    let _keys = keyboard(&session);
    let (_editor, editor) = editor(&session);
    session.move_window(editor, 100, 400);
    session.settle();
    let window = session.window(editor);
    let (_, cursor_y, _, cursor_height) = TEXT_CURSOR;
    // Below the window's titlebar, where its surface starts.
    let cursor_bottom = |window: &meridian::control::WindowInfo| {
        window.y + window.height - 200 + cursor_y + cursor_height
    };
    let keys_top = SIZE.1 - KEYS_HEIGHT;
    assert!(
        cursor_bottom(&window) > keys_top,
        "the cursor above the keys already"
    );
    session.request(Request::OnScreenKeyboard(Some(Switch::On)));
    session.settle();
    let glided = session.window(editor);
    assert!(
        cursor_bottom(&glided) < keys_top && glided.height == window.height,
        "{glided:?}"
    );
    session.request(Request::OnScreenKeyboard(Some(Switch::Off)));
    wait_until(
        || session.window(editor).y == window.y,
        "the window back where it was",
    );
}

#[test]
fn keys_for_a_field_of_another_app_move_no_window() {
    let session = Session::start();
    let _keys = keyboard(&session);
    let (_editor, editor) = editor(&session);
    session.move_window(editor, 100, 400);
    session.settle();
    let window = session.window(editor);
    let _search = session.open(
        Solid::new("search", 0x80_8080)
            .size(300, 60)
            .with_newer_text_field()
            .layered(Layered {
                layer: Layer::Top,
                anchor: Anchor::Top,
                keyboard: KeyboardInteractivity::Exclusive,
                ..Layered::default()
            }),
    );
    session.settle();
    session.request(Request::OnScreenKeyboard(Some(Switch::On)));
    wait_until(|| shown(&session), "the keyboard up");
    std::thread::sleep(Duration::from_millis(700));
    session.settle();
    assert_eq!(
        session.window(editor).y,
        window.y,
        "moved for the search's field"
    );
}

#[test]
fn a_floating_keyboard_takes_no_room_and_moves_no_window() {
    let session = Session::start();
    session.request(Request::Fake(Fake::Touchscreen(true)));
    let keys = session.open(
        Solid::new("keyboard", KEYS)
            .size(300, KEYS_HEIGHT)
            .layered(Layered {
                layer: Layer::Overlay,
                anchor: Anchor::Left | Anchor::Bottom,
                margin: 40,
                ..Layered::default()
            }),
    );
    keys.heard()
        .wait_for("the keys drawn", |heard| *heard == Heard::Drawn);
    let (_editor, editor) = editor(&session);
    session.move_window(editor, 100, 400);
    session.maximize(editor, Switch::On);
    session.settle();
    let full = session.window(editor);
    session.request(Request::OnScreenKeyboard(Some(Switch::On)));
    std::thread::sleep(Duration::from_millis(700));
    session.settle();
    let up = session.window(editor);
    assert_eq!((up.y, up.height), (full.y, full.height), "fitted or moved");
}

fn layer_height(session: &Session, namespace: &str) -> Option<i32> {
    let Response::Layers(layers) = session.request(Request::Layers) else {
        panic!("no layers");
    };
    layers
        .into_iter()
        .find(|layer| layer.namespace == namespace)
        .map(|layer| layer.height)
}

#[test]
fn a_prompt_typed_into_is_kept_above_the_keys() {
    let session = Session::start();
    let _keys = keyboard(&session);
    let every_edge = Anchor::Top | Anchor::Bottom | Anchor::Left | Anchor::Right;
    let _prompt = session.open(Solid::new("prompt", 0x80_8080).layered(Layered {
        layer: Layer::Overlay,
        anchor: every_edge,
        keyboard: KeyboardInteractivity::Exclusive,
        zone: -1,
        ..Layered::default()
    }));
    let _bar = session.open(Solid::new("bar", 0x20_2020).size(0, 40).layered(Layered {
        layer: Layer::Top,
        anchor: Anchor::Left | Anchor::Right | Anchor::Bottom,
        ..Layered::default()
    }));
    session.settle();
    assert_eq!(layer_height(&session, "prompt"), Some(SIZE.1));
    session.request(Request::OnScreenKeyboard(Some(Switch::On)));
    wait_until(
        || layer_height(&session, "prompt") == Some(SIZE.1 - KEYS_HEIGHT),
        "the prompt above the keys",
    );
    assert_eq!(layer_height(&session, "bar"), Some(40));
    session.request(Request::OnScreenKeyboard(Some(Switch::Off)));
    wait_until(
        || layer_height(&session, "prompt") == Some(SIZE.1),
        "the prompt back to the whole display",
    );
}

#[test]
fn a_window_opened_while_the_keys_are_up_is_told_the_whole_display() {
    let session = Session::start();
    let _keys = keyboard(&session);
    session.request(Request::OnScreenKeyboard(Some(Switch::On)));
    wait_until(|| shown(&session), "the keyboard up");
    // Past the time the room the keys take settles in.
    std::thread::sleep(Duration::from_millis(400));
    session.settle();
    let (_client, window) = session.open_window(Solid::new("sized", 0x40_40C0).filling_bounds());
    session.settle();
    session.request(Request::OnScreenKeyboard(Some(Switch::Off)));
    wait_until(
        || session.window(window.id).height == SIZE.1,
        "the window as tall as the display once the keys are down",
    );
}

const DOCK_COLOR: [u8; 3] = [0x30, 0x60, 0xC0];
const DOCK_HEIGHT: i32 = 60;

#[test]
fn docked_keys_take_the_dock_s_place_and_give_it_back() {
    let session = Session::start();
    let dock = session.open(
        Solid::new("dock", 0x30_60C0)
            .size(300, DOCK_HEIGHT)
            .layered(Layered {
                anchor: Anchor::Bottom,
                zone: DOCK_HEIGHT,
                ..Layered::default()
            }),
    );
    dock.heard()
        .wait_for("the dock drawn", |heard| *heard == Heard::Drawn);
    // Clear, showing what is under them.
    let _keys = keyboard_drawn(&session, Solid::new("keyboard", KEYS).tint(0));
    let (_editor, editor) = editor(&session);
    session.maximize(editor, Switch::On);
    session.settle();
    let under_dock = (SIZE.0 / 2, SIZE.1 - DOCK_HEIGHT / 2);
    assert!(close_to(
        session.screenshot().pixel(under_dock.0, under_dock.1),
        DOCK_COLOR
    ));
    let maximized = session.window(editor);
    let gap = SIZE.1 - DOCK_HEIGHT - (maximized.y + maximized.height);

    session.request(Request::OnScreenKeyboard(Some(Switch::On)));
    let Response::Layers(layers) = session.request(Request::Layers) else {
        panic!("no layers");
    };
    let keys = layers
        .iter()
        .find(|layer| layer.namespace == "keyboard")
        .expect("the keys placed");
    assert_eq!(keys.y + keys.height, SIZE.1, "the keys above the dock");
    assert!(
        close_to(
            session.screenshot().pixel(under_dock.0, under_dock.1),
            BACKGROUND
        ),
        "the dock under the keys"
    );
    wait_until(
        || {
            let window = session.window(editor);
            window.y + window.height == SIZE.1 - KEYS_HEIGHT - gap
        },
        "the window fitted right above the keys",
    );

    session.request(Request::OnScreenKeyboard(Some(Switch::Off)));
    wait_until(
        || {
            close_to(
                session.screenshot().pixel(under_dock.0, under_dock.1),
                DOCK_COLOR,
            )
        },
        "the dock back",
    );
}

#[test]
fn a_finger_on_the_bottom_edge_over_the_keys_reaches_them_at_once() {
    let session = Session::start();
    let keys = keyboard(&session);
    session.request(Request::OnScreenKeyboard(Some(Switch::On)));
    wait_until(|| shown(&session), "the keyboard up");
    session.request(Request::Touch(TouchAction::Down {
        finger: 1,
        x: f64::from(SIZE.0 / 2),
        y: f64::from(SIZE.1 - 2),
    }));
    // Well short of the time a finger rests on the edge before it is
    // handed to what is under it.
    std::thread::sleep(Duration::from_millis(100));
    let reached = keys
        .heard()
        .heard()
        .iter()
        .any(|heard| matches!(heard, Heard::Touch(_)));
    session.request(Request::Touch(TouchAction::Up { finger: 1 }));
    assert!(reached, "the finger held back from the keys");
}

#[derive(Default)]
struct CanvasKeyboardState {
    configured: Option<(u32, u32, u32)>,
}

struct CanvasKeyboard {
    _connection: Connection,
    queue: EventQueue<CanvasKeyboardState>,
    state: CanvasKeyboardState,
    surface: WlSurface,
    layer: ZwlrLayerSurfaceV1,
    canvas: MeridianCanvasV1,
}

impl CanvasKeyboard {
    fn open(session: &Session, anchor: Anchor, size: (u32, u32), frost: Option<u8>) -> Self {
        session.request(Request::Fake(Fake::Touchscreen(true)));
        let connection = Connection::from_socket(session.connect()).expect("connection");
        let (globals, queue) =
            registry_queue_init::<CanvasKeyboardState>(&connection).expect("registry");
        let handle = queue.handle();
        let compositor: WlCompositor = globals.bind(&handle, 4..=6, ()).expect("wl_compositor");
        let shell: ZwlrLayerShellV1 = globals.bind(&handle, 1..=4, ()).expect("layer shell");
        let manager: MeridianCanvasManagerV1 = globals
            .bind(&handle, 1..=9, ())
            .expect("meridian_canvas_manager_v1");
        let surface = compositor.create_surface(&handle, ());
        let layer = shell.get_layer_surface(
            &surface,
            None,
            Layer::Overlay,
            "keyboard".to_owned(),
            &handle,
            (),
        );
        layer.set_exclusive_zone(-1);
        layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        let canvas = manager.get_canvas(&surface, &handle, ());
        let mut keyboard = Self {
            _connection: connection,
            queue,
            state: CanvasKeyboardState::default(),
            surface,
            layer,
            canvas,
        };
        keyboard.reconfigure(anchor, size, frost);
        keyboard
    }

    fn reconfigure(&mut self, anchor: Anchor, (width, height): (u32, u32), frost: Option<u8>) {
        self.state.configured = None;
        self.layer.set_anchor(anchor);
        self.layer.set_size(width, height);
        self.surface.commit();
        while self.state.configured.is_none() {
            self.queue.roundtrip(&mut self.state).expect("configure");
        }
        let (serial, configured_w, configured_h) = self.state.configured.expect("configured");
        self.layer.ack_configure(serial);
        let id = NodeId(NonZeroU32::new(1).expect("non-zero"));
        let node = match frost {
            Some(frost) => NodeData::Glass(Glass {
                rect: Rect {
                    x: 0.0,
                    y: 0.0,
                    width: configured_w as f32,
                    height: configured_h as f32,
                },
                radii: [0.0; 4],
                opacity: 1.0,
                contrast: Contrast::None,
                frost,
                fade: 0.0,
                at_edge: [false; 4],
                behind_window: false,
            }),
            None => NodeData::Group(Group::default()),
        };
        let mut bytes = Vec::new();
        for edit in [
            Edit::Size {
                width: configured_w,
                height: configured_h,
            },
            Edit::Node { id, node },
            Edit::Root(Some(id)),
        ] {
            edit.write(&mut bytes);
        }
        self.canvas.edit(bytes);
        self.surface.commit();
        self.queue.roundtrip(&mut self.state).expect("commit");
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for CanvasKeyboardState {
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

impl Dispatch<ZwlrLayerSurfaceV1, ()> for CanvasKeyboardState {
    fn event(
        state: &mut Self,
        _: &ZwlrLayerSurfaceV1,
        event: zwlr_layer_surface_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zwlr_layer_surface_v1::Event::Configure {
            serial,
            width,
            height,
        } = event
        {
            state.configured = Some((serial, width, height));
        }
    }
}

macro_rules! ignore_events {
    ($($interface:ty),*) => {$(
        impl Dispatch<$interface, ()> for CanvasKeyboardState {
            fn event(
                _: &mut Self,
                _: &$interface,
                _: <$interface as Proxy>::Event,
                (): &(),
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
            }
        }
    )*};
}

ignore_events!(
    WlCompositor,
    WlSurface,
    ZwlrLayerShellV1,
    MeridianCanvasManagerV1,
    MeridianCanvasV1
);

#[test]
fn switching_floating_keyboard_to_docked_hides_dock_immediately() {
    let session = Session::start();
    let dock = session.open(
        Solid::new("dock", 0x30_60C0)
            .size(300, DOCK_HEIGHT)
            .layered(Layered {
                anchor: Anchor::Bottom,
                zone: DOCK_HEIGHT,
                ..Layered::default()
            }),
    );
    dock.heard()
        .wait_for("the dock drawn", |heard| *heard == Heard::Drawn);
    let mut keys = CanvasKeyboard::open(
        &session,
        Anchor::Bottom,
        (FLOATING.0 as u32, FLOATING.1 as u32),
        None,
    );
    session.settle();

    session.request(Request::OnScreenKeyboard(Some(Switch::On)));
    session.settle();
    let under_dock = (SIZE.0 / 2, SIZE.1 - DOCK_HEIGHT / 2);
    assert!(
        close_to(
            session.screenshot().pixel(under_dock.0, under_dock.1),
            DOCK_COLOR,
        ),
        "dock must remain visible while keyboard is floating"
    );

    keys.reconfigure(
        Anchor::Left | Anchor::Right | Anchor::Bottom,
        (0, KEYS_HEIGHT as u32),
        None,
    );
    session.settle();
    let after = session.screenshot().pixel(under_dock.0, under_dock.1);
    assert!(
        close_to(after, BACKGROUND),
        "dock must hide immediately on floating-to-docked commit, saw {after:02x?}"
    );
}

#[test]
fn shrunk_docked_glass_keyboard_does_not_bleed_wallpaper_clear_color() {
    let session = Session::configured(|config| config.desktop.glass = true);
    let (_blue_client, blue) = session.open_window(
        Solid::new("blue", 0x10_2080)
            .decorations(Decorations::Client)
            .size(SIZE.0, SIZE.1),
    );
    session.move_window(blue.id, 0, 0);
    let mut keys = CanvasKeyboard::open(
        &session,
        Anchor::Left | Anchor::Right | Anchor::Bottom,
        (0, 300),
        Some(6),
    );
    session.settle();

    session.request(Request::OnScreenKeyboard(Some(Switch::On)));
    session.settle();

    keys.reconfigure(
        Anchor::Left | Anchor::Right | Anchor::Bottom,
        (0, KEYS_HEIGHT as u32),
        Some(6),
    );
    session.settle();

    let near_top = session
        .screenshot()
        .pixel(SIZE.0 / 2, SIZE.1 - KEYS_HEIGHT + 8);
    assert!(
        close_to(near_top, [0x10, 0x20, 0x80]),
        "shrunk docked glass keyboard bled clear color near top edge: {near_top:02x?}"
    );
}

#[test]
fn side_edge_pull_uses_12px_band_and_excludes_top_bar_and_titlebar_height() {
    let session = Session::start();
    let _bar = session.open(
        Solid::new("bar", 0x202020)
            .size(SIZE.0, 32)
            .layered(Layered {
                anchor: Anchor::Top | Anchor::Left | Anchor::Right,
                zone: 32,
                ..Layered::default()
            }),
    );
    let _keys = floating_keyboard(&session, Anchor::Bottom, 60);
    session.settle();

    // 16 px from the left edge is outside the 12 px OSK pull strip.
    finger_across(&session, (16.0, 220.0), 400.0);
    lift(&session);
    session.settle();
    assert!(
        !shown(&session),
        "touch at x=16 px must not trigger side-edge OSK pull"
    );

    // 16 px from the right edge is outside the 12 px OSK pull strip.
    finger_across(&session, (f64::from(SIZE.0) - 16.0, 220.0), 400.0);
    lift(&session);
    session.settle();
    assert!(
        !shown(&session),
        "touch 16 px inside right edge must not trigger side-edge OSK pull"
    );

    // Within 12 px horizontally, but inside top bar (32 px) + SSD titlebar (40 px) = 72 px.
    finger_across(&session, (4.0, 60.0), 400.0);
    lift(&session);
    session.settle();
    assert!(
        !shown(&session),
        "touch inside top bar + titlebar Y range must not trigger side-edge OSK pull"
    );

    // Within 12 px horizontally and below top bar + titlebar opens the OSK.
    finger_across(&session, (4.0, 120.0), 400.0);
    lift(&session);
    wait_until(|| shown(&session), "OSK pulled in below excluded top band");
}
