use std::{
    cell::RefCell,
    rc::Rc,
    time::{Duration, Instant},
};

use meridian_text::Typesetter;

use super::{Clip, Focus, SelectionGranularity, TextAction};
use crate::{
    WidgetAccess, WidgetInput, WidgetLayout,
    app::Context as AppContext,
    code_editor::{CodeEditorHandle, CodePos, code_editor},
    draw::drawn,
    entry::Secret,
    input::id_of,
    menu::{MenuItem, menu},
    rich_text::{RichRun, rich_text},
    surface::{Component, Surface, WindowOptions, window},
    testing::Driver,
    text_area,
    tree::{Node, Shown},
    view::{Axis, Keystroke, Keysym, Modifiers, View, empty, entry, label, password_entry, scroll},
};

#[derive(Debug, Clone, PartialEq)]
enum Msg {
    Edited(String),
    Escaped,
    CustomMenu,
    CustomSecondary,
    CustomMiddle,
}

fn key(keysym: Keysym, modifiers: Modifiers) -> Keystroke {
    Keystroke {
        keysym,
        plain: keysym,
        text: String::new(),
        modifiers,
        pressed: true,
        repeat: false,
        keycode: 0,
        latin_keysym: None,
    }
}

fn click_seq(
    focus: &mut Focus,
    root: &mut Node<Msg>,
    at: (f32, f32),
    clicks: u8,
    now: &mut Instant,
    typesetter: &mut Typesetter,
) {
    for _ in 0..clicks {
        focus.pressed(root, at, true, false, *now, typesetter);
        *now += Duration::from_millis(40);
    }
}

fn find_first<M>(
    node: &Node<M>,
    pred: &impl Fn(&Node<M>) -> bool,
) -> Option<meridian_canvas::NodeId> {
    if pred(node) {
        return id_of(node);
    }
    node.children
        .iter()
        .find_map(|child| find_first(child, pred))
}

fn entry_selected<M>(root: &Node<M>) -> Option<String> {
    let id = find_first(root, &|n| matches!(n.shown, Shown::Entry(_)))?;
    let (node, _) = crate::input::find(root, id, crate::input::Frame::SURFACE)?;
    let Shown::Entry(field) = &node.shown else {
        return None;
    };
    field.selected_text()
}

fn label_selected<M>(root: &Node<M>) -> Option<String> {
    let id = find_first(
        root,
        &|n| matches!(&n.shown, Shown::Label(t) if t.label.selectable),
    )?;
    let (node, _) = crate::input::find(root, id, crate::input::Frame::SURFACE)?;
    let Shown::Label(text) = &node.shown else {
        return None;
    };
    text.selected_text()
}

fn rich_selected<M>(root: &Node<M>) -> Option<String> {
    let id = find_first(
        root,
        &|n| matches!(&n.shown, Shown::RichText(r) if r.spec.selectable),
    )?;
    let (node, _) = crate::input::find(root, id, crate::input::Frame::SURFACE)?;
    let Shown::RichText(rich) = &node.shown else {
        return None;
    };
    rich.selected_text()
}

#[test]
fn entry_single_line_word_drag_and_triple_click() {
    let mut root = drawn::<Msg>(entry("alpha beta gamma"), 300.0, 40.0);
    let mut focus = Focus::default();
    let mut typesetter = Typesetter::default();
    focus.keyboard(true);

    // Double-click middle word and drag forward, backward, and back over anchor.
    let mut now = Instant::now();
    let mid = (70.0, 20.0);
    click_seq(&mut focus, &mut root, mid, 2, &mut now, &mut typesetter);
    assert_eq!(entry_selected(&root).as_deref(), Some("beta"));

    focus.pointed(&mut root, (130.0, 20.0), &mut typesetter);
    assert_eq!(entry_selected(&root).as_deref(), Some("beta gamma"));

    focus.pointed(&mut root, (16.0, 20.0), &mut typesetter);
    assert_eq!(entry_selected(&root).as_deref(), Some("alpha beta"));

    focus.pointed(&mut root, mid, &mut typesetter);
    assert_eq!(entry_selected(&root).as_deref(), Some("beta"));
    focus.let_go();

    // Triple-click selects the entire single-line entry.
    now += Duration::from_secs(1);
    click_seq(&mut focus, &mut root, mid, 3, &mut now, &mut typesetter);
    assert_eq!(entry_selected(&root).as_deref(), Some("alpha beta gamma"));
}

#[test]
fn entry_multiline_word_and_line_drag_selection() {
    let text = "one two\nthree four\nfive six";
    let mut root = drawn::<Msg>(text_area(text).min_size(260.0, 140.0), 260.0, 140.0);
    let mut focus = Focus::default();
    let mut typesetter = Typesetter::default();
    focus.keyboard(true);
    let mut now = Instant::now();

    // Triple-click line 2, drag down to line 3, then drag up across anchor to line 1.
    let line2 = (40.0, 36.0);
    click_seq(&mut focus, &mut root, line2, 3, &mut now, &mut typesetter);
    assert_eq!(entry_selected(&root).as_deref(), Some("three four\n"));

    focus.pointed(&mut root, (40.0, 62.0), &mut typesetter);
    assert_eq!(
        entry_selected(&root).as_deref(),
        Some("three four\nfive six")
    );

    focus.pointed(&mut root, (40.0, 14.0), &mut typesetter);
    assert_eq!(
        entry_selected(&root).as_deref(),
        Some("one two\nthree four\n")
    );
    focus.let_go();

    // Double-click word on line 2 and drag to word on line 3.
    now += Duration::from_secs(1);
    click_seq(
        &mut focus,
        &mut root,
        (30.0, 36.0),
        2,
        &mut now,
        &mut typesetter,
    );
    assert_eq!(entry_selected(&root).as_deref(), Some("three"));
    focus.pointed(&mut root, (24.0, 62.0), &mut typesetter);
    assert_eq!(entry_selected(&root).as_deref(), Some("three four\nfive"));
}

#[test]
fn code_editor_word_and_line_drag_selection() {
    let handle = CodeEditorHandle::from_str("alpha beta\ngamma delta\nepsilon zeta");
    let view: View<Msg> = code_editor(&handle)
        .show_line_numbers(false)
        .min_size(300.0, 140.0)
        .into();
    let mut root = drawn(view, 300.0, 140.0);
    let mut focus = Focus::default();
    let mut typesetter = Typesetter::default();
    focus.keyboard(true);
    let mut now = Instant::now();

    // Double-click "gamma" on line 1, drag forward to "delta", then back to "beta".
    let line1_start = (20.0, 30.0);
    click_seq(
        &mut focus,
        &mut root,
        line1_start,
        2,
        &mut now,
        &mut typesetter,
    );
    assert_eq!(handle.selected_text().as_deref(), Some("gamma"));

    focus.pointed(&mut root, (80.0, 30.0), &mut typesetter);
    assert_eq!(handle.selected_text().as_deref(), Some("gamma delta"));

    focus.pointed(&mut root, (72.0, 10.0), &mut typesetter);
    assert_eq!(handle.selected_text().as_deref(), Some("beta\ngamma"));
    focus.let_go();

    // Triple-click line 1, drag down to line 2, then up to line 0.
    now += Duration::from_secs(1);
    click_seq(
        &mut focus,
        &mut root,
        line1_start,
        3,
        &mut now,
        &mut typesetter,
    );
    assert_eq!(handle.selected_text().as_deref(), Some("gamma delta\n"));

    focus.pointed(&mut root, (20.0, 52.0), &mut typesetter);
    assert_eq!(
        handle.selected_text().as_deref(),
        Some("gamma delta\nepsilon zeta")
    );

    focus.pointed(&mut root, (20.0, 10.0), &mut typesetter);
    assert_eq!(
        handle.selected_text().as_deref(),
        Some("alpha beta\ngamma delta\n")
    );
}

#[test]
fn selectable_label_and_rich_text_word_and_line_drag_selection() {
    let mut typesetter = Typesetter::default();
    let mut now = Instant::now();

    // Selectable label: double-click word drag + triple-click line drag.
    let mut lroot = drawn::<Msg>(
        label("alpha beta\ngamma delta\nepsilon zeta")
            .selectable()
            .align(crate::Align::Start, crate::Align::Start),
        300.0,
        120.0,
    );
    let mut lfocus = Focus::default();
    lfocus.keyboard(true);
    let mid = (20.0, 26.0);
    click_seq(&mut lfocus, &mut lroot, mid, 2, &mut now, &mut typesetter);
    assert_eq!(label_selected(&lroot).as_deref(), Some("gamma"));
    lfocus.pointed(&mut lroot, (80.0, 26.0), &mut typesetter);
    assert_eq!(label_selected(&lroot).as_deref(), Some("gamma delta"));
    lfocus.let_go();

    now += Duration::from_secs(1);
    click_seq(&mut lfocus, &mut lroot, mid, 3, &mut now, &mut typesetter);
    assert_eq!(label_selected(&lroot).as_deref(), Some("gamma delta\n"));
    lfocus.pointed(&mut lroot, (20.0, 48.0), &mut typesetter);
    assert_eq!(
        label_selected(&lroot).as_deref(),
        Some("gamma delta\nepsilon zeta")
    );
    lfocus.pointed(&mut lroot, (20.0, 6.0), &mut typesetter);
    assert_eq!(
        label_selected(&lroot).as_deref(),
        Some("alpha beta\ngamma delta\n")
    );

    // Rich text: double-click word drag + triple-click line drag.
    let mut rroot = drawn::<Msg>(
        rich_text([RichRun::text("alpha beta\ngamma delta\nepsilon zeta")])
            .selectable(true)
            .align(crate::Align::Start, crate::Align::Start),
        300.0,
        120.0,
    );
    let mut rfocus = Focus::default();
    rfocus.keyboard(true);
    now += Duration::from_secs(1);
    click_seq(&mut rfocus, &mut rroot, mid, 2, &mut now, &mut typesetter);
    assert_eq!(rich_selected(&rroot).as_deref(), Some("gamma"));
    rfocus.pointed(&mut rroot, (80.0, 26.0), &mut typesetter);
    assert_eq!(rich_selected(&rroot).as_deref(), Some("gamma delta"));
    rfocus.let_go();

    now += Duration::from_secs(1);
    click_seq(&mut rfocus, &mut rroot, mid, 3, &mut now, &mut typesetter);
    assert_eq!(rich_selected(&rroot).as_deref(), Some("gamma delta\n"));
    rfocus.pointed(&mut rroot, (20.0, 48.0), &mut typesetter);
    assert_eq!(
        rich_selected(&rroot).as_deref(),
        Some("gamma delta\nepsilon zeta")
    );
    rfocus.pointed(&mut rroot, (20.0, 6.0), &mut typesetter);
    assert_eq!(
        rich_selected(&rroot).as_deref(),
        Some("alpha beta\ngamma delta\n")
    );
}

#[test]
fn select_at_hook_drives_granular_drag_and_primary_selection() {
    let mut root = drawn::<Msg>(entry("one two three"), 240.0, 40.0);
    let id = find_first(&root, &|n| matches!(n.shown, Shown::Entry(_))).expect("entry id");
    let mut focus = Focus::default();
    let mut typesetter = Typesetter::default();
    focus.keyboard(true);

    assert!(focus.select_at(
        &mut root,
        id,
        (52.0, 20.0),
        SelectionGranularity::Word,
        (false, true),
        &mut typesetter,
    ));
    assert_eq!(focus.take_primary().as_deref(), Some("two"));

    focus.pointed(&mut root, (100.0, 20.0), &mut typesetter);
    assert_eq!(focus.take_primary().as_deref(), Some("two three"));
}

#[test]
fn escape_and_outside_click_clear_read_only_selections() {
    let mut typesetter = Typesetter::default();
    let view: View<Msg> = crate::column![
        label("plain words").selectable().min_size(200.0, 30.0),
        rich_text([RichRun::text("rich words")])
            .selectable(true)
            .min_size(200.0, 30.0),
        empty().min_size(200.0, 40.0),
    ]
    .shortcut("Escape", Msg::Escaped)
    .into();
    let mut root = drawn(view, 240.0, 120.0);
    let mut focus = Focus::default();
    focus.keyboard(true);

    // Select in label -> first Escape clears selection without firing shortcut; second fires.
    let mut now = Instant::now();
    click_seq(
        &mut focus,
        &mut root,
        (20.0, 12.0),
        2,
        &mut now,
        &mut typesetter,
    );
    assert_eq!(label_selected(&root).as_deref(), Some("plain"));
    let mut told = Vec::new();
    focus.key(
        &mut root,
        &key(Keysym::Escape, Modifiers::default()),
        &mut typesetter,
        &mut told,
    );
    assert_eq!(label_selected(&root), None);
    assert_eq!(told, Vec::new());

    focus.key(
        &mut root,
        &key(Keysym::Escape, Modifiers::default()),
        &mut typesetter,
        &mut told,
    );
    assert_eq!(told, vec![Msg::Escaped]);

    // Select in rich_text -> clicking empty background clears selection.
    now += Duration::from_secs(1);
    click_seq(
        &mut focus,
        &mut root,
        (20.0, 42.0),
        2,
        &mut now,
        &mut typesetter,
    );
    assert_eq!(rich_selected(&root).as_deref(), Some("rich"));
    focus.pressed(
        &mut root,
        (20.0, 90.0),
        true,
        false,
        now + Duration::from_secs(1),
        &mut typesetter,
    );
    assert_eq!(rich_selected(&root), None);
}

#[test]
fn edge_auto_scroll_advances_single_and_multiline_entry() {
    let mut typesetter = Typesetter::default();
    let mut told = Vec::<Msg>::new();
    let t0 = Instant::now();

    // Single-line entry horizontal edge auto-scroll.
    let long_line = "word ".repeat(30);
    let mut sroot = drawn::<Msg>(entry(&long_line).min_size(120.0, 36.0), 120.0, 36.0);
    let mut sfocus = Focus::default();
    sfocus.keyboard(true);
    sfocus.pressed(&mut sroot, (10.0, 18.0), true, false, t0, &mut typesetter);
    sfocus.pointed(&mut sroot, (160.0, 18.0), &mut typesetter);
    assert!(
        sfocus
            .tick(&mut sroot, t0, &mut typesetter, &mut told)
            .is_some()
    );
    assert!(
        sfocus
            .tick(
                &mut sroot,
                t0 + Duration::from_millis(80),
                &mut typesetter,
                &mut told,
            )
            .is_some()
    );
    let entry_id = find_first(&sroot, &|n| matches!(n.shown, Shown::Entry(_))).expect("entry");
    let (scroll_x, sel_len) = {
        let (field, _) = super::entry(&mut sroot, entry_id).expect("field");
        (field.scroll, field.selected_text().map_or(0, |s| s.len()))
    };
    assert!(
        scroll_x > 0.0,
        "expected horizontal auto-scroll, got {scroll_x}"
    );
    assert!(
        sel_len > 0,
        "expected selection to grow while auto-scrolling"
    );

    // Multiline entry vertical edge auto-scroll.
    let many_lines = (1..=25)
        .map(|i| format!("line {i}"))
        .collect::<Vec<_>>()
        .join("\n");
    let mut mroot = drawn::<Msg>(text_area(&many_lines).min_size(200.0, 80.0), 200.0, 80.0);
    let mut mfocus = Focus::default();
    mfocus.keyboard(true);
    mfocus.pressed(&mut mroot, (20.0, 14.0), true, false, t0, &mut typesetter);
    mfocus.pointed(&mut mroot, (20.0, 130.0), &mut typesetter);
    let _ = mfocus.tick(&mut mroot, t0, &mut typesetter, &mut told);
    let _ = mfocus.tick(
        &mut mroot,
        t0 + Duration::from_millis(80),
        &mut typesetter,
        &mut told,
    );
    let multi_id = find_first(&mroot, &|n| matches!(n.shown, Shown::Entry(_))).expect("multiline");
    let (field, _) = super::entry(&mut mroot, multi_id).expect("field");
    assert!(field.scroll_down > 0.0, "expected vertical auto-scroll");
}

#[test]
fn edge_auto_scroll_advances_code_editor_and_scrolled_rich_text() {
    let mut typesetter = Typesetter::default();
    let mut told = Vec::<Msg>::new();
    let t0 = Instant::now();
    let many_lines = (1..=25)
        .map(|i| format!("line {i}"))
        .collect::<Vec<_>>()
        .join("\n");

    // CodeEditor vertical edge auto-scroll.
    let handle = CodeEditorHandle::from_str(&many_lines);
    let mut croot = drawn::<Msg>(
        code_editor(&handle)
            .show_line_numbers(false)
            .min_size(200.0, 80.0),
        200.0,
        80.0,
    );
    let mut cfocus = Focus::default();
    cfocus.keyboard(true);
    cfocus.pressed(&mut croot, (20.0, 12.0), true, false, t0, &mut typesetter);
    cfocus.pointed(&mut croot, (20.0, 130.0), &mut typesetter);
    let _ = cfocus.tick(&mut croot, t0, &mut typesetter, &mut told);
    let _ = cfocus.tick(
        &mut croot,
        t0 + Duration::from_millis(80),
        &mut typesetter,
        &mut told,
    );
    assert!(
        handle.borrow().scroll_y > 0.0,
        "expected code editor vertical auto-scroll"
    );

    // Scrolled rich_text ancestor auto-scroll.
    let mut rroot = drawn::<Msg>(
        scroll(
            Axis::Down,
            rich_text([RichRun::text(many_lines)]).selectable(true),
        )
        .min_size(200.0, 80.0),
        200.0,
        80.0,
    );
    let mut rfocus = Focus::default();
    rfocus.keyboard(true);
    rfocus.pressed(&mut rroot, (20.0, 12.0), true, false, t0, &mut typesetter);
    rfocus.pointed(&mut rroot, (20.0, 130.0), &mut typesetter);
    let _ = rfocus.tick(&mut rroot, t0, &mut typesetter, &mut told);
    let _ = rfocus.tick(
        &mut rroot,
        t0 + Duration::from_millis(80),
        &mut typesetter,
        &mut told,
    );
    let scroll_id = find_first(&rroot, &|n| matches!(n.shown, Shown::Scroll(_))).expect("scroll");
    let (scroll_node, _) =
        crate::input::find(&rroot, scroll_id, crate::input::Frame::SURFACE).expect("scroll node");
    let Shown::Scroll(scrolled) = &scroll_node.shown else {
        panic!("expected scroll");
    };
    assert!(
        scrolled.offset > 0.0,
        "expected ancestor scroll offset to advance"
    );
}

struct TextMenuApp {
    editable: String,
    secret: Secret,
    read_only: String,
    empty_text: String,
    editor: CodeEditorHandle,
    events: Vec<Msg>,
    rects: Rc<RefCell<std::collections::HashMap<&'static str, crate::view::Placed>>>,
}

impl Default for TextMenuApp {
    fn default() -> Self {
        Self {
            editable: String::from("hello world"),
            secret: Secret::from("s3cr3t"),
            read_only: String::from("readonly text"),
            empty_text: String::new(),
            editor: CodeEditorHandle::from_str("code line"),
            events: Vec::new(),
            rects: Rc::default(),
        }
    }
}

impl TextMenuApp {
    fn rect(&self, key: &'static str) -> crate::view::Placed {
        *self
            .rects
            .borrow()
            .get(key)
            .unwrap_or_else(|| panic!("missing placed rect for {key}"))
    }

    fn center(&self, key: &'static str) -> (f32, f32) {
        let r = self.rect(key);
        (r.x + r.width / 2.0, r.y + r.height / 2.0)
    }

    fn track(&self, key: &'static str, view: View<Msg>) -> View<Msg> {
        let rects = Rc::clone(&self.rects);
        let mut view = view;
        view.run_mut().placed = Some(Rc::new(move |placed| {
            rects.borrow_mut().insert(key, placed);
        }));
        view
    }
}

impl Component for TextMenuApp {
    type Message = Msg;

    fn update(&mut self, message: Msg) {
        match &message {
            Msg::Edited(text) => self.editable = text.clone(),
            _ => self.events.push(message),
        }
    }

    fn view(&self, _cx: &AppContext) -> Vec<Surface<Msg>> {
        let body: View<Msg> = crate::column![
            self.track(
                "editable",
                entry(&self.editable)
                    .accessible_name("Editable")
                    .on_input(Msg::Edited)
                    .min_size(240.0, 36.0)
                    .into(),
            ),
            password_entry(&self.secret)
                .accessible_name("Password")
                .min_size(240.0, 36.0),
            self.track(
                "readonly",
                entry(&self.read_only)
                    .accessible_name("ReadOnly")
                    .read_only()
                    .min_size(240.0, 36.0)
                    .into(),
            ),
            entry(&self.empty_text)
                .accessible_name("EmptyField")
                .min_size(240.0, 36.0),
            self.track(
                "label",
                label("selectable copyable")
                    .selectable()
                    .min_size(240.0, 28.0)
                    .into(),
            ),
            self.track(
                "rich",
                rich_text([RichRun::text("rich copyable")])
                    .selectable(true)
                    .min_size(240.0, 28.0)
                    .into(),
            ),
            self.track(
                "code",
                code_editor(&self.editor)
                    .show_line_numbers(false)
                    .accessible_name("CodeField")
                    .min_size(240.0, 48.0)
                    .into(),
            ),
            entry("app menu")
                .accessible_name("CustomMenuField")
                .context_menu(|| menu([vec![MenuItem::new("Custom Item", Msg::CustomMenu)]]))
                .min_size(240.0, 36.0),
            self.track(
                "custom_secondary",
                entry("app secondary")
                    .accessible_name("CustomSecondaryField")
                    .on_secondary_press(|_, _| Msg::CustomSecondary)
                    .on_middle_press(Msg::CustomMiddle)
                    .min_size(240.0, 36.0)
                    .into(),
            ),
        ]
        .into();
        vec![window("main", WindowOptions::default(), body)]
    }
}

#[test]
fn builtin_context_menu_filtering_actions_and_app_precedence() {
    let mut driver = Driver::with_size(400.0, 500.0, |_| TextMenuApp::default());

    // Editable entry with no selection: Paste and Select All, no Cut/Copy.
    driver.open_context_menu("Editable");
    assert!(!driver.shows("Cut"));
    assert!(!driver.shows("Copy"));
    assert!(driver.shows("Paste"));
    assert!(driver.shows("Select All"));

    // Select All updates primary selection and selects all text.
    driver.press("Select All");
    assert_eq!(driver.primary_selection_text(), Some("hello world"));

    // Now editable entry has selection: Cut, Copy, Paste, Select All all appear.
    driver.open_context_menu("Editable");
    assert!(driver.shows("Cut"));
    assert!(driver.shows("Copy"));
    assert!(driver.shows("Paste"));
    driver.press("Copy");
    assert_eq!(driver.clipboard_text(), Some("hello world"));

    // Cut removes text and updates clipboard.
    driver.open_context_menu("Editable");
    driver.press("Cut");
    assert_eq!(driver.with(|a| a.editable.clone()), "");
    assert_eq!(driver.clipboard_text(), Some("hello world"));

    // Paste restores text from clipboard.
    driver.open_context_menu("Editable");
    driver.press("Paste");
    assert_eq!(driver.with(|a| a.editable.clone()), "hello world");

    // Password entry never exposes Cut/Copy and never overwrites primary selection.
    driver.focus("Password");
    driver.shortcut("<Control>a");
    assert_eq!(driver.primary_selection_text(), Some("hello world"));
    driver.open_context_menu("Password");
    assert!(!driver.shows("Cut"));
    assert!(!driver.shows("Copy"));
    assert!(driver.shows("Paste"));
    assert!(driver.shows("Select All"));
    driver.shortcut("Escape");

    // Read-only entry omits Cut and Paste even with a selection.
    driver.focus("ReadOnly");
    driver.shortcut("<Control>a");
    assert_eq!(driver.primary_selection_text(), Some("readonly text"));
    driver.open_context_menu("ReadOnly");
    assert!(!driver.shows("Cut"));
    assert!(!driver.shows("Paste"));
    assert!(driver.shows("Copy"));
    assert!(driver.shows("Select All"));
    driver.shortcut("Escape");

    // Selectable label omits Cut/Paste and copies selected text.
    let label_pt = driver.with(|a| a.center("label"));
    driver.secondary_click_at(label_pt.0, label_pt.1);
    assert!(!driver.shows("Cut"));
    assert!(!driver.shows("Paste"));
    assert!(driver.shows("Select All"));
    driver.press("Select All");
    assert_eq!(driver.primary_selection_text(), Some("selectable copyable"));
    driver.secondary_click_at(label_pt.0, label_pt.1);
    assert!(driver.shows("Copy"));
    driver.press("Copy");
    assert_eq!(driver.clipboard_text(), Some("selectable copyable"));

    // Rich text omits Cut/Paste and copies selected text.
    let rich_pt = driver.with(|a| a.center("rich"));
    driver.secondary_click_at(rich_pt.0, rich_pt.1);
    assert!(!driver.shows("Cut"));
    assert!(!driver.shows("Paste"));
    driver.press("Select All");
    assert_eq!(driver.primary_selection_text(), Some("rich copyable"));
    driver.secondary_click_at(rich_pt.0, rich_pt.1);
    assert!(driver.shows("Copy"));
    driver.press("Copy");
    assert_eq!(driver.clipboard_text(), Some("rich copyable"));

    // CodeEditor built-in context menu Select All + Copy + Paste.
    driver.open_context_menu("CodeField");
    driver.press("Select All");
    assert_eq!(driver.primary_selection_text(), Some("code line"));
    driver.open_context_menu("CodeField");
    assert!(driver.shows("Cut"));
    assert!(driver.shows("Copy"));
    assert!(driver.shows("Paste"));
    driver.press("Copy");
    assert_eq!(driver.clipboard_text(), Some("code line"));

    // App-supplied .context_menu takes precedence without built-in items.
    driver.open_context_menu("CustomMenuField");
    assert!(driver.shows("Custom Item"));
    assert!(!driver.shows("Select All"));
    driver.press("Custom Item");
    assert_eq!(driver.with(|a| a.events.clone()), vec![Msg::CustomMenu]);

    // App-supplied .on_secondary_press takes precedence over built-in menu.
    let custom_pt = driver.with(|a| a.center("custom_secondary"));
    driver.secondary_click_at(custom_pt.0, custom_pt.1);
    assert!(!driver.shows("Select All"));
    assert_eq!(
        driver.with(|a| a.events.clone()),
        vec![Msg::CustomMenu, Msg::CustomSecondary]
    );
}

#[test]
fn middle_click_pastes_primary_selection_and_respects_custom_handler() {
    let mut driver = Driver::with_size(400.0, 500.0, |_| TextMenuApp::default());
    driver.set_primary_selection_text(Some("CLIP"));

    // Middle-click near the end of editable entry pastes primary at the clicked position.
    let editable_rect = driver.with(|a| a.rect("editable"));
    driver.middle_click_at(
        editable_rect.x + editable_rect.width - 12.0,
        editable_rect.y + editable_rect.height / 2.0,
    );
    assert_eq!(driver.with(|a| a.editable.clone()), "hello worldCLIP");

    // Middle-click on CodeEditor pastes primary at clicked point.
    let code_pt = driver.with(|a| a.center("code"));
    driver.middle_click_at(code_pt.0, code_pt.1);
    assert!(
        driver.with(|a| a.editor.text()).contains("CLIP"),
        "expected middle-click to paste primary into CodeEditor"
    );

    // Middle-click on read-only entry does not mutate text.
    let ro_pt = driver.with(|a| a.center("readonly"));
    driver.middle_click_at(ro_pt.0, ro_pt.1);
    assert_eq!(driver.with(|a| a.read_only.clone()), "readonly text");

    // Middle-click on field with custom .on_middle_press runs custom handler.
    let custom_pt = driver.with(|a| a.center("custom_secondary"));
    driver.middle_click_at(custom_pt.0, custom_pt.1);
    assert_eq!(driver.with(|a| a.events.clone()), vec![Msg::CustomMiddle]);
}

#[test]
fn builtin_text_menu_empty_field_disables_select_all_and_action_executes() {
    let mut root = drawn::<Msg>(entry("").min_size(200.0, 36.0), 200.0, 36.0);
    let id = find_first(&root, &|n| matches!(n.shown, Shown::Entry(_))).expect("entry id");
    let caps = super::text_capabilities(&root, id).expect("caps");
    assert!(caps.editable && !caps.secret && !caps.has_selection && caps.is_empty);

    let queue = Rc::new(RefCell::new(
        Vec::<(meridian_canvas::NodeId, TextAction)>::new(),
    ));
    assert!(root.open_text_context_menu(
        crate::input::ContextMenuOpen {
            id,
            local: (10.0, 10.0),
            keyed: false,
            touch: None,
            builtin_text: true,
        },
        &queue,
        Some(&meridian_style::Style::new(
            meridian_style::Choices::default(),
        )),
    ));
    let mut typesetter = Typesetter::default();
    let mut ids = crate::draw::Ids::default();
    let popover = root.popover.as_mut().expect("builtin menu popover");
    popover.root.allocate_root(
        crate::tree::Place {
            x: 0.0,
            y: 0.0,
            width: 200.0,
            height: 200.0,
        },
        &mut typesetter,
    );
    crate::draw::unseen(&mut popover.root, &mut typesetter, &mut ids);
    let update = crate::access::tree(&popover.root, (crate::access::Role::Menu, ""), None, &[]);
    let select_all = update
        .nodes
        .iter()
        .find(|(_, n)| n.label() == Some("Select All"))
        .expect("Select All item");
    assert!(
        select_all.1.is_disabled(),
        "Select All must be disabled when empty"
    );

    // Verify perform_text_action Paste returns Clip::Paste(id).
    let mut focus = Focus::default();
    let mut told = Vec::new();
    let clip = focus.perform_text_action(&mut root, id, TextAction::Paste, &mut told);
    assert_eq!(clip, Some(Clip::Paste(id)));
    let _ = CodePos::default();
}

#[test]
fn builtin_text_context_menu_receives_card_glass_and_solid_styling() {
    use meridian_style::{Choices, Scheme, Style, Tier};

    fn find_popover<M>(node: &Node<M>) -> Option<&Node<M>> {
        if let Some(popover) = &node.popover {
            return Some(&popover.root);
        }
        node.children.iter().find_map(find_popover)
    }

    struct StyledTextApp {
        inner: TextMenuApp,
        choices: Choices,
    }
    impl Component for StyledTextApp {
        type Message = Msg;
        fn choices(&self, _: Choices) -> Choices {
            self.choices
        }
        fn update(&mut self, msg: Msg) {
            self.inner.update(msg);
        }
        fn view(&self, context: &AppContext) -> Vec<Surface<Msg>> {
            self.inner.view(context)
        }
    }

    for scheme in [Scheme::Light, Scheme::Dark] {
        for glass_apps in [false, true] {
            let choices = Choices {
                scheme,
                app: true,
                glass: true,
                glass_apps,
                shadows: true,
                ..Choices::default()
            };
            let style = Style::new(choices);
            let mut driver = Driver::with_size(400.0, 500.0, |_| StyledTextApp {
                inner: TextMenuApp::default(),
                choices,
            });
            driver.open_context_menu("Editable");
            assert!(driver.shows("Select All"));

            let pop = find_popover(driver.primary_root())
                .expect("open builtin text context menu popover");
            if glass_apps {
                assert!(
                    pop.look.glass.is_some(),
                    "{scheme:?} app_glass=true builtin text menu must render glass"
                );
                assert_eq!(
                    pop.look.fill,
                    Some(style.app_glass_surface(Tier::Menu).fill.into()),
                    "{scheme:?} app_glass=true builtin text menu must have Menu app glass fill"
                );
            } else {
                assert!(
                    pop.look.glass.is_none(),
                    "{scheme:?} app_glass=false builtin text menu must stay solid"
                );
                assert_eq!(
                    pop.look.fill,
                    Some(style.floating.background.into()),
                    "{scheme:?} app_glass=false builtin text menu must have floating card fill"
                );
            }
            assert!(
                pop.look.border.is_none(),
                "{scheme:?} glass_apps={glass_apps} builtin text menu must not duplicate rectangle border"
            );
            assert_eq!(
                pop.look.surface_rim,
                Some(style.floating_rim()),
                "{scheme:?} glass_apps={glass_apps} builtin text menu must use floating double-hairline rim"
            );
            assert!(
                pop.look.box_shadow.is_some(),
                "{scheme:?} glass_apps={glass_apps} builtin text menu must cast shadow"
            );
        }
    }
}

#[test]
fn floating_osk_occlusion_scrolls_scrollable_entry_clear_and_reports_unhandled_for_fixed_layout() {
    let occluded = meridian_canvas::Rect {
        x: 0.0,
        y: 260.0,
        width: 400.0,
        height: 240.0,
    };
    let mut typesetter = Typesetter::default();

    // Scrollable form: entry starts at y = 320 (covered by occluded rect) and has
    // enough room below to scroll clear above y = 260 - 16 = 244.
    let scrollable_view: View<Msg> = scroll(
        Axis::Down,
        crate::column![
            empty().min_size(10.0, 320.0),
            entry("hello").min_size(200.0, 36.0),
            empty().min_size(10.0, 400.0),
        ],
    )
    .into();
    let mut scroll_root = drawn(scrollable_view, 400.0, 500.0);
    let field_id = find_first(&scroll_root, &|n| matches!(n.shown, Shown::Entry(_)))
        .expect("scrollable entry");
    let (handled, scrolled) = super::scroll_focused_clear_of_occlusion(
        &mut scroll_root,
        field_id,
        occluded,
        &mut typesetter,
    );
    assert!(
        handled && scrolled,
        "scrollable form must scroll focused field clear of floating OSK occlusion"
    );
    let (node, frame) =
        crate::input::find(&scroll_root, field_id, crate::input::Frame::SURFACE).expect("field");
    assert!(
        frame.y + node.place.height + 16.0 <= occluded.y + 0.5,
        "scrolled field bottom ({}) must clear occluded top ({}) by 16 px",
        frame.y + node.place.height,
        occluded.y
    );

    // Fixed non-scrolling dialog: entry at y = 320 cannot scroll clear, so
    // scroll_focused_clear_of_occlusion reports handled=false for compositor nudge.
    let fixed_view: View<Msg> = crate::column![
        empty().min_size(10.0, 320.0),
        entry("fixed").min_size(200.0, 36.0),
    ]
    .into();
    let mut fixed_root = drawn(fixed_view, 400.0, 500.0);
    let fixed_id =
        find_first(&fixed_root, &|n| matches!(n.shown, Shown::Entry(_))).expect("fixed entry");
    let (fixed_handled, fixed_scrolled) = super::scroll_focused_clear_of_occlusion(
        &mut fixed_root,
        fixed_id,
        occluded,
        &mut typesetter,
    );
    assert!(
        !fixed_handled && !fixed_scrolled,
        "non-scrolling layout must report unhandled so compositor nudges floating OSK"
    );
}

#[test]
fn entry_on_paste_intercepts_when_returning_some_and_falls_back_to_native_paste() {
    use crate::{
        App, Body, Context, Page, Sender,
        clipboard::ClipboardImage,
        testing::AppDriver,
        view::{View, Widget, WidgetAccess, WidgetLayout},
    };

    #[derive(Clone, Debug, PartialEq, Eq)]
    enum Msg {
        Edited(String),
        StageAttachment,
    }

    struct Composer {
        sender: Sender<Msg>,
        text: String,
        staged: usize,
    }

    impl App for Composer {
        type Message = Msg;

        fn update(&mut self, message: Msg) {
            match message {
                Msg::Edited(text) => self.text = text,
                Msg::StageAttachment => self.staged += 1,
            }
        }

        fn body(&self, _: &Context) -> Body<Msg> {
            let sender = self.sender.clone();
            let composer: View<Msg> = View::from(
                entry(&self.text)
                    .accessible_name("Composer")
                    .on_input(Msg::Edited)
                    .on_paste(move || {
                        (sender.has_clipboard_files() || sender.has_clipboard_image())
                            .then_some(Msg::StageAttachment)
                    })
                    .min_size(240.0, 36.0),
            )
            .map(std::convert::identity);
            let sender_ro = self.sender.clone();
            let read_only = entry("locked")
                .accessible_name("Locked")
                .read_only()
                .on_paste(move || {
                    sender_ro
                        .has_clipboard_image()
                        .then_some(Msg::StageAttachment)
                })
                .min_size(240.0, 36.0);
            Body::page(Page::new(crate::col![composer, read_only]))
        }
    }

    let mut driver = AppDriver::new(|sender| Composer {
        sender,
        text: "hello ".to_owned(),
        staged: 0,
    });
    driver.set_clipboard_text(Some("world"));
    driver.focus("Composer");
    driver.shortcut("Right");

    // No files or image on clipboard: on_paste returns None and native text paste runs.
    driver.shortcut("<Control>v");
    assert_eq!(driver.with(|app| app.text.clone()), "hello world");
    assert_eq!(driver.with(|app| app.staged), 0);

    // Undo after native text paste confirms native undo history is preserved.
    driver.shortcut("<Control>z");
    assert_eq!(driver.with(|app| app.text.clone()), "hello ");

    // Image on clipboard: Ctrl+V intercepts via on_paste without inserting text.
    driver.set_clipboard_image(Some(ClipboardImage {
        mime: "image/png".to_owned(),
        bytes: vec![0x89, 0x50],
    }));
    driver.shortcut("<Control>v");
    assert_eq!(driver.with(|app| app.staged), 1);
    assert_eq!(driver.with(|app| app.text.clone()), "hello ");

    // Built-in text context menu Paste also runs on_paste and intercepts.
    driver.open_context_menu("Composer");
    driver.press("Paste");
    assert_eq!(driver.with(|app| app.staged), 2);
    assert_eq!(driver.with(|app| app.text.clone()), "hello ");

    // Clearing the image restores native text paste through the context menu too.
    driver.set_clipboard_image(None);
    driver.open_context_menu("Composer");
    driver.press("Paste");
    assert_eq!(driver.with(|app| app.staged), 2);
    assert_eq!(driver.with(|app| app.text.clone()), "hello world");

    // Read-only entry never fires on_paste on Ctrl+V.
    driver.set_clipboard_image(Some(ClipboardImage {
        mime: "image/png".to_owned(),
        bytes: vec![0x89, 0x50],
    }));
    driver.focus("Locked");
    driver.shortcut("<Control>v");
    assert_eq!(driver.with(|app| app.staged), 2);
}
