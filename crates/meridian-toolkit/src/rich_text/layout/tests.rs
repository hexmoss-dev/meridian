use super::*;

fn make_spot(range: Range<usize>, left: f32, right: f32, line: u32) -> Spot {
    let top = (line as f32) * 20.0;
    Spot {
        text: range,
        left,
        right,
        top,
        bottom: top + 18.0,
        underline: top + 16.0,
        underline_size: 1.0,
        strikethrough: top + 9.0,
        strikethrough_size: 1.0,
    }
}

#[test]
fn merged_spot_boxes_binary_searches_sorted_and_rtl_spots() {
    // Sorted LTR spots across two lines plus an empty ellipsis spot.
    let ltr = vec![
        make_spot(0..4, 0.0, 32.0, 0),
        make_spot(4..8, 32.0, 64.0, 0),
        make_spot(8..8, 64.0, 72.0, 0),
        make_spot(8..12, 0.0, 36.0, 1),
        make_spot(12..16, 36.0, 72.0, 1),
    ];
    let ltr_index = SpotIndex::from_spots(&ltr);
    assert!(
        ltr_index.order.is_none(),
        "sorted LTR spots must stay zero-allocation"
    );
    assert_eq!(
        merged_spot_boxes(&ltr, &ltr_index, std::slice::from_ref(&(2..14))),
        vec![[0.0, 0.0, 64.0, 18.0], [0.0, 20.0, 72.0, 38.0]]
    );
    assert_eq!(
        merged_spot_boxes(&ltr, &ltr_index, std::slice::from_ref(&(20..25))),
        Vec::<[f32; 4]>::new()
    );

    // Visually reversed RTL spots on one line followed by a second line.
    let rtl = vec![
        make_spot(4..8, 10.0, 40.0, 0),
        make_spot(0..4, 40.0, 70.0, 0),
        make_spot(8..12, 20.0, 50.0, 1),
    ];
    let rtl_index = SpotIndex::from_spots(&rtl);
    assert!(rtl_index.order.is_some());
    assert_eq!(
        merged_spot_boxes(&rtl, &rtl_index, std::slice::from_ref(&(0..8))),
        vec![[10.0, 0.0, 70.0, 18.0]]
    );
    assert_eq!(
        merged_spot_boxes(&rtl, &rtl_index, std::slice::from_ref(&(6..10))),
        vec![[10.0, 0.0, 40.0, 18.0], [20.0, 20.0, 50.0, 38.0]]
    );
}
