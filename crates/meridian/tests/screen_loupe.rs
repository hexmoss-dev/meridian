//! Compositor screen loupe triggered by Super+Ctrl+Scroll: smooth zoom
//! around the pointer, panning to follow pointer movement, scaled cursor,
//! fractional scaling and rotated outputs, tight damage, and clean reset.

use crate::support;
use meridian::control::{KeyAction, PointerAction, Request, Response};
use support::{
    BACKGROUND, BLUE, RED, Session, Solid,
    capture::{Capture, Captured, Source},
    close_to,
    displays::{self, Ask, Outcome},
    screencopy::screencopy,
    solid::{Decorations, PointerImage},
};
use wayland_client::protocol::wl_output::Transform;

fn loupe_scroll(session: &Session, dy: f64) {
    session.key("Super_L", KeyAction::Press);
    session.key("Control_L", KeyAction::Press);
    session.request(Request::Pointer(PointerAction::Scroll { dx: 0.0, dy }));
    session.key("Control_L", KeyAction::Release);
    session.key("Super_L", KeyAction::Release);
    session.settle();
}

#[test]
fn super_ctrl_scroll_zooms_around_cursor_pans_and_resets_to_one() {
    let session = Session::start();
    let (_red_client, red) = session.open_window(
        Solid::new("red", 0xFF0000)
            .size(100, 100)
            .decorations(Decorations::Client),
    );
    let (_blue_client, blue) = session.open_window(
        Solid::new("blue", 0x0000FF)
            .size(100, 100)
            .decorations(Decorations::Client),
    );
    session.move_window(red.id, 180, 260);
    session.move_window(blue.id, 700, 260);
    session.settle();

    // Before zoom: (230, 310) is red center; (310, 310) and (670, 310) lie
    // outside both windows and their shadows.
    let before = session.screenshot();
    assert!(close_to(before.pixel(230, 310), RED));
    assert!(close_to(before.pixel(310, 310), BACKGROUND));
    assert!(close_to(before.pixel(670, 310), BACKGROUND));

    session.request(Request::Pointer(PointerAction::MoveTo {
        x: 230.0,
        y: 310.0,
    }));
    loupe_scroll(&session, -4.0);

    // Super+Ctrl+Scroll on normal desktop must not switch workspaces.
    assert_eq!(
        session.request(Request::Workspaces(None)),
        Response::Workspaces {
            count: 2,
            active: 1
        }
    );

    // Cursor pixel stays anchored on red, and magnified red extends past 310.
    let zoomed = session.screenshot();
    assert!(close_to(zoomed.pixel(230, 310), RED));
    assert!(
        close_to(zoomed.pixel(310, 310), RED),
        "magnified red window should cover x=310: got {:?}",
        zoomed.pixel(310, 310)
    );

    // Moving the pointer pans the viewport to the blue window on the right.
    session.request(Request::Pointer(PointerAction::MoveTo {
        x: 750.0,
        y: 310.0,
    }));
    session.settle();
    let panned = session.screenshot();
    assert!(close_to(panned.pixel(750, 310), BLUE));
    assert!(
        close_to(panned.pixel(670, 310), BLUE),
        "panned magnified blue window should cover x=670: got {:?}",
        panned.pixel(670, 310)
    );

    // Scrolling back down resets cleanly to 1.0x.
    loupe_scroll(&session, 6.0);
    let reset = session.screenshot();
    assert!(close_to(reset.pixel(310, 310), BACKGROUND));
    assert!(close_to(reset.pixel(670, 310), BACKGROUND));

    // Zoom in again and verify Super+Ctrl+0 resets cleanly to 1.0x.
    session.request(Request::Pointer(PointerAction::MoveTo {
        x: 230.0,
        y: 310.0,
    }));
    loupe_scroll(&session, -4.0);
    assert!(close_to(session.screenshot().pixel(310, 310), RED));
    session.chord(&["Super_L", "Control_L", "0"]);
    session.settle();
    assert!(close_to(session.screenshot().pixel(310, 310), BACKGROUND));
}

#[test]
fn magnified_cursor_scales_and_stays_aligned_at_pointer() {
    let session = Session::start();
    let (_client, window) = session.open_window(
        Solid::new("blue", 0x0000FF)
            .size(300, 300)
            .decorations(Decorations::Client)
            .cursor(PointerImage::Square(0xFF0000)),
    );
    session.move_window(window.id, 300, 150);
    session.settle();

    let (px, py) = (450, 300);
    session.request(Request::Pointer(PointerAction::MoveTo {
        x: f64::from(px),
        y: f64::from(py),
    }));
    session.settle();

    let name = session.outputs()[0].name.clone();
    let count_red = |image: &meridian::control::Image| -> usize {
        ((px - 40)..(px + 60))
            .flat_map(|x| ((py - 40)..(py + 60)).map(move |y| (x, y)))
            .filter(|&(x, y)| close_to(image.pixel(x, y), RED))
            .count()
    };

    let at_one = screencopy(session.connect(), &name, None, true).expect("1x copy");
    let before = count_red(&at_one);
    assert!(before > 50, "expected 1x red square cursor, got {before}");

    loupe_scroll(&session, -4.0);
    let at_zoom = screencopy(session.connect(), &name, None, true).expect("zoomed copy");
    let after = count_red(&at_zoom);
    assert!(
        close_to(at_zoom.pixel(px + 4, py + 4), RED),
        "cursor hotspot must remain aligned at pointer"
    );
    assert!(
        after > before * 3,
        "cursor must scale under magnification: 1x={before}, zoomed={after}"
    );
}

#[test]
fn screen_loupe_handles_fractional_scale_and_rotated_output() {
    let session = Session::start();
    let name = session.outputs()[0].name.clone();
    let outcome = displays::configure(
        session.connect(),
        &name,
        &Ask {
            scale: Some(1.5),
            transform: Some(Transform::_90),
            ..Ask::default()
        },
        false,
    );
    assert_eq!(outcome, Outcome::Succeeded);
    session.settle();

    let (_client, window) = session.open_window(
        Solid::new("red", 0xFF0000)
            .size(80, 80)
            .decorations(Decorations::Client),
    );
    session.move_window(window.id, 140, 220);
    session.settle();

    let (cx, cy) = (180, 260);
    let phys = |v: i32| (f64::from(v) * 1.5).round() as i32;
    let before = session.screenshot();
    assert!(close_to(before.pixel(phys(cx), phys(cy)), RED));
    assert!(close_to(before.pixel(phys(cx + 55), phys(cy)), BACKGROUND));

    session.request(Request::Pointer(PointerAction::MoveTo {
        x: f64::from(cx),
        y: f64::from(cy),
    }));
    loupe_scroll(&session, -4.0);

    let zoomed = session.screenshot();
    assert!(close_to(zoomed.pixel(phys(cx), phys(cy)), RED));
    assert!(
        close_to(zoomed.pixel(phys(cx + 55), phys(cy)), RED),
        "magnified red on rotated 1.5x output should extend past offset 55: got {:?}",
        zoomed.pixel(phys(cx + 55), phys(cy))
    );

    // Also verify the live swapchain frame rendered in native rotated orientation.
    let drawn = match session.request(Request::Screenshot(meridian::control::Shot::Drawn(
        name.clone(),
    ))) {
        Response::Screenshot { image, .. } => image,
        other => panic!("expected drawn screenshot, got {other:?}"),
    };
    assert_eq!(
        (drawn.width, drawn.height),
        (
            session.size.0.cast_unsigned(),
            session.size.1.cast_unsigned()
        )
    );
    let red_drawn = (0..drawn.width.cast_signed())
        .step_by(4)
        .flat_map(|x| {
            (0..drawn.height.cast_signed())
                .step_by(4)
                .map(move |y| (x, y))
        })
        .filter(|&(x, y)| close_to(drawn.pixel(x, y), RED))
        .count();
    assert!(
        red_drawn > 1000,
        "rotated swapchain frame should show magnified red window, got {red_drawn} sampled red pixels"
    );

    loupe_scroll(&session, 6.0);
    let reset = session.screenshot();
    assert!(close_to(reset.pixel(phys(cx + 55), phys(cy)), BACKGROUND));
}

#[test]
fn screen_loupe_keeps_tight_damage_while_static() {
    let session = Session::start();
    let (_client, window) = session.open_window(
        Solid::new("small", 0xFF0000)
            .size(40, 40)
            .decorations(Decorations::Client),
    );
    session.move_window(window.id, 460, 300);
    session.request(Request::Pointer(PointerAction::MoveTo {
        x: 480.0,
        y: 320.0,
    }));
    loupe_scroll(&session, -4.0);

    let name = session.outputs()[0].name.clone();
    let capture = Capture::new(session.connect(), &Source::Output(&name));
    drop(capture.take());

    let mark = capture.heard().mark();
    let next = capture.shoot();
    let id = next.id();
    session.move_window(window.id, 464, 300);
    capture.heard().wait_since(
        mark,
        "partial zoomed frame",
        |heard| matches!(heard, Captured::Ready(ready) if *ready == id),
    );

    let damage: Vec<[i32; 4]> = capture.heard().heard()[mark..]
        .iter()
        .filter_map(|heard| match heard {
            Captured::Damage(frame, rect) if *frame == id => Some(*rect),
            _ => None,
        })
        .collect();
    assert!(!damage.is_empty(), "expected damage rect for moved window");
    let total_area: i64 = damage
        .iter()
        .map(|[_, _, w, h]| i64::from(*w) * i64::from(*h))
        .sum();
    let full_area = i64::from(session.size.0) * i64::from(session.size.1);
    assert!(
        total_area < full_area / 4,
        "static zoomed update should stay tightly damaged: {damage:?} (area {total_area} vs {full_area})"
    );
}

#[test]
fn screen_loupe_magnifies_glass_pane_cleanly_across_pan_and_reset() {
    use meridian_canvas::{Contrast, Edit, Glass, Group, NodeData, NodeId, Rect};
    use support::canvas::Painted;
    use wayland_protocols_wlr::layer_shell::v1::client::zwlr_layer_shell_v1::Layer;

    let session = Session::configured(|config| config.desktop.glass = true);
    // Bright blue backdrop window under a dark-contrast glass layer pane.
    let (_blue_client, blue) = session.open_window(
        Solid::new("blue", 0x2080FF)
            .size(300, 140)
            .decorations(Decorations::Client),
    );
    session.move_window(blue.id, 300, 420);

    let mut dock = Painted::on(session.connect(), (260, 80), Layer::Top);
    let root = NodeId(std::num::NonZeroU32::new(1).expect("node id"));
    let pane = NodeId(std::num::NonZeroU32::new(2).expect("node id"));
    dock.edit(&[
        Edit::Size {
            width: 260,
            height: 80,
        },
        Edit::Node {
            id: root,
            node: NodeData::Group(Group::default()),
        },
        Edit::Node {
            id: pane,
            node: NodeData::Glass(Glass {
                rect: Rect {
                    x: 20.0,
                    y: 16.0,
                    width: 220.0,
                    height: 48.0,
                },
                radii: [18.0; 4],
                opacity: 1.0,
                contrast: Contrast::Dark,
                frost: 3,
                fade: 0.0,
                at_edge: [false; 4],
                behind_window: false,
            }),
        },
        Edit::Children {
            group: root,
            children: vec![pane],
        },
        Edit::Root(Some(root)),
    ]);
    session.settle();

    // Sample the glass pane at 1x (layer sits at top-left: glass center at 130, 40).
    let at_one = session.screenshot();
    let glass_1x = at_one.pixel(130, 40);
    assert!(
        !close_to(glass_1x, BACKGROUND),
        "dark glass over light background should darken it at 1x: got {glass_1x:?}"
    );

    // Zoom ~3x over the glass pane center and pan slightly across it.
    session.request(Request::Pointer(PointerAction::MoveTo {
        x: 130.0,
        y: 40.0,
    }));
    loupe_scroll(&session, -5.0);
    let zoomed = session.screenshot();
    assert!(
        close_to(zoomed.pixel(130, 40), glass_1x),
        "magnified cached glass pixel should match 1x glass: 1x={glass_1x:?} zoomed={:?}",
        zoomed.pixel(130, 40)
    );

    session.request(Request::Pointer(PointerAction::MoveTo {
        x: 150.0,
        y: 40.0,
    }));
    session.settle();
    let panned = session.screenshot();
    assert!(
        close_to(panned.pixel(150, 40), glass_1x),
        "panned magnified glass pixel should match 1x glass: 1x={glass_1x:?} panned={:?}",
        panned.pixel(150, 40)
    );

    // Reset to 1.0x and verify clean unmagnified glass and background.
    session.chord(&["Super_L", "Control_L", "0"]);
    session.settle();
    let reset = session.screenshot();
    assert!(close_to(reset.pixel(130, 40), glass_1x));
    assert!(close_to(reset.pixel(300, 40), BACKGROUND));
}
