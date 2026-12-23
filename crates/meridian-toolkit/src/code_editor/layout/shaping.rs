//! Single-line text shaping, tab/preedit column mapping, syntax span mapping,
//! and tabular gutter digit caching for [`super::LineLayoutCache`].

use std::{borrow::Cow, ops::Range};

use meridian_text::{Editable, Font, StyleSpan, Typesetter, Weight};

use crate::{
    code_editor::highlight::CodeSpan,
    draw::{PaintedRun, PaintedUnderline, prepare_painted_spans},
    entry::Preedit,
    view::{Paint, TextSpan},
};

#[derive(Default)]
pub(super) enum CachedGutterDigits {
    #[default]
    Unchecked,
    Ready(GutterDigits),
    Unsupported,
}

pub(crate) struct GutterDigits {
    pub(crate) font: meridian_text::FontData,
    pub(crate) coords: Vec<i16>,
    pub(crate) size: f32,
    pub(crate) skew: f32,
    pub(crate) embolden: bool,
    pub(crate) height: f32,
    pub(crate) digit_advance: f32,
    pub(crate) glyph_ids: [u32; 10],
    pub(crate) glyph_y: [f32; 10],
}

pub(crate) struct ShapedLine {
    pub(super) line_version: u64,
    pub(super) highlight_scope: (usize, u64, u64, bool),
    pub(super) tab_width: usize,
    pub(super) preedit_hash: u64,
    pub(super) wrap_width_bits: Option<u32>,
    color_spans: Vec<TextSpan>,
    pub(crate) editable: Editable,
    raw_to_disp: Option<Vec<usize>>,
    disp_to_raw: Option<Vec<usize>>,
    pub(crate) preedit_display: Option<Range<usize>>,
    pub(crate) painted_runs: Vec<PaintedRun>,
    pub(crate) painted_underlines: Vec<PaintedUnderline>,
}

impl ShapedLine {
    pub(super) fn rewrap(&mut self, wrap_width: Option<f32>) {
        let bits = wrap_width.map(f32::to_bits);
        if self.wrap_width_bits == bits {
            return;
        }
        if self.editable.rewrap(wrap_width) {
            let (painted_runs, painted_underlines) = self.editable.single_set().map_or_else(
                || (Vec::new(), Vec::new()),
                |set| prepare_painted_spans(set, &self.color_spans),
            );
            self.painted_runs = painted_runs;
            self.painted_underlines = painted_underlines;
        }
        self.wrap_width_bits = bits;
    }

    pub(crate) fn raw_to_display(&self, raw_col: usize) -> usize {
        match &self.raw_to_disp {
            Some(map) => map[raw_col.min(map.len() - 1)],
            None => raw_col,
        }
    }

    pub(crate) fn display_to_raw(&self, disp_col: usize) -> usize {
        match &self.disp_to_raw {
            Some(map) => map[disp_col.min(map.len() - 1)],
            None => disp_col,
        }
    }

    pub(crate) fn preedit_hash(&self) -> u64 {
        self.preedit_hash
    }

    pub(crate) fn boxes_for_raw(&self, raw_start: usize, raw_end: usize) -> Vec<[f32; 4]> {
        let start = self.raw_to_display(raw_start);
        let end = self.raw_to_display(raw_end);
        if start >= end {
            return Vec::new();
        }
        self.editable.boxes(start..end)
    }
}

pub(crate) fn build_editor_font(family: Option<&str>, points: f32) -> Font {
    let clamped = if points.is_finite() {
        points.clamp(6.0, 72.0)
    } else {
        11.0
    };
    let clean_family = family.map(str::trim).filter(|name| !name.is_empty());
    match clean_family {
        Some(name) => Font::MONOSPACE
            .family(&format!("{name}, monospace"))
            .size(clamped),
        None => Font::MONOSPACE.size(clamped),
    }
}

pub(super) fn build_gutter_digits(
    font: &Font,
    typesetter: &mut Typesetter,
) -> Option<GutterDigits> {
    let num_font = font.clone().tabular();
    let set = typesetter.set("0123456789", &num_font, None);
    if set.runs.len() != 1 {
        return None;
    }
    let run = &set.runs[0];
    if run.glyphs.len() != 10 {
        return None;
    }
    let digit_advance = set.width / 10.0;
    if digit_advance <= 0.0 {
        return None;
    }
    let mut glyph_ids = [0_u32; 10];
    let mut glyph_y = [0.0_f32; 10];
    for (idx, glyph) in run.glyphs.iter().enumerate() {
        if glyph.start != idx || glyph.end != idx + 1 {
            return None;
        }
        if (glyph.x - idx as f32 * digit_advance).abs() > 0.1 {
            return None;
        }
        glyph_ids[idx] = glyph.id;
        glyph_y[idx] = glyph.y;
    }
    let pair = typesetter.set("88", &num_font, None);
    if (pair.width - 2.0 * digit_advance).abs() > 0.1 {
        return None;
    }
    Some(GutterDigits {
        font: run.font.clone(),
        coords: run.coords.clone(),
        size: run.size,
        skew: run.skew,
        embolden: run.embolden,
        height: set.height,
        digit_advance,
        glyph_ids,
        glyph_y,
    })
}

struct DisplayLine<'a> {
    text: Cow<'a, str>,
    raw_to_disp: Option<Vec<usize>>,
    disp_to_raw: Option<Vec<usize>>,
    preedit: Option<Range<usize>>,
}

#[expect(
    clippy::too_many_arguments,
    reason = "single-line shaping builds display string, maps spans, and invokes typesetter"
)]
pub(super) fn shape_single_line(
    raw: &str,
    code_spans: &[CodeSpan],
    font: &Font,
    wrap_width: Option<f32>,
    tab_width: usize,
    preedit: Option<(usize, &Preedit)>,
    meta: (u64, (usize, u64, u64, bool), u64),
    typesetter: &mut Typesetter,
) -> ShapedLine {
    let needs_mapping = raw.contains('\t') || preedit.is_some();
    let display = if needs_mapping {
        expand_display_line(raw, tab_width, preedit)
    } else {
        DisplayLine {
            text: Cow::Borrowed(raw),
            raw_to_disp: None,
            disp_to_raw: None,
            preedit: None,
        }
    };
    let (style_spans, color_spans) =
        map_code_spans(code_spans, raw.len(), display.raw_to_disp.as_deref());
    let editable = typesetter.editable_in_styled(&display.text, font, wrap_width, &style_spans);
    let (painted_runs, painted_underlines) = editable.single_set().map_or_else(
        || (Vec::new(), Vec::new()),
        |set| prepare_painted_spans(set, &color_spans),
    );
    ShapedLine {
        line_version: meta.0,
        highlight_scope: meta.1,
        tab_width,
        preedit_hash: meta.2,
        wrap_width_bits: wrap_width.map(f32::to_bits),
        color_spans,
        editable,
        raw_to_disp: display.raw_to_disp,
        disp_to_raw: display.disp_to_raw,
        preedit_display: display.preedit,
        painted_runs,
        painted_underlines,
    }
}

fn expand_display_line<'a>(
    raw: &'a str,
    tab_width: usize,
    preedit: Option<(usize, &Preedit)>,
) -> DisplayLine<'a> {
    let tab_width = tab_width.max(1);
    let mut display = String::with_capacity(raw.len() + 16);
    let mut raw_to_disp = vec![0_usize; raw.len() + 1];
    let mut disp_to_raw = Vec::with_capacity(raw.len() + 17);
    let mut visual_col = 0_usize;
    let mut preedit_range = None;
    let preedit_at = preedit.map(|(col, _)| raw.floor_char_boundary(col.min(raw.len())));

    for (byte_idx, ch) in raw.char_indices() {
        if preedit_at == Some(byte_idx)
            && let Some((_, composition)) = preedit
        {
            preedit_range = Some(append_preedit(
                &mut display,
                &mut disp_to_raw,
                &mut visual_col,
                composition.text.as_str(),
                byte_idx,
            ));
        }
        let disp_start = display.len();
        raw_to_disp[byte_idx..byte_idx + ch.len_utf8()].fill(disp_start);
        append_display_char(
            &mut display,
            &mut disp_to_raw,
            &mut visual_col,
            ch,
            byte_idx,
            tab_width,
        );
    }
    if preedit_at == Some(raw.len())
        && let Some((_, composition)) = preedit
    {
        preedit_range = Some(append_preedit(
            &mut display,
            &mut disp_to_raw,
            &mut visual_col,
            composition.text.as_str(),
            raw.len(),
        ));
    }
    raw_to_disp[raw.len()] = display.len();
    disp_to_raw.push(raw.len());
    DisplayLine {
        text: Cow::Owned(display),
        raw_to_disp: Some(raw_to_disp),
        disp_to_raw: Some(disp_to_raw),
        preedit: preedit_range,
    }
}

fn append_display_char(
    display: &mut String,
    disp_to_raw: &mut Vec<usize>,
    visual_col: &mut usize,
    ch: char,
    byte_idx: usize,
    tab_width: usize,
) {
    if ch == '\t' {
        let spaces = tab_width - (*visual_col % tab_width);
        for _ in 0..spaces {
            display.push(' ');
            disp_to_raw.push(byte_idx);
        }
        *visual_col += spaces;
    } else {
        display.push(ch);
        for _ in 0..ch.len_utf8() {
            disp_to_raw.push(byte_idx);
        }
        *visual_col += 1;
    }
}

fn append_preedit(
    display: &mut String,
    disp_to_raw: &mut Vec<usize>,
    visual_col: &mut usize,
    text: &str,
    raw_col: usize,
) -> Range<usize> {
    let start = display.len();
    display.push_str(text);
    for _ in 0..text.len() {
        disp_to_raw.push(raw_col);
    }
    *visual_col += text.chars().count();
    start..display.len()
}

fn map_code_spans(
    spans: &[CodeSpan],
    raw_len: usize,
    raw_to_disp: Option<&[usize]>,
) -> (Vec<StyleSpan>, Vec<TextSpan>) {
    let mut style_spans = Vec::new();
    let mut color_spans = Vec::new();
    let map = |idx: usize| -> usize {
        let clamped = idx.min(raw_len);
        raw_to_disp.map_or(clamped, |table| table[clamped])
    };
    for span in spans {
        let start = map(span.range.start);
        let end = map(span.range.end);
        if start >= end {
            continue;
        }
        if span.bold || span.italic {
            style_spans.push(StyleSpan {
                range: start..end,
                weight: span.bold.then_some(Weight::BOLD),
                italic: span.italic,
                monospace: false,
                font_family: None,
                font_size: None,
            });
        }
        if span.color.is_some() || span.underline {
            let mut text_span = TextSpan::new(start..end);
            if let Some(color) = span.color {
                text_span = text_span.color(Paint::Color(color));
            }
            if span.underline {
                text_span = text_span.underline();
            }
            color_spans.push(text_span);
        }
    }
    (style_spans, color_spans)
}

pub(super) fn hash_preedit(preedit: &Preedit, caret_col: usize) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    caret_col.hash(&mut hasher);
    preedit.text.as_str().hash(&mut hasher);
    preedit.caret.hash(&mut hasher);
    hasher.finish().max(1)
}
