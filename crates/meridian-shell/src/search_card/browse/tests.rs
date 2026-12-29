use meridian_toolkit::Keysym;

use super::{GridArrival, stepped, tile_menu_downward, visible_grid_tile_limit};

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

#[test]
fn visible_grid_tile_limit_caps_arrival_to_viewport_and_max_four_rows() {
    assert_eq!(visible_grid_tile_limit(320.0, 7), 21);
    assert_eq!(visible_grid_tile_limit(510.0, 7), 28);
    assert_eq!(visible_grid_tile_limit(1400.0, 7), 28);
}

#[test]
fn tile_menu_flips_upward_when_near_bottom_of_display() {
    assert!(tile_menu_downward(200.0, 0, 0.0, Some(900.0)));
    assert!(!tile_menu_downward(200.0, 5, 0.0, Some(900.0)));
    assert!(tile_menu_downward(200.0, 5, 300.0, Some(900.0)));
    assert!(tile_menu_downward(200.0, 5, 0.0, None));
}

#[test]
fn grid_arrival_disarms_after_draw_scroll_and_typing_preventing_scroll_back_replay() {
    let mut state = GridArrival::default();
    assert_eq!(state.active(), None);

    state.arm();
    assert_eq!(state.active(), Some(1));
    state.on_scrolled(240.0);
    assert_eq!(state.active(), None, "scrolling down disarms arrival");
    state.on_scrolled(0.0);
    assert_eq!(
        state.active(),
        None,
        "scrolling back to top must not replay tile arrival"
    );

    state.arm();
    assert_eq!(state.active(), Some(2));
    state.on_drawn();
    assert_eq!(state.active(), None, "first draw disarms arrival");

    state.arm();
    assert_eq!(state.active(), Some(3));
    state.on_settled(2);
    assert_eq!(state.active(), Some(3), "stale settle ignored");
    state.on_settled(3);
    assert_eq!(state.active(), None, "matching settle disarms arrival");

    state.arm();
    state.disarm();
    assert_eq!(state.active(), None, "typing/search disarms arrival");
}
