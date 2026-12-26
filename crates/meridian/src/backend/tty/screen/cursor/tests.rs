use super::*;
use crate::scene::{Draw, Element, Id};

fn sprite_at(id: Id, loc: (i32, i32)) -> OutputElement {
    Element::new(
        id,
        Rectangle::new(loc.into(), (24, 24).into()),
        Draw::Solid([1.0, 1.0, 1.0, 1.0]),
    )
}

#[test]
fn clamped_cursor_box_stays_in_panel_bounds_across_edges_corners_and_transforms() {
    let configs = [
        ((2560_u16, 1440_u16), (64_u32, 64_u32)),
        ((1800, 2880), (64, 64)),
        ((1800, 2880), (64, 48)),
    ];
    let turns = [
        Transform::Normal,
        Transform::_90,
        Transform::_180,
        Transform::_270,
        Transform::Flipped,
        Transform::Flipped90,
        Transform::Flipped180,
        Transform::Flipped270,
    ];

    for (mode_size, cursor_size) in configs {
        let display = Size::<i32, Physical>::from((i32::from(mode_size.0), i32::from(mode_size.1)));
        let raw_cursor =
            Size::<i32, Physical>::from((cursor_size.0.cast_signed(), cursor_size.1.cast_signed()));
        for turn in turns {
            let shown = turn.transform_size(display);
            let side = turn.transform_size(raw_cursor);
            let positions = [
                (-12, -8),
                (-12, 300),
                (300, -8),
                (0, 0),
                (shown.w / 2, shown.h / 2),
                (shown.w - 20, shown.h / 2),
                (shown.w / 2, shown.h - 20),
                (shown.w - 10, -6),
                (-6, shown.h - 10),
                (shown.w - 10, shown.h - 10),
            ];
            for pos in positions {
                let area_loc = Point::<i32, Physical>::from(pos);
                let (box_loc, panel_at) = clamped_cursor_box(area_loc, side, turn, mode_size)
                    .expect("cursor fits display mode");
                assert!(
                    cursor_in_bounds(panel_at, cursor_size, mode_size),
                    "out of panel bounds for mode={mode_size:?} cursor={cursor_size:?} turn={turn:?} area_loc={area_loc:?} -> box_loc={box_loc:?} panel_at={panel_at:?}"
                );

                // Every visible pixel of a 24x24 sprite at area_loc lands inside
                // the clamped cursor box at the exact same panel area as unclamped.
                let sprite = Rectangle::new(area_loc, (24, 24).into());
                let screen = Rectangle::from_size(shown);
                if let Some(visible) = sprite.intersection(screen) {
                    let in_box_rect = Rectangle::new(visible.loc - box_loc, visible.size);
                    assert!(
                        in_box_rect.loc.x >= 0
                            && in_box_rect.loc.y >= 0
                            && in_box_rect.loc.x + in_box_rect.size.w <= side.w
                            && in_box_rect.loc.y + in_box_rect.size.h <= side.h,
                        "visible sprite {visible:?} fell outside cursor box {box_loc:?}..+{side:?}"
                    );
                    let visible_end = visible.loc + visible.size;
                    let corners = [
                        visible.loc,
                        Point::from((visible_end.x, visible.loc.y)),
                        Point::from((visible.loc.x, visible_end.y)),
                        visible_end,
                    ];
                    for corner in corners {
                        let in_box = corner - box_loc;
                        let expected_panel = turn.invert().transform_point_in(corner, &shown);
                        let mapped_panel =
                            panel_at + turn.invert().transform_point_in(in_box, &side);
                        assert_eq!(
                            mapped_panel, expected_panel,
                            "corner mismatch for mode={mode_size:?} turn={turn:?} area_loc={area_loc:?} corner={corner:?}"
                        );
                    }
                    let in_box_panel = turn.invert().transform_rect_in(in_box_rect, &side);
                    let mapped_area =
                        Rectangle::new(panel_at + in_box_panel.loc, in_box_panel.size);
                    assert_eq!(
                        mapped_area,
                        super::super::on_panel_area(visible, turn, display),
                        "panel area mismatch for mode={mode_size:?} turn={turn:?} area_loc={area_loc:?}"
                    );
                }
            }
        }
    }

    assert_eq!(
        clamped_cursor_box(
            Point::from((0, 0)),
            Size::from((64, 64)),
            Transform::Normal,
            (32, 32),
        ),
        None
    );
}

#[test]
fn clamped_cursor_image_cache_tracks_edge_shifts_and_preserves_parallel_axis_hits() {
    let mode_size = (2560, 1440);
    let side = Size::from((64, 64));
    let turn = Transform::Normal;
    let id = Id::new();

    let image_at = |loc: (i32, i32)| {
        let (box_loc, panel_at) = clamped_cursor_box(loc.into(), side, turn, mode_size)
            .expect("clamped box for 2560x1440");
        assert!(cursor_in_bounds(panel_at, (64, 64), mode_size));
        let elements = [sprite_at(id, loc)];
        let (_, image) = cursor_image(&elements, box_loc);
        (box_loc, image)
    };

    // Bottom-dock hover (y = 1420 -> box_loc.y clamped to 1376).
    let (dock_box_a, dock_img_a) = image_at((1280, 1420));
    assert_eq!(dock_box_a, Point::from((1280, 1376)));

    // Moving horizontally along the clamped bottom edge keeps sprite buffer offset
    // identical, preserving hardware cursor cache hits without re-rendering.
    let (dock_box_b, dock_img_b) = image_at((1350, 1420));
    assert_eq!(dock_box_b, Point::from((1350, 1376)));
    assert!(unchanged(&dock_img_a, &dock_img_b));

    // Moving vertically inside the clamped bottom edge shifts the sprite inside
    // the clamped buffer, invalidating the cache so the slot re-renders.
    let (dock_box_c, dock_img_c) = image_at((1280, 1421));
    assert_eq!(dock_box_c, Point::from((1280, 1376)));
    assert!(!unchanged(&dock_img_a, &dock_img_c));

    // Negative hotspot near top-left clamps box_loc to (0, 0) and invalidates on shift.
    let (top_box_a, top_img_a) = image_at((-8, -4));
    let (top_box_b, top_img_b) = image_at((-7, -4));
    assert_eq!(top_box_a, Point::from((0, 0)));
    assert_eq!(top_box_b, Point::from((0, 0)));
    assert!(!unchanged(&top_img_a, &top_img_b));
}

#[test]
fn clamped_cursor_box_keeps_interior_positions_unshifted() {
    let mode_size = (2560, 1440);
    let display = Size::from((2560, 1440));
    let side = Size::from((64, 64));
    let turn = Transform::Normal;

    for pos in [(0, 0), (500, 300), (2496, 1376)] {
        let loc = Point::from(pos);
        assert_eq!(
            clamped_cursor_box(loc, side, turn, mode_size),
            Some((loc, on_panel(loc, side, turn, display)))
        );
    }
}
