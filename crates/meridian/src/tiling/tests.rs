use super::*;

fn output() -> Rectangle<i32, Logical> {
    Rectangle::new((0, 0).into(), (1000, 800).into())
}

fn alone(point: (f64, f64)) -> Option<Snap> {
    snap_at(point.into(), output(), output(), false, |_| false)
}

#[test]
fn edges_take_halves_and_the_top_maximizes() {
    assert_eq!(alone((0.0, 400.0)), Some(Snap::Tile(Tile::LEFT)));
    assert_eq!(alone((999.0, 400.0)), Some(Snap::Tile(Tile::RIGHT)));
    assert_eq!(alone((500.0, 0.0)), Some(Snap::Maximize));
    assert_eq!(alone((500.0, 799.0)), None);
    assert_eq!(alone((500.0, 400.0)), None);
}

#[test]
fn corners_take_quarters_from_either_edge() {
    assert_eq!(alone((0.0, 50.0)), Some(Snap::Tile(Tile::TOP_LEFT)));
    assert_eq!(alone((50.0, 0.0)), Some(Snap::Tile(Tile::TOP_LEFT)));
    assert_eq!(alone((999.0, 790.0)), Some(Snap::Tile(Tile::BOTTOM_RIGHT)));
    assert_eq!(alone((950.0, 799.0)), Some(Snap::Tile(Tile::BOTTOM_RIGHT)));
    assert_eq!(alone((0.0, 700.0)), Some(Snap::Tile(Tile::BOTTOM_LEFT)));
}

#[test]
fn an_edge_another_output_goes_on_from_is_no_wall() {
    let right_of = |point: Point<f64, Logical>| point.x >= 1000.0;
    assert_eq!(
        snap_at((999.0, 400.0).into(), output(), output(), false, right_of),
        None
    );
    assert_eq!(
        snap_at((0.0, 400.0).into(), output(), output(), false, right_of),
        Some(Snap::Tile(Tile::LEFT))
    );
}

#[test]
fn tiles_split_odd_sizes_without_a_gap() {
    let area = Rectangle::new((10, 30).into(), (1001, 701).into());
    let left = Tile::LEFT.area(area, TileGaps::default());
    let right = Tile::RIGHT.area(area, TileGaps::default());
    assert_eq!(left.loc.x + left.size.w, right.loc.x);
    assert_eq!(right.loc.x + right.size.w, 1011);
    let top = Tile::TOP_RIGHT.area(area, TileGaps::default());
    let bottom = Tile::BOTTOM_RIGHT.area(area, TileGaps::default());
    assert_eq!(top.loc.y + top.size.h, bottom.loc.y);
    assert_eq!(bottom.loc.y + bottom.size.h, 731);
}

#[test]
fn tiles_keep_room_between_them_and_around_them() {
    let area = Rectangle::new((0, 0).into(), (1000, 800).into());
    let gaps = TileGaps { inner: 8, outer: 8 };
    let left = Tile::LEFT.area(area, gaps);
    let right = Tile::RIGHT.area(area, gaps);
    assert_eq!((left.loc.x, left.loc.y), (8, 8));
    assert_eq!(right.loc.x - (left.loc.x + left.size.w), 8);
    assert_eq!(right.loc.x + right.size.w, 992);
    assert_eq!(left.size.h, 784);
    let [first, middle, last] =
        [Tile::LEFT_THIRD, Tile::MIDDLE_THIRD, Tile::RIGHT_THIRD].map(|tile| tile.area(area, gaps));
    assert_eq!(middle.loc.x - (first.loc.x + first.size.w), 8);
    assert_eq!(last.loc.x - (middle.loc.x + middle.size.w), 8);
    let quarter = Tile::BOTTOM_RIGHT.area(area, gaps);
    let above = Tile::TOP_RIGHT.area(area, gaps);
    assert_eq!(quarter.loc.y - (above.loc.y + above.size.h), 8);
    assert_eq!(quarter.loc.y + quarter.size.h, 792);
}

#[test]
fn a_half_takes_the_room_tiles_facing_it_leave() {
    let column = Cut::of(7, 10);
    let narrow = [Tile::TOP_RIGHT, Tile::BOTTOM_RIGHT].map(|tile| Tile {
        left: column,
        ..tile
    });
    assert_eq!(Tile::LEFT.beside(narrow), Tile::across(Cut::START, column));
    // Facing nothing, it stays a half; beside a quarter, it grows only
    // where that quarter is.
    assert_eq!(Tile::LEFT.beside([]), Tile::LEFT);
    assert_eq!(
        Tile::LEFT.beside([narrow[0]]),
        Tile::across(Cut::START, column)
    );
    let below = Tile::BOTTOM_LEFT.down(Cut::of(6, 10), Cut::END);
    assert_eq!(
        Tile::TOP_LEFT.beside([below]),
        Tile::LEFT.down(Cut::START, Cut::of(6, 10))
    );
}

#[test]
fn a_half_dropped_where_a_narrower_tile_lies_against_that_edge_goes_over_it() {
    let narrow = Tile::across(Cut::START, Cut::of(4, 10));
    let beside = Tile::across(Cut::of(4, 10), Cut::END);
    assert_eq!(Tile::LEFT.beside([narrow]), narrow);
    assert_eq!(Tile::LEFT.beside([narrow, beside]), narrow);
    let narrow_right = Tile::across(Cut::of(6, 10), Cut::END);
    assert_eq!(Tile::RIGHT.beside([narrow_right]), narrow_right);
    // Short of the edge, the room between it and the edge.
    let inside = Tile::across(Cut::of(6, 10), Cut::of(8, 10));
    assert_eq!(
        Tile::RIGHT.beside([inside]),
        Tile::across(Cut::of(8, 10), Cut::END)
    );
    let quarter = Tile::LEFT.down(Cut::START, Cut::of(1, 2));
    let narrow_quarter = Tile::across(Cut::START, Cut::of(4, 10)).down(Cut::START, Cut::of(1, 2));
    assert_eq!(quarter.beside([narrow_quarter]), narrow_quarter);
}

#[test]
fn a_tile_resized_is_laid_where_it_was_resized_to() {
    let area = Rectangle::new((0, 0).into(), (1000, 800).into());
    let gaps = TileGaps { inner: 8, outer: 8 };
    for frame in [
        Rectangle::new((8, 8).into(), (551, 390).into()),
        Rectangle::new((567, 406).into(), (425, 386).into()),
        Tile::TOP_RIGHT.area(area, gaps),
    ] {
        assert_eq!(Tile::at(frame, area, gaps).area(area, gaps), frame);
    }
}

#[test]
fn edges_dragged_carry_the_tiles_along_them() {
    let area = Rectangle::new((0, 0).into(), (1000, 800).into());
    let gaps = TileGaps { inner: 8, outer: 8 };
    let [main, above, below] = [WindowId(1), WindowId(2), WindowId(3)];
    let tiles = [
        (main, Tile::LEFT.area(area, gaps)),
        (above, Tile::TOP_RIGHT.area(area, gaps)),
        (below, Tile::BOTTOM_RIGHT.area(area, gaps)),
    ];
    let edges = |left, right, top, bottom| Edges {
        left,
        right,
        top,
        bottom,
        centred: false,
    };
    let (left, right) = (
        edges(true, false, false, false),
        edges(false, true, false, false),
    );
    let (top, bottom) = (
        edges(false, false, true, false),
        edges(false, false, false, true),
    );
    // From beside the upper one, the lower one comes along too.
    assert_eq!(
        along_edges(above, left, &tiles, 8),
        [(main, right), (above, left), (below, left)]
    );
    assert_eq!(
        along_edges(below, top, &tiles, 8),
        [(above, bottom), (below, top)]
    );
    // Against the output's edges, none, and a corner keeps the edge
    // with tiles across.
    assert_eq!(along_edges(main, left, &tiles, 8), []);
    assert_eq!(
        along_edges(main, edges(false, true, false, true), &tiles, 8),
        [(main, right), (above, left), (below, left)]
    );
}

#[test]
fn an_edge_between_quarters_carries_those_lined_up_along_it() {
    let area = Rectangle::new((0, 0).into(), (1000, 800).into());
    let gaps = TileGaps { inner: 8, outer: 8 };
    let ids = [WindowId(1), WindowId(2), WindowId(3), WindowId(4)];
    let tiles: Vec<(WindowId, Rectangle<i32, Logical>)> = ids
        .into_iter()
        .zip([
            Tile::TOP_LEFT,
            Tile::TOP_RIGHT,
            Tile::BOTTOM_LEFT,
            Tile::BOTTOM_RIGHT,
        ])
        .map(|(id, tile)| (id, tile.area(area, gaps)))
        .collect();
    let right = Edges {
        right: true,
        ..Edges::default()
    };
    let left = Edges {
        left: true,
        ..Edges::default()
    };
    let mut followed = along_edges(ids[0], right, &tiles, 8);
    followed.sort_by_key(|&(id, _)| id);
    assert_eq!(
        followed,
        [
            (ids[0], right),
            (ids[1], left),
            (ids[2], right),
            (ids[3], left)
        ]
    );
    // Moved out of line, the lower two no longer follow.
    let mut apart = tiles.clone();
    apart[2].1.size.w -= 60;
    apart[3].1.loc.x -= 60;
    apart[3].1.size.w += 60;
    assert_eq!(
        along_edges(ids[0], right, &apart, 8),
        [(ids[0], right), (ids[1], left)]
    );
}

#[test]
fn thirds_meet_and_two_thirds_end_where_a_third_begins() {
    let area = Rectangle::new((10, 30).into(), (1001, 700).into());
    let [left, middle, right] = [Tile::LEFT_THIRD, Tile::MIDDLE_THIRD, Tile::RIGHT_THIRD]
        .map(|tile| tile.area(area, TileGaps::default()));
    assert_eq!(left.loc.x, 10);
    assert_eq!(left.loc.x + left.size.w, middle.loc.x);
    assert_eq!(middle.loc.x + middle.size.w, right.loc.x);
    assert_eq!(right.loc.x + right.size.w, 1011);
    assert_eq!(middle.size.h, 700);
    let wide = Tile::LEFT_TWO_THIRDS.area(area, TileGaps::default());
    assert_eq!(wide.loc.x + wide.size.w, right.loc.x);
    assert_eq!(
        Tile::RIGHT_TWO_THIRDS.area(area, TileGaps::default()).loc.x,
        middle.loc.x
    );
}

#[test]
fn touch_edges_use_wider_threshold_and_top_bar_zone() {
    let full = output();
    let with_bar = Rectangle::new((0, 32).into(), (1000, 768).into());
    let pointer = |point: (f64, f64)| snap_at(point.into(), full, with_bar, false, |_| false);
    let touch = |point: (f64, f64)| snap_at(point.into(), full, with_bar, true, |_| false);

    // Pointer keeps 2 px walls and ignores the top bar interior.
    assert_eq!(pointer((500.0, 1.0)), Some(Snap::Maximize));
    assert_eq!(pointer((500.0, 2.0)), None);
    assert_eq!(pointer((500.0, 20.0)), None);
    assert_eq!(pointer((10.0, 400.0)), None);
    assert_eq!(pointer((985.0, 400.0)), None);
    assert_eq!(pointer((950.0, 785.0)), None);

    // Touch triggers Maximize across the whole top bar zone and 24 px side/corner zones.
    assert_eq!(touch((500.0, 31.0)), Some(Snap::Maximize));
    assert_eq!(touch((500.0, 32.0)), None);
    assert_eq!(touch((50.0, 20.0)), Some(Snap::Tile(Tile::TOP_LEFT)));
    assert_eq!(touch((950.0, 20.0)), Some(Snap::Tile(Tile::TOP_RIGHT)));
    assert_eq!(touch((23.0, 400.0)), Some(Snap::Tile(Tile::LEFT)));
    assert_eq!(touch((24.0, 400.0)), None);
    assert_eq!(touch((976.0, 400.0)), Some(Snap::Tile(Tile::RIGHT)));
    assert_eq!(touch((975.0, 400.0)), None);
    assert_eq!(touch((950.0, 776.0)), Some(Snap::Tile(Tile::BOTTOM_RIGHT)));
    assert_eq!(touch((950.0, 775.0)), None);
    assert_eq!(touch((500.0, 776.0)), None);

    // Without a top bar, top touch zone falls back to 24 px.
    assert_eq!(
        snap_at((500.0, 23.0).into(), full, full, true, |_| false),
        Some(Snap::Maximize)
    );
    assert_eq!(
        snap_at((500.0, 24.0).into(), full, full, true, |_| false),
        None
    );

    // Shared seam with a neighbor output above does not snap.
    let stacked_above = |point: Point<f64, Logical>| point.y < 0.0;
    assert_eq!(
        snap_at((500.0, 10.0).into(), full, with_bar, true, stacked_above),
        None
    );
}

#[test]
fn snapping_retarget_preserves_velocity_and_reduced_motion_fades_in_place() {
    use std::time::Duration;

    use crate::outputs::{Mode, PhysicalProperties, Subpixel};

    let out = Output::new(
        "DP-1".to_owned(),
        PhysicalProperties {
            size: Size::from((0, 0)),
            subpixel: Subpixel::Unknown,
            make: String::new(),
            model: String::new(),
            serial_number: String::new(),
        },
    );
    out.change_current_state(
        Some(Mode {
            size: Size::from((1000, 800)),
            refresh: 60_000,
        }),
        None,
        None,
        Some(Point::from((0, 0))),
    );
    let start = Instant::now();
    let window_frame = Rectangle::new((200, 150).into(), (400, 300).into());
    let mut snapping = Snapping::new(
        WindowId(1),
        out.clone(),
        Snap::Tile(Tile::LEFT),
        TileGaps::default(),
        window_frame,
        start,
        Animations::default(),
    );
    let mid = start + Duration::from_millis(40);
    let rate_before = snapping.frame.rate(mid);
    assert!(
        rate_before[0].abs() > 10.0,
        "expected non-zero horizontal velocity before retarget: {rate_before:?}"
    );
    snapping.retarget(out.clone(), Snap::Tile(Tile::TOP_LEFT), mid);
    let rate_after = snapping.frame.rate(mid);
    assert!(
        (rate_after[0] - rate_before[0]).abs() < 1e-6,
        "retarget must preserve velocity: before={rate_before:?} after={rate_after:?}"
    );

    let reduced = Animations {
        reduced: true,
        ..Animations::default()
    };
    let mut calm = Snapping::new(
        WindowId(2),
        out.clone(),
        Snap::Tile(Tile::LEFT),
        TileGaps::default(),
        window_frame,
        start,
        reduced,
    );
    assert_eq!(calm.preview(start), calm.grown());
    assert!(calm.opacity(start) < 0.01);
    assert!(calm.opacity(mid) > 0.1 && calm.opacity(mid) < 1.0);
    assert!(!calm.settled(mid));
    calm.retarget(out, Snap::Maximize, mid);
    assert_eq!(calm.preview(mid), calm.grown());
}

#[test]
fn tile_at_clamps_cuts_within_inner_gap_and_degenerate_length() {
    let area = Rectangle::new((0, 0).into(), (1000, 800).into());
    let gaps = TileGaps {
        inner: 24,
        outer: 8,
    };

    // Free left edge 4 px inside usable_area (within before = 12) snaps cleanly to Cut::START.
    let near_left = Rectangle::new((12, 8).into(), (480, 784).into());
    let tile = Tile::at(near_left, area, gaps);
    assert_eq!(tile.left, Cut::START);
    assert!(tile.left.share() >= 0.0);
    assert!(area.contains_rect(tile.area(area, gaps)));

    // Free right edge 4 px shy of usable_area right edge (within after = 12) snaps to Cut::END.
    let near_right = Rectangle::new((508, 8).into(), (480, 784).into());
    let tile = Tile::at(near_right, area, gaps);
    assert_eq!(tile.right, Cut::END);
    assert!(tile.right.share() <= 1.0);
    assert!(area.contains_rect(tile.area(area, gaps)));

    // Overflowing past either edge stays within [0.0, 1.0].
    let overflow = Rectangle::new((-50, -20).into(), (1200, 900).into());
    assert_eq!(Tile::at(overflow, area, gaps), Tile::FULL);
    let off_left = Rectangle::new((-200, 8).into(), (50, 784).into());
    let tile = Tile::at(off_left, area, gaps);
    assert!((0.0..=1.0).contains(&tile.left.share()));
    assert!((0.0..=1.0).contains(&tile.right.share()));
    let off_right = Rectangle::new((1200, 8).into(), (50, 784).into());
    let tile = Tile::at(off_right, area, gaps);
    assert!((0.0..=1.0).contains(&tile.left.share()));
    assert!((0.0..=1.0).contains(&tile.right.share()));

    // Degenerate zero-length area dimensions return Tile::FULL without invalid cuts.
    for degenerate in [
        Rectangle::new((0, 0).into(), (0, 0).into()),
        Rectangle::new((0, 0).into(), (0, 100).into()),
        Rectangle::new((0, 0).into(), (100, 0).into()),
    ] {
        assert_eq!(Tile::at(near_left, degenerate, gaps), Tile::FULL);
    }
}
