//! Viewport virtualization, per-line shaping cache, tab expansion mapping,
//! soft-wrap height tracking, caret geometry, and pointer hit-testing.

use std::{collections::HashMap, ops::Range, rc::Rc};

use meridian_text::{Editable, Font, StyleSpan, Typesetter, Weight};

use super::{
    buffer::{CodeBuffer, CodePos},
    highlight::{CodeSpan, HighlightCache, SyntaxHighlighter},
};
use crate::{
    entry::Preedit,
    tree::{BAR_REACH, BAR_ROOM, BAR_SHORTEST, BAR_SLIM},
    view::{Axis, Paint, TextSpan},
};

pub(crate) const PAD_Y: f32 = 8.0;
pub(crate) const TEXT_PAD_LEFT: f32 = 8.0;
pub(crate) const TEXT_PAD_RIGHT: f32 = 24.0;
const WRAP_PAD_RIGHT: f32 = 4.0;
const SCROLLBAR_GUTTER: f32 = BAR_ROOM + BAR_SLIM + TEXT_PAD_LEFT;
pub(crate) const GUTTER_PAD_LEFT: f32 = 10.0;
pub(crate) const GUTTER_PAD_RIGHT: f32 = 10.0;

pub(crate) fn has_vertical_scrollbar(total_height: f32, viewport_height: f32) -> bool {
    (total_height - viewport_height).max(0.0) > 0.5 && viewport_height > BAR_SHORTEST
}

pub(crate) fn has_horizontal_scrollbar(
    max_scroll_x: f32,
    text_width: f32,
    word_wrap: bool,
) -> bool {
    !word_wrap && max_scroll_x > 0.5 && text_width > BAR_SHORTEST
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct ScrollbarTrack {
    pub(crate) axis: Axis,
    pub(crate) track_start: f32,
    pub(crate) track_len: f32,
    pub(crate) thumb_start: f32,
    pub(crate) thumb_len: f32,
    pub(crate) max_scroll: f32,
}

impl ScrollbarTrack {
    pub(crate) fn vertical(metrics: ViewportMetrics, scroll_y: f32) -> Option<Self> {
        if !has_vertical_scrollbar(metrics.total_height, metrics.height) {
            return None;
        }
        let track_len = (metrics.height - BAR_ROOM * 2.0).max(1.0);
        let ratio = (metrics.height / metrics.total_height.max(1.0)).clamp(0.0, 1.0);
        let thumb_len = (track_len * ratio).clamp(BAR_SHORTEST.min(track_len), track_len);
        let travel = (track_len - thumb_len).max(0.0);
        let thumb_start = BAR_ROOM + travel * (scroll_y / metrics.max_scroll_y).clamp(0.0, 1.0);
        Some(Self {
            axis: Axis::Down,
            track_start: BAR_ROOM,
            track_len,
            thumb_start,
            thumb_len,
            max_scroll: metrics.max_scroll_y,
        })
    }

    pub(crate) fn horizontal(
        metrics: ViewportMetrics,
        scroll_x: f32,
        word_wrap: bool,
    ) -> Option<Self> {
        if !has_horizontal_scrollbar(metrics.max_scroll_x, metrics.text_width, word_wrap) {
            return None;
        }
        let track_start = metrics.gutter_width + BAR_ROOM;
        let track_len = (metrics.text_width - BAR_ROOM * 2.0).max(1.0);
        let total_w = metrics.text_width + metrics.max_scroll_x;
        let ratio = (metrics.text_width / total_w.max(1.0)).clamp(0.0, 1.0);
        let thumb_len = (track_len * ratio).clamp(BAR_SHORTEST.min(track_len), track_len);
        let travel = (track_len - thumb_len).max(0.0);
        let thumb_start = track_start + travel * (scroll_x / metrics.max_scroll_x).clamp(0.0, 1.0);
        Some(Self {
            axis: Axis::Across,
            track_start,
            track_len,
            thumb_start,
            thumb_len,
            max_scroll: metrics.max_scroll_x,
        })
    }

    pub(crate) fn travel(self) -> f32 {
        (self.track_len - self.thumb_len).max(0.0)
    }

    pub(crate) fn thumb_ratio(self) -> f32 {
        if self.max_scroll > 0.0 {
            self.travel() / self.max_scroll
        } else {
            0.0
        }
    }

    pub(crate) fn on_thumb(self, along: f32) -> bool {
        along >= self.thumb_start - BAR_ROOM && along < self.thumb_start + self.thumb_len + BAR_ROOM
    }

    pub(crate) fn offset_for_track_click(self, along: f32) -> f32 {
        let travel = self.travel();
        if travel <= 0.0 || self.max_scroll <= 0.0 {
            return 0.0;
        }
        let frac = ((along - self.track_start - self.thumb_len * 0.5) / travel).clamp(0.0, 1.0);
        frac * self.max_scroll
    }
}

pub(crate) fn scrollbar_at(
    metrics: ViewportMetrics,
    scroll: (f32, f32),
    word_wrap: bool,
    local: (f32, f32),
) -> Option<ScrollbarTrack> {
    let vbar = ScrollbarTrack::vertical(metrics, scroll.1);
    if let Some(track) = vbar
        && local.0 >= (metrics.width - BAR_REACH).max(0.0)
        && local.0 < metrics.width
        && local.1 >= 0.0
        && local.1 < metrics.height
    {
        return Some(track);
    }
    let hbar = ScrollbarTrack::horizontal(metrics, scroll.0, word_wrap)?;
    let h_right = if vbar.is_some() {
        (metrics.width - BAR_REACH).max(metrics.gutter_width)
    } else {
        metrics.width
    };
    if local.1 >= (metrics.height - BAR_REACH).max(0.0)
        && local.1 < metrics.height
        && local.0 >= metrics.gutter_width
        && local.0 < h_right
    {
        return Some(hbar);
    }
    None
}

fn text_width_for(width: f32, text_x: f32, word_wrap: bool, vbar_reserved: bool) -> f32 {
    let right_pad = if word_wrap && vbar_reserved {
        SCROLLBAR_GUTTER
    } else {
        WRAP_PAD_RIGHT
    };
    (width - text_x - right_pad).max(1.0)
}

/// Extra lines shaped above and below the viewport to absorb small scroll steps.
const OVERSCAN_LINES: usize = 4;

/// Maximum shaped single-line layouts cached per editor instance.
const MAX_SHAPED_LINES: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum RevealCaret {
    #[default]
    None,
    EnsureVisible,
    Center,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct ViewportMetrics {
    pub(crate) width: f32,
    pub(crate) height: f32,
    pub(crate) gutter_width: f32,
    pub(crate) text_x: f32,
    pub(crate) text_width: f32,
    pub(crate) line_height: f32,
    pub(crate) total_height: f32,
    pub(crate) max_scroll_x: f32,
    pub(crate) max_scroll_y: f32,
}

pub(crate) struct ShapedLine {
    line_version: u64,
    highlight_scope: (usize, u64, u64, bool),
    tab_width: usize,
    preedit_hash: u64,
    pub(crate) editable: Editable,
    raw_to_disp: Option<Vec<usize>>,
    disp_to_raw: Option<Vec<usize>>,
    pub(crate) preedit_display: Option<Range<usize>>,
    pub(crate) color_spans: Vec<TextSpan>,
}

impl ShapedLine {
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

    pub(crate) fn boxes_for_raw(&self, raw_start: usize, raw_end: usize) -> Vec<[f32; 4]> {
        let start = self.raw_to_display(raw_start);
        let end = self.raw_to_display(raw_end);
        if start >= end {
            return Vec::new();
        }
        self.editable.boxes(start..end)
    }
}

#[derive(Default)]
struct WrappedHeights {
    buffer_version: u64,
    wrap_width_bits: u32,
    line_height_bits: u32,
    char_advance_bits: u32,
    tab_width: usize,
    heights: Vec<f32>,
    tops: Vec<f32>,
    dirty_from: Option<usize>,
    #[cfg(test)]
    full_syncs: u64,
}

impl WrappedHeights {
    fn sync(
        &mut self,
        buffer: &CodeBuffer,
        wrap_width: f32,
        line_height: f32,
        char_advance: f32,
        shaped_lines: Option<&HashMap<usize, ShapedLine>>,
    ) {
        let key = (
            buffer.version(),
            wrap_width.to_bits(),
            line_height.to_bits(),
            char_advance.to_bits(),
            buffer.tab_width(),
        );
        let same_geometry = self.wrap_width_bits == key.1
            && self.line_height_bits == key.2
            && self.char_advance_bits == key.3
            && self.tab_width == key.4
            && self.heights.len() == buffer.line_count();
        if same_geometry && self.buffer_version == key.0 {
            self.flush_tops();
            return;
        }
        let chars_per_row = (wrap_width / char_advance.max(1.0)).floor().max(1.0) as usize;
        if same_geometry
            && let Some(edited_line) = buffer.single_line_edit_from(self.buffer_version)
            && edited_line < self.heights.len()
        {
            self.buffer_version = key.0;
            let text = buffer.line(edited_line).unwrap_or("");
            let est_cols = estimate_display_cols(text, buffer.tab_width());
            let rows = est_cols.saturating_sub(1) / chars_per_row + 1;
            self.set_exact(edited_line, rows as f32 * line_height);
            self.flush_tops();
            return;
        }
        self.buffer_version = key.0;
        self.wrap_width_bits = key.1;
        self.line_height_bits = key.2;
        self.char_advance_bits = key.3;
        self.tab_width = key.4;
        #[cfg(test)]
        {
            self.full_syncs += 1;
        }
        let count = buffer.line_count();
        self.heights.clear();
        self.heights.reserve(count);
        for idx in 0..count {
            let exact = shaped_lines.and_then(|lines| {
                let line = lines.get(&idx)?;
                (line.line_version == buffer.line_version(idx).unwrap_or(0)
                    && line.tab_width == key.4
                    && line.preedit_hash == 0)
                    .then(|| line.editable.height())
            });
            let height = exact.unwrap_or_else(|| {
                let text = buffer.line(idx).unwrap_or("");
                let est_cols = estimate_display_cols(text, key.4);
                let rows = est_cols.saturating_sub(1) / chars_per_row + 1;
                rows as f32 * line_height
            });
            self.heights.push(height);
        }
        self.tops.resize(count + 1, PAD_Y);
        self.dirty_from = Some(0);
        self.flush_tops();
    }

    fn set_exact(&mut self, line_idx: usize, height: f32) {
        let Some(slot) = self.heights.get_mut(line_idx) else {
            return;
        };
        if (slot.to_bits()) != height.to_bits() {
            *slot = height;
            self.dirty_from = Some(self.dirty_from.map_or(line_idx, |prev| prev.min(line_idx)));
        }
    }

    fn flush_tops(&mut self) {
        let Some(from) = self.dirty_from.take() else {
            return;
        };
        if self.tops.len() != self.heights.len() + 1 {
            self.tops.resize(self.heights.len() + 1, PAD_Y);
        }
        let start = from.min(self.heights.len());
        if start == 0 {
            self.tops[0] = PAD_Y;
        }
        let mut acc = self.tops[start];
        for idx in start..self.heights.len() {
            acc += self.heights[idx];
            self.tops[idx + 1] = acc;
        }
    }

    fn line_top(&mut self, line_idx: usize) -> f32 {
        self.flush_tops();
        self.tops
            .get(line_idx)
            .copied()
            .unwrap_or_else(|| self.tops.last().copied().unwrap_or(PAD_Y))
    }

    fn total_height(&mut self) -> f32 {
        self.flush_tops();
        self.tops.last().copied().unwrap_or(PAD_Y) + PAD_Y
    }

    fn line_at_y(&mut self, y: f32) -> usize {
        self.flush_tops();
        let count = self.heights.len();
        if count <= 1 || y <= PAD_Y {
            return 0;
        }
        let idx = self.tops[1..=count].partition_point(|&bottom| bottom <= y);
        idx.min(count - 1)
    }

    fn visible_range(&mut self, scroll_y: f32, viewport_h: f32) -> Range<usize> {
        self.flush_tops();
        let count = self.heights.len();
        if count == 0 {
            return 0..0;
        }
        let first = self.tops[1..=count].partition_point(|&bottom| bottom < scroll_y);
        let last = self.tops[..count].partition_point(|&top| top <= scroll_y + viewport_h);
        first.saturating_sub(OVERSCAN_LINES)..last.saturating_add(OVERSCAN_LINES).min(count)
    }
}

#[derive(Default)]
struct UnwrappedWidths {
    buffer_version: u64,
    char_advance_bits: u32,
    tab_width: usize,
    widths: Vec<f32>,
    max_width: f32,
}

impl UnwrappedWidths {
    fn sync(
        &mut self,
        buffer: &CodeBuffer,
        char_advance: f32,
        shaped_lines: &HashMap<usize, ShapedLine>,
    ) {
        let tab_width = buffer.tab_width();
        let key = (buffer.version(), char_advance.to_bits(), tab_width);
        let same_geometry = self.char_advance_bits == key.1
            && self.tab_width == key.2
            && self.widths.len() == buffer.line_count();
        if same_geometry && self.buffer_version == key.0 {
            return;
        }
        if same_geometry
            && let Some(edited_line) = buffer.single_line_edit_from(self.buffer_version)
            && edited_line < self.widths.len()
        {
            self.buffer_version = key.0;
            let text = buffer.line(edited_line).unwrap_or("");
            let est = estimate_display_cols(text, tab_width) as f32 * char_advance;
            self.set_exact(edited_line, est);
            return;
        }
        self.buffer_version = key.0;
        self.char_advance_bits = key.1;
        self.tab_width = key.2;
        let count = buffer.line_count();
        self.widths.clear();
        self.widths.reserve(count);
        let mut max_w = 0.0_f32;
        for idx in 0..count {
            let exact = shaped_lines.get(&idx).and_then(|line| {
                (line.line_version == buffer.line_version(idx).unwrap_or(0)
                    && line.tab_width == tab_width
                    && line.preedit_hash == 0)
                    .then(|| line.editable.width())
            });
            let width = exact.unwrap_or_else(|| {
                let text = buffer.line(idx).unwrap_or("");
                estimate_display_cols(text, tab_width) as f32 * char_advance
            });
            max_w = max_w.max(width);
            self.widths.push(width);
        }
        self.max_width = max_w;
    }

    fn set_exact(&mut self, line_idx: usize, width: f32) {
        let Some(slot) = self.widths.get_mut(line_idx) else {
            return;
        };
        if slot.to_bits() == width.to_bits() {
            return;
        }
        let was_max = *slot >= self.max_width;
        *slot = width;
        if width >= self.max_width {
            self.max_width = width;
        } else if was_max {
            self.max_width = self.widths.iter().copied().fold(0.0, f32::max);
        }
    }

    fn clear(&mut self) {
        self.buffer_version = 0;
        self.char_advance_bits = 0;
        self.tab_width = 0;
        self.widths.clear();
        self.max_width = 0.0;
    }
}

pub(crate) struct LineLayoutCache {
    font: Font,
    line_height: f32,
    char_advance: f32,
    wrap_width: Option<f32>,
    vbar_reserved: bool,
    vbar_scope: (u64, u32, u32, u32, bool),
    lines: HashMap<usize, ShapedLine>,
    wrapped: WrappedHeights,
    wrapped_unreserved: WrappedHeights,
    unwrapped: UnwrappedWidths,
    last_gutter_width: f32,
    last_metrics: Option<ViewportMetrics>,
    metrics_ready: bool,
}

impl Default for LineLayoutCache {
    fn default() -> Self {
        Self {
            font: Font::MONOSPACE,
            line_height: 18.0,
            char_advance: 8.0,
            wrap_width: None,
            vbar_reserved: false,
            vbar_scope: (u64::MAX, 0, 0, 0, false),
            lines: HashMap::new(),
            wrapped: WrappedHeights::default(),
            wrapped_unreserved: WrappedHeights::default(),
            unwrapped: UnwrappedWidths::default(),
            last_gutter_width: 0.0,
            last_metrics: None,
            metrics_ready: false,
        }
    }
}

impl LineLayoutCache {
    pub(crate) fn clear(&mut self) {
        self.lines.clear();
        self.metrics_ready = false;
        self.unwrapped.clear();
        self.vbar_reserved = false;
        self.vbar_scope = (u64::MAX, 0, 0, 0, false);
        self.wrapped_unreserved = WrappedHeights::default();
        self.last_metrics = None;
    }

    pub(crate) fn last_metrics(&self) -> Option<ViewportMetrics> {
        self.last_metrics
    }

    pub(crate) fn vbar_reserved(&self) -> bool {
        self.vbar_reserved
    }

    pub(crate) fn font(&self) -> &Font {
        &self.font
    }

    pub(crate) fn line_height(&self) -> f32 {
        self.line_height
    }

    pub(crate) fn shaped_line(&self, line_idx: usize) -> Option<&ShapedLine> {
        self.lines.get(&line_idx)
    }

    fn sync_font(&mut self, font: &Font, typesetter: &mut Typesetter) {
        if self.font == *font && self.metrics_ready {
            return;
        }
        self.font = font.clone();
        let sample_space = typesetter.set(" ", &self.font, None);
        let sample_digit = typesetter.set("0", &self.font, None);
        self.line_height = sample_space.height.max(1.0);
        self.char_advance = sample_digit.width.max(1.0);
        self.metrics_ready = true;
        self.lines.clear();
        self.unwrapped.clear();
        self.vbar_reserved = false;
        self.vbar_scope = (u64::MAX, 0, 0, 0, false);
        self.wrapped_unreserved = WrappedHeights::default();
        self.last_metrics = None;
    }

    fn sync_wrap_width(&mut self, wrap_width: Option<f32>) {
        if self.wrap_width.map(f32::to_bits) != wrap_width.map(f32::to_bits) {
            self.wrap_width = wrap_width;
            self.lines.clear();
        }
    }

    pub(crate) fn sync_font_and_viewport(
        &mut self,
        font: &Font,
        buffer: &CodeBuffer,
        viewport: (f32, f32),
        show_line_numbers: bool,
        word_wrap: bool,
        typesetter: &mut Typesetter,
    ) -> ViewportMetrics {
        self.sync_font(font, typesetter);
        let (width, height) = (viewport.0.max(0.0), viewport.1.max(0.0));
        let gutter_width = self.gutter_width(show_line_numbers, buffer.line_count(), typesetter);
        self.last_gutter_width = gutter_width;
        let text_x = gutter_width + TEXT_PAD_LEFT;
        let scope = (
            buffer.version(),
            width.to_bits(),
            height.to_bits(),
            gutter_width.to_bits(),
            word_wrap,
        );
        if word_wrap {
            if self.vbar_scope != scope {
                let base_width = text_width_for(width, text_x, true, false);
                let est_height = if self.vbar_reserved {
                    self.wrapped_unreserved.sync(
                        buffer,
                        base_width,
                        self.line_height,
                        self.char_advance,
                        None,
                    );
                    self.wrapped_unreserved.total_height()
                } else {
                    self.total_height(buffer, true, base_width)
                };
                self.vbar_reserved = has_vertical_scrollbar(est_height, height);
                self.vbar_scope = scope;
            }
            let wrap_w = text_width_for(width, text_x, true, self.vbar_reserved);
            self.sync_wrap_width(Some(wrap_w));
        } else {
            self.vbar_reserved = false;
            self.vbar_scope = scope;
            self.sync_wrap_width(None);
        }
        self.metrics_with_gutter(buffer, (width, height), gutter_width, word_wrap)
    }

    pub(crate) fn set_vbar_reserved(
        &mut self,
        reserved: bool,
        buffer: &CodeBuffer,
        viewport: (f32, f32),
        show_line_numbers: bool,
        typesetter: &mut Typesetter,
    ) -> ViewportMetrics {
        let (width, height) = (viewport.0.max(0.0), viewport.1.max(0.0));
        let gutter_width = self.gutter_width(show_line_numbers, buffer.line_count(), typesetter);
        self.last_gutter_width = gutter_width;
        self.vbar_reserved = reserved;
        self.vbar_scope = (
            buffer.version(),
            width.to_bits(),
            height.to_bits(),
            gutter_width.to_bits(),
            true,
        );
        let wrap_w = text_width_for(width, gutter_width + TEXT_PAD_LEFT, true, reserved);
        self.sync_wrap_width(Some(wrap_w));
        self.metrics_with_gutter(buffer, (width, height), gutter_width, true)
    }

    pub(crate) fn gutter_width(
        &self,
        show_line_numbers: bool,
        line_count: usize,
        typesetter: &mut Typesetter,
    ) -> f32 {
        if !show_line_numbers {
            return 0.0;
        }
        let digits = line_count.max(1).ilog10().max(1) + 1;
        let sample: String = std::iter::repeat_n('8', digits as usize).collect();
        let num_font = self.font.clone().tabular();
        let width = typesetter.set(&sample, &num_font, None).width;
        (width + GUTTER_PAD_LEFT + GUTTER_PAD_RIGHT).ceil()
    }

    pub(crate) fn visible_range(
        &mut self,
        buffer: &CodeBuffer,
        scroll_y: f32,
        viewport_h: f32,
        word_wrap: bool,
        text_width: f32,
    ) -> Range<usize> {
        let count = buffer.line_count();
        if count == 0 {
            return 0..0;
        }
        if word_wrap {
            self.sync_wrapped(buffer, text_width);
            return self.wrapped.visible_range(scroll_y, viewport_h);
        }
        let first = ((scroll_y - PAD_Y) / self.line_height).floor().max(0.0) as usize;
        let last = (((scroll_y + viewport_h - PAD_Y) / self.line_height)
            .ceil()
            .max(0.0) as usize)
            .min(count);
        first.saturating_sub(OVERSCAN_LINES)..last.saturating_add(OVERSCAN_LINES).min(count)
    }

    pub(crate) fn line_top(
        &mut self,
        buffer: &CodeBuffer,
        line_idx: usize,
        word_wrap: bool,
        text_width: f32,
    ) -> f32 {
        if word_wrap {
            self.sync_wrapped(buffer, text_width);
            return self.wrapped.line_top(line_idx);
        }
        PAD_Y + line_idx as f32 * self.line_height
    }

    pub(crate) fn total_height(
        &mut self,
        buffer: &CodeBuffer,
        word_wrap: bool,
        text_width: f32,
    ) -> f32 {
        if word_wrap {
            self.sync_wrapped(buffer, text_width);
            return self.wrapped.total_height();
        }
        PAD_Y * 2.0 + buffer.line_count() as f32 * self.line_height
    }

    pub(crate) fn line_at_y(
        &mut self,
        buffer: &CodeBuffer,
        doc_y: f32,
        word_wrap: bool,
        text_width: f32,
    ) -> usize {
        let count = buffer.line_count();
        if count <= 1 || doc_y <= PAD_Y {
            return 0;
        }
        if word_wrap {
            self.sync_wrapped(buffer, text_width);
            return self.wrapped.line_at_y(doc_y);
        }
        let idx = ((doc_y - PAD_Y) / self.line_height).floor().max(0.0) as usize;
        idx.min(count - 1)
    }

    fn sync_wrapped(&mut self, buffer: &CodeBuffer, text_width: f32) {
        let cached = self
            .wrap_width
            .filter(|w| w.to_bits() == text_width.to_bits())
            .map(|_| &self.lines);
        self.wrapped.sync(
            buffer,
            text_width,
            self.line_height,
            self.char_advance,
            cached,
        );
    }

    pub(crate) fn max_content_width(&mut self, buffer: &CodeBuffer, word_wrap: bool) -> f32 {
        if word_wrap {
            return 0.0;
        }
        self.unwrapped.sync(buffer, self.char_advance, &self.lines);
        self.unwrapped.max_width
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "shaping a single virtualized line requires buffer, highlighter, cache, preedit, and typesetter"
    )]
    pub(crate) fn ensure_line(
        &mut self,
        buffer: &CodeBuffer,
        line_idx: usize,
        highlighter: Option<&Rc<dyn SyntaxHighlighter>>,
        highlights: &mut HighlightCache,
        preedit: Option<&Preedit>,
        visible_center: usize,
        typesetter: &mut Typesetter,
    ) -> &ShapedLine {
        let line_version = buffer.line_version(line_idx).unwrap_or(0);
        let tab_width = buffer.tab_width();
        let scope = highlights.scope_generation();
        let active_preedit = preedit.filter(|_| buffer.cursor().line == line_idx);
        let preedit_hash = active_preedit.map_or(0, |composition| {
            hash_preedit(composition, buffer.cursor().col)
        });

        let needs_shape = self.lines.get(&line_idx).is_none_or(|cached| {
            cached.line_version != line_version
                || cached.highlight_scope != scope
                || cached.tab_width != tab_width
                || cached.preedit_hash != preedit_hash
        });

        if needs_shape {
            let raw = buffer.line(line_idx).unwrap_or("");
            let code_spans = highlights.spans_for(highlighter, buffer, line_idx, visible_center);
            let shaped = shape_single_line(
                raw,
                code_spans,
                &self.font,
                self.wrap_width,
                tab_width,
                active_preedit.map(|composition| (buffer.cursor().col, composition)),
                (line_version, scope, preedit_hash),
                typesetter,
            );
            self.evict_if_full(visible_center);
            self.lines.insert(line_idx, shaped);
        }
        let shaped = self.lines.get(&line_idx).expect("line just shaped");
        if self.wrap_width.is_some() {
            self.wrapped.set_exact(line_idx, shaped.editable.height());
        } else {
            self.unwrapped.set_exact(line_idx, shaped.editable.width());
        }
        shaped
    }

    pub(crate) fn metrics(
        &mut self,
        buffer: &CodeBuffer,
        viewport: (f32, f32),
        show_line_numbers: bool,
        word_wrap: bool,
        typesetter: &mut Typesetter,
    ) -> ViewportMetrics {
        let gutter_width = self.gutter_width(show_line_numbers, buffer.line_count(), typesetter);
        self.last_gutter_width = gutter_width;
        self.metrics_with_gutter(buffer, viewport, gutter_width, word_wrap)
    }

    pub(crate) fn cached_metrics(
        &mut self,
        buffer: &CodeBuffer,
        viewport: (f32, f32),
        show_line_numbers: bool,
        word_wrap: bool,
    ) -> ViewportMetrics {
        let gutter_width = if show_line_numbers {
            self.last_gutter_width
        } else {
            0.0
        };
        self.metrics_with_gutter(buffer, viewport, gutter_width, word_wrap)
    }

    fn metrics_with_gutter(
        &mut self,
        buffer: &CodeBuffer,
        viewport: (f32, f32),
        gutter_width: f32,
        word_wrap: bool,
    ) -> ViewportMetrics {
        let (width, height) = (viewport.0.max(0.0), viewport.1.max(0.0));
        let text_x = gutter_width + TEXT_PAD_LEFT;
        let text_width = text_width_for(width, text_x, word_wrap, self.vbar_reserved);
        let total_height = self.total_height(buffer, word_wrap, text_width);
        let max_scroll_y = (total_height - height).max(0.0);
        let content_w = self.max_content_width(buffer, word_wrap) + TEXT_PAD_RIGHT;
        let max_scroll_x = if word_wrap {
            0.0
        } else {
            (content_w - text_width).max(0.0)
        };
        let metrics = ViewportMetrics {
            width,
            height,
            gutter_width,
            text_x,
            text_width,
            line_height: self.line_height,
            total_height,
            max_scroll_x,
            max_scroll_y,
        };
        self.last_metrics = Some(metrics);
        metrics
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "position geometry requires buffer, wrap setting, highlight cache, preedit, and typesetter"
    )]
    pub(crate) fn pos_geometry(
        &mut self,
        buffer: &CodeBuffer,
        pos: CodePos,
        word_wrap: bool,
        text_width: f32,
        highlighter: Option<&Rc<dyn SyntaxHighlighter>>,
        highlights: &mut HighlightCache,
        preedit: Option<&Preedit>,
        typesetter: &mut Typesetter,
    ) -> (f32, f32, f32) {
        let pos = buffer.clamp_pos(pos);
        let line_top = self.line_top(buffer, pos.line, word_wrap, text_width);
        let shaped = self.ensure_line(
            buffer,
            pos.line,
            highlighter,
            highlights,
            preedit,
            pos.line,
            typesetter,
        );
        let disp_col = match (&shaped.preedit_display, preedit) {
            (Some(range), Some(composition)) => {
                let text = composition.text.as_str();
                let end = composition
                    .caret
                    .as_ref()
                    .map_or(text.len(), |caret| text.floor_char_boundary(caret.end));
                (range.start + end).min(range.end)
            }
            _ => shaped.raw_to_display(pos.col),
        };
        let (x, y, h) = shaped.editable.caret_place(disp_col);
        (x, line_top + y, h.max(self.line_height))
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "caret geometry requires buffer, wrap setting, highlight cache, preedit, and typesetter"
    )]
    pub(crate) fn caret_geometry(
        &mut self,
        buffer: &CodeBuffer,
        word_wrap: bool,
        text_width: f32,
        highlighter: Option<&Rc<dyn SyntaxHighlighter>>,
        highlights: &mut HighlightCache,
        preedit: Option<&Preedit>,
        typesetter: &mut Typesetter,
    ) -> (f32, f32, f32) {
        self.pos_geometry(
            buffer,
            buffer.cursor(),
            word_wrap,
            text_width,
            highlighter,
            highlights,
            preedit,
            typesetter,
        )
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "point hit-testing requires viewport offset, wrap setting, highlight cache, and typesetter"
    )]
    pub(crate) fn point_to_pos(
        &mut self,
        buffer: &CodeBuffer,
        local: (f32, f32),
        scroll: (f32, f32),
        text_x: f32,
        text_width: f32,
        word_wrap: bool,
        highlighter: Option<&Rc<dyn SyntaxHighlighter>>,
        highlights: &mut HighlightCache,
        typesetter: &mut Typesetter,
    ) -> CodePos {
        let doc_y = (local.1 + scroll.1).max(0.0);
        let line_idx = self.line_at_y(buffer, doc_y, word_wrap, text_width);
        let line_top = self.line_top(buffer, line_idx, word_wrap, text_width);
        let local_x = (local.0 - text_x + scroll.0).max(0.0);
        let local_y = (doc_y - line_top).max(0.0);
        let shaped = self.ensure_line(
            buffer,
            line_idx,
            highlighter,
            highlights,
            None,
            line_idx,
            typesetter,
        );
        let disp_col = shaped.editable.index_at_point(local_x, local_y);
        let raw_col = shaped.display_to_raw(disp_col);
        buffer.clamp_pos(CodePos::new(line_idx, raw_col))
    }

    fn evict_if_full(&mut self, center: usize) {
        if self.lines.len() < MAX_SHAPED_LINES {
            return;
        }
        let target = MAX_SHAPED_LINES * 3 / 4;
        let mut keys: Vec<usize> = self.lines.keys().copied().collect();
        keys.sort_unstable_by_key(|&idx| idx.abs_diff(center));
        for key in keys.into_iter().skip(target) {
            self.lines.remove(&key);
        }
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

pub(crate) fn reveal_scroll_targets(
    scroll: (f32, f32),
    caret: (f32, f32, f32),
    metrics: ViewportMetrics,
    reveal: RevealCaret,
    word_wrap: bool,
) -> (f32, f32) {
    let (mut sx, mut sy) = (
        scroll.0.clamp(0.0, metrics.max_scroll_x),
        scroll.1.clamp(0.0, metrics.max_scroll_y),
    );
    if word_wrap {
        sx = 0.0;
    }
    let (caret_x, caret_y, caret_h) = caret;
    match reveal {
        RevealCaret::None => return (sx, sy),
        RevealCaret::Center => {
            sy = (caret_y + caret_h * 0.5 - metrics.height * 0.5).clamp(0.0, metrics.max_scroll_y);
        }
        RevealCaret::EnsureVisible => {
            if caret_y < sy + PAD_Y {
                sy = (caret_y - PAD_Y).max(0.0);
            } else if caret_y + caret_h > sy + metrics.height - PAD_Y {
                sy = (caret_y + caret_h - metrics.height + PAD_Y).clamp(0.0, metrics.max_scroll_y);
            }
        }
    }
    if !word_wrap {
        let right_margin = 16.0_f32.min(metrics.text_width * 0.25);
        if caret_x < sx {
            sx = caret_x.max(0.0);
        } else if caret_x + right_margin > sx + metrics.text_width {
            sx = (caret_x + right_margin - metrics.text_width).clamp(0.0, metrics.max_scroll_x);
        }
    }
    (sx, sy)
}

struct DisplayLine {
    text: String,
    raw_to_disp: Option<Vec<usize>>,
    disp_to_raw: Option<Vec<usize>>,
    preedit: Option<Range<usize>>,
}

#[expect(
    clippy::too_many_arguments,
    reason = "single-line shaping builds display string, maps spans, and invokes typesetter"
)]
fn shape_single_line(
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
            text: raw.to_owned(),
            raw_to_disp: None,
            disp_to_raw: None,
            preedit: None,
        }
    };
    let (style_spans, color_spans) =
        map_code_spans(code_spans, raw.len(), display.raw_to_disp.as_deref());
    let editable = typesetter.editable_in_styled(&display.text, font, wrap_width, &style_spans);
    ShapedLine {
        line_version: meta.0,
        highlight_scope: meta.1,
        tab_width,
        preedit_hash: meta.2,
        editable,
        raw_to_disp: display.raw_to_disp,
        disp_to_raw: display.disp_to_raw,
        preedit_display: display.preedit,
        color_spans,
    }
}

fn expand_display_line(
    raw: &str,
    tab_width: usize,
    preedit: Option<(usize, &Preedit)>,
) -> DisplayLine {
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
        text: display,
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

fn estimate_display_cols(text: &str, tab_width: usize) -> usize {
    let tab_width = tab_width.max(1);
    let mut cols = 0_usize;
    for ch in text.chars() {
        if ch == '\t' {
            cols += tab_width - (cols % tab_width);
        } else {
            cols += 1;
        }
    }
    cols
}

fn hash_preedit(preedit: &Preedit, caret_col: usize) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    caret_col.hash(&mut hasher);
    preedit.text.as_str().hash(&mut hasher);
    preedit.caret.hash(&mut hasher);
    hasher.finish().max(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrapped_heights_updates_incrementally_and_avoids_vbar_rescan() {
        let text = (0..120)
            .map(|i| format!("line {i:03} with enough text to wrap cleanly across the viewport"))
            .collect::<Vec<_>>()
            .join("\n");
        let mut buffer = CodeBuffer::from_str(&text);
        let mut cache = LineLayoutCache::default();
        let mut typesetter = Typesetter::default();
        let font = Font::MONOSPACE;

        let initial = cache.sync_font_and_viewport(
            &font,
            &buffer,
            (260.0, 200.0),
            true,
            true,
            &mut typesetter,
        );
        assert!(cache.vbar_reserved(), "tall wrapped document reserves vbar");
        assert!(initial.total_height > 200.0);

        let before_syncs = cache.wrapped.full_syncs;
        let before_unreserved = cache.wrapped_unreserved.full_syncs;
        buffer.set_cursor(50, 0);
        for _ in 0..5 {
            buffer.insert("x");
            let metrics = cache.sync_font_and_viewport(
                &font,
                &buffer,
                (260.0, 200.0),
                true,
                true,
                &mut typesetter,
            );
            assert!(metrics.total_height > 200.0);
        }
        assert_eq!(
            cache.wrapped.full_syncs, before_syncs,
            "single-line edits with active scrollbar must not trigger full document rescans"
        );
        // First edit initializes wrapped_unreserved once; subsequent edits stay incremental.
        assert_eq!(cache.wrapped_unreserved.full_syncs, before_unreserved + 1);

        // Long single-line insert that increases wrapped rows matches a fresh full sync.
        buffer.insert(&"longword ".repeat(30));
        let incremental = cache.sync_font_and_viewport(
            &font,
            &buffer,
            (260.0, 200.0),
            true,
            true,
            &mut typesetter,
        );
        assert_eq!(cache.wrapped.full_syncs, before_syncs);
        let mut fresh = LineLayoutCache::default();
        let expected = fresh.sync_font_and_viewport(
            &font,
            &buffer,
            (260.0, 200.0),
            true,
            true,
            &mut typesetter,
        );
        assert!((incremental.total_height - expected.total_height).abs() < 1e-3);
        assert!(
            (cache.line_top(&buffer, 51, true, incremental.text_width)
                - fresh.line_top(&buffer, 51, true, expected.text_width))
            .abs()
                < 1e-3
        );
    }
}
