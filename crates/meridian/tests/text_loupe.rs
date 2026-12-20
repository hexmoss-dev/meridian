#![expect(
    clippy::unwrap_used,
    reason = "helpers fail the test by panicking, as the tests do"
)]

use std::num::NonZeroU32;

use meridian::{
    WindowId,
    control::{Fake, Image, Request, TouchAction},
};
use meridian_canvas::{Edit, Group, NodeData, NodeId, Rect, Rectangle};
use wayland_protocols_wlr::layer_shell::v1::client::zwlr_layer_shell_v1::Layer;

use crate::support::{Session, Solid, canvas::Painted};

const WIDTH: i32 = 600;
const HEIGHT: i32 = 400;
const LINE_ONE: f64 = 200.0;
const LINE_TWO: f64 = 280.0;
const LINE_HEIGHT: f64 = 18.0;

const WHITE: [f32; 4] = [1.0, 1.0, 1.0, 1.0];
const RED: [f32; 4] = [1.0, 0.0, 0.0, 1.0];
const BLUE: [f32; 4] = [0.0, 0.0, 1.0, 1.0];
const GREEN: [f32; 4] = [0.0, 0.85, 0.0, 1.0];

fn id(n: u32) -> NodeId {
    NodeId(NonZeroU32::new(n).unwrap())
}

fn filled(x: f32, y: f32, width: f32, height: f32, color: [f32; 4]) -> NodeData {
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
}

fn paint_stripes(
    painted: &mut Painted,
    size: (i32, i32),
    stripes: &[(f32, f32, f32, f32, [f32; 4])],
) {
    let mut edits = vec![
        Edit::Size {
            width: size.0.cast_unsigned(),
            height: size.1.cast_unsigned(),
        },
        Edit::Node {
            id: id(1),
            node: NodeData::Group(Group::default()),
        },
        Edit::Node {
            id: id(2),
            node: filled(0.0, 0.0, size.0 as f32, size.1 as f32, WHITE),
        },
    ];
    let mut children = vec![id(2)];
    for (index, &(x, y, w, h, color)) in stripes.iter().enumerate() {
        let node = id(3 + index as u32);
        edits.push(Edit::Node {
            id: node,
            node: filled(x, y, w, h, color),
        });
        children.push(node);
    }
    edits.push(Edit::Children {
        group: id(1),
        children,
    });
    edits.push(Edit::Root(Some(id(1))));
    painted.edit(&edits);
}

fn editor_window(session: &Session, pos: (i32, i32)) -> (Painted, (i32, i32), WindowId) {
    let mut client = Painted::window(session.connect(), "editor", 0);
    paint_stripes(
        &mut client,
        (WIDTH, HEIGHT),
        &[
            (80.0, LINE_ONE as f32, 440.0, LINE_HEIGHT as f32, RED),
            (80.0, LINE_TWO as f32, 440.0, LINE_HEIGHT as f32, BLUE),
        ],
    );
    let info = session.wait_window("editor");
    session.move_window(info.id, pos.0, pos.1);
    session.settle();
    let window = session.window(info.id);
    let origin = (window.x, window.y + window.height - HEIGHT);
    (client, origin, info.id)
}

fn changed_in(before: &Image, after: &Image, x0: i32, y0: i32, x1: i32, y1: i32) -> usize {
    (y0..y1)
        .flat_map(|y| (x0..x1).map(move |x| (x, y)))
        .filter(|&(x, y)| before.pixel(x, y) != after.pixel(x, y))
        .count()
}

fn pill_box(origin: (i32, i32), x: i32, line: f64) -> (i32, i32, i32, i32) {
    let y = origin.1 + line as i32 - 8 - 56;
    (origin.0 + x - 60, y, origin.0 + x + 60, y + 56)
}

fn assert_pill_shown(before: &Image, after: &Image, bounds: (i32, i32, i32, i32), why: &str) {
    assert!(
        changed_in(before, after, bounds.0, bounds.1, bounds.2, bounds.3) > 500,
        "{why}"
    );
}

fn assert_pill_clear(before: &Image, after: &Image, bounds: (i32, i32, i32, i32), why: &str) {
    assert_eq!(
        changed_in(before, after, bounds.0, bounds.1, bounds.2, bounds.3),
        0,
        "{why}"
    );
}

#[test]
fn explicit_text_loupe_shows_magnified_pill_slides_and_jumps_lines() {
    let session = Session::start();
    let (mut client, origin, _) = editor_window(&session, (180, 100));
    let before = session.screenshot();

    let first = pill_box(origin, 200, LINE_ONE);
    client.text_loupe(200.0, LINE_ONE, LINE_HEIGHT);
    session.settle();
    let shown = session.screenshot();
    assert_pill_shown(&before, &shown, first, "loupe did not show above line 1");
    let red = shown.pixel(origin.0 + 200, first.1 + 28);
    assert!(
        red[0] > 200 && red[1] < 80 && red[2] < 80,
        "expected red magnification, got {red:?}"
    );

    let second = pill_box(origin, 360, LINE_ONE);
    client.text_loupe(360.0, LINE_ONE, LINE_HEIGHT);
    session.settle();
    let slid = session.screenshot();
    assert_pill_clear(
        &before,
        &slid,
        (first.0, first.1, first.0 + 100, first.3),
        "old horizontal pill did not clear",
    );
    let slid_red = slid.pixel(origin.0 + 360, second.1 + 28);
    assert!(
        slid_red[0] > 200 && slid_red[1] < 80 && slid_red[2] < 80,
        "expected red after slide, got {slid_red:?}"
    );

    let third = pill_box(origin, 360, LINE_TWO);
    client.text_loupe(360.0, LINE_TWO, LINE_HEIGHT);
    session.settle();
    let jumped = session.screenshot();
    assert_pill_clear(&before, &jumped, second, "line 1 pill did not clear");
    let blue = jumped.pixel(origin.0 + 360, third.1 + 28);
    assert!(
        blue[2] > 200 && blue[0] < 80 && blue[1] < 80,
        "expected blue on line 2, got {blue:?}"
    );
}

#[test]
fn explicit_text_loupe_hides_on_zero_height() {
    let session = Session::start();
    let (mut client, origin, _) = editor_window(&session, (180, 100));
    let before = session.screenshot();
    let pill = pill_box(origin, 200, LINE_ONE);

    client.text_loupe(200.0, LINE_ONE, LINE_HEIGHT);
    session.settle();
    assert_pill_shown(&before, &session.screenshot(), pill, "loupe did not show");

    client.text_loupe(200.0, LINE_ONE, 0.0);
    session.settle();
    assert_pill_clear(
        &before,
        &session.screenshot(),
        (origin.0, origin.1, origin.0 + WIDTH, origin.1 + HEIGHT),
        "loupe remained visible after height == 0.0",
    );
}

#[test]
fn text_loupe_dismisses_on_surface_unmap() {
    let session = Session::start();
    let blank = session.screenshot();
    let (mut client, origin, _) = editor_window(&session, (180, 100));
    let before = session.screenshot();
    let pill = pill_box(origin, 200, LINE_ONE);

    client.text_loupe(200.0, LINE_ONE, LINE_HEIGHT);
    session.settle();
    assert_pill_shown(&before, &session.screenshot(), pill, "loupe did not show");

    client.unmap();
    session.settle();
    assert_pill_clear(&blank, &session.screenshot(), pill, "loupe stayed on unmap");

    client.text_loupe(200.0, LINE_ONE, LINE_HEIGHT);
    session.settle();
    assert_pill_clear(
        &blank,
        &session.screenshot(),
        pill,
        "unmapped surface showed a loupe",
    );
}

#[test]
fn text_loupe_dismisses_on_canvas_and_surface_destroy() {
    let session = Session::start();
    let blank = session.screenshot();

    let (mut client, origin, _) = editor_window(&session, (180, 100));
    let before = session.screenshot();
    let pill = pill_box(origin, 200, LINE_ONE);
    client.text_loupe(200.0, LINE_ONE, LINE_HEIGHT);
    session.settle();
    assert_pill_shown(&before, &session.screenshot(), pill, "loupe did not show");
    client.destroy_canvas();
    session.settle();
    assert_pill_clear(
        &blank,
        &session.screenshot(),
        pill,
        "loupe stayed after canvas destroy",
    );
    client.destroy_surface();
    session.settle();

    let (mut client, origin, _) = editor_window(&session, (180, 100));
    let before = session.screenshot();
    let pill = pill_box(origin, 200, LINE_ONE);
    client.text_loupe(200.0, LINE_ONE, LINE_HEIGHT);
    session.settle();
    assert_pill_shown(&before, &session.screenshot(), pill, "loupe did not show");
    client.destroy_surface();
    session.settle();
    assert_pill_clear(
        &blank,
        &session.screenshot(),
        pill,
        "loupe stayed after surface destroy",
    );
}

#[test]
fn text_loupe_dismisses_on_focus_loss() {
    let session = Session::start();
    let (mut client, origin, editor_id) = editor_window(&session, (60, 100));
    let (_other, other_window) = session.open_window(Solid::new("other", 0x40_4040).size(200, 200));
    session.move_window(other_window.id, 760, 100);
    session.focus(editor_id);
    session.settle();

    let before = session.screenshot();
    let pill = pill_box(origin, 200, LINE_ONE);
    client.text_loupe(200.0, LINE_ONE, LINE_HEIGHT);
    session.settle();
    assert_pill_shown(&before, &session.screenshot(), pill, "loupe did not show");

    session.focus(other_window.id);
    session.settle();
    assert_pill_clear(
        &before,
        &session.screenshot(),
        pill,
        "loupe stayed after keyboard focus left",
    );
}

#[test]
fn text_loupe_dismisses_when_last_touch_lifts_or_cancels() {
    let session = Session::start();
    session.request(Request::Fake(Fake::Touchscreen(true)));
    let (mut client, origin, _) = editor_window(&session, (180, 100));
    client.bind_touch();
    session.settle();

    let before = session.screenshot();
    let pill = pill_box(origin, 200, LINE_ONE);
    let touch_x = f64::from(origin.0 + 200);
    let touch_y = f64::from(origin.1 + LINE_ONE as i32 + 10);

    session.request(Request::Touch(TouchAction::Down {
        finger: 1,
        x: touch_x,
        y: touch_y,
    }));
    session.request(Request::Touch(TouchAction::Down {
        finger: 2,
        x: touch_x + 40.0,
        y: touch_y,
    }));
    session.settle();
    client.text_loupe(200.0, LINE_ONE, LINE_HEIGHT);
    session.settle();
    assert_pill_shown(&before, &session.screenshot(), pill, "loupe did not show");

    session.request(Request::Touch(TouchAction::Up { finger: 2 }));
    session.settle();
    assert_pill_shown(
        &before,
        &session.screenshot(),
        pill,
        "loupe dismissed while another finger remained",
    );

    session.request(Request::Touch(TouchAction::Up { finger: 1 }));
    session.settle();
    assert_pill_clear(
        &before,
        &session.screenshot(),
        pill,
        "loupe stayed after lift",
    );

    session.request(Request::Touch(TouchAction::Down {
        finger: 1,
        x: touch_x,
        y: touch_y,
    }));
    session.settle();
    client.text_loupe(200.0, LINE_ONE, LINE_HEIGHT);
    session.settle();
    assert_pill_shown(&before, &session.screenshot(), pill, "loupe did not show");

    session.request(Request::Touch(TouchAction::Cancel { finger: 1 }));
    session.settle();
    assert_pill_clear(
        &before,
        &session.screenshot(),
        pill,
        "loupe stayed after cancel",
    );
}

#[test]
fn text_loupe_clamps_horizontally_and_vertically_to_output_bounds() {
    let session = Session::start();
    let output = session.outputs().into_iter().next().unwrap();
    let (out_w, out_h) = (output.width, output.height);

    let mut layer = Painted::on(
        session.connect(),
        (out_w.cast_unsigned(), out_h.cast_unsigned()),
        Layer::Overlay,
    );
    paint_stripes(
        &mut layer,
        (out_w, out_h),
        &[
            (0.0, 200.0, out_w as f32, LINE_HEIGHT as f32, RED),
            (0.0, 10.0, out_w as f32, LINE_HEIGHT as f32, GREEN),
        ],
    );
    session.settle();
    let before = session.screenshot();

    layer.text_loupe(5.0, 200.0, LINE_HEIGHT);
    session.settle();
    assert_pill_shown(
        &before,
        &session.screenshot(),
        (0, 136, 120, 192),
        "loupe did not clamp to left edge",
    );

    layer.text_loupe(f64::from(out_w) - 5.0, 200.0, LINE_HEIGHT);
    session.settle();
    let right = session.screenshot();
    assert_pill_clear(
        &before,
        &right,
        (0, 136, 120, 192),
        "left pill did not clear",
    );
    assert_pill_shown(
        &before,
        &right,
        (out_w - 120, 136, out_w, 192),
        "loupe did not clamp to right edge",
    );

    layer.text_loupe(300.0, 10.0, LINE_HEIGHT);
    session.settle();
    let top = session.screenshot();
    assert_pill_shown(
        &before,
        &top,
        (240, 0, 360, 56),
        "loupe did not clamp to top",
    );
    let green = top.pixel(300, 28);
    assert!(
        green[1] > 180 && green[0] < 80 && green[2] < 80,
        "top-clamped loupe should magnify green line, got {green:?}"
    );

    layer.text_loupe(300.0, 10.0, 0.0);
    session.settle();
    assert_pill_clear(
        &before,
        &session.screenshot(),
        (240, 0, 360, 56),
        "top-clamped loupe stayed after hide",
    );
}

#[test]
fn text_loupe_uses_clear_optical_lens_rim_and_refraction_when_app_glass_is_on() {
    let session = Session::configured(|config| {
        config.desktop.glass = true;
        config.desktop.glass_apps = true;
        config.desktop.look.dark = true;
    });
    let mut client = Painted::window(session.connect(), "editor", 0);
    let dark_ground = [0.11, 0.12, 0.14, 1.0];
    let stripe = [0.08, 0.48, 0.85, 1.0];
    // Place the blue stripe across the loupe center and a vivid red band just
    // inside the top bevel so inward bevel refraction pulls it toward the edge.
    let edits = vec![
        Edit::Size {
            width: WIDTH.cast_unsigned(),
            height: HEIGHT.cast_unsigned(),
        },
        Edit::Node {
            id: id(1),
            node: NodeData::Group(Group::default()),
        },
        Edit::Node {
            id: id(2),
            node: filled(0.0, 0.0, WIDTH as f32, HEIGHT as f32, dark_ground),
        },
        Edit::Node {
            id: id(3),
            node: filled(80.0, LINE_ONE as f32 - 8.0, 440.0, 5.0, RED),
        },
        Edit::Node {
            id: id(4),
            node: filled(80.0, LINE_ONE as f32, 440.0, 8.0, stripe),
        },
        Edit::Children {
            group: id(1),
            children: vec![id(2), id(3), id(4)],
        },
        Edit::Root(Some(id(1))),
    ];
    client.edit(&edits);
    let info = session.wait_window("editor");
    session.move_window(info.id, 180, 100);
    session.settle();
    let window = session.window(info.id);
    let origin = (window.x, window.y + window.height - HEIGHT);
    let pill = pill_box(origin, 260, LINE_ONE);

    client.text_loupe(260.0, LINE_ONE, 8.0);
    session.settle();
    let glass_shot = session.screenshot();

    let center = glass_shot.pixel(origin.0 + 260, pill.1 + 28);
    assert!(
        center[2] > 190 && center[0] < 60,
        "loupe center must keep magnified blue stripe sharp: {center:?}"
    );
    let top_rim = glass_shot.pixel(origin.0 + 260, pill.1);
    let top_inner = glass_shot.pixel(origin.0 + 260, pill.1 + 1);
    let bevel_px = glass_shot.pixel(origin.0 + 260, pill.1 + 3);
    assert!(
        u16::from(top_rim[1].max(top_inner[1])) > 45 && top_rim[1] < 220,
        "dark optical lens loupe top rim must catch refined specular highlight: rim={top_rim:?}, inner={top_inner:?}"
    );

    // Turning app glass off reverts to the plain loupe without bevel bending.
    session.change_settings(|desktop| desktop.glass_apps = false);
    session.settle();
    let plain_shot = session.screenshot();
    let plain_bevel = plain_shot.pixel(origin.0 + 260, pill.1 + 3);
    assert!(
        bevel_px != plain_bevel,
        "optical lens bevel must refract differently from plain loupe: lens={bevel_px:?}, plain={plain_bevel:?}"
    );
    assert!(
        bevel_px[0] > plain_bevel[0] + 20 || bevel_px[2] > plain_bevel[2] + 20,
        "inward lens bevel should bend interior color into edge band: lens={bevel_px:?}, plain={plain_bevel:?}"
    );

    // Turning master glass off also stays plain, and hiding leaves zero pixels.
    session.change_settings(|desktop| {
        desktop.glass_apps = true;
        desktop.glass = false;
    });
    session.settle();
    assert_eq!(
        session.screenshot().pixel(origin.0 + 260, pill.1 + 3),
        plain_bevel,
        "master glass off must keep plain loupe"
    );
}
