use crate::support;
use meridian::{
    control::{Image, PointerAction, Request, Shot, Switch, WindowInfo},
    settings::{BorderGradient, ButtonLayout, TileGaps, WindowBorder},
};

use support::{
    BACKGROUND, Decorations, RED, Session, Solid, assert_color, close_to,
    displays::{self, Ask, Outcome},
    solid::Running,
};

const TITLEBAR: i32 = 40;
const CLOSE: i32 = 18 + 7;
const STEP: i32 = 14 + 9;
const BTN_LEFT: u32 = 0x110;

fn light(color: [u8; 3]) -> bool {
    color.iter().all(|&channel| channel >= 230)
}

fn background_or_shaded(color: [u8; 3]) -> bool {
    let [r, g, b] = color;
    r.abs_diff(g) <= 6 && g.abs_diff(b) <= 6 && r <= BACKGROUND[0] + 6
}

fn darker(color: [u8; 3], than: [u8; 3]) -> bool {
    color
        .iter()
        .zip(than)
        .all(|(&color, than)| u16::from(than) >= u16::from(color) + 12)
}

fn open(session: &Session, decorations: Decorations) -> (Running, WindowInfo) {
    session.open_window(
        Solid::new("solid", 0xFF0000)
            .decorations(decorations)
            .size(300, 200),
    )
}

fn at(image: &Image, window: &WindowInfo, dx: i32, dy: i32) -> [u8; 3] {
    let x = window.x + if dx >= 0 { dx } else { window.width + dx };
    let y = window.y + if dy >= 0 { dy } else { window.height + dy };
    image.pixel(x, y)
}

#[test]
fn a_server_side_frame_puts_a_titlebar_over_the_content() {
    let session = Session::start();
    let (_client, window) = open(&session, Decorations::Server);
    assert_eq!(window.height, 200 + TITLEBAR);
    let image = session.screenshot();
    assert!(light(at(&image, &window, window.width / 2, 4)));
    assert!(close_to(
        at(&image, &window, window.width / 2, TITLEBAR + 2),
        RED
    ));
}

#[test]
fn the_close_button_turns_red_under_the_pointer_and_pressed() {
    let session = Session::configured(|config| {
        config.desktop.look.colored_window_buttons = false;
    });
    let (_client, window) = open(&session, Decorations::Server);
    // On the circle of Close, beside its symbol.
    let (dx, dy) = (-CLOSE - 5, TITLEBAR / 2);
    let circle = || at(&session.screenshot(), &window, dx, dy);
    let red = |[r, g, b]: [u8; 3]| r > g.saturating_add(80) && r > b.saturating_add(80);
    let point = |action| {
        session.request(Request::Pointer(action));
        session.settle();
    };
    let rest = circle();
    point(PointerAction::MoveTo {
        x: f64::from(window.x + window.width - CLOSE),
        y: f64::from(window.y + TITLEBAR / 2),
    });
    let under = circle();
    point(PointerAction::Press(BTN_LEFT));
    let pressed = circle();
    point(PointerAction::MoveTo {
        x: f64::from(window.x + window.width / 2),
        y: f64::from(window.y + 120),
    });
    point(PointerAction::Release(BTN_LEFT));
    assert!(!red(rest), "{rest:02x?} at rest");
    assert!(red(under), "{under:02x?} under the pointer");
    assert!(
        red(pressed) && pressed[0] < under[0],
        "{pressed:02x?} pressed vs {under:02x?} hover"
    );
    assert_eq!(circle(), rest, "let go off the button");
    assert_eq!(session.windows().len(), 1, "and not closed");
}

#[test]
fn neutral_maximize_and_minimize_tint_circle_fill_on_hover_and_press() {
    let session = Session::configured(|config| {
        config.desktop.look.colored_window_buttons = false;
    });
    let (_client, window) = open(&session, Decorations::Server);
    let point = |action| {
        session.request(Request::Pointer(action));
        session.settle();
    };
    for center in [-CLOSE - STEP, -CLOSE - 2 * STEP] {
        let circle = || at(&session.screenshot(), &window, center - 5, TITLEBAR / 2);
        let rest = circle();
        point(PointerAction::MoveTo {
            x: f64::from(window.x + window.width + center),
            y: f64::from(window.y + TITLEBAR / 2),
        });
        let hover = circle();
        point(PointerAction::Press(BTN_LEFT));
        let pressed = circle();
        point(PointerAction::MoveTo {
            x: f64::from(window.x + window.width / 2),
            y: f64::from(window.y + 120),
        });
        point(PointerAction::Release(BTN_LEFT));
        assert!(
            hover[0] < rest[0] && pressed[0] < hover[0],
            "neutral circle at {center} must tint on hover and deepen on press: rest={rest:02x?} hover={hover:02x?} pressed={pressed:02x?}"
        );
    }
}

#[test]
fn colored_titlebar_buttons_deepen_on_press_and_mute_when_unfocused() {
    let session = Session::configured(|config| {
        config.desktop.look.colored_window_buttons = true;
    });
    let (_first_client, first) = open(&session, Decorations::Server);
    let (dx, dy) = (-CLOSE - 5, TITLEBAR / 2);
    let circle = |window: &WindowInfo| at(&session.screenshot(), window, dx, dy);
    let red = |[r, g, b]: [u8; 3]| r > g.saturating_add(80) && r > b.saturating_add(80);
    let point = |action| {
        session.request(Request::Pointer(action));
        session.settle();
    };

    let active_rest = circle(&first);
    assert!(red(active_rest), "{active_rest:02x?} active at rest");

    point(PointerAction::MoveTo {
        x: f64::from(first.x + first.width - CLOSE),
        y: f64::from(first.y + TITLEBAR / 2),
    });
    point(PointerAction::Press(BTN_LEFT));
    let pressed = circle(&first);
    assert!(
        red(pressed) && pressed[0] + 15 <= active_rest[0],
        "{pressed:02x?} pressed vs {active_rest:02x?} rest"
    );
    point(PointerAction::MoveTo {
        x: f64::from(first.x + first.width / 2),
        y: f64::from(first.y + 120),
    });
    point(PointerAction::Release(BTN_LEFT));

    let (_second_client, second) = session.open_window(
        Solid::new("second", 0x0000FF)
            .decorations(Decorations::Server)
            .size(200, 120),
    );
    assert_ne!(second.id, first.id);
    session.move_window(second.id, 20, 20);
    session.settle();
    let unfocused = circle(&first);
    assert!(!red(unfocused), "{unfocused:02x?} muted while unfocused");

    point(PointerAction::MoveTo {
        x: f64::from(first.x + first.width - CLOSE),
        y: f64::from(first.y + TITLEBAR / 2),
    });
    let unfocused_hover = circle(&first);
    assert!(
        red(unfocused_hover),
        "{unfocused_hover:02x?} colored under pointer while unfocused"
    );
}

#[test]
fn a_server_side_frame_is_round_at_all_four_corners() {
    let session = Session::start();
    let (_client, window) = open(&session, Decorations::Server);
    let image = session.screenshot();
    for (dx, dy) in [(1, 1), (-2, 1)] {
        let corner = at(&image, &window, dx, dy);
        assert!(!light(corner), "{corner:02x?} at ({dx}, {dy})");
    }
    for (dx, dy) in [(1, -2), (-2, -2)] {
        let corner = at(&image, &window, dx, dy);
        assert!(!close_to(corner, RED), "{corner:02x?} at ({dx}, {dy})");
    }
    assert!(close_to(at(&image, &window, 15, -15), RED));
}

fn rimmed(color: [u8; 3], alpha: f32) -> [u8; 3] {
    color.map(|c| (f32::from(c) * (1.0 - alpha) + 255.0 * alpha).round() as u8)
}

#[test]
fn a_window_s_corners_follow_the_corner_size() {
    let corner = |corner_scale: f32, simple_corners: bool| {
        let session = Session::configured(|config| {
            config.desktop.look.corner_scale = corner_scale;
            config.desktop.look.simple_corners = simple_corners;
        });
        let (_client, window) = open(&session, Decorations::Server);
        let image = session.screenshot();
        move |dx, dy| at(&image, &window, dx, dy)
    };
    let bottom_red = rimmed(RED, meridian_style::WindowRim::ACTIVE.bottom);
    let square = corner(0.0, false);
    assert!(
        close_to(square(0, -1), bottom_red),
        "{:02x?}",
        square(0, -1)
    );
    assert!(close_to(square(1, -2), RED), "{:02x?}", square(1, -2));
    let round = corner(1.0, false);
    assert!(!close_to(round(1, -2), RED), "{:02x?}", round(1, -2));
    // Twice as round, the corner cuts in past where the default one ends.
    let rounder = corner(2.0, false);
    assert!(close_to(round(6, -6), RED), "{:02x?}", round(6, -6));
    assert!(!close_to(rounder(6, -6), RED), "{:02x?}", rounder(6, -6));
    // A circular arc meets the bottom edge sooner than the curve standing
    // for it, which bends on further along.
    let simple = corner(2.0, true);
    let row: Vec<_> = (16..48)
        .map(|dx| (simple(dx, -1), rounder(dx, -1)))
        .collect();
    assert!(
        row.iter()
            .any(|&(arc, curve)| close_to(arc, bottom_red) && !close_to(curve, bottom_red)),
        "{row:02x?}"
    );
    assert!(
        !row.iter()
            .any(|&(arc, curve)| close_to(curve, bottom_red) && !close_to(arc, bottom_red)),
        "{row:02x?}"
    );
}

#[test]
fn a_server_side_frame_casts_a_shadow() {
    let session = Session::start();
    let (_client, window) = open(&session, Decorations::Server);
    let below = session
        .screenshot()
        .pixel(window.x + window.width / 2, window.y + window.height + 3);
    assert!(darker(below, BACKGROUND), "{below:02x?}");
}

#[test]
fn a_window_drawing_no_frame_casts_a_shadow_too() {
    let session = Session::start();
    for decorations in [Decorations::Client, Decorations::Rounded] {
        let (_client, window) = open(&session, decorations);
        let below = session
            .screenshot()
            .pixel(window.x + window.width / 2, window.y + window.height + 3);
        assert!(darker(below, BACKGROUND), "{decorations:?}: {below:02x?}");
    }
}

#[test]
fn a_tiled_window_keeping_room_for_a_shadow_it_no_longer_draws_is_shaded() {
    let session = Session::start();
    let (_client, window) = session.open_window(
        Solid::new("solid", 0xFF0000)
            .decorations(Decorations::Client)
            .margin(20)
            .size(300, 200),
    );
    session.focus(window.id);
    session.chord(&["Super_L", "Left"]);
    session.settle();
    let tiled = session.window(window.id);
    let below = session
        .screenshot()
        .pixel(tiled.x + tiled.width / 2, tiled.y + tiled.height + 3);
    assert!(darker(below, BACKGROUND), "{below:02x?}");
}

#[test]
fn a_maximized_frame_is_square() {
    // Maximized for real: while windows tile at the edges, maximizing
    // tiles them over the screen with room around them.
    let session = Session::configured(|config| config.desktop.behaviour.edge_tiling = false);
    let (_client, window) = open(&session, Decorations::Server);
    session.maximize(window.id, Switch::On);
    session.settle();
    let (width, height) = session.size;
    let image = session.screenshot();
    assert!(light(image.pixel(0, 0)));
    assert!(light(image.pixel(width - 1, 0)));
    assert_color(&image, (0, height - 1), RED);
    assert_color(&image, (width - 1, height - 1), RED);
}

#[test]
fn a_tiled_frame_is_round_with_room_around_it() {
    let session = Session::start();
    let (_client, window) = open(&session, Decorations::Server);
    session.drag((window.x + window.width / 2, window.y + 20), (0, 300));
    session.settle();
    let (_, height) = session.size;
    let image = session.screenshot();
    // The room kept around tiles, shaded by the frame, and the frame's round
    // corner.
    assert!(!close_to(image.pixel(4, height / 2), RED));
    assert!(!close_to(image.pixel(9, 9), RED));
    assert_color(&image, (40, height / 2), RED);
}

#[test]
fn a_tiled_frame_without_room_around_it_is_square() {
    let session = Session::configured(|config| {
        config.desktop.behaviour.tile_gaps = TileGaps::default();
    });
    let (_client, window) = open(&session, Decorations::Server);
    session.drag((window.x + window.width / 2, window.y + 20), (0, 300));
    session.settle();
    let (width, height) = session.size;
    let image = session.screenshot();
    assert!(light(image.pixel(0, 0)));
    assert!(light(image.pixel(width / 2 - 1, 0)));
    assert_color(&image, (0, height - 1), RED);
    assert_color(&image, (width / 2 - 1, height - 1), RED);
}

#[test]
fn a_client_side_window_is_as_round_as_the_others() {
    // Maximized for real: while windows tile at the edges, maximizing
    // tiles them over the screen with room around them.
    let session = Session::configured(|config| config.desktop.behaviour.edge_tiling = false);
    let (_client, window) = open(&session, Decorations::Client);
    assert_eq!((window.width, window.height), (300, 200));
    let image = session.screenshot();
    for (dx, dy) in [(0, 0), (-1, 0), (0, -1), (-1, -1)] {
        let corner = at(&image, &window, dx, dy);
        assert!(
            background_or_shaded(corner),
            "{corner:02x?} at ({dx}, {dy})"
        );
    }
    let rim = meridian_style::WindowRim::ACTIVE;
    let mid = f32::midpoint(rim.top, rim.bottom);
    for (dx, dy, alpha) in [
        (150, 0, rim.top),
        (0, 100, mid),
        (-1, 100, mid),
        (150, -1, rim.bottom),
    ] {
        assert!(
            close_to(at(&image, &window, dx, dy), rimmed(RED, alpha)),
            "({dx}, {dy}): {:02x?}",
            at(&image, &window, dx, dy)
        );
    }
    for (dx, dy) in [(150, 1), (1, 100), (-2, 100), (150, -2)] {
        assert!(close_to(at(&image, &window, dx, dy), RED), "({dx}, {dy})");
    }

    session.maximize(window.id, Switch::On);
    session.settle();
    let (width, height) = session.size;
    let image = session.screenshot();
    assert_color(&image, (0, 0), RED);
    assert_color(&image, (width - 1, height - 1), RED);
}

#[test]
fn a_client_asking_for_its_own_frame_gets_no_titlebar() {
    let session = Session::start();
    let (_client, window) = open(&session, Decorations::ClientAsked);
    assert_eq!((window.width, window.height), (300, 200));
    assert!(close_to(at(&session.screenshot(), &window, 150, 4), RED));
}

#[test]
fn a_rounded_client_side_window_keeps_its_clear_corners() {
    let session = Session::start();
    let (_client, window) = open(&session, Decorations::Rounded);
    let image = session.screenshot();
    for (dx, dy) in [(0, 0), (-1, 0), (0, -1), (-1, -1)] {
        assert!(
            background_or_shaded(at(&image, &window, dx, dy)),
            "({dx}, {dy})"
        );
    }
    assert!(close_to(at(&image, &window, window.width / 2, 1), RED));
}

#[test]
fn the_titlebar_shows_its_buttons_and_title() {
    type ColorCheck = fn([u8; 3]) -> bool;
    let session = Session::configured(|config| {
        config.desktop.look.buttons = ButtonLayout::parse("minimize:maximize,close");
        config.desktop.look.colored_window_buttons = true;
    });
    let (_client, window) = open(&session, Decorations::Server);
    let image = session.screenshot();
    let middle = TITLEBAR / 2;
    let bar = at(&image, &window, window.width / 2, 4);
    let (close, maximize, minimize) = (-CLOSE, -CLOSE - STEP, CLOSE);
    let checks: [(i32, &str, ColorCheck); 3] = [
        (close, "red close", |[r, g, b]| {
            r > g.saturating_add(80) && r > b.saturating_add(80)
        }),
        (maximize, "green maximize", |[r, g, b]| {
            g > r.saturating_add(80) && g > b.saturating_add(80)
        }),
        (minimize, "amber minimize", |[r, g, b]| {
            r > b.saturating_add(120) && g > b.saturating_add(80)
        }),
    ];
    for (center, kind, colored) in checks {
        let circle = at(&image, &window, center + 5, middle);
        assert!(colored(circle), "{kind}: {circle:02x?} on {bar:02x?}");
        assert!(close_to(at(&image, &window, center, middle - 10), bar));
        let symbol = (-4..4)
            .flat_map(|dy| (-4..4).map(move |dx| (dx, dy)))
            .filter(|&(dx, dy)| darker(at(&image, &window, center + dx, middle + dy), circle))
            .count();
        assert!(symbol > 2, "no symbol at {center}");
    }
    let circle = at(&image, &window, close + 5, middle);
    let title = |from: i32, to: i32| {
        (from..to).any(|x| (-6..6).any(|dy| darker(at(&image, &window, x, middle + dy), circle)))
    };
    // After minimize and the room beside it, not across the middle.
    assert!(title(CLOSE + 15, CLOSE + 60), "no title after the buttons");
    assert!(!title(window.width / 2, window.width / 2 + 60));
}

fn icon_shape(session: &Session, theme: &str) -> Vec<bool> {
    session.change_settings(|desktop| theme.clone_into(&mut desktop.look.icon_theme));
    session.settle();
    let window = session.windows()[0].clone();
    let image = session.screenshot();
    let (x, y) = (window.width - CLOSE, TITLEBAR / 2);
    let circle = at(&image, &window, x - 5, y);
    (-4..4)
        .flat_map(|dy| (-4..4).map(move |dx| (dx, dy)))
        .map(|(dx, dy)| darker(at(&image, &window, x + dx, y + dy), circle))
        .collect()
}

#[test]
fn titlebar_buttons_are_drawn_for_meridian_whatever_the_icon_theme() {
    let session = Session::start();
    let (_client, _window) = open(&session, Decorations::Server);
    let adwaita = icon_shape(&session, "Adwaita");
    assert!(adwaita.iter().filter(|&&dark| dark).count() > 2, "no icon");
    for theme in ["breeze", "no-such-theme"] {
        assert_eq!(icon_shape(&session, theme), adwaita, "{theme}");
    }
}

#[test]
fn the_outline_of_a_frame_is_one_logical_pixel_when_it_is_scaled() {
    let session = Session::start();
    let name = session.outputs()[0].name.clone();
    let scaled = Ask {
        scale: Some(2.0),
        ..Ask::default()
    };
    assert_eq!(
        displays::configure(session.connect(), &name, &scaled, false),
        Outcome::Succeeded
    );
    let (_client, window) = open(&session, Decorations::Server);
    session.settle();
    let image = session.shot(Shot::Output(name));
    let x = 2 * (window.x + window.width / 2);
    let below = 2 * (window.y + window.height);
    let (first, second, next) = (
        image.pixel(x, below)[0],
        image.pixel(x, below + 1)[0],
        image.pixel(x, below + 2)[0],
    );
    assert!(
        first.abs_diff(second) <= 4 && second + 6 <= next,
        "one logical pixel (2 physical px at 2x) outside the frame is its outline, {first}, {second} then {next}"
    );
}

const GREEN: [u8; 3] = [0x00, 0xFF, 0x00];

fn plain(color: [f32; 4]) -> BorderGradient {
    BorderGradient {
        start: color,
        end: color,
        angle: 0.0,
    }
}

fn bordered(width: i32, colored: bool) -> Session {
    Session::configured(|config| {
        config.desktop.look.border = Some(WindowBorder {
            width,
            colors: colored.then(|| [plain([0.0, 1.0, 0.0, 1.0]), plain([0.0, 0.0, 1.0, 1.0])]),
        });
    })
}

#[test]
fn a_border_of_the_width_set_lies_around_the_focused_window() {
    let session = bordered(2, true);
    let (_client, window) = open(&session, Decorations::Server);
    session.settle();
    let window = session.window(window.id);
    let image = session.screenshot();
    let (middle, bottom) = (window.x + window.width / 2, window.y + window.height);
    assert_color(&image, (middle, bottom), GREEN);
    assert_color(&image, (middle, bottom + 1), GREEN);
    assert!(!close_to(image.pixel(middle, bottom + 2), GREEN));
    assert_color(&image, (window.x - 1, window.y + window.height / 2), GREEN);
    assert_color(&image, (middle, bottom - 1), RED);
}

#[test]
fn the_other_windows_take_their_own_border() {
    let session = bordered(1, true);
    let (_first_client, first) = open(&session, Decorations::Server);
    session.move_window(first.id, 40, 40);
    let (_second_client, second) = open(&session, Decorations::Server);
    session.move_window(second.id, 500, 300);
    session.settle();
    let first = session.window(first.id);
    let image = session.screenshot();
    let below = (first.x + first.width / 2, first.y + first.height);
    assert!(!first.focused);
    assert_color(&image, below, [0x00, 0x00, 0xFF]);
}

fn below_a_window(border: Option<WindowBorder>) -> [u8; 3] {
    let session = Session::configured(|config| {
        config.desktop.look.border = border;
    });
    let (_client, window) = open(&session, Decorations::Server);
    session.settle();
    let window = session.window(window.id);
    session
        .screenshot()
        .pixel(window.x + window.width / 2, window.y + window.height)
}

#[test]
fn the_neutral_border_is_a_faint_grey_in_the_light_style() {
    let shaded = below_a_window(None);
    let default_rim = below_a_window(Some(WindowBorder {
        width: 1,
        colors: None,
    }));
    assert!(
        darker(default_rim, shaded),
        "default rim {default_rim:?} must darken over bare shadow {shaded:?}"
    );
    let line = below_a_window(Some(WindowBorder {
        width: 2,
        colors: None,
    }));
    let [r, g, b] = line;
    assert!(r.abs_diff(g) <= 2 && g.abs_diff(b) <= 2, "grey: {line:?}");
    // A little darker than the shadow there alone.
    assert!(darker(line, shaded), "{line:?} over {shaded:?}");
    assert!(r + 0x30 > shaded[0], "faint: {line:?} over {shaded:?}");
}

#[test]
fn a_tile_is_made_smaller_for_its_border_to_fit_its_place() {
    let session = bordered(2, true);
    let (_client, window) = open(&session, Decorations::Server);
    session.drag((window.x + window.width / 2, window.y + 20), (0, 300));
    session.settle();
    let (width, height) = session.size;
    let window = session.window(window.id);
    assert_eq!(
        (window.x, window.y, window.width, window.height),
        (10, 10, (width - 16) / 2 - 4 - 4, height - 20)
    );
    assert_color(&session.screenshot(), (8, height / 2), GREEN);
}

#[test]
fn a_square_tile_has_no_border_and_fills_its_place() {
    let session = Session::configured(|config| {
        config.desktop.behaviour.tile_gaps = TileGaps::default();
        config.desktop.look.border = Some(WindowBorder {
            width: 2,
            colors: Some([plain([0.0, 1.0, 0.0, 1.0]); 2]),
        });
    });
    let (_client, window) = open(&session, Decorations::Server);
    session.drag((window.x + window.width / 2, window.y + 20), (0, 300));
    session.settle();
    let (width, height) = session.size;
    let window = session.window(window.id);
    assert_eq!(
        (window.x, window.y, window.width, window.height),
        (0, 0, width / 2, height)
    );
    assert_color(&session.screenshot(), (width / 2 - 1, height - 1), RED);
}

#[test]
fn nothing_shows_between_a_round_corner_and_its_border() {
    let session = bordered(1, true);
    let (_client, window) = open(&session, Decorations::Server);
    session.settle();
    let window = session.window(window.id);
    let image = session.screenshot();
    let corner = (window.x + window.width - 1, window.y + window.height - 1);
    let across: Vec<[u8; 3]> = (0..24)
        .map(|back| image.pixel(corner.0 - back, corner.1 - back))
        .rev()
        .take_while(|&[red, green, _]| red >= green)
        .collect();
    assert!(across.first() == Some(&[0xFF, 0, 0]), "{across:?}");
    assert!(across.iter().all(|&[_, _, blue]| blue <= 2), "{across:?}");
}

#[test]
fn covered_windows_do_not_stack_borders_or_shadows() {
    let session = Session::configured(|config| {
        config.desktop.behaviour.cascade_windows = false;
        config.desktop.look.border = Some(WindowBorder {
            width: 1,
            colors: None,
        });
    });
    let (_first_client, first) = open(&session, Decorations::Server);
    session.move_window(first.id, 180, 120);
    session.settle();
    let first = session.window(first.id);
    let single = session.screenshot();
    let border_spot = (first.x + first.width / 2, first.y + first.height);
    let shadow_spot = (first.x + first.width / 2, first.y + first.height + 10);
    let single_border = single.pixel(border_spot.0, border_spot.1);
    let single_shadow = single.pixel(shadow_spot.0, shadow_spot.1);

    let mut stacked = Vec::new();
    for i in 0..4 {
        let name = format!("stacked-{i}");
        let (client, win) = session.open_window(
            Solid::new(&name, 0xFF0000)
                .decorations(Decorations::Server)
                .size(300, 200),
        );
        session.move_window(win.id, 180, 120);
        stacked.push(client);
    }
    session.settle();
    let five = session.screenshot();
    let stacked_border = five.pixel(border_spot.0, border_spot.1);
    let stacked_shadow = five.pixel(shadow_spot.0, shadow_spot.1);
    assert!(
        stacked_border
            .iter()
            .zip(single_border)
            .all(|(&a, b)| a.abs_diff(b) <= 1),
        "identical stacked windows must not darken neutral border: single={single_border:?} five={stacked_border:?}"
    );
    assert!(
        stacked_shadow
            .iter()
            .zip(single_shadow)
            .all(|(&a, b)| a.abs_diff(b) <= 1),
        "identical stacked windows must not darken drop shadow: single={single_shadow:?} five={stacked_shadow:?}"
    );
    drop(stacked);
}

#[test]
fn default_inner_rim_lifts_dark_windows_vanishes_on_white_and_dims_unfocused() {
    const DARK: [u8; 3] = [0x17, 0x18, 0x1a];
    const WHITE: [u8; 3] = [0xff, 0xff, 0xff];

    let session = Session::configured(|config| {
        config.desktop.behaviour.cascade_windows = false;
    });
    let (_dark_client, dark) = session.open_window(
        Solid::new("dark", 0x17_181a)
            .decorations(Decorations::Client)
            .size(300, 200),
    );
    session.move_window(dark.id, 60, 80);
    session.settle();
    let dark = session.window(dark.id);
    let shot = session.screenshot();
    let active = meridian_style::WindowRim::ACTIVE;
    let active_mid = f32::midpoint(active.top, active.bottom);

    let top = at(&shot, &dark, dark.width / 2, 0);
    let side = at(&shot, &dark, 0, dark.height / 2);
    let bottom = at(&shot, &dark, dark.width / 2, -1);
    assert!(close_to(top, rimmed(DARK, active.top)), "top: {top:02x?}");
    assert!(
        close_to(side, rimmed(DARK, active_mid)),
        "side: {side:02x?}"
    );
    assert!(
        close_to(bottom, rimmed(DARK, active.bottom)),
        "bottom: {bottom:02x?}"
    );
    assert!(top[0] > bottom[0], "top {top:02x?} vs bottom {bottom:02x?}");
    assert!(close_to(at(&shot, &dark, 2, dark.height / 2), DARK));

    let (_white_client, white) = session.open_window(
        Solid::new("white", 0xff_ffff)
            .decorations(Decorations::Client)
            .size(220, 160),
    );
    session.move_window(white.id, 460, 80);
    session.settle();
    let white = session.window(white.id);
    let shot = session.screenshot();
    assert!(close_to(at(&shot, &white, white.width / 2, 0), WHITE));
    assert!(close_to(at(&shot, &white, 0, white.height / 2), WHITE));

    let unfocused_side = at(&shot, &dark, 0, dark.height / 2);
    let inactive = meridian_style::WindowRim::INACTIVE;
    let inactive_mid = f32::midpoint(inactive.top, inactive.bottom);
    assert!(close_to(unfocused_side, rimmed(DARK, inactive_mid)));
    assert!(side[0] > unfocused_side[0] && unfocused_side[0] > DARK[0]);
}

#[test]
fn dark_scheme_frame_uses_dark_outer_outline_and_dark_inner_rim_tokens() {
    const DARK: [u8; 3] = [0x17, 0x18, 0x1a];

    let session = Session::configured(|config| {
        config.desktop.behaviour.cascade_windows = false;
        config.desktop.look.dark = true;
    });
    let (_first_client, first) = session.open_window(
        Solid::new("dark-a", 0x17_181a)
            .decorations(Decorations::Client)
            .size(300, 200),
    );
    session.move_window(first.id, 60, 80);
    session.settle();
    let first = session.window(first.id);
    let shot = session.screenshot();
    let active = meridian_style::WindowRim::ACTIVE_DARK;
    assert!(close_to(
        at(&shot, &first, first.width / 2, 0),
        rimmed(DARK, active.top)
    ));
    assert!(close_to(
        at(&shot, &first, first.width / 2, -1),
        rimmed(DARK, active.bottom)
    ));
    let outer = shot.pixel(first.x + first.width / 2, first.y + first.height);
    assert!(
        outer[0] < 40,
        "dark scheme outer hairline must be crisp black, got {outer:02x?}"
    );

    let (_second_client, second) = session.open_window(
        Solid::new("dark-b", 0x17_181a)
            .decorations(Decorations::Client)
            .size(220, 160),
    );
    session.move_window(second.id, 460, 80);
    session.settle();
    let shot = session.screenshot();
    let inactive = meridian_style::WindowRim::INACTIVE_DARK;
    let mid = f32::midpoint(inactive.top, inactive.bottom);
    assert!(close_to(
        at(&shot, &first, 0, first.height / 2),
        rimmed(DARK, mid)
    ));
}

#[test]
fn default_inner_rim_hides_in_fullscreen_and_when_custom_border_is_enabled() {
    const DARK: [u8; 3] = [0x17, 0x18, 0x1a];

    let session = Session::configured(|config| {
        config.desktop.behaviour.cascade_windows = false;
    });
    let (_dark_client, dark) = session.open_window(
        Solid::new("dark", 0x17_181a)
            .decorations(Decorations::Client)
            .size(300, 200),
    );
    session.move_window(dark.id, 60, 80);
    session.fullscreen(dark.id, Switch::On);
    session.settle();
    let full = session.window(dark.id);
    let shot = session.screenshot();
    assert_color(&shot, (full.width / 2, 0), DARK);
    assert_color(&shot, (0, full.height / 2), DARK);
    assert_color(&shot, (full.width / 2, full.height - 1), DARK);

    session.fullscreen(dark.id, Switch::Off);
    // Default 1 px neutral config preserves the double-hairline inner rim.
    session.change_settings(|desktop| {
        desktop.look.border = Some(WindowBorder {
            width: 1,
            colors: None,
        });
    });
    session.settle();
    let restored = session.window(dark.id);
    let shot = session.screenshot();
    assert!(
        at(&shot, &restored, restored.width / 2, 0)[0] >= DARK[0].saturating_add(40),
        "default 1 px neutral border must keep inner rim: {:?}",
        at(&shot, &restored, restored.width / 2, 0)
    );

    // Custom colors or width > 1 replace the inner rim.
    session.change_settings(|desktop| {
        desktop.look.border = Some(WindowBorder {
            width: 2,
            colors: None,
        });
    });
    session.settle();
    let restored = session.window(dark.id);
    let shot = session.screenshot();
    assert!(close_to(at(&shot, &restored, restored.width / 2, 0), DARK));
    assert!(close_to(at(&shot, &restored, 0, restored.height / 2), DARK));

    session.change_settings(|desktop| {
        desktop.look.border = Some(WindowBorder {
            width: 1,
            colors: Some([plain([0.0, 1.0, 0.0, 1.0]), plain([0.0, 0.0, 1.0, 1.0])]),
        });
    });
    session.settle();
    let restored = session.window(dark.id);
    let shot = session.screenshot();
    assert!(close_to(at(&shot, &restored, restored.width / 2, 0), DARK));
    assert!(close_to(at(&shot, &restored, 0, restored.height / 2), DARK));
}

#[test]
fn default_session_config_draws_double_hairline_on_dark_canvas_window() {
    use meridian::config::SettingsSource;
    use meridian_canvas::{Edit, Group, NodeData, NodeId, Rect, Rectangle};
    use std::num::NonZeroU32;
    use support::canvas::Painted;

    let dir = tempfile::tempdir().expect("temp config dir");
    let store = meridian_config::Store::at(dir.path());
    store
        .update::<meridian_config::groups::Appearance>(|appearance| {
            appearance.style = meridian_config::groups::Style::Dark;
        })
        .expect("dark style");
    store
        .update::<meridian_config::groups::Wallpaper>(|wallpaper| {
            wallpaper.placement = meridian_config::groups::Placement::None;
            "#90949c".clone_into(&mut wallpaper.color);
        })
        .expect("wallpaper");

    // Leave WindowBorders at its live default (enabled=true, default_colors=true, width=1).
    let session = Session::configured(|config| {
        config.settings = SettingsSource::Files(store.clone());
    });
    let mut painted = Painted::window(session.connect(), "dark-csd-rim", 0);
    let id = |n: u32| NodeId(NonZeroU32::new(n).expect("non-zero node id"));
    painted.edit(&[
        Edit::Size {
            width: 300,
            height: 200,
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
                    width: 300.0,
                    height: 200.0,
                },
                radii: [0.0; 4],
                color: [24.0 / 255.0, 26.0 / 255.0, 28.0 / 255.0, 1.0],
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
    let info = session
        .windows()
        .into_iter()
        .find(|w| w.app_id == "dark-csd-rim")
        .expect("canvas window");
    session.move_window(info.id, 100, 100);
    session.focus(info.id);
    session.settle();
    let info = session.window(info.id);
    let shot = session.screenshot();

    let bg = shot.pixel(10, 10);
    let outer = shot.pixel(info.x + info.width / 2, info.y - 1);
    let top = at(&shot, &info, info.width / 2, 0);
    let side = at(&shot, &info, 0, info.height / 2);
    let bot = at(&shot, &info, info.width / 2, info.height - 1);
    let interior = at(&shot, &info, info.width / 2, info.height / 2);
    assert!(
        outer[0] <= 35 && outer[0] + 80 < bg[0],
        "dark outer hairline must stay crisp under default session config (outer={outer:?}, bg={bg:?})"
    );
    assert!(
        top[0] > side[0] && side[0] > bot[0] && bot[0] >= interior[0].saturating_add(40),
        "dark canvas window must show WindowRim::ACTIVE_DARK under default session config (top={top:?}, side={side:?}, bot={bot:?}, interior={interior:?})"
    );
    drop(painted);
}

#[test]
fn inner_rim_does_not_leak_into_intra_window_glass_backdrop() {
    use meridian_canvas::{Contrast, Edit, Glass, Group, NodeData, NodeId, Rect, Rectangle};
    use std::num::NonZeroU32;
    use support::canvas::Painted;

    let session = Session::configured(|config| {
        config.desktop.glass = true;
        config.desktop.behaviour.cascade_windows = false;
    });
    let mut painted = Painted::window(session.connect(), "rim-glass-test", 0);
    let id = |n: u32| NodeId(NonZeroU32::new(n).expect("non-zero node id"));
    let rect = |w, h| Rect {
        x: 0.0,
        y: 0.0,
        width: w,
        height: h,
    };
    painted.edit(&[
        Edit::Size {
            width: 300,
            height: 200,
        },
        Edit::Node {
            id: id(1),
            node: NodeData::Group(Group::default()),
        },
        Edit::Node {
            id: id(2),
            node: NodeData::Rectangle(Rectangle {
                rect: rect(300.0, 200.0),
                radii: [0.0; 4],
                color: [0.09, 0.094, 0.102, 1.0],
                bottom: None,
                border: None,
            }),
        },
        Edit::Node {
            id: id(3),
            node: NodeData::Glass(Glass {
                rect: rect(120.0, 200.0),
                radii: [0.0; 4],
                opacity: 1.0,
                contrast: Contrast::None,
                frost: 4,
                fade: 0.0,
                at_edge: [true; 4],
                behind_window: false,
            }),
        },
        Edit::Children {
            group: id(1),
            children: vec![id(2), id(3)],
        },
        Edit::Root(Some(id(1))),
    ]);
    let info = session
        .windows()
        .into_iter()
        .find(|w| w.app_id == "rim-glass-test")
        .expect("canvas window");
    session.move_window(info.id, 100, 100);
    session.focus(info.id);
    session.settle();
    let info = session.window(info.id);
    let shot = session.screenshot();

    let edge = at(&shot, &info, 0, info.height / 2);
    let glass_near_edge = at(&shot, &info, 4, info.height / 2);
    let plain_interior = at(&shot, &info, 200, info.height / 2);
    assert!(
        edge[0] >= plain_interior[0].saturating_add(30),
        "edge={edge:02x?}"
    );
    assert!(
        close_to(glass_near_edge, plain_interior),
        "near_edge={glass_near_edge:02x?} interior={plain_interior:02x?}"
    );
    drop(painted);
}

fn glass_canvas_edits(
    root_rgba: [f32; 4],
    glass_rect: (f32, f32),
    fill_rgba: [f32; 4],
    behind_window: bool,
) -> Vec<meridian_canvas::Edit> {
    use meridian_canvas::{Contrast, Edit, Glass, Group, NodeData, NodeId, Rect, Rectangle};
    use std::num::NonZeroU32;

    let id = |n: u32| NodeId(NonZeroU32::new(n).expect("non-zero node id"));
    let rect = |w, h| Rect {
        x: 0.0,
        y: 0.0,
        width: w,
        height: h,
    };
    vec![
        Edit::Size {
            width: 200,
            height: 180,
        },
        Edit::Node {
            id: id(1),
            node: NodeData::Group(Group::default()),
        },
        Edit::Node {
            id: id(2),
            node: NodeData::Rectangle(Rectangle {
                rect: rect(200.0, 180.0),
                radii: [0.0; 4],
                color: root_rgba,
                bottom: None,
                border: None,
            }),
        },
        Edit::Node {
            id: id(3),
            node: NodeData::Glass(Glass {
                rect: rect(glass_rect.0, glass_rect.1),
                radii: [0.0; 4],
                opacity: 1.0,
                contrast: Contrast::None,
                frost: if behind_window { 4 } else { 3 },
                fade: 0.0,
                at_edge: [true; 4],
                behind_window,
            }),
        },
        Edit::Node {
            id: id(4),
            node: NodeData::Rectangle(Rectangle {
                rect: rect(glass_rect.0, glass_rect.1),
                radii: [0.0; 4],
                color: fill_rgba,
                bottom: None,
                border: None,
            }),
        },
        Edit::Children {
            group: id(1),
            children: vec![id(2), id(3), id(4)],
        },
        Edit::Root(Some(id(1))),
    ]
}

fn max_corner_diff(a: &Image, ax: i32, ay: i32, b: &Image, bx: i32, by: i32, scale: i32) -> u8 {
    let mut best = 0_u8;
    for dy in (-4 * scale)..(36 * scale) {
        for dx in (-4 * scale)..(36 * scale) {
            let pa = a.pixel(ax * scale + dx, ay * scale + dy);
            let pb = b.pixel(bx * scale + dx, by * scale + dy);
            let diff = pa[0]
                .abs_diff(pb[0])
                .max(pa[1].abs_diff(pb[1]))
                .max(pa[2].abs_diff(pb[2]));
            best = best.max(diff);
        }
    }
    best
}

fn check_glass_canvas_corners(scale: i32, dark: bool, neutral_border: bool) {
    use support::canvas::Painted;

    let session = Session::configured(|config| {
        config.output_size = Some(meridian::geometry::Size::from((760 * scale, 320 * scale)));
        config.desktop.glass = true;
        config.desktop.behaviour.cascade_windows = false;
        config.desktop.look.dark = dark;
        config.desktop.look.wallpaper.primary = if dark {
            [0.12, 0.13, 0.15, 1.0]
        } else {
            [0.92, 0.93, 0.96, 1.0]
        };
        config.desktop.look.border = neutral_border.then_some(WindowBorder {
            width: 2,
            colors: None,
        });
    });
    if scale > 1 {
        let ask = Ask {
            scale: Some(f64::from(scale)),
            ..Ask::default()
        };
        displays::configure(session.connect(), "HEADLESS-1", &ask, false);
    }

    let (solid_rgb, base_rgb): (u32, [f32; 3]) = if dark {
        (0x20_2226, [32.0 / 255.0, 34.0 / 255.0, 38.0 / 255.0])
    } else {
        (0xeb_ecf4, [235.0 / 255.0, 236.0 / 255.0, 244.0 / 255.0])
    };
    let root_rgba = if dark {
        [23.0 / 255.0, 24.0 / 255.0, 26.0 / 255.0, 1.0]
    } else {
        [246.0 / 255.0, 247.0 / 255.0, 250.0 / 255.0, 1.0]
    };

    let (_solid_client, solid_win) = session.open_window(
        Solid::new("solid-ref", solid_rgb)
            .decorations(Decorations::Client)
            .size(200, 180),
    );
    session.move_window(solid_win.id, 40, 40);

    let mut sidebar_win = Painted::window(session.connect(), "canvas-sidebar", 0);
    sidebar_win.edit(&glass_canvas_edits(
        root_rgba,
        (120.0, 180.0),
        [base_rgb[0], base_rgb[1], base_rgb[2], 0.84],
        true,
    ));
    let sidebar_id = session
        .windows()
        .into_iter()
        .find(|w| w.app_id == "canvas-sidebar")
        .expect("canvas-sidebar")
        .id;
    session.move_window(sidebar_id, 280, 40);

    let mut header_win = Painted::window(session.connect(), "canvas-header", 0);
    header_win.edit(&glass_canvas_edits(
        [base_rgb[0], base_rgb[1], base_rgb[2], 1.0],
        (200.0, 50.0),
        [base_rgb[0], base_rgb[1], base_rgb[2], 0.64],
        false,
    ));
    let header_id = session
        .windows()
        .into_iter()
        .find(|w| w.app_id == "canvas-header")
        .expect("canvas-header")
        .id;
    session.move_window(header_id, 520, 40);

    session.focus(solid_win.id);
    session.settle();
    let solid_shot = session.screenshot();

    session.focus(sidebar_id);
    session.settle();
    let sidebar_shot = session.screenshot();

    session.focus(header_id);
    session.settle();
    let header_shot = session.screenshot();

    let sidebar_diff = max_corner_diff(&solid_shot, 40, 40, &sidebar_shot, 280, 40, scale);
    let header_diff = max_corner_diff(&solid_shot, 40, 40, &header_shot, 520, 40, scale);
    assert!(
        sidebar_diff <= 3 && header_diff <= 3,
        "scale={scale} dark={dark} border={neutral_border}: sidebar_diff={sidebar_diff} header_diff={header_diff}"
    );
    drop((sidebar_win, header_win));
}

#[test]
fn glass_sidebar_canvas_corner_matches_single_surface_corner() {
    for scale in [1, 2] {
        for dark in [false, true] {
            for neutral_border in [false, true] {
                check_glass_canvas_corners(scale, dark, neutral_border);
            }
        }
    }
}

#[derive(Clone, Copy)]
struct FloatingCardSpec {
    rect: meridian_canvas::Rect,
    radius: f32,
    fill: [f32; 4],
    glass: bool,
    rim: meridian_style::SurfaceRim,
    shadow: Option<meridian_style::Shadow>,
}

fn floating_card_edits(
    surface_size: (u32, u32),
    spec: FloatingCardSpec,
) -> Vec<meridian_canvas::Edit> {
    use std::num::NonZeroU32;

    use meridian_canvas::{
        Contrast, Edit, Glass, Group, NodeData, NodeId, Point, Rectangle, Rim, Shadow,
    };

    let id = |n: u32| NodeId(NonZeroU32::new(n).expect("non-zero"));
    let radii = [spec.radius; 4];
    let mut edits = vec![
        Edit::Size {
            width: surface_size.0,
            height: surface_size.1,
        },
        Edit::Node {
            id: id(1),
            node: NodeData::Group(Group::default()),
        },
    ];
    let mut children = Vec::new();
    let mut push = |node: NodeData| {
        let nid = id(u32::try_from(children.len() + 2).expect("small id"));
        edits.push(Edit::Node { id: nid, node });
        children.push(nid);
    };
    if let Some(shadow) = spec.shadow {
        push(NodeData::Shadow(Shadow {
            rect: spec.rect,
            radii,
            offset: Point {
                x: shadow.x,
                y: shadow.y,
            },
            blur: shadow.blur,
            spread: shadow.spread,
            color: shadow.color,
            inset: false,
        }));
    }
    push(NodeData::Rim(Rim {
        rect: spec.rect,
        radii,
        color: spec.rim.outer_color(),
        bottom: None,
        outer: true,
    }));
    if spec.glass {
        push(NodeData::Glass(Glass {
            rect: spec.rect,
            radii,
            opacity: 1.0,
            contrast: Contrast::None,
            frost: 3,
            fade: 0.0,
            at_edge: [true; 4],
            behind_window: false,
        }));
    }
    push(NodeData::Rectangle(Rectangle {
        rect: spec.rect,
        radii,
        color: spec.fill,
        bottom: None,
        border: None,
    }));
    push(NodeData::Rim(Rim {
        rect: spec.rect,
        radii,
        color: spec.rim.inner_top(),
        bottom: Some(spec.rim.inner_bottom()),
        outer: false,
    }));
    edits.push(Edit::Children {
        group: id(1),
        children,
    });
    edits.push(Edit::Root(Some(id(1))));
    edits
}

fn assert_double_hairline_edges(shot: &Image, origin_x: i32, scale: i32, dark: bool, label: &str) {
    let mid_x = (origin_x + 90) * scale;
    let top_y = 30 * scale;
    let bot_y = (30 + 140) * scale - 1;
    let wp = shot.pixel(10 * scale, 10 * scale);
    let outside_1px = shot.pixel(mid_x, top_y - 1);
    let top_inner = shot.pixel(mid_x, top_y);
    let bot_inner = shot.pixel(mid_x, bot_y);
    let center = shot.pixel(mid_x, (30 + 70) * scale);
    let luma = |px: [u8; 3]| i32::from(px[0]) + i32::from(px[1]) + i32::from(px[2]);
    assert!(
        luma(outside_1px) < luma(wp) - 18,
        "scale={scale} dark={dark} {label}: outer hairline at -1 physical px must darken over wallpaper ({outside_1px:?} vs {wp:?})"
    );
    assert!(
        luma(top_inner) > luma(bot_inner) + 6 && luma(bot_inner) > luma(center) + 6,
        "scale={scale} dark={dark} {label}: inner rim must form top > bottom > interior highlight (top={top_inner:?}, bot={bot_inner:?}, center={center:?})"
    );
}

fn check_floating_card_double_hairline(scale: i32, dark: bool) {
    use meridian_canvas::Rect;
    use meridian_style::{Choices, Scheme, Style, Tier};
    use support::canvas::Painted;

    let wallpaper = if dark {
        [0.82, 0.84, 0.88, 1.0]
    } else {
        [0.84, 0.87, 0.92, 1.0]
    };
    let session = Session::configured(|config| {
        config.output_size = Some(meridian::geometry::Size::from((520 * scale, 240 * scale)));
        config.desktop.glass = true;
        config.desktop.look.dark = dark;
        config.desktop.look.wallpaper.primary = wallpaper;
    });
    if scale > 1 {
        let ask = Ask {
            scale: Some(f64::from(scale)),
            ..Ask::default()
        };
        displays::configure(session.connect(), "HEADLESS-1", &ask, false);
    }

    let style = Style::new(Choices {
        scheme: if dark { Scheme::Dark } else { Scheme::Light },
        glass: true,
        glass_clarity: 1.0,
        shadows: true,
        ..Choices::default()
    });
    let rim = style.floating_rim();
    let glass_fill = style.glass(Tier::Menu).fill;
    let inv = 1.0 - glass_fill[3];
    let matched_opaque = [
        glass_fill[0] * glass_fill[3] + wallpaper[0] * inv,
        glass_fill[1] * glass_fill[3] + wallpaper[1] * inv,
        glass_fill[2] * glass_fill[3] + wallpaper[2] * inv,
        1.0,
    ];
    let card_shadow = Some(style.shadows.card);

    let mut opaque_layer = Painted::at_top_left(session.connect(), (240, 220));
    opaque_layer.edit(&floating_card_edits(
        (240, 220),
        FloatingCardSpec {
            rect: Rect {
                x: 30.0,
                y: 30.0,
                width: 180.0,
                height: 140.0,
            },
            radius: 14.5,
            fill: matched_opaque,
            glass: false,
            rim,
            shadow: card_shadow,
        },
    ));

    let mut glass_layer = Painted::at_top_left(session.connect(), (480, 220));
    glass_layer.edit(&floating_card_edits(
        (480, 220),
        FloatingCardSpec {
            rect: Rect {
                x: 260.0,
                y: 30.0,
                width: 180.0,
                height: 140.0,
            },
            radius: 14.5,
            fill: glass_fill,
            glass: true,
            rim,
            shadow: card_shadow,
        },
    ));

    session.settle();
    let shot = session.screenshot();

    let corner_diff = max_corner_diff(&shot, 30, 30, &shot, 260, 30, scale);
    assert!(
        corner_diff <= 3,
        "scale={scale} dark={dark}: frosted floating card corner must match opaque reference (diff={corner_diff})"
    );

    let deep_center = shot.pixel((260 + 90) * scale, (30 + 70) * scale);
    for (edge, px) in [
        ("top", shot.pixel((260 + 90) * scale, (30 + 3) * scale)),
        ("bottom", shot.pixel((260 + 90) * scale, (30 + 137) * scale)),
        ("left", shot.pixel((260 + 3) * scale, (30 + 70) * scale)),
    ] {
        let halo_diff = px[0]
            .abs_diff(deep_center[0])
            .max(px[1].abs_diff(deep_center[1]))
            .max(px[2].abs_diff(deep_center[2]));
        assert!(
            halo_diff <= 1,
            "scale={scale} dark={dark}: frosted card interior near {edge} edge ({px:?}) must match center ({deep_center:?}) without shadow/rim blur bleed"
        );
    }

    assert_double_hairline_edges(&shot, 30, scale, dark, "opaque");
    assert_double_hairline_edges(&shot, 260, scale, dark, "frosted");

    drop((opaque_layer, glass_layer));
}

#[test]
fn floating_card_double_hairline_matches_opaque_corner_in_frosted_glass_without_blur_bleed() {
    use meridian_canvas::Rect;
    use meridian_style::{Choices, Scheme, Style};
    use support::canvas::Painted;

    for scale in [1, 2] {
        for dark in [false, true] {
            check_floating_card_double_hairline(scale, dark);
        }
    }

    // Clear frosted pane (zero surface fill) with a dark outer rim and strong
    // drop shadow over a bright wallpaper must not blur its own underlay inward.
    let session = Session::configured(|config| {
        config.output_size = Some(meridian::geometry::Size::from((300, 220)));
        config.desktop.glass = true;
        config.desktop.look.dark = true;
        config.desktop.look.wallpaper.primary = [0.92, 0.92, 0.92, 1.0];
    });
    let style = Style::new(Choices {
        scheme: Scheme::Dark,
        glass: true,
        shadows: true,
        ..Choices::default()
    });
    let mut layer = Painted::at_top_left(session.connect(), (260, 200));
    layer.edit(&floating_card_edits(
        (260, 200),
        FloatingCardSpec {
            rect: Rect {
                x: 40.0,
                y: 30.0,
                width: 180.0,
                height: 140.0,
            },
            radius: 14.5,
            fill: [0.0, 0.0, 0.0, 0.0],
            glass: true,
            rim: style.floating_rim(),
            shadow: Some(style.shadows.dialog),
        },
    ));
    session.settle();
    let shot = session.screenshot();
    let center = shot.pixel(130, 100);
    for (edge, px) in [
        ("top", shot.pixel(130, 33)),
        ("bottom", shot.pixel(130, 167)),
        ("left", shot.pixel(43, 100)),
    ] {
        let diff = px[0]
            .abs_diff(center[0])
            .max(px[1].abs_diff(center[1]))
            .max(px[2].abs_diff(center[2]));
        assert!(
            diff <= 1,
            "clear frosted pane near {edge} edge ({px:?}) must match center ({center:?}) without blurring its own shadow or outer rim"
        );
    }
    drop(layer);
}

fn curved_corner_arc_stats(
    shot: &Image,
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
) -> (i32, i32, i32, i32) {
    let mut row_mins = Vec::new();
    let mut row_maxs = Vec::new();
    for y in y0..y1 {
        let mut mn = i32::MAX;
        let mut mx = i32::MIN;
        for x in x0..x1 {
            let px = shot.pixel(x, y);
            let luma = (i32::from(px[0]) + i32::from(px[1]) + i32::from(px[2])) / 3;
            mn = mn.min(luma);
            mx = mx.max(luma);
        }
        row_mins.push(mn);
        row_maxs.push(mx);
    }
    let worst_min = row_mins.iter().copied().max().unwrap_or(255);
    let min_jump = row_mins
        .windows(2)
        .map(|w| (w[0] - w[1]).abs())
        .max()
        .unwrap_or(0);
    let worst_max = row_maxs.iter().copied().min().unwrap_or(0);
    let max_jump = row_maxs
        .windows(2)
        .map(|w| (w[0] - w[1]).abs())
        .max()
        .unwrap_or(0);
    (worst_min, min_jump, worst_max, max_jump)
}

fn check_menu_corner_arc(scale: i32, rim: meridian_style::SurfaceRim) {
    use meridian_canvas::Rect;
    use support::canvas::Painted;

    let fill = [45.0 / 255.0, 45.0 / 255.0, 45.0 / 255.0, 1.0];
    let wallpaper = [91.0 / 255.0, 91.0 / 255.0, 91.0 / 255.0, 1.0];
    let session = Session::configured(|config| {
        config.output_size = Some(meridian::geometry::Size::from((300 * scale, 220 * scale)));
        config.desktop.glass = true;
        config.desktop.look.dark = true;
        config.desktop.look.wallpaper.primary = wallpaper;
    });
    if scale > 1 {
        let ask = Ask {
            scale: Some(f64::from(scale)),
            ..Ask::default()
        };
        displays::configure(session.connect(), "HEADLESS-1", &ask, false);
    }
    let mut layer = Painted::at_top_left(session.connect(), (260, 200));
    layer.edit(&floating_card_edits(
        (260, 200),
        FloatingCardSpec {
            rect: Rect {
                x: 30.0,
                y: 30.0,
                width: 190.0,
                height: 150.0,
            },
            radius: 15.0,
            fill,
            glass: false,
            rim,
            shadow: None,
        },
    ));
    session.settle();
    let shot = session.screenshot();

    // Bottom-right corner arc of the 190x150 menu at (30, 30) -> far corner (220, 180).
    let (worst_min, min_jump, _worst_max, max_jump) = curved_corner_arc_stats(
        &shot,
        (220 - 22) * scale,
        (180 - 20) * scale,
        (220 + 3) * scale,
        (180 - 2) * scale,
    );
    if scale == 2 {
        assert!(
            worst_min <= 22 && min_jump <= 12,
            "2x curved outer hairline must not strobe into gaps (worst_min={worst_min}, min_jump={min_jump})"
        );
        assert!(
            max_jump <= 8,
            "2x curved inner rim must stay smooth (max_jump={max_jump})"
        );
    } else {
        assert!(
            min_jump <= 24,
            "1x curved outer hairline jump too jagged (worst_min={worst_min}, min_jump={min_jump})"
        );
    }
    drop(layer);
}

fn check_fractional_menu_corner(style: &meridian_style::Style, rim: meridian_style::SurfaceRim) {
    use meridian_canvas::Rect;
    use meridian_style::Tier;
    use support::canvas::Painted;

    let wp = [0.82_f32, 0.84, 0.88, 1.0];
    let session = Session::configured(|config| {
        config.output_size = Some(meridian::geometry::Size::from((660, 300)));
        config.desktop.glass = true;
        config.desktop.look.dark = true;
        config.desktop.look.wallpaper.primary = wp;
    });
    let ask = Ask {
        scale: Some(1.5),
        ..Ask::default()
    };
    displays::configure(session.connect(), "HEADLESS-1", &ask, false);

    let glass_fill = style.glass(Tier::Menu).fill;
    let inv = 1.0 - glass_fill[3];
    let matched_opaque = [
        glass_fill[0] * glass_fill[3] + wp[0] * inv,
        glass_fill[1] * glass_fill[3] + wp[1] * inv,
        glass_fill[2] * glass_fill[3] + wp[2] * inv,
        1.0,
    ];

    let mut opaque_layer = Painted::at_top_left(session.connect(), (200, 160));
    opaque_layer.edit(&floating_card_edits(
        (200, 160),
        FloatingCardSpec {
            rect: Rect {
                x: 2.0,
                y: 2.0,
                width: 181.0,
                height: 141.0,
            },
            radius: 15.0,
            fill: matched_opaque,
            glass: false,
            rim,
            shadow: None,
        },
    ));
    let mut glass_layer = Painted::at_top_left(session.connect(), (410, 160));
    glass_layer.edit(&floating_card_edits(
        (410, 160),
        FloatingCardSpec {
            rect: Rect {
                x: 212.0,
                y: 2.0,
                width: 181.0,
                height: 141.0,
            },
            radius: 15.0,
            fill: glass_fill,
            glass: true,
            rim,
            shadow: None,
        },
    ));
    session.settle();
    let shot = session.screenshot();

    // At 1.5x, (2, 2, 181, 141) spans physical [3..275, 3..215] and (212, 2) spans [318..590, 3..215].
    let mut max_diff = 0_u8;
    for (ox, gx, sy) in [(0, 315, 0), (235, 550, 175)] {
        for dy in 0..44 {
            for dx in 0..44 {
                let pa = shot.pixel(ox + dx, sy + dy);
                let pb = shot.pixel(gx + dx, sy + dy);
                max_diff = max_diff.max(
                    pa[0]
                        .abs_diff(pb[0])
                        .max(pa[1].abs_diff(pb[1]))
                        .max(pa[2].abs_diff(pb[2])),
                );
            }
        }
    }
    assert!(
        max_diff <= 4,
        "1.5x fractional scale frosted menu corner drifted from opaque reference (max_diff={max_diff})"
    );
    drop((opaque_layer, glass_layer));
}

fn check_short_menu_corner(rim: meridian_style::SurfaceRim) {
    use meridian_canvas::Rect;
    use support::canvas::Painted;

    let scale = 2_i32;
    let fill = [45.0 / 255.0, 45.0 / 255.0, 45.0 / 255.0, 1.0];
    let wallpaper = [91.0 / 255.0, 91.0 / 255.0, 91.0 / 255.0, 1.0];
    let session = Session::configured(|config| {
        config.output_size = Some(meridian::geometry::Size::from((260 * scale, 100 * scale)));
        config.desktop.glass = true;
        config.desktop.look.dark = true;
        config.desktop.look.wallpaper.primary = wallpaper;
    });
    let ask = Ask {
        scale: Some(f64::from(scale)),
        ..Ask::default()
    };
    displays::configure(session.connect(), "HEADLESS-1", &ask, false);

    let mut layer = Painted::at_top_left(session.connect(), (240, 80));
    layer.edit(&floating_card_edits(
        (240, 80),
        FloatingCardSpec {
            rect: Rect {
                x: 20.0,
                y: 16.0,
                width: 180.0,
                height: 42.0,
            },
            radius: 15.0,
            fill,
            glass: false,
            rim,
            shadow: None,
        },
    ));
    session.settle();
    let shot = session.screenshot();

    let (worst_min, min_jump, _worst_max, max_jump) = curved_corner_arc_stats(
        &shot,
        (200 - 22) * scale,
        (58 - 20) * scale,
        (200 + 3) * scale,
        (58 - 2) * scale,
    );
    assert!(
        worst_min <= 22 && min_jump <= 12 && max_jump <= 8,
        "2x short 1-item menu corner rim must stay uniform (worst_min={worst_min}, min_jump={min_jump}, max_jump={max_jump})"
    );
    drop(layer);
}

#[test]
fn floating_menu_corners_stay_uniform_across_scales_and_short_heights() {
    use meridian_style::{Choices, Scheme, Style};

    let style = Style::new(Choices {
        scheme: Scheme::Dark,
        glass: true,
        glass_clarity: 1.0,
        shadows: false,
        ..Choices::default()
    });
    let rim = style.floating_rim();
    for scale in [1_i32, 2_i32] {
        check_menu_corner_arc(scale, rim);
    }
    check_fractional_menu_corner(&style, rim);
    check_short_menu_corner(rim);
}
