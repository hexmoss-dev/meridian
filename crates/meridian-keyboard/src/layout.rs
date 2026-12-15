//! What the keys are: rows of letters read from the XKB layout in use, a
//! page of numbers and symbols, one of more symbols and one of keys with no
//! text, each with a row along the bottom to change page, type a space and
//! go to the next line. Over the letters there can be a row of digits, and
//! over every page but the last a row of the keys terminals and shortcuts
//! need.

use xkbcommon::xkb;

/// The width of a letter's key, in the units keys are laid out in.
pub const LETTER: u32 = 4;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Types its text, the shifted one while shift is on.
    Text {
        plain: String,
        shifted: String,
    },
    Shift,
    Backspace,
    Enter,
    Space,
    Page(Page),
    NextLayout,
    /// A key with no text: Tab, Escape, the arrows and the like.
    Control(Control),
    /// Held down for the next key.
    Modifier(Modifier),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Letters,
    Numbers,
    Symbols,
    Controls,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Control {
    Escape,
    Tab,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
    Delete,
    /// F1 to F12.
    Function(u8),
}

const FUNCTIONS: [&str; 12] = [
    "F1", "F2", "F3", "F4", "F5", "F6", "F7", "F8", "F9", "F10", "F11", "F12",
];

impl Control {
    pub fn label(self) -> &'static str {
        match self {
            Self::Escape => "Esc",
            Self::Tab => "Tab",
            Self::Left => "←",
            Self::Right => "→",
            Self::Up => "↑",
            Self::Down => "↓",
            Self::Home => "Home",
            Self::End => "End",
            Self::PageUp => "PgUp",
            Self::PageDown => "PgDn",
            Self::Delete => "Del",
            Self::Function(number) => FUNCTIONS[usize::from(number - 1)],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Modifier {
    Control,
    Alt,
    Super,
}

impl Modifier {
    pub fn label(self) -> &'static str {
        match self {
            Self::Control => "Ctrl",
            Self::Alt => "Alt",
            Self::Super => "Super",
        }
    }
}

/// The rows a setting adds: the extra keys' over the pages, the digits'
/// over the letters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Extras {
    pub keys: bool,
    pub digits: bool,
}

impl Extras {
    /// How many rows the tallest page has, as every page is that tall.
    pub fn rows(self) -> i32 {
        4 + i32::from(self.keys) + i32::from(self.digits)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Key {
    pub action: Action,
    /// In the units [`LETTER`] counts.
    pub width: u32,
    /// Held, it types this digit, which its corner shows: the top row of
    /// letters' with no row of digits over them.
    pub digit: Option<&'static str>,
}

impl Key {
    pub fn new(action: Action, width: u32) -> Self {
        Self {
            action,
            width,
            digit: None,
        }
    }

    fn text(plain: &str, shifted: &str) -> Self {
        Self::new(
            Action::Text {
                plain: plain.to_owned(),
                shifted: shifted.to_owned(),
            },
            LETTER,
        )
    }

    fn symbol(text: &str) -> Self {
        Self::text(text, text)
    }

    fn sized_symbol(text: &str, width: u32) -> Self {
        Self::new(
            Action::Text {
                plain: text.to_owned(),
                shifted: text.to_owned(),
            },
            width,
        )
    }

    /// What a long press on it offers: its digit, then its accents.
    pub fn offers(&self) -> Vec<&'static str> {
        self.digit
            .into_iter()
            .chain(self.accents().iter().copied())
            .collect()
    }

    fn accents(&self) -> &'static [&'static str] {
        let Action::Text { plain, .. } = &self.action else {
            return &[];
        };
        match plain.as_str() {
            "a" => &["à", "á", "â", "ä", "æ", "ã", "å", "ā", "ą"],
            "c" => &["ç", "ć", "č"],
            "d" => &["ď", "ð"],
            "e" => &["è", "é", "ê", "ë", "ē", "ė", "ę", "ě"],
            "g" => &["ğ"],
            "i" => &["ì", "í", "î", "ï", "ī", "į", "ı"],
            "l" => &["ł", "ľ"],
            "n" => &["ñ", "ń", "ň"],
            "o" => &["ò", "ó", "ô", "ö", "õ", "ø", "ō", "œ"],
            "r" => &["ř"],
            "s" => &["ß", "ś", "š", "ş"],
            "t" => &["ť", "þ"],
            "u" => &["ù", "ú", "û", "ü", "ū", "ů"],
            "y" => &["ý", "ÿ"],
            "z" => &["ž", "ź", "ż"],
            "г" => &["ґ"],
            "е" => &["є", "ё"],
            "и" => &["і", "ї"],
            "ь" => &["ъ", "'"],
            "." => &["!", "?", "*", ">"],
            "," => &[";", ":", "'", "\""],
            "/" => &["~", "\\", "|"],
            "-" => &["_", "+", "="],
            "$" => &["€", "£", "¥", "¢", "₽"],
            "0" => &["°"],
            _ => &[],
        }
    }
}

const ROWS: [&[&str]; 3] = [
    &[
        "AD01", "AD02", "AD03", "AD04", "AD05", "AD06", "AD07", "AD08", "AD09", "AD10", "AD11",
        "AD12",
    ],
    &[
        "AC01", "AC02", "AC03", "AC04", "AC05", "AC06", "AC07", "AC08", "AC09", "AC10", "AC11",
    ],
    &[
        "AB01", "AB02", "AB03", "AB04", "AB05", "AB06", "AB07", "AB08", "AB09", "AB10",
    ],
];

fn typed(keymap: &xkb::Keymap, key: xkb::Keycode, group: u32, level: u32) -> Option<String> {
    let &sym = keymap.key_get_syms_by_level(key, group, level).first()?;
    let text = xkb::keysym_to_utf8(sym);
    let text = text.trim_end_matches('\0');
    (!text.is_empty() && !text.chars().any(char::is_control)).then(|| text.to_owned())
}

/// The letters of layout `group` of `keymap`, row by row, each plain and
/// shifted.
pub fn letters(keymap: &xkb::Keymap, group: u32) -> Vec<Vec<(String, String)>> {
    ROWS.iter()
        .map(|row| {
            row.iter()
                .filter_map(|name| {
                    let key = keymap.key_by_name(*name)?;
                    let plain = typed(keymap, key, group, 0)?;
                    if !plain.chars().all(char::is_alphabetic) {
                        return None;
                    }
                    let shifted =
                        typed(keymap, key, group, 1).unwrap_or_else(|| plain.to_uppercase());
                    Some((plain, shifted))
                })
                .collect()
        })
        .collect()
}

/// What the keys of `page` are, row by row, the letters' from `letters`,
/// the key changing layout's there when there are `layouts` more than one,
/// and the rows `extras` adds. The space bar takes what the bottom row
/// has left of the widest.
pub fn page(
    page: Page,
    letters: &[Vec<(String, String)>],
    layouts: usize,
    extras: Extras,
) -> Vec<Vec<Key>> {
    let mut rows = match page {
        Page::Letters => letter_page(letters, extras.digits),
        Page::Numbers => numbers(),
        Page::Symbols => symbols(),
        Page::Controls => controls(),
    };
    if extras.keys && page != Page::Controls {
        rows.insert(0, extra_keys());
    }
    let widest = rows.iter().map(|row| width(row)).max().unwrap_or(0);
    let mut bottom = bottom_row(page, layouts > 1);
    let space = widest.saturating_sub(width(&bottom)).max(LETTER * 3);
    for key in &mut bottom {
        if key.action == Action::Space {
            key.width = space;
        }
    }
    rows.push(bottom);
    rows
}

const DIGITS: [&str; 10] = ["1", "2", "3", "4", "5", "6", "7", "8", "9", "0"];

fn letter_page(letters: &[Vec<(String, String)>], digits: bool) -> Vec<Vec<Key>> {
    let row = |row: &Vec<(String, String)>| -> Vec<Key> {
        row.iter()
            .map(|(plain, shifted)| Key::text(plain, shifted))
            .collect()
    };
    let mut top = letters.first().map(row).unwrap_or_default();
    if !digits {
        for (key, digit) in top.iter_mut().zip(DIGITS) {
            key.digit = Some(digit);
        }
    }
    let mut upper_row = Vec::with_capacity(top.len() + 2);
    upper_row.push(Key::new(Action::Control(Control::Escape), LETTER));
    upper_row.extend(top);
    upper_row.push(Key::new(Action::Backspace, LETTER * 3 / 2));

    let middle = letters.get(1).map(row).unwrap_or_default();
    let mut home_row = Vec::with_capacity(middle.len() + 2);
    home_row.push(Key::new(Action::Control(Control::Tab), LETTER * 3 / 2));
    home_row.extend(middle);
    home_row.push(Key::new(Action::Enter, LETTER * 2));

    let bottom_letters = letters.get(2).map(row).unwrap_or_default();
    let mut lower_row = Vec::with_capacity(bottom_letters.len() + 5);
    lower_row.push(Key::new(Action::Shift, LETTER * 3 / 2));
    lower_row.extend(bottom_letters);
    lower_row.extend([
        Key::symbol(","),
        Key::symbol("."),
        Key::symbol("/"),
        Key::symbol("-"),
    ]);

    let mut page_rows = vec![upper_row, home_row, lower_row];
    if digits {
        page_rows.insert(
            0,
            DIGITS
                .into_iter()
                .map(|digit| Key::sized_symbol(digit, 5))
                .collect(),
        );
    }
    page_rows
}

fn symbols_row(text: &str) -> Vec<Key> {
    text.split(' ').map(Key::symbol).collect()
}

fn numbers() -> Vec<Vec<Key>> {
    let mut row0 = vec![Key::new(Action::Control(Control::Escape), LETTER)];
    row0.extend(symbols_row("1 2 3 4 5 6 7 8 9 0"));
    row0.push(Key::new(Action::Backspace, LETTER * 3 / 2));

    let mut row1 = vec![Key::new(Action::Control(Control::Tab), LETTER * 3 / 2)];
    row1.extend(symbols_row("@ # $ % & - + ( )"));
    row1.push(Key::new(Action::Enter, LETTER * 2));

    let mut row2 = vec![Key::new(Action::Page(Page::Symbols), LETTER * 3 / 2)];
    row2.extend(symbols_row("* \" ' : ; ! ? / _ = ~"));

    vec![row0, row1, row2]
}

fn symbols() -> Vec<Vec<Key>> {
    let mut row0 = vec![Key::new(Action::Control(Control::Escape), LETTER)];
    row0.extend(symbols_row("~ ` ^ = { } [ ] \\ |"));
    row0.push(Key::new(Action::Backspace, LETTER * 3 / 2));

    let mut row1 = vec![Key::new(Action::Control(Control::Tab), LETTER * 3 / 2)];
    row1.extend(symbols_row("< > € £ ¥ § ° • ±"));
    row1.push(Key::new(Action::Enter, LETTER * 2));

    let mut row2 = vec![Key::new(Action::Page(Page::Numbers), LETTER * 3 / 2)];
    row2.extend(symbols_row("© ® ™ ✓ ¶ ÷ × π ¡ ¿ «"));

    vec![row0, row1, row2]
}

fn extra_keys() -> Vec<Key> {
    let width = 5;
    let control = |control| Key::new(Action::Control(control), width);
    vec![
        Key::sized_symbol("~", width),
        Key::sized_symbol("|", width),
        Key::sized_symbol("\\", width),
        Key::sized_symbol("_", width),
        control(Control::Home),
        control(Control::End),
        control(Control::PageUp),
        control(Control::PageDown),
        control(Control::Delete),
        Key::new(Action::Modifier(Modifier::Super), width),
    ]
}

fn controls() -> Vec<Vec<Key>> {
    let control = |control, width| Key::new(Action::Control(control), width);
    let modifier = |modifier, width| Key::new(Action::Modifier(modifier), width);
    let moving = vec![
        control(Control::Escape, 5),
        control(Control::Tab, 5),
        control(Control::Home, 6),
        control(Control::End, 6),
        control(Control::PageUp, 7),
        control(Control::PageDown, 7),
        control(Control::Delete, 6),
        Key::new(Action::Backspace, 8),
    ];
    let held = vec![
        Key::new(Action::Shift, 8),
        modifier(Modifier::Control, 7),
        modifier(Modifier::Alt, 7),
        modifier(Modifier::Super, 8),
        control(Control::Left, 5),
        control(Control::Up, 5),
        control(Control::Down, 5),
        control(Control::Right, 5),
    ];
    vec![
        (1..=12)
            .map(|number| control(Control::Function(number), LETTER))
            .collect(),
        moving,
        held,
    ]
}

fn bottom_row(page: Page, layouts: bool) -> Vec<Key> {
    let arrow = |control| Key::new(Action::Control(control), 3);
    let space = Key::new(Action::Space, 0);
    match page {
        Page::Letters | Page::Numbers | Page::Symbols => {
            let toggle = if page == Page::Letters {
                Action::Page(Page::Numbers)
            } else {
                Action::Page(Page::Letters)
            };
            let mut row = vec![
                Key::new(toggle, 5),
                Key::new(Action::Modifier(Modifier::Control), LETTER),
                Key::new(Action::Modifier(Modifier::Alt), LETTER),
            ];
            if layouts {
                row.push(Key::new(Action::NextLayout, LETTER));
            }
            row.extend([
                space,
                Key::new(Action::Page(Page::Controls), LETTER),
                arrow(Control::Left),
                arrow(Control::Up),
                arrow(Control::Down),
                arrow(Control::Right),
            ]);
            row
        }
        Page::Controls => vec![
            Key::new(Action::Page(Page::Letters), LETTER * 3 / 2),
            Key::new(Action::Page(Page::Numbers), LETTER * 3 / 2),
            space,
            Key::new(Action::Enter, LETTER * 2),
        ],
    }
}

/// How wide a row is, in the units keys are.
pub fn width(row: &[Key]) -> u32 {
    row.iter().map(|key| key.width).sum()
}

#[cfg(test)]
mod tests {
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
}
