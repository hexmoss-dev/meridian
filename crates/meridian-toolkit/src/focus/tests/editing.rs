use super::super::Focus;
use super::Told;
use super::struck;
use super::tap;
use crate::Widget;
use crate::WidgetInput;
use crate::WidgetLayout;
use crate::WidgetLook;
use crate::draw::drawn;
use crate::input::id_of;
use crate::tree::Node;
use crate::tree::Shown;
use crate::view::Key;
use crate::view::Keystroke;
use crate::view::Keysym;
use crate::view::Modifiers;
use crate::view::View;
use crate::view::empty;
use crate::view::entry;
use meridian_text::Typesetter;
use std::time::Duration;
use std::time::Instant;

#[test]
fn a_field_focused_for_typing_types_on_after_its_text() {
    let typed = |typing: bool| {
        let field = crate::column![entry::<Told>("ab").on_input(Told::Typed).key("field")];
        let mut root = drawn(field, 200.0, 40.0);
        let mut focus = Focus::default();
        focus.keyboard(true);
        focus.mark(&mut root);
        assert!(root.ask_focus_keyed(Key::of("field"), typing));
        focus.mark(&mut root);
        let c = Keystroke {
            text: "c".to_owned(),
            ..struck(Keysym::c, true, false)
        };
        let mut told = Vec::new();
        focus.key(&mut root, &c, &mut Typesetter::default(), &mut told);
        told
    };
    assert_eq!(typed(true), [Told::Typed("abc".to_owned())]);
    // Given the focus otherwise, all its text is selected and typed over.
    assert_eq!(typed(false), [Told::Typed("c".to_owned())]);
}

#[test]
fn tab_takes_a_completion_into_its_field_and_then_moves_the_focus_on() {
    let view = |completion: &str| -> View<Told> {
        crate::column![
            entry("/ho")
                .completion(completion)
                .on_input(Told::Typed)
                .autofocus(),
            empty().min_size(10.0, 10.0).on_press(Told::Pressed(0)),
        ]
        .into()
    };
    let mut root = drawn(view(""), 100.0, 40.0);
    root.update(view("me/"), &mut Vec::new());
    let id = id_of(&root.children[0]).expect("a field");
    let shown = super::super::entry(&mut root, id)
        .expect("a field")
        .0
        .text
        .as_str()
        .to_owned();
    assert_eq!(shown, "/home/", "shown once as it comes");
    let mut focus = Focus::default();
    focus.keyboard(true);
    focus.mark(&mut root);
    let told = tap(&mut focus, &mut root, Keysym::Tab, false);
    assert_eq!(told, [Told::Typed("/home/".into())]);
    assert_eq!(focus.node, id_of(&root.children[0]), "the focus stays");
    assert_eq!(tap(&mut focus, &mut root, Keysym::Tab, false), []);
    assert_eq!(focus.node, id_of(&root.children[1]), "then moves on");
}

#[test]
fn a_field_the_focus_comes_to_but_by_a_press_has_its_text_selected() {
    let fields = || crate::column![entry::<Told>("first").autofocus(), entry("second")];
    let mut root = drawn(fields(), 100.0, 40.0);
    let mut focus = Focus::default();
    focus.keyboard(true);
    focus.mark(&mut root);
    let selected = |root: &mut Node<Told>, at: usize| {
        let id = id_of(&root.children[at]).expect("a field");
        super::super::entry(root, id)
            .expect("a field")
            .0
            .selection()
    };
    assert_eq!(selected(&mut root, 0), 0..5, "taken as it showed");
    tap(&mut focus, &mut root, Keysym::Tab, false);
    assert_eq!(selected(&mut root, 1), 0..6, "taken by Tab");
    let mut typesetter = Typesetter::default();
    focus.pressed(
        &mut root,
        (90.0, 10.0),
        true,
        false,
        Instant::now(),
        &mut typesetter,
    );
    focus.mark(&mut root);
    assert_eq!(selected(&mut root, 0), 5..5, "pressed at its end");
}

#[test]
fn a_field_given_a_part_to_select_selects_it_as_the_focus_comes() {
    let fields = || {
        crate::column![
            entry::<Told>("notes.txt").select_on_focus(0..5).autofocus(),
            entry("report.pdf").select_on_focus(0..6),
        ]
    };
    let mut root = drawn(fields(), 100.0, 40.0);
    let mut focus = Focus::default();
    focus.keyboard(true);
    focus.mark(&mut root);
    let selected = |root: &mut Node<Told>, at: usize| {
        let id = id_of(&root.children[at]).expect("a field");
        super::super::entry(root, id)
            .expect("a field")
            .0
            .selection()
    };
    assert_eq!(selected(&mut root, 0), 0..5, "taken as it showed");
    tap(&mut focus, &mut root, Keysym::Tab, false);
    assert_eq!(selected(&mut root, 1), 0..6, "taken by Tab");
}

#[test]
fn a_second_click_soon_after_the_first_selects_the_word_under_it() {
    let mut root = drawn(crate::column![entry::<Told>("hello world")], 200.0, 20.0);
    let mut focus = Focus::default();
    focus.keyboard(true);
    let mut typesetter = Typesetter::default();
    let selected = |root: &mut Node<Told>| {
        let id = id_of(&root.children[0]).expect("a field");
        super::super::entry(root, id)
            .expect("a field")
            .0
            .selection()
    };
    let first = Instant::now();
    let mut click = |root: &mut Node<Told>, at: Instant| {
        focus.pressed(root, (190.0, 10.0), true, false, at, &mut typesetter);
        focus.let_go();
    };
    click(&mut root, first);
    assert_eq!(selected(&mut root), 11..11, "one click puts the caret");
    click(&mut root, first + Duration::from_millis(200));
    assert_eq!(selected(&mut root), 6..11, "a second selects the word");
    click(&mut root, first + Duration::from_secs(1));
    click(&mut root, first + Duration::from_millis(1500));
    assert_eq!(selected(&mut root), 11..11, "one late is a click again");
}

#[test]
fn selectable_label_preserves_links_spans_ellipsize_and_copies_selection() {
    let link_range = 6..25;
    let view: View<Told> = crate::label("Visit https://example.org for bold notes")
        .links(vec![link_range.clone()], |idx| {
            Told::Pressed(u8::try_from(idx).unwrap())
        })
        .spans(vec![
            crate::TextSpan::new(30..34)
                .bold()
                .color([1.0, 0.2, 0.2, 1.0]),
        ])
        .wrap()
        .max_lines(2)
        .selectable()
        .into();
    let mut root = drawn(view, 320.0, 60.0);
    let Shown::Label(text) = &root.shown else {
        panic!("selectable label must remain Shown::Label, not Shown::Entry");
    };
    assert!(text.label.selectable);
    assert_eq!(text.label.links, vec![link_range]);
    assert_eq!(text.label.spans.len(), 1);
    assert_eq!(text.label.lines, Some(2));

    let mut focus = Focus::default();
    let mut typesetter = Typesetter::default();
    focus.keyboard(true);
    let now = Instant::now();
    assert!(focus.pressed(&mut root, (4.0, 10.0), true, false, now, &mut typesetter,));
    focus.pointed(&mut root, (40.0, 10.0), &mut typesetter);
    focus.let_go();
    focus.mark(&mut root);
    assert!(root.touched.typing);
    assert!(!root.touched.focused, "pointer click draws no focus ring");

    let mut told = Vec::new();
    let ctrl_c = Keystroke {
        keysym: Keysym::c,
        plain: Keysym::c,
        text: "c".to_owned(),
        modifiers: Modifiers {
            control: true,
            ..Modifiers::default()
        },
        pressed: true,
        repeat: false,
        keycode: 54,
        latin_keysym: Some(Keysym::c),
    };
    let clip = focus.key(&mut root, &ctrl_c, &mut typesetter, &mut told);
    match clip {
        Some(super::super::Clip::Copy(copied)) => assert_ne!(copied, ""),
        other => panic!("expected selected text copied, got {other:?}"),
    }

    // Ctrl+A selects the entire text and copies it cleanly.
    let ctrl_a = Keystroke {
        keysym: Keysym::a,
        plain: Keysym::a,
        text: "a".to_owned(),
        modifiers: Modifiers {
            control: true,
            ..Modifiers::default()
        },
        pressed: true,
        repeat: false,
        keycode: 38,
        latin_keysym: Some(Keysym::a),
    };
    focus.key(&mut root, &ctrl_a, &mut typesetter, &mut told);
    let clip = focus.key(&mut root, &ctrl_c, &mut typesetter, &mut told);
    assert_eq!(
        clip,
        Some(super::super::Clip::Copy(
            "Visit https://example.org for bold notes".to_owned()
        ))
    );
}

#[test]
fn selectable_label_skips_tab_by_default_and_supports_shift_click_word_and_vertical_selection() {
    // Tab skips selectable labels unless explicitly marked focusable(true).
    let page: View<Told> = crate::column![
        empty().min_size(20.0, 20.0).on_press(Told::Pressed(1)),
        crate::label("First line here\nSecond line here")
            .wrap()
            .selectable(),
        empty().min_size(20.0, 20.0).on_press(Told::Pressed(2)),
    ]
    .into();
    let mut root = drawn(page, 260.0, 120.0);
    let mut focus = Focus::default();
    focus.keyboard(true);
    tap(&mut focus, &mut root, Keysym::Tab, false);
    assert_eq!(focus.node, id_of(&root.children[0]));
    tap(&mut focus, &mut root, Keysym::Tab, false);
    assert_eq!(
        focus.node,
        id_of(&root.children[2]),
        "Tab skips selectable label"
    );

    // Shift+Click extends selection, Ctrl+Shift+Right selects by word,
    // Shift+Down extends to the next line, and selection_boxes merges across spaces.
    let label_view: View<Told> = crate::label("alpha beta gamma\ndelta epsilon")
        .wrap()
        .selectable()
        .align(crate::Align::Start, crate::Align::Start)
        .into();
    let mut root = drawn(label_view, 260.0, 80.0);
    let mut focus = Focus::default();
    let mut typesetter = Typesetter::default();
    focus.keyboard(true);
    let now = Instant::now();
    assert!(focus.pressed(&mut root, (0.0, 6.0), true, false, now, &mut typesetter));
    focus.let_go();
    assert!(focus.pressed(
        &mut root,
        (100.0, 6.0),
        true,
        true,
        now + Duration::from_millis(50),
        &mut typesetter,
    ));
    focus.let_go();
    let Shown::Label(text) = &root.shown else {
        panic!("expected Shown::Label");
    };
    let shifted = text.selected_text().expect("Shift+Click selection");
    assert!(shifted.starts_with("alpha "), "got {shifted:?}");
    // Single visual line selection merges across spaces into one box.
    assert_eq!(text.selection_boxes().len(), 1);

    // Reset at start and test Ctrl+Shift+Right then Shift+Down.
    let mut told = Vec::new();
    assert!(focus.pressed(
        &mut root,
        (0.0, 6.0),
        true,
        false,
        now + Duration::from_secs(1),
        &mut typesetter,
    ));
    focus.let_go();
    let ctrl_shift_right = Keystroke {
        keysym: Keysym::Right,
        plain: Keysym::Right,
        text: String::new(),
        modifiers: Modifiers {
            control: true,
            shift: true,
            ..Modifiers::default()
        },
        pressed: true,
        repeat: false,
        keycode: 0,
        latin_keysym: None,
    };
    focus.key(&mut root, &ctrl_shift_right, &mut typesetter, &mut told);
    let Shown::Label(text) = &root.shown else {
        panic!("expected Shown::Label");
    };
    assert_eq!(text.selected_text().as_deref(), Some("alpha"));

    let shift_down = struck(Keysym::Down, true, true);
    focus.key(&mut root, &shift_down, &mut typesetter, &mut told);
    let Shown::Label(text) = &root.shown else {
        panic!("expected Shown::Label");
    };
    let multiline = text.selected_text().expect("Shift+Down selection");
    assert!(
        multiline.contains('\n'),
        "expected selection across newline, got {multiline:?}"
    );
    assert_eq!(text.selection_boxes().len(), 2);
}

#[test]
fn drag_select_in_numbered_multiline_entry_subtracts_gutter_width() {
    let view: View<Told> = entry("abcdefghij\nklmnopqrst")
        .multiline()
        .line_numbers()
        .min_size(300.0, 80.0)
        .into();
    let mut root = drawn(view, 300.0, 80.0);
    let mut typesetter = Typesetter::default();
    let mut focus = Focus::default();
    focus.keyboard(true);
    let id = id_of(&root).expect("entry node");
    let (gutter, start_x, y) = {
        let (field, place) = super::super::entry(&mut root, id).expect("entry node");
        let gutter = field.gutter_width(&mut typesetter);
        assert!(gutter > 0.0, "expected nonzero line-number gutter");
        (gutter, place.frame.x + gutter + 1.0, place.frame.y + 8.0)
    };
    assert!(focus.pressed(
        &mut root,
        (start_x, y),
        true,
        false,
        Instant::now(),
        &mut typesetter,
    ));
    let (caret_x_on_press, _, _) = super::super::entry(&mut root, id)
        .expect("entry node")
        .0
        .caret(&mut typesetter);

    focus.pointed(&mut root, (start_x, y), &mut typesetter);

    let (field, _) = super::super::entry(&mut root, id).expect("entry node");
    let (caret_x_after_drag, _, _) = field.caret(&mut typesetter);
    assert!(
        field.selection().is_empty(),
        "dragging at press point (gutter={gutter}) must not shift selection: {:?}",
        field.selection()
    );
    assert!(
        (caret_x_after_drag - caret_x_on_press).abs() < 0.01,
        "caret x shifted from {caret_x_on_press} to {caret_x_after_drag}"
    );
}

#[test]
fn framed_field_does_not_move_caret_when_clicking_non_focusable_inline_button() {
    let view: View<Told> = crate::row![
        crate::entry("hello").expand_width().key("field"),
        empty()
            .min_size(24.0, 24.0)
            .on_press(Told::Pressed(1))
            .focusable(false)
            .key("clear"),
    ]
    .focus_within()
    .min_size(200.0, 36.0)
    .into();
    let mut root = drawn(view, 200.0, 36.0);
    let field_id = root.children.first().and_then(id_of).expect("entry id");
    let clear = root.children.get(1).expect("clear node");
    let clear_pt = (
        clear.place.x + clear.place.width / 2.0,
        clear.place.y + clear.place.height / 2.0,
    );

    let mut focus = Focus::default();
    let mut typesetter = Typesetter::default();
    focus.keyboard(true);
    focus.focus_on(field_id);
    let (field, _) = super::super::entry(&mut root, field_id).expect("entry");
    field.set_selection(2, 2);

    let pressed_text = focus.pressed(
        &mut root,
        clear_pt,
        true,
        false,
        Instant::now(),
        &mut typesetter,
    );
    assert!(!pressed_text);
    assert_eq!(focus.focused(), Some(field_id));
    assert!(focus.selecting.is_none());
    let (field, _) = super::super::entry(&mut root, field_id).expect("entry");
    assert_eq!(
        field.selection(),
        2..2,
        "clicking a non-focusable inline button must not move the entry caret"
    );
}
