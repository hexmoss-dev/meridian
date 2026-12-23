use super::*;

fn keymap(layout: &str) -> xkb::Keymap {
    let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
    xkb::Keymap::new_from_names(
        &context,
        "evdev",
        "pc105",
        layout,
        "",
        None,
        xkb::KEYMAP_COMPILE_NO_FLAGS,
    )
    .expect("the layout compiles")
}

fn plain(rows: &[Vec<(String, String)>]) -> Vec<String> {
    rows.iter()
        .map(|row| row.iter().map(|(plain, _)| plain.as_str()).collect())
        .collect()
}

#[test]
fn the_letters_are_the_layout_s_own() {
    assert_eq!(
        plain(&letters(&keymap("us"), 0)),
        ["qwertyuiop", "asdfghjkl", "zxcvbnm"]
    );
    assert_eq!(
        plain(&letters(&keymap("de"), 0)),
        ["qwertzuiopü", "asdfghjklöä", "yxcvbnm"]
    );
    assert_eq!(
        plain(&letters(&keymap("ru"), 0)),
        ["йцукенгшщзхъ", "фывапролджэ", "ячсмитьбю"]
    );
    assert_eq!(
        plain(&letters(&keymap("fr"), 0)),
        ["azertyuiop", "qsdfghjklmù", "wxcvbn"]
    );
}

#[test]
fn each_layout_of_several_has_its_letters() {
    let keymap = keymap("us,ru");
    assert_eq!(plain(&letters(&keymap, 1))[0], "йцукенгшщзхъ");
    let shifted: String = letters(&keymap, 0)[0]
        .iter()
        .map(|(_, shifted)| shifted.as_str())
        .collect();
    assert_eq!(shifted, "QWERTYUIOP");
}

#[test]
fn linux_first_letters_grid_has_esc_tab_ctrl_alt_arrows_and_zero_overflow() {
    for (name, expected_width) in [("us", 50), ("ru", 58), ("ua", 58)] {
        let letters = letters(&keymap(name), 0);
        for layouts in [1, 2] {
            let rows = page(Page::Letters, &letters, layouts, Extras::default());
            assert_eq!(rows.len(), 4);
            for (idx, row) in rows.iter().enumerate() {
                assert_eq!(
                    width(row),
                    expected_width,
                    "{name} layouts={layouts} row {idx} overflowed"
                );
            }
            assert_eq!(rows[0][0].action, Action::Control(Control::Escape));
            assert_eq!(rows[0].last().unwrap().action, Action::Backspace);
            assert_eq!(rows[1][0].action, Action::Control(Control::Tab));
            assert_eq!(rows[1].last().unwrap().action, Action::Enter);
            assert_eq!(rows[2][0].action, Action::Shift);
            let tail: Vec<&str> = rows[2][rows[2].len() - 4..]
                .iter()
                .map(|k| match &k.action {
                    Action::Text { plain, .. } => plain.as_str(),
                    _ => "",
                })
                .collect();
            assert_eq!(tail, [",", ".", "/", "-"]);
            assert_eq!(rows[2][rows[2].len() - 2].offers(), ["~", "\\", "|"]);
            let bottom = &rows[3];
            assert!(
                bottom
                    .iter()
                    .any(|k| k.action == Action::Modifier(Modifier::Control))
            );
            assert!(
                bottom
                    .iter()
                    .any(|k| k.action == Action::Modifier(Modifier::Alt))
            );
            assert!(
                bottom
                    .iter()
                    .any(|k| k.action == Action::Control(Control::Left))
            );
            assert!(
                bottom
                    .iter()
                    .any(|k| k.action == Action::Control(Control::Up))
            );
            assert!(
                bottom
                    .iter()
                    .any(|k| k.action == Action::Control(Control::Down))
            );
            assert!(
                bottom
                    .iter()
                    .any(|k| k.action == Action::Control(Control::Right))
            );
        }
    }
}

#[test]
fn ukrainian_accents_include_ghe_with_upturn_and_missing_letters() {
    assert_eq!(Key::text("г", "Г").offers(), ["ґ"]);
    assert_eq!(Key::text("е", "Е").offers(), ["є", "ё"]);
    assert_eq!(Key::text("и", "И").offers(), ["і", "ї"]);
}

#[test]
fn the_key_changing_layout_is_there_only_with_several() {
    let letters = letters(&keymap("us"), 0);
    let has = |layouts| {
        page(Page::Letters, &letters, layouts, Extras::default())
            .iter()
            .flatten()
            .any(|key| key.action == Action::NextLayout)
    };
    assert!(!has(1));
    assert!(has(2));
}

#[test]
fn the_top_letters_offer_their_digits_unless_a_row_of_digits_is_over_them() {
    let letters = letters(&keymap("us"), 0);
    let without = page(Page::Letters, &letters, 1, Extras::default());
    assert_eq!(without.len(), 4);
    assert!(
        without[0][0].digit.is_none(),
        "Esc must not carry a digit hint"
    );
    assert_eq!(without[0][1].offers(), ["1"]);
    assert_eq!(without[0][3].offers()[..2], ["3", "è"]);
    assert_eq!(without[0][10].offers(), ["0"]);
    assert!(
        without[0][11].digit.is_none(),
        "Backspace must not carry a digit hint"
    );
    assert!(without[1][1].digit.is_none());
    let digits = Extras {
        keys: false,
        digits: true,
    };
    let with = page(Page::Letters, &letters, 1, digits);
    assert_eq!(with.len(), digits.rows() as usize);
    assert_eq!(width(&with[0]), 50);
    assert_eq!(with[0][0].action, Key::symbol("1").action);
    assert!(with.iter().flatten().all(|key| key.digit.is_none()));
}

#[test]
fn the_extra_keys_go_over_every_page_but_the_control_keys() {
    let letters = letters(&keymap("us"), 0);
    let extras = Extras {
        keys: true,
        digits: true,
    };
    for shown in [Page::Letters, Page::Numbers, Page::Symbols] {
        let rows = page(shown, &letters, 1, extras);
        assert_eq!(width(&rows[0]), 50);
        assert_eq!(rows[0][0].action, Key::symbol("~").action);
        assert_eq!(rows[0][9].action, Action::Modifier(Modifier::Super));
        assert!(rows.len() <= extras.rows() as usize);
    }
    let controls = page(Page::Controls, &letters, 1, extras);
    assert_eq!(controls[0][0].action, Action::Control(Control::Function(1)));
    assert_eq!(
        controls[0][11].action,
        Action::Control(Control::Function(12))
    );
    assert_eq!(Control::Function(12).label(), "F12");
    assert!(
        controls
            .iter()
            .flatten()
            .any(|key| key.action == Action::Shift)
    );
    let enter_count = controls
        .iter()
        .flatten()
        .filter(|key| key.action == Action::Enter)
        .count();
    assert_eq!(
        enter_count, 1,
        "controls page must have exactly one Enter key"
    );
    for (idx, row) in controls.iter().enumerate() {
        assert!(
            width(row) <= 50,
            "controls row {idx} width {} overflowed",
            width(row)
        );
    }
}
