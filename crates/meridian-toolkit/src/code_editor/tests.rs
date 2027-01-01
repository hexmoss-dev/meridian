use std::{
    cell::Cell,
    fmt::Write as _,
    rc::Rc,
    time::{Duration, Instant},
};

use meridian_canvas::{Color, NodeData, Rectangle};
use meridian_style::{Choices, Scheme, Style};
use meridian_text::Typesetter;

use super::*;
use crate::{
    WidgetLayout,
    draw::{Drawing, Ids, Leaving, drawn_in_style, redraw_in_style},
    entry::{Composed, Preedit, Secret},
    focus::{Clip, Focus},
    input::Fingers,
    seat::Input,
    text_input::TextInput,
    tree::{Node, Place},
    view::{Modifiers, ScrollSource, View},
};

#[derive(Default)]
struct CountingHighlighter {
    calls: Rc<Cell<usize>>,
    seen_dark: Rc<Cell<Option<bool>>>,
    generation: Rc<Cell<u64>>,
    keyword_color: Color,
}

impl SyntaxHighlighter for CountingHighlighter {
    fn highlight_line(&self, _line_idx: usize, line_text: &str, dark_mode: bool) -> Vec<CodeSpan> {
        self.calls.set(self.calls.get() + 1);
        self.seen_dark.set(Some(dark_mode));
        let mut spans = Vec::new();
        if let Some(at) = line_text.find("fn") {
            spans.push(
                CodeSpan::new(at..(at + 2))
                    .color(self.keyword_color)
                    .bold()
                    .underline(),
            );
        }
        if let Some(at) = line_text.find("//") {
            spans.push(
                CodeSpan::new(at..line_text.len())
                    .color([0.4, 0.7, 0.4, 1.0])
                    .italic(),
            );
        }
        spans
    }

    fn generation(&self) -> u64 {
        self.generation.get()
    }
}

struct StubFonts;
impl crate::draw::Fonts for StubFonts {
    fn font(
        &mut self,
        _: &mut Typesetter,
        _: &meridian_text::FontData,
        _: &[i16],
    ) -> Option<meridian_canvas::FontId> {
        Some(meridian_canvas::FontId(1))
    }
}

struct StubPictures;
impl crate::draw::Pictures for StubPictures {
    fn picture(
        &mut self,
        _: &std::path::Path,
        _: (f32, f32),
        _: bool,
    ) -> Option<(meridian_canvas::ImageId, (u32, u32))> {
        None
    }
}

fn render_editor_nodes<M>(
    root: &mut Node<M>,
    style: &Style,
    width: f32,
    height: f32,
    typesetter: &mut Typesetter,
    typing: bool,
) -> Vec<NodeData> {
    root.touched.typing = typing;
    root.allocate(
        Place {
            x: 0.0,
            y: 0.0,
            width,
            height,
        },
        typesetter,
    );
    let mut ids = Ids::default();
    let mut edits = Vec::new();
    let mut fonts = StubFonts;
    let mut pictures = StubPictures;
    let mut drawing = Drawing {
        typesetter,
        fonts: &mut fonts,
        pictures: &mut pictures,
        ids: &mut ids,
        edits: &mut edits,
        signals: [style.success.color, style.warning.color, style.error.color],
        foreground: style.dialog.foreground,
        ground: style.dialog.background,
        focus_ring: style.focus_ring(),
        selection: style.selection(),
        link: style.accent.color,
        default_link: style.accent.color,
        transition: None,
        recolor: None,
        parent_fade: None,
        held: false,
        hover_revealed: false,
        afresh: false,
        leaving: Leaving::Allowed,
        mode: crate::draw::DrawMode::default(),
        scale: 1.0,
        now: Instant::now(),
        blinks_until: None,
        surface: None,
    };
    let place = root.place;
    match &mut root.shown {
        crate::tree::Shown::CodeEditor(editor) => {
            paint_code_editor(&mut drawing, editor, typing, place)
        }
        _ => panic!("expected CodeEditor root"),
    }
}

#[test]
fn buffer_utf8_crlf_and_clamping() {
    let mut buf = CodeBuffer::from_str("привіт\r\ncafé 🚀\r\nend");
    assert_eq!(buf.line_ending(), LineEnding::CrLf);
    assert_eq!(buf.line_count(), 3);
    assert_eq!(buf.line(0), Some("привіт"));
    assert_eq!(buf.line(1), Some("café 🚀"));
    assert_eq!(buf.text(), "привіт\r\ncafé 🚀\r\nend");

    // Mid-character UTF-8 byte offset clamps safely to the char boundary.
    buf.set_cursor(1, 4);
    assert_eq!(buf.cursor(), CodePos::new(1, 3));
    assert_eq!(buf.cursor_line_col(), (2, 4));

    // go_to_line uses 1-based line and character columns, clamping cleanly.
    buf.go_to_line(2, 6);
    assert_eq!(buf.cursor_line_col(), (2, 6));
    assert_eq!(buf.cursor(), CodePos::new(1, "café ".len()));
    buf.go_to_line(0, 0);
    assert_eq!(buf.cursor(), CodePos::new(0, 0));
    buf.go_to_line(999, 999);
    assert_eq!(buf.cursor(), CodePos::new(2, 3));

    // byte_offset_to_pos and pos_to_byte_offset round-trip across CRLF.
    let pos = CodePos::new(1, "café".len());
    let offset = buf.pos_to_byte_offset(pos);
    assert_eq!(buf.byte_offset_to_pos(offset), pos);
}

#[test]
fn buffer_undo_redo_coalescing_and_modified_state() {
    let mut buf = CodeBuffer::new();
    assert!(!buf.is_modified());
    assert!(!buf.can_undo());

    // Consecutive non-whitespace characters coalesce into one undo group.
    for ch in ["h", "e", "l", "l", "o"] {
        buf.insert(ch);
    }
    assert_eq!(buf.text(), "hello");
    assert!(buf.is_modified());
    assert!(buf.can_undo());

    // Space breaks coalescing and starts a new entry.
    buf.insert(" ");
    for ch in ["w", "o", "r", "l", "d"] {
        buf.insert(ch);
    }
    assert_eq!(buf.text(), "hello world");

    assert!(buf.undo());
    assert_eq!(buf.text(), "hello ");
    assert!(buf.undo());
    assert_eq!(buf.text(), "hello");
    assert!(buf.undo());
    assert_eq!(buf.text(), "");
    assert!(
        !buf.is_modified(),
        "undoing back to saved state clears modified"
    );
    assert!(!buf.undo());

    assert!(buf.redo());
    assert_eq!(buf.text(), "hello");
    assert!(buf.is_modified());
    buf.mark_saved();
    assert!(!buf.is_modified());

    // Consecutive backspaces coalesce into one undo step.
    buf.delete_backward();
    buf.delete_backward();
    assert_eq!(buf.text(), "hel");
    assert!(buf.is_modified());
    assert!(buf.undo());
    assert_eq!(buf.text(), "hello");
    assert!(!buf.is_modified());

    // Branching after undo discards stale redo entries.
    assert!(buf.undo());
    assert_eq!(buf.text(), "");
    buf.insert("x");
    assert!(!buf.can_redo());
    assert!(buf.is_modified());
}

#[test]
fn handle_mark_modified_preserves_crlf_and_clean_undo_history() {
    let handle = CodeEditorHandle::from_str("first\r\nsecond");
    assert!(!handle.is_modified());
    assert!(!handle.can_undo());
    assert_eq!(handle.line_ending(), LineEnding::CrLf);

    handle.mark_modified();
    assert!(handle.is_modified());
    assert!(!handle.can_undo());
    assert_eq!(handle.line_ending(), LineEnding::CrLf);

    handle.insert("!");
    assert!(handle.undo());
    assert!(
        handle.is_modified(),
        "undoing back to recovered text stays modified until mark_saved"
    );

    handle.mark_saved();
    assert!(!handle.is_modified());
    handle.insert("?");
    assert!(handle.is_modified());
    assert!(handle.undo());
    assert!(!handle.is_modified());
}

#[test]
fn buffer_auto_indent_tab_indent_and_dedent() {
    let mut buf = CodeBuffer::from_str("    fn demo() {");
    buf.set_cursor(0, buf.line(0).expect("line 0").len());
    buf.insert_newline();
    assert_eq!(buf.line(1), Some("    "));
    assert_eq!(buf.cursor(), CodePos::new(1, 4));

    // Caret in the middle of leading whitespace only copies whitespace up to caret.
    buf.set_cursor(0, 2);
    buf.insert_newline();
    assert_eq!(buf.line(0), Some("  "));
    assert_eq!(buf.line(1), Some("    fn demo() {"));

    // Multi-line Tab indent and Shift+Tab dedent with spaces.
    let mut multi = CodeBuffer::from_str("alpha\nbeta\ngamma");
    multi.set_indent_with_spaces(true);
    multi.set_tab_width(2);
    multi.set_selection(CodePos::new(0, 1), CodePos::new(2, 0));
    multi.indent();
    assert_eq!(multi.text(), "  alpha\n  beta\ngamma");
    multi.dedent();
    assert_eq!(multi.text(), "alpha\nbeta\ngamma");

    // Tab character mode when indent_with_spaces is false.
    multi.set_indent_with_spaces(false);
    multi.set_cursor(0, 0);
    multi.indent();
    assert_eq!(multi.line(0), Some("\talpha"));
    multi.dedent();
    assert_eq!(multi.line(0), Some("alpha"));
}

#[test]
fn buffer_search_and_replace_all_single_undo() {
    let mut buf = CodeBuffer::from_str("Foo foo foobar\nFOO café CAFÉ");
    assert_eq!(buf.find_matches("", SearchOptions::new()), []);

    let insensitive = buf.find_matches("foo", SearchOptions::new());
    assert_eq!(insensitive.len(), 4);

    let sensitive = buf.find_matches("foo", SearchOptions::new().case_sensitive(true));
    assert_eq!(sensitive.len(), 2);

    let whole = buf.find_matches("foo", SearchOptions::new().whole_word(true));
    assert_eq!(whole.len(), 3);
    assert_eq!(
        whole[0],
        CodeMatch::new(CodePos::new(0, 0), CodePos::new(0, 3))
    );
    assert_eq!(
        whole[1],
        CodeMatch::new(CodePos::new(0, 4), CodePos::new(0, 7))
    );
    assert_eq!(
        whole[2],
        CodeMatch::new(CodePos::new(1, 0), CodePos::new(1, 3))
    );

    let unicode = buf.find_matches("café", SearchOptions::new());
    assert_eq!(unicode.len(), 2);

    // Multi-line literal query.
    let multi = buf.find_matches("foobar\nFOO", SearchOptions::new().case_sensitive(true));
    assert_eq!(multi.len(), 1);
    assert_eq!(multi[0].start.line, 0);
    assert_eq!(multi[0].end.line, 1);

    // Replace all runs in one atomic undoable group.
    let replaced = buf.replace_all_query("foo", "bar", SearchOptions::new().whole_word(true));
    assert_eq!(replaced, 3);
    assert_eq!(buf.text(), "bar bar foobar\nbar café CAFÉ");
    assert!(buf.undo());
    assert_eq!(buf.text(), "Foo foo foobar\nFOO café CAFÉ");
}

#[test]
fn buffer_handles_10000_lines_efficiently() {
    let mut content = String::with_capacity(250_000);
    for idx in 0..10_000 {
        if idx > 0 {
            content.push('\n');
        }
        content.push_str("let value_");
        content.push_str(&idx.to_string());
        content.push_str(" = 42;");
    }
    let start = Instant::now();
    let mut buf = CodeBuffer::from_str(&content);
    assert_eq!(buf.line_count(), 10_000);
    buf.go_to_line(5_000, 1);
    assert_eq!(buf.cursor_line_col(), (5_000, 1));
    buf.insert("// marker\n");
    assert_eq!(buf.line_count(), 10_001);
    assert_eq!(buf.line(4_999), Some("// marker"));
    assert!(buf.undo());
    assert_eq!(buf.line_count(), 10_000);
    let hits = buf.find_matches("value_9999", SearchOptions::new().case_sensitive(true));
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].start.line, 9_999);
    assert!(
        start.elapsed() < Duration::from_secs(2),
        "10,000-line operations took {:?}",
        start.elapsed()
    );
}

#[test]
fn viewport_virtualization_and_syntax_highlighting_emit_expected_nodes() {
    let mut lines = String::new();
    for idx in 0..10_000 {
        if idx > 0 {
            lines.push('\n');
        }
        let _ = write!(lines, "fn line_{idx}() {{}} // comment {idx}");
    }
    let handle = CodeEditorHandle::from_str(&lines);
    let calls = Rc::new(Cell::new(0_usize));
    let seen_dark = Rc::new(Cell::new(None));
    let generation = Rc::new(Cell::new(0_u64));
    let keyword_color = [0.85, 0.2, 0.3, 1.0];
    let highlighter: Rc<dyn SyntaxHighlighter> = Rc::new(CountingHighlighter {
        calls: Rc::clone(&calls),
        seen_dark: Rc::clone(&seen_dark),
        generation: Rc::clone(&generation),
        keyword_color,
    });

    let dark_style = Style::new(Choices {
        scheme: Scheme::Dark,
        ..Choices::default()
    });
    let mut view: View<()> = code_editor(&handle)
        .highlighter_rc(Rc::clone(&highlighter))
        .show_line_numbers(true)
        .shade_alternate_lines(true)
        .highlight_current_line(true)
        .highlights(
            vec![
                CodeMatch::new(CodePos::new(0, 3), CodePos::new(0, 9)),
                CodeMatch::new(CodePos::new(1, 3), CodePos::new(1, 9)),
                CodeMatch::new(CodePos::new(9_000, 3), CodePos::new(9_000, 9)),
            ],
            Some(0),
        )
        .into();
    view.in_style(&dark_style);
    let mut root = Node::new(view);
    let mut typesetter = Typesetter::default();

    let nodes = render_editor_nodes(&mut root, &dark_style, 640.0, 260.0, &mut typesetter, true);
    let first_calls = calls.get();
    assert!(
        first_calls > 0 && first_calls <= 40,
        "expected virtualized highlight pass (<= 40 lines), got {first_calls}"
    );
    assert_eq!(seen_dark.get(), Some(true));

    // Re-rendering without changes hits the highlight cache completely.
    let _ = render_editor_nodes(&mut root, &dark_style, 640.0, 260.0, &mut typesetter, true);
    assert_eq!(
        calls.get(),
        first_calls,
        "unchanged frame must hit highlight cache"
    );

    // Verify colored syntax text runs, alternating shading, current line, active/passive match fills, and gutter divider.
    let has_keyword_text = nodes.iter().any(|node| match node {
        NodeData::Text(text) => text.color.map(f32::to_bits) == keyword_color.map(f32::to_bits),
        _ => false,
    });
    assert!(has_keyword_text, "expected syntax-colored keyword text run");

    let active_match_color = meridian_style::alpha(dark_style.accent.color, 0.22);
    let passive_match_color = meridian_style::alpha(dark_style.warning.color, 0.25);
    let alt_row_color = meridian_style::alpha(dark_style.dialog.foreground, 0.025);
    let cur_row_color = meridian_style::alpha(dark_style.dialog.foreground, 0.045);

    let has_rect_color = |target: Color| {
        nodes.iter().any(|node| match node {
            NodeData::Rectangle(Rectangle { color, .. }) => {
                color.map(f32::to_bits) == target.map(f32::to_bits)
            }
            _ => false,
        })
    };
    assert!(
        has_rect_color(active_match_color),
        "missing active match rect"
    );
    assert!(
        has_rect_color(passive_match_color),
        "missing passive match rect"
    );
    assert!(
        has_rect_color(alt_row_color),
        "missing alternating row tint"
    );
    assert!(
        has_rect_color(cur_row_color),
        "missing current-line highlight"
    );

    // Bumping highlighter generation invalidates only visible lines.
    generation.set(1);
    let _ = render_editor_nodes(&mut root, &dark_style, 640.0, 260.0, &mut typesetter, true);
    assert!(calls.get() > first_calls && calls.get() <= first_calls * 2);
}

#[test]
fn word_wrap_vs_horizontal_scroll_and_gutter_toggle() {
    let long_line = "word ".repeat(80);
    let handle_unwrapped = CodeEditorHandle::from_str(&long_line);
    let style = Style::new(Choices::default());
    let mut view_unwrapped: View<()> = code_editor(&handle_unwrapped)
        .word_wrap(false)
        .show_line_numbers(false)
        .into();
    view_unwrapped.in_style(&style);
    let mut node_unwrapped = Node::new(view_unwrapped);
    let mut typesetter = Typesetter::default();

    let _ = render_editor_nodes(
        &mut node_unwrapped,
        &style,
        240.0,
        120.0,
        &mut typesetter,
        true,
    );
    handle_unwrapped.set_scroll_offset(120.0, 0.0);
    let _ = render_editor_nodes(
        &mut node_unwrapped,
        &style,
        240.0,
        120.0,
        &mut typesetter,
        true,
    );
    assert!(
        handle_unwrapped.scroll_offset().0 > 50.0,
        "unwrapped editor should allow horizontal scroll, got {:?}",
        handle_unwrapped.scroll_offset()
    );

    // Soft-wrapped editor keeps scroll_x == 0 and expands vertically past one line.
    let handle_wrapped = CodeEditorHandle::from_str(&long_line);
    let mut view_wrapped: View<()> = code_editor(&handle_wrapped)
        .word_wrap(true)
        .show_line_numbers(true)
        .into();
    view_wrapped.in_style(&style);
    let mut node_wrapped = Node::new(view_wrapped);
    handle_wrapped.set_scroll_offset(120.0, 40.0);
    let _ = render_editor_nodes(
        &mut node_wrapped,
        &style,
        240.0,
        80.0,
        &mut typesetter,
        true,
    );
    assert!(handle_wrapped.scroll_offset().0.abs() < f32::EPSILON);
    assert!(
        handle_wrapped.scroll_offset().1 > 0.0,
        "wrapped long line should scroll vertically"
    );
}

#[test]
fn pointer_clicks_drag_wheel_and_ime_work_on_code_editor() {
    let handle = CodeEditorHandle::from_str("alpha beta gamma\nsecond line\nthird line");
    let style = Style::new(Choices::default());
    let mut root = drawn_in_style(
        code_editor::<()>(&handle)
            .show_line_numbers(true)
            .min_size(320.0, 120.0),
        &style,
        320.0,
        120.0,
    );
    let mut typesetter = Typesetter::default();
    let mut focus = Focus::default();
    focus.keyboard(true);
    let t0 = Instant::now();

    // Single click places caret inside first line.
    assert!(focus.pressed(&mut root, (80.0, 14.0), true, false, t0, &mut typesetter));
    let first_pos = handle.cursor();
    assert_eq!(first_pos.line, 0);

    // Drag selects to a further column.
    focus.pointed(&mut root, (140.0, 14.0), &mut typesetter);
    assert!(handle.selection().is_some(), "drag should create selection");
    focus.let_go();

    // Double-click selects a whole word; triple-click selects the entire line.
    let t1 = t0 + Duration::from_millis(500);
    assert!(focus.pressed(&mut root, (70.0, 14.0), true, false, t1, &mut typesetter));
    assert!(focus.pressed(
        &mut root,
        (70.0, 14.0),
        true,
        false,
        t1 + Duration::from_millis(80),
        &mut typesetter,
    ));
    let word = handle.selected_text().expect("double-click word selection");
    assert!(!word.is_empty() && !word.contains('\n'));

    assert!(focus.pressed(
        &mut root,
        (70.0, 14.0),
        true,
        false,
        t1 + Duration::from_millis(160),
        &mut typesetter,
    ));
    assert_eq!(
        handle.selected_text().as_deref(),
        Some("alpha beta gamma\n"),
        "triple-click should select whole line"
    );
}

#[test]
fn ime_compose_and_wheel_scroll_work_on_code_editor() {
    let handle = CodeEditorHandle::from_str("alpha beta gamma\nsecond line");
    let style = Style::new(Choices::default());
    let mut root = drawn_in_style(
        code_editor::<()>(&handle)
            .show_line_numbers(true)
            .min_size(320.0, 120.0),
        &style,
        320.0,
        120.0,
    );
    let mut typesetter = Typesetter::default();
    let mut focus = Focus::default();
    focus.keyboard(true);
    let t1 = Instant::now();
    assert!(focus.pressed(&mut root, (80.0, 14.0), true, false, t1, &mut typesetter));

    // IME compose inserts commit text and updates preedit cleanly.
    handle.set_cursor(0, 0);
    let mut told = Vec::new();
    focus.compose(
        &mut root,
        Composed {
            delete: (0, 0),
            commit: Some(Secret::from("hi ")),
            preedit: Some(Preedit {
                text: Secret::from("ka"),
                caret: Some(0..2),
            }),
        },
        &mut told,
    );
    assert!(handle.text().starts_with("hi alpha"));

    let (_, editor, place) = focus.code_editor(&mut root).expect("focused code editor");
    let ime = editor.ime_state(place.width, place.height, &mut typesetter);
    assert!(ime.surrounding.is_some());
    assert!(ime.caret.0 > 0.0 && ime.caret.2 > 0.0);

    // Wheel scrolling moves vertical scroll on a tall document.
    let tall = (0..100)
        .map(|i| format!("line {i:03}"))
        .collect::<Vec<_>>()
        .join("\n");
    handle.load_text(&tall);
    let mut root_tall = drawn_in_style(
        code_editor::<()>(&handle).min_size(320.0, 120.0),
        &style,
        320.0,
        120.0,
    );
    let mut fingers = Fingers::default();
    let mut lifts = Vec::new();
    let _ = fingers.take(
        &mut root_tall,
        &Input::Moved {
            by: crate::Finger::Pointer,
            x: 100.0,
            y: 60.0,
        },
        t1,
        t1,
        &mut told,
        &mut lifts,
    );
    let _ = fingers.take(
        &mut root_tall,
        &Input::Scroll {
            dx: 0.0,
            dy: 2.0,
            notches: true,
            keys: Modifiers::default(),
            source: ScrollSource::Wheel,
        },
        t1,
        t1,
        &mut told,
        &mut lifts,
    );
    assert!(
        handle.scroll_offset().1 > 0.0,
        "wheel should scroll editor down"
    );

    let mut ti = TextInput::default();
    assert!(!ti.tell(&mut root, &focus, &mut typesetter));
    let _ = Clip::Copy(String::new());
}

#[cfg(feature = "testing")]
#[derive(Clone, Debug)]
enum TestEditorMsg {
    Changed(u64),
    Cursor(CodePos),
    Scrolled(f32, f32),
    SetReadOnly(bool),
}

#[cfg(feature = "testing")]
struct TestEditorApp {
    handle: CodeEditorHandle,
    read_only: bool,
    changes: Vec<u64>,
    cursors: Vec<CodePos>,
    scrolls: Vec<(f32, f32)>,
}

#[cfg(feature = "testing")]
impl crate::App for TestEditorApp {
    type Message = TestEditorMsg;

    fn update(&mut self, msg: TestEditorMsg) {
        match msg {
            TestEditorMsg::Changed(v) => self.changes.push(v),
            TestEditorMsg::Cursor(pos) => self.cursors.push(pos),
            TestEditorMsg::Scrolled(x, y) => self.scrolls.push((x, y)),
            TestEditorMsg::SetReadOnly(ro) => self.read_only = ro,
        }
    }

    fn body(&self, _: &crate::Context) -> crate::Body<TestEditorMsg> {
        use crate::{Body, Page, WidgetAccess};
        let view = code_editor(&self.handle)
            .read_only(self.read_only)
            .show_line_numbers(true)
            .shade_alternate_lines(true)
            .on_change(TestEditorMsg::Changed)
            .on_cursor(TestEditorMsg::Cursor)
            .on_scroll(TestEditorMsg::Scrolled)
            .accessible_name("Code Editor");
        Body::page(Page::new(view).title("Editor"))
    }
}

#[cfg(feature = "testing")]
#[test]
fn driver_drives_typing_selection_clipboard_and_undo() {
    use crate::testing::AppDriver;

    let handle = CodeEditorHandle::new();
    let app_handle = handle.clone();
    let mut driver = AppDriver::with_size(640.0, 320.0, move |_| TestEditorApp {
        handle: app_handle,
        read_only: false,
        changes: Vec::new(),
        cursors: Vec::new(),
        scrolls: Vec::new(),
    });

    driver.focus("Code Editor");
    driver.shortcut("a");
    driver.shortcut("b");
    driver.shortcut("Return");
    driver.shortcut("Tab");
    driver.shortcut("c");
    assert_eq!(handle.text(), "ab\n    c");
    assert_eq!(handle.cursor_line_col(), (2, 6));
    assert!(driver.with(|app| !app.changes.is_empty()));
    assert!(driver.with(|app| !app.cursors.is_empty()));

    driver.shortcut("Return");
    driver.shortcut("d");
    assert_eq!(handle.text(), "ab\n    c\n    d");

    driver.shortcut("<Shift>Tab");
    assert_eq!(handle.text(), "ab\n    c\nd");

    driver.shortcut("<Control>a");
    driver.shortcut("<Control>c");
    assert_eq!(driver.clipboard_text(), Some("ab\n    c\nd"));
    driver.shortcut("End");
    driver.shortcut("<Control>v");
    assert_eq!(handle.text(), "ab\n    c\ndab\n    c\nd");

    driver.shortcut("<Control>z");
    assert_eq!(handle.text(), "ab\n    c\nd");
    driver.shortcut("<Control><Shift>z");
    assert_eq!(handle.text(), "ab\n    c\ndab\n    c\nd");

    driver.type_into("Code Editor", "first\nsecond");
    assert_eq!(handle.text(), "first\nsecond");
    assert_eq!(
        driver.value_of("Code Editor").as_deref(),
        Some("first\nsecond")
    );
}

#[cfg(feature = "testing")]
#[test]
fn driver_go_to_line_scroll_and_read_only() {
    use crate::testing::AppDriver;

    let doc_500 = (1..=500)
        .map(|n| format!("line number {n:03}"))
        .collect::<Vec<_>>()
        .join("\n");
    let handle = CodeEditorHandle::from_str(&doc_500);
    let app_handle = handle.clone();
    let mut driver = AppDriver::with_size(640.0, 320.0, move |_| TestEditorApp {
        handle: app_handle,
        read_only: false,
        changes: Vec::new(),
        cursors: Vec::new(),
        scrolls: Vec::new(),
    });
    assert!(handle.scroll_offset().1.abs() < f32::EPSILON);

    handle.go_to_line(350, 5);
    driver.settle();
    assert_eq!(handle.cursor_line_col(), (350, 5));
    assert!(
        handle.scroll_offset().1 > 1000.0,
        "go_to_line(350) must scroll down, got {:?}",
        handle.scroll_offset()
    );
    assert!(
        handle.visible_line_range().contains(&349),
        "line 350 (0-based 349) must be in visible range {:?}",
        handle.visible_line_range()
    );

    let before_scroll = handle.scroll_offset().1;
    driver.scroll(200.0);
    assert!(
        (handle.scroll_offset().1 - (before_scroll + 200.0)).abs() < 1.0,
        "driver.scroll must advance editor scroll_y"
    );
    assert!(driver.with(|app| !app.scrolls.is_empty()));

    driver.send(TestEditorMsg::SetReadOnly(true));
    driver.focus("Code Editor");
    let frozen = handle.text();
    driver.shortcut("x");
    driver.shortcut("BackSpace");
    driver.shortcut("Return");
    driver.shortcut("<Control>v");
    assert_eq!(handle.text(), frozen);

    driver.shortcut("<Control>Home");
    assert_eq!(handle.cursor(), CodePos::new(0, 0));
    driver.shortcut("<Shift>Right");
    driver.shortcut("<Control>c");
    assert_eq!(driver.clipboard_text(), Some("l"));
}

#[test]
fn buffer_word_navigation_and_deletion_handle_boundaries() {
    let mut buf = CodeBuffer::from_str("let alpha_1 = beta + gamma;");
    buf.set_cursor(0, 0);
    buf.move_word_right(false);
    assert_eq!(buf.cursor(), CodePos::new(0, 3));
    buf.move_word_right(true);
    assert_eq!(buf.selected_text().as_deref(), Some(" alpha_1"));

    buf.set_cursor(0, buf.line(0).expect("line 0").len());
    buf.delete_word_backward();
    assert_eq!(buf.text(), "let alpha_1 = beta + ");

    buf.set_cursor(0, 0);
    buf.delete_word_forward();
    assert_eq!(buf.text(), " alpha_1 = beta + ");
    assert!(buf.undo());
    assert!(buf.undo());
    assert_eq!(buf.text(), "let alpha_1 = beta + gamma;");
}

#[test]
fn tabs_font_zoom_and_horizontal_gutter_clipping_align_cleanly() {
    let text = "\tfn tabbed() {\t// hi\nsecond";
    let handle = CodeEditorHandle::from_str(text);
    handle.set_tab_width(4);
    let style = Style::new(Choices::default());
    let keyword_color = [0.2, 0.4, 0.9, 1.0];
    let highlighter: Rc<dyn SyntaxHighlighter> = Rc::new(CountingHighlighter {
        calls: Rc::new(Cell::new(0)),
        seen_dark: Rc::new(Cell::new(None)),
        generation: Rc::new(Cell::new(0)),
        keyword_color,
    });

    let mut small_view: View<()> = code_editor(&handle)
        .highlighter_rc(Rc::clone(&highlighter))
        .font_family(Some("monospace".to_owned()))
        .font_size(10.0)
        .show_line_numbers(true)
        .into();
    small_view.in_style(&style);
    let mut small_root = Node::new(small_view);
    let mut typesetter = Typesetter::default();
    let small_nodes =
        render_editor_nodes(&mut small_root, &style, 400.0, 200.0, &mut typesetter, true);
    let small_line_h = match &small_root.shown {
        crate::tree::Shown::CodeEditor(editor) => editor.layout.line_height(),
        _ => panic!("expected CodeEditor"),
    };
    assert!(small_nodes.iter().any(|n| match n {
        NodeData::Text(t) => t.color.map(f32::to_bits) == keyword_color.map(f32::to_bits),
        _ => false,
    }));

    let mut large_view: View<()> = code_editor(&handle)
        .highlighter_rc(highlighter)
        .font_family(Some("monospace".to_owned()))
        .font_size(20.0)
        .show_line_numbers(true)
        .into();
    large_view.in_style(&style);
    let mut large_root = Node::new(large_view);
    let _ = render_editor_nodes(&mut large_root, &style, 400.0, 200.0, &mut typesetter, true);
    let large_line_h = match &large_root.shown {
        crate::tree::Shown::CodeEditor(editor) => editor.layout.line_height(),
        _ => panic!("expected CodeEditor"),
    };
    assert!(
        large_line_h > small_line_h * 1.5,
        "doubling font_size should enlarge line_height ({small_line_h} -> {large_line_h})"
    );

    // Horizontally scrolled unwrapped line must clip text glyphs before the gutter divider.
    let wide = "abcdefghij".repeat(40);
    let wide_handle = CodeEditorHandle::from_str(&wide);
    let mut wide_view: View<()> = code_editor(&wide_handle)
        .show_line_numbers(true)
        .word_wrap(false)
        .into();
    wide_view.in_style(&style);
    let mut wide_root = Node::new(wide_view);
    let _ = render_editor_nodes(&mut wide_root, &style, 260.0, 100.0, &mut typesetter, true);
    wide_handle.set_scroll_offset(180.0, 0.0);
    let scrolled_nodes =
        render_editor_nodes(&mut wide_root, &style, 260.0, 100.0, &mut typesetter, true);
    let gutter_w = match &mut wide_root.shown {
        crate::tree::Shown::CodeEditor(editor) => {
            editor
                .current_metrics(260.0, 100.0, &mut typesetter)
                .gutter_width
        }
        _ => panic!("expected CodeEditor"),
    };
    assert!(gutter_w > 0.0);
    // Every scrolled text node (origin.x < 0) must emit only glyphs with origin.x + offset.x >= gutter_w.
    for node in &scrolled_nodes {
        if let NodeData::Text(text) = node
            && text.origin.x < 0.0
        {
            for glyph in &text.glyphs {
                assert!(
                    text.origin.x + glyph.offset.x >= gutter_w - 0.01,
                    "scrolled glyph bled into gutter: {} < {gutter_w}",
                    text.origin.x + glyph.offset.x
                );
            }
        }
    }
}

#[cfg(feature = "testing")]
#[test]
fn driver_word_wrap_go_to_line_and_view_map_callbacks() {
    use crate::{App, Body, Context, Page, WidgetAccess, testing::AppDriver};

    #[derive(Clone, Debug)]
    enum Inner {
        Changed(u64),
        Cursor(CodePos),
        Scroll(f32, f32),
    }

    #[derive(Clone, Debug)]
    enum Outer {
        Wrapped(Inner),
    }

    struct MappedApp {
        handle: CodeEditorHandle,
        last_version: u64,
        last_cursor: Option<CodePos>,
        last_scroll: Option<(f32, f32)>,
    }

    impl App for MappedApp {
        type Message = Outer;

        fn update(&mut self, msg: Outer) {
            match msg {
                Outer::Wrapped(Inner::Changed(v)) => self.last_version = v,
                Outer::Wrapped(Inner::Cursor(pos)) => self.last_cursor = Some(pos),
                Outer::Wrapped(Inner::Scroll(x, y)) => self.last_scroll = Some((x, y)),
            }
        }

        fn body(&self, _: &Context) -> Body<Outer> {
            let inner: View<Inner> = code_editor(&self.handle)
                .word_wrap(true)
                .on_change(Inner::Changed)
                .on_cursor(Inner::Cursor)
                .on_scroll(Inner::Scroll)
                .accessible_name("Wrapped Editor")
                .into();
            Body::page(Page::new(inner.map(Outer::Wrapped)).title("Mapped"))
        }
    }

    let doc = (1..=300)
        .map(|n| {
            format!("line {n:03} with enough words to soft wrap cleanly inside a narrow editor")
        })
        .collect::<Vec<_>>()
        .join("\n");
    let handle = CodeEditorHandle::from_str(&doc);
    let app_handle = handle.clone();
    let mut driver = AppDriver::with_size(300.0, 200.0, move |_| MappedApp {
        handle: app_handle,
        last_version: 0,
        last_cursor: None,
        last_scroll: None,
    });

    handle.go_to_line(220, 4);
    driver.settle();
    assert_eq!(handle.cursor_line_col(), (220, 4));
    assert!(handle.visible_line_range().contains(&219));
    assert!(handle.scroll_offset().0.abs() < f32::EPSILON);
    assert!(handle.scroll_offset().1 > 0.0);

    driver.focus("Wrapped Editor");
    driver.shortcut("z");
    driver.shortcut("<Control>x");
    driver.shortcut("Page_Down");
    driver.shortcut("Page_Up");
    assert!(driver.with(|app| {
        app.last_version > 0 && app.last_cursor.is_some() && app.last_scroll.is_some()
    }));
}

#[test]
fn first_paint_converges_for_afresh_redraw_in_unwrapped_and_wrapped_modes() {
    fn assert_converges(view: impl Into<View<()>>, style: &Style, width: f32, height: f32) {
        let mut view = view.into();
        view.in_style(style);
        let mut root = Node::new(view);
        let mut typesetter = Typesetter::default();
        root.allocate(
            Place {
                x: 0.0,
                y: 0.0,
                width,
                height,
            },
            &mut typesetter,
        );
        let mut ids = Ids::default();
        let first = redraw_in_style(&mut root, style, &mut typesetter, &mut ids);
        assert!(!first.is_empty(), "first paint must emit edits");
        let second = redraw_in_style(&mut root, style, &mut typesetter, &mut ids);
        assert!(
            second.is_empty(),
            "second redraw must emit no edits: {second:?}"
        );
    }

    let style = Style::new(Choices::default());

    let wide = format!("let long_identifier = \"{}\";", "x".repeat(140));
    let unwrapped = CodeEditorHandle::from_str(&wide);
    assert_converges(
        code_editor::<()>(&unwrapped)
            .word_wrap(false)
            .show_line_numbers(true)
            .min_size(260.0, 140.0),
        &style,
        260.0,
        140.0,
    );

    let wrapped_doc = (0..25)
        .map(|idx| {
            format!(
                "line {idx:02}: alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu"
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    let wrapped = CodeEditorHandle::from_str(&wrapped_doc);
    assert_converges(
        code_editor::<()>(&wrapped)
            .word_wrap(true)
            .show_line_numbers(true)
            .min_size(240.0, 160.0),
        &style,
        240.0,
        160.0,
    );
}

#[test]
fn wrapped_lines_clear_vertical_scrollbar_thumb() {
    let doc = (0..30)
        .map(|idx| format!("line {idx:02} {}", "abcdefghij".repeat(6)))
        .collect::<Vec<_>>()
        .join("\n");
    let handle = CodeEditorHandle::from_str(&doc);
    let style = Style::new(Choices::default());
    let mut view: View<()> = code_editor(&handle)
        .word_wrap(true)
        .show_line_numbers(true)
        .into();
    view.in_style(&style);
    let mut root = Node::new(view);
    let mut typesetter = Typesetter::default();
    let width = 260.0;
    let height = 160.0;

    let nodes = render_editor_nodes(&mut root, &style, width, height, &mut typesetter, true);
    let vbar_x = width - crate::tree::BAR_ROOM - crate::tree::BAR_SLIM;
    let has_vbar = nodes.iter().any(|node| match node {
        NodeData::Rectangle(Rectangle { rect, .. }) => {
            (rect.x - vbar_x).abs() < 0.5 && (rect.width - crate::tree::BAR_SLIM).abs() < 0.5
        }
        _ => false,
    });
    assert!(has_vbar, "expected visible vertical scrollbar thumb");

    let (text_x, text_width, max_line_right) = match &mut root.shown {
        crate::tree::Shown::CodeEditor(editor) => {
            let metrics = editor.current_metrics(width, height, &mut typesetter);
            let max_right = editor
                .visible_lines()
                .filter_map(|idx| editor.layout.shaped_line(idx))
                .map(|shaped| metrics.text_x + shaped.editable.width())
                .fold(0.0_f32, f32::max);
            (metrics.text_x, metrics.text_width, max_right)
        }
        _ => panic!("expected CodeEditor"),
    };
    assert!(
        text_x + text_width <= vbar_x - 4.0,
        "wrapped text width ({text_x} + {text_width}) must clear vertical scrollbar at x={vbar_x}"
    );
    assert!(
        max_line_right <= vbar_x - 4.0,
        "wrapped glyphs reached x={max_line_right}, colliding with vertical scrollbar at x={vbar_x}"
    );
}

#[test]
fn active_search_match_has_crisp_outline_and_readable_contrast_in_both_themes() {
    fn blend_over(fg: Color, bg: Color) -> Color {
        let a = fg[3];
        [
            fg[0] * a + bg[0] * (1.0 - a),
            fg[1] * a + bg[1] * (1.0 - a),
            fg[2] * a + bg[2] * (1.0 - a),
            1.0,
        ]
    }

    for (scheme, bg, dimmed_comment) in [
        (
            Scheme::Light,
            [0.98, 0.98, 0.98, 1.0],
            [0.45, 0.45, 0.45, 1.0],
        ),
        (
            Scheme::Dark,
            [0.11, 0.11, 0.13, 1.0],
            [0.60, 0.60, 0.64, 1.0],
        ),
    ] {
        let style = Style::new(Choices {
            scheme,
            ..Choices::default()
        });
        let handle = CodeEditorHandle::from_str("// comment target token");
        let mut view: View<()> = code_editor(&handle)
            .highlights(
                vec![CodeMatch::new(CodePos::new(0, 11), CodePos::new(0, 17))],
                Some(0),
            )
            .into();
        view.in_style(&style);
        let mut root = Node::new(view);
        let mut typesetter = Typesetter::default();
        let nodes = render_editor_nodes(&mut root, &style, 400.0, 100.0, &mut typesetter, true);

        let active_rect = nodes.iter().find_map(|node| match node {
            NodeData::Rectangle(rect) if rect.border.is_some() => Some(rect),
            _ => None,
        });
        let rect = active_rect.expect("active search match must draw an outline border");
        let border = rect.border.expect("border present");
        assert!(border.width >= 1.0, "outline too thin: {}", border.width);
        assert!(
            border.color[3] >= 0.85,
            "outline alpha too faint: {}",
            border.color[3]
        );

        let composite_bg = blend_over(rect.color, bg);
        let contrast = meridian_style::contrast_ratio(dimmed_comment, composite_bg);
        assert!(
            contrast >= 3.0,
            "{scheme:?}: active match fill reduced dimmed comment contrast to {contrast:.2}"
        );
    }
}

#[test]
fn buffer_line_version_tracks_dirty_lines_only() {
    let mut buf = CodeBuffer::from_str("first\nsecond\nthird");
    let v0 = buf.line_version(0).expect("line 0");
    let v1 = buf.line_version(1).expect("line 1");
    let v2 = buf.line_version(2).expect("line 2");
    assert_eq!(buf.line_version(3), None);

    buf.set_cursor(1, 0);
    buf.insert("x");
    assert_eq!(buf.line_version(0), Some(v0));
    assert_ne!(buf.line_version(1), Some(v1));
    assert_eq!(buf.line_version(2), Some(v2));
}

#[test]
fn code_editor_suppresses_outer_focus_ring() {
    let handle = CodeEditorHandle::from_str("hello");
    let view: View<()> = code_editor(&handle).into();
    let node = Node::new(view);
    assert!(node.look.ringless);
}

#[test]
fn whole_word_search_does_not_skip_overlapping_valid_match() {
    let cases = [
        ("xa-a-a", "a-a", true, 3..6),
        ("xA-a-a", "a-a", false, 3..6),
        ("xα-α-α", "α-α", false, 4..9),
    ];
    for (line, query, case_sensitive, expected) in cases {
        let buf = CodeBuffer::from_str(line);
        let opts = SearchOptions {
            case_sensitive,
            whole_word: true,
        };
        let hits = buf.find_matches(query, opts);
        assert_eq!(
            hits.len(),
            1,
            "line={line:?} query={query:?} cs={case_sensitive}: got {hits:?}"
        );
        assert_eq!(hits[0].start.col..hits[0].end.col, expected);
    }
}

#[test]
fn wrapped_lines_do_not_overlap_after_newline_paste_or_undo() {
    let long_words =
        "alpha supercalifragilisticexpialidocious beta supercalifragilisticexpialidocious gamma";
    let handle = CodeEditorHandle::from_str(&format!("{long_words}\nsecond line"));
    let style = Style::new(Choices::default());
    let mut view: View<()> = code_editor(&handle)
        .word_wrap(true)
        .show_line_numbers(true)
        .into();
    view.in_style(&style);
    let mut root = Node::new(view);
    let mut typesetter = Typesetter::default();
    let width = 260.0;
    let height = 240.0;

    let _ = render_editor_nodes(&mut root, &style, width, height, &mut typesetter, true);
    let (shaped_h_0, top_0_before, top_1_before) = match &mut root.shown {
        crate::tree::Shown::CodeEditor(editor) => {
            let metrics = editor.current_metrics(width, height, &mut typesetter);
            let h0 = editor
                .layout
                .shaped_line(0)
                .expect("line 0 shaped")
                .editable
                .height();
            let state = handle.borrow();
            let t0 = editor
                .layout
                .line_top(&state.buffer, 0, true, metrics.text_width);
            let t1 = editor
                .layout
                .line_top(&state.buffer, 1, true, metrics.text_width);
            (h0, t0, t1)
        }
        _ => panic!("expected CodeEditor"),
    };
    assert!(
        top_1_before >= top_0_before + shaped_h_0 - 0.5,
        "initial layout overlapped: top0={top_0_before}, h0={shaped_h_0}, top1={top_1_before}"
    );

    // Insert a newline on line 1 so WrappedHeights runs a full resync while line 0 stays cached.
    handle.set_cursor(1, "second line".len());
    handle.insert("\nthird line");
    let _ = render_editor_nodes(&mut root, &style, width, height, &mut typesetter, true);
    let (top_0_after, top_1_after, total_after) = match &mut root.shown {
        crate::tree::Shown::CodeEditor(editor) => {
            let metrics = editor.current_metrics(width, height, &mut typesetter);
            let state = handle.borrow();
            let t0 = editor
                .layout
                .line_top(&state.buffer, 0, true, metrics.text_width);
            let t1 = editor
                .layout
                .line_top(&state.buffer, 1, true, metrics.text_width);
            (t0, t1, metrics.total_height)
        }
        _ => panic!("expected CodeEditor"),
    };
    assert!(
        top_1_after >= top_0_after + shaped_h_0 - 0.5,
        "line 1 overlapped line 0 after newline: top0={top_0_after}, h0={shaped_h_0}, top1={top_1_after}"
    );
    assert!(
        total_after >= shaped_h_0 + 2.0 * 10.0,
        "total_height did not reflect exact wrapped height of line 0: {total_after}"
    );

    // Undo also triggers a full sync while line 0 stays cached.
    assert!(handle.undo());
    let _ = render_editor_nodes(&mut root, &style, width, height, &mut typesetter, true);
    let (top_0_undo, top_1_undo) = match &mut root.shown {
        crate::tree::Shown::CodeEditor(editor) => {
            let metrics = editor.current_metrics(width, height, &mut typesetter);
            let state = handle.borrow();
            let t0 = editor
                .layout
                .line_top(&state.buffer, 0, true, metrics.text_width);
            let t1 = editor
                .layout
                .line_top(&state.buffer, 1, true, metrics.text_width);
            (t0, t1)
        }
        _ => panic!("expected CodeEditor"),
    };
    assert!(
        top_1_undo >= top_0_undo + shaped_h_0 - 0.5,
        "line 1 overlapped line 0 after undo: top0={top_0_undo}, h0={shaped_h_0}, top1={top_1_undo}"
    );
}

fn nav_keystroke(keysym: crate::view::Keysym, shift: bool) -> crate::view::Keystroke {
    crate::view::Keystroke {
        keysym,
        plain: keysym,
        text: String::new(),
        modifiers: Modifiers {
            shift,
            ..Modifiers::default()
        },
        pressed: true,
        repeat: false,
        keycode: 0,
        latin_keysym: None,
    }
}

fn send_editor_key(
    root: &mut Node<()>,
    typesetter: &mut Typesetter,
    keysym: crate::view::Keysym,
    shift: bool,
) {
    if let crate::tree::Shown::CodeEditor(editor) = &mut root.shown {
        let mut told = Vec::new();
        assert_eq!(
            editor.handle_key(&nav_keystroke(keysym, shift), typesetter, &mut told),
            CodeAction::Handled
        );
    }
}

fn editor_caret_y(
    root: &mut Node<()>,
    pos: CodePos,
    size: (f32, f32),
    typesetter: &mut Typesetter,
) -> f32 {
    match &mut root.shown {
        crate::tree::Shown::CodeEditor(editor) => {
            editor
                .pos_local_geometry(pos, size.0, size.1, typesetter)
                .0
                .1
        }
        _ => panic!("expected CodeEditor"),
    }
}

#[test]
fn wrapped_visual_row_up_down_home_end_navigation() {
    let wrapped_line = "alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu nu xi";
    let handle = CodeEditorHandle::from_str(&format!("{wrapped_line}\nsecond logical line"));
    let style = Style::new(Choices::default());
    let mut view: View<()> = code_editor(&handle)
        .word_wrap(true)
        .show_line_numbers(true)
        .into();
    view.in_style(&style);
    let mut root = Node::new(view);
    let mut typesetter = Typesetter::default();
    let size = (220.0, 220.0);
    let _ = render_editor_nodes(&mut root, &style, size.0, size.1, &mut typesetter, true);

    handle.set_cursor(0, 3);
    let y_row0 = editor_caret_y(&mut root, handle.cursor(), size, &mut typesetter);

    // Down from visual row 0 stays on logical line 0, advancing to visual row 1.
    send_editor_key(&mut root, &mut typesetter, crate::view::Keysym::Down, false);
    let pos_row1 = handle.cursor();
    assert_eq!(pos_row1.line, 0, "Down must stay on wrapped logical line 0");
    assert!(pos_row1.col > 3, "Down must advance column into row 1");
    let y_row1 = editor_caret_y(&mut root, pos_row1, size, &mut typesetter);
    assert!(
        y_row1 > y_row0 + 4.0,
        "Down must move caret down to visual row 1: {y_row0} -> {y_row1}"
    );

    // Home and End on visual row 1 stay within visual row 1.
    send_editor_key(&mut root, &mut typesetter, crate::view::Keysym::Home, false);
    let pos_row1_home = handle.cursor();
    assert_eq!(pos_row1_home.line, 0);
    assert!(
        pos_row1_home.col > 0 && pos_row1_home.col <= pos_row1.col,
        "Home on wrapped row 1 must stay on row 1, got {pos_row1_home:?}"
    );
    send_editor_key(&mut root, &mut typesetter, crate::view::Keysym::End, false);
    let pos_row1_end = handle.cursor();
    assert_eq!(pos_row1_end.line, 0);
    assert!(
        pos_row1_end.col > pos_row1_home.col && pos_row1_end.col < wrapped_line.len(),
        "End on wrapped row 1 must stop before end of logical line, got {pos_row1_end:?}"
    );

    // Up from visual row 1 returns to visual row 0.
    handle.set_cursor(0, pos_row1.col);
    send_editor_key(&mut root, &mut typesetter, crate::view::Keysym::Up, false);
    assert_eq!(handle.cursor().line, 0);
    assert!(
        (editor_caret_y(&mut root, handle.cursor(), size, &mut typesetter) - y_row0).abs() < 1.0
    );

    // Shift+Down extends selection across visual rows without jumping to logical line 1.
    handle.set_cursor(0, 3);
    send_editor_key(&mut root, &mut typesetter, crate::view::Keysym::Down, true);
    assert_eq!(handle.cursor().line, 0);
    assert_eq!(
        handle.selection(),
        Some((CodePos::new(0, 3), handle.cursor()))
    );

    // Crossing from last visual row of line 0 into line 1, then back up to last visual row.
    handle.set_cursor(0, wrapped_line.len());
    let y_last_row = editor_caret_y(&mut root, handle.cursor(), size, &mut typesetter);
    assert!(y_last_row > y_row1 + 4.0);
    send_editor_key(&mut root, &mut typesetter, crate::view::Keysym::Down, false);
    assert_eq!(handle.cursor().line, 1);
    send_editor_key(&mut root, &mut typesetter, crate::view::Keysym::Up, false);
    assert_eq!(handle.cursor().line, 0);
    assert!(
        (editor_caret_y(&mut root, handle.cursor(), size, &mut typesetter) - y_last_row).abs()
            < 1.0
    );
}

#[test]
fn unwrapped_max_content_width_tracks_offscreen_and_evicted_wide_lines() {
    let mut lines: Vec<String> = (0..400).map(|i| format!("line {i:03}")).collect();
    let wide_line = "W".repeat(200);
    lines[350] = wide_line;
    let doc = lines.join("\n");
    let handle = CodeEditorHandle::from_str(&doc);
    let style = Style::new(Choices::default());
    let mut view: View<()> = code_editor(&handle)
        .word_wrap(false)
        .show_line_numbers(true)
        .into();
    view.in_style(&style);
    let mut root = Node::new(view);
    let mut typesetter = Typesetter::default();
    let width = 300.0;
    let height = 160.0;

    // Initial render at top: line 350 is off-screen, yet max_scroll_x must reflect it.
    let _ = render_editor_nodes(&mut root, &style, width, height, &mut typesetter, true);
    let initial_max_x = match &mut root.shown {
        crate::tree::Shown::CodeEditor(editor) => {
            editor
                .current_metrics(width, height, &mut typesetter)
                .max_scroll_x
        }
        _ => panic!("expected CodeEditor"),
    };
    assert!(
        initial_max_x > 800.0,
        "off-screen 200-char line must produce large max_scroll_x on initial paint, got {initial_max_x}"
    );

    // Scroll to line 350 to shape it, then scroll back through 300+ lines so it is evicted from cache.
    handle.scroll_to_line(350);
    let _ = render_editor_nodes(&mut root, &style, width, height, &mut typesetter, true);
    let shaped_max_x = match &mut root.shown {
        crate::tree::Shown::CodeEditor(editor) => {
            editor
                .current_metrics(width, height, &mut typesetter)
                .max_scroll_x
        }
        _ => panic!("expected CodeEditor"),
    };
    for line in (0..300).step_by(10) {
        handle.scroll_to_line(line);
        let _ = render_editor_nodes(&mut root, &style, width, height, &mut typesetter, true);
    }
    // Edit line 0 to bump buffer version after line 350 was evicted past MAX_SHAPED_LINES.
    handle.set_cursor(0, 0);
    handle.insert("a");
    let _ = render_editor_nodes(&mut root, &style, width, height, &mut typesetter, true);
    let after_evict_max_x = match &mut root.shown {
        crate::tree::Shown::CodeEditor(editor) => {
            editor
                .current_metrics(width, height, &mut typesetter)
                .max_scroll_x
        }
        _ => panic!("expected CodeEditor"),
    };
    assert!(
        (after_evict_max_x - shaped_max_x).abs() < 50.0 && after_evict_max_x > 800.0,
        "evicted wide line lost max_scroll_x after edit: shaped={shaped_max_x}, after={after_evict_max_x}"
    );
}

#[derive(Clone, Debug)]
enum ScrollHarnessMsg {
    Scrolled(f32, f32),
    Cursor(CodePos),
    ToggleWrap,
}

struct ScrollHarnessApp {
    handle: CodeEditorHandle,
    word_wrap: bool,
    scrolls: Vec<(f32, f32)>,
    cursors: Vec<CodePos>,
}

impl ScrollHarnessApp {
    fn new(handle: CodeEditorHandle, word_wrap: bool) -> Self {
        Self {
            handle,
            word_wrap,
            scrolls: Vec::new(),
            cursors: Vec::new(),
        }
    }
}

impl crate::surface::Component for ScrollHarnessApp {
    type Message = ScrollHarnessMsg;

    fn update(&mut self, msg: ScrollHarnessMsg) {
        match msg {
            ScrollHarnessMsg::Scrolled(x, y) => self.scrolls.push((x, y)),
            ScrollHarnessMsg::Cursor(pos) => self.cursors.push(pos),
            ScrollHarnessMsg::ToggleWrap => self.word_wrap = !self.word_wrap,
        }
    }

    fn view(&self, _: &crate::Context) -> Vec<crate::surface::Surface<ScrollHarnessMsg>> {
        vec![crate::surface::window(
            "editor",
            crate::surface::WindowOptions::default(),
            View::from(
                code_editor(&self.handle)
                    .word_wrap(self.word_wrap)
                    .show_line_numbers(true)
                    .on_scroll(ScrollHarnessMsg::Scrolled)
                    .on_cursor(ScrollHarnessMsg::Cursor),
            ),
        )]
    }
}

fn editor_bars(driver: &crate::testing::Driver<ScrollHarnessApp>) -> CodeEditorBars {
    match &driver.primary_root().shown {
        crate::tree::Shown::CodeEditor(editor) => editor.bars,
        _ => panic!("expected CodeEditor root"),
    }
}

fn assert_painted_scrollbar_widening(handle: &CodeEditorHandle, width: f32, height: f32) {
    let style = Style::new(Choices::default());
    let mut view: View<()> = code_editor(handle)
        .word_wrap(false)
        .show_line_numbers(true)
        .into();
    view.in_style(&style);
    let mut root = Node::new(view);
    let mut typesetter = Typesetter::default();
    let slim_nodes = render_editor_nodes(&mut root, &style, width, height, &mut typesetter, true);
    assert!(slim_nodes.iter().any(|n| matches!(
        n,
        NodeData::Rectangle(Rectangle { rect, .. })
            if (rect.width - crate::tree::BAR_SLIM).abs() < 0.5
                && rect.height >= crate::tree::BAR_SHORTEST
    )));
    if let crate::tree::Shown::CodeEditor(editor) = &mut root.shown {
        editor.set_bar_hover(true, true);
    }
    let wide_nodes = render_editor_nodes(&mut root, &style, width, height, &mut typesetter, true);
    assert!(wide_nodes.iter().any(|n| matches!(
        n,
        NodeData::Rectangle(Rectangle { rect, .. })
            if (rect.width - crate::tree::BAR_WIDE).abs() < 0.5
                && rect.height >= crate::tree::BAR_SHORTEST
    )));
    assert!(wide_nodes.iter().any(|n| matches!(
        n,
        NodeData::Rectangle(Rectangle { rect, .. })
            if (rect.height - crate::tree::BAR_WIDE).abs() < 0.5
                && rect.width >= crate::tree::BAR_SHORTEST
    )));
}

#[test]
fn code_editor_touch_pan_fling_and_touch_down_glide_cancellation() {
    use crate::testing::Driver;

    let doc = (0..120)
        .map(|i| format!("line {i:03} {}", "wide_content_".repeat(12)))
        .collect::<Vec<_>>()
        .join("\n");
    let handle = CodeEditorHandle::from_str(&doc);
    let app_handle = handle.clone();
    let mut driver = Driver::with_size(360.0, 220.0, move |_| {
        ScrollHarnessApp::new(app_handle, false)
    });
    let mut t = Instant::now();

    // Drag upward from y=180 to y=90 over 30ms to pan and impart upward fling velocity.
    driver.touch_down(1, 160.0, 180.0, t);
    for step in 1..=3 {
        t += Duration::from_millis(10);
        driver.touch_move(1, 160.0, 180.0 - step as f32 * 30.0, t);
    }
    let after_pan = handle.scroll_offset().1;
    assert!(
        after_pan > 40.0,
        "touch drag must pan CodeEditor vertically, got scroll_y={after_pan}"
    );
    assert!(driver.with(|app| !app.scrolls.is_empty()));

    // Release finger: DECELERATION fling continues scrolling across ticks.
    t += Duration::from_millis(5);
    driver.touch_up(1, t);
    t += Duration::from_millis(50);
    let _ = driver.tick_at(t);
    let mid_fling = handle.scroll_offset().1;
    assert!(
        mid_fling > after_pan + 10.0,
        "touch release must fling with momentum: pan={after_pan}, mid_fling={mid_fling}"
    );

    // Touch down mid-glide cancels the fling so further ticks do not advance scroll_y.
    driver.touch_down(2, 160.0, 120.0, t);
    let stopped_y = handle.scroll_offset().1;
    t += Duration::from_millis(100);
    let _ = driver.tick_at(t);
    assert!((handle.scroll_offset().1 - stopped_y).abs() < 0.01);
    driver.touch_up(2, t);

    // Horizontal touch pan and fling on unwrapped editor.
    t += Duration::from_millis(20);
    driver.touch_down(3, 260.0, 120.0, t);
    for step in 1..=3 {
        t += Duration::from_millis(10);
        driver.touch_move(3, 260.0 - step as f32 * 40.0, 120.0, t);
    }
    let after_h_pan = handle.scroll_offset().0;
    assert!(
        after_h_pan > 60.0,
        "horizontal touch drag must pan CodeEditor across, got scroll_x={after_h_pan}"
    );
    t += Duration::from_millis(5);
    driver.touch_up(3, t);
    t += Duration::from_millis(50);
    let _ = driver.tick_at(t);
    assert!(handle.scroll_offset().0 > after_h_pan + 10.0);
}

#[test]
fn code_editor_touch_fling_stops_at_lift_off_under_reduced_motion() {
    let doc = (0..120)
        .map(|i| format!("line {i:03} {}", "wide_content_".repeat(12)))
        .collect::<Vec<_>>()
        .join("\n");
    let handle = CodeEditorHandle::from_str(&doc);
    let style = Style::new(Choices::default());
    let mut root = drawn_in_style(
        code_editor::<()>(&handle).word_wrap(false),
        &style,
        360.0,
        220.0,
    );
    let mut fingers = Fingers::default();
    fingers.set_pace(crate::draw::Pace {
        speed: 1.0,
        reduced: true,
        ..crate::draw::Pace::default()
    });
    let finger = crate::view::Finger::Touch(1);
    let mut t = Instant::now();
    let mut told = Vec::new();
    let mut lifts = Vec::new();
    fingers.take(
        &mut root,
        &Input::Down {
            by: finger,
            x: 160.0,
            y: 180.0,
            keys: Modifiers::default(),
        },
        t,
        t,
        &mut told,
        &mut lifts,
    );
    for step in 1..=3 {
        t += Duration::from_millis(10);
        fingers.take(
            &mut root,
            &Input::Moved {
                by: finger,
                x: 160.0,
                y: 180.0 - step as f32 * 30.0,
            },
            t,
            t,
            &mut told,
            &mut lifts,
        );
    }
    let after_pan = handle.scroll_offset();
    assert!(after_pan.1 > 40.0, "touch pan moved editor: {after_pan:?}");
    t += Duration::from_millis(5);
    fingers.take(
        &mut root,
        &Input::Up { by: finger },
        t,
        t,
        &mut told,
        &mut lifts,
    );
    let wake = fingers.tick(&mut root, t + Duration::from_millis(50), &mut told);
    assert!(wake.is_none(), "reduced motion must not start a code fling");
    assert_eq!(handle.scroll_offset(), after_pan);
}

#[test]
fn code_editor_scrollbar_drag_track_click_widening_cursor_and_no_caret_corrupt() {
    use crate::testing::Driver;

    let doc = (0..120)
        .map(|i| format!("line {i:03} {}", "long_token_".repeat(16)))
        .collect::<Vec<_>>()
        .join("\n");
    let handle = CodeEditorHandle::from_str(&doc);
    let app_handle = handle.clone();
    let width = 360.0;
    let height = 220.0;
    let mut driver = Driver::with_size(width, height, move |_| {
        ScrollHarnessApp::new(app_handle, false)
    });

    let anchor = CodePos::new(1, 2);
    let focus_pos = CodePos::new(1, 9);
    handle.set_selection(anchor, focus_pos);
    driver.settle();

    // Cursor over line-number gutter is Default; over text area is Text.
    driver.pointer_move(10.0, 40.0);
    assert_eq!(driver.cursor(), Some(crate::Cursor::Default));
    driver.pointer_move(140.0, 40.0);
    assert_eq!(driver.cursor(), Some(crate::Cursor::Text));

    // Vertical scrollbar hover, thumb drag, and track click preserve caret & selection.
    let vbar_x = width - crate::tree::BAR_ROOM - 2.0;
    driver.pointer_move(vbar_x, 20.0);
    assert_eq!(driver.cursor(), Some(crate::Cursor::Default));
    assert!(editor_bars(&driver).v_wide() && !editor_bars(&driver).h_wide());

    driver.drag_pointer((vbar_x, 16.0), (vbar_x, 110.0));
    let dragged_y = handle.scroll_offset().1;
    assert!(dragged_y > 100.0);
    assert_eq!(handle.selection(), Some((anchor, focus_pos)));
    assert_eq!(handle.cursor(), focus_pos);

    driver.click_at(vbar_x, height - 16.0);
    assert!(handle.scroll_offset().1 > dragged_y + 100.0);
    assert_eq!(handle.selection(), Some((anchor, focus_pos)));

    // Horizontal scrollbar hover, thumb drag, and track click preserve caret & selection.
    let hbar_y = height - crate::tree::BAR_ROOM - 2.0;
    driver.pointer_move(90.0, hbar_y);
    assert_eq!(driver.cursor(), Some(crate::Cursor::Default));
    assert!(editor_bars(&driver).h_wide() && !editor_bars(&driver).v_wide());

    driver.drag_pointer((70.0, hbar_y), (180.0, hbar_y));
    let dragged_x = handle.scroll_offset().0;
    assert!(dragged_x > 80.0);
    assert_eq!(handle.selection(), Some((anchor, focus_pos)));

    driver.click_at(width - 40.0, hbar_y);
    assert!(handle.scroll_offset().0 > dragged_x + 50.0);
    assert_eq!(handle.selection(), Some((anchor, focus_pos)));
    assert!(driver.with(|app| !app.scrolls.is_empty()));

    // Leaving scrollbar restores slim thumbs.
    driver.pointer_move(140.0, 40.0);
    let rested = editor_bars(&driver);
    assert!(!rested.v_wide() && !rested.h_wide());
    assert_painted_scrollbar_widening(&handle, width, height);
}

#[test]
fn sync_viewport_clamp_emits_on_scroll_on_resize_and_wrap_toggle() {
    use crate::testing::Driver;

    let doc = (0..40)
        .map(|i| format!("line {i:02} {}", "abcdefghij".repeat(12)))
        .collect::<Vec<_>>()
        .join("\n");
    let handle = CodeEditorHandle::from_str(&doc);
    let app_handle = handle.clone();
    let mut driver = Driver::with_size(300.0, 200.0, move |_| {
        ScrollHarnessApp::new(app_handle, false)
    });

    // Scroll right and down inside unwrapped viewport.
    handle.set_scroll_offset(180.0, 400.0);
    driver.settle();
    let before_wrap = handle.scroll_offset();
    assert!(before_wrap.0 > 100.0 && before_wrap.1 > 100.0);

    // Toggle word_wrap on -> scroll_x clamps to 0.0 and on_scroll must report it.
    let count_before_wrap = driver.with(|app| app.scrolls.len());
    driver.send(ScrollHarnessMsg::ToggleWrap);
    assert!(handle.scroll_offset().0.abs() < f32::EPSILON);
    assert!(
        driver.with(|app| {
            app.scrolls.len() > count_before_wrap
                && app.scrolls.last().is_some_and(|&(x, _)| x.abs() < 0.01)
        }),
        "toggling word_wrap must emit on_scroll with clamped scroll_x=0"
    );

    // Resize tall enough to fit the entire document -> scroll_y clamps to 0.0 and on_scroll fires.
    let count_before_resize = driver.with(|app| app.scrolls.len());
    driver.resize(800.0, 3000.0);
    assert!(
        handle.scroll_offset().1.abs() < f32::EPSILON,
        "expected scroll_y clamped to 0.0 after tall resize, got {:?}",
        handle.scroll_offset()
    );
    assert!(
        driver.with(|app| {
            app.scrolls.len() > count_before_resize
                && app.scrolls.last().is_some_and(|&(_, y)| y.abs() < 0.01)
        }),
        "resizing taller must emit on_scroll with clamped scroll_y=0"
    );

    // Resize back narrow/short, scroll down, then shrink document -> on_scroll emits clamped offset.
    driver.resize(300.0, 200.0);
    handle.set_scroll_offset(0.0, 300.0);
    driver.settle();
    assert!(handle.scroll_offset().1 > 100.0);
    let count_before_shrink = driver.with(|app| app.scrolls.len());
    handle.mutate_buffer(|buf| {
        buf.select_all();
        buf.insert("one short line");
    });
    driver.settle();
    assert!(handle.scroll_offset().1.abs() < f32::EPSILON);
    assert!(
        driver.with(|app| {
            app.scrolls.len() > count_before_shrink
                && app.scrolls.last().is_some_and(|&(_, y)| y.abs() < 0.01)
        }),
        "shrinking document below scroll_y must emit on_scroll with clamped scroll_y=0"
    );
}

#[test]
fn gutter_digits_fast_path_matches_typesetter_glyphs_and_positions() {
    let doc = (0..10_005)
        .map(|i| format!("row {i}"))
        .collect::<Vec<_>>()
        .join("\n");
    let handle = CodeEditorHandle::from_str(&doc);
    let style = Style::new(Choices::default());
    let mut view: View<()> = code_editor(&handle)
        .word_wrap(false)
        .show_line_numbers(true)
        .into();
    view.in_style(&style);
    let mut root = Node::new(view);
    let mut typesetter = Typesetter::default();

    handle.set_cursor(10_002, 0);
    handle.scroll_to_line(9_998);
    let nodes = render_editor_nodes(&mut root, &style, 400.0, 140.0, &mut typesetter, true);

    let (gutter_w, line_h, font, digits) = match &mut root.shown {
        crate::tree::Shown::CodeEditor(editor) => {
            let m = editor.current_metrics(400.0, 140.0, &mut typesetter);
            let f = editor.layout.font().clone().tabular();
            let has_fast = editor.layout.gutter_digits(&mut typesetter).is_some();
            (m.gutter_width, m.line_height, f, has_fast)
        }
        _ => panic!("expected CodeEditor"),
    };
    assert!(digits, "monospace font should use cached GutterDigits");

    let mut gutter_glyphs: Vec<(u32, f32, f32)> = nodes
        .iter()
        .filter_map(|node| match node {
            NodeData::Text(t) => Some(t),
            _ => None,
        })
        .filter(|t| t.glyphs.iter().all(|g| t.origin.x + g.offset.x < gutter_w))
        .flat_map(|t| {
            t.glyphs
                .iter()
                .map(|g| (g.id, t.origin.x + g.offset.x, t.origin.y + g.offset.y))
        })
        .collect();
    assert_ne!(gutter_glyphs.len(), 0);

    // Compare emitted glyph IDs for 5-digit line "10003" (cursor line) against Typesetter::set.
    let expected = typesetter.set("10003", &font, None);
    let expected_ids: Vec<u32> = expected.runs[0].glyphs.iter().map(|g| g.id).collect();
    let rule_x = (gutter_w - 1.0).floor();
    let expected_x0 = (rule_x - layout::GUTTER_PAD_RIGHT - expected.width)
        .max(2.0)
        .floor();
    gutter_glyphs.sort_by(|a, b| a.2.total_cmp(&b.2).then_with(|| a.1.total_cmp(&b.1)));
    let matching_row: Vec<(u32, f32)> = gutter_glyphs
        .iter()
        .filter(|&&(id, x, _)| id == expected_ids[0] && (x - expected_x0).abs() <= 1.0)
        .map(|&(id, x, _)| (id, x))
        .collect();
    assert!(
        !matching_row.is_empty() && line_h > 0.0,
        "expected line 10003 first glyph at x~{expected_x0}, gutter_glyphs={gutter_glyphs:?}"
    );
}

#[test]
fn paint_match_highlights_handles_sorted_unsorted_reversed_and_multiline_matches() {
    let doc = (0..120)
        .map(|i| format!("line {i:03} alpha beta gamma"))
        .collect::<Vec<_>>()
        .join("\n");
    let style = Style::new(Choices::default());
    let mut typesetter = Typesetter::default();

    // Sorted list with a multi-line match starting before first_vis and spanning into view.
    let sorted_matches = vec![
        CodeMatch::new(CodePos::new(5, 0), CodePos::new(5, 4)),
        CodeMatch::new(CodePos::new(40, 5), CodePos::new(55, 10)),
        CodeMatch::new(CodePos::new(56, 9), CodePos::new(56, 14)),
        CodeMatch::new(CodePos::new(110, 0), CodePos::new(110, 4)),
    ];
    let handle_sorted = CodeEditorHandle::from_str(&doc);
    handle_sorted.scroll_to_line(52);
    let mut view_sorted: View<()> = code_editor(&handle_sorted)
        .word_wrap(false)
        .highlights(sorted_matches.clone(), Some(2))
        .into();
    view_sorted.in_style(&style);
    let mut root_sorted = Node::new(view_sorted);
    let nodes_sorted = render_editor_nodes(
        &mut root_sorted,
        &style,
        420.0,
        140.0,
        &mut typesetter,
        true,
    );

    // Unsorted + reversed equivalent match list must render the exact same highlight rectangles.
    let unsorted_matches = vec![
        CodeMatch::new(CodePos::new(110, 4), CodePos::new(110, 0)),
        CodeMatch::new(CodePos::new(56, 14), CodePos::new(56, 9)),
        CodeMatch::new(CodePos::new(55, 10), CodePos::new(40, 5)),
        CodeMatch::new(CodePos::new(5, 0), CodePos::new(5, 4)),
    ];
    let handle_unsorted = CodeEditorHandle::from_str(&doc);
    handle_unsorted.scroll_to_line(52);
    let mut view_unsorted: View<()> = code_editor(&handle_unsorted)
        .word_wrap(false)
        .highlights(unsorted_matches, Some(1))
        .into();
    view_unsorted.in_style(&style);
    let mut root_unsorted = Node::new(view_unsorted);
    let nodes_unsorted = render_editor_nodes(
        &mut root_unsorted,
        &style,
        420.0,
        140.0,
        &mut typesetter,
        true,
    );

    let highlight_rects = |nodes: &[NodeData]| -> Vec<([i32; 4], bool)> {
        let mut rects: Vec<_> = nodes
            .iter()
            .filter_map(|node| match node {
                NodeData::Rectangle(r) if (r.radii[0] - 2.0).abs() < 0.01 => Some((
                    [
                        r.rect.x.round() as i32,
                        r.rect.y.round() as i32,
                        r.rect.width.round() as i32,
                        r.rect.height.round() as i32,
                    ],
                    r.border.is_some(),
                )),
                _ => None,
            })
            .collect();
        rects.sort_unstable();
        rects
    };
    let sorted_rects = highlight_rects(&nodes_sorted);
    let unsorted_rects = highlight_rects(&nodes_unsorted);
    assert!(
        sorted_rects.len() >= 4,
        "expected multiline + single-line match rects, got {sorted_rects:?}"
    );
    assert_eq!(sorted_rects, unsorted_rects);
}

#[test]
fn wrapped_width_resize_rewraps_cached_lines_matching_fresh_render() {
    let doc = (0..40)
        .map(|i| {
            format!(
                "fn handler_{i:02}(width: f32, height: f32) -> f32 {{ (width + height) * 0.5 }}"
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    let handle = CodeEditorHandle::from_str(&doc);
    let style = Style::new(Choices::default());
    let mut view: View<()> = code_editor(&handle)
        .word_wrap(true)
        .show_line_numbers(true)
        .into();
    view.in_style(&style);
    let mut resized_root = Node::new(view);
    let mut typesetter = Typesetter::default();

    let _ = render_editor_nodes(
        &mut resized_root,
        &style,
        560.0,
        220.0,
        &mut typesetter,
        true,
    );
    for width in [420.0, 310.0, 220.0, 360.0, 520.0] {
        let resized_nodes = render_editor_nodes(
            &mut resized_root,
            &style,
            width,
            220.0,
            &mut typesetter,
            true,
        );
        let fresh_handle = CodeEditorHandle::from_str(&doc);
        let mut fresh_view: View<()> = code_editor(&fresh_handle)
            .word_wrap(true)
            .show_line_numbers(true)
            .into();
        fresh_view.in_style(&style);
        let mut fresh_root = Node::new(fresh_view);
        let fresh_nodes =
            render_editor_nodes(&mut fresh_root, &style, width, 220.0, &mut typesetter, true);
        assert_eq!(
            resized_nodes, fresh_nodes,
            "rewrapped cached lines at width {width} must match fresh render"
        );
    }
}

fn draw_editor_edits(
    root: &mut Node<()>,
    style: &Style,
    ids: &mut Ids,
    typesetter: &mut Typesetter,
) -> Vec<meridian_canvas::Edit> {
    let mut edits = Vec::new();
    let mut fonts = StubFonts;
    let mut pictures = StubPictures;
    let mut drawing = Drawing {
        typesetter,
        fonts: &mut fonts,
        pictures: &mut pictures,
        ids,
        edits: &mut edits,
        signals: [style.success.color, style.warning.color, style.error.color],
        foreground: style.dialog.foreground,
        ground: style.dialog.background,
        focus_ring: style.focus_ring(),
        selection: style.selection(),
        link: style.accent.color,
        default_link: style.accent.color,
        transition: None,
        recolor: None,
        parent_fade: None,
        held: false,
        hover_revealed: false,
        afresh: false,
        leaving: Leaving::Allowed,
        mode: crate::draw::DrawMode::default(),
        scale: 1.75,
        now: Instant::now(),
        blinks_until: None,
        surface: None,
    };
    let _ = drawing.node(root, None);
    edits
}

fn count_text_edits(edits: &[meridian_canvas::Edit]) -> usize {
    edits
        .iter()
        .filter(|e| {
            matches!(
                e,
                meridian_canvas::Edit::Node {
                    node: NodeData::Text(_),
                    ..
                }
            )
        })
        .count()
}

#[test]
fn smooth_scroll_within_visible_band_emits_only_scroll_translations_and_scrollbar() {
    let doc = (0..60)
        .map(|i| {
            format!(
                "line {i:02}: fn process_segment_{i:02}(input: &str, width: f32, height: f32) -> Option<usize> {{ let alpha = input.len() + {i}; Some(alpha * 2 + (width as usize) + (height as usize)) }} // wrapped comment text for smooth scroll"
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    let handle = CodeEditorHandle::from_str(&doc);
    let style = Style::new(Choices::default());
    let mut view: View<()> = code_editor(&handle)
        .word_wrap(true)
        .show_line_numbers(true)
        .into();
    view.in_style(&style);
    let mut root = Node::new(view);
    let mut typesetter = Typesetter::default();
    let mut ids = Ids::default();
    let place = Place {
        x: 0.0,
        y: 0.0,
        width: 640.0,
        height: 540.0,
    };
    root.allocate(place, &mut typesetter);
    root.touched.typing = true;
    let _ = draw_editor_edits(&mut root, &style, &mut ids, &mut typesetter);

    // Small scroll within the same visible line band emits zero text puts and zero destroys.
    let mut told = Vec::new();
    if let crate::tree::Shown::CodeEditor(editor) = &mut root.shown {
        editor.scroll_by_y(4.0, place, &mut told);
    }
    let small_edits = draw_editor_edits(&mut root, &style, &mut ids, &mut typesetter);
    let small_destroys = small_edits
        .iter()
        .filter(|e| matches!(e, meridian_canvas::Edit::Destroy(_)))
        .count();
    assert_eq!(
        count_text_edits(&small_edits),
        0,
        "scrolling within visible lines must not re-emit text nodes (edits={})",
        small_edits.len()
    );
    assert_eq!(
        small_destroys, 0,
        "scrolling within visible lines must not destroy cached line or caret nodes"
    );
    assert!(
        small_edits.len() <= 6,
        "expected only scroll group translations and scrollbar thumb, got {} edits",
        small_edits.len()
    );

    // Sustained smooth scroll across 60 wrapped lines keeps median edits minimal.
    let mut text_puts = Vec::new();
    let mut edit_counts = Vec::new();
    for _ in 0..60 {
        if let crate::tree::Shown::CodeEditor(editor) = &mut root.shown {
            editor.scroll_by_y(8.0, place, &mut told);
        }
        let edits = draw_editor_edits(&mut root, &style, &mut ids, &mut typesetter);
        text_puts.push(count_text_edits(&edits));
        edit_counts.push(edits.len());
    }
    text_puts.sort_unstable();
    edit_counts.sort_unstable();
    assert_eq!(
        text_puts[text_puts.len() / 2],
        0,
        "median frame during smooth scroll should emit zero text node updates"
    );
    assert!(
        edit_counts[edit_counts.len() / 2] <= 6,
        "median frame edit count should stay <= 6, got {}",
        edit_counts[edit_counts.len() / 2]
    );
}

#[test]
fn update_spec_reports_unchanged_look_for_identical_rebuild() {
    let handle = CodeEditorHandle::from_str("let x = 1;\nlet y = 2;");
    let style = Style::new(Choices::default());
    let build = |highlight_cur: bool| {
        let mut view: View<()> = code_editor(&handle)
            .word_wrap(true)
            .show_line_numbers(true)
            .highlight_current_line(highlight_cur)
            .into();
        view.in_style(&style);
        match view.kind {
            crate::view::Kind::CodeEditor(spec) => *spec,
            _ => panic!("expected CodeEditor"),
        }
    };
    let mut node = CodeEditorNode::new(build(true));
    assert_eq!(
        node.update_spec(build(true)),
        (false, false),
        "identical view rebuild during on_scroll must not mark look dirty"
    );
    assert_eq!(
        node.update_spec(build(false)),
        (false, true),
        "changing a visual option must mark look dirty"
    );
}

fn assert_editor_scroll_insets_for_wrap(word_wrap: bool) {
    let style = Style::new(Choices::default());
    let (top_inset, bottom_inset) = (44.0, 28.0);
    let (width, height) = (360.0, 240.0);
    let place = Place {
        x: 0.0,
        y: 0.0,
        width,
        height,
    };
    let mut text = String::new();
    for idx in 0..60 {
        if idx > 0 {
            text.push('\n');
        }
        if !word_wrap && idx == 0 {
            let _ = write!(text, "line-0-{}", "abcdefghij".repeat(12));
        } else {
            let _ = write!(text, "line-{idx}-content");
        }
    }
    let handle = CodeEditorHandle::from_str(&text);
    let mut view: View<()> = code_editor(&handle)
        .word_wrap(word_wrap)
        .show_line_numbers(true)
        .scroll_insets(top_inset, bottom_inset)
        .into();
    view.in_style(&style);
    let mut root = Node::new(view);
    let mut typesetter = Typesetter::default();
    let nodes = render_editor_nodes(&mut root, &style, width, height, &mut typesetter, true);

    let crate::tree::Shown::CodeEditor(editor) = &mut root.shown else {
        panic!("expected CodeEditor");
    };
    let metrics = editor.sync_viewport(width, height, true, &mut typesetter);
    let line_h = metrics.line_height;
    let expected_line0_y = layout::PAD_Y + top_inset;

    let ((_, line0_y, _), text_x) =
        editor.pos_local_geometry(CodePos::new(0, 0), width, height, &mut typesetter);
    assert!(
        (line0_y - expected_line0_y).abs() < 0.5,
        "wrap={word_wrap}: line 0 must start at {expected_line0_y}, got {line0_y}"
    );
    if !word_wrap {
        let expected_total = layout::PAD_Y * 2.0 + top_inset + bottom_inset + 60.0 * line_h;
        assert!(
            (metrics.total_height - expected_total).abs() < 0.5,
            "unwrapped total_height must include top+bottom insets ({expected_total}), got {}",
            metrics.total_height
        );
    }

    editor.handle_pointer_press(
        (text_x + 4.0, expected_line0_y + line_h * 0.5),
        place,
        1,
        false,
        &mut typesetter,
    );
    assert_eq!(handle.cursor().line, 0, "wrap={word_wrap}: click on line 0");
    editor.handle_pointer_press(
        (text_x + 4.0, expected_line0_y + line_h * 2.5),
        place,
        1,
        false,
        &mut typesetter,
    );
    assert_eq!(
        handle.cursor().line,
        2,
        "wrap={word_wrap}: click on line 2 must account for top_inset"
    );

    assert!(editor.set_scroll_xy((0.0, line_h * 2.0), place, &mut Vec::new()));
    let ((_, line2_y, _), _) =
        editor.pos_local_geometry(CodePos::new(2, 0), width, height, &mut typesetter);
    assert!((line2_y - expected_line0_y).abs() < 0.5);
    editor.handle_pointer_press(
        (text_x + 4.0, expected_line0_y + line_h * 0.5),
        place,
        1,
        false,
        &mut typesetter,
    );
    assert_eq!(handle.cursor().line, 2);

    assert_editor_inset_reveal_and_scrollbars(
        editor,
        &handle,
        &nodes,
        place,
        (top_inset, bottom_inset, word_wrap),
        &mut typesetter,
    );
}

fn assert_editor_inset_reveal_and_scrollbars(
    editor: &mut CodeEditorNode<()>,
    handle: &CodeEditorHandle,
    nodes: &[NodeData],
    place: Place,
    (top_inset, bottom_inset, word_wrap): (f32, f32, bool),
    typesetter: &mut Typesetter,
) {
    let (width, height) = (place.width, place.height);
    let expected_line0_y = layout::PAD_Y + top_inset;

    handle.scroll_to_line(10);
    let _ = editor.sync_viewport(width, height, true, typesetter);
    let ((_, line10_y, _), _) =
        editor.pos_local_geometry(CodePos::new(10, 0), width, height, typesetter);
    assert!((line10_y - expected_line0_y).abs() < 0.5);

    handle.set_cursor(50, 0);
    let _ = editor.sync_viewport(width, height, true, typesetter);
    let ((_, c50_y, c50_h), _) =
        editor.pos_local_geometry(CodePos::new(50, 0), width, height, typesetter);
    assert!(
        c50_y + c50_h <= height - bottom_inset - layout::PAD_Y + 0.5,
        "wrap={word_wrap}: revealed bottom caret ({c50_y} + {c50_h}) must clear bottom_inset ({bottom_inset})"
    );

    handle.set_cursor(3, 0);
    let _ = editor.sync_viewport(width, height, true, typesetter);
    let ((_, c3_y, _), _) =
        editor.pos_local_geometry(CodePos::new(3, 0), width, height, typesetter);
    assert!(
        c3_y >= expected_line0_y - 0.5,
        "wrap={word_wrap}: revealed top caret ({c3_y}) must clear top_inset ({expected_line0_y})"
    );

    let vbar = editor
        .scrollbar_track(place, crate::view::Axis::Down)
        .expect("vertical scrollbar track");
    assert!((vbar.track_start - (top_inset + crate::tree::BAR_ROOM)).abs() < 0.5);
    assert!(
        vbar.track_start + vbar.track_len <= height - bottom_inset - crate::tree::BAR_ROOM + 0.5
    );
    assert!(
        editor
            .scrollbar_at(place, (width - 2.0, top_inset * 0.5))
            .is_none(),
        "wrap={word_wrap}: clicks inside top_inset must not hit vertical scrollbar"
    );

    if !word_wrap {
        let hbar_rect = nodes
            .iter()
            .find_map(|node| match node {
                NodeData::Rectangle(Rectangle { rect, .. })
                    if (rect.height - crate::tree::BAR_SLIM).abs() < 0.5
                        && rect.width >= crate::tree::BAR_SHORTEST =>
                {
                    Some(*rect)
                }
                _ => None,
            })
            .expect("unwrapped horizontal scrollbar rect");
        let expected_hbar_y = height - bottom_inset - crate::tree::BAR_ROOM - crate::tree::BAR_SLIM;
        assert!(
            (hbar_rect.y - expected_hbar_y).abs() < 0.5,
            "horizontal scrollbar y must clear bottom_inset ({expected_hbar_y}), got {}",
            hbar_rect.y
        );
    }
}

#[test]
fn code_editor_scroll_insets_offsets_lines_gutter_hit_testing_reveal_and_scrollbars() {
    for word_wrap in [false, true] {
        assert_editor_scroll_insets_for_wrap(word_wrap);
    }
}
