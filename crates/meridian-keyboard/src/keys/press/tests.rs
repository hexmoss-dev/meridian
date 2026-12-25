use super::*;
use crate::keys::Placed;

fn sample_grid(split: bool) -> Grid {
    let mut keys = vec![
        Placed {
            key: Key::new(Action::Control(Control::Escape), 4),
            column: 0,
            span: 4,
            row: 0,
        },
        Placed {
            key: Key::new(
                Action::Text {
                    plain: "q".into(),
                    shifted: "Q".into(),
                },
                4,
            ),
            column: 4,
            span: 4,
            row: 0,
        },
    ];
    let right_col = if split { 40 } else { 8 };
    keys.push(Placed {
        key: Key::new(Action::Backspace, 6),
        column: right_col,
        span: 6,
        row: 0,
    });
    Grid {
        keys,
        columns: if split { 46 } else { 14 },
        rows: 1,
        size: (if split { 920.0 } else { 280.0 }, 50.0),
    }
}

#[test]
fn gutter_hit_slop_catches_edge_taps_while_split_center_void_stays_dead() {
    let docked = sample_grid(false);
    // 10 px left of the Esc visual rect still hits Esc via horizontal slop.
    assert_eq!(hit_test_grid(&docked, (-5.0, 25.0)), Some(0));
    // Right in the 6 px gutter between Esc and Q hits the nearer key.
    assert_eq!(hit_test_grid(&docked, (79.0, 25.0)), Some(0));
    assert_eq!(hit_test_grid(&docked, (81.0, 25.0)), Some(1));

    let split = sample_grid(true);
    // Center void between column 8 (160 px) and column 40 (800 px) stays dead.
    assert_eq!(hit_test_grid(&split, (480.0, 25.0)), None);
}

#[test]
fn space_swipe_requires_deadzone_and_horizontal_axis_lock() {
    assert!(!activates_space_swipe(20.0, 0.0));
    assert!(!activates_space_swipe(30.0, 25.0));
    assert!(activates_space_swipe(28.0, 5.0));
    assert!(activates_space_swipe(-30.0, -8.0));
}

#[test]
fn space_cursor_reversals_across_origin_are_symmetric() {
    let step = 20.0;
    let mut anchor = 200.0;
    // Swipe right 2 steps (200 -> 240).
    assert_eq!(space_cursor_delta(&mut anchor, 219.0, step), 0);
    assert_eq!(space_cursor_delta(&mut anchor, 220.0, step), 1);
    assert_eq!(space_cursor_delta(&mut anchor, 240.0, step), 1);
    assert!((anchor - 240.0).abs() < f32::EPSILON);
    // Reverse left 1 px at a time across the origin (240 -> 180): strictly 1 step per 20 px.
    let mut left_steps = 0;
    for px in (180..240).rev() {
        let delta = space_cursor_delta(&mut anchor, px as f32, step);
        assert!(delta == 0 || delta == -1, "unexpected jump {delta} at {px}");
        left_steps += delta;
    }
    assert_eq!(left_steps, -3);
    assert!((anchor - 180.0).abs() < f32::EPSILON);
    // Reverse right again across the origin (180 -> 220): strictly +1 step per 20 px.
    let mut right_steps = 0;
    for px in 181..=220 {
        let delta = space_cursor_delta(&mut anchor, px as f32, step);
        assert!(delta == 0 || delta == 1, "unexpected jump {delta} at {px}");
        right_steps += delta;
    }
    assert_eq!(right_steps, 2);
    assert!((anchor - 220.0).abs() < f32::EPSILON);
}

#[test]
fn backspace_swipe_left_ignores_tiny_jitter_and_counts_words_cleanly() {
    let width = 60.0;
    assert_eq!(backspace_word_count(-10.0, 0.0, width), 0);
    assert_eq!(backspace_word_count(-35.0, 30.0, width), 0);
    assert_eq!(backspace_word_count(-30.0, 0.0, width), 1);
    assert_eq!(backspace_word_count(-95.0, 2.0, width), 2);
}

#[test]
fn wide_accents_wrap_into_two_rows_with_bottom_row_primary_and_immediate_hit_test() {
    assert_eq!(accent_grid(4), (4, 1));
    assert_eq!(accent_grid(10), (5, 2));
    let origin = (100.0, 20.0);
    // Choice 0 is at the bottom-left (visual row 1, col 0); choice 5 is at top-left (visual row 0, col 0).
    let cell_w = ACCENT.0 + 2.0 * ACCENT_MARGIN;
    let cell_h = ACCENT.1 + 2.0 * ACCENT_MARGIN;
    let bottom_left = (
        origin.0 + CARD_PADDING + ACCENT_MARGIN + 10.0,
        origin.1 + CARD_PADDING + cell_h + ACCENT_MARGIN + 10.0,
    );
    let top_second = (
        origin.0 + CARD_PADDING + cell_w + ACCENT_MARGIN + 10.0,
        origin.1 + CARD_PADDING + ACCENT_MARGIN + 10.0,
    );
    assert_eq!(accent_choice_at(10, origin, bottom_left), Some(0));
    assert_eq!(accent_choice_at(10, origin, top_second), Some(6));
}

#[test]
fn key_hit_test_matches_drawn_rects_across_modes_layouts_and_extras() {
    use crate::{
        keys::grid::build_grid,
        layout::{Extras, Page, letters, page},
    };
    use xkbcommon::xkb;

    let ctx = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
    for layout_name in ["us", "ua"] {
        let keymap = xkb::Keymap::new_from_names(
            &ctx,
            "evdev",
            "pc105",
            layout_name,
            "",
            None,
            xkb::KEYMAP_COMPILE_NO_FLAGS,
        )
        .expect("keymap compiles");
        let letter_rows = letters(&keymap, 0);
        for (split, width, row_h) in [
            (false, 520.0_f32, 48.0_f32),
            (false, 580.0, 48.0),
            (false, 660.0, 48.0),
            (false, 480.0, 56.0),
            (false, 1646.0, 64.0),
            (true, 1646.0, 64.0),
        ] {
            for digits in [false, true] {
                for extra_keys in [false, true] {
                    let extras = Extras {
                        keys: extra_keys,
                        digits,
                    };
                    let rows = page(Page::Letters, &letter_rows, 2, extras);
                    let height = rows.len() as f32 * row_h;
                    let grid = build_grid(&rows, split, (width, height));
                    let col_w = width / grid.columns as f32;
                    let cell_h = height / grid.rows as f32;
                    for (index, placed) in grid.keys.iter().enumerate() {
                        let (x, y, w, h) = grid.key_place(index).expect("placed rect");
                        let expected_left =
                            (placed.column as f32 * col_w).round() + look::KEY_MARGIN;
                        let expected_right = ((placed.column + placed.span) as f32 * col_w).round()
                            - look::KEY_MARGIN;
                        let expected_top = (placed.row as f32 * cell_h).round() + look::KEY_MARGIN;
                        let expected_bottom =
                            ((placed.row + 1) as f32 * cell_h).round() - look::KEY_MARGIN;
                        assert_eq!(
                            (x, y, x + w, y + h),
                            (expected_left, expected_top, expected_right, expected_bottom),
                            "{layout_name} split={split} w={width} key {index}"
                        );
                        let center = (x + w / 2.0, y + h / 2.0);
                        assert_eq!(
                            hit_test_grid(&grid, center),
                            Some(index),
                            "center hit mismatch for {layout_name} split={split} w={width} extras={extras:?} key {index}"
                        );
                    }
                }
            }
        }
    }
    let empty = Grid::default();
    assert_eq!(empty.key_place(0), None);
}

#[test]
fn preview_rect_centers_over_key_and_clamps_to_plate_bounds() {
    let origin = (0.0, TOOLBAR_HEIGHT + TOOLBAR_BELOW);
    // Interior key on row 1.
    let (px, py, pw, ph) = preview_rect((200.0, 51.0, 40.0, 42.0), origin, 580.0);
    assert_eq!((pw, ph), (50.0, 57.0));
    assert!(((px + pw / 2.0) - (200.0 + 20.0)).abs() <= 0.5);
    assert!(py > 0.0 && py < origin.1 + 51.0);

    // Left-edge key clamps x to 0; top-row key clamps y to 0.
    let (left_x, top_y, _, _) = preview_rect((3.0, 3.0, 40.0, 42.0), origin, 580.0);
    assert!(left_x.abs() < f32::EPSILON);
    assert!(top_y.abs() < f32::EPSILON);

    // Right-edge key clamps x to content_width - pw.
    let (right_x, _, right_w, _) = preview_rect((537.0, 51.0, 40.0, 42.0), origin, 580.0);
    assert!((right_x - (580.0 - right_w)).abs() < f32::EPSILON);

    // Right-side one-handed mode offsets preview by grid_origin_x.
    let (oh_x, _, oh_w, _) = preview_rect((100.0, 51.0, 40.0, 42.0), (200.0, origin.1), 680.0);
    assert!(((oh_x + oh_w / 2.0) - (200.0 + 100.0 + 20.0)).abs() <= 0.5);
}

#[test]
fn preview_bubble_centers_label_horizontally_and_vertically_in_layout() {
    use meridian_toolkit::{
        Context,
        surface::{Component, LayerOptions, Surface, layer},
        testing::Driver,
    };

    #[derive(Clone)]
    enum ProbeMsg {
        Label(PopoverPlaced),
    }

    struct PreviewProbe {
        text: String,
        rect: (f32, f32, f32, f32),
        placed: Option<PopoverPlaced>,
    }

    impl Component for PreviewProbe {
        type Message = ProbeMsg;

        fn update(&mut self, message: ProbeMsg) {
            let ProbeMsg::Label(rect) = message;
            self.placed = Some(rect);
        }

        fn view(&self, cx: &Context) -> Vec<Surface<ProbeMsg>> {
            let inner = preview_label::<ProbeMsg>(self.text.clone()).on_placed(ProbeMsg::Label);
            let bubble = preview_bubble(inner, self.rect, cx.style());
            vec![layer("probe", LayerOptions::new(), overlay![bubble])]
        }
    }

    let rect = (120.0, 24.0, 56.0, 64.0);
    for glyph in ["i", "q", "W", "g", "@", "?", "ж"] {
        let mut driver = Driver::with_size(580.0, 230.0, |_| PreviewProbe {
            text: glyph.to_owned(),
            rect,
            placed: None,
        });
        driver.settle();
        let placed = driver
            .with(|probe| probe.placed)
            .unwrap_or_else(|| panic!("label not placed for {glyph:?}"));
        let center_x = placed.x + placed.width / 2.0;
        let center_y = placed.y + placed.height / 2.0;
        let expected_x = rect.2 / 2.0;
        let expected_y = rect.3 / 2.0;
        assert!(
            placed.x > 0.0,
            "{glyph:?}: label must not be flush-left ({placed:?})"
        );
        assert!(
            (center_x - expected_x).abs() <= 1.0,
            "{glyph:?}: horizontal center {center_x} != {expected_x} ({placed:?})"
        );
        assert!(
            (center_y - expected_y).abs() <= 1.0,
            "{glyph:?}: vertical center {center_y} != {expected_y} ({placed:?})"
        );
    }
}

fn press_on(key: usize, done: bool, slide_shift: bool) -> Press {
    Press {
        id: key as u64,
        finger: Finger::Touch(i32::try_from(key).expect("key fits i32")),
        key: Some(key),
        from: (0.0, 0.0),
        moved: 0,
        done,
        pressed: true,
        held: None,
        gliding: false,
        path: Vec::new(),
        offering: false,
        sliding_cursor: false,
        slide_anchor_x: 0.0,
        chord_page: None,
        chord_used: false,
        chord_target: Some(key),
        slide_shift,
    }
}

#[test]
fn remap_press_list_keeps_held_modifiers_and_clears_oob_keys_on_cyrillic_and_number_row() {
    use crate::{
        keys::grid::build_grid,
        layout::{Extras, Modifier, Page, letters, page},
    };
    use xkbcommon::xkb;

    let ctx = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
    for (layout_name, digits) in [("us", true), ("ru", false), ("ua", false), ("ru", true)] {
        let keymap = xkb::Keymap::new_from_names(
            &ctx,
            "evdev",
            "pc105",
            layout_name,
            "",
            None,
            xkb::KEYMAP_COMPILE_NO_FLAGS,
        )
        .expect("keymap compiles");
        let letter_rows = letters(&keymap, 0);
        let extras = Extras {
            keys: false,
            digits,
        };
        let letters_grid = build_grid(
            &page(Page::Letters, &letter_rows, 2, extras),
            false,
            (580.0, 240.0),
        );
        let numbers_grid = build_grid(
            &page(Page::Numbers, &letter_rows, 2, extras),
            false,
            (580.0, 240.0),
        );
        assert!(
            letters_grid.keys.len() > numbers_grid.keys.len(),
            "{layout_name} digits={digits}: letters {} must exceed numbers {}",
            letters_grid.keys.len(),
            numbers_grid.keys.len()
        );

        let ctrl_idx = letters_grid
            .keys
            .iter()
            .position(|p| p.key.action == Action::Modifier(Modifier::Control))
            .expect("ctrl on letters");
        let shift_idx = letters_grid
            .keys
            .iter()
            .position(|p| p.key.action == Action::Shift)
            .expect("shift on letters");
        let right_idx = letters_grid
            .keys
            .iter()
            .position(|p| p.key.action == Action::Control(Control::Right))
            .expect("right arrow on letters");
        assert!(
            right_idx >= numbers_grid.keys.len(),
            "{layout_name} digits={digits}: right_idx={right_idx} must be OOB on numbers ({})",
            numbers_grid.keys.len()
        );

        let mut presses = vec![
            press_on(ctrl_idx, false, false),
            press_on(shift_idx, false, true),
            press_on(right_idx, true, false),
        ];
        remap_press_list(&mut presses, &letters_grid, &numbers_grid);

        // Held Ctrl remaps to its new index on Page::Numbers.
        let mapped_ctrl = presses[0].key.expect("ctrl remapped");
        assert_eq!(
            numbers_grid.keys[mapped_ctrl].key.action,
            Action::Modifier(Modifier::Control)
        );
        assert!(presses[0].pressed && !presses[0].done);
        assert_eq!(presses[0].chord_target, None);

        // Shift does not exist on Page::Numbers so it is invalidated cleanly.
        assert_eq!(presses[1].key, None);
        assert!(!presses[1].pressed && presses[1].done && !presses[1].slide_shift);

        // Rolled out-of-bounds bottom-row Right arrow is cleared so moved()/held_long() cannot panic.
        assert_eq!(presses[2].key, None);
        assert!(!presses[2].pressed && presses[2].done);
    }
}

#[test]
fn glide_path_moved_ignores_subpixel_stationary_jitter() {
    assert!(glide_path_moved(&[], (10.0, 20.0)));
    assert!(!glide_path_moved(&[(10.0, 20.0)], (10.2, 20.1)));
    assert!(glide_path_moved(&[(10.0, 20.0)], (10.6, 20.0)));
}

#[test]
fn non_positive_or_non_finite_swipe_inputs_return_zero() {
    assert_eq!(backspace_word_count(-100.0, 0.0, 0.0), 0);
    assert_eq!(backspace_word_count(-100.0, 0.0, -5.0), 0);
    assert_eq!(backspace_word_count(-100.0, 0.0, f32::NAN), 0);
    assert_eq!(backspace_word_count(f32::NEG_INFINITY, 0.0, 50.0), 0);
    assert_eq!(backspace_word_count(-100.0, 0.0, 50.0), 2);
    let mut anchor = 0.0;
    assert_eq!(space_cursor_delta(&mut anchor, f32::NAN, 20.0), 0);
    assert_eq!(space_cursor_delta(&mut anchor, 100.0, 0.0), 0);
    assert_eq!(space_cursor_delta(&mut anchor, 50.0, 20.0), 2);
}
