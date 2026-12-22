use super::{Cell, Frame, Paged, Size, frames, nearest_place, pack, page_count, read};

const WHOLE: u32 = 100;

fn cell(column: u32, row: u32, width: u32, height: u32) -> Cell {
    Cell {
        page: 0,
        column,
        row,
        width,
        height,
    }
}

#[test]
fn the_connections_go_down_beside_the_media_and_the_toggles_under_them() {
    use Size::{Large, Medium, Small, Wide};
    assert_eq!(
        pack(
            &[
                Medium, Large, Medium, Small, Small, Small, Small, Wide, Wide
            ],
            WHOLE
        ),
        [
            cell(0, 0, 2, 1),
            cell(2, 0, 2, 2),
            cell(0, 1, 2, 1),
            cell(0, 2, 1, 1),
            cell(1, 2, 1, 1),
            cell(2, 2, 1, 1),
            cell(3, 2, 1, 1),
            cell(0, 3, 4, 1),
            cell(0, 4, 4, 1),
        ]
    );
}

#[test]
fn a_hole_is_taken_by_the_next_that_fits() {
    use Size::{Large, Medium, Small};
    // Without the second connection, small tiles fill in beside the
    // media.
    assert_eq!(
        pack(&[Medium, Large, Small, Small, Medium], WHOLE),
        [
            cell(0, 0, 2, 1),
            cell(2, 0, 2, 2),
            cell(0, 1, 1, 1),
            cell(1, 1, 1, 1),
            cell(0, 2, 2, 1),
        ]
    );
}

#[test]
fn a_control_too_wide_for_the_rest_of_a_row_goes_under_it() {
    use Size::{Small, Wide};
    assert_eq!(
        pack(&[Small, Wide, Small], WHOLE),
        [cell(0, 0, 1, 1), cell(0, 1, 4, 1), cell(1, 0, 1, 1)]
    );
}

#[test]
fn rows_are_as_tall_as_their_tallest_and_a_large_control_grows_its_own() {
    use Size::{Large, Medium, Small};
    let cells = pack(&[Medium, Large, Small], WHOLE);
    let frames = frames(&cells, &[60.0, 200.0, 70.0], 300.0);
    // Columns 66 across, 12 apart.
    assert_eq!((frames[0].x, frames[0].width), (0.0, 144.0));
    assert_eq!((frames[1].x, frames[1].width), (156.0, 144.0));
    // The large one wants 200: its two rows of 60 and 70 grow by 29.
    assert!((frames[0].height - 89.0).abs() < 1e-9, "{frames:?}");
    assert!((frames[1].height - 200.0).abs() < 1e-9, "{frames:?}");
    assert!((frames[2].y - 101.0).abs() < 1e-9, "{frames:?}");
}

fn dragged(sizes: &[Size], heights: &[f64], from: usize, to: (f64, f64)) -> (usize, Frame) {
    let paged = Paged {
        width: 300.0,
        rows: WHOLE,
        pitch: 340.0,
    };
    let at = nearest_place(sizes, heights, from, (0, to), paged);
    let mut order: Vec<usize> = (0..sizes.len()).filter(|&kept| kept != from).collect();
    order.insert(at, from);
    let sizes: Vec<Size> = order.iter().map(|&kept| sizes[kept]).collect();
    let heights: Vec<f64> = order.iter().map(|&kept| heights[kept]).collect();
    (at, frames(&pack(&sizes, WHOLE), &heights, 300.0)[at])
}

#[test]
fn a_control_dragged_over_one_across_the_card_stays_where_it_can_go() {
    use Size::{Medium, Small, Wide};
    let sizes = [Medium, Small, Small, Wide, Wide];
    let heights = [60.0, 60.0, 60.0, 80.0, 80.0];
    // Put after the first slider, it would only fill the hole it left
    // above it again: over the slider, it goes to the nearest place in
    // the first row.
    assert_eq!(dragged(&sizes, &heights, 0, (60.0, 112.0)).0, 0);
    assert_eq!(dragged(&sizes, &heights, 0, (250.0, 112.0)).0, 2);
    // Wherever it goes, asked again from there it stays.
    for x in [10.0, 100.0, 200.0, 290.0] {
        for y in [10.0, 90.0, 112.0, 150.0, 200.0, 260.0] {
            let (at, _) = dragged(&sizes, &heights, 0, (x, y));
            let mut order: Vec<usize> = (1..sizes.len()).collect();
            order.insert(at, 0);
            let sizes: Vec<Size> = order.iter().map(|&kept| sizes[kept]).collect();
            let heights: Vec<f64> = order.iter().map(|&kept| heights[kept]).collect();
            assert_eq!(dragged(&sizes, &heights, at, (x, y)).0, at, "at {x}, {y}");
        }
    }
}

#[test]
fn with_its_hole_filled_by_others_a_control_goes_under_one_across_the_card() {
    use Size::{Medium, Small, Wide};
    let sizes = [Medium, Medium, Wide, Small, Small];
    let heights = [60.0, 60.0, 80.0, 60.0, 60.0];
    // Under the slider, from 164 down; the small ones go up into the
    // first row.
    let (_, frame) = dragged(&sizes, &heights, 0, (72.0, 194.0));
    assert_eq!((frame.x, frame.y), (0.0, 164.0));
}

#[test]
fn what_does_not_fit_a_page_goes_on_to_the_next() {
    use Size::{Medium, Small, Wide};
    let cells = pack(&[Wide, Wide, Medium, Small], 2);
    assert_eq!(cells[1], cell(0, 1, 4, 1));
    assert_eq!(
        cells[2],
        Cell {
            page: 1,
            ..cell(0, 0, 2, 1)
        }
    );
    assert_eq!(
        cells[3],
        Cell {
            page: 1,
            ..cell(2, 0, 1, 1)
        }
    );
    assert_eq!(page_count(&cells), 2);
}

#[test]
fn a_control_of_two_rows_does_not_go_across_two_pages() {
    use Size::{Large, Small, Wide};
    let cells = pack(&[Wide, Large, Small], 2);
    assert_eq!(
        cells[1],
        Cell {
            page: 1,
            ..cell(0, 0, 2, 2)
        }
    );
    // The room it could not take on the first page is still there.
    assert_eq!(cells[2], cell(0, 1, 1, 1));
}

#[test]
fn a_small_control_with_room_on_the_first_page_stays_on_it() {
    use Size::{Small, Wide};
    let sizes = [Wide, Small, Wide, Small];
    let paged = Paged {
        width: 300.0,
        rows: 2,
        pitch: 340.0,
    };
    // Aimed at the second page, wherever it is put it fills the hole
    // beside the other small one on the first.
    let at = nearest_place(&sizes, &[60.0; 4], 3, (1, (40.0, 40.0)), paged);
    let mut order: Vec<Size> = vec![Wide, Small, Wide];
    order.insert(at, Small);
    assert_eq!(pack(&order, 2)[at].page, 0);
}

#[test]
fn a_control_aimed_at_the_next_page_goes_there_when_it_has_room() {
    use Size::{Small, Wide};
    // Wide, wide on the first page; small, small on the second.
    let sizes = [Wide, Wide, Small, Small];
    let paged = Paged {
        width: 300.0,
        rows: 2,
        pitch: 340.0,
    };
    let at = nearest_place(&sizes, &[60.0; 4], 3, (1, (40.0, 40.0)), paged);
    assert_eq!(at, 2, "first on the second page");
    // At the far end of the second page, after the other small one.
    let at = nearest_place(&sizes, &[60.0; 4], 2, (1, (260.0, 100.0)), paged);
    assert_eq!(at, 3, "the far end of the second page");
}

#[test]
fn a_layout_read_keeps_each_control_once_and_known_sizes_only() {
    let kept = [("media", "large"), ("network", "huge"), ("media", "wide")]
        .map(|(id, size)| (id.to_owned(), size.to_owned()));
    assert_eq!(read(kept.to_vec()), [("media".to_owned(), Size::Large)]);
}
