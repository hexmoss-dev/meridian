use std::ops::Range;

use crate::{
    draw::drawn,
    input::{Frame, keyed_center},
    tree::{Node, Shown},
};

fn entry_highlights<M>(node: &Node<M>) -> Option<Vec<Range<usize>>> {
    if let Shown::Entry(field) = &node.shown {
        return Some(field.highlights.clone());
    }
    node.children.iter().find_map(entry_highlights)
}

fn matched_slices<'a>(text: &'a str, ranges: &[Range<usize>]) -> Vec<&'a str> {
    let mut slices = Vec::with_capacity(ranges.len());
    let mut prev_end = 0;
    for range in ranges {
        assert!(
            text.is_char_boundary(range.start) && text.is_char_boundary(range.end),
            "highlight range {range:?} must sit on UTF-8 char boundaries in {text:?}"
        );
        assert!(
            range.start >= prev_end && range.start < range.end,
            "highlight range {range:?} must be non-empty and non-overlapping (prev_end={prev_end})"
        );
        prev_end = range.end;
        slices.push(&text[range.clone()]);
    }
    slices
}

#[test]
#[expect(
    clippy::unicode_not_nfc,
    reason = "tests U+212A Kelvin sign case folding"
)]
fn entry_find_maps_unicode_case_folding_byte_lengths_accurately() {
    let cases: &[(&str, &str, &[&str])] = &[
        ("İstanbul", "bul", &["bul"]),
        ("İstanbul", "İstan", &["İstan"]),
        ("İstanbul", "i", &["İ"]),
        ("İi", "i", &["İ", "i"]),
        ("100K and Kelvin", "k", &["K", "K"]),
        ("Kelvin", "kelvin", &["Kelvin"]),
        ("Kelvin", "vin", &["vin"]),
        ("GROẞE", "ße", &["ẞE"]),
        ("İfooẞbar", "foo", &["foo"]),
        ("İfooẞbar", "bar", &["bar"]),
        ("İfooẞbar", "", &[]),
    ];

    for &(text, query, expected) in cases {
        let root = drawn(crate::entry::<()>(text).find(query, Some(0)), 300.0, 60.0);
        let ranges = entry_highlights(&root).expect("entry node");
        let slices = matched_slices(text, &ranges);
        assert_eq!(
            slices, expected,
            "Entry::find({text:?}, {query:?}) produced ranges {ranges:?}"
        );
    }

    let area_text = "İfooẞbar";
    let area_root = drawn(
        crate::text_area::<()>(area_text).find("foo", Some(0)),
        300.0,
        120.0,
    );
    let area_ranges = entry_highlights(&area_root).expect("text area entry node");
    assert_eq!(matched_slices(area_text, &area_ranges), ["foo"]);
}

fn entry_node<M>(node: &Node<M>) -> Option<&Node<M>> {
    if matches!(node.shown, Shown::Entry(_)) {
        return Some(node);
    }
    node.children.iter().find_map(entry_node)
}

fn entry_revealed<M>(node: &Node<M>) -> bool {
    let Shown::Entry(field) = &entry_node(node).expect("entry node").shown else {
        unreachable!();
    };
    field.revealed
}

#[test]
fn entry_revealable_pointer_click_keeps_focus_on_entry() {
    use crate::{Modifiers, WidgetInput};

    let secret = crate::Secret::from("s3cr3t");
    let view = crate::entry_row(
        "Password",
        crate::password_entry(&secret)
            .revealable()
            .on_focus(std::convert::identity),
    );
    let mut root = drawn(view, 400.0, 80.0);
    let entry_id = entry_node(&root)
        .and_then(crate::input::id_of)
        .expect("password entry id");
    let entry_pt =
        keyed_center(&root, Frame::SURFACE, crate::view::Key::of("entry")).expect("entry center");
    let reveal_pt =
        keyed_center(&root, Frame::SURFACE, crate::view::Key::of("reveal")).expect("reveal center");

    let mut focus = crate::focus::Focus::default();
    let mut fingers = crate::input::Fingers::default();
    let mut typesetter = meridian_text::Typesetter::default();
    focus.keyboard(true);

    let now = std::time::Instant::now();
    let mut told = Vec::new();
    let mut lifts = Vec::new();
    focus.pressed(&mut root, entry_pt, true, false, now, &mut typesetter);
    focus.tell(&mut root, &mut told);
    focus.mark(&mut root);
    assert_eq!(focus.focused(), Some(entry_id));
    told.clear();

    focus.pressed(&mut root, reveal_pt, true, false, now, &mut typesetter);
    let _ = fingers.take(
        &mut root,
        &crate::seat::Input::Down {
            by: crate::Finger::Pointer,
            x: reveal_pt.0,
            y: reveal_pt.1,
            keys: Modifiers::default(),
        },
        now,
        now,
        &mut told,
        &mut lifts,
    );
    focus.let_go();
    let _ = fingers.take(
        &mut root,
        &crate::seat::Input::Up {
            by: crate::Finger::Pointer,
        },
        now,
        now,
        &mut told,
        &mut lifts,
    );
    for id in std::mem::take(&mut fingers.pressed.toggles_reveal) {
        root.toggle_reveal(id);
    }
    focus.tell(&mut root, &mut told);
    focus.mark(&mut root);
    assert!(entry_revealed(&root), "pointer click must reveal password");
    assert_eq!(focus.focused(), Some(entry_id));
    assert!(!told.contains(&false));
    assert!(!fingers.pressed.picked);
}

#[test]
fn entry_revealable_keyboard_toggle_keeps_focus_on_button() {
    use crate::{Keystroke, Keysym, Modifiers};

    let secret = crate::Secret::from("s3cr3t");
    let view = crate::entry_row("Password", crate::password_entry(&secret).revealable());
    let mut root = drawn(view, 400.0, 80.0);
    let entry_id = entry_node(&root)
        .and_then(crate::input::id_of)
        .expect("password entry id");
    let mut focus = crate::focus::Focus::default();
    let mut typesetter = meridian_text::Typesetter::default();
    focus.keyboard(true);
    focus.focus_on(entry_id);

    let key = |keysym, pressed| Keystroke {
        keysym,
        plain: keysym,
        latin_keysym: Some(keysym),
        keycode: 0,
        pressed,
        repeat: false,
        modifiers: Modifiers::default(),
        text: String::new(),
    };
    let mut told: Vec<()> = Vec::new();
    focus.key(
        &mut root,
        &key(Keysym::Tab, true),
        &mut typesetter,
        &mut told,
    );
    let eye_id = focus.focused().expect("Tab must reach reveal eye");
    assert_ne!(eye_id, entry_id);

    for expected_revealed in [true, false] {
        focus.key(
            &mut root,
            &key(Keysym::space, true),
            &mut typesetter,
            &mut told,
        );
        focus.key(
            &mut root,
            &key(Keysym::space, false),
            &mut typesetter,
            &mut told,
        );
        for id in std::mem::take(&mut focus.pressed.toggles_reveal) {
            root.toggle_reveal(id);
        }
        focus.tell(&mut root, &mut told);
        focus.mark(&mut root);
        assert_eq!(entry_revealed(&root), expected_revealed);
        assert_eq!(
            focus.focused(),
            Some(eye_id),
            "keyboard Space toggle must keep focus on the persistent reveal button"
        );
    }
}
