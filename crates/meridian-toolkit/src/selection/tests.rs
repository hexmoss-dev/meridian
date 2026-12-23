use super::Selection;
use crate::view::Modifiers;

const NONE: Modifiers = Modifiers {
    shift: false,
    control: false,
    alt: false,
    logo: false,
    caps_lock: false,
    num_lock: false,
    altgr: false,
};
const CONTROL: Modifiers = Modifiers {
    control: true,
    ..NONE
};
const SHIFT: Modifiers = Modifiers {
    shift: true,
    ..NONE
};

fn chosen(selection: &Selection) -> Vec<usize> {
    selection.chosen().collect()
}

#[test]
fn presses_choose_one_add_one_and_run_from_the_last() {
    let mut selection = Selection::default();
    selection.press(2, NONE);
    selection.press(5, CONTROL);
    assert_eq!(chosen(&selection), [2, 5]);
    selection.press(2, CONTROL);
    assert_eq!(chosen(&selection), [5]);
    selection.press(3, SHIFT);
    assert_eq!(chosen(&selection), [2, 3]);
    selection.press(
        7,
        Modifiers {
            shift: true,
            ..CONTROL
        },
    );
    assert_eq!(chosen(&selection), [2, 3, 4, 5, 6, 7]);
    selection.press(4, NONE);
    assert_eq!(chosen(&selection), [4]);
}

#[test]
fn a_band_chooses_what_it_covers_and_a_shorter_list_keeps_what_is_left() {
    let mut selection = Selection::default();
    selection.press(1, NONE);
    selection.band(5..8, NONE);
    assert_eq!(chosen(&selection), [5, 6, 7]);
    selection.band([1], CONTROL);
    assert_eq!(chosen(&selection), [1, 5, 6, 7]);
    selection.keep_within(6);
    assert_eq!(chosen(&selection), [1, 5]);
    selection.all(3);
    assert_eq!(selection.len(), 3);
    selection.clear();
    assert_eq!(selection, Selection::default());
}

#[test]
fn items_moved_stay_chosen_and_shift_runs_from_where_the_last_pressed_went() {
    let mut selection = Selection::default();
    selection.press(1, NONE);
    selection.press(3, CONTROL);
    selection.remap(|at| (at != 1).then_some(at + 2));
    assert_eq!(chosen(&selection), [5]);
    selection.press(8, SHIFT);
    assert_eq!(chosen(&selection), [5, 6, 7, 8]);
}
