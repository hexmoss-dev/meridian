#![expect(
    clippy::unwrap_used,
    reason = "helpers fail the test by panicking, as the tests do"
)]

use crate::support;
use meridian::{
    WindowId,
    control::{
        Fake, Image, KeyAction, Place, PointerAction, Request, Response, Switch, TouchAction,
        WindowInfo, WorkspaceTarget,
    },
    settings::{Animations, KeyRepeat, WindowRule, WorkspaceCount},
};

use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1::Layer, zwlr_layer_surface_v1::Anchor,
};

use support::{
    BTN_LEFT, Decorations, Heard, Session, Solid, close_to, handoff,
    screencopy::screencopy,
    solid::{Layered, Running},
    wait_until,
};

const WINDOWS: [(&str, u32, (i32, i32)); 3] = [
    ("red", 0xC0_3030, (400, 300)),
    ("green", 0x30_A040, (300, 400)),
    ("blue", 0x30_60C0, (600, 250)),
];

fn rgb(color: u32) -> [u8; 3] {
    let [_, r, g, b] = color.to_be_bytes();
    [r, g, b]
}

fn darker(color: [u8; 3], than: [u8; 3], by: u8) -> bool {
    color
        .iter()
        .zip(than)
        .all(|(&color, than)| color.saturating_add(by) <= than)
}

struct Overview {
    session: Session,
    _clients: Vec<Running>,
    windows: Vec<WindowInfo>,
}

struct Shown {
    active: bool,
    selected: Option<WindowId>,
    places: Vec<Place>,
}

impl Overview {
    fn start(animations: bool) -> Self {
        Self::configured(|config| config.desktop.animations.enabled = animations)
    }

    fn configured(configure: impl FnOnce(&mut meridian::config::Config)) -> Self {
        let session = Session::configured(configure);
        let mut clients = Vec::new();
        let mut windows = Vec::new();
        for (name, color, (width, height)) in WINDOWS {
            let (client, window) = session.open_window(Solid::new(name, color).size(width, height));
            clients.push(client);
            windows.push(window);
        }
        session.settle();
        let windows = windows
            .into_iter()
            .map(|window| session.window(window.id))
            .collect();
        Self {
            session,
            _clients: clients,
            windows,
        }
    }

    fn window(&self, name: &str) -> &WindowInfo {
        self.windows
            .iter()
            .find(|window| window.app_id == name)
            .unwrap()
    }

    fn shown(&self, switch: Option<Switch>) -> Shown {
        match self.session.request(Request::Overview(switch)) {
            Response::Overview {
                active,
                selected,
                places,
            } => Shown {
                active,
                selected,
                places,
            },
            other => panic!("overview: {other:?}"),
        }
    }

    fn active(&self) -> bool {
        self.shown(None).active
    }

    fn place(&self, id: WindowId) -> Place {
        *self
            .shown(None)
            .places
            .iter()
            .find(|place| place.id == id)
            .expect("a place for the window")
    }

    fn open(&self) {
        self.session.key("Super_L", KeyAction::Tap);
        wait_until(|| self.active(), "the overview open");
        self.session.settle();
    }

    fn key(&self, keysym: &str) {
        self.session.key(keysym, KeyAction::Tap);
    }

    fn focused(&self) -> String {
        self.session
            .windows()
            .into_iter()
            .find(|window| window.focused)
            .map(|window| window.app_id)
            .unwrap_or_default()
    }
}

#[test]
fn a_maximized_window_is_round_in_the_overview() {
    let overview = Overview::start(false);
    let red = overview.window("red").id;
    overview.session.maximize(red, Switch::On);
    overview.session.settle();
    overview.open();
    let place = overview.place(red);
    let shot = overview.session.screenshot();
    let bottom = place.y + place.height - 1;
    assert!(!close_to(
        shot.pixel(place.x, bottom - 1),
        rgb(WINDOWS[0].1)
    ));
    assert!(close_to(
        shot.pixel(place.x + place.width / 2, bottom - 1),
        rgb(WINDOWS[0].1)
    ));
}

#[test]
fn a_window_in_a_desktop_card_keeps_its_own_corners() {
    let overview = Overview::start(false);
    let red = overview.window("red").id;
    overview.open();
    let place = overview.place(red);
    let shot = overview.session.screenshot();
    // Inside a corner a fifth as round as a card's, outside a card's.
    let (x, y) = (place.x + 4, place.y + place.height - 5);
    assert!(
        close_to(shot.pixel(x, y), rgb(WINDOWS[0].1)),
        "{:?} at {x}, {y}",
        shot.pixel(x, y)
    );
}

fn fitted_titled_window(fit: fn(&Session, WindowId, Switch)) -> ([u8; 3], [u8; 3]) {
    let overview = Overview::start(false);
    let (_client, window) = overview.session.open_window(
        Solid::new("titled", 0xFF0000)
            .decorations(Decorations::Server)
            .size(300, 200),
    );
    fit(&overview.session, window.id, Switch::On);
    overview.session.settle();
    overview.open();
    // Selected, it would be drawn lifted off its place.
    overview.key("Up");
    overview.session.settle();
    let place = overview.place(window.id);
    let shot = overview.session.screenshot();
    (
        shot.pixel(place.x, place.y),
        shot.pixel(place.x + place.width / 4, place.y + 1),
    )
}

#[test]
fn a_maximized_titled_window_is_round_at_the_top_in_the_overview() {
    let (corner, edge) = fitted_titled_window(Session::maximize);
    assert!(
        !close_to(corner, edge),
        "{corner:?} is the titlebar's {edge:?}"
    );
}

#[test]
fn a_fullscreen_titled_window_is_round_at_the_top_in_the_overview() {
    let (corner, edge) = fitted_titled_window(Session::fullscreen);
    assert!(close_to(edge, [0xFF, 0, 0]));
    assert!(
        !close_to(corner, edge),
        "{corner:?} is the window's {edge:?}"
    );
}

#[test]
fn super_alone_spreads_the_windows_out_and_back() {
    let overview = Overview::start(false);
    overview.open();
    let places = overview.shown(None).places;
    let mut ids: Vec<WindowId> = places.iter().map(|place| place.id).collect();
    ids.sort_unstable();
    let mut wanted: Vec<WindowId> = overview.windows.iter().map(|window| window.id).collect();
    wanted.sort_unstable();
    assert_eq!(ids, wanted);
    let shot = overview.session.screenshot();
    let (width, height) = overview.session.size;
    for (name, color, _) in WINDOWS {
        let place = overview.place(overview.window(name).id);
        assert!(
            place.x >= 0 && place.y >= 0 && place.x + place.width <= width,
            "{name} is placed off the display: {place:?}"
        );
        assert!(place.y + place.height <= height);
        let (x, y) = place.center();
        assert!(
            close_to(shot.pixel(x, y), rgb(color)),
            "{name} is not shown in its place"
        );
        for other in places.iter().filter(|other| other.id != place.id) {
            let apart = place.x + place.width <= other.x
                || other.x + other.width <= place.x
                || place.y + place.height <= other.y
                || other.y + other.height <= place.y;
            assert!(apart, "{name} overlaps another window");
        }
    }

    overview.key("Super_L");
    wait_until(|| !overview.active(), "Super closing it");
    overview.session.settle();
    let shot = overview.session.screenshot();
    for window in &overview.windows {
        assert_eq!(overview.session.window(window.id).x, window.x);
    }
    let blue = overview.window("blue");
    assert!(close_to(
        shot.pixel(blue.x + 20, blue.y + blue.height - 20),
        rgb(WINDOWS[2].1)
    ));
}

#[test]
fn windows_keep_their_shadows() {
    let overview = Overview::start(false);
    overview.open();
    let shot = overview.session.screenshot();
    let selected = overview.shown(None).selected;
    for window in overview
        .windows
        .iter()
        .filter(|window| Some(window.id) != selected)
    {
        let place = overview.place(window.id);
        let x = place.x + place.width / 2;
        let bottom = place.y + place.height;
        assert!(
            darker(shot.pixel(x, bottom), shot.pixel(x, bottom + 30), 6),
            "{} casts no shadow",
            window.app_id
        );
    }
}

#[test]
fn taller_windows_stay_taller_and_none_is_shown_larger() {
    let overview = Overview::start(false);
    overview.open();
    let mut heights: Vec<(i32, i32)> = overview
        .windows
        .iter()
        .map(|window| (window.height, overview.place(window.id).height))
        .collect();
    heights.sort_unstable();
    assert!(
        heights.windows(2).all(|pair| pair[0].1 < pair[1].1),
        "{heights:?}"
    );
    for window in &overview.windows {
        assert!(overview.place(window.id).width < window.width);
    }
}

fn red_title(shot: &Image, (x, y, width): (i32, i32, i32)) -> (i32, i32) {
    let left = x + 4;
    let bar_end = (y..y + 200)
        .find(|&y| close_to(shot.pixel(left, y), rgb(WINDOWS[0].1)))
        .expect("red under the titlebar");
    // Short of the three right-side buttons, about twice the bar's height.
    let height = bar_end - y;
    let right = x + width - 2 * height - 4;
    // The middle of the bar, clear of its round corners and their shadow.
    let written: Vec<i32> = (y + height / 4..bar_end - height / 4)
        .flat_map(|y| (left..right).map(move |x| (x, y)))
        .filter(|&(x, y)| shot.pixel(x, y).iter().all(|&channel| channel < 0xB0))
        .map(|(x, _)| x)
        .collect();
    let first = written.iter().min().expect("a title");
    let last = written.iter().max().expect("a title");
    (*first, *last)
}

#[test]
fn titles_stay_whole_at_the_start_of_windows_shown_smaller() {
    let overview = Overview::start(false);
    let red = overview.window("red");
    // Over the others, its bar in full.
    overview.session.focus(red.id);
    overview.session.settle();
    let (first, last) = red_title(&overview.session.screenshot(), (red.x, red.y, red.width));
    let (padding, written) = (first - red.x, last - first);
    overview.open();
    let place = overview.place(red.id);
    assert!(place.width * 10 < red.width * 9, "{place:?} is not smaller");
    let scale = f64::from(place.width) / f64::from(red.width);
    let (first, last) = red_title(
        &overview.session.screenshot(),
        (place.x, place.y, place.width),
    );
    let near = |shown: i32, whole: i32| (f64::from(shown) - f64::from(whole) * scale).abs() <= 2.0;
    assert!(
        near(first - place.x, padding) && near(last - first, written),
        "written from {first} to {last} on a window from {} shown at {scale}, \
         {padding} in and {written} wide at its size",
        place.x
    );
}

#[test]
fn the_selected_window_has_its_title_under_it() {
    let overview = Overview::start(false);
    overview.open();
    let place = overview.place(overview.shown(None).selected.expect("a window selected"));
    let shot = overview.session.screenshot();
    let x = place.x + place.width / 2;
    let bottom = place.y + place.height;
    let backdrop = support::BACKGROUND;
    let pill = (bottom..bottom + 40)
        .find(|&y| darker(shot.pixel(x - 20, y), backdrop, 40))
        .expect("no title under the selected window");
    // Written in white on the pill.
    let written =
        (pill..pill + 30).any(|y| (x - 60..x + 60).any(|x| darker(backdrop, shot.pixel(x, y), 40)));
    assert!(written, "no text on the title's pill");
}

#[test]
fn up_and_down_go_between_rows() {
    let overview = Overview::start(false);
    // Too wide for one row with the rest.
    let (_wide, _) = overview
        .session
        .open_window(Solid::new("wide", 0x80_8080).size(600, 250));
    overview.session.settle();
    overview.open();
    let initial = overview.shown(None).selected.expect("a window selected");
    let places = overview.shown(None).places;
    let initial_place = overview.place(initial);
    let has_above = places
        .iter()
        .any(|place| place.y + place.height < initial_place.y);
    if !has_above {
        overview.key("Down");
    }
    let selected = overview.shown(None).selected.expect("a window selected");
    overview.key("Up");
    let above = overview.shown(None).selected.expect("a window selected");
    let (above, below) = (overview.place(above), overview.place(selected));
    assert!(
        above.y + above.height < below.y,
        "{above:?} is not above {below:?}"
    );
    overview.key("Down");
    assert_eq!(overview.shown(None).selected, Some(selected));
}

#[test]
fn super_as_part_of_a_shortcut_leaves_it_closed() {
    let overview = Overview::start(false);
    overview.session.key("Super_L", KeyAction::Press);
    overview.key("x");
    overview.session.key("Super_L", KeyAction::Release);
    overview.session.settle();
    assert!(!overview.active());
}

#[test]
fn the_shortcut_opens_and_closes_it() {
    let overview = Overview::start(false);
    overview.session.chord(&["Super_L", "s"]);
    wait_until(|| overview.active(), "Super+S opening it");
    overview.session.chord(&["Super_L", "s"]);
    wait_until(|| !overview.active(), "Super+S closing it");
}

#[test]
fn a_window_clicked_is_focused() {
    let overview = Overview::start(false);
    overview.open();
    assert_eq!(overview.focused(), "blue");
    let (x, y) = overview.place(overview.window("red").id).center();
    overview.session.click(x, y);
    wait_until(|| !overview.active(), "the click closing it");
    assert_eq!(overview.focused(), "red");
}

#[test]
fn the_window_under_the_pointer_closes_from_its_button() {
    let overview = Overview::start(false);
    overview.open();
    let red = overview.window("red").id;
    let place = overview.place(red);
    let (x, y) = place.center();
    overview
        .session
        .request(Request::Pointer(PointerAction::MoveTo {
            x: f64::from(x),
            y: f64::from(y),
        }));
    overview.session.settle();
    // Its top right corner, where the button is.
    let corner = (place.x + place.width, place.y);
    overview.session.click(corner.0, corner.1);
    wait_until(
        || {
            overview
                .session
                .windows()
                .iter()
                .all(|window| window.id != red)
        },
        "red closed",
    );
    assert!(overview.active());
}

#[test]
fn a_window_closed_from_its_button_fades_where_it_is_spread() {
    let overview = Overview::configured(|config| {
        config.desktop.animations.enabled = true;
        config.desktop.animations.speed = 0.25;
    });
    overview.open();
    let red = overview.window("red").id;
    let place = overview.place(red);
    let (width, height) = overview.session.size;
    // Everywhere but red's place and a little round it.
    let away: Vec<(i32, i32)> = (0..height)
        .step_by(16)
        .flat_map(|y| (0..width).step_by(16).map(move |x| (x, y)))
        .filter(|&(x, y)| {
            !((place.x - 20..place.x + place.width + 20).contains(&x)
                && (place.y - 20..place.y + place.height + 20).contains(&y))
        })
        .collect();
    let (x, y) = place.center();
    overview
        .session
        .request(Request::Pointer(PointerAction::MoveTo {
            x: f64::from(x),
            y: f64::from(y),
        }));
    overview.session.settle();
    overview.session.click(place.x + place.width, place.y);
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(800);
    while std::time::Instant::now() < deadline {
        let shot = overview.session.screenshot();
        let seen = away
            .iter()
            .find(|&&(x, y)| close_to(shot.pixel(x, y), rgb(WINDOWS[0].1)));
        assert!(seen.is_none(), "red shown at {seen:?}, away from its place");
    }
}

#[test]
fn a_click_beside_the_windows_goes_back() {
    let overview = Overview::start(false);
    overview.open();
    overview.session.click(2, overview.session.size.1 / 2);
    wait_until(|| !overview.active(), "the click closing it");
    assert_eq!(overview.focused(), "blue");
}

#[test]
fn the_pointer_a_finger_put_away_picks_out_no_window() {
    let overview = Overview::start(false);
    let session = &overview.session;
    session.request(Request::Fake(Fake::Touchscreen(true)));
    let point = |(x, y): (i32, i32)| {
        session.request(Request::Pointer(PointerAction::MoveTo {
            x: f64::from(x),
            y: f64::from(y),
        }));
    };
    point((2, session.size.1 / 2));
    let (red, blue) = (overview.window("red").id, overview.window("blue").id);
    overview.open();
    let spread = overview.place(red).center();
    overview.key("Escape");
    wait_until(|| !overview.active(), "the overview closed");
    point(spread);
    let window = session.window(blue);
    let (x, y) = (
        f64::from(window.x + window.width / 2),
        f64::from(window.y + window.height / 2),
    );
    session.request(Request::Touch(TouchAction::Down { finger: 0, x, y }));
    session.request(Request::Touch(TouchAction::Up { finger: 0 }));
    overview.open();
    assert_eq!(overview.shown(None).selected, Some(blue));
}

#[test]
fn keys_choose_a_window() {
    let overview = Overview::start(false);
    overview.open();
    let blue = overview.window("blue").id;
    assert_eq!(overview.shown(None).selected, Some(blue));
    overview.key("Left");
    let chosen = overview.shown(None).selected.expect("a window selected");
    assert_ne!(chosen, blue);
    overview.key("Return");
    wait_until(|| !overview.active(), "Return closing it");
    assert!(overview.session.window(chosen).focused);

    overview.open();
    overview.key("Right");
    overview.key("Escape");
    wait_until(|| !overview.active(), "Escape closing it");
    assert!(overview.session.window(chosen).focused);
}

#[test]
fn the_others_close_up_when_a_window_goes() {
    let overview = Overview::start(false);
    overview.open();
    overview
        .session
        .request(Request::Close(overview.window("green").id));
    wait_until(
        || overview.shown(None).places.len() == 2,
        "the closed window losing its place",
    );
    assert!(overview.active());
}

#[test]
fn a_window_that_opens_ends_it() {
    let overview = Overview::start(false);
    overview.open();
    let (_client, window) = overview.session.open_window(Solid::new("new", 0xFFFFFF));
    wait_until(|| !overview.active(), "the overview closing");
    assert!(overview.session.window(window.id).focused);
}

#[test]
fn windows_are_drawn_where_they_were_once_it_closes() {
    let overview = Overview::start(true);
    let before = overview.session.screenshot();
    overview.open();
    overview.shown(Some(Switch::Off));
    overview.session.settle();
    assert_eq!(before, overview.session.screenshot());
}

fn push(session: &Session, dx: f64, dy: f64) {
    session.request(Request::Pointer(PointerAction::MoveBy { dx, dy }));
}

#[test]
fn pushing_into_the_top_left_corner_opens_it_and_closes_it() {
    let overview = Overview::start(false);
    let session = &overview.session;
    session.request(Request::Pointer(PointerAction::MoveTo { x: 5.0, y: 5.0 }));
    push(session, -10.0, -10.0);
    push(session, -20.0, -20.0);
    assert!(!overview.active(), "open before pushing far enough");
    push(session, -10.0, -10.0);
    assert!(overview.active());
    // Pushed on, it stays open until the pointer leaves and comes back.
    push(session, -40.0, -40.0);
    assert!(overview.active());
    push(session, 40.0, 40.0);
    push(session, -40.0, -40.0);
    push(session, -40.0, -40.0);
    assert!(!overview.active());
}

#[test]
fn pushing_slowly_into_the_corner_does_nothing() {
    let overview = Overview::start(false);
    let session = &overview.session;
    session.request(Request::Pointer(PointerAction::MoveTo { x: 0.0, y: 0.0 }));
    push(session, -20.0, -20.0);
    std::thread::sleep(std::time::Duration::from_millis(1100));
    push(session, -20.0, -20.0);
    assert!(!overview.active());
}

#[test]
fn the_corner_is_left_to_a_fullscreen_window() {
    let overview = Overview::start(false);
    let session = &overview.session;
    session.fullscreen(overview.window("blue").id, Switch::On);
    session.settle();
    session.request(Request::Pointer(PointerAction::MoveTo { x: 0.0, y: 0.0 }));
    push(session, -50.0, -50.0);
    assert!(!overview.active());
}

fn rearm_and_push_corner(session: &Session) {
    push(session, 40.0, 40.0);
    push(session, -40.0, -40.0);
    push(session, -40.0, -40.0);
}

#[test]
fn dragging_a_window_into_the_top_left_corner_tiles_instead_of_opening_overview() {
    let overview = Overview::start(false);
    let session = &overview.session;
    let id = overview.window("blue").id;
    session.move_window(id, 200, 150);
    session.settle();
    let window = session.window(id);

    session.request(Request::Pointer(PointerAction::MoveTo {
        x: f64::from(window.x + 100),
        y: f64::from(window.y + 20),
    }));
    session.request(Request::Pointer(PointerAction::Press(BTN_LEFT)));
    push(session, -350.0, -250.0);
    push(session, -50.0, -50.0);
    assert!(!overview.active(), "hot corner opened during window drag");

    session.request(Request::Pointer(PointerAction::Release(BTN_LEFT)));
    session.settle();
    assert!(!overview.active(), "hot corner opened on drag release");
    let tiled = session.window(id);
    assert_eq!(
        (tiled.x, tiled.y, tiled.width, tiled.height),
        (8, 8, (session.size.0 - 24) / 2, (session.size.1 - 24) / 2)
    );

    push(session, -50.0, -50.0);
    assert!(
        !overview.active(),
        "hot corner fired after drag release without leaving corner"
    );

    rearm_and_push_corner(session);
    assert!(overview.active(), "hot corner did not recover after rearm");
}

#[test]
fn resizing_a_window_into_the_top_left_corner_leaves_overview_closed() {
    let overview = Overview::start(false);
    let session = &overview.session;
    let id = overview.window("blue").id;
    session.move_window(id, 100, 100);
    session.settle();
    let window = session.window(id);

    session.request(Request::Pointer(PointerAction::MoveTo {
        x: f64::from(window.x - 3),
        y: f64::from(window.y - 3),
    }));
    session.request(Request::Pointer(PointerAction::Press(BTN_LEFT)));
    push(session, -150.0, -150.0);
    push(session, -50.0, -50.0);
    assert!(!overview.active(), "hot corner opened during window resize");

    session.request(Request::Pointer(PointerAction::Release(BTN_LEFT)));
    session.settle();
    let resized = session.window(id);
    assert!(resized.x < window.x && resized.y < window.y);

    push(session, -50.0, -50.0);
    assert!(
        !overview.active(),
        "hot corner fired after resize release without leaving corner"
    );

    rearm_and_push_corner(session);
    assert!(overview.active(), "hot corner did not recover after resize");
}

#[test]
fn dragging_a_window_in_overview_into_the_top_left_corner_keeps_it_open() {
    let overview = Overview::start(false);
    let session = &overview.session;
    overview.open();
    let place = overview.place(overview.window("blue").id);

    session.request(Request::Pointer(PointerAction::MoveTo {
        x: f64::from(place.x + place.width / 2),
        y: f64::from(place.y + place.height / 2),
    }));
    session.request(Request::Pointer(PointerAction::Press(BTN_LEFT)));
    push(session, -1000.0, -1000.0);
    push(session, -50.0, -50.0);
    assert!(overview.active(), "hot corner closed overview during drag");

    session.request(Request::Pointer(PointerAction::Release(BTN_LEFT)));
    push(session, -50.0, -50.0);
    assert!(overview.active(), "hot corner closed overview on release");

    rearm_and_push_corner(session);
    assert!(
        !overview.active(),
        "hot corner did not close overview after rearm"
    );
}

fn in_strip(workspace: usize, point: (i32, i32)) -> (i32, i32) {
    in_strip_of(2, workspace, point)
}

fn in_strip_of(count: usize, workspace: usize, (x, y): (i32, i32)) -> (i32, i32) {
    let scale = 108.0 / 960.0;
    let count = i32::try_from(count).unwrap();
    let left =
        (960 - (count * 108 + (count - 1) * 16)) / 2 + 124 * i32::try_from(workspace).unwrap();
    (
        left + (f64::from(x) * scale).round() as i32,
        24 + (f64::from(y) * scale).round() as i32,
    )
}

fn workspaces(session: &Session) -> (usize, usize) {
    match session.request(Request::Workspaces(None)) {
        Response::Workspaces { count, active } => (count, active),
        other => panic!("workspaces: {other:?}"),
    }
}

#[test]
fn dragged_across_beside_the_windows_the_row_goes_to_the_next_workspace() {
    let overview = Overview::configured(|config| {
        config.desktop.animations.enabled = false;
        config.desktop.workspaces = WorkspaceCount::Fixed(2);
    });
    overview.open();
    let (_, height) = overview.session.size;
    overview
        .session
        .drag((700, height - 40), (150, height - 40));
    wait_until(
        || workspaces(&overview.session) == (2, 2),
        "the second workspace shown",
    );
    assert!(overview.active(), "the drag closed the overview");
}

#[test]
fn the_workspaces_show_along_the_top() {
    let overview = Overview::start(false);
    let red = overview.window("red").id;
    overview.session.move_window(red, 100, 120);
    overview.session.focus(red);
    overview.session.settle();
    let red = overview.session.window(red);
    overview.open();
    let (x, y) = in_strip(0, red.center());
    let pixel = |x, y| overview.session.screenshot().pixel(x, y);
    wait_until(
        || close_to(pixel(x, y), rgb(WINDOWS[0].1)),
        "red in the first workspace",
    );
    let (x, y) = in_strip(1, red.center());
    assert!(
        close_to(pixel(x, y), support::BACKGROUND),
        "the second is empty"
    );
    for place in overview.shown(None).places {
        assert!(place.y >= 128, "{place:?} under the strip");
    }
}

#[test]
fn a_workspace_with_a_window_wanting_attention_is_marked_in_the_strip() {
    let overview = Overview::start(false);
    let asking = overview
        .session
        .open(Solid::new("asking", 0xE0_A020).with_input());
    let Heard::Opened { surface, .. } = asking
        .heard()
        .wait_for("a window", |heard| matches!(heard, Heard::Opened { .. }))
    else {
        unreachable!()
    };
    let asking_id = overview.session.wait_window("asking").id;
    overview.session.focus(overview.window("blue").id);
    overview.session.settle();
    handoff::activate(&surface, &handoff::token(&surface, None));
    wait_until(
        || overview.session.window(asking_id).attention,
        "the window wanting attention",
    );
    overview.open();
    // In the top right corner of the first workspace's picture, in the
    // accent color.
    let (x, y) = (461, 35);
    assert!(close_to(
        overview.session.screenshot().pixel(x, y),
        [0x0F, 0x8B, 0x8D]
    ));
    let (x, y) = in_strip(1, (900, 60));
    assert!(!close_to(
        overview.session.screenshot().pixel(x, y),
        [0x0F, 0x8B, 0x8D]
    ));
}

#[test]
fn a_window_kept_out_of_captures_is_black_in_its_workspace_s_picture_in_them() {
    let overview = Overview::start(false);
    overview.session.change_settings(|desktop| {
        desktop.window_rules = vec![WindowRule {
            app_id: "red".to_owned(),
            hidden_from_captures: true,
            ..WindowRule::default()
        }];
    });
    let red = overview.window("red").id;
    overview.session.move_window(red, 100, 120);
    overview.session.focus(red);
    overview.session.settle();
    let red = overview.session.window(red);
    overview.open();
    let (x, y) = in_strip(0, red.center());
    wait_until(
        || close_to(overview.session.screenshot().pixel(x, y), rgb(WINDOWS[0].1)),
        "red in the first workspace's picture",
    );
    let output = overview.session.outputs()[0].name.clone();
    let copied = screencopy(overview.session.connect(), &output, None, false).expect("a copy");
    assert!(
        close_to(copied.pixel(x, y), [0, 0, 0]),
        "{:?}",
        copied.pixel(x, y)
    );
}

#[test]
fn a_window_on_another_workspace_plays_on_in_its_picture() {
    let overview = Overview::start(false);
    // Never settled: it keeps drawing.
    let _client = overview
        .session
        .open(Solid::new("video", 0xE0_A020).size(400, 300).playing());
    let video = overview.session.wait_window("video");
    overview.session.request(Request::MoveToWorkspace {
        window: video.id,
        workspace: WorkspaceTarget::Number(2),
    });
    overview.session.request(Request::Workspaces(Some(1)));
    overview.key("Super_L");
    wait_until(|| overview.active(), "the overview open");
    let (count, _) = workspaces(&overview.session);
    let (x, y) = in_strip_of(count, 1, overview.session.window(video.id).center());
    // Looked at out of step with the frames, which the colors change with.
    let mut looks = 0_u64;
    let mut played = |color| {
        wait_until(
            || {
                looks += 1;
                std::thread::sleep(std::time::Duration::from_millis(looks % 4 * 7));
                close_to(overview.session.screenshot().pixel(x, y), rgb(color))
            },
            "the picture to play",
        );
    };
    played(0x1F_5FDF);
    played(0xE0_A020);
}

#[test]
fn a_workspace_clicked_is_shown_and_the_overview_stays() {
    let overview = Overview::start(false);
    overview.open();
    let (x, y) = in_strip(1, (480, 320));
    overview.session.click(x, y);
    overview.session.settle();
    assert_eq!(workspaces(&overview.session), (2, 2));
    let shown = overview.shown(None);
    assert!(
        shown.active && shown.places.is_empty(),
        "{:?}",
        shown.places
    );

    let (x, y) = in_strip(0, (480, 320));
    overview.session.click(x, y);
    overview.session.settle();
    assert_eq!(workspaces(&overview.session), (2, 1));
    assert_eq!(overview.shown(None).places.len(), 3);
    overview.session.click(x, y);
    wait_until(|| !overview.active(), "a click on the one shown going back");
}

#[test]
fn a_workspace_clicked_slides_in_with_its_windows_spread() {
    let overview = Overview::configured(|config| {
        config.desktop.animations.enabled = true;
        config.desktop.animations.speed = 0.25;
    });
    overview.open();
    overview.session.settle();
    let red = overview.place(overview.window("red").id);
    let (x, y) = in_strip(1, (480, 320));
    overview.session.click(x, y);
    std::thread::sleep(std::time::Duration::from_millis(250));
    let shot = overview.session.screenshot();
    let row = red.y + red.height / 2;
    let reds: Vec<i32> = (0..960)
        .filter(|&x| close_to(shot.pixel(x, row), rgb(WINDOWS[0].1)))
        .collect();
    let left = reds.first().copied().expect("red on its way out");
    // Out to the left, as large as it was laid out, not back to its size.
    assert!(
        left < red.x - 40,
        "red from {left}, laid out from {}",
        red.x
    );
    assert!(reds.len() <= usize::try_from(red.width).unwrap() + 2);
    overview.session.settle();
    let shot = overview.session.screenshot();
    assert!((0..960).all(|x| !close_to(shot.pixel(x, row), rgb(WINDOWS[0].1))));
    assert!(overview.active());
}

#[test]
fn super_and_the_wheel_go_between_workspaces_and_the_overview_stays() {
    let overview = Overview::start(false);
    overview.open();
    let scroll = |dy: f64| {
        overview.session.key("Super_L", KeyAction::Press);
        overview
            .session
            .request(Request::Pointer(PointerAction::Scroll { dx: 0.0, dy }));
        overview.session.key("Super_L", KeyAction::Release);
        overview.session.settle();
    };
    scroll(1.0);
    assert_eq!(workspaces(&overview.session), (2, 2));
    let shown = overview.shown(None);
    assert!(shown.active && shown.places.is_empty());
    scroll(-1.0);
    assert_eq!(workspaces(&overview.session), (2, 1));
    let shown = overview.shown(None);
    assert!(shown.active, "still open");
    assert_eq!(shown.places.len(), 3);
}

#[test]
fn super_and_the_wheel_as_the_overview_closes_slide_the_desktop_alone() {
    let overview = Overview::configured(|config| {
        config.desktop.animations.enabled = true;
        config.desktop.animations.speed = 0.25;
    });
    overview.open();
    overview.shown(Some(Switch::Off));
    overview.session.key("Super_L", KeyAction::Press);
    overview
        .session
        .request(Request::Pointer(PointerAction::Scroll { dx: 0.0, dy: 1.0 }));
    overview.session.key("Super_L", KeyAction::Release);
    assert_eq!(workspaces(&overview.session), (2, 2));
    // Blue slides away whole, not shrunk into a card going with the row.
    // The 1 px inner rim sits on the bottom row of its 250 px content.
    let shot = overview.session.screenshot();
    let blue = rgb(WINDOWS[2].1);
    let rows = (0..shot.height.cast_signed())
        .filter(|&y| (0..shot.width.cast_signed()).any(|x| close_to(shot.pixel(x, y), blue)))
        .count();
    assert_eq!(rows, 249, "blue drawn {rows} rows high");
}

#[test]
fn a_window_dropped_on_a_workspace_goes_there() {
    let overview = Overview::start(false);
    overview.open();
    let red = overview.window("red").id;
    let from = overview.place(red).center();
    overview.session.drag(from, in_strip(1, (480, 320)));
    overview.session.settle();
    assert_eq!(overview.session.window(red).workspace, 2);
    let shown = overview.shown(None);
    assert!(shown.active, "still open");
    assert_eq!(shown.places.len(), 2);
    assert!(shown.places.iter().all(|place| place.id != red));
    assert_eq!(workspaces(&overview.session), (3, 1));
    assert_ne!(overview.focused(), "red");
}

#[test]
fn a_window_dropped_on_another_display_s_workspace_goes_over() {
    let overview = Overview::configured(|config| {
        config.backend = meridian::config::BackendKind::Headless { outputs: 2 };
    });
    let width = overview.session.outputs()[0].width;
    overview.open();
    let red = overview.window("red").id;
    let from = overview.place(red).center();
    // The display on the right has the one workspace, empty.
    let (x, y) = in_strip_of(1, 0, (480, 320));
    overview.session.drag(from, (width + x, y));
    overview.session.settle();
    let moved = overview.session.window(red);
    assert!(moved.x >= width, "{moved:?} left on the first display");
    assert_eq!(moved.workspace, 1);
    assert!(overview.active(), "still open");
}

#[test]
fn a_window_let_go_over_the_others_comes_before_them() {
    let overview = Overview::start(false);
    overview.open();
    assert_eq!(overview.focused(), "blue");
    let (red, green) = (overview.window("red").id, overview.window("green").id);
    overview
        .session
        .drag(overview.place(red).center(), overview.place(green).center());
    overview.session.settle();
    assert_eq!(overview.focused(), "red");
    overview.key("Escape");
    wait_until(|| !overview.active(), "the overview closed");
    overview.session.settle();
    // In the middle of where red and green overlap.
    let (red, green) = (overview.session.window(red), overview.session.window(green));
    let (left, right) = (
        red.x.max(green.x),
        (red.x + red.width).min(green.x + green.width),
    );
    let (top, bottom) = (
        red.y.max(green.y),
        (red.y + red.height).min(green.y + green.height),
    );
    assert!(left < right && top < bottom, "{red:?} and {green:?} apart");
    let middle = (i32::midpoint(left, right), i32::midpoint(top, bottom));
    let color = overview.session.screenshot().pixel(middle.0, middle.1);
    assert!(
        close_to(color, rgb(WINDOWS[0].1)),
        "{color:02x?} at {middle:?}"
    );
}

#[test]
fn a_window_dropped_elsewhere_goes_back() {
    let overview = Overview::start(false);
    overview.open();
    let red = overview.window("red").id;
    let before = overview.place(red);
    // Above the line near the bottom past which it closes.
    overview.session.drag(before.center(), (20, 500));
    overview.session.settle();
    assert_eq!(overview.place(red), before);
    assert!(overview.active(), "still open");
    assert_eq!(overview.session.window(red).workspace, 1);
}

#[test]
fn a_window_dropped_on_a_workspace_shows_in_its_picture() {
    let overview = Overview::configured(|config| {
        config.desktop.animations.enabled = true;
        config.desktop.animations.speed = 0.25;
    });
    overview.open();
    let red = overview.window("red").id;
    let from = overview.place(red).center();
    let (x, y) = in_strip(1, (480, 320));
    overview.session.drag(from, (x, y));
    overview.session.settle();
    let shot = overview.session.screenshot();
    assert!(!close_to(shot.pixel(x, y), rgb(WINDOWS[0].1)));
    let (x, y) = in_strip_of(3, 1, overview.session.window(red).center());
    assert!(
        close_to(shot.pixel(x, y), rgb(WINDOWS[0].1)),
        "red not in its picture"
    );
}

#[test]
fn a_window_dragged_out_of_a_workspace_picture_comes_to_the_one_shown() {
    let overview = Overview::start(false);
    overview.open();
    let red = overview.window("red").id;
    overview
        .session
        .drag(overview.place(red).center(), in_strip(1, (480, 320)));
    overview.session.settle();
    assert_eq!(workspaces(&overview.session), (3, 1));

    let pictured = in_strip_of(3, 1, overview.session.window(red).center());
    let to = |(x, y): (i32, i32)| {
        overview
            .session
            .request(Request::Pointer(PointerAction::MoveTo {
                x: f64::from(x),
                y: f64::from(y),
            }));
    };
    to(pictured);
    overview
        .session
        .request(Request::Pointer(PointerAction::Press(BTN_LEFT)));
    to((pictured.0, pictured.1 + 100));
    to((480, 400));
    overview.session.settle();
    let shot = overview.session.screenshot();
    assert!(
        close_to(shot.pixel(pictured.0, pictured.1), support::BACKGROUND),
        "red left in the picture it is carried out of"
    );
    assert!(
        close_to(shot.pixel(480, 400), rgb(WINDOWS[0].1)),
        "red not carried"
    );
    overview
        .session
        .request(Request::Pointer(PointerAction::Release(BTN_LEFT)));
    overview.session.settle();
    assert_eq!(overview.session.window(red).workspace, 1);
    assert!(
        overview
            .shown(None)
            .places
            .iter()
            .any(|place| place.id == red)
    );
    assert_eq!(workspaces(&overview.session), (2, 1));
    assert!(overview.active(), "still open");
}

#[test]
fn a_window_dragged_between_workspace_pictures_goes_to_the_one_dropped_on() {
    let overview = Overview::start(false);
    let (red, green) = (overview.window("red").id, overview.window("green").id);
    overview.session.move_window(red, 40, 40);
    overview.session.move_window(green, 600, 200);
    overview.session.settle();
    overview.open();
    overview
        .session
        .drag(overview.place(red).center(), in_strip(1, (480, 320)));
    overview.session.settle();
    overview.session.drag(
        overview.place(green).center(),
        in_strip_of(3, 1, (480, 320)),
    );
    overview.session.settle();
    assert_eq!(workspaces(&overview.session), (3, 1));

    let red_center = overview.session.window(red).center();
    overview
        .session
        .drag(in_strip_of(3, 1, red_center), in_strip_of(3, 2, (480, 320)));
    overview.session.settle();
    assert_eq!(overview.session.window(red).workspace, 3);
    assert_eq!(overview.session.window(green).workspace, 2);
    assert_eq!(workspaces(&overview.session), (4, 1));
    let shown = overview.shown(None);
    assert!(shown.active, "still open");
    assert_eq!(shown.places.len(), 1);
    let shot = overview.session.screenshot();
    let (x, y) = in_strip_of(4, 2, red_center);
    assert!(
        close_to(shot.pixel(x, y), rgb(WINDOWS[0].1)),
        "red not in its picture"
    );
}

#[test]
fn a_window_dragged_up_to_the_strip_shrinks_to_its_picture() {
    let overview = Overview::start(false);
    overview.open();
    let red = overview.window("red").id;
    let to = |(x, y): (i32, i32)| {
        overview
            .session
            .request(Request::Pointer(PointerAction::MoveTo {
                x: f64::from(x),
                y: f64::from(y),
            }));
    };
    let (x, y) = overview.place(red).center();
    to((x, y));
    overview
        .session
        .request(Request::Pointer(PointerAction::Press(BTN_LEFT)));
    to((x, y - 20));
    to((480, 100));
    overview.session.settle();
    let shot = overview.session.screenshot();
    let width = (0..960)
        .filter(|&x| close_to(shot.pixel(x, 100), rgb(WINDOWS[0].1)))
        .count();
    // Its picture is 400 * 108 / 960 = 45 wide.
    assert!((30..70).contains(&width), "{width} wide by the strip");
}

#[test]
fn a_window_is_dragged_out_of_the_picture_of_the_workspace_shown() {
    let overview = Overview::start(false);
    let red = overview.window("red").id;
    overview.session.move_window(red, 40, 40);
    overview.session.focus(red);
    overview.session.settle();
    overview.open();
    overview
        .session
        .drag(in_strip(0, (240, 190)), in_strip(1, (480, 320)));
    overview.session.settle();
    assert_eq!(overview.session.window(red).workspace, 2);
    let shown = overview.shown(None);
    assert!(shown.active, "still open");
    assert!(shown.places.iter().all(|place| place.id != red));
}

#[test]
fn a_window_taken_from_the_picture_of_the_workspace_shown_follows_the_pointer() {
    let overview = Overview::start(false);
    let red = overview.window("red").id;
    overview.session.move_window(red, 40, 40);
    overview.session.focus(red);
    overview.session.settle();
    overview.open();
    let to = |(x, y): (i32, i32)| {
        overview
            .session
            .request(Request::Pointer(PointerAction::MoveTo {
                x: f64::from(x),
                y: f64::from(y),
            }));
    };
    to(in_strip(0, (240, 190)));
    overview
        .session
        .request(Request::Pointer(PointerAction::Press(BTN_LEFT)));
    to((300, 200));
    to((480, 150));
    overview.session.settle();
    let shot = overview.session.screenshot();
    // Its picture, under the pointer where it was taken, beside the arrow.
    assert!(close_to(shot.pixel(476, 146), rgb(WINDOWS[0].1)));
    // Let go away from the strip without a downward flick; it goes back to its place.
    to((480, 400));
    std::thread::sleep(std::time::Duration::from_millis(100));
    overview.session.settle();
    overview
        .session
        .request(Request::Pointer(PointerAction::Release(BTN_LEFT)));
    overview.session.settle();
    assert_eq!(overview.session.window(red).workspace, 1);
    let place = overview.place(red);
    let shot = overview.session.screenshot();
    let (x, y) = place.center();
    assert!(close_to(shot.pixel(x, y + 40), rgb(WINDOWS[0].1)));
}

#[test]
fn with_reduced_motion_the_windows_fade_in_at_their_places_in_the_overview() {
    let overview = Overview::configured(|config| {
        config.desktop.animations = Animations {
            enabled: true,
            speed: 0.1,
            reduced: true,
            ..Animations::default()
        };
    });
    overview.session.key("Super_L", KeyAction::Tap);
    wait_until(|| overview.active(), "the overview open");
    std::thread::sleep(std::time::Duration::from_millis(300));
    let (x, y) = overview.place(overview.window("green").id).center();
    let [red, green, blue] = overview.session.screenshot().pixel(x, y);
    assert!(
        green > red.saturating_add(8) && green > blue,
        "{:02x?} is not the green window fading in at its place",
        [red, green, blue]
    );
}

const BACKDROP: [u8; 3] = [0xee, 0xee, 0xee];
const DARK_BACKDROP: [u8; 3] = [0x1b, 0x1b, 0x1b];

fn card_of(shot: &meridian::control::Image) -> (i32, i32, i32, i32) {
    let (width, height) = (shot.width.cast_signed(), shot.height.cast_signed());
    let shows = |x, y| !close_to(shot.pixel(x, y), BACKDROP);
    let across = |y: i32| {
        let xs: Vec<i32> = (0..width).filter(|&x| shows(x, y)).collect();
        (xs[0], xs[xs.len() - 1] + 1)
    };
    let down = |x: i32| {
        let ys: Vec<i32> = (0..height).filter(|&y| shows(x, y)).collect();
        (ys[0], ys[ys.len() - 1] + 1)
    };
    let (left, right) = across(height / 2);
    // The strip is above the card, apart from it.
    let (top, bottom) = down(width / 2 + 40);
    (left, top, right, bottom)
}

#[test]
fn the_windows_are_spread_inside_a_card_of_the_wallpaper() {
    let overview = Overview::configured(|config| {
        config.desktop.workspaces = WorkspaceCount::Fixed(1);
    });
    overview.open();
    let shot = overview.session.screenshot();
    let (left, top, right, bottom) = card_of(&shot);
    let (width, height) = overview.session.size;
    assert!(left > 40 && right < width - 40, "{left}..{right}");
    assert!(top > 20 && bottom < height - 20, "{top}..{bottom}");
    for place in overview.shown(None).places {
        assert!(
            place.x >= left
                && place.y >= top
                && place.x + place.width <= right
                && place.y + place.height <= bottom,
            "{place:?} is not inside the card {left},{top} to {right},{bottom}"
        );
    }
    assert!(close_to(
        shot.pixel(left + 30, top + 30),
        support::BACKGROUND
    ));
}

#[test]
fn the_card_is_round_at_its_corners() {
    let overview = Overview::configured(|config| {
        config.desktop.workspaces = WorkspaceCount::Fixed(1);
    });
    overview.open();
    let shot = overview.session.screenshot();
    let (left, top, _, _) = card_of(&shot);
    assert!(close_to(shot.pixel(left + 1, top + 1), BACKDROP));
    assert!(close_to(
        shot.pixel(left + 30, top + 30),
        support::BACKGROUND
    ));
}

#[test]
fn the_strip_shows_only_with_more_than_one_workspace() {
    let picture_at = |workspaces: WorkspaceCount| {
        let overview = Overview::configured(|config| config.desktop.workspaces = workspaces);
        overview.open();
        let shot = overview.session.screenshot();
        // Between the two pictures the strip would have, in the middle.
        (
            shot.pixel(480, 60),
            overview
                .shown(None)
                .places
                .iter()
                .map(|place| place.y)
                .min(),
        )
    };
    let (alone, alone_top) = picture_at(WorkspaceCount::Fixed(1));
    let (several, several_top) = picture_at(WorkspaceCount::Fixed(2));
    assert!(close_to(alone, support::BACKGROUND), "{alone:02x?}");
    assert!(close_to(several, BACKDROP), "{several:02x?}");
    assert!(alone_top < several_top);
}

fn light_frosted_background() -> [u8; 3] {
    let [r, g, b, a] = [0.33f32, 0.335, 0.345, 0.36];
    let mix =
        |bg: u8, c: f32| (f64::from(bg) * f64::from(1.0 - a) + f64::from(c) * 255.0).round() as u8;
    [
        mix(support::BACKGROUND[0], r),
        mix(support::BACKGROUND[1], g),
        mix(support::BACKGROUND[2], b),
    ]
}

#[test]
fn glass_shows_the_wallpaper_blurred_and_dimmed_behind_the_card() {
    let behind = |dark: bool, glass: bool| {
        let overview = Overview::configured(|config| {
            config.desktop.workspaces = WorkspaceCount::Fixed(1);
            config.desktop.look.dark = dark;
            config.desktop.glass = glass;
        });
        overview.open();
        overview.session.screenshot().pixel(10, 320)
    };
    assert!(close_to(behind(true, false), DARK_BACKDROP));
    let dimmed = f64::from(support::BACKGROUND[0]) * 0.6;
    let dark_frosted = behind(true, true);
    assert!(
        dark_frosted
            .iter()
            .all(|&channel| (f64::from(channel) - dimmed).abs() <= 4.0),
        "{dark_frosted:02x?} is not the wallpaper dimmed to {dimmed}"
    );
    assert!(close_to(behind(false, false), BACKDROP));
    let expected_light = light_frosted_background();
    let light_frosted = behind(false, true);
    assert!(
        close_to(light_frosted, expected_light),
        "{light_frosted:02x?} is not the wallpaper frosted to {expected_light:02x?}"
    );

    let behind_shell_dark = |glass: bool| {
        let overview = Overview::configured(|config| {
            config.desktop.workspaces = WorkspaceCount::Fixed(1);
            config.desktop.look.dark = false;
            config.desktop.look.shell_dark = true;
            config.desktop.glass = glass;
        });
        overview.open();
        overview.session.screenshot().pixel(10, 320)
    };
    assert!(close_to(behind_shell_dark(false), DARK_BACKDROP));
    let shell_dark_frosted = behind_shell_dark(true);
    assert!(
        shell_dark_frosted
            .iter()
            .all(|&channel| (f64::from(channel) - dimmed).abs() <= 4.0),
        "{shell_dark_frosted:02x?} is not the wallpaper dimmed to {dimmed}"
    );
}

#[test]
fn the_blur_behind_the_card_is_whole_while_it_opens() {
    let overview = Overview::configured(|config| {
        config.desktop.animations.enabled = false;
        config.desktop.glass = true;
    });
    swiping(&overview, 0.0, -150.0);
    let expected = light_frosted_background();
    let frosted = overview.session.screenshot().pixel(5, 635);
    assert!(
        close_to(frosted, expected),
        "{frosted:02x?} is not the wallpaper frosted to {expected:02x?}"
    );
}

#[test]
fn the_desktop_shrinks_into_the_card_as_it_opens() {
    let overview = Overview::configured(|config| {
        config.desktop.animations = Animations {
            enabled: true,
            speed: 0.1,
            ..Animations::default()
        };
    });
    overview.session.key("Super_L", KeyAction::Tap);
    wait_until(|| overview.active(), "the overview open");
    std::thread::sleep(std::time::Duration::from_millis(150));
    // Above the card, which is still nearly as large as the output.
    let early = overview.session.screenshot().pixel(480, 40);
    assert!(close_to(early, support::BACKGROUND), "{early:02x?}");
}

fn with_blue_next_door(configure: impl FnOnce(&mut meridian::config::Config)) -> Overview {
    let overview = Overview::configured(configure);
    let blue = overview.window("blue").id;
    overview.session.request(Request::MoveToWorkspace {
        window: blue,
        workspace: WorkspaceTarget::Number(2),
    });
    overview.session.request(Request::Workspaces(Some(1)));
    overview.session.settle();
    overview.open();
    overview
}

const PEEK_AT: (i32, i32) = (945, 360);

#[test]
fn the_next_workspace_peeks_in_at_the_side_with_its_windows() {
    let overview = with_blue_next_door(|_| {});
    let shot = overview.session.screenshot();
    assert!(close_to(
        shot.pixel(PEEK_AT.0, PEEK_AT.1),
        rgb(WINDOWS[2].1)
    ));
    // Nothing before the first workspace.
    assert!(close_to(shot.pixel(20, 360), BACKDROP));
    assert_eq!(overview.shown(None).places.len(), 2);
}

#[test]
fn a_card_at_the_side_clicked_is_shown() {
    let overview = with_blue_next_door(|_| {});
    overview.session.click(PEEK_AT.0, PEEK_AT.1);
    overview.session.settle();
    assert_eq!(workspaces(&overview.session), (3, 2));
    let shown = overview.shown(None);
    assert!(shown.active, "still open");
    assert_eq!(
        shown
            .places
            .iter()
            .map(|place| place.id)
            .collect::<Vec<_>>(),
        [overview.window("blue").id]
    );
    // The first workspace peeks in on the left, its windows with it.
    let shot = overview.session.screenshot();
    let peeking = (0..70).any(|x| {
        (100..600).any(|y| {
            close_to(shot.pixel(x, y), rgb(WINDOWS[0].1))
                || close_to(shot.pixel(x, y), rgb(WINDOWS[1].1))
        })
    });
    assert!(peeking, "the first workspace does not peek in");
}

#[test]
fn a_window_dropped_on_a_card_at_the_side_goes_there_and_the_view_stays() {
    let overview = with_blue_next_door(|_| {});
    let red = overview.window("red").id;
    let from = overview.place(red).center();
    overview.session.drag(from, PEEK_AT);
    overview.session.settle();
    assert_eq!(overview.session.window(red).workspace, 2);
    let shown = overview.shown(None);
    assert!(shown.active, "still open");
    assert_eq!(workspaces(&overview.session), (3, 1));
    assert_eq!(
        shown
            .places
            .iter()
            .map(|place| place.id)
            .collect::<Vec<_>>(),
        [overview.window("green").id]
    );
    assert_ne!(overview.focused(), "red");
}

#[test]
fn a_window_clicked_as_the_row_slides_to_it_is_chosen() {
    let overview = Overview::configured(|config| {
        config.desktop.animations.enabled = true;
        config.desktop.animations.speed = 0.1;
    });
    let (green, blue) = (overview.window("green").id, overview.window("blue").id);
    for window in [green, blue] {
        overview.session.request(Request::MoveToWorkspace {
            window,
            workspace: WorkspaceTarget::Number(2),
        });
    }
    overview.session.request(Request::Workspaces(Some(1)));
    overview.session.settle();
    overview.open();
    overview.session.click(PEEK_AT.0, PEEK_AT.1);
    wait_until(
        || workspaces(&overview.session) == (3, 2),
        "the row sliding over",
    );
    assert_eq!(overview.focused(), "blue", "the front window of the two");
    // Where green is drawn on its way to its place, blue in front.
    let shot = overview.session.screenshot();
    let (width, height) = (shot.width.cast_signed(), shot.height.cast_signed());
    let drawn: Vec<(i32, i32)> = (120..height)
        .step_by(4)
        .flat_map(|y| (0..width).step_by(4).map(move |x| (x, y)))
        .filter(|&(x, y)| close_to(shot.pixel(x, y), rgb(WINDOWS[1].1)))
        .collect();
    assert!(!drawn.is_empty(), "green not drawn");
    let count = i32::try_from(drawn.len()).unwrap();
    let middle = (
        drawn.iter().map(|&(x, _)| x).sum::<i32>() / count,
        drawn.iter().map(|&(_, y)| y).sum::<i32>() / count,
    );
    overview.session.click(middle.0, middle.1);
    wait_until(|| !overview.active(), "the overview closed");
    assert_eq!(overview.focused(), "green", "clicked at {middle:?}");
}

#[test]
fn a_window_let_go_over_another_stays_in_front_of_it_while_the_other_is_selected() {
    let overview = Overview::configured(|config| {
        config.desktop.animations.enabled = true;
        config.desktop.animations.speed = 0.3;
    });
    overview.open();
    let (red, green) = (overview.window("red").id, overview.window("green").id);
    let (from, over) = (overview.place(red).center(), overview.place(green).center());
    let pointer = |action| overview.session.request(Request::Pointer(action));
    let to = |(x, y): (i32, i32)| PointerAction::MoveTo {
        x: f64::from(x),
        y: f64::from(y),
    };
    pointer(to(from));
    pointer(PointerAction::Press(BTN_LEFT));
    for step in 1..=4 {
        pointer(to((
            from.0 + (over.0 - from.0) * step / 4,
            from.1 + (over.1 - from.1) * step / 4,
        )));
    }
    pointer(PointerAction::Release(BTN_LEFT));
    // On its way back it stays in front of green, which is selected once
    // red has left the pointer, before red is back in its place.
    let shot = overview.session.screenshot();
    assert!(
        close_to(shot.pixel(over.0, over.1), rgb(WINDOWS[0].1)),
        "green over red: {:?}",
        shot.pixel(over.0, over.1)
    );
    wait_until(
        || overview.shown(None).selected == Some(green),
        "green selected",
    );
    // The edge of red's place away from green, which red covers last.
    let home = overview.place(red);
    let edge = if over.0 > from.0 {
        (home.x + 3, from.1)
    } else {
        (home.x + home.width - 3, from.1)
    };
    let shot = overview.session.screenshot();
    assert!(
        !close_to(shot.pixel(edge.0, edge.1), rgb(WINDOWS[0].1)),
        "red already back in its place"
    );
}

#[test]
fn a_click_where_windows_still_overlap_as_it_opens_chooses_the_front_one() {
    let overview = Overview::configured(|config| {
        config.desktop.animations.enabled = true;
        config.desktop.animations.speed = 0.1;
        config.desktop.behaviour.cascade_windows = false;
    });
    // Just below blue, the one in front and selected, where red and green
    // still overlap.
    let blue = overview.window("blue");
    let below_blue = (blue.x + blue.width / 2, blue.y + blue.height + 8);
    for front in ["red", "green"] {
        for name in [front, "blue"] {
            overview
                .session
                .request(Request::Focus(overview.window(name).id));
        }
        overview.session.settle();
        overview.key("Super_L");
        wait_until(|| overview.active(), "the overview open");
        overview.session.click(below_blue.0, below_blue.1);
        wait_until(|| !overview.active(), "the overview closed");
        overview.session.settle();
        assert_eq!(overview.focused(), front);
    }
}

#[test]
fn a_window_held_over_a_card_at_the_side_slides_the_row_over_to_it() {
    let overview = with_blue_next_door(|_| {});
    let red = overview.window("red").id;
    let from = overview.place(red).center();
    let pointer = |action| overview.session.request(Request::Pointer(action));
    let to = |(x, y): (i32, i32)| PointerAction::MoveTo {
        x: f64::from(x),
        y: f64::from(y),
    };
    pointer(to(from));
    pointer(PointerAction::Press(BTN_LEFT));
    pointer(to(PEEK_AT));
    wait_until(
        || workspaces(&overview.session) == (3, 2),
        "the row sliding over",
    );
    // Still in hand: let go over the card now in the middle, it goes there.
    pointer(to((480, 300)));
    pointer(PointerAction::Release(BTN_LEFT));
    overview.session.settle();
    assert_eq!(overview.session.window(red).workspace, 2);
    assert_eq!(workspaces(&overview.session), (3, 2));
    assert!(overview.active());
}

#[test]
fn the_pointer_rides_along_as_a_held_window_slides_the_row() {
    let overview = with_blue_next_door(|_| {});
    let red = overview.window("red").id;
    let from = overview.place(red).center();
    // The card in the middle, between the gaps at its sides.
    let shot = overview.session.screenshot();
    let shows = |x| !close_to(shot.pixel(x, PEEK_AT.1), BACKDROP);
    let left = (0..480).rev().find(|&x| !shows(x)).unwrap_or(0) + 1;
    let right = (480..960).find(|&x| !shows(x)).unwrap_or(960);
    let pointer = |action| overview.session.request(Request::Pointer(action));
    let to = |(x, y): (i32, i32)| PointerAction::MoveTo {
        x: f64::from(x),
        y: f64::from(y),
    };
    pointer(to(from));
    pointer(PointerAction::Press(BTN_LEFT));
    pointer(to(PEEK_AT));
    overview.session.settle();
    wait_until(
        || workspaces(&overview.session) == (3, 2),
        "the row sliding over",
    );
    overview.session.settle();
    // The same spot of the workspace it waited on, one card and a gap
    // over, in the middle now and well away from the edge.
    let shift = right - left + 32;
    let at = (PEEK_AT.0 - shift, PEEK_AT.1);
    assert!(
        at.0 > left && at.0 < right,
        "{at:?} is not in the shown card"
    );
    let shot = overview.session.screenshot();
    assert!(
        close_to(shot.pixel(at.0, at.1), rgb(WINDOWS[0].1)),
        "the window held is not under the pointer: {:02x?}",
        shot.pixel(at.0, at.1)
    );
    // Not over the next card, so no second slide.
    std::thread::sleep(std::time::Duration::from_millis(900));
    assert_eq!(workspaces(&overview.session), (3, 2));
    // Let go where it is: on the workspace now shown.
    pointer(PointerAction::Release(BTN_LEFT));
    overview.session.settle();
    assert_eq!(overview.session.window(red).workspace, 2);
    assert_eq!(workspaces(&overview.session), (3, 2));
}

#[test]
fn the_pointer_and_the_window_held_go_along_with_the_row_step_by_step() {
    let overview = with_blue_next_door(|config| {
        config.desktop.animations = Animations {
            enabled: true,
            speed: 0.1,
            ..Animations::default()
        };
    });
    std::thread::sleep(std::time::Duration::from_millis(2700));
    let red = overview.window("red").id;
    let from = overview.place(red).center();
    let pointer = |action| overview.session.request(Request::Pointer(action));
    let to = |(x, y): (i32, i32)| PointerAction::MoveTo {
        x: f64::from(x),
        y: f64::from(y),
    };
    pointer(to(from));
    pointer(PointerAction::Press(BTN_LEFT));
    pointer(to(PEEK_AT));
    // Where the window in hand shows along the row, its middle.
    let red_at = || {
        let shot = overview.session.screenshot();
        let xs: Vec<i32> = (0..960)
            .filter(|&x| close_to(shot.pixel(x, PEEK_AT.1), rgb(WINDOWS[0].1)))
            .collect();
        (!xs.is_empty()).then(|| i32::midpoint(xs[0], xs[xs.len() - 1]))
    };
    // The wait is 600 ms and the slide 2.5 s: a while in, it is in between.
    std::thread::sleep(std::time::Duration::from_millis(1250));
    let middle = red_at().expect("the window in hand shows");
    assert!(
        middle < PEEK_AT.0 - 100 && middle > 350,
        "the window is {middle} across, not part way from {}",
        PEEK_AT.0
    );
    std::thread::sleep(std::time::Duration::from_millis(2500));
    let end = red_at().expect("the window in hand shows");
    assert!(end < middle - 100, "{end} after {middle}");
    assert_eq!(workspaces(&overview.session), (3, 2));
}

#[test]
fn a_window_let_go_before_the_wait_is_over_does_not_slide_the_row() {
    let overview = with_blue_next_door(|_| {});
    let from = overview.place(overview.window("red").id).center();
    overview.session.drag(from, (480, 300));
    std::thread::sleep(std::time::Duration::from_millis(800));
    assert_eq!(workspaces(&overview.session), (3, 1));
}

#[test]
fn the_pictures_in_the_strip_are_round() {
    let overview = Overview::start(false);
    overview.open();
    let shot = overview.session.screenshot();
    // The second of two, its corner and a little in from it.
    assert!(close_to(shot.pixel(488, 24), BACKDROP));
    assert!(close_to(shot.pixel(498, 34), support::BACKGROUND));
}

fn dock_layer(session: &Session) -> support::solid::Running {
    let client = session.open(Solid::new("dock", 0x3060C0).size(300, 120).layered(
        support::solid::Layered {
            anchor: wayland_protocols_wlr::layer_shell::v1::client::zwlr_layer_surface_v1::Anchor::Bottom,
            ..support::solid::Layered::default()
        },
    ));
    client
        .heard()
        .wait_for("the dock drawn", |heard| *heard == support::Heard::Drawn);
    session.settle();
    client
}

fn card_bottom(overview: &Overview) -> i32 {
    let shot = overview.session.screenshot();
    (0..shot.height.cast_signed())
        .rev()
        .find(|&y| !close_to(shot.pixel(150, y), BACKDROP))
        .expect("a card")
        + 1
}

fn reach(overview: &Overview, pixels: i32) {
    overview.session.request(Request::DockReach(pixels));
    overview.session.settle();
}

#[test]
fn the_card_keeps_above_the_plate_of_the_dock_that_tells_its_reach() {
    let overview = Overview::configured(|config| {
        config.desktop.workspaces = WorkspaceCount::Fixed(1);
    });
    let _dock = dock_layer(&overview.session);
    overview.open();
    let without = card_bottom(&overview);
    let height = overview.session.size.1;
    assert!(without > height - 100, "the card reaches down: {without}");

    reach(&overview, 100);
    let above = card_bottom(&overview);
    assert!(
        above <= height - 100,
        "the card ends at {above}, the plate starts at {}",
        height - 100
    );

    reach(&overview, 0);
    assert_eq!(card_bottom(&overview), without, "as it was with no reach");
}

#[test]
fn a_reach_with_no_dock_on_the_output_changes_nothing() {
    let overview = Overview::configured(|config| {
        config.desktop.workspaces = WorkspaceCount::Fixed(1);
    });
    overview.open();
    let without = card_bottom(&overview);
    reach(&overview, 100);
    assert_eq!(card_bottom(&overview), without);
}

#[test]
fn the_card_glides_when_the_docks_reach_changes() {
    let overview = Overview::configured(|config| {
        config.desktop.workspaces = WorkspaceCount::Fixed(1);
        config.desktop.animations = Animations {
            enabled: true,
            speed: 0.1,
            ..Animations::default()
        };
    });
    let _dock = dock_layer(&overview.session);
    overview.open();
    std::thread::sleep(std::time::Duration::from_millis(2700));
    let height = overview.session.size.1;
    let without = card_bottom(&overview);
    overview.session.request(Request::DockReach(100));
    std::thread::sleep(std::time::Duration::from_millis(150));
    let early = card_bottom(&overview);
    assert!(early > height - 100, "the card jumped: {early}");
    std::thread::sleep(std::time::Duration::from_millis(2700));
    let late = card_bottom(&overview);
    assert!(late <= height - 100 && late < without, "{late}");
}

#[test]
fn the_card_glides_when_the_strip_goes() {
    let overview = Overview::configured(|config| {
        config.desktop.workspaces = WorkspaceCount::Fixed(2);
        config.desktop.animations = Animations {
            enabled: true,
            speed: 0.1,
            ..Animations::default()
        };
    });
    overview.open();
    std::thread::sleep(std::time::Duration::from_millis(2700));
    let at = |shot: &meridian::control::Image| shot.pixel(480, 100);
    assert!(close_to(at(&overview.session.screenshot()), BACKDROP));
    overview
        .session
        .change_settings(|desktop| desktop.workspaces = WorkspaceCount::Fixed(1));
    std::thread::sleep(std::time::Duration::from_millis(150));
    let early = at(&overview.session.screenshot());
    assert!(close_to(early, BACKDROP), "{early:02x?}: the card jumped");
    std::thread::sleep(std::time::Duration::from_millis(2700));
    let late = at(&overview.session.screenshot());
    assert!(close_to(late, support::BACKGROUND), "{late:02x?}");
}

fn along_the_row() -> Overview {
    with_blue_next_door(|config| config.desktop.workspaces = WorkspaceCount::Fixed(3))
}

fn fingers(overview: &Overview, dx: f64) {
    overview
        .session
        .request(Request::Pointer(PointerAction::ScrollFingers {
            dx,
            dy: 0.0,
        }));
}

fn lifted(overview: &Overview) {
    overview
        .session
        .request(Request::Pointer(PointerAction::ScrollLifted));
}

fn blue_at(overview: &Overview, x: i32) -> bool {
    close_to(
        overview.session.screenshot().pixel(x, 360),
        rgb(WINDOWS[2].1),
    )
}

#[test]
fn the_wheel_goes_a_workspace_a_notch_and_the_overview_stays() {
    let overview = along_the_row();
    let notch = |dy: f64| {
        overview
            .session
            .request(Request::Pointer(PointerAction::Scroll { dx: 0.0, dy }));
        overview.session.settle();
    };
    notch(1.0);
    assert_eq!(workspaces(&overview.session), (3, 2));
    assert!(overview.active());
    notch(1.0);
    assert_eq!(workspaces(&overview.session), (3, 3));
    notch(1.0);
    assert_eq!(workspaces(&overview.session), (3, 3), "the end of the row");
    notch(-1.0);
    assert_eq!(workspaces(&overview.session), (3, 2));
    assert!(overview.active());
}

#[test]
fn the_workspace_shortcuts_go_along_the_row_and_the_overview_stays() {
    let overview = along_the_row();
    overview.session.chord(&["Super_L", "Page_Down"]);
    overview.session.settle();
    assert_eq!(workspaces(&overview.session), (3, 2));
    assert!(overview.active(), "still open");
    overview.session.chord(&["Super_L", "Page_Up"]);
    overview.session.settle();
    assert_eq!(workspaces(&overview.session), (3, 1));
    assert!(overview.active());
}

#[test]
fn two_fingers_take_the_row_with_them_and_it_settles_on_the_nearer_workspace() {
    let overview = along_the_row();
    assert!(!blue_at(&overview, 700));
    fingers(&overview, 500.0);
    assert!(blue_at(&overview, 700), "the row is not following");
    assert_eq!(workspaces(&overview.session), (3, 1), "nothing settled yet");
    lifted(&overview);
    wait_until(
        || workspaces(&overview.session) == (3, 2),
        "the second workspace shown",
    );
    fingers(&overview, -200.0);
    lifted(&overview);
    overview.session.settle();
    assert_eq!(workspaces(&overview.session), (3, 2), "less than half way");
    assert!(overview.active());
}

#[test]
fn a_flick_takes_the_row_on_though_the_fingers_went_less_than_half_way() {
    let overview = along_the_row();
    for _ in 0..3 {
        fingers(&overview, 120.0);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    lifted(&overview);
    wait_until(
        || workspaces(&overview.session) == (3, 2),
        "the flick taking it on",
    );
}

#[test]
fn the_row_gives_less_past_its_first_workspace_and_comes_back() {
    let overview = along_the_row();
    fingers(&overview, -400.0);
    let shot = overview.session.screenshot();
    // Without giving less, the card would be 400 in from where it is.
    assert!(!close_to(shot.pixel(300, 360), BACKDROP), "no give at all");
    assert!(close_to(shot.pixel(250, 360), BACKDROP), "too much give");
    lifted(&overview);
    wait_until(
        || !close_to(overview.session.screenshot().pixel(140, 360), BACKDROP),
        "the card back",
    );
    assert_eq!(workspaces(&overview.session), (3, 1));
}

#[test]
fn three_fingers_swipe_the_row_along_in_the_overview() {
    let overview = along_the_row();
    let swipe = |action| overview.session.request(Request::Pointer(action));
    swipe(PointerAction::SwipeBegin { fingers: 3 });
    swipe(PointerAction::SwipeBy {
        dx: -500.0,
        dy: 0.0,
    });
    assert!(blue_at(&overview, 700), "the row is not following");
    assert_eq!(workspaces(&overview.session), (3, 1));
    swipe(PointerAction::SwipeEnd { cancelled: false });
    wait_until(
        || workspaces(&overview.session) == (3, 2),
        "the second workspace shown",
    );
    assert!(overview.active());
}

#[test]
fn three_fingers_on_the_screen_swipe_the_row_along_in_the_overview() {
    for on_window in [true, false] {
        let overview = along_the_row();
        overview
            .session
            .request(Request::Fake(Fake::Touchscreen(true)));
        let start = if on_window {
            let place = overview.shown(None).places[0];
            (
                f64::from(place.x + place.width / 2),
                f64::from(place.y + place.height / 2),
            )
        } else {
            (500.0, 690.0)
        };
        let touch = |action| overview.session.request(Request::Touch(action));
        for finger in 0..3 {
            touch(TouchAction::Down {
                finger,
                x: start.0 + f64::from(finger) * 30.0,
                y: start.1,
            });
        }
        // A few points at a time, as a touchscreen tells of fingers moving.
        for step in 1..=100 {
            for finger in 0..3 {
                touch(TouchAction::Move {
                    finger,
                    x: start.0 + f64::from(finger) * 30.0 - f64::from(step) * 5.0,
                    y: start.1,
                });
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(150));
        for finger in 0..3 {
            touch(TouchAction::Up { finger });
        }
        wait_until(
            || workspaces(&overview.session) == (3, 2),
            &format!("the second workspace shown, fingers on a window: {on_window}"),
        );
        assert!(
            overview.active(),
            "closed, fingers on a window: {on_window}"
        );
    }
}

#[test]
fn a_swipe_cancelled_gets_no_flick() {
    let overview = along_the_row();
    let swipe = |action| overview.session.request(Request::Pointer(action));
    swipe(PointerAction::SwipeBegin { fingers: 3 });
    for _ in 0..3 {
        swipe(PointerAction::SwipeBy {
            dx: -120.0,
            dy: 0.0,
        });
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    swipe(PointerAction::SwipeEnd { cancelled: true });
    overview.session.settle();
    assert_eq!(workspaces(&overview.session), (3, 1));
}

fn swipe(overview: &Overview, action: PointerAction) {
    overview.session.request(Request::Pointer(action));
}

fn swiping(overview: &Overview, dx: f64, dy: f64) {
    let total = dx + dy;
    let first = total.signum() * 20.0;
    let by = |along: f64| {
        if dy == 0.0 {
            PointerAction::SwipeBy { dx: along, dy: 0.0 }
        } else {
            PointerAction::SwipeBy { dx: 0.0, dy: along }
        }
    };
    swipe(overview, PointerAction::SwipeBegin { fingers: 3 });
    swipe(overview, by(first));
    swipe(overview, by(total - first));
    std::thread::sleep(std::time::Duration::from_millis(150));
}

fn let_go(overview: &Overview) {
    swipe(overview, PointerAction::SwipeEnd { cancelled: false });
}

#[test]
fn the_colour_behind_the_card_is_whole_while_it_opens() {
    let overview = Overview::start(false);
    swiping(&overview, 0.0, -150.0);
    let shown = overview.session.screenshot().pixel(5, 635);
    assert!(close_to(shown, BACKDROP), "{shown:02x?}");
}

#[test]
fn three_fingers_up_take_the_overview_open_by_degrees() {
    let overview = Overview::start(false);
    swiping(&overview, 0.0, -150.0);
    assert!(overview.active(), "not opened");
    // Half way: the card, larger than it will be, holds the wallpaper
    // where it will not.
    let shot = overview.session.screenshot();
    assert!(close_to(shot.pixel(90, 200), support::BACKGROUND));
    std::thread::sleep(std::time::Duration::from_millis(300));
    assert_eq!(overview.session.screenshot(), shot, "it goes on by itself");
    swipe(&overview, PointerAction::SwipeBy { dx: 0.0, dy: -90.0 });
    std::thread::sleep(std::time::Duration::from_millis(150));
    let_go(&overview);
    overview.session.settle();
    assert!(overview.active());
    assert!(close_to(
        overview.session.screenshot().pixel(90, 200),
        BACKDROP
    ));
}

#[test]
fn three_fingers_up_let_go_short_of_half_way_leave_it_shut() {
    let overview = Overview::start(false);
    swiping(&overview, 0.0, -60.0);
    assert!(overview.active());
    let_go(&overview);
    wait_until(|| !overview.active(), "it shut");
}

#[test]
fn three_fingers_down_take_the_overview_shut_by_degrees() {
    let overview = Overview::start(false);
    overview.open();
    swiping(&overview, 0.0, 150.0);
    assert!(overview.active(), "not shut");
    let shot = overview.session.screenshot();
    assert!(close_to(shot.pixel(90, 200), support::BACKGROUND));
    swipe(&overview, PointerAction::SwipeBy { dx: 0.0, dy: 90.0 });
    std::thread::sleep(std::time::Duration::from_millis(150));
    let_go(&overview);
    wait_until(|| !overview.active(), "it shut");
}

#[test]
fn three_fingers_down_let_go_short_of_half_way_leave_it_open() {
    let overview = Overview::start(false);
    overview.open();
    swiping(&overview, 0.0, 60.0);
    let_go(&overview);
    overview.session.settle();
    assert!(overview.active());
    assert!(close_to(
        overview.session.screenshot().pixel(90, 200),
        BACKDROP
    ));
}

#[test]
fn three_fingers_the_wrong_way_do_nothing() {
    let overview = Overview::start(false);
    swiping(&overview, 0.0, 120.0);
    let_go(&overview);
    overview.session.settle();
    assert!(!overview.active(), "down opened it");
    overview.open();
    swiping(&overview, 0.0, -120.0);
    let_go(&overview);
    overview.session.settle();
    assert!(overview.active(), "up shut it");
}

#[test]
fn three_fingers_across_take_the_workspaces_with_them_and_settle_on_one() {
    let overview = along_the_row();
    overview.key("Escape");
    wait_until(|| !overview.active(), "the overview shut");
    overview.session.settle();
    let pixel = |x, y| overview.session.screenshot().pixel(x, y);
    let blue = overview.window("blue");
    let blue_mid_x = (blue.x + 960 - 528 + 40).min(940);
    let blue_mid_y = blue.y + blue.height / 2;
    // Blue, on the second workspace, comes in from the right.
    swiping(&overview, -528.0, 0.0);
    assert_eq!(workspaces(&overview.session), (3, 1), "nothing settled yet");
    assert!(
        close_to(pixel(blue_mid_x, blue_mid_y), rgb(WINDOWS[2].1)),
        "blue not coming"
    );
    assert!(
        !close_to(pixel(100, 350), support::BACKGROUND),
        "red not going"
    );
    let_go(&overview);
    wait_until(
        || workspaces(&overview.session) == (3, 2),
        "the second workspace shown",
    );
    overview.session.settle();
    assert!(close_to(pixel(480, 350), rgb(WINDOWS[2].1)));
    assert!(!overview.active());

    swiping(&overview, 200.0, 0.0);
    let_go(&overview);
    overview.session.settle();
    assert_eq!(workspaces(&overview.session), (3, 2), "short of half way");
    assert!(close_to(pixel(480, 350), rgb(WINDOWS[2].1)));
}

const SHELL_XML: &str = r#"<node><interface name="org.gtk.Actions">
  <method name="Activate">
    <arg type="s" direction="in"/><arg type="av" direction="in"/>
    <arg type="a{sv}" direction="in"/>
  </method>
</interface></node>"#;

struct Searching {
    overview: Overview,
    shell: meridian_testing::Service,
    _bus: support::bus::Bus,
    _directory: tempfile::TempDir,
}

impl Searching {
    fn start() -> Self {
        let directory = tempfile::tempdir().unwrap();
        let bus = support::bus::Bus::start(directory.path());
        let shell = meridian_testing::Service::builder("org.hexmoss.meridian.Shell")
            .object("/org/hexmoss/meridian/Shell", SHELL_XML, |_| {
                Ok(meridian_testing::Reply::empty())
            })
            .start(&bus.address);
        let address = bus.address.clone();
        let overview = Overview::configured(|config| {
            config
                .environment
                .push(("DBUS_SESSION_BUS_ADDRESS".into(), address.into()));
        });
        Self {
            overview,
            shell,
            _bus: bus,
            _directory: directory,
        }
    }

    fn output(&self) -> String {
        self.overview.session.outputs()[0].name.clone()
    }

    fn told(&self) -> Vec<(String, String)> {
        self.shell
            .calls_to("Activate")
            .iter()
            .map(|call| {
                let (action, parameters, _): (
                    String,
                    Vec<zbus::OwnedVariant>,
                    std::collections::HashMap<String, zbus::OwnedVariant>,
                ) = call.args();
                let text = parameters
                    .first()
                    .map(|param| {
                        if let Ok((output, typed)) =
                            <(String, String)>::try_from(param.try_clone().unwrap())
                        {
                            format!("{output}:{typed}")
                        } else {
                            param
                                .downcast_ref::<&str>()
                                .map(str::to_owned)
                                .unwrap_or_default()
                        }
                    })
                    .unwrap_or_default();
                (action, text)
            })
            .filter(|(action, _)| {
                matches!(
                    action.as_str(),
                    "search" | "search-open" | "search-key" | "show-apps"
                )
            })
            .collect()
    }

    fn told_are(&self, wanted: &[(&str, &str)]) {
        wait_until(
            || self.told().len() >= wanted.len(),
            "the shell told the keys",
        );
        let wanted: Vec<(String, String)> = wanted
            .iter()
            .map(|(action, text)| ((*action).to_owned(), (*text).to_owned()))
            .collect();
        assert_eq!(self.told(), wanted);
    }
}

#[test]
fn typing_in_the_overview_exits_and_hands_keys_to_search() {
    let searching = Searching::start();
    searching.overview.open();
    searching.overview.session.type_text("fi ");
    searching.overview.key("BackSpace");
    searching.overview.key("Return");
    wait_until(|| !searching.overview.active(), "typing exits the overview");
    let opened = format!("{}:f", searching.output());
    searching.told_are(&[
        ("search-open", &opened),
        ("search-key", "i"),
        ("search-key", " "),
        ("search-key", "BackSpace"),
        ("search-key", "Return"),
    ]);
}

#[test]
fn text_no_key_gives_exits_overview_and_opens_search() {
    let searching = Searching::start();
    searching.overview.open();
    searching.overview.session.type_text("ö");
    wait_until(|| !searching.overview.active(), "typing exits the overview");
    let opened = format!("{}:ö", searching.output());
    searching.told_are(&[("search-open", &opened)]);
}

#[test]
fn space_and_keys_without_text_stay_in_the_overview() {
    let searching = Searching::start();
    searching.overview.open();
    searching.overview.key("Left");
    searching.overview.key("BackSpace");
    searching.overview.key("Return");
    wait_until(|| !searching.overview.active(), "Return closing it");
    assert!(searching.told().is_empty(), "{:?}", searching.told());
}

#[test]
fn shortcut_keys_are_not_typed() {
    let searching = Searching::start();
    searching.overview.open();
    searching.overview.session.chord(&["Control_L", "f"]);
    searching.overview.session.settle();
    assert!(searching.overview.active());
    assert!(searching.told().is_empty(), "{:?}", searching.told());
}

#[test]
fn super_x_in_the_overview_exits_and_opens_search_while_pickers_wait() {
    let searching = Searching::start();
    searching.overview.open();
    for chord in [["Super_L", "period"], ["Super_L", "v"]] {
        searching.overview.session.chord(&chord);
    }
    searching.overview.session.settle();
    assert!(searching.overview.active());
    searching.overview.session.chord(&["Super_L", "x"]);
    wait_until(
        || !searching.overview.active(),
        "Super+X exits the overview",
    );
    let opened = format!("{}:", searching.output());
    searching.told_are(&[("search-open", &opened)]);
    let others: Vec<String> = searching
        .shell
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
        .filter(|action| ["clipboard-history", "emoji-picker"].contains(&action.as_str()))
        .collect();
    assert!(others.is_empty(), "told the shell {others:?}");
    searching.overview.session.type_text("f");
    searching.told_are(&[("search-open", &opened), ("search-key", "f")]);
}

#[test]
fn super_a_in_the_overview_exits_and_opens_apps() {
    let searching = Searching::start();
    searching.overview.open();
    searching.overview.session.chord(&["Super_L", "a"]);
    wait_until(
        || !searching.overview.active(),
        "Super+A exits the overview",
    );
    searching.told_are(&[("show-apps", "")]);
}

#[test]
fn a_key_held_during_search_handoff_repeats_until_released() {
    let searching = Searching::start();
    searching
        .overview
        .session
        .change_settings(|desktop| desktop.input.repeat = KeyRepeat::from_settings(true, 50, 100));
    searching.overview.open();
    searching.overview.session.type_text("a");
    searching
        .overview
        .session
        .key("BackSpace", KeyAction::Press);
    let backspaces = || {
        searching
            .told()
            .iter()
            .filter(|(_, key)| key == "BackSpace")
            .count()
    };
    wait_until(|| backspaces() >= 4, "BackSpace repeating");
    searching
        .overview
        .session
        .key("BackSpace", KeyAction::Release);
    searching.overview.session.settle();
    let held = backspaces();
    std::thread::sleep(std::time::Duration::from_millis(300));
    assert_eq!(backspaces(), held, "no more once it is let go");
}

#[test]
fn typing_in_the_overview_returns_windows_to_the_desktop() {
    let searching = Searching::start();
    searching.overview.open();
    searching.overview.session.type_text("r");
    wait_until(|| !searching.overview.active(), "typing exits the overview");
    searching.overview.session.settle();
    let blue = searching.overview.window("blue");
    let shot = searching.overview.session.screenshot();
    assert!(close_to(
        shot.pixel(blue.x + 20, blue.y + blue.height - 20),
        rgb(WINDOWS[2].1)
    ));
}

const STRIP: u32 = 0xE0_C020;
const STRIP_WIDTH: i32 = 40;

fn empty(configure: impl FnOnce(&mut meridian::config::Config)) -> Overview {
    Overview {
        session: Session::configured(|config| {
            config.desktop.animations.enabled = false;
            configure(config);
        }),
        _clients: Vec::new(),
        windows: Vec::new(),
    }
}

fn left_strip(overview: &Overview, layer: Layer) -> Running {
    named_left_strip(overview, "desktop", layer)
}

fn named_left_strip(overview: &Overview, namespace: &str, layer: Layer) -> Running {
    let client =
        overview.session.open(
            Solid::new(namespace, STRIP)
                .size(STRIP_WIDTH, 0)
                .layered(Layered {
                    layer,
                    anchor: Anchor::Left | Anchor::Top | Anchor::Bottom,
                    ..Layered::default()
                }),
        );
    client
        .heard()
        .wait_for("the strip drawn", |heard| *heard == Heard::Drawn);
    overview.session.settle();
    client
}

fn strip_along(shot: &meridian::control::Image, y: i32, from: i32) -> Option<(i32, i32)> {
    let is_strip = |x| close_to(shot.pixel(x, y), rgb(STRIP));
    let start = (from..shot.width.cast_signed()).find(|&x| is_strip(x))?;
    let end = (start..shot.width.cast_signed())
        .find(|&x| !is_strip(x))
        .unwrap_or(shot.width.cast_signed());
    Some((start, end))
}

#[test]
fn the_layers_under_the_windows_are_in_the_card_scaled_to_it_and_cut_to_its_shape() {
    for layer in [Layer::Bottom, Layer::Background] {
        let overview = empty(|config| config.desktop.workspaces = WorkspaceCount::Fixed(1));
        let _strip = left_strip(&overview, layer);
        overview.open();
        let shot = overview.session.screenshot();
        let (left, top, right, _) = card_of(&shot);
        let (width, height) = overview.session.size;
        let (start, end) = strip_along(&shot, height / 2, 0).expect("the strip in the card");
        assert_eq!(start, left, "{layer:?}: at the edge of the card");
        let scale = f64::from(right - left) / f64::from(width);
        assert!(scale < 0.95, "{layer:?}: the card is not smaller: {scale}");
        let wide = f64::from(STRIP_WIDTH) * scale;
        assert!(
            (f64::from(end - start) - wide).abs() <= 2.0,
            "{layer:?}: {} wide, not {wide}",
            end - start
        );
        assert!(
            close_to(shot.pixel(left + 1, top + 1), BACKDROP),
            "{layer:?}: not cut to the round corner"
        );
        assert!(
            close_to(shot.pixel(left + 30, top + 30), support::BACKGROUND)
                || close_to(shot.pixel(left + 30, top + 30), rgb(STRIP)),
            "{layer:?}: the card under it"
        );
        assert!(
            close_to(shot.pixel(1, height / 2), BACKDROP),
            "{layer:?}: still drawn full size"
        );
    }
}

#[test]
fn the_desktops_icons_are_always_hidden_in_the_overview() {
    let overview = empty(|config| {
        config.desktop.workspaces = WorkspaceCount::Fixed(1);
    });
    let _strip = named_left_strip(&overview, "spiral-desktop", Layer::Bottom);
    overview.open();
    let shot = overview.session.screenshot();
    assert_eq!(
        strip_along(&shot, overview.session.size.1 / 2, 0),
        None,
        "desktop icons must be hidden in the overview"
    );
}

#[test]
fn the_layers_under_the_windows_are_in_the_cards_at_the_sides_too() {
    let overview = with_blue_next_door(|_| {});
    let _strip = left_strip(&overview, Layer::Bottom);
    let shot = overview.session.screenshot();
    let (width, height) = overview.session.size;
    // The shown card ends before the slice of the next, whose left edge has
    // the strip.
    let (_, shown_ends) = strip_along(&shot, height / 2, 0).expect("the strip in the shown card");
    let (start, _) = strip_along(&shot, height / 2, shown_ends + 1).expect("the strip in the peek");
    assert!(start > width * 3 / 4, "{start}");
}

#[test]
fn the_layers_under_the_windows_shrink_with_the_card_as_it_opens() {
    let strip = |swipe_up: Option<f64>| {
        let overview = empty(|_| {});
        let _strip = left_strip(&overview, Layer::Bottom);
        match swipe_up {
            Some(by) => swiping(&overview, 0.0, -by),
            None => overview.open(),
        }
        let shot = overview.session.screenshot();
        strip_along(&shot, overview.session.size.1 / 2, 0).expect("the strip")
    };
    let (half_start, half_end) = strip(Some(150.0));
    let (rest_start, rest_end) = strip(None);
    assert!(half_start > 4, "the strip stayed at the edge: {half_start}");
    assert!(half_start < rest_start, "{half_start} against {rest_start}");
    assert!(
        rest_end - rest_start < half_end - half_start && half_end - half_start < STRIP_WIDTH,
        "{} at rest, {} half way",
        rest_end - rest_start,
        half_end - half_start
    );
}

#[test]
fn a_toolkit_window_spread_stays_round_at_its_corners() {
    use meridian_canvas::{Edit, Group, NodeData, NodeId, Rect, Rectangle};
    let session = Session::configured(|config| {
        config.desktop.workspaces = WorkspaceCount::Fixed(1);
        config.desktop.animations.enabled = false;
    });
    let id = |n| NodeId(std::num::NonZeroU32::new(n).unwrap());
    let mut painted = support::canvas::Painted::window(session.connect(), "toolkit", 24);
    painted.edit(&[
        Edit::Size {
            width: 600,
            height: 400,
        },
        Edit::Node {
            id: id(1),
            node: NodeData::Group(Group::default()),
        },
        Edit::Node {
            id: id(2),
            node: NodeData::Rectangle(Rectangle {
                rect: Rect {
                    x: 0.0,
                    y: 0.0,
                    width: 600.0,
                    height: 400.0,
                },
                radii: [0.0; 4],
                color: [1.0, 0.0, 0.0, 1.0],
                bottom: None,
                border: None,
            }),
        },
        Edit::Children {
            group: id(1),
            children: vec![id(2)],
        },
        Edit::Root(Some(id(1))),
    ]);
    let window = session.wait_window("toolkit");
    // Focused, and so selected, it would be drawn lifted off its place.
    let (other, _) = session.open_window(Solid::new("other", 0x30_60C0).size(300, 200));
    let overview = Overview {
        session,
        _clients: vec![other],
        windows: Vec::new(),
    };
    overview.open();
    let place = overview.place(window.id);
    assert!(place.width < 600, "not spread smaller: {place:?}");
    let shot = overview.session.screenshot();
    let red = |x: i32, y: i32| shot.pixel(x, y) == [0xFF, 0, 0];
    let (right, bottom) = (place.x + place.width - 1, place.y + place.height - 1);
    assert!(red(place.x + place.width / 2, place.y + place.height / 2));
    assert!(red(place.x + place.width / 2, place.y + 1), "its top edge");
    for (x, y) in [
        (place.x, place.y),
        (right, place.y),
        (place.x, bottom),
        (right, bottom),
    ] {
        assert!(!red(x, y), "square at ({x}, {y})");
    }
}

#[test]
fn a_canvas_shrinking_with_the_card_is_drawn_at_its_own_size_and_not_again() {
    use meridian_canvas::{Edit, Group, Icon, NodeData, NodeId, Rect};
    let folder = tempfile::tempdir().unwrap();
    let log = folder.path().join("pacing");
    let session = Session::configured(|config| {
        config.pacing_log = Some(log.clone());
        config.desktop.workspaces = WorkspaceCount::Fixed(1);
        config.desktop.animations = Animations {
            enabled: true,
            speed: 0.3,
            ..Animations::default()
        };
    });
    let (width, height) = session.size;
    let id = |n| NodeId(std::num::NonZeroU32::new(n).unwrap());
    let mut painted = support::canvas::Painted::on(
        session.connect(),
        (width.cast_unsigned(), height.cast_unsigned()),
        Layer::Bottom,
    );
    painted.edit(&[
        Edit::Size {
            width: width.cast_unsigned(),
            height: height.cast_unsigned(),
        },
        Edit::Node {
            id: id(1),
            node: NodeData::Group(Group::default()),
        },
        Edit::Node {
            id: id(2),
            node: NodeData::Icon(Icon {
                rect: Rect {
                    x: 40.0,
                    y: 40.0,
                    width: 64.0,
                    height: 64.0,
                },
                names: vec!["folder-documents".to_owned()],
                palette: [[1.0; 4]; 4],
            }),
        },
        Edit::Children {
            group: id(1),
            children: vec![id(2)],
        },
        Edit::Root(Some(id(1))),
    ]);
    let taken = || {
        std::fs::read_to_string(&log)
            .unwrap()
            .lines()
            .filter(|line| line.starts_with("taken ") && !line.contains(" icons=0 "))
            .count()
    };
    wait_until(|| taken() > 0, "the icon taken up");
    session.settle();
    let before = taken();
    let overview = Overview {
        session,
        _clients: Vec::new(),
        windows: Vec::new(),
    };
    overview.open();
    wait_until(
        || {
            let shot = overview.session.screenshot();
            let (left, _, right, _) = card_of(&shot);
            right - left < width * 9 / 10
        },
        "the card shrunk",
    );
    overview.session.settle();
    assert_eq!(taken(), before, "the icon taken up again at another size");
    let shot = overview.session.screenshot();
    let (left, top, right, _) = card_of(&shot);
    let scale = f64::from(right - left) / f64::from(width);
    let inside = |at: f64, from: i32| from + (at * scale).round() as i32;
    let shows = |x: f64, y: f64| {
        !close_to(
            shot.pixel(inside(x, left), inside(y, top)),
            support::BACKGROUND,
        )
    };
    assert!(shows(72.0, 72.0), "the icon not in the card where it is");
    assert!(!shows(36.0, 72.0) && !shows(108.0, 72.0), "the icon larger");
}

#[test]
fn the_pointer_moved_off_the_card_it_rides_with_stays_where_it_is_put() {
    let overview = with_blue_next_door(|config| {
        config.desktop.animations = Animations {
            enabled: true,
            speed: 0.3,
            ..Animations::default()
        };
    });
    std::thread::sleep(std::time::Duration::from_millis(1500));
    let red = overview.window("red").id;
    let from = overview.place(red).center();
    let pointer = |action| overview.session.request(Request::Pointer(action));
    let to = |(x, y): (i32, i32)| PointerAction::MoveTo {
        x: f64::from(x),
        y: f64::from(y),
    };
    pointer(to(from));
    pointer(PointerAction::Press(BTN_LEFT));
    pointer(to(PEEK_AT));
    wait_until(
        || workspaces(&overview.session) == (3, 2),
        "the row sliding over",
    );
    // Up to the strip while the row still slides.
    let picture = in_strip_of(3, 0, (480, 320));
    pointer(to(picture));
    for _ in 0..5 {
        std::thread::sleep(std::time::Duration::from_millis(100));
        assert_eq!(
            overview.session.outputs()[0].pointer_at,
            Some(picture),
            "the pointer went on with the row"
        );
    }
    pointer(PointerAction::Release(BTN_LEFT));
}

#[test]
fn a_modal_dialog_stays_over_its_parent() {
    let overview = Overview::start(false);
    let _client = overview.session.open(
        Solid::new("parent", 0xFFFF00)
            .size(400, 300)
            .with_modal_child(),
    );
    overview.session.wait_count(5);
    overview.session.settle();
    let windows = overview.session.windows();
    let parent = windows
        .iter()
        .find(|window| window.app_id == "parent" && window.parent == 0)
        .expect("the parent");
    let dialog = windows
        .iter()
        .find(|window| window.parent == parent.id.0)
        .expect("the dialog");
    overview.open();
    let (over, under) = (overview.place(dialog.id), overview.place(parent.id));
    let inside = over.x >= under.x
        && over.y >= under.y
        && over.x + over.width <= under.x + under.width
        && over.y + over.height <= under.y + under.height;
    assert!(inside, "{over:?} over {under:?}");
    let shown = overview
        .session
        .screenshot()
        .pixel(over.x + over.width / 2, over.y + over.height / 2);
    assert!(close_to(shown, [0xF0, 0xF0, 0xF0]), "{shown:?}");
}

#[test]
fn no_line_of_the_backdrop_shows_between_a_spread_window_and_its_shadow() {
    let overview = Overview::start(false);
    overview.open();
    let shot = overview.session.screenshot();
    let light = |(x, y): (i32, i32)| shot.pixel(x, y).iter().map(|&c| u32::from(c)).sum::<u32>();
    for (name, color, _) in WINDOWS {
        let place = overview.place(overview.window(name).id);
        let (cx, cy) = (place.x + place.width / 2, place.y + place.height / 2);
        // The top is the window's titlebar, of another color.
        for (dx, dy) in [(0, 1), (1, 0), (-1, 0)] {
            let mut at = (cx, cy);
            while close_to(shot.pixel(at.0, at.1), rgb(color)) {
                at = (at.0 + dx, at.1 + dy);
            }
            // Step past the 1 px inner rim to the first shadow pixel outside
            // the window; the shadow lightens going out, whereas a backdrop
            // gap at the edge is lighter than the shadow past it.
            let outside = (at.0 + dx, at.1 + dy);
            let (edge, past) = (light(outside), light((outside.0 + dx, outside.1 + dy)));
            assert!(edge <= past, "{name} past {outside:?}: {edge} then {past}");
        }
    }
}

#[test]
fn the_pointer_over_a_parent_picks_its_modal_dialog() {
    let overview = Overview::start(false);
    let _client = overview.session.open(
        Solid::new("parent", 0xFFFF00)
            .size(400, 300)
            .with_modal_child(),
    );
    overview.session.wait_count(5);
    overview.session.settle();
    let windows = overview.session.windows();
    let parent = windows
        .iter()
        .find(|window| window.app_id == "parent" && window.parent == 0)
        .expect("the parent");
    let dialog = windows
        .iter()
        .find(|window| window.parent == parent.id.0)
        .expect("the dialog");
    overview.open();
    let (over, under) = (overview.place(dialog.id), overview.place(parent.id));
    // The parent's top left, beside its dialog.
    overview
        .session
        .request(Request::Pointer(PointerAction::MoveTo {
            x: f64::from(under.x + 6),
            y: f64::from(under.y + 6),
        }));
    overview.session.settle();
    assert_eq!(overview.shown(None).selected, Some(dialog.id));
    let shown = overview
        .session
        .screenshot()
        .pixel(over.x + over.width / 2, over.y + over.height / 2);
    assert!(close_to(shown, [0xF0, 0xF0, 0xF0]), "{shown:?}");
}

fn overview_shown(session: &Session) -> Shown {
    match session.request(Request::Overview(None)) {
        Response::Overview {
            active,
            selected,
            places,
        } => Shown {
            active,
            selected,
            places,
        },
        other => panic!("overview: {other:?}"),
    }
}

fn overview_open_and_pick(session: &Session, target: impl FnOnce(&[Place]) -> (i32, i32)) {
    session.key("Super_L", KeyAction::Tap);
    wait_until(|| overview_shown(session).active, "the overview open");
    session.settle();
    let places = overview_shown(session).places;
    let (x, y) = target(&places);
    session.click(x, y);
    wait_until(|| !overview_shown(session).active, "the overview closed");
    session.settle();
}

fn place_of(places: &[Place], id: WindowId) -> Place {
    *places
        .iter()
        .find(|place| place.id == id)
        .expect("place for window")
}

fn dimmed_color(color: [u8; 3], under: [u8; 3]) -> bool {
    color
        .iter()
        .zip(under)
        .all(|(&channel, base)| channel.abs_diff((f64::from(base) * 0.7).round() as u8) <= 8)
}

fn assert_modal_family_above(
    session: &Session,
    ids: (WindowId, WindowId, WindowId),
    points: ((i32, i32), (i32, i32)),
    context: &str,
) {
    let (other, parent, dialog) = ids;
    let (parent_edge, dialog_mid) = points;
    assert!(session.window(dialog).focused, "{context}: dialog focused");
    let stack: Vec<WindowId> = session
        .windows()
        .into_iter()
        .map(|window| window.id)
        .collect();
    assert_eq!(stack, vec![other, parent, dialog], "{context}: stack order");
    let shot = session.screenshot();
    let edge = shot.pixel(parent_edge.0, parent_edge.1);
    assert!(
        dimmed_color(edge, rgb(0xFF_0000)),
        "{context}: parent must be visible above other, saw {edge:02x?}"
    );
    let mid = shot.pixel(dialog_mid.0, dialog_mid.1);
    assert!(
        close_to(mid, [0xF0, 0xF0, 0xF0]),
        "{context}: modal dialog must stay visible on top, saw {mid:02x?}"
    );
}

#[test]
fn refocusing_a_modal_parent_or_dialog_raises_both_above_other_windows() {
    let session = Session::start();
    let (_other_client, other_window) = session.open_window(
        Solid::new("other", 0x00_00FF)
            .size(400, 300)
            .decorations(Decorations::Server),
    );
    let _parent_client = session.open(
        Solid::new("parent", 0xFF_0000)
            .size(400, 300)
            .decorations(Decorations::Server)
            .with_modal_child(),
    );
    session.wait_count(3);
    session.settle();
    let windows = session.windows();
    let parent = windows
        .iter()
        .find(|w| w.app_id == "parent" && w.parent == 0)
        .expect("the parent")
        .id;
    let dialog = windows
        .iter()
        .find(|w| w.parent == parent.0)
        .expect("the dialog")
        .id;
    let ids = (other_window.id, parent, dialog);

    session.move_window(ids.0, 180, 140);
    session.move_window(parent, 180, 140);
    session.settle();
    let (p_info, d_info) = (session.window(parent), session.window(dialog));
    let parent_edge = (p_info.x + 20, p_info.y + p_info.height / 2);
    let points = (parent_edge, d_info.center());
    assert_modal_family_above(&session, ids, points, "initial");

    let focus_other = || {
        overview_open_and_pick(&session, |places| place_of(places, ids.0).center());
        assert!(session.window(ids.0).focused);
        assert!(close_to(
            session.screenshot().pixel(parent_edge.0, parent_edge.1),
            rgb(0x00_00FF)
        ));
    };

    focus_other();
    overview_open_and_pick(&session, |places| {
        let (under, over) = (place_of(places, parent), place_of(places, dialog));
        assert!(over.x > under.x + 4, "{over:?} over {under:?}");
        (under.x + (over.x - under.x) / 2, under.y + under.height / 2)
    });
    assert_modal_family_above(&session, ids, points, "refocus parent via overview");

    focus_other();
    overview_open_and_pick(&session, |places| place_of(places, dialog).center());
    assert_modal_family_above(&session, ids, points, "refocus dialog via overview");
}

#[test]
fn a_window_dropped_on_the_picture_of_a_card_at_the_side_grows_in_its_place_in_that_card() {
    let overview = with_blue_next_door(|config| {
        config.desktop.animations = Animations {
            enabled: true,
            speed: 0.3,
            ..Animations::default()
        };
    });
    let red = overview.window("red").id;
    overview.session.settle();
    let color = rgb(WINDOWS[0].1);
    // How far down red's top is where the card peeks in.
    let red_top = || {
        let shot = overview.session.screenshot();
        (100..600).find(|&y| close_to(shot.pixel(PEEK_AT.0, y), color))
    };
    overview
        .session
        .drag(overview.place(red).center(), in_strip_of(3, 1, (200, 320)));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(4);
    let mut seen = Vec::new();
    while std::time::Instant::now() < deadline {
        seen.extend(red_top());
    }
    let rest = *seen.last().expect("red in the card at the side");
    // Out of the middle of its place, not down from the strip above.
    assert!(
        seen.iter().any(|&top| top > rest + 4),
        "red came in at rest: {seen:?}"
    );
    assert!(
        seen.iter().all(|&top| top + 2 >= rest),
        "red came from above: {seen:?}"
    );
    assert_eq!(workspaces(&overview.session), (3, 1));
}

fn point_to(session: &Session, (x, y): (i32, i32)) {
    session.request(Request::Pointer(PointerAction::MoveTo {
        x: f64::from(x),
        y: f64::from(y),
    }));
}

fn drag_green_down(overview: &Overview, y: i32) -> (i32, i32) {
    let green = overview.window("green").id;
    let start = overview.place(green).center();
    point_to(&overview.session, start);
    overview
        .session
        .request(Request::Pointer(PointerAction::Press(BTN_LEFT)));
    point_to(&overview.session, (start.0, start.1 + 20));
    point_to(&overview.session, (start.0, y));
    // Held still, it is let go without a flick.
    std::thread::sleep(std::time::Duration::from_millis(150));
    overview.session.settle();
    start
}

fn closed(overview: &Overview, name: &str) -> bool {
    let id = overview.window(name).id;
    overview
        .session
        .windows()
        .iter()
        .all(|window| window.id != id)
}

#[test]
fn a_window_dragged_down_past_the_line_closes_let_go() {
    let overview = Overview::start(false);
    overview.open();
    let height = overview.session.size.1;
    drag_green_down(&overview, height - 20);
    overview
        .session
        .request(Request::Pointer(PointerAction::Release(BTN_LEFT)));
    wait_until(|| closed(&overview, "green"), "green closed");
    assert!(overview.active());
}

#[test]
fn a_window_let_go_above_the_line_goes_back_to_its_place() {
    let overview = Overview::start(false);
    overview.open();
    let green = overview.window("green").id;
    let place = overview.place(green);
    let height = overview.session.size.1;
    drag_green_down(&overview, height * 3 / 4);
    overview
        .session
        .request(Request::Pointer(PointerAction::Release(BTN_LEFT)));
    overview.session.settle();
    std::thread::sleep(std::time::Duration::from_millis(300));
    assert!(!closed(&overview, "green"));
    assert_eq!(overview.place(green), place);
}

#[test]
fn a_window_dragged_down_shrinks_and_past_the_line_shows_a_red_rim() {
    let overview = Overview::start(false);
    overview.open();
    let green = overview.window("green").id;
    let place = overview.place(green);
    let height = overview.session.size.1;
    let (x, _) = drag_green_down(&overview, height - 20);
    let shot = overview.session.screenshot();
    let row = height - 20;
    let wide = (0..overview.session.size.0)
        .filter(|&x| close_to(shot.pixel(x, row), rgb(WINDOWS[1].1)))
        .count();
    let wide = i32::try_from(wide).unwrap();
    assert!(
        (place.width * 5 / 10..place.width * 7 / 10).contains(&wide),
        "{wide} wide of {}",
        place.width
    );
    // Shrunk about the pointer, its left edge is three fifths as far from
    // it, the rim just outside.
    let left = x - (x - place.x) * 3 / 5;
    let rim = shot.pixel(left - 3, row);
    assert!(close_to(rim, [217, 51, 51]), "{rim:?} beside it");
    overview
        .session
        .request(Request::Pointer(PointerAction::Release(BTN_LEFT)));
}

#[test]
fn a_window_flicked_down_closes_above_the_line() {
    let overview = Overview::start(false);
    overview.open();
    let green = overview.window("green").id;
    let (x, y) = overview.place(green).center();
    point_to(&overview.session, (x, y));
    overview
        .session
        .request(Request::Pointer(PointerAction::Press(BTN_LEFT)));
    for step in 1..=4 {
        point_to(&overview.session, (x, y + 15 * step));
    }
    overview
        .session
        .request(Request::Pointer(PointerAction::Release(BTN_LEFT)));
    wait_until(|| closed(&overview, "green"), "green closed by the flick");
}

#[test]
fn a_window_its_app_keeps_open_goes_back_to_its_place() {
    let overview = Overview::start(false);
    let (_client, kept) = overview
        .session
        .open_window(Solid::new("kept", 0xE0E0E0).size(300, 200).staying_open());
    overview.session.settle();
    overview.open();
    let place = overview.place(kept.id);
    let (x, y) = place.center();
    point_to(&overview.session, (x, y));
    overview
        .session
        .request(Request::Pointer(PointerAction::Press(BTN_LEFT)));
    point_to(&overview.session, (x, y + 20));
    point_to(&overview.session, (x, overview.session.size.1 - 10));
    std::thread::sleep(std::time::Duration::from_millis(150));
    overview
        .session
        .request(Request::Pointer(PointerAction::Release(BTN_LEFT)));
    // Settling would wait out the hold.
    std::thread::sleep(std::time::Duration::from_millis(200));
    assert_ne!(
        overview.session.screenshot().pixel(x, y),
        [0xE0, 0xE0, 0xE0],
        "held where it was let go while its app is asked"
    );
    std::thread::sleep(std::time::Duration::from_millis(1300));
    overview.session.settle();
    assert_eq!(overview.place(kept.id), place);
    assert!(close_to(
        overview.session.screenshot().pixel(x, y),
        [0xE0, 0xE0, 0xE0]
    ));
}

#[test]
fn a_window_dragged_from_the_right_neighbor_workspace_moves_to_the_active_one() {
    let overview = with_blue_next_door(|_| {});
    let blue = overview.window("blue").id;
    let blue_rgb = rgb(WINDOWS[2].1);
    point_to(&overview.session, PEEK_AT);
    overview
        .session
        .request(Request::Pointer(PointerAction::Press(BTN_LEFT)));
    point_to(&overview.session, (PEEK_AT.0 - 20, PEEK_AT.1));
    point_to(&overview.session, (480, 360));
    overview.session.settle();
    let carried = overview.session.screenshot();
    assert!(
        close_to(carried.pixel(480, 360), blue_rgb),
        "blue not carried at pointer: {:02x?}",
        carried.pixel(480, 360)
    );
    overview
        .session
        .request(Request::Pointer(PointerAction::Release(BTN_LEFT)));
    overview.session.settle();
    assert_eq!(overview.session.window(blue).workspace, 1);
    assert!(overview.active());
    assert!(
        overview
            .shown(None)
            .places
            .iter()
            .any(|place| place.id == blue)
    );
    assert_eq!(workspaces(&overview.session), (2, 1));
}

#[test]
fn a_window_dragged_from_the_left_neighbor_workspace_moves_to_the_active_one() {
    let overview = with_blue_next_door(|_| {});
    let (red, green) = (overview.window("red").id, overview.window("green").id);
    // Switch to workspace 2 so workspace 1 peeks in on the left.
    overview.session.click(PEEK_AT.0, PEEK_AT.1);
    overview.session.settle();
    assert_eq!(workspaces(&overview.session), (3, 2));
    let shot = overview.session.screenshot();
    let red_rgb = rgb(WINDOWS[0].1);
    let green_rgb = rgb(WINDOWS[1].1);
    let left_hit = (0..70)
        .flat_map(|x| (120..580).map(move |y| (x, y)))
        .find_map(|(x, y)| {
            let pixel = shot.pixel(x, y);
            if close_to(pixel, red_rgb) {
                Some(((x, y), red, red_rgb))
            } else if close_to(pixel, green_rgb) {
                Some(((x, y), green, green_rgb))
            } else {
                None
            }
        })
        .expect("a window peeking in on the left");
    let (from, picked, color) = left_hit;
    point_to(&overview.session, from);
    overview
        .session
        .request(Request::Pointer(PointerAction::Press(BTN_LEFT)));
    point_to(&overview.session, (from.0 + 20, from.1));
    point_to(&overview.session, (480, 360));
    overview.session.settle();
    assert!(
        close_to(overview.session.screenshot().pixel(480, 360), color),
        "left neighbor window not carried at pointer"
    );
    overview
        .session
        .request(Request::Pointer(PointerAction::Release(BTN_LEFT)));
    overview.session.settle();
    assert_eq!(overview.session.window(picked).workspace, 2);
    assert!(overview.active());
    assert!(
        overview
            .shown(None)
            .places
            .iter()
            .any(|place| place.id == picked)
    );
    assert_eq!(workspaces(&overview.session), (3, 2));
}

#[test]
fn a_touch_drag_from_a_neighbor_workspace_moves_the_window_and_tap_switches() {
    let overview = with_blue_next_door(|_| {});
    overview
        .session
        .request(Request::Fake(Fake::Touchscreen(true)));
    let blue = overview.window("blue").id;
    let touch = |action| overview.session.request(Request::Touch(action));
    touch(TouchAction::Down {
        finger: 0,
        x: f64::from(PEEK_AT.0),
        y: f64::from(PEEK_AT.1),
    });
    touch(TouchAction::Move {
        finger: 0,
        x: f64::from(PEEK_AT.0 - 20),
        y: f64::from(PEEK_AT.1),
    });
    touch(TouchAction::Move {
        finger: 0,
        x: 480.0,
        y: 360.0,
    });
    touch(TouchAction::Up { finger: 0 });
    overview.session.settle();
    assert_eq!(overview.session.window(blue).workspace, 1);
    assert!(overview.active());
    assert_eq!(workspaces(&overview.session), (2, 1));

    // A plain click on the peeking right card still switches cleanly.
    overview.session.click(PEEK_AT.0, PEEK_AT.1);
    overview.session.settle();
    assert_eq!(workspaces(&overview.session), (2, 2));
    assert!(overview.active());
}

#[test]
fn a_neighbor_window_can_return_to_its_card_drop_on_the_strip_or_close() {
    let overview = with_blue_next_door(|config| {
        config.desktop.workspaces = WorkspaceCount::Fixed(3);
    });
    let blue = overview.window("blue").id;
    // Drag out slightly and drop back onto its neighbor workspace.
    overview.session.drag(PEEK_AT, (PEEK_AT.0 - 12, PEEK_AT.1));
    overview.session.settle();
    assert_eq!(overview.session.window(blue).workspace, 2);
    assert_eq!(workspaces(&overview.session), (3, 1));

    // Drag onto workspace 3 in the top strip.
    overview
        .session
        .drag(PEEK_AT, in_strip_of(3, 2, (480, 320)));
    overview.session.settle();
    assert_eq!(overview.session.window(blue).workspace, 3);
    assert!(overview.active());

    // Switch to workspace 2 so workspace 3 peeks on the right, then drag blue down to close.
    let (sx, sy) = in_strip_of(3, 1, (480, 320));
    overview.session.click(sx, sy);
    overview.session.settle();
    assert_eq!(workspaces(&overview.session), (3, 2));
    let height = overview.session.size.1;
    point_to(&overview.session, PEEK_AT);
    overview
        .session
        .request(Request::Pointer(PointerAction::Press(BTN_LEFT)));
    point_to(&overview.session, (PEEK_AT.0 - 20, PEEK_AT.1));
    point_to(&overview.session, (480, height - 20));
    std::thread::sleep(std::time::Duration::from_millis(150));
    overview.session.settle();
    overview
        .session
        .request(Request::Pointer(PointerAction::Release(BTN_LEFT)));
    wait_until(|| closed(&overview, "blue"), "blue closed from neighbor");
    assert!(overview.active());
}

fn srgb_luminance([r, g, b]: [u8; 3]) -> f64 {
    let channel = |c: u8| {
        let s = f64::from(c) / 255.0;
        if s <= 0.04045 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * channel(r) + 0.7152 * channel(g) + 0.0722 * channel(b)
}

fn contrast_ratio(a: [u8; 3], b: [u8; 3]) -> f64 {
    let la = srgb_luminance(a);
    let lb = srgb_luminance(b);
    let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

#[test]
fn overview_glass_controls_render_contrast_highlight_and_hover_in_dark_and_light() {
    for dark in [true, false] {
        let overview = Overview::configured(|config| {
            config.desktop.workspaces = WorkspaceCount::Fixed(2);
            config.desktop.look.dark = dark;
            config.desktop.glass = true;
            config.desktop.look.wallpaper.primary = if dark {
                [0.12, 0.16, 0.24, 1.0]
            } else {
                [0.86, 0.88, 0.92, 1.0]
            };
        });
        overview.open();
        let shown = overview.shown(None);
        let selected_id = shown.selected.expect("selected overview window");
        let place = *shown
            .places
            .iter()
            .find(|place| place.id == selected_id)
            .expect("selected place");
        // Hover over the selected window so its close button appears, then measure.
        let win_mid = (place.x + place.width / 2, place.y + place.height / 2);
        point_to(&overview.session, win_mid);
        overview.session.settle();
        let shot = overview.session.screenshot();

        // Selection border halo + specular rim must contrast clearly against the backdrop.
        let backdrop = shot.pixel(12, 320);
        let rim_region = (place.y - 10..place.y).any(|y| {
            let px = shot.pixel(place.x + place.width / 2, y.max(0));
            px.iter()
                .zip(backdrop)
                .map(|(&a, b)| i32::from(a.abs_diff(b)))
                .sum::<i32>()
                > 60
        });
        assert!(
            rim_region,
            "dark={dark}: glass overview selection border must contrast clearly against backdrop {backdrop:?}"
        );

        // Title pill text vs pill fill must reach >= 4.5:1 contrast in both Dark and Light.
        let pill_top = place.y + place.height + 10;
        let pill_left = (place.x + place.width / 2 - 48).max(0);
        let pill_right = (place.x + place.width / 2 + 48).min(overview.session.size.0 - 1);
        let pill_bottom = (pill_top + 32).min(overview.session.size.1 - 1);
        let mut brightest = [0u8; 3];
        let mut darkest = [255u8; 3];
        for y in pill_top..pill_bottom {
            for x in pill_left..pill_right {
                let px = shot.pixel(x, y);
                if srgb_luminance(px) > srgb_luminance(brightest) {
                    brightest = px;
                }
                if srgb_luminance(px) < srgb_luminance(darkest) {
                    darkest = px;
                }
            }
        }
        let title_contrast = contrast_ratio(brightest, darkest);
        assert!(
            title_contrast >= 4.5,
            "dark={dark}: glass title pill contrast {title_contrast:.2} < 4.5 (bright={brightest:?}, dark={darkest:?})"
        );

        // Hover directly over the close button and verify destructive red lift + >= 4.5:1 white X.
        let close_pos = (place.x + place.width, place.y);
        point_to(&overview.session, close_pos);
        overview.session.settle();
        let hovered_shot = overview.session.screenshot();
        let mut max_red_delta = 0i32;
        let mut btn_bright = [0u8; 3];
        let mut btn_dark = [255u8; 3];
        for y in (close_pos.1 - 12).max(0)..(close_pos.1 + 12).min(overview.session.size.1) {
            for x in (close_pos.0 - 12).max(0)..(close_pos.0 + 12).min(overview.session.size.0) {
                let px = hovered_shot.pixel(x, y);
                max_red_delta = max_red_delta.max(i32::from(px[0]) - i32::from(px[2]));
                if srgb_luminance(px) > srgb_luminance(btn_bright) {
                    btn_bright = px;
                }
                if srgb_luminance(px) < srgb_luminance(btn_dark) {
                    btn_dark = px;
                }
            }
        }
        assert!(
            max_red_delta > 60,
            "dark={dark}: hovered glass close button must show destructive red tint (max r-b={max_red_delta})"
        );
        let close_contrast = contrast_ratio(btn_bright, btn_dark);
        assert!(
            close_contrast >= 4.5,
            "dark={dark}: hovered glass close button contrast {close_contrast:.2} < 4.5 (bright={btn_bright:?}, dark={btn_dark:?})"
        );
    }
}

fn open_behind_window_sidebar(session: &Session) -> (support::canvas::Painted, WindowInfo) {
    use meridian_canvas::{Contrast, Edit, Glass, Group, NodeData, NodeId, Rect, Rectangle};
    use std::num::NonZeroU32;

    let nid = |n: u32| NodeId(NonZeroU32::new(n).unwrap());
    let rect_node = |x: f32, width: f32, color: [f32; 4]| {
        NodeData::Rectangle(Rectangle {
            rect: Rect {
                x,
                y: 0.0,
                width,
                height: 360.0,
            },
            radii: [0.0; 4],
            color,
            bottom: None,
            border: None,
        })
    };
    let mut win = support::canvas::Painted::window(session.connect(), "sidebar-app", 12);
    win.edit(&[
        Edit::Size {
            width: 480,
            height: 360,
        },
        Edit::Node {
            id: nid(1),
            node: NodeData::Group(Group::default()),
        },
        Edit::Node {
            id: nid(2),
            node: rect_node(160.0, 320.0, [0.15, 0.16, 0.18, 1.0]),
        },
        Edit::Node {
            id: nid(3),
            node: NodeData::Glass(Glass {
                rect: Rect {
                    x: 0.0,
                    y: 0.0,
                    width: 160.0,
                    height: 360.0,
                },
                radii: [0.0; 4],
                opacity: 1.0,
                contrast: Contrast::Dark,
                frost: 4,
                fade: 0.0,
                at_edge: [true, true, false, true],
                behind_window: true,
            }),
        },
        Edit::Node {
            id: nid(4),
            node: rect_node(0.0, 160.0, [0.08, 0.10, 0.14, 0.35]),
        },
        Edit::Children {
            group: nid(1),
            children: vec![nid(2), nid(3), nid(4)],
        },
        Edit::Root(Some(nid(1))),
    ]);
    let info = session.wait_window("sidebar-app");
    (win, info)
}

#[test]
fn selecting_a_window_with_behind_window_sidebar_glass_in_overview_does_not_shift_sidebar_tone() {
    let session = Session::configured(|config| {
        config.desktop.animations.enabled = false;
        config.desktop.glass = true;
        config.desktop.look.dark = true;
        config.desktop.look.wallpaper.primary = [0.10, 0.25, 0.65, 1.0];
    });
    let (_sidebar_win, sidebar_info) = open_behind_window_sidebar(&session);
    let (_other_client, other_info) = session.open_window(
        Solid::new("other", 0x30_A040)
            .decorations(Decorations::Client)
            .size(360, 300),
    );
    session.settle();

    session.request(Request::Overview(Some(Switch::On)));
    wait_until(
        || {
            matches!(
                session.request(Request::Overview(None)),
                Response::Overview { active: true, .. }
            )
        },
        "overview open",
    );
    session.settle();
    let Response::Overview { places, .. } = session.request(Request::Overview(None)) else {
        panic!("expected overview state");
    };
    let sidebar_place = *places
        .iter()
        .find(|p| p.id == sidebar_info.id)
        .expect("sidebar window place");
    let other_place = *places
        .iter()
        .find(|p| p.id == other_info.id)
        .expect("other window place");

    point_to(&session, other_place.center());
    session.settle();
    let unselected_shot = session.screenshot();

    point_to(&session, sidebar_place.center());
    session.settle();
    let selected_shot = session.screenshot();

    for (label, dx, dy) in [
        ("edge", 8, sidebar_place.height / 2),
        ("mid", 40, sidebar_place.height / 2),
    ] {
        let (x, y) = (sidebar_place.x + dx, sidebar_place.y + dy);
        let before = unselected_shot.pixel(x, y);
        let after = selected_shot.pixel(x, y);
        assert!(
            before.iter().zip(after).all(|(&a, b)| a.abs_diff(b) <= 1),
            "{label} sidebar pixel shifted when selected in Overview: unselected={before:?}, selected={after:?}"
        );
    }
}

#[test]
fn overview_keeps_live_behind_window_glass_while_open_and_after_close() {
    let session = Session::configured(|config| {
        config.desktop.animations.enabled = false;
        config.desktop.glass = true;
        config.desktop.look.dark = true;
        config.desktop.look.wallpaper.primary = [0.90, 0.10, 0.10, 1.0];
    });
    let (_sidebar_win, sidebar_info) = open_behind_window_sidebar(&session);
    session.settle();

    let desktop_px = session
        .screenshot()
        .pixel(sidebar_info.x + 40, sidebar_info.y + 180);

    session.request(Request::Overview(Some(Switch::On)));
    wait_until(
        || {
            matches!(
                session.request(Request::Overview(None)),
                Response::Overview { active: true, .. }
            )
        },
        "overview open",
    );
    session.settle();
    let Response::Overview { places, .. } = session.request(Request::Overview(None)) else {
        panic!("expected overview state");
    };
    let place = *places
        .iter()
        .find(|p| p.id == sidebar_info.id)
        .expect("sidebar window place");
    let overview_px = session
        .screenshot()
        .pixel(place.x + 30, place.y + place.height / 2);
    // Contrast::Dark behind_window glass stays live over the red Overview desktop card
    // instead of snapping to flat translucent tint over unblurred bright red.
    assert!(
        overview_px[0] <= desktop_px[0].saturating_add(8),
        "overview sidebar should keep live Contrast::Dark behind_window glass: overview={overview_px:?} desktop={desktop_px:?}"
    );

    session.request(Request::Overview(Some(Switch::Off)));
    wait_until(
        || {
            matches!(
                session.request(Request::Overview(None)),
                Response::Overview { active: false, .. }
            )
        },
        "overview closed",
    );
    session.settle();
    let restored_px = session
        .screenshot()
        .pixel(sidebar_info.x + 40, sidebar_info.y + 180);
    assert!(
        restored_px
            .iter()
            .zip(desktop_px)
            .all(|(&a, b)| a.abs_diff(b) <= 2),
        "behind_window glass must stay intact after closing Overview: restored={restored_px:?} desktop={desktop_px:?}"
    );
}

#[test]
fn overview_title_pill_blurs_live_glass_during_enter_transition() {
    let dir = tempfile::tempdir().unwrap();
    let wall = dir.path().join("split.png");
    support::write_png(&wall, 960, 600, |x, _| {
        if x < 480 {
            [0xFF, 0x10, 0x10, 0xFF]
        } else {
            [0x10, 0x10, 0xFF, 0xFF]
        }
    });
    let session = Session::configured(|config| {
        config.output_size = Some(meridian::geometry::Size::from((960, 600)));
        config.desktop.glass = true;
        config.desktop.look.dark = true;
        config.desktop.look.wallpaper.picture = format!("file://{}", wall.display());
        config.desktop.look.wallpaper.dark_picture = format!("file://{}", wall.display());
    });
    let (_client, window) =
        session.open_window(Solid::new("A                  B", 0x20_8020).size(360, 220));
    session.settle();

    // Hold Overview halfway open via 3-finger swipe so progress ~= 0.5 and !open_still.
    session.request(Request::Pointer(PointerAction::SwipeBegin { fingers: 3 }));
    session.request(Request::Pointer(PointerAction::SwipeBy {
        dx: 0.0,
        dy: -150.0,
    }));
    wait_until(
        || {
            matches!(
                session.request(Request::Overview(None)),
                Response::Overview { active: true, .. }
            )
        },
        "overview entered mid-swipe",
    );
    let Response::Overview { places, .. } = session.request(Request::Overview(None)) else {
        panic!("expected overview state");
    };
    let place = *places
        .iter()
        .find(|p| p.id == window.id)
        .expect("window place");
    let shot = session.screenshot();
    // Title pill sits centered under the card, straddling the x = 480 red/blue seam
    // with empty space between 'A' and 'B' so (476, pill_y) samples bare pill fill + glass.
    let pill_y = place.y + place.height + 24;
    let pill_px = shot.pixel(476, pill_y);
    let unblurred_px = shot.pixel(476, 560);
    session.request(Request::Pointer(PointerAction::SwipeEnd {
        cancelled: false,
    }));
    assert!(
        pill_px[1] < 80,
        "sampled a white glyph instead of bare title pill at (476, {pill_y}): {pill_px:?}"
    );
    assert!(
        pill_px[2] >= unblurred_px[2].saturating_add(10),
        "mid-enter Overview title pill must render live blurred glass across seam (not flat transition fill): pill={pill_px:?}, unblurred={unblurred_px:?}"
    );

    // Settle Overview open, then swipe halfway shut (active == true, !open_still)
    // and verify the fading title pill keeps live blurred glass on exit too.
    session.request(Request::Overview(Some(Switch::On)));
    wait_until(
        || {
            matches!(
                session.request(Request::Overview(None)),
                Response::Overview { active: true, .. }
            )
        },
        "overview settled open",
    );
    session.settle();
    session.request(Request::Pointer(PointerAction::SwipeBegin { fingers: 3 }));
    session.request(Request::Pointer(PointerAction::SwipeBy {
        dx: 0.0,
        dy: 150.0,
    }));
    let exit_shot = session.screenshot();
    let exit_pill_px = exit_shot.pixel(476, pill_y);
    session.request(Request::Pointer(PointerAction::SwipeEnd {
        cancelled: false,
    }));
    assert!(
        exit_pill_px[1] < 80 && exit_pill_px[2] >= unblurred_px[2].saturating_add(10),
        "mid-exit Overview title pill must keep live blurred glass across seam: exit_pill={exit_pill_px:?}, unblurred={unblurred_px:?}"
    );
}

#[test]
fn touch_tap_on_card_top_right_focuses_instead_of_closing_and_downward_drag_closes() {
    let overview = Overview::start(false);
    overview
        .session
        .request(Request::Fake(Fake::Touchscreen(true)));
    let red = overview.window("red").id;
    let green = overview.window("green").id;
    let touch = |action| overview.session.request(Request::Touch(action));

    // Tap the top-right corner of the card where the pointer-only close button overlaps it.
    overview.open();
    let place = *overview
        .shown(None)
        .places
        .iter()
        .find(|place| place.id == red)
        .unwrap();
    let corner_inside = (f64::from(place.x + place.width - 4), f64::from(place.y + 4));
    touch(TouchAction::Down {
        finger: 0,
        x: corner_inside.0,
        y: corner_inside.1,
    });
    touch(TouchAction::Up { finger: 0 });
    overview.session.settle();
    assert!(!closed(&overview, "red"), "touch tap must not close window");
    assert!(!overview.active(), "touch tap on card should focus it");
    assert!(overview.session.window(red).focused);

    // Hovering with the pointer before tapping still clears hover on touch-down
    // and never closes the window.
    overview.open();
    let place = *overview
        .shown(None)
        .places
        .iter()
        .find(|place| place.id == red)
        .unwrap();
    point_to(&overview.session, (place.x + place.width, place.y));
    overview.session.settle();
    touch(TouchAction::Down {
        finger: 0,
        x: f64::from(place.x + place.width),
        y: f64::from(place.y),
    });
    touch(TouchAction::Up { finger: 0 });
    overview.session.settle();
    assert!(
        !closed(&overview, "red"),
        "touch tap on top-right corner must not close window"
    );

    // Downward touch drag still closes the dragged window.
    overview.open();
    let place = *overview
        .shown(None)
        .places
        .iter()
        .find(|place| place.id == red)
        .unwrap();
    let height = f64::from(overview.session.size.1);
    let mid_x = f64::from(place.x + place.width / 2);
    let mid_y = f64::from(place.y + place.height / 2);
    touch(TouchAction::Down {
        finger: 0,
        x: mid_x,
        y: mid_y,
    });
    touch(TouchAction::Move {
        finger: 0,
        x: mid_x,
        y: mid_y + 24.0,
    });
    touch(TouchAction::Move {
        finger: 0,
        x: mid_x,
        y: height - 16.0,
    });
    std::thread::sleep(std::time::Duration::from_millis(120));
    overview.session.settle();
    touch(TouchAction::Up { finger: 0 });
    wait_until(|| closed(&overview, "red"), "red closed by touch drag");
    assert!(overview.active());

    // Pointer hover + click on the top-right close button still closes the window.
    let green_place = *overview
        .shown(None)
        .places
        .iter()
        .find(|place| place.id == green)
        .unwrap();
    let close_pos = (green_place.x + green_place.width, green_place.y);
    point_to(&overview.session, green_place.center());
    overview.session.settle();
    overview.session.click(close_pos.0, close_pos.1);
    wait_until(
        || closed(&overview, "green"),
        "green closed by pointer click",
    );
}

fn assert_no_non_modifier_keys_leaked(client: &Running, mark: usize) {
    const MODIFIER_CODES: [u32; 8] = [29, 42, 54, 56, 97, 100, 125, 126];
    let leaked_keys: Vec<u32> = client.heard().heard()[mark..]
        .iter()
        .filter_map(|heard| match *heard {
            Heard::Key { code, .. } if !MODIFIER_CODES.contains(&code) => Some(code),
            _ => None,
        })
        .collect();
    assert!(
        leaked_keys.is_empty(),
        "blocked chords leaked keycodes to focused client: {leaked_keys:?}"
    );
}

fn assert_overview_selection_steps(overview: &Overview, initial_selected: Option<WindowId>) {
    let session = &overview.session;
    let first_id = overview.shown(None).places.first().expect("first card").id;
    let (forward, backward): (&[&str], &[&str]) = if initial_selected == Some(first_id) {
        (&["Right"], &["Shift_L", "Tab"])
    } else {
        (&["Shift_L", "Tab"], &["Right"])
    };
    session.chord(forward);
    session.settle();
    assert_ne!(
        overview.shown(None).selected,
        initial_selected,
        "{forward:?} must step selection"
    );
    session.chord(backward);
    session.settle();
    assert_eq!(
        overview.shown(None).selected,
        initial_selected,
        "{backward:?} must step selection back"
    );
}

const BLOCKED_OVERVIEW_CHORDS: &[&[&str]] = &[
    &["Super_L", "Left"],
    &["Super_L", "Right"],
    &["Super_L", "Up"],
    &["Super_L", "Down"],
    &["Alt_L", "F4"],
    &["Super_L", "h"],
    &["Shift_L", "Super_L", "Page_Down"],
    &["Alt_L", "Tab"],
    &["Super_L", "Escape"],
    &["Super_L", "Return"],
    &["Control_L", "Left"],
];

#[test]
fn window_manipulation_shortcuts_and_modified_chords_are_ignored_in_overview() {
    let overview = Overview::start(false);
    let session = &overview.session;
    let input_client = session.open(Solid::new("input", 0xA0_50C0).size(360, 240).with_input());
    let input_window = session.wait_window("input");
    input_client
        .heard()
        .wait_for("input focus", |heard| *heard == Heard::Focus(true));
    session.settle();
    let before = session.window(input_window.id);

    overview.open();
    let mark = input_client.heard().mark();
    let initial_selected = overview.shown(None).selected;

    for chord in BLOCKED_OVERVIEW_CHORDS {
        session.chord(chord);
    }
    session.settle();

    let shown = overview.shown(None);
    assert!(shown.active, "blocked chords must keep Overview open");
    assert_eq!(
        shown.selected, initial_selected,
        "modified chords must not move Overview selection"
    );
    assert_eq!(workspaces(session), (2, 1));
    let after = session.window(input_window.id);
    assert_eq!(
        (after.x, after.y, after.width, after.height, after.workspace),
        (
            before.x,
            before.y,
            before.width,
            before.height,
            before.workspace
        ),
        "window geometry and workspace must not change behind Overview"
    );
    assert!(!after.minimized, "window must not minimize behind Overview");
    assert_no_non_modifier_keys_leaked(&input_client, mark);

    assert_overview_selection_steps(&overview, initial_selected);
    session.chord(&["Super_L", "Page_Down"]);
    session.settle();
    assert_eq!(workspaces(session), (2, 2));
    assert!(overview.active(), "Super+Page_Down must keep Overview open");
    session.chord(&["Super_L", "s"]);
    wait_until(|| !overview.active(), "Super+S closing Overview");
}
