use crate::{
    compositor::{RectangleKind, RegionAttributes},
    geometry::Physical,
};

use super::*;

fn logical(x: i32, y: i32, w: i32, h: i32) -> Rectangle<i32, Logical> {
    Rectangle::new((x, y).into(), (w, h).into())
}

#[test]
fn a_buffer_without_alpha_is_opaque_whole_whatever_its_region_says() {
    let attributes = SurfaceAttributes::default();
    assert_eq!(
        opaque_of(false, &attributes, (40, 30).into()),
        vec![logical(0, 0, 40, 30)]
    );
    assert_eq!(opaque_of(true, &attributes, (40, 30).into()), []);
}

#[test]
fn an_opaque_region_adds_and_subtracts_in_order_cut_to_the_surface() {
    let attributes = SurfaceAttributes {
        opaque_region: Some(RegionAttributes::from_ops([
            (RectangleKind::Add, logical(-10, 0, 60, 30)),
            (RectangleKind::Subtract, logical(10, 10, 10, 10)),
            (RectangleKind::Add, logical(12, 12, 2, 2)),
        ])),
        ..SurfaceAttributes::default()
    };
    let opaque = opaque_of(true, &attributes, (40, 30).into());
    let area: i32 = opaque.iter().map(|rect| rect.size.w * rect.size.h).sum();
    assert_eq!(area, 40 * 30 - 100 + 4);
    assert!(
        opaque
            .iter()
            .all(|rect| logical(0, 0, 40, 30).contains_rect(*rect))
    );
    assert!(!opaque.iter().any(|rect| rect.contains((15, 15))));
    assert!(opaque.iter().any(|rect| rect.contains((12, 12))));
}

#[test]
fn a_region_of_many_rectangles_is_opaque_in_a_few_pieces_within_it() {
    let mut rects: Vec<(RectangleKind, Rectangle<i32, Logical>)> = (0..100_000)
        .map(|at| (RectangleKind::Add, logical(at % 400, at / 400, 1, 1)))
        .collect();
    rects.push((RectangleKind::Subtract, logical(0, 0, 10, 1)));
    let attributes = SurfaceAttributes {
        opaque_region: Some(RegionAttributes::from_ops(rects)),
        ..SurfaceAttributes::default()
    };
    let opaque = opaque_of(true, &attributes, (400, 300).into());
    assert_ne!(opaque, []);
    assert!(opaque.len() <= MAX_OPAQUE, "{} pieces", opaque.len());
    assert!(
        opaque
            .iter()
            .all(|rect| logical(10, 0, 390, 300).contains_rect(*rect)
                || logical(0, 1, 400, 299).contains_rect(*rect))
    );
}

#[test]
fn surface_damage_lands_in_the_part_of_the_buffer_a_viewport_shows() {
    let view = View {
        src: Rectangle::new((100.0, 50.0).into(), (200.0, 100.0).into()),
        dst: (400, 200).into(),
        offset: Point::default(),
    };
    assert_eq!(
        view.shown(logical(40, 20, 40, 20)),
        Some(Rectangle::new((120.0, 60.0).into(), (20.0, 10.0).into()))
    );
}

#[test]
fn zero_extent_view_avoids_nan_and_infinite_damage() {
    let zero_dst = View {
        src: Rectangle::new((0.0, 0.0).into(), (1.0, 1.0).into()),
        dst: (0, 1).into(),
        offset: Point::default(),
    };
    assert_eq!(zero_dst.shown(logical(0, 0, 1, 1)), None);

    let zero_src = View {
        src: Rectangle::new((0.0, 0.0).into(), (0.0, 1.0).into()),
        dst: (1, 1).into(),
        offset: Point::default(),
    };
    assert_eq!(zero_src.shown(logical(0, 0, 1, 1)), None);

    let whole = Rectangle::<i32, Buffer>::from_size((1, 1).into());
    assert_eq!(
        damage_to_buffer(
            &Damage::Surface(logical(0, 0, 1, 1)),
            &zero_dst,
            2,
            Transform::Normal,
            (0.0, 0.0).into(),
            whole,
        ),
        Some(whole)
    );
    assert_eq!(
        damage_to_buffer(
            &Damage::Surface(logical(0, 0, 0, 1)),
            &zero_dst,
            2,
            Transform::Normal,
            (0.0, 0.0).into(),
            whole,
        ),
        None
    );
}

#[test]
fn non_multiple_buffer_extent_preserves_fractional_edge_texel() {
    let mut state = State::new();
    state.size = (1001, 751).into();
    state.scale = 2;
    state.transform = Transform::Normal;
    assert_eq!(state.buffer_extent(), Size::from((500.5, 375.5)));

    let view = View {
        src: Rectangle::from_size(state.buffer_extent()),
        dst: (500, 375).into(),
        offset: Point::default(),
    };
    let whole = Rectangle::<i32, Buffer>::from_size(state.size);
    assert_eq!(
        damage_to_buffer(
            &Damage::Surface(logical(0, 0, 500, 375)),
            &view,
            state.scale,
            state.transform,
            state.buffer_extent(),
            whole,
        ),
        Some(whole)
    );
}

#[test]
fn fractional_scale_overshoot_snaps_to_exact_output_for_1_to_1_and_opacity() {
    let zero = Point::<f64, Physical>::default();
    let area_2880 = Rectangle::<i32, Physical>::from_size((2880, 1800).into());
    let shown_2880 = Size::<f64, Physical>::from((1646.0 * 1.75, 1029.0 * 1.75));
    let raw_2880 = Rectangle::from_size((2881, 1801).into());

    let s175 = Scale::from(1.75);
    // Native 2880x1800 buffer keeps its full source and zero texel margin.
    let native_src = Rectangle::<f64, Buffer>::from_size((2880.0, 1800.0).into());
    let snapped = snap_output_overshoot(
        zero,
        raw_2880,
        shown_2880,
        s175,
        Some(area_2880),
        Some((native_src, Transform::Normal)),
    );
    assert_eq!(snapped.geometry, area_2880);
    assert_eq!(snapped.shown, (2880.0, 1800.0).into());
    assert_eq!(snapped.src, Some(native_src));
    assert_eq!(
        super::super::texel_margin((snapped.shown.w / 2880.0, snapped.shown.h / 1800.0)),
        (0.0, 0.0)
    );

    // 2881x1801 overshot buffer crops 1 texel along the inverse transform.
    let turned_src = Rectangle::<f64, Buffer>::from_size((1801.0, 2881.0).into());
    let snapped = snap_output_overshoot(
        zero,
        raw_2880,
        shown_2880,
        s175,
        Some(area_2880),
        Some((turned_src, Transform::_270)),
    );
    assert_eq!(snapped.geometry, area_2880);
    let cropped = snapped.src.expect("cropped source");
    assert_eq!(
        Transform::_270.transform_size(cropped.size),
        Size::from((2880.0, 1800.0))
    );

    // 2560x1440 at 1.75 rounds to 2560x1440 yet carries subpixel overshoot.
    let area_1440 = Rectangle::<i32, Physical>::from_size((2560, 1440).into());
    let shown_1440 = Size::<f64, Physical>::from((1463.0 * 1.75, 823.0 * 1.75));
    let snapped = snap_output_overshoot(zero, area_1440, shown_1440, s175, Some(area_1440), None);
    assert_eq!(snapped.geometry, area_1440);
    assert_eq!(snapped.shown, (2560.0, 1440.0).into());

    // Sliding surfaces away from the origin keep their unclipped geometry.
    let shifted = Point::<f64, Physical>::from((0.25, 0.0));
    let snapped = snap_output_overshoot(shifted, raw_2880, shown_2880, s175, Some(area_2880), None);
    assert_eq!(snapped.geometry, raw_2880);
}

#[test]
fn fractional_scale_undershoot_snaps_to_exact_output_without_snapping_smaller_windows() {
    let zero = Point::<f64, Physical>::default();
    let area_1080 = Rectangle::<i32, Physical>::from_size((1920, 1080).into());

    // 1920x1080 at 1.75x: logical 1097x617 -> shown 1919.75x1079.75 (subpixel undershoot).
    let snapped = snap_output_overshoot(
        zero,
        area_1080,
        (1097.0 * 1.75, 617.0 * 1.75).into(),
        Scale::from(1.75),
        Some(area_1080),
        None,
    );
    assert_eq!(snapped.geometry, area_1080);
    assert_eq!(snapped.shown, (1920.0, 1080.0).into());

    // 1920x1080 at 2.25x: logical 853x480 -> shown 1919.25x1080 (full-pixel undershoot).
    let native_src = Rectangle::<f64, Buffer>::from_size((1920.0, 1080.0).into());
    let snapped = snap_output_overshoot(
        zero,
        Rectangle::from_size((1919, 1080).into()),
        (853.0 * 2.25, 480.0 * 2.25).into(),
        Scale::from(2.25),
        Some(area_1080),
        Some((native_src, Transform::Normal)),
    );
    assert_eq!(snapped.geometry, area_1080);
    assert_eq!(snapped.shown, (1920.0, 1080.0).into());
    assert_eq!(snapped.src, Some(native_src));

    // 2880x1800 at 2.75x: logical 1047x655 -> shown 2879.25x1801.25.
    let area_2880 = Rectangle::<i32, Physical>::from_size((2880, 1800).into());
    let snapped = snap_output_overshoot(
        zero,
        Rectangle::from_size((2879, 1801).into()),
        (1047.0 * 2.75, 655.0 * 2.75).into(),
        Scale::from(2.75),
        Some(area_2880),
        None,
    );
    assert_eq!(snapped.geometry, area_2880);
    assert_eq!(snapped.shown, (2880.0, 1800.0).into());

    // An intentionally 1 px smaller window at 1.0x must not snap.
    let small = Rectangle::from_size((1919, 1080).into());
    let snapped = snap_output_overshoot(
        zero,
        small,
        (1919.0, 1080.0).into(),
        Scale::from(1.0),
        Some(area_1080),
        None,
    );
    assert_eq!(snapped.geometry, small);
}
