use super::*;

fn rect(x: i32, y: i32, w: i32, h: i32) -> Rectangle<i32, Logical> {
    Rectangle::new((x, y).into(), (w, h).into())
}

#[test]
fn the_last_rectangle_holding_a_point_decides() {
    let region = RegionAttributes::from_ops([
        (RectangleKind::Add, rect(0, 0, 10, 10)),
        (RectangleKind::Subtract, rect(0, 0, 5, 5)),
        (RectangleKind::Add, rect(2, 2, 2, 2)),
    ]);
    assert!(!region.contains((0, 0)));
    assert!(region.contains((5, 5)));
    assert!(region.contains((2, 2)));
    assert!(!region.contains((20, 20)));
    assert!(!RegionAttributes::default().contains((0, 0)));
}

#[test]
fn shaped_scanlines_coalesce_and_hit_test_accurately() {
    let mut ops = Vec::new();
    for y in 0..2000 {
        ops.push((RectangleKind::Add, rect(y % 50, y, 100, 1)));
    }
    let region = RegionAttributes::from_ops(ops);
    assert!(region.contains((50, 0)));
    assert!(!region.contains((0, 1)));
    assert!(region.contains((49, 49)));
    assert!(!region.contains((48, 49)));
    assert_eq!(region.rects().count(), region.rect_count());
}

#[test]
fn region_respects_64k_rectangle_cap() {
    let mut ops = Vec::with_capacity(MAX_RECTS + 200);
    for i in 0..i32::try_from(MAX_RECTS + 200).unwrap() {
        let x = (i % 512) * 2;
        let y = (i / 512) * 2;
        ops.push((RectangleKind::Add, rect(x, y, 1, 1)));
    }
    let region = RegionAttributes::from_ops(ops);
    assert_eq!(region.rect_count(), MAX_RECTS);
    assert_eq!(region.rects().count(), MAX_RECTS);
}

#[test]
fn clone_shares_underlying_allocation_until_mutated() {
    let first = RegionAttributes::from_rects([rect(0, 0, 20, 20)]);
    let second = first.clone();
    assert!(Arc::ptr_eq(&first.0, &second.0));
}

#[test]
fn merged_wide_spans_do_not_overflow_rect_size() {
    let region = RegionAttributes::from_rects([
        rect(-1_500_000_000, -1_500_000_000, 1_500_000_000, 1_500_000_000),
        rect(0, -1_500_000_000, 1_500_000_000, 1_500_000_000),
        rect(-1_500_000_000, 0, 1_500_000_000, 1_500_000_000),
        rect(0, 0, 1_500_000_000, 1_500_000_000),
    ]);
    let rects: Vec<_> = region.rects().collect();
    assert_eq!(rects.len(), 1);
    assert_eq!(rects[0].size.w, i32::MAX);
    assert_eq!(rects[0].size.h, i32::MAX);
}

#[test]
fn subtract_at_rect_cap_never_leaves_subtracted_area_contained() {
    let mut ops = Vec::with_capacity(MAX_RECTS + 2);
    for i in 0..i32::try_from(MAX_RECTS).unwrap() {
        let x = (i % 256) * 20;
        let y = (i / 256) * 20;
        ops.push((RectangleKind::Add, rect(x, y, 10, 10)));
    }
    // Subtract inside a middle band (would vertically split and exceed MAX_RECTS)
    // and inside the last band with matching y (would split one span into two).
    let mid_cut = rect(4, 24, 2, 2);
    let last_y = (i32::try_from(MAX_RECTS - 1).unwrap() / 256) * 20;
    let last_cut = rect(4, last_y, 2, 10);
    ops.push((RectangleKind::Subtract, mid_cut));
    ops.push((RectangleKind::Subtract, last_cut));

    let region = RegionAttributes::from_ops(ops);
    assert!(region.rect_count() <= MAX_RECTS);
    assert_eq!(region.rects().count(), region.rect_count());
    assert!(!region.contains((4, 24)));
    assert!(!region.contains((5, 25)));
    assert!(!region.contains((4, last_y)));
    assert!(!region.contains((5, last_y + 5)));
}
