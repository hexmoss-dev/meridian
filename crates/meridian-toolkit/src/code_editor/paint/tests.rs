use std::{cell::Cell, time::Instant};

use meridian_canvas::{Edit, FontId, NodeData};
use meridian_style::{Choices, Style};
use meridian_text::{FontData, Typesetter};

use super::{LineMatch, VisibleMatches};
use crate::{
    code_editor::{
        CodeEditorHandle, MatchIndex,
        buffer::{CodeBuffer, CodeMatch, CodePos},
        code_editor,
    },
    draw::{DrawMode, Drawing, Fonts, Ids, Leaving, Pictures},
    tree::{Node, Place},
    view::View,
};

struct GenerationalFonts {
    next_id: Cell<u32>,
    calls: Cell<usize>,
}

impl Fonts for GenerationalFonts {
    fn font(&mut self, _: &mut Typesetter, _: &FontData, _: &[i16]) -> Option<FontId> {
        self.calls.set(self.calls.get() + 1);
        Some(FontId(self.next_id.get()))
    }
}

struct EmptyPictures;

impl Pictures for EmptyPictures {
    fn picture(
        &mut self,
        _: &std::path::Path,
        _: (f32, f32),
        _: bool,
    ) -> Option<(meridian_canvas::ImageId, (u32, u32))> {
        None
    }
}

fn draw_code_editor(
    root: &mut Node<()>,
    style: &Style,
    ids: &mut Ids,
    typesetter: &mut Typesetter,
    fonts: &mut GenerationalFonts,
    afresh: bool,
) -> Vec<Edit> {
    let mut edits = Vec::new();
    let mut pictures = EmptyPictures;
    let mut drawing = Drawing {
        typesetter,
        fonts,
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
        afresh,
        leaving: Leaving::Allowed,
        mode: DrawMode::default(),
        scale: 1.0,
        now: Instant::now(),
        blinks_until: None,
        surface: None,
    };
    let _ = drawing.node(root, None);
    edits
}

fn text_edits(edits: &[Edit]) -> Vec<&meridian_canvas::Text> {
    edits
        .iter()
        .filter_map(|edit| match edit {
            Edit::Node {
                node: NodeData::Text(text),
                ..
            } => Some(text),
            _ => None,
        })
        .collect()
}

fn editor_view(
    handle: &CodeEditorHandle,
    line_numbers: bool,
    family: Option<&str>,
    style: &Style,
) -> View<()> {
    let mut view: View<()> = code_editor(handle)
        .show_line_numbers(line_numbers)
        .font_family(family.map(ToOwned::to_owned))
        .into();
    view.in_style(style);
    view
}

#[test]
fn swapping_handle_on_reused_node_invalidates_cached_line_paint_key() {
    let handle_a = CodeEditorHandle::from_str("alpha line zero\nalpha line one");
    let handle_b = CodeEditorHandle::from_str("beta! line zero\nbeta! line one");
    let style = Style::new(Choices::default());
    let (mut typesetter, mut ids) = (Typesetter::default(), Ids::default());
    let mut fonts = GenerationalFonts {
        next_id: Cell::new(1),
        calls: Cell::new(0),
    };
    let place = Place {
        x: 0.0,
        y: 0.0,
        width: 400.0,
        height: 200.0,
    };

    let mut root = Node::new(editor_view(&handle_a, false, None, &style));
    root.allocate(place, &mut typesetter);
    let initial = draw_code_editor(
        &mut root,
        &style,
        &mut ids,
        &mut typesetter,
        &mut fonts,
        false,
    );
    assert_ne!(text_edits(&initial).len(), 0);

    let mut gone = Vec::new();
    root.update(editor_view(&handle_b, false, None, &style), &mut gone);
    root.allocate(place, &mut typesetter);
    let swapped = draw_code_editor(
        &mut root,
        &style,
        &mut ids,
        &mut typesetter,
        &mut fonts,
        false,
    );
    assert!(
        text_edits(&swapped).len() >= 2,
        "swapping handle must re-emit visible lines, got {} text edits",
        text_edits(&swapped).len()
    );
}

#[test]
fn font_change_retypeset_and_afresh_invalidate_cached_lines_and_gutter() {
    let handle = CodeEditorHandle::from_str("fn demo() {}\nlet value = 42;");
    let style = Style::new(Choices::default());
    let (mut typesetter, mut ids) = (Typesetter::default(), Ids::default());
    let mut fonts = GenerationalFonts {
        next_id: Cell::new(1),
        calls: Cell::new(0),
    };
    let place = Place {
        x: 0.0,
        y: 0.0,
        width: 400.0,
        height: 200.0,
    };

    let mut root = Node::new(editor_view(&handle, true, None, &style));
    root.allocate(place, &mut typesetter);
    let _ = draw_code_editor(
        &mut root,
        &style,
        &mut ids,
        &mut typesetter,
        &mut fonts,
        false,
    );

    fonts.next_id.set(2);
    let mut gone = Vec::new();
    root.update(
        editor_view(&handle, true, Some("monospace"), &style),
        &mut gone,
    );
    root.allocate(place, &mut typesetter);
    let after_font = draw_code_editor(
        &mut root,
        &style,
        &mut ids,
        &mut typesetter,
        &mut fonts,
        false,
    );
    let font_texts = text_edits(&after_font);
    assert!(
        font_texts.len() >= 4 && font_texts.iter().all(|t| t.font == FontId(2)),
        "font_family change must re-emit text and gutter lines (got {})",
        font_texts.len()
    );

    fonts.next_id.set(3);
    root.retypeset();
    root.allocate(place, &mut typesetter);
    let after_retypeset = draw_code_editor(
        &mut root,
        &style,
        &mut ids,
        &mut typesetter,
        &mut fonts,
        false,
    );
    let retypeset_texts = text_edits(&after_retypeset);
    assert!(
        retypeset_texts.len() >= 4 && retypeset_texts.iter().all(|t| t.font == FontId(3)),
        "retypeset() must re-emit text and gutter lines (got {})",
        retypeset_texts.len()
    );

    let calls_before = fonts.calls.get();
    let _ = draw_code_editor(
        &mut root,
        &style,
        &mut ids,
        &mut typesetter,
        &mut fonts,
        true,
    );
    assert!(
        fonts.calls.get() > calls_before,
        "drawing.afresh must re-evaluate cached editor line builders"
    );
}

fn synthetic_tops(range: std::ops::RangeInclusive<usize>) -> Vec<(usize, f32, f32)> {
    range.map(|line| (line, line as f32 * 20.0, 20.0)).collect()
}

fn make_buffer(lines: usize) -> CodeBuffer {
    let text = (0..lines)
        .map(|i| format!("line {i:03} alpha beta gamma"))
        .collect::<Vec<_>>()
        .join("\n");
    CodeBuffer::from_str(&text)
}

fn sample_matches() -> Vec<CodeMatch> {
    vec![
        CodeMatch::new(CodePos::new(2, 0), CodePos::new(2, 4)),
        CodeMatch::new(CodePos::new(8, 5), CodePos::new(11, 7)),
        CodeMatch::new(CodePos::new(12, 9), CodePos::new(12, 14)),
        CodeMatch::new(CodePos::new(12, 15), CodePos::new(12, 19)),
        CodeMatch::new(CodePos::new(14, 10), CodePos::new(18, 4)),
        CodeMatch::new(CodePos::new(30, 0), CodePos::new(30, 4)),
    ]
}

#[test]
fn visible_matches_single_line_multiline_and_active_spans() {
    let buffer = make_buffer(40);
    let line_len = buffer.line(0).map_or(0, str::len);
    let matches = sample_matches();
    let sorted_index = MatchIndex {
        sorted: true,
        max_line_span: 4,
    };
    let tops = synthetic_tops(10..=15);

    let mut visible = VisibleMatches::default();
    visible.collect(&matches, sorted_index, Some(3), &tops, &buffer);

    assert_eq!(visible.for_line(9), &[]);
    assert_eq!(
        visible.for_line(10),
        &[LineMatch {
            start_col: 0,
            end_col: line_len,
            active: false,
        }]
    );
    assert_eq!(
        visible.for_line(11),
        &[LineMatch {
            start_col: 0,
            end_col: 7,
            active: false,
        }]
    );
    assert_eq!(
        visible.for_line(12),
        &[
            LineMatch {
                start_col: 9,
                end_col: 14,
                active: false,
            },
            LineMatch {
                start_col: 15,
                end_col: 19,
                active: true,
            },
        ]
    );
    assert_eq!(visible.for_line(13), &[]);
    assert_eq!(
        visible.for_line(14),
        &[LineMatch {
            start_col: 10,
            end_col: line_len,
            active: false,
        }]
    );
    assert_eq!(
        visible.for_line(15),
        &[LineMatch {
            start_col: 0,
            end_col: line_len,
            active: false,
        }]
    );
    assert_eq!(visible.for_line(16), &[]);

    visible.collect(&matches, sorted_index, Some(4), &tops, &buffer);
    assert_eq!(
        visible.for_line(14),
        &[LineMatch {
            start_col: 10,
            end_col: line_len,
            active: true,
        }]
    );
    assert_eq!(
        visible.for_line(15),
        &[LineMatch {
            start_col: 0,
            end_col: line_len,
            active: true,
        }]
    );
}

#[test]
fn visible_matches_unsorted_and_reversed_matches_sorted_spans() {
    let buffer = make_buffer(40);
    let matches = sample_matches();
    let tops = synthetic_tops(10..=15);

    let mut from_sorted = VisibleMatches::default();
    from_sorted.collect(
        &matches,
        MatchIndex {
            sorted: true,
            max_line_span: 4,
        },
        Some(4),
        &tops,
        &buffer,
    );

    let unsorted = vec![
        CodeMatch::new(CodePos::new(30, 4), CodePos::new(30, 0)),
        CodeMatch::new(CodePos::new(18, 4), CodePos::new(14, 10)),
        CodeMatch::new(CodePos::new(12, 9), CodePos::new(12, 14)),
        CodeMatch::new(CodePos::new(12, 19), CodePos::new(12, 15)),
        CodeMatch::new(CodePos::new(11, 7), CodePos::new(8, 5)),
        CodeMatch::new(CodePos::new(2, 0), CodePos::new(2, 4)),
    ];
    let mut from_unsorted = VisibleMatches::default();
    from_unsorted.collect(
        &unsorted,
        MatchIndex {
            sorted: false,
            max_line_span: 0,
        },
        Some(1),
        &tops,
        &buffer,
    );
    for line in 9..=16 {
        assert_eq!(
            from_unsorted.for_line(line),
            from_sorted.for_line(line),
            "line {line}"
        );
    }
}

#[test]
fn visible_matches_reuses_backing_storage_across_repaints_and_scrolls() {
    let buffer = make_buffer(80);
    let matches: Vec<CodeMatch> = (0..80)
        .map(|line| CodeMatch::new(CodePos::new(line, 9), CodePos::new(line, 14)))
        .collect();
    let index = MatchIndex {
        sorted: true,
        max_line_span: 0,
    };

    let mut visible = VisibleMatches::default();
    let tops_a = synthetic_tops(10..=29);
    visible.collect(&matches, index, Some(15), &tops_a, &buffer);

    let initial_layout = visible.storage_layout();

    for start in [10_usize, 10, 25, 45, 60] {
        let tops = synthetic_tops(start..=(start + 19));
        visible.collect(&matches, index, Some(start + 2), &tops, &buffer);
        assert_eq!(visible.storage_layout(), initial_layout);
        assert_eq!(
            visible.for_line(start + 2),
            &[LineMatch {
                start_col: 9,
                end_col: 14,
                active: true,
            }]
        );
        assert_eq!(visible.for_line(start.saturating_sub(1)), &[]);
    }

    // Viewport with zero overlapping matches clears lookup results cleanly.
    let far_matches = vec![CodeMatch::new(CodePos::new(0, 0), CodePos::new(0, 4))];
    visible.collect(
        &far_matches,
        index,
        Some(0),
        &synthetic_tops(20..=39),
        &buffer,
    );
    for line in 20..=39 {
        assert_eq!(visible.for_line(line), &[]);
    }
}

#[test]
fn send_code_editor_reuses_visible_matches_and_updates_active_match_outline() {
    let doc = (0..30)
        .map(|i| format!("line {i:02} alpha beta"))
        .collect::<Vec<_>>()
        .join("\n");
    let handle = CodeEditorHandle::from_str(&doc);
    let matches = vec![
        CodeMatch::new(CodePos::new(1, 8), CodePos::new(1, 13)),
        CodeMatch::new(CodePos::new(2, 8), CodePos::new(2, 13)),
    ];
    let style = Style::new(Choices::default());
    let (mut typesetter, mut ids) = (Typesetter::default(), Ids::default());
    let mut fonts = GenerationalFonts {
        next_id: Cell::new(1),
        calls: Cell::new(0),
    };
    let place = Place {
        x: 0.0,
        y: 0.0,
        width: 400.0,
        height: 200.0,
    };

    let make_view = |active: Option<usize>| {
        let mut view: View<()> = code_editor(&handle)
            .word_wrap(false)
            .highlights(matches.clone(), active)
            .into();
        view.in_style(&style);
        view
    };
    let active_match_borders = |edits: &[Edit]| -> usize {
        edits
            .iter()
            .filter(|edit| {
                matches!(
                    edit,
                    Edit::Node {
                        node: NodeData::Rectangle(r),
                        ..
                    } if (r.radii[0] - 2.0).abs() < 0.01 && r.border.is_some()
                )
            })
            .count()
    };

    let mut root = Node::new(make_view(Some(0)));
    root.allocate(place, &mut typesetter);
    let first = draw_code_editor(
        &mut root,
        &style,
        &mut ids,
        &mut typesetter,
        &mut fonts,
        false,
    );
    assert_eq!(active_match_borders(&first), 1);

    // Steady-state repaint (cursor blink) emits zero line re-builds.
    let second = draw_code_editor(
        &mut root,
        &style,
        &mut ids,
        &mut typesetter,
        &mut fonts,
        false,
    );
    assert_eq!(active_match_borders(&second), 0);

    // Switching active match re-emits the newly active highlight outline.
    let mut gone = Vec::new();
    root.update(make_view(Some(1)), &mut gone);
    root.allocate(place, &mut typesetter);
    let switched = draw_code_editor(
        &mut root,
        &style,
        &mut ids,
        &mut typesetter,
        &mut fonts,
        false,
    );
    assert_eq!(active_match_borders(&switched), 1);
}

fn paint_snapshot_nodes(
    root: &mut Node<()>,
    style: &Style,
    place: Place,
    (ids, typesetter, fonts): (&mut Ids, &mut Typesetter, &mut GenerationalFonts),
) -> Vec<NodeData> {
    let mut snap_edits = Vec::new();
    let mut pictures = EmptyPictures;
    let mut drawing = Drawing {
        typesetter,
        fonts,
        pictures: &mut pictures,
        ids,
        edits: &mut snap_edits,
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
        mode: DrawMode::default(),
        scale: 1.0,
        now: Instant::now(),
        blinks_until: None,
        surface: None,
    };
    let crate::tree::Shown::CodeEditor(editor) = &mut root.shown else {
        panic!("expected CodeEditor");
    };
    super::paint_code_editor(&mut drawing, editor, false, place)
}

fn assert_gutter_span_at(
    root: &mut Node<()>,
    edits: &[Edit],
    style: &Style,
    place: Place,
    (top_inset, scroll_y): (f32, f32),
    ctx: (&mut Ids, &mut Typesetter, &mut GenerationalFonts),
) {
    let expected_y = (top_inset - scroll_y).max(0.0);
    let expected_h = (place.height - expected_y).max(0.0);
    let (fill, rule) = root
        .sent
        .code_editor
        .as_deref()
        .and_then(super::SentCodeEditor::gutter_rects)
        .expect("sent gutter rects");
    assert!(
        (fill.y - expected_y).abs() < 0.01 && (fill.height - expected_h).abs() < 0.01,
        "scroll_y={scroll_y}: live gutter_fill {fill:?}, expected y={expected_y} h={expected_h}"
    );
    assert!(
        (rule.y - expected_y).abs() < 0.01 && (rule.height - expected_h).abs() < 0.01,
        "scroll_y={scroll_y}: live gutter_rule {rule:?}, expected y={expected_y} h={expected_h}"
    );
    let clip_rect = edits
        .iter()
        .find_map(|edit| match edit {
            Edit::Node {
                node: NodeData::Group(group),
                ..
            } => group.clip.and_then(|clip| {
                (clip.rect.x.abs() < 0.01 && (clip.rect.width - fill.width).abs() < 0.01)
                    .then_some(clip.rect)
            }),
            _ => None,
        })
        .expect("gutter clip edit");
    assert!(
        (clip_rect.y - expected_y).abs() < 0.01 && (clip_rect.height - expected_h).abs() < 0.01,
        "scroll_y={scroll_y}: live gutter_clip {clip_rect:?}, expected y={expected_y} h={expected_h}"
    );

    let nodes = paint_snapshot_nodes(root, style, place, ctx);
    let snap_fill = nodes
        .iter()
        .find_map(|node| match node {
            NodeData::Rectangle(r)
                if r.rect.x.abs() < 0.01 && (r.rect.width - fill.width).abs() < 0.01 =>
            {
                Some(r.rect)
            }
            _ => None,
        })
        .expect("snapshot gutter fill");
    let snap_rule = nodes
        .iter()
        .find_map(|node| match node {
            NodeData::Rectangle(r)
                if (r.rect.x - rule.x).abs() < 0.01 && (r.rect.width - 1.0).abs() < 0.01 =>
            {
                Some(r.rect)
            }
            _ => None,
        })
        .expect("snapshot gutter rule");
    assert!(
        (snap_fill.y - expected_y).abs() < 0.01 && (snap_fill.height - expected_h).abs() < 0.01,
        "scroll_y={scroll_y}: snapshot gutter_fill {snap_fill:?}"
    );
    assert!(
        (snap_rule.y - expected_y).abs() < 0.01 && (snap_rule.height - expected_h).abs() < 0.01,
        "scroll_y={scroll_y}: snapshot gutter_rule {snap_rule:?}"
    );
}

struct GutterDriverHost {
    handle: CodeEditorHandle,
    top_inset: f32,
}

impl crate::app::Component for GutterDriverHost {
    type Message = ();

    fn update(&mut self, (): ()) {}

    fn view(&self, _: &crate::app::Context) -> Vec<crate::surface::Surface<()>> {
        use crate::Widget;

        vec![crate::surface::window(
            "main",
            crate::surface::WindowOptions::default(),
            code_editor(&self.handle)
                .show_line_numbers(true)
                .word_wrap(false)
                .scroll_insets(self.top_inset, 0.0)
                .key("editor"),
        )]
    }
}

#[test]
fn code_editor_gutter_respects_top_inset_and_slides_up_with_scroll() {
    const TOP_INSET: f32 = 52.0;
    const WIDTH: f32 = 400.0;
    const HEIGHT: f32 = 240.0;

    let doc = (0..40)
        .map(|i| format!("line {i:02} alpha beta"))
        .collect::<Vec<_>>()
        .join("\n");
    let handle = CodeEditorHandle::from_str(&doc);
    let style = Style::new(Choices::default());
    let (mut typesetter, mut ids) = (Typesetter::default(), Ids::default());
    let mut fonts = GenerationalFonts {
        next_id: Cell::new(1),
        calls: Cell::new(0),
    };
    let place = Place {
        x: 0.0,
        y: 0.0,
        width: WIDTH,
        height: HEIGHT,
    };

    let mut view: View<()> = code_editor(&handle)
        .show_line_numbers(true)
        .word_wrap(false)
        .scroll_insets(TOP_INSET, 0.0)
        .into();
    view.in_style(&style);
    let mut root = Node::new(view);
    root.allocate(place, &mut typesetter);

    for scroll_y in [0.0_f32, 20.0, 60.0] {
        handle.set_scroll_offset(0.0, scroll_y);
        let edits = draw_code_editor(
            &mut root,
            &style,
            &mut ids,
            &mut typesetter,
            &mut fonts,
            true,
        );
        assert_gutter_span_at(
            &mut root,
            &edits,
            &style,
            place,
            (TOP_INSET, scroll_y),
            (&mut ids, &mut typesetter, &mut fonts),
        );
    }

    let driver_handle = CodeEditorHandle::from_str(&doc);
    let mut driver = crate::testing::Driver::with_size(WIDTH, HEIGHT, move |_| GutterDriverHost {
        handle: driver_handle,
        top_inset: TOP_INSET,
    });
    let (rest_fill, rest_rule) = driver
        .drawn_code_editor_gutter_of_key("editor")
        .expect("driver gutter at rest");
    assert!((rest_fill.y - TOP_INSET).abs() < 0.01 && (rest_rule.y - TOP_INSET).abs() < 0.01);
    assert!((rest_fill.height - (HEIGHT - TOP_INSET)).abs() < 0.01);

    driver.scroll(20.0);
    let (mid_fill, mid_rule) = driver
        .drawn_code_editor_gutter_of_key("editor")
        .expect("driver gutter scrolled 20");
    assert!((mid_fill.y - (TOP_INSET - 20.0)).abs() < 0.01);
    assert!((mid_rule.y - (TOP_INSET - 20.0)).abs() < 0.01);

    driver.scroll(40.0);
    let (top_fill, top_rule) = driver
        .drawn_code_editor_gutter_of_key("editor")
        .expect("driver gutter scrolled 60");
    assert!(top_fill.y.abs() < 0.01 && top_rule.y.abs() < 0.01);
    assert!((top_fill.height - HEIGHT).abs() < 0.01);
}
