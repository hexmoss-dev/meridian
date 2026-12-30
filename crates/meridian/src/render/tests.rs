mod windows;

use super::*;

fn solid(id: Id) -> OutputElement {
    Element::new(
        id,
        Rectangle::new((0, 0).into(), (10, 10).into()),
        Draw::Solid([1.0, 0.0, 0.0, 1.0]),
    )
}

#[test]
fn without_cursor_skips_cursor_and_clamps_drained_or_out_of_range_bounds() {
    let (cursor, window) = (Id::new(), Id::new());
    let mut painted = Painted {
        elements: vec![solid(cursor), solid(window)],
        cursor: 0..1,
        wallpaper: 2,
    };
    let ids: Vec<Id> = painted
        .without_cursor()
        .into_iter()
        .map(|el| el.id)
        .collect();
    assert_eq!(ids, vec![window]);

    painted.elements.clear();
    assert!(painted.without_cursor().is_empty());

    let partial = Painted {
        elements: vec![solid(window), solid(cursor)],
        cursor: 1..4,
        wallpaper: 2,
    };
    let ids: Vec<Id> = partial
        .without_cursor()
        .into_iter()
        .map(|el| el.id)
        .collect();
    assert_eq!(ids, vec![window]);

    let past_end = Painted {
        elements: vec![solid(window)],
        cursor: 3..5,
        wallpaper: 1,
    };
    let ids: Vec<Id> = past_end
        .without_cursor()
        .into_iter()
        .map(|el| el.id)
        .collect();
    assert_eq!(ids, vec![window]);
}

#[test]
fn take_elements_clears_cursor_and_wallpaper_ranges() {
    let (cursor, window) = (Id::new(), Id::new());
    let mut painted = Painted {
        elements: vec![solid(cursor), solid(window)],
        cursor: 0..1,
        wallpaper: 1,
    };
    let taken: Vec<Id> = painted
        .take_elements()
        .into_iter()
        .map(|el| el.id)
        .collect();
    assert_eq!(taken, vec![cursor, window]);
    assert!(painted.elements.is_empty());
    assert_eq!(painted.cursor, 0..0);
    assert_eq!(painted.wallpaper, 0);
    assert!(painted.without_cursor().is_empty());
}

#[test]
fn overview_highlight_is_hollowed_in_glass_and_plain_modes() {
    let (highlight_id, rim_id) = (Id::new(), Id::new());
    let frame = Rectangle::new((120.0, 90.0).into(), (400.0, 300.0).into());
    let scale = Scale::from(2.0);
    for (glass, dark) in [(true, true), (true, false), (false, true), (false, false)] {
        let shapes = overview_highlight_shapes(
            (highlight_id, rim_id),
            frame,
            Point::default(),
            12.0,
            (dark, 1.0, glass),
        );
        assert_eq!(shapes.len(), if glass { 2 } else { 1 });
        for shape in shapes {
            let element = shape.element(scale);
            assert!(
                element.hole.is_some(),
                "glass={glass} dark={dark}: overview highlight shape must be hollowed so zero pixels paint over window interior"
            );
            assert!(
                element.opaque.is_empty(),
                "glass={glass} dark={dark}: hollowed highlight ring must not register opaque interior rects"
            );
        }
    }
}

#[test]
fn frame_covered_by_suppresses_identical_and_contained_frames_while_respecting_exposed_corners() {
    let same = Rectangle::new((100.0, 100.0).into(), (800.0, 600.0).into());
    assert!(frame_covered_by(same, 18.0, &[(same, 18.0)]));

    let maximized = Rectangle::new((0.0, 32.0).into(), (1440.0, 868.0).into());
    assert!(frame_covered_by(same, 18.0, &[(maximized, 0.0)]));
    assert!(frame_covered_by(maximized, 0.0, &[(maximized, 0.0)]));

    // Smaller upper window does not cover a larger lower window.
    let small = Rectangle::new((200.0, 200.0).into(), (400.0, 300.0).into());
    assert!(!frame_covered_by(same, 18.0, &[(small, 18.0)]));

    // Rounded upper window does not hide square corners of an identical lower frame.
    assert!(!frame_covered_by(same, 0.0, &[(same, 24.0)]));

    // Inset square window clearing the upper window's rounded corners is covered.
    let inset = Rectangle::new((130.0, 130.0).into(), (740.0, 540.0).into());
    assert!(frame_covered_by(inset, 0.0, &[(same, 24.0)]));
}

#[test]
fn window_covers_interior_requires_full_uncut_opaque_coverage() {
    let content = Rectangle::new((200.0, 100.0).into(), (500.0, 300.0).into());
    let opaque_el = |rect: Rectangle<i32, Physical>| {
        let mut el = Element::new(Id::new(), rect, Draw::Solid([0.2, 0.2, 0.2, 1.0]));
        el.opaque = vec![rect];
        el
    };

    // Full opaque window (with rounded corners excluded) covers its uncut interior.
    let mut full = Element::new(
        Id::new(),
        Rectangle::new((200, 100).into(), (500, 300).into()),
        Draw::Solid([0.2, 0.2, 0.2, 1.0]),
    );
    full.opaque = within_corners(content, 18.0, false);
    assert!(window_covers_interior(content, 18.0, false, &[full]));

    // Split opaque regions tiling the whole interior cover it.
    let left_half = opaque_el(Rectangle::new((200, 100).into(), (220, 300).into()));
    let right_half = opaque_el(Rectangle::new((420, 100).into(), (280, 300).into()));
    assert!(window_covers_interior(
        content,
        18.0,
        false,
        &[left_half, right_half.clone()],
    ));

    // Translucent App Glass sidebar leaving 44% uncovered fails even though body is 56%.
    assert!(!window_covers_interior(content, 18.0, false, &[right_half]));

    // Disjoint top and bottom strips leaving a transparent gap are not merged.
    let top_strip = opaque_el(Rectangle::new((200, 100).into(), (500, 120).into()));
    let bottom_strip = opaque_el(Rectangle::new((200, 280).into(), (500, 120).into()));
    assert!(!window_covers_interior(
        content,
        18.0,
        false,
        &[top_strip, bottom_strip],
    ));

    // Clipped element whose opaque rect exceeds its clip only covers the clipped area.
    let mut clipped = opaque_el(Rectangle::new((200, 100).into(), (500, 300).into()));
    clipped.clip = Some(Rectangle::new((420, 100).into(), (280, 300).into()));
    assert!(!window_covers_interior(content, 18.0, false, &[clipped]));

    // Degenerate content with empty uncut interior does not vacuously cover.
    let tiny = Rectangle::new((0.0, 0.0).into(), (2.0, 2.0).into());
    assert!(!window_covers_interior(tiny, 0.0, false, &[]));
}

#[test]
fn opaque_intra_glass_covers_interior_while_behind_window_holes_preserve_sidebar_region() {
    use super::window::{
        inscribe_rotated_rect, subtract_behind_window_holes, window_covers_interior_with_glass,
    };

    let content = Rectangle::new((200.0, 100.0).into(), (500.0, 300.0).into());
    let mut right_body = OutputElement::new(
        Id::new(),
        Rectangle::new((350, 100).into(), (350, 300).into()),
        Draw::Solid([0.1, 0.1, 0.1, 1.0]),
    );
    right_body.opaque = vec![Rectangle::new((350, 100).into(), (350, 300).into())];

    assert!(!window_covers_interior(
        content,
        18.0,
        false,
        &[right_body.clone()]
    ));
    let intra_glass = Rectangle::new((200, 100).into(), (150, 300).into());
    assert!(window_covers_interior_with_glass(
        content,
        18.0,
        false,
        &[right_body],
        &[intra_glass],
    ));

    // Subtracting a behind_window sidebar hole keeps the opaque right body as a cover region.
    let frame = Rectangle::new((0.0, 0.0).into(), (1600.0, 900.0).into());
    let sidebar_hole = Rectangle::new((-48.0, -48.0).into(), (336.0, 996.0).into());
    let remaining = subtract_behind_window_holes(frame, &[sidebar_hole]);
    assert_eq!(remaining.len(), 1);
    assert!(remaining[0].loc.x >= 288.0);
    assert!(remaining[0].size.w >= 1300.0);

    // Inscribed rotated frame and off-center sub-rect stay strictly inside
    // their rotated source quads about the window pivot.
    let angle = 2.5_f64.to_radians();
    let pivot = Point::from((
        frame.loc.x + frame.size.w * 0.5,
        frame.loc.y + frame.size.h * 0.5,
    ));
    let assert_inside_rotated =
        |source: Rectangle<f64, Logical>, inscribed: Rectangle<f64, Logical>| {
            let (sin, cos) = (-angle).sin_cos();
            for (x, y) in [
                (inscribed.loc.x, inscribed.loc.y),
                (inscribed.loc.x + inscribed.size.w, inscribed.loc.y),
                (
                    inscribed.loc.x + inscribed.size.w,
                    inscribed.loc.y + inscribed.size.h,
                ),
                (inscribed.loc.x, inscribed.loc.y + inscribed.size.h),
            ] {
                let (dx, dy) = (x - pivot.x, y - pivot.y);
                let (rx, ry) = (pivot.x + dx * cos - dy * sin, pivot.y + dx * sin + dy * cos);
                assert!(
                    rx >= source.loc.x
                        && rx <= source.loc.x + source.size.w
                        && ry >= source.loc.y
                        && ry <= source.loc.y + source.size.h,
                    "inscribed corner ({rx}, {ry}) must lie inside source rect {source:?}"
                );
            }
        };
    let inscribed = inscribe_rotated_rect(frame, angle, pivot).expect("inscribed");
    assert_inside_rotated(frame, inscribed);
    assert!(frame_covered_by(
        Rectangle::new((120.0, 120.0).into(), (1200.0, 600.0).into()),
        12.0,
        &[(inscribed, 0.0)],
    ));

    let off_center = remaining[0];
    let inscribed_sub = inscribe_rotated_rect(off_center, angle, pivot).expect("inscribed sub");
    assert_inside_rotated(off_center, inscribed_sub);
    let sub_center_y = off_center.loc.y + off_center.size.h * 0.5;
    let inscribed_center_y = inscribed_sub.loc.y + inscribed_sub.size.h * 0.5;
    assert!(
        (inscribed_center_y - sub_center_y) > 5.0,
        "off-center sub-rect must rotate around window pivot, not its own center"
    );
}

#[test]
fn intra_backing_requires_non_transparent_elements_behind_pane() {
    use super::window::intra_backing_covers;

    let pane = Rectangle::new((100, 50).into(), (200, 80).into());
    assert!(!intra_backing_covers(pane, &[]));

    let transparent_solid = OutputElement::new(Id::new(), pane, Draw::Solid([0.0, 0.0, 0.0, 0.0]));
    assert!(!intra_backing_covers(pane, &[transparent_solid]));

    let translucent_solid = OutputElement::new(Id::new(), pane, Draw::Solid([0.1, 0.1, 0.1, 0.5]));
    assert!(intra_backing_covers(pane, &[translucent_solid]));

    let mut zero_alpha = OutputElement::new(Id::new(), pane, Draw::Solid([0.2, 0.2, 0.2, 1.0]));
    zero_alpha.alpha = 0.0;
    assert!(!intra_backing_covers(pane, &[zero_alpha]));
}
