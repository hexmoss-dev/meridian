use meridian_toolkit::Keysym;

use super::stepped;

fn step(at: usize, key: Keysym) -> Option<usize> {
    stepped(10, 7, Some(at), key)
}

#[test]
fn the_first_arrow_goes_onto_the_first_app() {
    assert_eq!(stepped(10, 7, None, Keysym::Down), Some(0));
    assert_eq!(stepped(0, 7, None, Keysym::Right), None);
}

#[test]
fn left_and_right_step_across_the_flat_grid() {
    assert_eq!(step(0, Keysym::Left), None);
    assert_eq!(step(6, Keysym::Right), Some(7));
    assert_eq!(step(7, Keysym::Left), Some(6));
    assert_eq!(step(9, Keysym::Right), None);
}

#[test]
fn up_and_down_step_by_row_and_clamp_the_last_row() {
    assert_eq!(step(1, Keysym::Down), Some(8));
    assert_eq!(step(5, Keysym::Down), Some(9));
    assert_eq!(step(8, Keysym::Down), None);
    assert_eq!(step(8, Keysym::Up), Some(1));
    assert_eq!(step(2, Keysym::Up), None);
}
