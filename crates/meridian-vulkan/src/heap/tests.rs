use super::Ranges;

#[test]
fn what_is_taken_is_aligned_and_given_back_joins_its_neighbours() {
    let mut free = Ranges::new(100);
    let (first, _) = free.fit(10, 1).unwrap();
    free.take(first, 10);
    let (second, _) = free.fit(20, 16).unwrap();
    assert_eq!((first, second), (0, 16));
    free.take(second, 20);
    assert_eq!(free.0, [(10, 16), (36, 100)]);
    free.give(first, 10);
    assert_eq!(free.0, [(0, 16), (36, 100)]);
    free.give(second, 20);
    assert!(free.whole(100));
}

#[test]
fn the_tightest_range_is_chosen_and_too_large_fits_none() {
    let mut free = Ranges::new(100);
    free.take(10, 20);
    free.take(40, 50);
    // Free now: 0..10, 30..40, 90..100.
    assert_eq!(free.fit(8, 1), Some((0, 10)));
    free.take(30, 2);
    assert_eq!(free.fit(8, 1), Some((32, 8)));
    assert_eq!(free.fit(11, 1), None);
    assert_eq!(free.total(), 28);
}
