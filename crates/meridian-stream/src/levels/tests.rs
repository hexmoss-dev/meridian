use super::*;

#[test]
fn levels_set_from_the_pc_come_back_in_order() {
    let mut awaited = VecDeque::new();
    awaiting(&mut awaited, 0.5);
    awaiting(&mut awaited, 0.55);
    awaiting(&mut awaited, 0.6);
    let near = |heard: f64| move |value: f64| (value - heard).abs() < SAME_LEVEL;
    assert!(came_back(&mut awaited, near(0.551)));
    assert_eq!(awaited, [0.6]);
    assert!(!came_back(&mut awaited, near(0.5)));
    assert!(came_back(&mut awaited, near(0.6)));
    assert_eq!(awaited, [] as [f64; 0]);
}

#[test]
fn a_level_the_daemon_never_tells_back_is_not_waited_for_forever() {
    let mut awaited = VecDeque::new();
    for step in 0..=AWAITED {
        awaiting(&mut awaited, step);
    }
    assert_eq!(awaited.len(), AWAITED);
    assert_eq!(awaited.front(), Some(&1));
}
