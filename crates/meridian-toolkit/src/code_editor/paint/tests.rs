use std::{cell::Cell, time::Instant};

use meridian_canvas::{Edit, FontId, NodeData};
use meridian_style::{Choices, Style};
use meridian_text::{FontData, Typesetter};

use crate::{
    code_editor::{CodeEditorHandle, code_editor},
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
