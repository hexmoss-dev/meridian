use super::*;

#[test]
fn a_large_window_lifts_no_further_than_small_ones() {
    let small = Rectangle::new((0.0, 0.0).into(), (200.0, 150.0).into());
    let large = Rectangle::new((0.0, 0.0).into(), (1800.0, 1000.0).into());
    for frame in [small, large] {
        let lifted = lift(frame);
        let reach = frame.loc.x - lifted.loc.x;
        assert!(reach > 0.0 && reach + HIGHLIGHT < GAP / 2.0, "{reach}");
    }
}

fn frame(x: i32, y: i32, w: i32, h: i32) -> Rectangle<i32, Logical> {
    Rectangle::new((x, y).into(), (w, h).into())
}

#[test]
fn windows_are_laid_out_apart_within_the_area() {
    let windows = [
        (WindowId(1), frame(0, 0, 400, 300)),
        (WindowId(2), frame(0, 0, 300, 400)),
        (WindowId(3), frame(0, 0, 600, 250)),
    ];
    let area = frame(48, 48, 864, 544);
    let placed = lay_out(&windows, area);
    assert_eq!(placed.len(), 3);
    for (id, at, _) in &placed {
        assert!(area.contains_rect(*at), "{id:?} at {at:?}");
        for (other, elsewhere, _) in &placed {
            assert!(
                id == other || !at.overlaps(*elsewhere),
                "{id:?} over {other:?}"
            );
        }
    }
    let height = |id: u32| {
        let (_, at, _) = placed
            .iter()
            .find(|(placed, _, _)| *placed == WindowId(id))
            .unwrap();
        at.size.h
    };
    assert!(height(2) > height(1) && height(1) > height(3), "{placed:?}");
}

#[test]
fn a_window_alone_is_shown_a_little_smaller_in_the_middle() {
    let placed = lay_out(
        &[(WindowId(1), frame(0, 0, 300, 200))],
        frame(0, 0, 1000, 800),
    );
    assert_eq!(placed[0].1, frame(358, 277, 285, 190));
}

#[test]
fn a_small_window_is_shown_larger_beside_a_large_one() {
    let placed = lay_out(
        &[
            (WindowId(1), frame(0, 0, 1800, 1000)),
            (WindowId(2), frame(1800, 0, 200, 150)),
        ],
        frame(0, 0, 1200, 700),
    );
    let scale = |index: usize, width: i32| f64::from(placed[index].1.size.w) / f64::from(width);
    assert!(scale(1, 200) > 1.3 * scale(0, 1800), "{placed:?}");
    assert!(scale(1, 200) <= MAX_SCALE);
}

#[test]
fn windows_of_a_row_stand_on_one_line() {
    let placed = lay_out(
        &[
            (WindowId(1), frame(0, 0, 400, 300)),
            (WindowId(2), frame(500, 0, 400, 500)),
        ],
        frame(0, 0, 1600, 900),
    );
    let bottom = |index: usize| placed[index].1.loc.y + placed[index].1.size.h;
    assert_eq!(placed[0].2, placed[1].2);
    assert!((bottom(0) - bottom(1)).abs() <= 1, "{placed:?}");
}

#[test]
fn the_strip_keeps_to_the_middle_and_fits_across() {
    let usable = frame(0, 32, 960, 608);
    let few = strip(usable, (960, 640).into(), 2, 2);
    assert_eq!(
        few,
        [
            Rectangle::new((364.0, 56.0).into(), (108.0, 72.0).into()),
            Rectangle::new((488.0, 56.0).into(), (108.0, 72.0).into()),
        ]
    );
    let many = strip(usable, (960, 640).into(), 12, 12);
    let across = many[0].merge(many[11]);
    assert!(usable.to_f64().contains_rect(across), "{across:?}");
    for pair in many.windows(2) {
        assert!(!pair[0].overlaps(pair[1]), "{pair:?}");
    }
}

#[test]
fn strip_adds_a_wider_separator_gap_before_the_first_stream() {
    let usable = frame(0, 32, 960, 608);
    let thumbs = strip(usable, (960, 640).into(), 4, 2);
    let gap = |left: usize, right: usize| {
        thumbs[right].loc.x - (thumbs[left].loc.x + thumbs[left].size.w)
    };
    let ordinary_gap = gap(0, 1);
    let boundary_gap = gap(1, 2);
    let stream_gap = gap(2, 3);
    assert!(
        boundary_gap > ordinary_gap + 10.0,
        "ordinary={ordinary_gap}, boundary={boundary_gap}"
    );
    assert!((stream_gap - ordinary_gap).abs() < 1e-6);

    let many = strip(usable, (960, 640).into(), 12, 10);
    let across = many[0].merge(many[11]);
    assert!(usable.to_f64().contains_rect(across), "{across:?}");
    for pair in many.windows(2) {
        assert!(!pair[0].overlaps(pair[1]), "{pair:?}");
    }
    let many_ordinary = many[1].loc.x - (many[0].loc.x + many[0].size.w);
    let many_boundary = many[10].loc.x - (many[9].loc.x + many[9].size.w);
    assert!(many_boundary > many_ordinary + 1.0);
}

#[test]
fn windows_at_one_place_go_in_the_order_they_opened_in() {
    let order = |stacked: [u32; 3], offset: i32| {
        let windows: Vec<_> = stacked
            .iter()
            .enumerate()
            .map(|(index, &id)| {
                let step = offset * i32::try_from(index).unwrap();
                (WindowId(id), frame(step, step, 800, 600))
            })
            .collect();
        let mut placed = lay_out(&windows, frame(0, 0, 1600, 900));
        placed.sort_by_key(|(_, at, row)| (*row, at.loc.x));
        placed
            .into_iter()
            .map(|(id, _, _)| id.0)
            .collect::<Vec<_>>()
    };
    assert_eq!(order([3, 1, 2], 0), [1, 2, 3]);
    assert_eq!(order([2, 3, 1], 0), [1, 2, 3]);
    // Cascaded, a little apart.
    assert_eq!(order([3, 1, 2], 24), [1, 2, 3]);
}

#[test]
fn wide_windows_go_in_rows() {
    let windows: Vec<_> = (0..4)
        .map(|index: i32| {
            (
                WindowId(index.unsigned_abs()),
                frame(0, index * 10, 800, 300),
            )
        })
        .collect();
    let placed = lay_out(&windows, frame(0, 0, 1000, 800));
    let rows: std::collections::HashSet<usize> = placed.iter().map(|(_, _, row)| *row).collect();
    assert!(rows.len() > 1);
}

#[test]
fn stage_fills_usable_width_and_keeps_clear_of_strip_and_bottom() {
    let usable = frame(0, 32, 1920, 1048);
    let plain = stage(usable, false, f64::from(MARGIN));
    assert_eq!(plain.loc.x, f64::from(MARGIN));
    assert_eq!(plain.size.w, f64::from(1920 - 2 * MARGIN));
    assert_eq!(plain.loc.y, f64::from(32 + MARGIN));

    let with_strip = stage(usable, true, f64::from(MARGIN));
    let under = f64::from(32 + STRIP_TOP + WORKSPACE_HEIGHT + STRIP_BELOW);
    assert_eq!(with_strip.loc.y, under);
    assert!(plain.size.h > with_strip.size.h);

    let stream = stream_frame(with_strip, (1920, 1080).into());
    let aspect = stream.size.w / stream.size.h;
    assert!((aspect - 1920.0 / 1080.0).abs() < 0.02, "{stream:?}");
    assert!(with_strip.contains_rect(stream), "{stream:?}");
}

#[test]
fn spread_centered_places_focused_window_at_center_front_without_overlap() {
    let area = frame(48, 128, 1184, 520);
    let windows = [
        (WindowId(1), frame(0, 34, 1280, 686)),
        (WindowId(2), frame(80, 90, 550, 460)),
        (WindowId(3), frame(500, 120, 640, 450)),
        (WindowId(4), frame(180, 140, 510, 420)),
        (WindowId(5), frame(620, 80, 520, 400)),
    ];
    let placed = spread_centered(&windows, Some(WindowId(5)), area);
    assert_eq!(placed.len(), 5);
    for (id, at, _) in &placed {
        assert!(area.contains_rect(*at), "{id:?} outside area: {at:?}");
        for (other, elsewhere, _) in &placed {
            assert!(
                id == other || !at.overlaps(*elsewhere),
                "{id:?} overlaps {other:?}"
            );
        }
    }
    let (_, focused_rect, focused_row) = placed
        .iter()
        .find(|(id, _, _)| *id == WindowId(5))
        .expect("focused placed");
    assert_eq!(*focused_row, 1, "focused window sits in front row");
    let stage_cx = f64::from(area.loc.x) + f64::from(area.size.w) * 0.5;
    let focused_cx = f64::from(focused_rect.loc.x) + f64::from(focused_rect.size.w) * 0.5;
    assert!(
        (focused_cx - stage_cx).abs() < 80.0,
        "focused window should be centered: {focused_cx} vs {stage_cx}"
    );

    // Many windows (9) split cleanly across balanced back rows plus the centered front row.
    let many: Vec<_> = (1..=9)
        .map(|id| {
            (
                WindowId(id),
                frame(i32::try_from(id).unwrap() * 80, 80, 640, 440),
            )
        })
        .collect();
    let placed_many = spread_centered(&many, Some(WindowId(5)), area);
    assert_eq!(placed_many.len(), 9);
    let max_row = placed_many.iter().map(|&(_, _, r)| r).max().unwrap();
    assert_eq!(
        max_row, 2,
        "9 windows should form 2 back rows + 1 front row"
    );
    for (id, at, _) in &placed_many {
        assert!(area.contains_rect(*at), "{id:?} outside area: {at:?}");
        for (other, elsewhere, _) in &placed_many {
            assert!(
                id == other || !at.overlaps(*elsewhere),
                "{id:?} overlaps {other:?}"
            );
        }
    }
}

#[test]
fn dock_clear_area_reserves_bottom_left_and_right_docks_without_double_counting() {
    let area = frame(0, 0, 1920, 1080);
    let top_bar_only = frame(0, 32, 1920, 1048);

    // Hidden dock leaves usable untouched.
    assert_eq!(dock_clear_area(area, top_bar_only, None), top_bar_only);

    // Autohide/Dodge bottom dock (exclusive_zone = 0, reach = 72).
    let bottom_clear = dock_clear_area(area, top_bar_only, Some((DockEdge::Bottom, 72)));
    assert_eq!(bottom_clear, frame(0, 32, 1920, 976));

    // Always-visible bottom dock (usable already excluded 60, plate reaches 72).
    let bottom_excl = frame(0, 32, 1920, 988);
    assert_eq!(
        dock_clear_area(area, bottom_excl, Some((DockEdge::Bottom, 72))),
        frame(0, 32, 1920, 976)
    );

    // Left and right docks reserve horizontal room cleanly.
    let left_clear = dock_clear_area(area, top_bar_only, Some((DockEdge::Left, 72)));
    assert_eq!(left_clear, frame(72, 32, 1848, 1048));
    let right_clear = dock_clear_area(area, top_bar_only, Some((DockEdge::Right, 72)));
    assert_eq!(right_clear, frame(0, 32, 1848, 1048));

    // Hovered bottom-row MagneticFan card + lift + title pill stay strictly above a bottom dock.
    let dock_top = f64::from(area.size.h - 72);
    let bottom_stage = stage(bottom_clear, true, BOTTOM_CLEARANCE);
    let windows = [
        (WindowId(1), frame(0, 32, 1200, 720)),
        (WindowId(2), frame(80, 80, 900, 620)),
        (WindowId(3), frame(300, 120, 1000, 680)),
        (WindowId(4), frame(500, 100, 960, 640)),
        (WindowId(5), frame(200, 140, 1100, 700)),
    ];
    let placed = spread_centered(&windows, Some(WindowId(5)), bottom_stage.to_i32_round());
    let pill_size = Size::from((220.0, 32.0));
    for (_, card, _) in placed {
        let lifted = lift(card.to_f64());
        assert!(
            lifted.loc.y + lifted.size.h + HIGHLIGHT < dock_top,
            "hovered card {lifted:?} overlapped bottom dock at y={dock_top}"
        );
        let pill = crate::overview::title_pill_rect(lifted, pill_size, bottom_clear);
        assert!(
            pill.loc.y + pill.size.h <= dock_top - crate::overview::title::TITLE_BELOW + 1e-6,
            "title pill {pill:?} overlapped bottom dock at y={dock_top}"
        );
        assert!(
            pill.loc.y >= lifted.loc.y + lifted.size.h,
            "title pill {pill:?} was pushed back over lifted card {lifted:?}"
        );
    }

    // Left and right dock stages and strips stay clear of the vertical dock plate.
    for (edge, clear) in [(DockEdge::Left, left_clear), (DockEdge::Right, right_clear)] {
        let side_stage = stage(clear, true, BOTTOM_CLEARANCE);
        let side_strip = strip(clear, area.size, 3, 3);
        assert!(clear.to_f64().contains_rect(side_stage), "{edge:?}");
        for thumb in side_strip {
            assert!(clear.to_f64().contains_rect(thumb), "{edge:?}: {thumb:?}");
        }
    }
}

fn assert_single_row_left_to_right(
    placed: &[(WindowId, Rectangle<i32, Logical>, usize)],
    area: Rectangle<i32, Logical>,
    expected_ids: &[WindowId],
) {
    let ids: Vec<WindowId> = placed.iter().map(|&(id, _, _)| id).collect();
    assert_eq!(ids, expected_ids, "unexpected order: {placed:?}");
    for (id, at, row) in placed {
        assert_eq!(*row, 0, "{id:?} not on single row");
        assert!(area.contains_rect(*at), "{id:?} outside area: {at:?}");
    }
    for pair in placed.windows(2) {
        let (_, left, _) = pair[0];
        let (_, right, _) = pair[1];
        assert!(
            left.loc.x + left.size.w < right.loc.x,
            "expected strict left-to-right placement: {left:?} vs {right:?}"
        );
    }
}

type WindowFrame = (WindowId, Rectangle<i32, Logical>);

fn assert_pair_keeps_order_and_emphasis(
    cases: &[([WindowFrame; 2], WindowId)],
    area: Rectangle<i32, Logical>,
    expected_ids: [WindowId; 2],
) {
    for &(input, focused) in cases {
        let placed = spread_centered(&input, Some(focused), area);
        assert_single_row_left_to_right(&placed, area, &expected_ids);
        let focused_rect = placed.iter().find(|&&(id, _, _)| id == focused).unwrap().1;
        let other_rect = placed.iter().find(|&&(id, _, _)| id != focused).unwrap().1;
        assert!(
            focused_rect.size.w > other_rect.size.w && focused_rect.size.h > other_rect.size.h,
            "focused window should keep emphasis: {focused_rect:?} vs {other_rect:?}"
        );
        assert!(
            center(focused_rect).y > center(other_rect).y,
            "focused window should keep forward row emphasis: {focused_rect:?} vs {other_rect:?}"
        );
    }
}

#[test]
fn spread_centered_pair_keeps_left_to_right_order_across_focus_changes() {
    let area = frame(48, 128, 1184, 520);
    // Spatial order (WindowId(2) left, WindowId(1) right) differs from WindowId order.
    let left = (WindowId(2), frame(20, 40, 620, 700));
    let right = (WindowId(1), frame(660, 40, 620, 700));

    assert_pair_keeps_order_and_emphasis(
        &[
            ([left, right], right.0),
            ([right, left], right.0),
            ([left, right], left.0),
            ([right, left], left.0),
        ],
        area,
        [left.0, right.0],
    );
}

#[test]
fn spread_centered_overlapping_pair_keeps_window_id_order_across_focus_changes() {
    let area = frame(48, 128, 1184, 520);
    let first = (WindowId(1), frame(0, 32, 1280, 688));
    let second = (WindowId(2), frame(0, 32, 1280, 688));
    let cascaded = (WindowId(2), frame(24, 56, 1280, 688));

    assert_pair_keeps_order_and_emphasis(
        &[
            ([first, second], second.0),
            ([second, first], first.0),
            ([cascaded, first], cascaded.0),
            ([first, cascaded], first.0),
        ],
        area,
        [WindowId(1), WindowId(2)],
    );
}

#[test]
fn spread_centered_trio_centers_any_focused_window() {
    let area = frame(48, 128, 1184, 520);
    let windows = [
        (WindowId(1), frame(0, 40, 420, 680)),
        (WindowId(2), frame(440, 40, 420, 680)),
        (WindowId(3), frame(880, 40, 420, 680)),
    ];
    let stage_cx = f64::from(area.loc.x) + f64::from(area.size.w) * 0.5;

    for (focused, left, right) in [
        (WindowId(1), WindowId(2), WindowId(3)),
        (WindowId(2), WindowId(1), WindowId(3)),
        (WindowId(3), WindowId(1), WindowId(2)),
    ] {
        let placed = spread_centered(&windows, Some(focused), area);
        assert_single_row_left_to_right(&placed, area, &[left, focused, right]);
        let middle = placed[1].1;
        let middle_cx = f64::from(middle.loc.x) + f64::from(middle.size.w) * 0.5;
        assert!(
            (middle_cx - stage_cx).abs() < 2.0,
            "focused window should be centered: {middle_cx} vs {stage_cx}"
        );
        assert!(middle.size.w > placed[0].1.size.w && middle.size.w > placed[2].1.size.w);
    }
}
