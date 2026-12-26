use super::*;

#[test]
fn encoded_slice_range_saturates_on_overflowing_written() {
    assert_eq!(
        encoded_slice_range(usize::MAX - 4, 16, usize::MAX),
        (usize::MAX - 4)..usize::MAX
    );
    assert_eq!(encoded_slice_range(10, 20, 64), 10..30);
    assert_eq!(encoded_slice_range(100, 20, 64), 64..64);
}

#[test]
fn h265_rps_plan_drops_references_exceeding_u16_delta() {
    let current = [
        Reference {
            slot: 1,
            order: 69_999,
        },
        Reference { slot: 0, order: 0 },
    ];
    let (picked, kept) = plan_kept_references(
        Codec::H265,
        &current,
        Some(current[0]),
        &[0, 69_999],
        70_000,
        4,
    );
    assert_eq!(picked, Some(current[0]));
    assert_eq!(
        kept,
        vec![current[0]],
        "H.265 kept ref with delta > u16::MAX must be dropped to avoid RPS truncation"
    );

    // If the predicted reference itself exceeds u16::MAX delta from order, force IDR.
    let (forced_idr, empty_kept) =
        plan_kept_references(Codec::H265, &current, Some(current[1]), &[0], 70_000, 4);
    assert_eq!(forced_idr, None);
    assert_eq!(empty_kept, Vec::new());
}
