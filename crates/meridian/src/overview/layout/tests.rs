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
fn a_card_is_the_shape_of_its_output_with_room_beside_it_to_peek_in() {
    let usable = frame(0, 32, 1920, 1048);
    let card = card(usable, (1920, 1080).into(), false, f64::from(MARGIN));
    let shape = card.size.w / card.size.h;
    assert!((shape - 1920.0 / 1080.0).abs() < 0.01, "{card:?}");
    let room = 1920.0 * PEEK + CARD_GAP;
    assert!(card.loc.x >= room - 1.0, "{card:?}");
    assert!(
        1920.0 - (card.loc.x + card.size.w) >= room - 1.0,
        "{card:?}"
    );
    assert!(card.loc.y >= f64::from(32 + MARGIN) - 1.0, "{card:?}");
    assert!(
        card.loc.y + card.size.h <= f64::from(1080 - MARGIN) + 1.0,
        "{card:?}"
    );
}

#[test]
fn a_card_keeps_under_the_strip() {
    let usable = frame(0, 0, 960, 640);
    let below = |strip| card(usable, (960, 640).into(), strip, f64::from(MARGIN));
    let under = f64::from(STRIP_TOP + WORKSPACE_HEIGHT + STRIP_BELOW);
    assert!(below(true).loc.y >= under, "{:?}", below(true));
    assert!(below(false).loc.y < under, "{:?}", below(false));
    assert!(below(false).size.w > below(true).size.w);
}

#[test]
fn windows_spread_inside_the_card_short_of_its_edge() {
    let card = Rectangle::new((100.0, 60.0).into(), (700.0, 450.0).into());
    let area = inside(card);
    assert!(card.to_i32_round().contains_rect(area));
    assert_eq!(area.loc, (100 + CARD_PADDING, 60 + CARD_PADDING).into());
}
