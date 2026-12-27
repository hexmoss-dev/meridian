use meridian_text::{Font, Typesetter};

use super::{Composed, Field, Preedit, Secret, Struck};
use crate::view::{Keystroke, Keysym, Modifiers};

fn field(text: &str, secret: bool) -> Field {
    Field::new(Secret::from(text), secret, String::new(), Font::BODY)
}

fn press(keysym: Keysym, text: &str, modifiers: Modifiers) -> Keystroke {
    Keystroke {
        keysym,
        plain: keysym,
        text: text.to_owned(),
        modifiers,
        pressed: true,
        repeat: false,
        keycode: 0,
        latin_keysym: None,
    }
}

fn key(
    field: &mut Field,
    keysym: Keysym,
    modifiers: Modifiers,
    typesetter: &mut Typesetter,
) -> Struck {
    field.key(&press(keysym, "", modifiers), typesetter)
}

const NONE: Modifiers = Modifiers {
    shift: false,
    control: false,
    alt: false,
    logo: false,
    caps_lock: false,
    num_lock: false,
    altgr: false,
};
const SHIFT: Modifiers = Modifiers {
    shift: true,
    ..NONE
};
const CONTROL: Modifiers = Modifiers {
    control: true,
    ..NONE
};

#[test]
fn a_completion_shows_selected_after_its_text_until_typed_over_or_taken() {
    let mut typesetter = Typesetter::default();
    let mut field = field("/ho", false);
    let describe = |field: &mut Field, text: &str, completion: &str| {
        field.completion = completion.to_owned();
        field.describe(Secret::from(text), false, false, Font::BODY);
        (field.text.as_str().to_owned(), field.selection())
    };
    assert_eq!(describe(&mut field, "/ho", "me/"), ("/home/".into(), 3..6));
    assert_eq!(
        describe(&mut field, "/ho", "me/"),
        ("/home/".into(), 3..6),
        "described again, it stays"
    );
    assert_eq!(
        field.key(&press(Keysym::m, "m", NONE), &mut typesetter),
        Struck::Changed
    );
    assert_eq!(field.text.as_str(), "/hom", "typed in its place");
    assert_eq!(describe(&mut field, "/hom", "e/"), ("/home/".into(), 4..6));
    assert_eq!(
        describe(&mut field, "/hom", "eless/"),
        ("/homeless/".into(), 4..10),
        "another completion takes its place"
    );
    key(&mut field, Keysym::BackSpace, NONE, &mut typesetter);
    assert_eq!(describe(&mut field, "/hom", ""), ("/hom".into(), 4..4));
    key(&mut field, Keysym::Left, NONE, &mut typesetter);
    assert_eq!(
        describe(&mut field, "/hom", "e/"),
        ("/hom".into(), 3..3),
        "not with the caret inside"
    );
    key(&mut field, Keysym::End, NONE, &mut typesetter);
    assert_eq!(describe(&mut field, "/hom", "e/"), ("/home/".into(), 4..6));
    assert!(field.completes());
    assert_eq!(
        key(&mut field, Keysym::Tab, NONE, &mut typesetter),
        Struck::Moved
    );
    assert_eq!((field.text.as_str(), field.selection()), ("/home/", 6..6));
    assert!(!field.completes(), "taken into the text");
}

#[test]
fn a_completion_shown_keeps_the_typing_before_it_to_be_undone() {
    let mut typesetter = Typesetter::default();
    let mut field = field("/h", false);
    field.key(&press(Keysym::o, "o", NONE), &mut typesetter);
    field.completion = "me/".to_owned();
    for _ in 0..2 {
        field.describe(Secret::from("/ho"), false, false, Font::BODY);
    }
    assert_eq!(field.text.as_str(), "/home/");
    assert_eq!(
        field.key(&press(Keysym::z, "", CONTROL), &mut typesetter),
        Struck::Changed
    );
    assert_eq!(field.text.as_str(), "/h");
}

#[test]
fn keys_type_move_select_and_delete() {
    let mut typesetter = Typesetter::default();
    let mut field = field("one two", false);
    assert_eq!(
        field.key(&press(Keysym::exclam, "!", NONE), &mut typesetter),
        Struck::Changed
    );
    assert_eq!(field.text.as_str(), "one two!");
    key(&mut field, Keysym::Left, CONTROL, &mut typesetter);
    key(&mut field, Keysym::BackSpace, CONTROL, &mut typesetter);
    assert_eq!(field.text.as_str(), "two!");
    key(&mut field, Keysym::End, SHIFT, &mut typesetter);
    assert_eq!(field.selection(), 0..4);
    field.key(&press(Keysym::x, "x", NONE), &mut typesetter);
    assert_eq!(field.text.as_str(), "x");
    key(&mut field, Keysym::Home, NONE, &mut typesetter);
    key(&mut field, Keysym::Delete, NONE, &mut typesetter);
    assert_eq!(field.text.as_str(), "");
    assert_eq!(
        key(&mut field, Keysym::BackSpace, NONE, &mut typesetter),
        Struck::Passed,
        "nothing to delete"
    );
    assert_eq!(
        field.key(&press(Keysym::a, "a", CONTROL), &mut typesetter),
        Struck::Moved,
        "Ctrl+A selects, types nothing"
    );
    assert_eq!(
        key(&mut field, Keysym::Tab, NONE, &mut typesetter),
        Struck::Passed
    );
}

#[test]
fn a_secret_shows_dots_and_is_edited_by_characters() {
    let mut typesetter = Typesetter::default();
    let mut field = field("pässwörd", true);
    assert_eq!(field.shown(), "\u{25CF}".repeat(8));
    key(&mut field, Keysym::Left, NONE, &mut typesetter);
    key(&mut field, Keysym::Left, NONE, &mut typesetter);
    key(&mut field, Keysym::BackSpace, NONE, &mut typesetter);
    assert_eq!(field.text.as_str(), "pässwrd");
    key(&mut field, Keysym::Left, SHIFT, &mut typesetter);
    key(&mut field, Keysym::Left, SHIFT, &mut typesetter);
    assert_eq!(&field.text.as_str()[field.selection()], "sw");
    field.key(&press(Keysym::z, "z", NONE), &mut typesetter);
    assert_eq!(field.text.as_str(), "päszrd");
    key(&mut field, Keysym::Left, CONTROL, &mut typesetter);
    assert_eq!(field.selection(), 0..0, "no words in dots, as GTK has it");
    assert_eq!(format!("{:?}", field.text), "Secret(\u{2026})");
}

#[test]
fn a_secret_revealed_shows_its_text_and_still_is_never_copied_or_told() {
    let mut typesetter = Typesetter::default();
    let mut field = field("open sesame", true);
    let font = field.font.clone();
    field.describe(field.text.clone(), true, true, font.clone());
    assert_eq!(field.shown(), "open sesame");
    key(&mut field, Keysym::Left, CONTROL, &mut typesetter);
    assert_eq!(field.selection(), 5..5, "words, as it shows them");
    key(&mut field, Keysym::a, CONTROL, &mut typesetter);
    assert_eq!(
        key(&mut field, Keysym::c, CONTROL, &mut typesetter),
        Struck::Passed
    );
    assert_eq!(field.surrounding(), None);
    field.describe(field.text.clone(), true, false, font);
    assert_eq!(field.shown(), "\u{25CF}".repeat(11));
}

#[test]
fn a_centred_line_is_in_the_middle_while_it_fits() {
    let mut typesetter = Typesetter::default();
    let mut field = field("short", false);
    field.centred = true;
    let width = field.line(&mut typesetter).width();
    field.follow_caret(width + 40.0, 20.0, &mut typesetter);
    assert!((field.scroll + 20.0).abs() <= 1.0, "{}", field.scroll);
    field.follow_caret(width / 2.0, 20.0, &mut typesetter);
    assert!(
        (field.scroll - width / 2.0).abs() < 0.5,
        "moved to show the caret"
    );
}

#[test]
fn the_line_moves_to_show_the_caret() {
    let mut typesetter = Typesetter::default();
    let mut field = field("a line far longer than its field", false);
    field.follow_caret(40.0, 20.0, &mut typesetter);
    let end = field.line(&mut typesetter).width();
    assert!((field.scroll - (end - 40.0)).abs() < 0.5);
    key(&mut field, Keysym::Home, NONE, &mut typesetter);
    field.follow_caret(40.0, 20.0, &mut typesetter);
    assert!(field.scroll.abs() < f32::EPSILON);
    field.point(20.0, 0.0, false, &mut typesetter);
    let (caret, _, _) = field.caret(&mut typesetter);
    assert!((caret - 20.0).abs() < 5.0, "{caret}");
}

#[test]
fn text_described_anew_puts_the_caret_at_its_end() {
    let mut typesetter = Typesetter::default();
    let mut field = field("one", false);
    key(&mut field, Keysym::Home, NONE, &mut typesetter);
    field.describe(Secret::from("one"), false, false, field.font.clone());
    assert_eq!(field.selection(), 0..0, "the same text keeps the caret");
    field.describe(Secret::from(""), false, false, field.font.clone());
    assert_eq!(field.selection(), 0..0);
    assert_eq!(field.text.as_str(), "");
}

fn preedit(text: &str, caret: Option<std::ops::Range<usize>>) -> Preedit {
    Preedit {
        text: Secret::from(text),
        caret,
    }
}

#[test]
fn an_input_method_deletes_round_the_selection_commits_and_composes() {
    let mut typesetter = Typesetter::default();
    let mut field = field("say hello", false);
    key(&mut field, Keysym::Left, SHIFT, &mut typesetter);
    let composed = Composed {
        delete: (2, 0),
        commit: Some(Secret::from("X")),
        preedit: None,
    };
    assert!(field.compose(composed));
    assert_eq!(
        field.text.as_str(),
        "say heX",
        "two bytes before the selection, then it"
    );
    assert_eq!(field.selection(), 7..7);

    let composing = Composed {
        preedit: Some(preedit("ny", Some(1..1))),
        ..Composed::default()
    };
    assert!(
        !field.compose(composing),
        "only composed, the text is the same"
    );
    assert_eq!(field.shown(), "say heXny");
    let marks = field.marks(&mut typesetter);
    let line = field.line(&mut typesetter);
    assert_eq!(marks.composed, line.boxes(7..9));
    assert_eq!(
        marks.caret,
        Some(line.caret_place(8)),
        "within what is composed"
    );
    let past = line.caret(9);
    field.point(past, 0.0, false, &mut typesetter);
    assert_eq!(
        field.selection(),
        7..7,
        "past what is composed is the caret"
    );

    field.compose(Composed::default());
    assert_eq!(field.shown(), "say heX", "what is not composed again goes");
}

#[test]
fn insert_and_delete_handle_active_ime_preedit() {
    let mut typesetter = Typesetter::default();
    let mut field = field("say hello", false);
    field.anchor = 4;
    field.caret = 4;
    field.compose(Composed {
        preedit: Some(preedit("ny", Some(2..2))),
        ..Composed::default()
    });
    assert!(field.preedit.is_some());
    field.insert("!");
    assert!(
        field.preedit.is_none(),
        "direct insert must clear stale IME preedit"
    );
    assert_eq!(field.shown(), "say !hello");

    let mut del_field = field_at("say hello", 4);
    del_field.compose(Composed {
        preedit: Some(preedit("ny", Some(2..2))),
        ..Composed::default()
    });
    let struck = key(&mut del_field, Keysym::Delete, NONE, &mut typesetter);
    assert_eq!(
        struck,
        Struck::Changed,
        "Delete during preedit must not no-op"
    );
    assert_eq!(del_field.text.as_str(), "say ello");
    assert!(del_field.preedit.is_none());
}

fn field_at(text: &str, caret: usize) -> super::Field {
    let mut f = field(text, false);
    f.anchor = caret;
    f.caret = caret;
    f
}

#[test]
fn what_is_composed_in_a_secret_shows_as_dots_and_none_of_it_is_told() {
    let mut typesetter = Typesetter::default();
    let mut field = field("pw", true);
    assert_eq!(field.surrounding(), None);
    field.compose(Composed {
        preedit: Some(preedit("äb", None)),
        ..Composed::default()
    });
    assert_eq!(field.shown(), "\u{25CF}".repeat(4));
    assert_eq!(field.marks(&mut typesetter).caret, None, "hidden");
    field.compose(Composed {
        commit: Some(Secret::from("äb")),
        ..Composed::default()
    });
    assert_eq!(field.text.as_str(), "pwäb");
}

#[test]
fn an_input_method_is_told_the_text_round_the_caret() {
    let mut typesetter = Typesetter::default();
    let mut field = field("one two", false);
    key(&mut field, Keysym::Left, CONTROL, &mut typesetter);
    key(&mut field, Keysym::End, SHIFT, &mut typesetter);
    assert_eq!(field.surrounding(), Some(("one two".to_owned(), 7, 4)));

    let long = "é".repeat(3000);
    let field = super::Field::new(
        Secret::from(long.as_str()),
        false,
        String::new(),
        Font::BODY,
    );
    let (text, caret, anchor) = field.surrounding().unwrap();
    assert!(text.len() < super::SURROUNDING);
    assert_eq!((caret, anchor), (text.len(), text.len()));
    assert!(long.ends_with(&text));
}

#[test]
fn the_clipboard_keys_copy_cut_and_paste_but_never_copy_a_secret() {
    let mut typesetter = Typesetter::default();
    let mut field = field("one two", false);
    key(&mut field, Keysym::Left, CONTROL, &mut typesetter);
    key(&mut field, Keysym::End, SHIFT, &mut typesetter);
    let copied = Struck::Copy {
        text: "two".to_owned(),
        cut: false,
    };
    assert_eq!(key(&mut field, Keysym::c, CONTROL, &mut typesetter), copied);
    assert_eq!(field.text.as_str(), "one two");
    assert_eq!(
        key(&mut field, Keysym::x, CONTROL, &mut typesetter),
        Struck::Copy {
            text: "two".to_owned(),
            cut: true
        }
    );
    assert_eq!(field.text.as_str(), "one ");
    assert_eq!(
        key(&mut field, Keysym::v, CONTROL, &mut typesetter),
        Struck::Paste
    );
    assert!(field.paste(&Secret::from("t\two\n")));
    assert_eq!(field.text.as_str(), "one two", "no control characters");

    let mut secret = super::Field::new(Secret::from("pw"), true, String::new(), Font::BODY);
    key(&mut secret, Keysym::a, CONTROL, &mut typesetter);
    assert_eq!(
        key(&mut secret, Keysym::c, CONTROL, &mut typesetter),
        Struck::Passed
    );
    assert_eq!(
        key(&mut secret, Keysym::x, CONTROL, &mut typesetter),
        Struck::Passed
    );
    assert!(secret.paste(&Secret::from("sesame\n")));
    assert_eq!(secret.text.as_str(), "sesame", "pasted over all of it");
}

#[test]
fn lines_are_typed_moved_between_and_submitted() {
    let mut typesetter = Typesetter::default();
    let mut field = field("ab", false);
    field.lines = true;
    field.follow_caret(200.0, 100.0, &mut typesetter);
    assert_eq!(
        key(&mut field, Keysym::Return, NONE, &mut typesetter),
        Struck::Changed
    );
    field.key(&press(Keysym::c, "cd", NONE), &mut typesetter);
    assert_eq!(field.text.as_str(), "ab\ncd");
    key(&mut field, Keysym::Up, NONE, &mut typesetter);
    assert_eq!(field.caret, 2);
    key(&mut field, Keysym::Home, SHIFT, &mut typesetter);
    assert_eq!(field.selection(), 0..2);
    key(&mut field, Keysym::Down, NONE, &mut typesetter);
    key(&mut field, Keysym::End, NONE, &mut typesetter);
    assert_eq!(field.caret, 5);
    key(&mut field, Keysym::Down, NONE, &mut typesetter);
    assert_eq!(field.caret, 5);
    assert_eq!(
        key(&mut field, Keysym::Return, CONTROL, &mut typesetter),
        Struck::Passed
    );
    assert!(field.paste(&Secret::from("\nef")));
    assert_eq!(field.text.as_str(), "ab\ncd\nef");
    let (_, below, _) = field.caret(&mut typesetter);
    let (_, top, _) = field.line(&mut typesetter).caret_place(0);
    field.point(0.0, top + 1.0, false, &mut typesetter);
    assert_eq!(field.caret, 0);
    field.point(0.0, below + 1.0, false, &mut typesetter);
    assert_eq!(field.caret, 6);
}

#[test]
fn lines_scroll_up_to_show_the_caret() {
    let mut typesetter = Typesetter::default();
    let mut field = field("1\n2\n3\n4\n5", false);
    field.lines = true;
    let line = typesetter.editable("", &field.font).height();
    field.follow_caret(200.0, line * 2.0, &mut typesetter);
    assert!(
        (field.scroll_down - line * 3.0).abs() < 1.0,
        "{}",
        field.scroll_down
    );
    field.select_all();
    field.go(0, false);
    field.follow_caret(200.0, line * 2.0, &mut typesetter);
    assert!(field.scroll_down.abs() < f32::EPSILON);
}

#[test]
fn edits_are_undone_a_word_at_a_time_and_made_again() {
    let mut typesetter = Typesetter::default();
    let mut field = field("", false);
    for typed in ["a", "b", " ", "c", "d"] {
        field.key(&press(Keysym::a, typed, NONE), &mut typesetter);
    }
    key(&mut field, Keysym::BackSpace, NONE, &mut typesetter);
    assert_eq!(field.text.as_str(), "ab c");
    let undo = |field: &mut Field, typesetter: &mut Typesetter| {
        let struck = key(field, Keysym::z, CONTROL, typesetter);
        (struck, field.text.as_str().to_owned())
    };
    assert_eq!(
        undo(&mut field, &mut typesetter),
        (Struck::Changed, "ab cd".to_owned())
    );
    assert_eq!(undo(&mut field, &mut typesetter).1, "ab");
    assert_eq!(undo(&mut field, &mut typesetter).1, "");
    assert_eq!(undo(&mut field, &mut typesetter).0, Struck::Handled);
    key(
        &mut field,
        Keysym::z,
        Modifiers {
            shift: true,
            ..CONTROL
        },
        &mut typesetter,
    );
    assert_eq!(field.text.as_str(), "ab");
    assert_eq!(field.caret, 2);
    field.key(&press(Keysym::x, "x", NONE), &mut typesetter);
    assert_eq!(
        key(&mut field, Keysym::y, CONTROL, &mut typesetter),
        Struck::Handled
    );
    assert!(field.paste(&Secret::from("!")));
    assert_eq!(undo(&mut field, &mut typesetter).1, "abx");
}

#[test]
fn nothing_of_a_secret_is_kept_to_undo() {
    let mut typesetter = Typesetter::default();
    let mut field = field("", true);
    field.key(&press(Keysym::a, "pw", NONE), &mut typesetter);
    assert_eq!(
        key(&mut field, Keysym::z, CONTROL, &mut typesetter),
        Struck::Handled
    );
    assert_eq!(field.text.as_str(), "pw");
}

#[test]
fn read_only_field_allows_selection_and_copy_but_blocks_edits() {
    let mut typesetter = Typesetter::default();
    let mut field = field("meridian toolkit", false);
    field.read_only = true;
    assert!(field.marks(&mut typesetter).caret.is_none());

    assert_eq!(
        field.key(&press(Keysym::x, "x", NONE), &mut typesetter),
        Struck::Passed
    );
    assert_eq!(
        key(&mut field, Keysym::BackSpace, NONE, &mut typesetter),
        Struck::Passed
    );
    assert!(!field.paste(&Secret::from("paste")));
    assert!(!field.compose(Composed {
        commit: Some(Secret::from("ime")),
        ..Composed::default()
    }));
    assert_eq!(field.text.as_str(), "meridian toolkit");

    assert_eq!(
        key(&mut field, Keysym::a, CONTROL, &mut typesetter),
        Struck::Moved
    );
    assert_eq!(
        key(&mut field, Keysym::c, CONTROL, &mut typesetter),
        Struck::Copy {
            text: "meridian toolkit".to_owned(),
            cut: false,
        }
    );
    assert_eq!(
        key(&mut field, Keysym::x, CONTROL, &mut typesetter),
        Struck::Passed
    );
    assert_eq!(
        key(&mut field, Keysym::v, CONTROL, &mut typesetter),
        Struck::Passed
    );
    assert_eq!(field.text.as_str(), "meridian toolkit");
}

#[test]
fn multiline_submit_on_enter_passes_plain_return_and_inserts_on_shift_return() {
    let mut typesetter = Typesetter::default();
    let mut field = field("hello", false);
    field.lines = true;
    field.submit_on_enter = true;

    assert_eq!(
        key(&mut field, Keysym::Return, NONE, &mut typesetter),
        Struck::Passed,
        "plain Return passes through to submit"
    );
    assert_eq!(field.text.as_str(), "hello");

    assert_eq!(
        key(&mut field, Keysym::Return, SHIFT, &mut typesetter),
        Struck::Changed,
        "Shift+Return inserts a newline"
    );
    assert_eq!(field.text.as_str(), "hello\n");
}

#[test]
fn ime_surrounding_delete_strips_active_completion() {
    let mut entry = field("abcde", false);
    entry.completion = "f".to_owned();
    entry.describe(Secret::from("abcde"), false, false, Font::BODY);
    assert_eq!(entry.text.as_str(), "abcdef");
    assert!(entry.completes());

    assert!(entry.compose(Composed {
        delete: (2, 0),
        commit: None,
        preedit: None,
    }));
    entry.complete();
    assert_eq!(entry.text.as_str(), "abc");
    assert_eq!(entry.selection(), 3..3);
    assert!(!entry.completes());
    entry.describe(Secret::from("abc"), false, false, Font::BODY);
    assert_eq!(entry.text.as_str(), "abcf");
    assert_eq!(entry.selection(), 3..4);
    assert!(entry.completes());

    let mut multibyte = field("ab", false);
    multibyte.completion = "é".to_owned();
    multibyte.describe(Secret::from("ab"), false, false, Font::BODY);
    assert!(multibyte.compose(Composed {
        delete: (1, 0),
        commit: None,
        preedit: None,
    }));
    multibyte.completion.clear();
    multibyte.describe(Secret::from("a"), false, false, Font::BODY);
    assert_eq!(multibyte.text.as_str(), "a");
    assert_eq!(multibyte.selection(), 1..1);
    assert!(!multibyte.completes());

    let mut preedited = field("/ho", false);
    preedited.completion = "me/".to_owned();
    preedited.describe(Secret::from("/ho"), false, false, Font::BODY);
    assert!(!preedited.compose(Composed::default()));
    assert!(preedited.completes());
    assert_eq!(preedited.text.as_str(), "/home/");
    assert!(!preedited.compose(Composed {
        preedit: Some(preedit("m", None)),
        ..Composed::default()
    }));
    assert!(!preedited.completes());
    assert_eq!(preedited.text.as_str(), "/ho");
    assert_eq!(preedited.shown(), "/hom");
}

#[test]
fn non_latin_layout_editing_shortcuts_use_latin_keysym() {
    let mut typesetter = Typesetter::default();
    let mut entry = field("one two", false);
    let with_latin =
        |keysym: Keysym, plain: Keysym, latin: Keysym, modifiers: Modifiers| Keystroke {
            keysym,
            plain,
            text: String::new(),
            modifiers,
            pressed: true,
            repeat: false,
            keycode: 0,
            latin_keysym: Some(latin),
        };
    let ctrl_shift = Modifiers {
        shift: true,
        ..CONTROL
    };

    entry.key(&press(Keysym::exclam, "!", NONE), &mut typesetter);
    assert_eq!(entry.text.as_str(), "one two!");

    let ctrl_a = with_latin(Keysym::Cyrillic_ef, Keysym::Cyrillic_ef, Keysym::a, CONTROL);
    assert_eq!(entry.key(&ctrl_a, &mut typesetter), Struck::Moved);
    assert_eq!(entry.selection(), 0..8);

    let ctrl_c = with_latin(Keysym::Cyrillic_es, Keysym::Cyrillic_es, Keysym::c, CONTROL);
    assert_eq!(
        entry.key(&ctrl_c, &mut typesetter),
        Struck::Copy {
            text: "one two!".to_owned(),
            cut: false,
        }
    );

    let ctrl_x = with_latin(
        Keysym::Cyrillic_che,
        Keysym::Cyrillic_che,
        Keysym::x,
        CONTROL,
    );
    assert_eq!(
        entry.key(&ctrl_x, &mut typesetter),
        Struck::Copy {
            text: "one two!".to_owned(),
            cut: true,
        }
    );
    assert_eq!(entry.text.as_str(), "");

    let ctrl_v = with_latin(Keysym::Cyrillic_em, Keysym::Cyrillic_em, Keysym::v, CONTROL);
    assert_eq!(entry.key(&ctrl_v, &mut typesetter), Struck::Paste);

    let ctrl_z = with_latin(Keysym::Cyrillic_ya, Keysym::Cyrillic_ya, Keysym::z, CONTROL);
    assert_eq!(entry.key(&ctrl_z, &mut typesetter), Struck::Changed);
    assert_eq!(entry.text.as_str(), "one two!");

    let ctrl_shift_z = with_latin(
        Keysym::Cyrillic_YA,
        Keysym::Cyrillic_ya,
        Keysym::z,
        ctrl_shift,
    );
    assert_eq!(entry.key(&ctrl_shift_z, &mut typesetter), Struck::Changed);
    assert_eq!(entry.text.as_str(), "");

    assert_eq!(entry.key(&ctrl_z, &mut typesetter), Struck::Changed);
    assert_eq!(entry.text.as_str(), "one two!");

    let ctrl_y = with_latin(Keysym::Cyrillic_en, Keysym::Cyrillic_en, Keysym::y, CONTROL);
    assert_eq!(entry.key(&ctrl_y, &mut typesetter), Struck::Changed);
    assert_eq!(entry.text.as_str(), "");

    let latin_ctrl_q = with_latin(Keysym::q, Keysym::q, Keysym::a, CONTROL);
    assert_eq!(entry.key(&latin_ctrl_q, &mut typesetter), Struck::Passed);
}

#[test]
fn preedit_over_selection_keeps_undo_snapshot_and_clears_preedit_on_undo() {
    let mut typesetter = Typesetter::default();
    let mut entry = field("hello world", false);
    let word_select = Modifiers {
        control: true,
        shift: true,
        ..NONE
    };
    entry.key(&press(Keysym::Left, "", word_select), &mut typesetter);
    assert_eq!(entry.selection(), 6..11);

    assert!(entry.compose(Composed {
        preedit: Some(preedit("ka", None)),
        ..Composed::default()
    }));
    assert_eq!(entry.text.as_str(), "hello ");
    assert_eq!(entry.shown(), "hello ka");

    assert_eq!(
        entry.key(&press(Keysym::z, "", CONTROL), &mut typesetter),
        Struck::Changed
    );
    assert_eq!(entry.text.as_str(), "hello world");
    assert_eq!(entry.selection(), 6..11);
    assert!(entry.preedit.is_none());
    assert_eq!(entry.shown(), "hello world");

    entry.key(&press(Keysym::Right, "", NONE), &mut typesetter);
    entry.compose(Composed {
        preedit: Some(preedit("ni", None)),
        ..Composed::default()
    });
    assert_eq!(entry.shown(), "hello worldni");
    assert_eq!(
        entry.key(&press(Keysym::y, "", CONTROL), &mut typesetter),
        Struck::Changed
    );
    assert!(entry.preedit.is_none());
    assert_eq!(entry.shown(), "hello ");

    let mut both = field("abc", false);
    both.select_all();
    assert!(both.compose(Composed {
        commit: Some(Secret::from("X")),
        preedit: Some(preedit("y", None)),
        ..Composed::default()
    }));
    assert_eq!(both.undos.len(), 1);
    assert_eq!(
        both.key(&press(Keysym::z, "", CONTROL), &mut typesetter),
        Struck::Changed
    );
    assert!(both.preedit.is_none());
    assert_eq!(both.shown(), "abc");
}

#[test]
fn external_revert_clears_active_preedit() {
    let mut entry = field("alpha", false);
    entry.compose(Composed {
        preedit: Some(preedit("ka", None)),
        ..Composed::default()
    });
    assert_eq!(entry.shown(), "alphaka");

    entry.describe(Secret::from("beta"), false, false, Font::BODY);
    assert_eq!(entry.text.as_str(), "beta");
    assert!(entry.preedit.is_none());
    assert_eq!(entry.shown(), "beta");

    entry.compose(Composed {
        preedit: Some(preedit("ni", None)),
        ..Composed::default()
    });
    assert_eq!(entry.shown(), "betani");
    entry.revert();
    assert!(entry.preedit.is_none());
    assert_eq!(entry.shown(), "beta");
}

#[test]
fn undo_history_evicts_oldest_snapshot_at_cap() {
    let mut typesetter = Typesetter::default();
    let mut entry = field("", false);
    for _ in 0..(super::UNDOS + 5) {
        assert!(entry.paste(&Secret::from("a")));
    }
    assert_eq!(entry.undos.len(), super::UNDOS);
    for _ in 0..super::UNDOS {
        assert_eq!(
            entry.key(&press(Keysym::z, "", CONTROL), &mut typesetter),
            Struck::Changed
        );
    }
    assert_eq!(entry.text.as_str(), "aaaaa");
    assert_eq!(
        entry.key(&press(Keysym::z, "", CONTROL), &mut typesetter),
        Struck::Handled
    );
}

#[test]
fn modified_navigation_keys_pass_through_to_ancestor_shortcuts() {
    let mut typesetter = Typesetter::default();
    let alt = Modifiers { alt: true, ..NONE };
    let logo = Modifiers { logo: true, ..NONE };
    let alt_shift = Modifiers {
        alt: true,
        shift: true,
        ..NONE
    };

    let mut single = field("hello world", false);
    single.go(5, false);
    for (keysym, mods) in [
        (Keysym::Left, alt),
        (Keysym::Right, alt),
        (Keysym::Home, alt),
        (Keysym::End, alt),
        (Keysym::Left, logo),
        (Keysym::Right, logo),
        (Keysym::Home, logo),
        (Keysym::End, logo),
        (Keysym::Left, alt_shift),
        (Keysym::Right, alt_shift),
    ] {
        assert_eq!(
            key(&mut single, keysym, mods, &mut typesetter),
            Struck::Passed,
            "single-line entry must pass {keysym:?} with {mods:?}"
        );
        assert_eq!(single.selection(), 5..5);
    }

    let mut multi = field("line one\nline two\nline three", false);
    multi.lines = true;
    multi.go(12, false);
    for (keysym, mods) in [
        (Keysym::Up, alt),
        (Keysym::Down, alt),
        (Keysym::Up, CONTROL),
        (Keysym::Down, CONTROL),
        (Keysym::Up, logo),
        (Keysym::Down, logo),
        (Keysym::Left, alt),
        (Keysym::Right, alt),
        (Keysym::Home, alt),
        (Keysym::End, alt),
        (Keysym::Home, logo),
        (Keysym::End, logo),
    ] {
        assert_eq!(
            key(&mut multi, keysym, mods, &mut typesetter),
            Struck::Passed,
            "multiline entry must pass {keysym:?} with {mods:?}"
        );
        assert_eq!(multi.selection(), 12..12);
    }
}

#[test]
fn ctrl_shift_and_ctrl_alt_or_logo_editing_shortcuts_pass_through() {
    let mut typesetter = Typesetter::default();
    let ctrl_shift = Modifiers {
        control: true,
        shift: true,
        ..NONE
    };
    let ctrl_alt = Modifiers {
        control: true,
        alt: true,
        ..NONE
    };
    let ctrl_logo = Modifiers {
        control: true,
        logo: true,
        ..NONE
    };

    let mut entry = field("hello", false);
    entry.key(&press(Keysym::exclam, "!", NONE), &mut typesetter);
    entry.select_all();
    assert_eq!(entry.selection(), 0..6);

    for (keysym, mods) in [
        (Keysym::c, ctrl_shift),
        (Keysym::C, ctrl_shift),
        (Keysym::a, ctrl_shift),
        (Keysym::v, ctrl_shift),
        (Keysym::x, ctrl_shift),
        (Keysym::Insert, ctrl_shift),
        (Keysym::c, ctrl_alt),
        (Keysym::a, ctrl_alt),
        (Keysym::v, ctrl_alt),
        (Keysym::x, ctrl_alt),
        (Keysym::c, ctrl_logo),
        (Keysym::a, ctrl_logo),
        (Keysym::v, ctrl_logo),
        (Keysym::x, ctrl_logo),
        (Keysym::z, ctrl_logo),
        (Keysym::y, ctrl_logo),
        (Keysym::y, ctrl_shift),
    ] {
        assert_eq!(
            key(&mut entry, keysym, mods, &mut typesetter),
            Struck::Passed,
            "entry must pass {keysym:?} with {mods:?}"
        );
        assert_eq!(entry.text.as_str(), "hello!");
        assert_eq!(entry.selection(), 0..6);
    }
}
