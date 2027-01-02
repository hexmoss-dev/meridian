#![expect(
    clippy::unwrap_used,
    reason = "helpers fail the test by panicking, as the tests do"
)]

use crate::support;
use std::num::NonZeroU32;

use meridian::control::{Switch, WindowInfo};
use meridian::geometry::Size;
use meridian_canvas::{Contrast, Edit, Glass, NodeData, NodeId, Rect};
use wayland_client::protocol::wl_surface::WlSurface;

use support::{
    Heard, Session, Solid, blur,
    canvas::Painted,
    close_to, displays,
    solid::{Decorations, Running},
    wait_until,
};

const RED: u32 = 0xE0_2020;
const BLUE: u32 = 0x20_40E0;

fn rgb(color: u32) -> [u8; 3] {
    let [_, r, g, b] = color.to_be_bytes();
    [r, g, b]
}

fn luminance(color: [u8; 3]) -> f64 {
    (0.2126 * f64::from(color[0]) + 0.7152 * f64::from(color[1]) + 0.0722 * f64::from(color[2]))
        / 255.0
}

fn mixed(color: [u8; 3]) -> bool {
    let red = rgb(RED);
    color[0] > 0x40 && color[2] > 0x60 && color.iter().zip(red).any(|(&a, b)| a.abs_diff(b) > 20)
}

fn blend_over(tint: [f32; 4], base: [u8; 3]) -> [u8; 3] {
    let alpha = tint[3];
    [0, 1, 2].map(|i| (tint[i] * alpha * 255.0 + f32::from(base[i]) * (1.0 - alpha)).round() as u8)
}

fn pane(painted: &mut Painted, at: (f32, f32), radii: [f32; 4], contrast: Contrast) {
    let id = NodeId(NonZeroU32::new(1).unwrap());
    let size = if at == (0.0, 0.0) {
        (300, 200)
    } else {
        (800, 500)
    };
    painted.edit(&[
        Edit::Size {
            width: size.0,
            height: size.1,
        },
        Edit::Node {
            id,
            node: NodeData::Glass(Glass {
                rect: Rect {
                    x: at.0,
                    y: at.1,
                    width: 300.0,
                    height: 200.0,
                },
                radii,
                opacity: 1.0,
                contrast,
                frost: 4,
                fade: 0.0,
                at_edge: [false; 4],
                behind_window: false,
            }),
        },
        Edit::Root(Some(id)),
    ]);
}

struct Behind {
    session: Session,
    _clients: Vec<Running>,
    blue: WindowInfo,
}

impl Behind {
    fn start() -> Self {
        let session = Session::configured(|config| {
            config.output_size = Some(Size::from((800, 500)));
            config.desktop.glass = true;
        });
        let mut clients = Vec::new();
        let mut placed = Vec::new();
        for (name, color, x) in [("red", RED, 0), ("blue", BLUE, 400)] {
            let (client, window) = session.open_window(
                Solid::new(name, color)
                    .decorations(Decorations::Client)
                    .size(400, 500),
            );
            session.move_window(window.id, x, 0);
            clients.push(client);
            placed.push(window);
        }
        Self {
            session,
            _clients: clients,
            blue: placed.pop().unwrap(),
        }
    }

    fn glass_at(&self, x: i32, contrast: Contrast) -> Painted {
        self.glass_rounded(x, [30.0; 4], contrast)
    }

    fn glass_rounded(&self, x: i32, radii: [f32; 4], contrast: Contrast) -> Painted {
        let mut painted = Painted::at_top_left(self.session.connect(), (800, 500));
        pane(&mut painted, (x as f32, 150.0), radii, contrast);
        self.session.settle();
        painted
    }
}

#[test]
fn what_is_behind_shows_blurred() {
    let behind = Behind::start();
    let _glass = behind.glass_at(300, Contrast::None);
    let shot = behind.session.screenshot();
    for x in [398, 403] {
        let color = shot.pixel(x, 250);
        assert!(
            mixed(color),
            "red and blue do not run into each other under the glass: {color:02x?}"
        );
    }
    // Beside the glass the edge stays sharp, blue's shadow on the red.
    assert!(!mixed(shot.pixel(398, 100)));
    assert!(close_to(shot.pixel(403, 100), rgb(BLUE)));
}

impl Behind {
    fn terminal_at(&self, x: i32) -> (Running, WlSurface) {
        let (client, window) = self.session.open_window(
            Solid::new("terminal", 0)
                .tint(0)
                .decorations(Decorations::Client)
                .size(300, 200)
                .with_input(),
        );
        self.session.move_window(window.id, x, 150);
        let Heard::Opened { surface, .. } = client
            .heard()
            .wait_for("a window", |heard| matches!(heard, Heard::Opened { .. }))
        else {
            unreachable!()
        };
        (client, surface)
    }
}

#[test]
fn an_app_asking_for_what_is_behind_blurred_gets_it_until_it_lets_go() {
    let behind = Behind::start();
    let (_client, surface) = behind.terminal_at(300);
    let blurred = blur::blur_behind(&surface, (0, 0, 300, 200));
    behind.session.settle();
    let shot = behind.session.screenshot();
    for x in [398, 403] {
        let color = shot.pixel(x, 250);
        assert!(
            mixed(color),
            "red and blue do not run into each other behind the window: {color:02x?}"
        );
    }

    blurred.destroy();
    behind.session.settle();
    let shot = behind.session.screenshot();
    for x in [398, 403] {
        let shown = shot.pixel(x, 250);
        assert!(!mixed(shown), "still blurred: {shown:02x?}");
    }
}

#[test]
fn a_blur_reaches_no_further_than_its_surface() {
    let behind = Behind::start();
    let (_client, surface) = behind.terminal_at(450);
    let _blurred = blur::blur_behind(&surface, (-100, 0, 400, 200));
    behind.session.settle();
    let shot = behind.session.screenshot();
    for x in [398, 403] {
        let shown = shot.pixel(x, 250);
        assert!(!mixed(shown), "blurred beside the window: {shown:02x?}");
    }
}

#[test]
fn a_surface_has_one_background_effect_at_a_time() {
    let behind = Behind::start();
    let (_client, surface) = behind.terminal_at(300);
    let mut blurred = blur::blur_behind(&surface, (0, 0, 300, 200));
    let error = blurred.again().expect("the second effect refused");
    assert_eq!(
        (error.object_interface.as_str(), error.code),
        ("ext_background_effect_manager_v1", 0)
    );
}

#[test]
fn a_background_effect_may_be_destroyed_after_its_surface_but_not_set() {
    let behind = Behind::start();
    let (_client, surface) = behind.terminal_at(300);
    let error = blur::outlive_surface(&surface, false);
    assert!(error.is_none(), "{error:?}");
    let error = blur::outlive_surface(&surface, true).expect("the client ended");
    assert_eq!(
        (error.object_interface.as_str(), error.code),
        ("ext_background_effect_surface_v1", 0)
    );
}

#[test]
fn clearer_glass_blurs_less_but_still_blurs() {
    let behind = Behind::start();
    behind
        .session
        .change_settings(|desktop| desktop.shell_optics.clarity = 0.0);
    let _glass = behind.glass_at(300, Contrast::None);
    let frosted = behind.session.screenshot().pixel(386, 250);
    behind
        .session
        .change_settings(|desktop| desktop.shell_optics.clarity = 1.0);
    let mut clear = frosted;
    wait_until(
        || {
            clear = behind.session.screenshot().pixel(386, 250);
            clear[2] + 0x10 < frosted[2]
        },
        "less of the blue beside it blurred into the red",
    );
    let edge = behind.session.screenshot().pixel(399, 250);
    assert!(mixed(edge), "clearest glass does not blur: {edge:02x?}");
}

#[test]
fn the_corners_are_round() {
    let behind = Behind::start();
    let _glass = behind.glass_at(405, Contrast::None);
    let shot = behind.session.screenshot();
    assert!(close_to(shot.pixel(500, 250), rgb(BLUE)));
    // Past its round corner what is behind shows as it is.
    assert!(
        close_to(shot.pixel(406, 151), rgb(BLUE)),
        "the corners are not round"
    );
}

#[test]
fn the_edge_shows_what_lies_further_in() {
    let behind = Behind::start();
    behind
        .session
        .change_settings(|desktop| desktop.shell_optics.clarity = 1.0);
    let _glass = behind.glass_at(385, Contrast::None);
    let edge = behind.session.screenshot().pixel(386, 250);
    assert!(
        edge[2] > edge[0],
        "free inward bevel should fold blue further in to the left edge: {edge:02x?}"
    );
}

#[test]
fn glass_at_the_edge_of_the_display_bends_nothing_there() {
    let behind = Behind::start();
    behind
        .session
        .change_settings(|desktop| desktop.shell_optics.clarity = 1.0);
    // Blue along the left edge (x in 0..15), red further in.
    behind.session.move_window(behind.blue.id, -385, 0);
    behind.session.settle();
    let _glass = behind.glass_at(0, Contrast::None);
    let at_display_edge = behind.session.screenshot().pixel(2, 250);
    assert!(
        at_display_edge[2] > at_display_edge[0],
        "the edge at the display's bends inward into red: {at_display_edge:02x?}"
    );
}

#[test]
fn an_apps_blur_bends_nothing_along_its_edge() {
    let behind = Behind::start();
    behind
        .session
        .change_settings(|desktop| desktop.shell_optics.clarity = 1.0);
    let (_client, surface) = behind.terminal_at(385);
    let _blurred = blur::blur_behind(&surface, (0, 0, 300, 200));
    behind.session.settle();
    let edge = behind.session.screenshot().pixel(386, 250);
    assert!(
        edge[0] > edge[2],
        "the edge bends inward into blue: {edge:02x?}"
    );
}

/// Where both corners at its left flare, they go past its top and bottom,
/// along the edge it hangs from there.
#[test]
fn flares_at_both_corners_of_a_side_reach_along_it() {
    let behind = Behind::start();
    let _glass = behind.glass_rounded(398, [-30.0, 30.0, 30.0, -30.0], Contrast::None);
    let shot = behind.session.screenshot();
    let flare = shot.pixel(401, 149);
    assert!(
        mixed(flare),
        "red and blue do not run into each other under the flare: {flare:02x?}"
    );
    assert!(
        !mixed(shot.pixel(390, 151)),
        "the flare reaches past the side"
    );
    assert!(!mixed(shot.pixel(401, 110)), "the flare reaches too far up");
}

#[test]
fn a_side_beside_a_flare_bends_nothing() {
    let behind = Behind::start();
    behind
        .session
        .change_settings(|desktop| desktop.shell_optics.clarity = 1.0);
    let _glass = behind.glass_rounded(385, [-30.0, -30.0, 30.0, 30.0], Contrast::None);
    let edge = behind.session.screenshot().pixel(386, 195);
    assert!(
        edge[0] > edge[2],
        "the side beside a flare bends inward into blue: {edge:02x?}"
    );
}

#[test]
fn a_flared_corner_reaches_past_the_side_along_its_edge() {
    let behind = Behind::start();
    let _glass = behind.glass_rounded(410, [-30.0, -30.0, 30.0, 30.0], Contrast::None);
    let shot = behind.session.screenshot();
    let flare = shot.pixel(398, 151);
    assert!(
        mixed(flare),
        "red and blue do not run into each other under the flare: {flare:02x?}"
    );
    assert!(
        !mixed(shot.pixel(398, 190)),
        "the flare reaches down the side"
    );
}

#[test]
fn the_blur_follows_what_moves_behind() {
    let behind = Behind::start();
    let _glass = behind.glass_at(300, Contrast::None);
    behind.session.move_window(behind.blue.id, 500, 0);
    behind.session.settle();
    // The plain background, which is light gray, is where blue was.
    wait_until(
        || behind.session.screenshot().pixel(450, 250)[0] > 0xA0,
        "the glass letting go of the blue that moved away",
    );
}

#[test]
fn glass_that_comes_again_shows_what_is_behind_now() {
    let behind = Behind::start();
    let mut glass = Painted::window(behind.session.connect(), "glass", 0);
    pane(&mut glass, (0.0, 0.0), [30.0; 4], Contrast::None);
    let window = behind
        .session
        .windows()
        .into_iter()
        .find(|window| window.app_id == "glass")
        .unwrap();
    behind.session.move_window(window.id, 300, 150);
    behind.session.settle();
    behind.session.minimize(window.id, Switch::On);
    behind.session.settle();
    behind.session.move_window(behind.blue.id, 500, 0);
    behind.session.minimize(window.id, Switch::Off);
    behind.session.settle();
    // The plain background, light gray, shows where blue was.
    wait_until(
        || behind.session.screenshot().pixel(450, 250)[0] > 0xA0,
        "the glass showing what is behind it now",
    );
    drop(glass);
}

#[test]
fn glass_moved_away_shows_what_is_behind_it_there() {
    let behind = Behind::start();
    let mut glass = behind.glass_at(40, Contrast::None);
    let red = behind.session.screenshot().pixel(190, 250);
    assert!(close_to(red, rgb(RED)), "{red:02x?}");
    pane(&mut glass, (460.0, 150.0), [30.0; 4], Contrast::None);
    behind.session.settle();
    let blue = behind.session.screenshot().pixel(610, 250);
    assert!(close_to(blue, rgb(BLUE)), "{blue:02x?}");
}

#[test]
fn dark_glass_keeps_what_is_behind_dark_enough() {
    let behind = Behind::start();
    // Over red and the light gray background: bright on the whole.
    behind.session.move_window(behind.blue.id, 700, 0);
    let _glass = behind.glass_at(300, Contrast::Dark);
    let color = behind.session.screenshot().pixel(500, 250);
    assert!(
        luminance(color) < 0.5,
        "{color:02x?} is too bright for light text over it"
    );
}

#[test]
fn light_glass_keeps_what_is_behind_light_enough() {
    let behind = Behind::start();
    let _glass = behind.glass_at(300, Contrast::Light);
    let color = behind.session.screenshot().pixel(500, 250);
    assert!(
        luminance(color) > 0.45,
        "{color:02x?} is too dark for dark text over it"
    );
}

#[test]
fn light_glass_over_a_dark_window_still_reads_light() {
    let behind = Behind::start();
    let (_dark_client, dark) = behind.session.open_window(
        Solid::new("dark", 0x10_1010)
            .decorations(Decorations::Client)
            .size(800, 500),
    );
    behind.session.move_window(dark.id, 0, 0);
    let _glass = behind.glass_at(300, Contrast::Light);
    let color = behind.session.screenshot().pixel(450, 250);
    let contrast = meridian_accent::contrast_ratio(
        [0x10u8, 0x11, 0x14].map(|ch| f32::from(ch) / 255.0),
        color.map(|ch| f32::from(ch) / 255.0),
    );
    assert!(
        luminance(color) > 0.50 && contrast >= 4.5,
        "{color:02x?} ({contrast:.2}:1) is too dark for light glass"
    );
}

#[test]
fn light_glass_keeps_the_color_of_what_is_behind() {
    let session = Session::configured(|config| {
        config.output_size = Some(Size::from((800, 500)));
        config.desktop.glass = true;
    });
    // A dim blue, as a dusk wallpaper has, with room to be brightened.
    let (_dusk, window) = session.open_window(
        Solid::new("dusk", 0x28_3070)
            .decorations(Decorations::Client)
            .size(800, 500),
    );
    session.move_window(window.id, 0, 0);
    let mut glass = Painted::at_top_left(session.connect(), (800, 500));
    pane(&mut glass, (250.0, 150.0), [30.0; 4], Contrast::Light);
    session.settle();
    let color = session.screenshot().pixel(400, 250);
    assert!(
        color[2] > color[0].max(color[1]) + 0x30,
        "{color:02x?} is washed out"
    );
}

/// A color already colourful is not made so much more so that its least
/// colors go to black: a natural green stays a green with some red and
/// blue in it.
#[test]
fn light_glass_keeps_a_colourful_backdrop_from_turning_garish() {
    let session = Session::configured(|config| {
        config.output_size = Some(Size::from((800, 500)));
        config.desktop.glass = true;
    });
    let (_grass, window) = session.open_window(
        Solid::new("grass", 0x2D_A541)
            .decorations(Decorations::Client)
            .size(800, 500),
    );
    session.move_window(window.id, 0, 0);
    let mut glass = Painted::at_top_left(session.connect(), (800, 500));
    pane(&mut glass, (250.0, 150.0), [30.0; 4], Contrast::Light);
    session.settle();
    let color = session.screenshot().pixel(400, 250);
    assert!(
        color[0] > 0x20 && color[2] > 0x20 && color[1] > color[0].max(color[2]) + 0x30,
        "{color:02x?} is not a natural green"
    );
}

#[test]
fn dark_glass_keeps_the_color_of_what_is_behind() {
    let behind = Behind::start();
    // All blue under it.
    let _glass = behind.glass_at(450, Contrast::Dark);
    let color = behind.session.screenshot().pixel(600, 250);
    assert!(
        color[2] > color[0].max(color[1]) + 0x30,
        "{color:02x?} is no longer blue"
    );
}

#[test]
fn glass_without_contrast_leaves_it_be() {
    let behind = Behind::start();
    let _glass = behind.glass_at(300, Contrast::None);
    assert!(close_to(
        behind.session.screenshot().pixel(500, 250),
        rgb(BLUE)
    ));
}

#[test]
fn black_meeting_white_blurs_to_the_light_between_them() {
    let session = Session::configured(|config| {
        config.output_size = Some(Size::from((800, 500)));
        config.desktop.glass = true;
    });
    let mut clients = Vec::new();
    for (name, color, x) in [("black", 0x00_0000, 0), ("white", 0xFF_FFFF, 400)] {
        let (client, window) = session.open_window(
            Solid::new(name, color)
                .decorations(Decorations::Client)
                .size(400, 500),
        );
        session.move_window(window.id, x, 0);
        clients.push(client);
    }
    let mut glass = Painted::at_top_left(session.connect(), (800, 500));
    pane(&mut glass, (300.0, 150.0), [30.0; 4], Contrast::None);
    session.settle();
    // Half the light, encoded, is well above half the value.
    let middle = session.screenshot().pixel(400, 250);
    assert!(
        middle.iter().all(|&channel| (160..=205).contains(&channel)),
        "{middle:?}"
    );
}

fn node_id(raw: u32) -> NodeId {
    NodeId(NonZeroU32::new(raw).unwrap())
}

fn rect_node(x: f32, y: f32, width: f32, height: f32, color: [f32; 4]) -> NodeData {
    NodeData::Rectangle(meridian_canvas::Rectangle {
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
}

fn sidebar_window(behind: &Behind, app_id: &str, nodes: Vec<(u32, NodeData)>) -> Painted {
    let mut window = Painted::window(behind.session.connect(), app_id, 0);
    let children: Vec<NodeId> = nodes.iter().map(|(raw, _)| node_id(*raw)).collect();
    let mut edits = vec![
        Edit::Size {
            width: 500,
            height: 300,
        },
        Edit::Node {
            id: node_id(1),
            node: NodeData::Group(meridian_canvas::Group::default()),
        },
    ];
    for (raw, node) in nodes {
        edits.push(Edit::Node {
            id: node_id(raw),
            node,
        });
    }
    edits.push(Edit::Children {
        group: node_id(1),
        children,
    });
    edits.push(Edit::Root(Some(node_id(1))));
    window.edit(&edits);
    let info = behind
        .session
        .windows()
        .into_iter()
        .find(|w| w.app_id == app_id)
        .unwrap();
    behind.session.move_window(info.id, 200, 100);
    behind.session.settle();
    window
}

#[test]
fn behind_window_docked_sidebar_blurs_desktop_without_bleeding_opaque_page() {
    let behind = Behind::start();
    let mut window = sidebar_window(
        &behind,
        "sidebar-docked",
        vec![
            (
                2,
                rect_node(220.0, 0.0, 280.0, 300.0, [0.1, 0.95, 0.1, 1.0]),
            ),
            (
                3,
                NodeData::Glass(Glass {
                    rect: Rect {
                        x: 0.0,
                        y: 0.0,
                        width: 220.0,
                        height: 300.0,
                    },
                    radii: [0.0; 4],
                    opacity: 1.0,
                    contrast: Contrast::None,
                    frost: 4,
                    fade: 0.0,
                    at_edge: [true; 4],
                    behind_window: true,
                }),
            ),
        ],
    );
    let shot = behind.session.screenshot();
    assert!(
        mixed(shot.pixel(400, 250)),
        "docked sidebar did not blur red/blue behind window: {:02x?}",
        shot.pixel(400, 250)
    );
    let near_page = shot.pixel(415, 250);
    assert!(
        near_page[1] < 0x60 && near_page[2] > 0x90,
        "opaque green page bled into behind_window sidebar: {near_page:02x?}"
    );
    let on_page = shot.pixel(550, 250);
    assert!(
        on_page[1] > 0xD0 && on_page[0] < 0x40,
        "opaque right page did not stay opaque green: {on_page:02x?}"
    );

    // With light contrast, the interior lifts while the pixel outside the
    // rounded top-left window corner stays unlifted red under the shadow.
    window.edit(&[Edit::Node {
        id: node_id(3),
        node: NodeData::Glass(Glass {
            rect: Rect {
                x: 0.0,
                y: 0.0,
                width: 220.0,
                height: 300.0,
            },
            radii: [0.0; 4],
            opacity: 1.0,
            contrast: Contrast::Light,
            frost: 4,
            fade: 0.0,
            at_edge: [true; 4],
            behind_window: true,
        }),
    }]);
    behind.session.settle();
    let light_shot = behind.session.screenshot();
    let inside = light_shot.pixel(224, 124);
    let outside_corner = light_shot.pixel(201, 101);
    assert!(
        inside[1] > 0x48
            && inside[1] > outside_corner[1].saturating_add(0x28)
            && outside_corner[0] > 0xC0
            && outside_corner[1] < 0x30,
        "flush sidebar should respect rounded top-left window corner: inside={inside:02x?}, corner={outside_corner:02x?}"
    );
}

#[test]
fn behind_window_floating_sidebar_blurs_desktop_inside_opaque_margin() {
    let behind = Behind::start();
    let _window = sidebar_window(
        &behind,
        "sidebar-floating",
        vec![
            (
                2,
                rect_node(0.0, 0.0, 500.0, 300.0, [0.95, 0.95, 0.95, 1.0]),
            ),
            (
                3,
                rect_node(220.0, 0.0, 280.0, 300.0, [0.1, 0.95, 0.1, 1.0]),
            ),
            (
                4,
                NodeData::Glass(Glass {
                    rect: Rect {
                        x: 12.0,
                        y: 12.0,
                        width: 200.0,
                        height: 276.0,
                    },
                    radii: [12.0; 4],
                    opacity: 1.0,
                    contrast: Contrast::None,
                    frost: 4,
                    fade: 0.0,
                    at_edge: [false; 4],
                    behind_window: true,
                }),
            ),
        ],
    );
    let shot = behind.session.screenshot();
    assert!(
        shot.pixel(205, 250).iter().all(|&c| c > 0xD0),
        "floating sidebar inset margin should stay opaque white: {:02x?}",
        shot.pixel(205, 250)
    );
    assert!(
        mixed(shot.pixel(400, 250)),
        "floating sidebar should blur desktop behind window: {:02x?}",
        shot.pixel(400, 250)
    );
    let near_page = shot.pixel(408, 250);
    assert!(
        near_page[1] < 0x50 && near_page[0] > 0x40 && near_page[2] > 0x40,
        "opaque green page bled into floating sidebar: {near_page:02x?}"
    );
    let on_page = shot.pixel(550, 250);
    assert!(
        on_page[1] > 0xD0 && on_page[0] < 0x40,
        "opaque right page did not stay opaque green: {on_page:02x?}"
    );
}

#[test]
fn attached_glass_edge_suppresses_refraction_while_free_edge_bends() {
    let behind = Behind::start();
    behind
        .session
        .change_settings(|desktop| desktop.shell_optics.clarity = 1.0);
    let mut painted = Painted::at_top_left(behind.session.connect(), (800, 500));
    let mut commit_pane = |at_edge: [bool; 4]| {
        painted.edit(&[
            Edit::Size {
                width: 800,
                height: 500,
            },
            Edit::Node {
                id: node_id(1),
                node: NodeData::Glass(Glass {
                    rect: Rect {
                        x: 385.0,
                        y: 150.0,
                        width: 300.0,
                        height: 200.0,
                    },
                    radii: [0.0; 4],
                    opacity: 1.0,
                    contrast: Contrast::None,
                    frost: 4,
                    fade: 0.0,
                    at_edge,
                    behind_window: false,
                }),
            },
            Edit::Root(Some(node_id(1))),
        ]);
        behind.session.settle();
    };

    commit_pane([false; 4]);
    let free_edge = behind.session.screenshot().pixel(386, 250);
    assert!(
        free_edge[2] > free_edge[0],
        "free left edge should bend inward to sample blue: {free_edge:02x?}"
    );

    commit_pane([false, false, false, true]);
    let attached_edge = behind.session.screenshot().pixel(386, 250);
    assert!(
        attached_edge[0] > attached_edge[2],
        "attached left edge should suppress inward refraction: {attached_edge:02x?}"
    );
}

#[test]
fn clear_optical_lens_keeps_canvas_sharp_with_optical_rim() {
    let session = Session::configured(|config| {
        config.output_size = Some(Size::from((800, 500)));
        config.desktop.glass = true;
    });
    let mut painted = Painted::at_top_left(session.connect(), (800, 500));
    let stripe_rgb = [0x14u8, 0x7A, 0xD8];
    let stripe = [
        f32::from(stripe_rgb[0]) / 255.0,
        f32::from(stripe_rgb[1]) / 255.0,
        f32::from(stripe_rgb[2]) / 255.0,
        1.0,
    ];
    let cases = [
        (Contrast::Light, [0.95, 0.95, 0.97, 1.0]),
        (Contrast::Dark, [0.11, 0.12, 0.14, 1.0]),
    ];
    for (contrast, ground) in cases {
        painted.edit(&[
            Edit::Size {
                width: 800,
                height: 500,
            },
            Edit::Node {
                id: node_id(1),
                node: NodeData::Group(meridian_canvas::Group::default()),
            },
            Edit::Node {
                id: node_id(2),
                node: rect_node(0.0, 0.0, 800.0, 500.0, ground),
            },
            Edit::Node {
                id: node_id(3),
                node: rect_node(100.0, 246.0, 600.0, 8.0, stripe),
            },
            Edit::Node {
                id: node_id(4),
                node: NodeData::Glass(Glass {
                    rect: Rect {
                        x: 340.0,
                        y: 226.0,
                        width: 120.0,
                        height: 48.0,
                    },
                    radii: [24.0; 4],
                    opacity: 1.0,
                    contrast,
                    frost: 0,
                    fade: 0.0,
                    at_edge: [false; 4],
                    behind_window: false,
                }),
            },
            Edit::Children {
                group: node_id(1),
                children: vec![node_id(2), node_id(3), node_id(4)],
            },
            Edit::Root(Some(node_id(1))),
        ]);
        session.settle();
        let shot = session.screenshot();
        let center = shot.pixel(400, 250);
        assert!(
            close_to(center, stripe_rgb),
            "{contrast:?} clear lens clouded sharp track stripe: {center:02x?}, expected {stripe_rgb:02x?}"
        );
        let rim = shot.pixel(400, 226);
        let rim_inner = shot.pixel(400, 227);
        let ground_px = shot.pixel(400, 238);
        match contrast {
            Contrast::Light => assert!(
                rim[1] < ground_px[1],
                "light clear lens outer edge should separate against bright ground: rim={rim:?}, ground={ground_px:?}"
            ),
            Contrast::Dark => assert!(
                rim[1].max(rim_inner[1]) > ground_px[1] + 12,
                "dark clear lens top rim should catch specular light: rim={rim:?}, inner={rim_inner:?}, ground={ground_px:?}"
            ),
            Contrast::None | Contrast::Adaptive | Contrast::Clear | Contrast::AdaptiveDark => {
                unreachable!()
            }
        }
    }
}

#[test]
fn clarity_range_preserves_vivid_hues_and_opens_crystal_transmission() {
    let session = Session::configured(|config| {
        config.output_size = Some(Size::from((800, 500)));
        config.desktop.glass = true;
    });
    let (_purple, window) = session.open_window(
        Solid::new("purple", 0x6C_28C8)
            .decorations(Decorations::Client)
            .size(800, 500),
    );
    session.move_window(window.id, 0, 0);
    let mut painted = Painted::at_top_left(session.connect(), (800, 500));
    pane(&mut painted, (250.0, 150.0), [30.0; 4], Contrast::Dark);

    session.change_settings(|desktop| desktop.shell_optics.clarity = 0.0);
    session.settle();
    let tinted = session.screenshot().pixel(400, 250);

    session.change_settings(|desktop| desktop.shell_optics.clarity = 0.5);
    session.settle();
    let balanced = session.screenshot().pixel(400, 250);

    session.change_settings(|desktop| desktop.shell_optics.clarity = 1.0);
    session.settle();
    let crystal = session.screenshot().pixel(400, 250);

    for (label, color) in [
        ("tinted", tinted),
        ("balanced", balanced),
        ("crystal", crystal),
    ] {
        assert!(
            color[2] > color[1].saturating_add(110) && color[0] > color[1].saturating_add(50),
            "{label} dark glass over vivid purple washed out: {color:02x?}"
        );
    }
    assert!(
        crystal[2] >= balanced[2] && balanced[2] >= tinted[2],
        "clarity range should increase luminous transmission: tinted={tinted:02x?}, balanced={balanced:02x?}, crystal={crystal:02x?}"
    );
}

#[test]
fn cross_polarity_glass_keeps_wcag_aa_across_clarity_and_opens_monotonically() {
    let cases = [
        ("teal", 0x0D_5661, Contrast::Light, [0x10u8, 0x12, 0x16]),
        ("black", 0x00_0000, Contrast::Light, [0x10u8, 0x12, 0x16]),
        ("white", 0xFF_FFFF, Contrast::Dark, [0xFFu8, 0xFF, 0xFF]),
    ];
    for (name, bg, contrast, ink) in cases {
        let session = Session::configured(|config| {
            config.output_size = Some(Size::from((800, 500)));
            config.desktop.glass = true;
        });
        let (_client, window) = session.open_window(
            Solid::new(name, bg)
                .decorations(Decorations::Client)
                .size(800, 500),
        );
        session.move_window(window.id, 0, 0);
        let mut painted = Painted::at_top_left(session.connect(), (800, 500));
        pane(&mut painted, (250.0, 150.0), [30.0; 4], contrast);

        let mut samples = Vec::new();
        for clarity in [0.0, 0.5, 1.0] {
            session.change_settings(|desktop| desktop.shell_optics.clarity = clarity);
            session.settle();
            let px = session.screenshot().pixel(400, 250);
            let cr = meridian_accent::contrast_ratio(
                ink.map(|ch| f32::from(ch) / 255.0),
                px.map(|ch| f32::from(ch) / 255.0),
            );
            assert!(
                cr >= 4.5,
                "{name} under {contrast:?} at clarity={clarity} failed WCAG AA: {px:02x?} ({cr:.2}:1)"
            );
            samples.push(px);
        }
        let [frosted, balanced, crystal] = [samples[0], samples[1], samples[2]];
        match contrast {
            Contrast::Light => assert!(
                luminance(crystal) + 0.04 < luminance(balanced)
                    && luminance(balanced) < luminance(frosted),
                "{name}: light glass should open monotonically toward crystal while keeping AA: {frosted:02x?} -> {balanced:02x?} -> {crystal:02x?}"
            ),
            Contrast::Dark => assert!(
                luminance(crystal) > luminance(balanced) + 0.04
                    && luminance(balanced) > luminance(frosted),
                "{name}: dark glass should open monotonically toward crystal while keeping AA: {frosted:02x?} -> {balanced:02x?} -> {crystal:02x?}"
            ),
            Contrast::None | Contrast::Adaptive | Contrast::Clear | Contrast::AdaptiveDark => {
                unreachable!()
            }
        }
    }
}

fn render_docked_header_pair(
    name: &str,
    radius: u32,
    scale: f64,
) -> (meridian::control::Image, meridian::control::Image) {
    let session = Session::configured(|config| {
        config.output_size = Some(Size::from((1400, 900)));
        config.desktop.glass = true;
    });
    if (scale - 1.0).abs() > f64::EPSILON {
        let output = displays::list(session.connect())[0].name.clone();
        let outcome = displays::configure(
            session.connect(),
            &output,
            &displays::Ask {
                scale: Some(scale),
                ..displays::Ask::default()
            },
            false,
        );
        assert_eq!(outcome, displays::Outcome::Succeeded);
        session.settle();
    }
    let (_bg_client, bg) = session.open_window(
        Solid::new("teal-bg", 0x0D_5661)
            .decorations(Decorations::Client)
            .size(1400, 900),
    );
    session.move_window(bg.id, 0, 0);

    let mut window = Painted::window(session.connect(), name, radius);
    window.edit(&[
        Edit::Size {
            width: 500,
            height: 300,
        },
        Edit::Node {
            id: node_id(1),
            node: NodeData::Group(meridian_canvas::Group::default()),
        },
        Edit::Node {
            id: node_id(2),
            node: rect_node(0.0, 0.0, 500.0, 300.0, [0.96, 0.97, 0.97, 1.0]),
        },
        Edit::Children {
            group: node_id(1),
            children: vec![node_id(2)],
        },
        Edit::Root(Some(node_id(1))),
    ]);
    let info = session
        .windows()
        .into_iter()
        .find(|w| w.app_id == name)
        .unwrap();
    session.move_window(info.id, 150, 100);
    session.settle();
    let solid_shot = session.screenshot();

    window.edit(&[
        Edit::Node {
            id: node_id(3),
            node: NodeData::Glass(Glass {
                rect: Rect {
                    x: 0.0,
                    y: 0.0,
                    width: 500.0,
                    height: 56.0,
                },
                radii: [0.0; 4],
                opacity: 1.0,
                contrast: Contrast::Light,
                frost: 3,
                fade: 0.0,
                at_edge: [true, true, false, true],
                behind_window: false,
            }),
        },
        Edit::Children {
            group: node_id(1),
            children: vec![node_id(2), node_id(3)],
        },
    ]);
    session.settle();
    (solid_shot, session.screenshot())
}

fn assert_docked_header_corners(name: &str, radius: u32, scale: f64) {
    let (solid_shot, glass_shot) = render_docked_header_pair(name, radius, scale);
    let to_px = |logical: i32| (f64::from(logical) * scale).round() as i32;
    let (wx, wy) = (to_px(150), to_px(100));
    let flat_header = glass_shot.pixel(wx + to_px(250), wy + to_px(24));
    for (dx, dy) in [(480, 20), (476, 16), (484, 28), (470, 12)] {
        let corner_px = glass_shot.pixel(wx + to_px(dx), wy + to_px(dy));
        let solid_px = solid_shot.pixel(wx + to_px(dx), wy + to_px(dy));
        if solid_px[0] > 0xD0 {
            assert!(
                corner_px[0].abs_diff(flat_header[0]) <= 12
                    && corner_px[1].abs_diff(flat_header[1]) <= 12
                    && corner_px[2].abs_diff(flat_header[2]) <= 12,
                "{name} header corner bruised at ({dx},{dy}): got {corner_px:?}, flat={flat_header:?}"
            );
        }
    }

    let mut mismatched = 0usize;
    let mut worst = 0u8;
    for py in wy..wy + to_px(50) {
        for px in wx + to_px(450)..wx + to_px(500) {
            let s = solid_shot.pixel(px, py);
            let g = glass_shot.pixel(px, py);
            if s[0] <= 18 {
                let diff = s[0]
                    .abs_diff(g[0])
                    .max(s[1].abs_diff(g[1]))
                    .max(s[2].abs_diff(g[2]));
                if diff > 6 {
                    mismatched += 1;
                    worst = worst.max(diff);
                }
            }
        }
    }
    assert_eq!(
        mismatched, 0,
        "{name} docked header protruded past window superellipse corner ({mismatched} pixels, max diff {worst})"
    );
}

#[test]
fn docked_scrolled_header_matches_window_corners_without_wallpaper_corner_bruise() {
    for (name, radius, scale) in [
        ("large-1x", 24u32, 1.0f64),
        ("largest-1x", 32u32, 1.0f64),
        ("largest-175x", 32u32, 1.75f64),
    ] {
        assert_docked_header_corners(name, radius, scale);
    }
}

fn toolbar_pill_node(x: f32) -> NodeData {
    NodeData::Glass(Glass {
        rect: Rect {
            x,
            y: 14.0,
            width: 36.0,
            height: 36.0,
        },
        radii: [18.0; 4],
        opacity: 1.0,
        contrast: Contrast::Light,
        frost: 3,
        fade: 0.0,
        at_edge: [false; 4],
        behind_window: false,
    })
}

fn open_sibling_toolbar_window(session: &Session) -> Painted {
    let mut window = Painted::window(session.connect(), "coalesced-toolbar", 24);
    let nodes = [
        (1, NodeData::Group(meridian_canvas::Group::default())),
        (2, rect_node(0.0, 0.0, 500.0, 32.0, [0.90, 0.10, 0.10, 1.0])),
        (
            3,
            rect_node(0.0, 32.0, 500.0, 268.0, [0.10, 0.20, 0.90, 1.0]),
        ),
        (4, toolbar_pill_node(340.0)),
        (
            5,
            rect_node(352.0, 26.0, 12.0, 12.0, [0.95, 0.90, 0.05, 1.0]),
        ),
        (6, toolbar_pill_node(384.0)),
        (
            7,
            rect_node(396.0, 26.0, 12.0, 12.0, [0.05, 0.90, 0.10, 1.0]),
        ),
        (8, toolbar_pill_node(428.0)),
        (
            9,
            rect_node(440.0, 26.0, 12.0, 12.0, [0.05, 0.85, 0.85, 1.0]),
        ),
    ];
    let mut edits = vec![Edit::Size {
        width: 500,
        height: 300,
    }];
    for (id, node) in nodes {
        edits.push(Edit::Node {
            id: node_id(id),
            node,
        });
    }
    edits.push(Edit::Children {
        group: node_id(1),
        children: (2..=9).map(node_id).collect(),
    });
    edits.push(Edit::Root(Some(node_id(1))));
    window.edit(&edits);
    let info = session
        .windows()
        .into_iter()
        .find(|w| w.app_id == "coalesced-toolbar")
        .unwrap();
    session.move_window(info.id, 100, 80);
    session.settle();
    window
}

#[test]
fn sibling_toolbar_glass_pills_preserve_glyphs_gaps_and_overlapping_popover_blur() {
    let session = Session::configured(|config| {
        config.output_size = Some(Size::from((800, 500)));
        config.desktop.glass = true;
    });
    let mut window = open_sibling_toolbar_window(&session);

    let shot = session.screenshot();
    let glyph1 = shot.pixel(100 + 358, 80 + 32);
    let glyph2 = shot.pixel(100 + 402, 80 + 32);
    let glyph3 = shot.pixel(100 + 446, 80 + 32);
    assert!(
        glyph1[0] > 0xC0 && glyph1[1] > 0xC0 && glyph1[2] < 0x30,
        "pill 1 yellow glyph missing or buried: {glyph1:02x?}"
    );
    assert!(
        glyph2[1] > 0xC0 && glyph2[0] < 0x30 && glyph2[2] < 0x30,
        "pill 2 green glyph missing or buried: {glyph2:02x?}"
    );
    assert!(
        glyph3[1] > 0xB0 && glyph3[2] > 0xB0 && glyph3[0] < 0x30,
        "pill 3 cyan glyph missing or buried: {glyph3:02x?}"
    );
    for (label, x) in [("pill1", 347), ("pill2", 391), ("pill3", 435)] {
        let px = shot.pixel(100 + x, 80 + 32);
        assert!(
            px[0] > 0x70 && px[2] > 0x70,
            "{label} glass did not blur red/blue seam together: {px:02x?}"
        );
    }
    let gap_top = shot.pixel(100 + 380, 80 + 24);
    let gap_bot = shot.pixel(100 + 380, 80 + 40);
    assert!(
        gap_top[0] > 0xC0 && gap_top[2] < 0x30,
        "gap above seam must stay crisp red: {gap_top:02x?}"
    );
    assert!(
        gap_bot[2] > 0xC0 && gap_bot[0] < 0x30,
        "gap below seam must stay crisp blue: {gap_bot:02x?}"
    );

    window.edit(&[
        Edit::Node {
            id: node_id(10),
            node: NodeData::Glass(Glass {
                rect: Rect {
                    x: 374.0,
                    y: 10.0,
                    width: 100.0,
                    height: 110.0,
                },
                radii: [12.0; 4],
                opacity: 1.0,
                contrast: Contrast::Dark,
                frost: 3,
                fade: 0.0,
                at_edge: [false; 4],
                behind_window: false,
            }),
        },
        Edit::Children {
            group: node_id(1),
            children: (2..=10).map(node_id).collect(),
        },
    ]);
    session.settle();
    let pop_shot = session.screenshot();
    let under_pop = pop_shot.pixel(100 + 402, 80 + 32);
    assert!(
        under_pop[1] < glyph2[1].saturating_sub(0x40),
        "overlapping dark popover must blur and darken pill 2 beneath it: before={glyph2:02x?}, after={under_pop:02x?}"
    );
    assert_eq!(pop_shot.pixel(100 + 358, 80 + 32), glyph1);
}

fn striped_bevel_scene(contrast: Contrast) -> (Vec<Edit>, NodeId) {
    let palette: [[f32; 4]; 6] = [
        [0.09, 0.44, 0.96, 1.0],
        [0.98, 0.36, 0.16, 1.0],
        [0.08, 0.74, 0.42, 1.0],
        [0.99, 0.82, 0.14, 1.0],
        [0.86, 0.20, 0.72, 1.0],
        [0.96, 0.97, 0.99, 1.0],
    ];
    let mut edits = vec![
        Edit::Size {
            width: 800,
            height: 500,
        },
        Edit::Node {
            id: node_id(1),
            node: NodeData::Group(meridian_canvas::Group::default()),
        },
        Edit::Node {
            id: node_id(2),
            node: rect_node(0.0, 0.0, 800.0, 500.0, [0.07, 0.09, 0.15, 1.0]),
        },
    ];
    let mut children = vec![node_id(2)];
    let mut next_id = 3u32;
    for i in 0..40 {
        let x = 100.0 + i as f32 * 14.0;
        let color = if i % 2 == 0 {
            palette[(i / 2) % palette.len()]
        } else {
            [0.06, 0.07, 0.11, 1.0]
        };
        edits.push(Edit::Node {
            id: node_id(next_id),
            node: rect_node(x, 40.0, 14.0, 420.0, color),
        });
        children.push(node_id(next_id));
        next_id += 1;
    }
    for (row, &color) in palette.iter().enumerate() {
        let y = 78.0 + row as f32 * 56.0;
        edits.push(Edit::Node {
            id: node_id(next_id),
            node: NodeData::Rectangle(meridian_canvas::Rectangle {
                rect: Rect {
                    x: 152.0,
                    y,
                    width: 48.0,
                    height: 44.0,
                },
                radii: [12.0; 4],
                color,
                bottom: None,
                border: None,
            }),
        });
        children.push(node_id(next_id));
        next_id += 1;
    }
    let glass_id = node_id(next_id);
    children.push(glass_id);
    edits.push(Edit::Node {
        id: glass_id,
        node: bevel_test_glass(contrast),
    });
    edits.push(Edit::Children {
        group: node_id(1),
        children,
    });
    edits.push(Edit::Root(Some(node_id(1))));
    (edits, glass_id)
}

fn bevel_test_glass(contrast: Contrast) -> NodeData {
    NodeData::Glass(Glass {
        rect: Rect {
            x: 180.0,
            y: 110.0,
            width: 440.0,
            height: 280.0,
        },
        radii: [36.0; 4],
        opacity: 1.0,
        contrast,
        frost: 4,
        fade: 0.0,
        at_edge: [false; 4],
        behind_window: false,
    })
}

fn row_sharpness(shot: &meridian::control::Image, y: i32) -> (u64, u32) {
    let mut energy = 0u64;
    let mut peak = 0u32;
    for x in 260..540 {
        let a = shot.pixel(x, y);
        let b = shot.pixel(x + 1, y);
        let diff = u32::from(a[0].abs_diff(b[0]))
            + u32::from(a[1].abs_diff(b[1]))
            + u32::from(a[2].abs_diff(b[2]));
        energy += u64::from(diff) * u64::from(diff);
        peak = peak.max(diff);
    }
    (energy, peak)
}

fn capture_shell_optics(session: &Session, clarity: f64) -> meridian::control::Image {
    session.change_settings(|desktop| {
        desktop.shell_optics.clarity = clarity;
    });
    session.settle();
    session.screenshot()
}

fn max_seam_step(shot: &meridian::control::Image, y: i32) -> u8 {
    let mut max_step = 0u8;
    for x in 260..540 {
        let above = shot.pixel(x, y - 1);
        let at = shot.pixel(x, y);
        let below = shot.pixel(x, y + 1);
        for ch in 0..3 {
            max_step = max_step
                .max(above[ch].abs_diff(at[ch]))
                .max(at[ch].abs_diff(below[ch]));
        }
    }
    max_step
}

#[test]
fn blown_glass_bevel_preserves_clarity_and_rim_without_interior_seam() {
    let session = Session::configured(|config| {
        config.output_size = Some(Size::from((800, 500)));
        config.desktop.glass = true;
    });
    let mut painted = Painted::at_top_left(session.connect(), (800, 500));
    let (edits, glass_id) = striped_bevel_scene(Contrast::Dark);
    painted.edit(&edits);

    for (mode, contrast) in [("dark", Contrast::Dark), ("light", Contrast::Light)] {
        painted.edit(&[Edit::Node {
            id: glass_id,
            node: bevel_test_glass(contrast),
        }]);
        let frosted = capture_shell_optics(&session, 0.0);
        let refracted = capture_shell_optics(&session, 0.5);
        let (_, bevel_peak) = row_sharpness(&refracted, 113);
        let (interior_energy, interior_peak) = row_sharpness(&refracted, 220);
        let seam_max_step = max_seam_step(&refracted, 130);
        assert!(
            seam_max_step <= 4,
            "{mode}: seam jump across depth == bezel boundary: max vertical step {seam_max_step}"
        );
        assert!(
            bevel_peak <= interior_peak + 10,
            "{mode}: default clarity 0.5 bevel must stay single-texture without sharp stripe ghosting: bevel peak {bevel_peak}, interior peak {interior_peak}"
        );

        let clear = capture_shell_optics(&session, 0.80);
        let clear_interior = row_sharpness(&clear, 220);
        let crystal = capture_shell_optics(&session, 1.0);
        let crystal_interior = row_sharpness(&crystal, 220);
        assert!(
            clear_interior.0 > interior_energy && crystal_interior.0 > clear_interior.0,
            "{mode}: higher clarity must reveal crisper stripe detail smoothly: c50={interior_energy}, c80={}, c100={}",
            clear_interior.0,
            crystal_interior.0
        );
        let crystal_seam_step = max_seam_step(&crystal, 138);
        assert!(
            crystal_seam_step <= 4,
            "{mode}: crystal clarity=1.0 seam jump across depth == bezel boundary: max step {crystal_seam_step}"
        );
        if contrast == Contrast::Dark {
            let top_rim_sum = |shot: &meridian::control::Image| -> u16 {
                (110..=112)
                    .map(|y| {
                        let px = shot.pixel(400, y);
                        u16::from(px[0]) + u16::from(px[1]) + u16::from(px[2])
                    })
                    .max()
                    .unwrap_or(0)
            };
            assert!(
                top_rim_sum(&crystal) > top_rim_sum(&frosted) + 80,
                "{mode}: clarity=1.0 crystal rim should shine brighter than calm clarity=0.0: crystal={}, frosted={}",
                top_rim_sum(&crystal),
                top_rim_sum(&frosted)
            );
        }
    }
}

#[test]
fn shell_and_app_optics_control_layer_surfaces_and_app_windows_independently() {
    let session = Session::configured(|config| {
        config.output_size = Some(Size::from((800, 500)));
        config.desktop.glass = true;
    });
    let (_white_client, white) = session.open_window(
        Solid::new("white", 0xFF_FFFF)
            .decorations(Decorations::Client)
            .size(800, 500),
    );
    session.move_window(white.id, 0, 0);

    let dark_glass = |x: f32, y: f32, width: f32, height: f32, r: f32| {
        NodeData::Glass(Glass {
            rect: Rect {
                x,
                y,
                width,
                height,
            },
            radii: [r; 4],
            opacity: 1.0,
            contrast: Contrast::Dark,
            frost: 4,
            fade: 0.0,
            at_edge: [false; 4],
            behind_window: false,
        })
    };

    // Shell layer surface on left half.
    let mut shell_layer = Painted::at_top_left(session.connect(), (800, 500));
    shell_layer.edit(&[
        Edit::Size {
            width: 800,
            height: 500,
        },
        Edit::Node {
            id: node_id(1),
            node: dark_glass(40.0, 120.0, 260.0, 220.0, 24.0),
        },
        Edit::Root(Some(node_id(1))),
    ]);

    // App toplevel window on right half with white floor and dark glass pane.
    let mut app_win = Painted::window(session.connect(), "app-optics-test", 20);
    app_win.edit(&[
        Edit::Size {
            width: 300,
            height: 240,
        },
        Edit::Node {
            id: node_id(1),
            node: NodeData::Group(meridian_canvas::Group::default()),
        },
        Edit::Node {
            id: node_id(2),
            node: rect_node(0.0, 0.0, 300.0, 240.0, [1.0, 1.0, 1.0, 1.0]),
        },
        Edit::Node {
            id: node_id(3),
            node: dark_glass(20.0, 20.0, 260.0, 200.0, 20.0),
        },
        Edit::Children {
            group: node_id(1),
            children: vec![node_id(2), node_id(3)],
        },
        Edit::Root(Some(node_id(1))),
    ]);
    let app_info = session
        .windows()
        .into_iter()
        .find(|w| w.app_id == "app-optics-test")
        .unwrap();
    session.move_window(app_info.id, 440, 120);

    // Shell crystal clear (1.0), App frosted (0.0).
    session.change_settings(|desktop| {
        desktop.shell_optics.clarity = 1.0;
        desktop.app_optics.clarity = 0.0;
    });
    session.settle();
    let shot_a = session.screenshot();
    let shell_clear = shot_a.pixel(170, 230);
    let app_frosted = shot_a.pixel(590, 240);
    assert!(
        luminance(shell_clear) > luminance(app_frosted) + 0.08,
        "shell clarity=1.0 should transmit brighter than app clarity=0.0: shell={shell_clear:02x?}, app={app_frosted:02x?}"
    );

    // Swap: Shell frosted (0.0), App crystal clear (1.0).
    session.change_settings(|desktop| {
        desktop.shell_optics.clarity = 0.0;
        desktop.app_optics.clarity = 1.0;
    });
    session.settle();
    let shot_b = session.screenshot();
    let shell_frosted = shot_b.pixel(170, 230);
    let app_clear = shot_b.pixel(590, 240);
    assert!(
        luminance(app_clear) > luminance(shell_frosted) + 0.08,
        "app clarity=1.0 should transmit brighter than shell clarity=0.0: shell={shell_frosted:02x?}, app={app_clear:02x?}"
    );
    assert!(
        shell_clear[0].abs_diff(app_clear[0]) <= 2
            && shell_frosted[0].abs_diff(app_frosted[0]) <= 2,
        "shell and app scopes should match at equal clarity: clear=({shell_clear:02x?}, {app_clear:02x?}), frosted=({shell_frosted:02x?}, {app_frosted:02x?})"
    );
    drop((shell_layer, app_win));
}

#[test]
fn window_snapshot_alone_skips_behind_window_sidebar_keeping_solid_opaque_fill() {
    use meridian::control::Shot;

    let behind = Behind::start();
    let _window = sidebar_window(
        &behind,
        "sidebar-snapshot",
        vec![
            // Opaque dark window background floor across the entire window.
            (
                2,
                rect_node(0.0, 0.0, 500.0, 300.0, [0.12, 0.14, 0.18, 1.0]),
            ),
            // behind_window glass pane behind the 82% sidebar fill.
            (
                3,
                NodeData::Glass(Glass {
                    rect: Rect {
                        x: 0.0,
                        y: 0.0,
                        width: 220.0,
                        height: 300.0,
                    },
                    radii: [0.0; 4],
                    opacity: 1.0,
                    contrast: Contrast::None,
                    frost: 4,
                    fade: 0.0,
                    at_edge: [true; 4],
                    behind_window: true,
                }),
            ),
            // 82% translucent sidebar fill over the glass pane.
            (
                4,
                rect_node(0.0, 0.0, 220.0, 300.0, [0.16, 0.18, 0.22, 0.82]),
            ),
            // Bright red/blue split inside the right page with an intra-window glass pill over it.
            (
                5,
                rect_node(220.0, 0.0, 140.0, 300.0, [0.90, 0.10, 0.10, 1.0]),
            ),
            (
                6,
                rect_node(360.0, 0.0, 140.0, 300.0, [0.10, 0.20, 0.90, 1.0]),
            ),
            (
                7,
                NodeData::Glass(Glass {
                    rect: Rect {
                        x: 310.0,
                        y: 100.0,
                        width: 100.0,
                        height: 100.0,
                    },
                    radii: [16.0; 4],
                    opacity: 1.0,
                    contrast: Contrast::None,
                    frost: 4,
                    fade: 0.0,
                    at_edge: [false; 4],
                    behind_window: false,
                }),
            ),
        ],
    );
    let info = behind
        .session
        .windows()
        .into_iter()
        .find(|w| w.app_id == "sidebar-snapshot")
        .unwrap();

    // Live rendering blurs red/blue desktop behind the sidebar.
    let live = behind.session.screenshot();
    assert!(
        live.pixel(280, 250)[0] > live.pixel(280, 250)[2],
        "live behind_window sidebar over red desktop should pick up red tint: {:02x?}",
        live.pixel(280, 250)
    );

    // Snapshot::alone (used for minimize/unminimize Lamp and window screenshots)
    // must skip behind_window glass so the sidebar stays 100% opaque over the floor.
    let alone = behind.session.shot(Shot::WindowAlone(info.id));
    let margin_x = (alone.width.cast_signed() - 500) / 2;
    let margin_y = (alone.height.cast_signed() - 300) / 2;
    let sidebar_x = (margin_x + 110) as usize;
    let sidebar_y = (margin_y + 150) as usize;
    let at = (sidebar_y * alone.width as usize + sidebar_x) * 4;
    let sidebar_rgba = &alone.pixels[at..at + 4];
    assert_eq!(
        sidebar_rgba[3], 255,
        "Snapshot::alone sidebar must remain 100% opaque (no behind_window transparency glitch): {sidebar_rgba:?}"
    );
    assert!(
        sidebar_rgba[0] < 60 && sidebar_rgba[1] < 65 && sidebar_rgba[2] < 80,
        "Snapshot::alone sidebar should show solid dark floor + fill, not warped red/blue: {sidebar_rgba:?}"
    );

    // Intra-window glass pill in the same Snapshot::alone must still blur internal red/blue content.
    let seam_rgb = alone.pixel(margin_x + 360, margin_y + 150);
    assert!(
        seam_rgb[0] > 0x50 && seam_rgb[2] > 0x50,
        "Snapshot::alone must preserve intra-window glass blur over internal content: {seam_rgb:02x?}"
    );
}

#[test]
fn window_snapshot_alone_respects_disabled_glass_and_active_only_filter() {
    use meridian::control::Shot;

    let behind = Behind::start();
    let _window = sidebar_window(
        &behind,
        "alone-glass-parity",
        vec![
            (
                2,
                rect_node(0.0, 0.0, 500.0, 300.0, [0.12, 0.14, 0.18, 1.0]),
            ),
            (
                3,
                rect_node(220.0, 0.0, 140.0, 300.0, [0.90, 0.10, 0.10, 1.0]),
            ),
            (
                4,
                rect_node(360.0, 0.0, 140.0, 300.0, [0.10, 0.20, 0.90, 1.0]),
            ),
            (
                5,
                NodeData::Glass(Glass {
                    rect: Rect {
                        x: 310.0,
                        y: 100.0,
                        width: 100.0,
                        height: 100.0,
                    },
                    radii: [16.0; 4],
                    opacity: 1.0,
                    contrast: Contrast::None,
                    frost: 4,
                    fade: 0.0,
                    at_edge: [false; 4],
                    behind_window: false,
                }),
            ),
        ],
    );
    let info = behind
        .session
        .windows()
        .into_iter()
        .find(|w| w.app_id == "alone-glass-parity")
        .unwrap();

    // When desktop glass is disabled, Shot::WindowAlone paints the opaque theme fallback.
    let expected_fallback = support::sidebar_fallback_rgb();
    behind.session.change_settings(|desktop| {
        desktop.glass = false;
    });
    behind.session.settle();
    let off = behind.session.shot(Shot::WindowAlone(info.id));
    let off_left = (off.width.cast_signed() - 500) / 2;
    let off_top = (off.height.cast_signed() - 300) / 2;
    let off_red = off.pixel(off_left + 356, off_top + 150);
    let off_blue = off.pixel(off_left + 364, off_top + 150);
    assert!(
        close_to(off_red, expected_fallback) && close_to(off_blue, expected_fallback),
        "WindowAlone with desktop.glass=false must paint opaque fallback {expected_fallback:02x?}: left={off_red:02x?}, right={off_blue:02x?}"
    );

    // When glass_apps_active_only is enabled and another window is focused,
    // Shot::WindowAlone on the unfocused window must also paint the opaque theme fallback.
    let (_other_client, other) = behind
        .session
        .open_window(Solid::new("other", 0x202020).size(120, 120));
    behind.session.change_settings(|desktop| {
        desktop.glass = true;
        desktop.glass_apps_active_only = true;
    });
    behind.session.focus(other.id);
    behind.session.settle();
    let inactive = behind.session.shot(Shot::WindowAlone(info.id));
    let inactive_left = (inactive.width.cast_signed() - 500) / 2;
    let inactive_top = (inactive.height.cast_signed() - 300) / 2;
    let inactive_red = inactive.pixel(inactive_left + 356, inactive_top + 150);
    let inactive_blue = inactive.pixel(inactive_left + 364, inactive_top + 150);
    assert!(
        close_to(inactive_red, expected_fallback) && close_to(inactive_blue, expected_fallback),
        "WindowAlone on unfocused window with glass_apps_active_only must paint opaque fallback {expected_fallback:02x?}: left={inactive_red:02x?}, right={inactive_blue:02x?}"
    );
}

#[test]
fn unminimizing_behind_window_sidebar_fades_smoothly_from_solid_to_frosted() {
    use meridian::settings::{Animations, MinimizeEffect};

    let session = Session::configured(|config| {
        config.output_size = Some(Size::from((800, 500)));
        config.desktop.glass = true;
        config.desktop.animations = Animations {
            enabled: true,
            speed: 0.25,
            minimize: MinimizeEffect::Scale,
            reduced: false,
            ..Animations::default()
        };
    });
    let (_bg_client, bg) = session.open_window(
        Solid::new("bright-red", 0xFF_0000)
            .decorations(Decorations::Client)
            .size(800, 500),
    );
    session.move_window(bg.id, 0, 0);

    let mut win = Painted::window(session.connect(), "sidebar-unminimize", 0);
    win.edit(&[
        Edit::Size {
            width: 500,
            height: 300,
        },
        Edit::Node {
            id: node_id(1),
            node: NodeData::Group(meridian_canvas::Group::default()),
        },
        Edit::Node {
            id: node_id(2),
            node: rect_node(0.0, 0.0, 500.0, 300.0, [0.05, 0.08, 0.14, 1.0]),
        },
        Edit::Node {
            id: node_id(3),
            node: NodeData::Glass(Glass {
                rect: Rect {
                    x: 0.0,
                    y: 0.0,
                    width: 220.0,
                    height: 300.0,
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
            node: rect_node(0.0, 0.0, 220.0, 300.0, [0.10, 0.12, 0.16, 0.50]),
        },
        Edit::Children {
            group: node_id(1),
            children: vec![node_id(2), node_id(3), node_id(4)],
        },
        Edit::Root(Some(node_id(1))),
    ]);
    let info = session
        .windows()
        .into_iter()
        .find(|w| w.app_id == "sidebar-unminimize")
        .unwrap();
    session.move_window(info.id, 150, 100);
    session.settle();

    // Settled live sidebar over bright red desktop carries strong red bleed through 50% fill.
    let live_red = session.screenshot().pixel(260, 250)[0];
    assert!(
        live_red > 110,
        "settled behind_window sidebar should show red desktop bleed: {live_red}"
    );

    // Minimize, settle, then unminimize and verify sidebar finishes cleanly at live frosted state.
    session.minimize(info.id, Switch::On);
    session.settle();
    session.minimize(info.id, Switch::Off);
    // Re-minimize mid-fade and unminimize again to ensure clean cancellation and recovery.
    std::thread::sleep(std::time::Duration::from_millis(40));
    session.minimize(info.id, Switch::On);
    session.settle();
    session.minimize(info.id, Switch::Off);
    session.settle();
    let recovered = session.screenshot().pixel(260, 250);
    assert!(
        recovered[0].abs_diff(live_red) <= 4,
        "re-unminimized behind_window sidebar did not recover live frosted glass: got {recovered:?}, expected red~{live_red}"
    );
    drop(win);
}

#[test]
fn disabling_glass_skips_client_blur_and_releases_backdrops_immediately() {
    let behind = Behind::start();
    let _glass = behind.glass_at(300, Contrast::None);
    let with_glass = behind.session.screenshot();
    assert!(
        mixed(with_glass.pixel(398, 250)),
        "expected blur while desktop.glass is enabled: {:02x?}",
        with_glass.pixel(398, 250)
    );

    behind
        .session
        .change_settings(|desktop| desktop.glass = false);
    behind.session.settle();
    let expected_fallback = support::sidebar_fallback_rgb();
    let without_glass = behind.session.screenshot();
    assert!(
        close_to(without_glass.pixel(398, 250), expected_fallback)
            && close_to(without_glass.pixel(403, 250), expected_fallback),
        "client glass pane must paint opaque fallback {expected_fallback:02x?} when desktop.glass is off: left={:02x?}, right={:02x?}",
        without_glass.pixel(398, 250),
        without_glass.pixel(403, 250)
    );
    assert_eq!(
        without_glass.pixel(398, 100),
        with_glass.pixel(398, 100),
        "left background outside the glass pane must stay unchanged when desktop.glass is off"
    );
    assert!(
        close_to(without_glass.pixel(403, 100), rgb(BLUE)),
        "right background outside the glass pane must stay sharp blue when desktop.glass is off: {:02x?}",
        without_glass.pixel(403, 100)
    );
}

fn open_split_glass_window(
    session: &Session,
    name: &str,
) -> (Painted, meridian::control::WindowInfo) {
    let mut win = Painted::window(session.connect(), name, 12);
    let nid = |n: u32| NodeId(NonZeroU32::new(n).unwrap());
    let half = |x: f32, color: [f32; 4]| {
        NodeData::Rectangle(meridian_canvas::Rectangle {
            rect: Rect {
                x,
                y: 0.0,
                width: 150.0,
                height: 240.0,
            },
            radii: [0.0; 4],
            color,
            bottom: None,
            border: None,
        })
    };
    win.edit(&[
        Edit::Size {
            width: 300,
            height: 240,
        },
        Edit::Node {
            id: nid(1),
            node: NodeData::Group(meridian_canvas::Group::default()),
        },
        Edit::Node {
            id: nid(2),
            node: half(0.0, [0.95, 0.05, 0.05, 1.0]),
        },
        Edit::Node {
            id: nid(3),
            node: half(150.0, [0.05, 0.15, 0.95, 1.0]),
        },
        Edit::Node {
            id: nid(4),
            node: NodeData::Glass(Glass {
                rect: Rect {
                    x: 40.0,
                    y: 40.0,
                    width: 220.0,
                    height: 160.0,
                },
                radii: [12.0; 4],
                opacity: 1.0,
                contrast: Contrast::None,
                frost: 4,
                fade: 0.0,
                at_edge: [false; 4],
                behind_window: false,
            }),
        },
        Edit::Children {
            group: nid(1),
            children: vec![nid(2), nid(3), nid(4)],
        },
        Edit::Root(Some(nid(1))),
    ]);
    let info = session.wait_window(name);
    (win, info)
}

#[test]
fn glass_apps_active_only_suppresses_unfocused_window_glass() {
    let session = Session::configured(|config| {
        config.desktop.glass = true;
        config.desktop.glass_apps = true;
        config.desktop.glass_apps_active_only = true;
        config.desktop.look.wallpaper.primary = [0.95, 0.05, 0.05, 1.0];
    });

    let (_left_win, left_info) = open_split_glass_window(&session, "glass-left");
    session.move_window(left_info.id, 60, 120);
    let (_right_win, right_info) = open_split_glass_window(&session, "glass-right");
    session.move_window(right_info.id, 520, 120);
    session.settle();

    // Right window is focused: its glass blurs the red/blue seam at x=520+150=670,
    // while left window is unfocused and paints the opaque theme fallback.
    let expected_fallback = support::sidebar_fallback_rgb();
    let shot_right = session.screenshot();
    assert!(
        mixed(shot_right.pixel(668, 240))
            && !close_to(shot_right.pixel(668, 240), expected_fallback),
        "focused app window must render live frosted glass: {:02x?}",
        shot_right.pixel(668, 240)
    );
    assert!(
        close_to(shot_right.pixel(208, 240), expected_fallback)
            && close_to(shot_right.pixel(212, 240), expected_fallback),
        "unfocused app window must paint opaque fallback {expected_fallback:02x?} when apps_active_only is on: left={:02x?}, right={:02x?}",
        shot_right.pixel(208, 240),
        shot_right.pixel(212, 240)
    );

    // Switching focus to left immediately swaps live glass and opaque fallback.
    session.focus(left_info.id);
    session.settle();
    let shot_left = session.screenshot();
    assert!(
        mixed(shot_left.pixel(208, 240)) && !close_to(shot_left.pixel(208, 240), expected_fallback),
        "newly focused app window must render live frosted glass: {:02x?}",
        shot_left.pixel(208, 240)
    );
    assert!(
        close_to(shot_left.pixel(668, 240), expected_fallback)
            && close_to(shot_left.pixel(672, 240), expected_fallback),
        "newly unfocused app window must paint opaque fallback {expected_fallback:02x?} immediately: left={:02x?}, right={:02x?}",
        shot_left.pixel(668, 240),
        shot_left.pixel(672, 240)
    );
}

fn open_lamp_sidebar_window(session: &Session) -> (Painted, WindowInfo) {
    let mut win = Painted::window(session.connect(), "lamp-sidebar", 0);
    win.edit(&[
        Edit::Size {
            width: 480,
            height: 280,
        },
        Edit::Node {
            id: node_id(1),
            node: NodeData::Group(meridian_canvas::Group::default()),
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
    let info = session.wait_window("lamp-sidebar");
    (win, info)
}

fn capture_mid_bend_frame(session: &Session) -> meridian::control::Image {
    use std::time::{Duration, Instant};

    let deadline = Instant::now() + Duration::from_secs(4);
    loop {
        assert!(Instant::now() < deadline, "never captured mid-bend frame");
        let shot = session.screenshot();
        let green_count = |y: i32| {
            (260..760)
                .filter(|&x| {
                    let px = shot.pixel(x, y);
                    px[1] > 180 && px[0] < 60 && px[2] < 80
                })
                .count()
        };
        if green_count(70) > 200 && green_count(300) > 0 && green_count(300) < 180 {
            return shot;
        }
    }
}

#[test]
fn magic_lamp_glazed_snapshot_keeps_blurred_behind_window_sidebar_without_opaque_leak() {
    use meridian::settings::{Animations, MinimizeEffect};

    let session = Session::configured(|config| {
        config.output_size = Some(Size::from((800, 500)));
        config.desktop.glass = true;
        config.desktop.animations = Animations {
            enabled: true,
            speed: 0.2,
            minimize: MinimizeEffect::MagicLamp,
            reduced: false,
            ..Animations::default()
        };
    });
    let (_red_c, red_w) = session.open_window(
        Solid::new("red", RED)
            .decorations(Decorations::Client)
            .size(400, 500),
    );
    session.move_window(red_w.id, 0, 0);
    let (_blue_c, blue_w) = session.open_window(
        Solid::new("blue", BLUE)
            .decorations(Decorations::Client)
            .size(400, 500),
    );
    session.move_window(blue_w.id, 400, 0);

    let dock = support::toplevels::Dock::with_bar(session.connect());
    let (_win, info) = open_lamp_sidebar_window(&session);
    session.move_window(info.id, 260, 40);
    wait_until(|| dock.knows("lamp-sidebar"), "dock told of lamp-sidebar");
    dock.show_icon("lamp-sidebar", (100, 4, 40, 40));
    wait_until(
        || session.window(info.id).icon.is_some(),
        "dock icon box placed",
    );
    session.settle();
    assert!(mixed(session.screenshot().pixel(400, 120)));

    session.minimize(info.id, Switch::On);
    let mid_shot = capture_mid_bend_frame(&session);
    let bent_seam = mid_shot.pixel(400, 90);
    assert!(
        mixed(bent_seam),
        "Magic Lamp glazed_snapshot must keep real blurred red/blue inside behind_window sidebar: {bent_seam:02x?}"
    );
    let outside_red = mid_shot.pixel(220, 90);
    assert!(
        close_to(outside_red, rgb(RED)),
        "pixels outside Magic Lamp snapshot frame must stay transparent over desktop: {outside_red:02x?}"
    );
}

#[test]
fn behind_window_sidebar_over_wallpaper_uses_live_blur_and_switches_to_lower_window() {
    use meridian::settings::Shading;

    let session = Session::configured(|config| {
        config.output_size = Some(Size::from((800, 500)));
        config.desktop.glass = true;
        config.desktop.look.wallpaper.primary = [0.90, 0.12, 0.12, 1.0];
        config.desktop.look.wallpaper.secondary = [0.12, 0.25, 0.90, 1.0];
        config.desktop.look.wallpaper.shading = Shading::Horizontal;
    });
    let (_win, info) = open_lamp_sidebar_window(&session);
    session.move_window(info.id, 280, 100);
    session.settle();

    // Pure wallpaper under sidebar: red-to-blue horizontal gradient shows blurred through glass.
    let wp_px = session.screenshot().pixel(400, 240);
    assert!(
        wp_px[0] > 70 && wp_px[2] > 70 && wp_px[1] < 80,
        "sidebar over horizontal red/blue wallpaper must show blended purple gradient: {wp_px:?}"
    );

    // Move a bright green window underneath: must immediately fall back to live desktop blur.
    let (_green_c, green_w) = session.open_window(
        Solid::new("green", 0x10_E020)
            .decorations(Decorations::Client)
            .size(300, 320),
    );
    session.move_window(green_w.id, 260, 80);
    session.focus(info.id);
    session.settle();
    let over_green = session.screenshot().pixel(400, 240);
    assert!(
        over_green[1] > over_green[0] + 60,
        "moving green window under sidebar must sample green window live: {over_green:?}"
    );

    // Move the green window away: returns cleanly to the wallpaper pyramid fast path.
    session.move_window(green_w.id, 0, 0);
    session.settle();
    let restored = session.screenshot().pixel(400, 240);
    assert!(
        close_to(restored, wp_px),
        "moving lower window away must restore identical wallpaper glass: before={wp_px:?} after={restored:?}"
    );

    // Disabling glass drops cached wallpaper pyramid cleanly, paints the fused
    // opaque theme fallback uniformly across the gradient, and restores on re-enable.
    session.change_settings(|desktop| desktop.glass = false);
    session.settle();
    let expected_flat = blend_over([0.12, 0.14, 0.18, 0.25], support::sidebar_fallback_rgb());
    let flat_shot = session.screenshot();
    let flat_left = flat_shot.pixel(340, 240);
    let flat_mid = flat_shot.pixel(400, 240);
    assert!(
        close_to(flat_left, expected_flat) && close_to(flat_mid, expected_flat),
        "disabling glass must show uniform fused opaque fallback {expected_flat:?}: left={flat_left:?}, mid={flat_mid:?}"
    );
    session.change_settings(|desktop| desktop.glass = true);
    session.settle();
    let reenabled = session.screenshot().pixel(400, 240);
    assert!(
        close_to(reenabled, wp_px),
        "re-enabling glass must restore wallpaper glass: before={wp_px:?} after={reenabled:?}"
    );
}

#[test]
fn lower_window_behind_translucent_app_glass_sidebar_keeps_border_and_shadow() {
    use meridian::settings::{BorderGradient, WindowBorder};

    let plain = |color: [f32; 4]| BorderGradient {
        start: color,
        end: color,
        angle: 0.0,
    };
    let session = Session::configured(|config| {
        config.output_size = Some(Size::from((800, 500)));
        config.desktop.glass = true;
        config.desktop.behaviour.cascade_windows = false;
        config.desktop.look.border = Some(WindowBorder {
            width: 3,
            colors: Some([plain([0.0, 1.0, 0.0, 1.0]), plain([0.0, 0.0, 1.0, 1.0])]),
        });
    });

    let (_backdrop_client, backdrop) = session.open_window(
        Solid::new("backdrop", 0xFF_FFFF)
            .decorations(Decorations::Client)
            .size(800, 500),
    );
    session.move_window(backdrop.id, 0, 0);

    let (_lower_client, lower) = session.open_window(
        Solid::new("lower", 0xFF_FFFF)
            .decorations(Decorations::Client)
            .size(120, 100),
    );
    session.move_window(lower.id, 230, 170);

    let mut upper = Painted::window(session.connect(), "app-glass-sidebar", 0);
    upper.edit(&[
        Edit::Size {
            width: 500,
            height: 300,
        },
        Edit::Node {
            id: node_id(1),
            node: NodeData::Group(meridian_canvas::Group::default()),
        },
        Edit::Node {
            id: node_id(2),
            node: rect_node(220.0, 0.0, 280.0, 300.0, [0.1, 0.95, 0.1, 1.0]),
        },
        Edit::Node {
            id: node_id(3),
            node: NodeData::Glass(Glass {
                rect: Rect {
                    x: 0.0,
                    y: 0.0,
                    width: 220.0,
                    height: 300.0,
                },
                radii: [0.0; 4],
                opacity: 1.0,
                contrast: Contrast::None,
                frost: 0,
                fade: 0.0,
                at_edge: [true; 4],
                behind_window: true,
            }),
        },
        Edit::Children {
            group: node_id(1),
            children: vec![node_id(2), node_id(3)],
        },
        Edit::Root(Some(node_id(1))),
    ]);
    let upper_info = session
        .windows()
        .into_iter()
        .find(|w| w.app_id == "app-glass-sidebar")
        .unwrap();
    session.move_window(upper_info.id, 200, 100);
    session.focus(upper_info.id);
    session.settle();

    let shot = session.screenshot();
    // Lower window spans (230..350, 170..270) completely within upper's (200..700, 100..400),
    // visible through upper's translucent 220 px left sidebar while upper's opaque body is 56%.
    let border_px = shot.pixel(290, 271);
    assert!(
        border_px[2] > border_px[0].saturating_add(0x80)
            && border_px[2] > border_px[1].saturating_add(0x80),
        "lower window behind translucent App Glass sidebar must keep its border: {border_px:02x?}"
    );
    let shadow_px = shot.pixel(290, 274);
    let clean_px = shot.pixel(290, 375);
    assert!(
        shadow_px[0].saturating_add(4) < clean_px[0]
            && shadow_px[1].saturating_add(4) < clean_px[1]
            && shadow_px[2].saturating_add(4) < clean_px[2],
        "lower window behind translucent App Glass sidebar must keep its drop shadow: shadow={shadow_px:02x?} clean={clean_px:02x?}"
    );
    drop(upper);
}

#[test]
fn adaptive_glass_stays_seamless_crystal_over_white_black_and_split() {
    let session = Session::configured(|config| {
        config.output_size = Some(Size::from((800, 500)));
        config.desktop.glass = true;
    });
    let (_left_client, left) = session.open_window(
        Solid::new("black-half", 0x00_0000)
            .decorations(Decorations::Client)
            .size(400, 500),
    );
    let (_right_client, right) = session.open_window(
        Solid::new("white-half", 0xFF_FFFF)
            .decorations(Decorations::Client)
            .size(400, 500),
    );
    session.move_window(left.id, 0, 0);
    session.move_window(right.id, 400, 0);

    let mut painted = Painted::at_top_left(session.connect(), (800, 500));
    pane(&mut painted, (250.0, 150.0), [24.0; 4], Contrast::Adaptive);

    for clarity in [0.0, 0.25, 1.0] {
        session.change_settings(|desktop| desktop.shell_optics.clarity = clarity);
        session.settle();
        let shot = session.screenshot();
        let black_side = shot.pixel(300, 250);
        let white_side = shot.pixel(500, 250);
        assert!(
            black_side[1] <= 35,
            "adaptive glass clarity={clarity} must keep black half deep crystal: {black_side:02x?}"
        );
        assert!(
            white_side[1] >= 220,
            "adaptive glass clarity={clarity} must keep white half bright crystal: {white_side:02x?}"
        );
    }
}
