use super::*;

fn outputs() -> Vec<Rectangle<i32, Logical>> {
    vec![
        Rectangle::new((0, 0).into(), (1920, 1080).into()),
        Rectangle::new((1920, 0).into(), (1920, 1080).into()),
    ]
}

fn valid(a: (i32, i32), b: (i32, i32)) -> bool {
    barrier(1, a.into(), b.into(), &outputs()).is_some()
}

#[test]
fn barriers_lie_on_the_outer_edges_of_one_output() {
    assert!(valid((0, 0), (1919, 0)));
    assert!(valid((0, 1080), (1919, 1080)));
    assert!(valid((1920, 0), (3839, 0)));
    assert!(valid((0, 0), (0, 1079)));
    assert!(valid((3840, 0), (3840, 1079)));
}

#[test]
fn barriers_between_outputs_across_them_or_off_them_are_refused() {
    assert!(!valid((1920, 0), (1920, 1079)));
    assert!(!valid((0, 0), (3839, 0)));
    assert!(!valid((0, 0), (0, 1080)));
    assert!(!valid((0, 500), (1919, 500)));
    assert!(!valid((0, 0), (10, 10)));
}

#[test]
fn crossing_the_right_edge_crosses_its_barrier() {
    let edge = barrier(1, (3840, 0).into(), (3840, 1079).into(), &outputs()).unwrap();
    assert!(edge.crossed((3839.0, 500.0).into(), (3845.0, 502.0).into()));
    assert!(!edge.crossed((3839.0, 500.0).into(), (3830.0, 502.0).into()));
    let short = barrier(1, (3840, 0).into(), (3840, 99).into(), &outputs()).unwrap();
    assert!(!short.crossed((3839.0, 500.0).into(), (3845.0, 502.0).into()));
}

#[test]
fn barriers_with_extreme_coordinates_are_refused_without_overflow() {
    assert!(!valid((0, i32::MIN), (0, i32::MAX)));
    assert!(!valid((i32::MIN, 0), (i32::MAX, 0)));
    assert!(!valid((0, 0), (0, i32::MAX)));
    assert!(!valid((i32::MIN, 0), (i32::MIN, 100)));
    assert!(!valid((i32::MAX, 0), (i32::MAX, 100)));
}
