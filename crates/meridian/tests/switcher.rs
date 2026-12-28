//! Alt+Tab's switcher: a row of the windows, most recently used first, that
//! shows while Alt is held and switches once it is let go.

use crate::support;
use meridian::{
    control::{KeyAction, WindowInfo},
    settings::Animations,
};

use support::{Session, Solid, solid::Running, wait_until};

const RED: u32 = 0xFF0000;
const GREEN: u32 = 0x00FF00;
const BLUE: u32 = 0x0000FF;
const FIRST: (i32, i32) = (268, 302);
const SECOND: (i32, i32) = (480, 302);
const THIRD: (i32, i32) = (692, 302);

fn open(session: &Session, title: &str, color: u32, x: i32) -> (Running, WindowInfo) {
    let (client, window) = session.open_window(Solid::new(title, color));
    session.move_window(window.id, x, 100);
    session.settle();
    (client, session.window(window.id))
}

fn three(session: &Session) -> [(Running, WindowInfo); 3] {
    [
        open(session, "red", RED, 20),
        open(session, "green", GREEN, 280),
        open(session, "blue", BLUE, 540),
    ]
}

fn focused(session: &Session) -> String {
    session
        .windows()
        .into_iter()
        .find(|window| window.focused)
        .map(|window| window.app_id)
        .unwrap_or_default()
}

fn shows(session: &Session, place: (i32, i32), color: u32) -> bool {
    let [_, red, green, blue] = color.to_be_bytes();
    session.screenshot().pixel(place.0, place.1) == [red, green, blue]
}

#[test]
fn the_windows_show_in_a_row_while_alt_is_held() {
    let session = Session::start();
    let _windows = three(&session);
    session.key("Alt_L", KeyAction::Press);
    session.key("Tab", KeyAction::Tap);
    wait_until(
        || {
            shows(&session, FIRST, BLUE)
                && shows(&session, SECOND, GREEN)
                && shows(&session, THIRD, RED)
        },
        "the row, most recently used first",
    );
    assert_eq!(focused(&session), "blue");
    session.key("Alt_L", KeyAction::Release);
    session.settle();
    assert_eq!(focused(&session), "green");
    assert!(!shows(&session, THIRD, RED), "the row is gone");
}

#[test]
fn the_panel_is_glass_as_the_shell_is() {
    let session = Session::start();
    let _windows = three(&session);
    let over_red = |glass: bool| {
        session.change_settings(|desktop| desktop.glass = glass);
        session.key("Alt_L", KeyAction::Press);
        session.key("Tab", KeyAction::Tap);
        wait_until(|| shows(&session, THIRD, RED), "the row");
        session.settle();
        // Top padding of the switcher panel past the rounded corner, over the red window.
        let [red, green, _] = session.screenshot().pixel(200, 215);
        session.key("Escape", KeyAction::Tap);
        session.key("Alt_L", KeyAction::Release);
        wait_until(|| !shows(&session, THIRD, RED), "the row gone");
        i32::from(red) - i32::from(green)
    };
    assert!(over_red(false).abs() < 20, "the solid panel is tinted");
    assert!(over_red(true) > 30, "the red does not show through");
}

#[test]
fn the_row_fades_out_once_let_go_while_the_window_is_switched_to_at_once() {
    let session = Session::start();
    let _windows = three(&session);
    session.change_settings(|desktop| {
        desktop.animations = Animations {
            enabled: true,
            speed: 0.25,
            ..Animations::default()
        };
    });
    session.key("Alt_L", KeyAction::Press);
    session.key("Tab", KeyAction::Tap);
    wait_until(|| shows(&session, THIRD, RED), "the row all in");
    session.key("Alt_L", KeyAction::Release);
    let going = session.screenshot().pixel(THIRD.0, THIRD.1);
    assert_eq!(focused(&session), "green");
    assert!(going[0] > 100, "the row went at once: {going:02x?}");
    session.settle();
    assert!(!shows(&session, THIRD, RED), "the row is gone");
}

#[test]
fn tab_moves_along_and_escape_goes_back() {
    let session = Session::start();
    let _windows = three(&session);
    session.key("Alt_L", KeyAction::Press);
    session.key("Tab", KeyAction::Tap);
    session.key("Tab", KeyAction::Tap);
    session.key("Escape", KeyAction::Tap);
    session.key("Alt_L", KeyAction::Release);
    session.settle();
    assert_eq!(focused(&session), "blue");

    session.key("Alt_L", KeyAction::Press);
    session.key("Tab", KeyAction::Tap);
    session.key("Tab", KeyAction::Tap);
    session.key("Alt_L", KeyAction::Release);
    session.settle();
    assert_eq!(focused(&session), "red");
}

#[test]
fn a_picture_clicked_is_switched_to() {
    let session = Session::start();
    let _windows = three(&session);
    session.key("Alt_L", KeyAction::Press);
    session.key("Tab", KeyAction::Tap);
    wait_until(|| shows(&session, THIRD, RED), "the row");
    session.click(THIRD.0, THIRD.1);
    session.settle();
    assert_eq!(focused(&session), "red");
    session.key("Alt_L", KeyAction::Release);
    session.settle();
    assert_eq!(focused(&session), "red");
}

#[test]
fn the_key_above_tab_keeps_to_the_app_in_use() {
    let session = Session::start();
    let _other = open(&session, "other", BLUE, 540);
    let twin = |title: &str, color: u32| {
        let client = session.open(Solid {
            title: title.to_owned(),
            ..Solid::new("twin", color)
        });
        let window = session.wait_window(title);
        session.settle();
        (client, window)
    };
    let _first = twin("first twin", RED);
    let _second = twin("second twin", GREEN);
    let title = |session: &Session| {
        session
            .windows()
            .into_iter()
            .find(|window| window.focused)
            .map(|window| window.title)
            .unwrap_or_default()
    };
    session.chord(&["Alt_L", "grave"]);
    session.settle();
    assert_eq!(title(&session), "first twin");
    session.chord(&["Alt_L", "grave"]);
    session.settle();
    assert_eq!(title(&session), "second twin");
}

fn glass_switcher_for(
    session: &Session,
    dark: bool,
    wallpaper: Option<[f32; 4]>,
    expected_third: u32,
) -> meridian::control::Image {
    session.change_settings(|desktop| {
        desktop.glass = true;
        desktop.look.dark = dark;
        if let Some(color) = wallpaper {
            desktop.look.wallpaper.primary = color;
            desktop.look.wallpaper.secondary = color;
        }
    });
    session.settle();
    session.key("Alt_L", KeyAction::Press);
    session.key("Tab", KeyAction::Tap);
    wait_until(|| shows(session, THIRD, expected_third), "the row");
    session.settle();
    let shot = session.screenshot();
    session.key("Escape", KeyAction::Tap);
    session.key("Alt_L", KeyAction::Release);
    wait_until(|| !shows(session, THIRD, expected_third), "the row gone");
    shot
}

fn lightness([red, green, blue]: [u8; 3]) -> i32 {
    i32::from(red) + i32::from(green) + i32::from(blue)
}

#[test]
fn the_glass_follows_scheme_contrast_across_backdrops() {
    let beside = (158, 300);

    // Over the same dark backdrop, light scheme lifts via Contrast::Light
    // while dark scheme stays dark smoked via Contrast::Dark.
    let dark_session = Session::start();
    let _dark_windows = three(&dark_session);
    let dark_bg = Some([0.05, 0.05, 0.07, 1.0]);
    let in_light_scheme =
        lightness(glass_switcher_for(&dark_session, false, dark_bg, RED).pixel(beside.0, beside.1));
    let in_dark_scheme =
        lightness(glass_switcher_for(&dark_session, true, dark_bg, RED).pixel(beside.0, beside.1));
    assert!(
        in_light_scheme > in_dark_scheme + 120,
        "light switcher over dark backdrop must read markedly brighter than dark switcher: light={in_light_scheme}, dark={in_dark_scheme}"
    );

    // Over a bright white backdrop, dark scheme keeps dark-smoked optical
    // contrast so light ink stays readable without flipping polarity.
    let bright_session = Session::start();
    let white_a = 0xFF_FFF0;
    let white_b = 0xF0_FFFF;
    let white_c = 0xFF_F0FF;
    let _bright_windows = [
        open(&bright_session, "white-a", white_a, 20),
        open(&bright_session, "white-b", white_b, 280),
        open(&bright_session, "white-c", white_c, 540),
    ];
    let bright_bg = Some([0.98, 0.98, 0.99, 1.0]);
    let dark_over_bright = lightness(
        glass_switcher_for(&bright_session, true, bright_bg, white_a).pixel(beside.0, beside.1),
    );
    let light_over_bright = lightness(
        glass_switcher_for(&bright_session, false, bright_bg, white_a).pixel(beside.0, beside.1),
    );
    assert!(
        light_over_bright > dark_over_bright + 120,
        "switcher over bright backdrop must follow scheme contrast: light={light_over_bright}, dark={dark_over_bright}"
    );
}

#[test]
fn the_glass_has_a_rim() {
    let assert_rim = |shot: &meridian::control::Image, dark_glass: bool| {
        let rim = |rows: std::ops::RangeInclusive<i32>, x: i32| {
            let rows = rows.map(|y| lightness(shot.pixel(x, y)));
            if dark_glass { rows.max() } else { rows.min() }.unwrap_or(0)
        };
        let past = |rim: i32, inside: i32| {
            if dark_glass {
                rim - inside
            } else {
                inside - rim
            }
        };
        // Panel spans (148, 207) size 664x226 with radius 42 (28 * 1.5 default
        // corner_scale): continuous 45-degree arcs sit at (160, 219) on the lit
        // top-left corner and (799, 219) on the shadowed top-right, with pure
        // interior padding past the 5 px rim band at (165, 224) and (794, 224).
        let lit_arc = (160..=161)
            .flat_map(|x| (219..=220).map(move |y| lightness(shot.pixel(x, y))))
            .max()
            .unwrap_or(0);
        let lit_inside = lightness(shot.pixel(165, 224));
        let off_arc = (798..=799)
            .flat_map(|x| (219..=220).map(move |y| lightness(shot.pixel(x, y))))
            .min()
            .unwrap_or(0);
        let off_inside = lightness(shot.pixel(794, 224));
        if dark_glass {
            assert!(
                lit_arc - lit_inside > 15,
                "lit bevel arc {lit_arc}, inside {lit_inside}, dark_glass {dark_glass}"
            );
        } else {
            assert!(
                lit_arc + 2 >= lit_inside && off_inside - off_arc > 15 && lit_arc > off_arc + 15,
                "lit {lit_arc} vs {lit_inside}, off {off_arc} vs {off_inside}, dark_glass {dark_glass}"
            );
        }
        // The highlight around the second picture is a pane of its own.
        let highlight = rim(218..=220, SECOND.0);
        let in_it = lightness(shot.pixel(SECOND.0, 224));
        assert!(
            past(highlight, in_it) > 15,
            "the highlight's rim {highlight}, in it {in_it}, dark_glass {dark_glass}"
        );
    };

    // Dark backdrop -> smoky dark glass with Fresnel diagonal specular glint.
    let dark_session = Session::start();
    let _dark_windows = three(&dark_session);
    let dark_shot = glass_switcher_for(&dark_session, true, Some([0.05, 0.05, 0.07, 1.0]), RED);
    assert_rim(&dark_shot, true);

    // Bright white backdrop -> luminous light glass with orthogonal dark contour.
    let bright_session = Session::start();
    let white_a = 0xFF_FFF0;
    let white_b = 0xF0_FFFF;
    let white_c = 0xFF_F0FF;
    let _bright_windows = [
        open(&bright_session, "white-a", white_a, 20),
        open(&bright_session, "white-b", white_b, 280),
        open(&bright_session, "white-c", white_c, 540),
    ];
    let bright_shot = glass_switcher_for(
        &bright_session,
        false,
        Some([0.98, 0.98, 0.99, 1.0]),
        white_a,
    );
    assert_rim(&bright_shot, false);
}
