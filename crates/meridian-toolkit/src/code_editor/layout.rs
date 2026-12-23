//! Viewport virtualization, per-line shaping cache, tab expansion mapping,
//! soft-wrap height tracking, caret geometry, and pointer hit-testing.

use std::{borrow::Cow, collections::HashMap, ops::Range, rc::Rc};

use meridian_text::{Editable, Font, StyleSpan, Typesetter, Weight};

use super::{
    buffer::{CodeBuffer, CodePos},
    highlight::{CodeSpan, HighlightCache, SyntaxHighlighter},
};
use crate::{
    draw::{PaintedRun, PaintedUnderline, prepare_painted_spans},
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

pub(crate) fn has_vertical_scrollbar(
    total_height: f32,
    viewport_height: f32,
    top_inset: f32,
    bottom_inset: f32,
) -> bool {
    (total_height - viewport_height).max(0.0) > 0.5
        && (viewport_height - top_inset - bottom_inset) > BAR_SHORTEST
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
        if !has_vertical_scrollbar(
            metrics.total_height,
            metrics.height,
            metrics.top_inset,
            metrics.bottom_inset,
        ) {
            return None;
        }
        let track_start = metrics.top_inset + BAR_ROOM;
        let track_len =
            (metrics.height - metrics.top_inset - metrics.bottom_inset - BAR_ROOM * 2.0).max(1.0);
        let ratio = (metrics.height / metrics.total_height.max(1.0)).clamp(0.0, 1.0);
        let thumb_len = (track_len * ratio).clamp(BAR_SHORTEST.min(track_len), track_len);
        let travel = (track_len - thumb_len).max(0.0);
        let thumb_start = track_start + travel * (scroll_y / metrics.max_scroll_y).clamp(0.0, 1.0);
        Some(Self {
            axis: Axis::Down,
            track_start,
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
    let v_end = (metrics.height - metrics.bottom_inset).max(metrics.top_inset);
    if let Some(track) = vbar
        && local.0 >= (metrics.width - BAR_REACH).max(0.0)
        && local.0 < metrics.width
        && local.1 >= metrics.top_inset
        && local.1 < v_end
    {
        return Some(track);
    }
    let hbar = ScrollbarTrack::horizontal(metrics, scroll.0, word_wrap)?;
    let h_right = if vbar.is_some() {
        (metrics.width - BAR_REACH).max(metrics.gutter_width)
    } else {
        metrics.width
    };
    let h_bottom = (metrics.height - metrics.bottom_inset).max(0.0);
    if local.1 >= (h_bottom - BAR_REACH).max(0.0)
        && local.1 < h_bottom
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

/// Extra lines shaped above and below the viewport to absorb smooth scroll steps.
const OVERSCAN_LINES: usize = 8;

/// Maximum shaped single-line layouts cached per editor instance.
const MAX_SHAPED_LINES: usize = 256;

// Groups wrapped line heights into 128-line blocks so single-line exact-height
// updates flush O(N / 128) block prefix sums instead of all N lines.
const HEIGHT_BLOCK: usize = 128;

#[derive(Default)]
enum CachedGutterDigits {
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
    pub(crate) top_inset: f32,
    pub(crate) bottom_inset: f32,
    pub(crate) gutter_width: f32,
    pub(crate) text_x: f32,
    pub(crate) text_width: f32,
    pub(crate) line_height: f32,
    pub(crate) total_height: f32,
    pub(crate) max_scroll_x: f32,
    pub(crate) max_scroll_y: f32,
}

impl ViewportMetrics {
    pub(crate) fn pad_top(self) -> f32 {
        PAD_Y + self.top_inset
    }

    pub(crate) fn pad_bottom(self) -> f32 {
        PAD_Y + self.bottom_inset
    }
}

pub(crate) struct ShapedLine {
    line_version: u64,
    highlight_scope: (usize, u64, u64, bool),
    tab_width: usize,
    preedit_hash: u64,
    wrap_width_bits: Option<u32>,
    color_spans: Vec<TextSpan>,
    pub(crate) editable: Editable,
    raw_to_disp: Option<Vec<usize>>,
    disp_to_raw: Option<Vec<usize>>,
    pub(crate) preedit_display: Option<Range<usize>>,
    pub(crate) painted_runs: Vec<PaintedRun>,
    pub(crate) painted_underlines: Vec<PaintedUnderline>,
}

impl ShapedLine {
    fn rewrap(&mut self, wrap_width: Option<f32>) {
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

struct WrappedHeights {
    buffer_version: u64,
    wrap_width_bits: u32,
    line_height_bits: u32,
    char_advance_bits: u32,
    tab_width: usize,
    pad_top: f32,
    pad_bottom: f32,
    heights: Vec<f32>,
    block_sums: Vec<f64>,
    block_tops: Vec<f64>,
    dirty_block: Option<usize>,
    #[cfg(test)]
    full_syncs: u64,
}

impl Default for WrappedHeights {
    fn default() -> Self {
        Self {
            buffer_version: 0,
            wrap_width_bits: 0,
            line_height_bits: 0,
            char_advance_bits: 0,
            tab_width: 0,
            pad_top: PAD_Y,
            pad_bottom: PAD_Y,
            heights: Vec::new(),
            block_sums: Vec::new(),
            block_tops: Vec::new(),
            dirty_block: None,
            #[cfg(test)]
            full_syncs: 0,
        }
    }
}

impl WrappedHeights {
    fn set_padding(&mut self, pad_top: f32, pad_bottom: f32) {
        if self.pad_top.to_bits() != pad_top.to_bits() {
            self.pad_top = pad_top;
            if !self.block_tops.is_empty() {
                self.dirty_block = Some(0);
            }
        }
        self.pad_bottom = pad_bottom;
    }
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
            let rows = estimate_wrapped_rows(text, chars_per_row, buffer.tab_width());
            let _ = self.set_exact(edited_line, rows as f32 * line_height);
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
        self.rebuild_all(
            buffer,
            chars_per_row,
            line_height,
            key.4,
            shaped_lines.filter(|lines| !lines.is_empty()),
        );
    }

    fn rebuild_all(
        &mut self,
        buffer: &CodeBuffer,
        chars_per_row: usize,
        line_height: f32,
        tab_width: usize,
        shaped_lines: Option<&HashMap<usize, ShapedLine>>,
    ) {
        let count = buffer.line_count();
        let num_blocks = count.div_ceil(HEIGHT_BLOCK);
        self.heights.clear();
        self.heights.reserve(count);
        self.block_sums.clear();
        self.block_sums.reserve(num_blocks);
        self.block_tops.clear();
        self.block_tops.reserve(num_blocks + 1);
        let mut total = f64::from(self.pad_top);
        self.block_tops.push(total);
        let mut block_acc = 0.0_f64;
        let mut in_block = 0_usize;
        for idx in 0..count {
            let exact = shaped_lines.and_then(|lines| {
                let line = lines.get(&idx)?;
                (line.line_version == buffer.line_version(idx).unwrap_or(0)
                    && line.tab_width == tab_width
                    && line.preedit_hash == 0
                    && line.wrap_width_bits == Some(self.wrap_width_bits))
                .then(|| line.editable.height())
            });
            let height = exact.unwrap_or_else(|| {
                let text = buffer.line(idx).unwrap_or("");
                let rows = estimate_wrapped_rows(text, chars_per_row, tab_width);
                rows as f32 * line_height
            });
            self.heights.push(height);
            block_acc += f64::from(height);
            in_block += 1;
            if in_block == HEIGHT_BLOCK {
                self.block_sums.push(block_acc);
                total += block_acc;
                self.block_tops.push(total);
                block_acc = 0.0;
                in_block = 0;
            }
        }
        if in_block > 0 {
            self.block_sums.push(block_acc);
            total += block_acc;
            self.block_tops.push(total);
        }
        self.dirty_block = None;
    }

    fn set_exact(&mut self, line_idx: usize, height: f32) -> bool {
        let Some(slot) = self.heights.get_mut(line_idx) else {
            return false;
        };
        if slot.to_bits() == height.to_bits() {
            return false;
        }
        let old = *slot;
        *slot = height;
        let block = line_idx / HEIGHT_BLOCK;
        self.block_sums[block] =
            (self.block_sums[block] + (f64::from(height) - f64::from(old))).max(0.0);
        self.dirty_block = Some(self.dirty_block.map_or(block, |prev| prev.min(block)));
        true
    }

    fn flush_tops(&mut self) {
        let Some(from_block) = self.dirty_block.take() else {
            return;
        };
        let num_blocks = self.block_sums.len();
        if self.block_tops.len() != num_blocks + 1 {
            self.block_tops
                .resize(num_blocks + 1, f64::from(self.pad_top));
        }
        let start = from_block.min(num_blocks);
        if start == 0 {
            self.block_tops[0] = f64::from(self.pad_top);
        }
        let mut acc = self.block_tops[start];
        for block in start..num_blocks {
            acc += self.block_sums[block];
            self.block_tops[block + 1] = acc;
        }
    }

    fn line_top_f64(&mut self, line_idx: usize) -> f64 {
        self.flush_tops();
        if line_idx >= self.heights.len() {
            return self
                .block_tops
                .last()
                .copied()
                .unwrap_or(f64::from(self.pad_top));
        }
        let block = line_idx / HEIGHT_BLOCK;
        let mut acc = self.block_tops[block];
        for &height in &self.heights[(block * HEIGHT_BLOCK)..line_idx] {
            acc += f64::from(height);
        }
        acc
    }

    fn line_top(&mut self, line_idx: usize) -> f32 {
        self.line_top_f64(line_idx) as f32
    }

    fn total_height(&mut self) -> f32 {
        self.flush_tops();
        (self
            .block_tops
            .last()
            .copied()
            .unwrap_or(f64::from(self.pad_top))
            + f64::from(self.pad_bottom)) as f32
    }

    fn line_at_y(&mut self, y: f32) -> usize {
        self.flush_tops();
        let count = self.heights.len();
        if count <= 1 || y <= self.pad_top {
            return 0;
        }
        let y64 = f64::from(y);
        let num_blocks = self.block_sums.len();
        let block = self.block_tops[1..=num_blocks].partition_point(|&bottom| bottom <= y64);
        if block >= num_blocks {
            return count - 1;
        }
        let start = block * HEIGHT_BLOCK;
        let end = (start + HEIGHT_BLOCK).min(count);
        let mut acc = self.block_tops[block];
        for (offset, &height) in self.heights[start..end].iter().enumerate() {
            acc += f64::from(height);
            if acc > y64 {
                return start + offset;
            }
        }
        (end - 1).min(count - 1)
    }

    fn visible_range(&mut self, scroll_y: f32, viewport_h: f32) -> Range<usize> {
        self.flush_tops();
        let count = self.heights.len();
        if count == 0 {
            return 0..0;
        }
        let num_blocks = self.block_sums.len();
        let first = self.first_bottom_at_least(f64::from(scroll_y), count, num_blocks);
        let last = self.first_top_greater_than(f64::from(scroll_y + viewport_h), count, num_blocks);
        first.saturating_sub(OVERSCAN_LINES)..last.saturating_add(OVERSCAN_LINES).min(count)
    }

    fn first_bottom_at_least(&self, y64: f64, count: usize, num_blocks: usize) -> usize {
        let block = self.block_tops[1..=num_blocks].partition_point(|&bottom| bottom < y64);
        if block >= num_blocks {
            return count;
        }
        let start = block * HEIGHT_BLOCK;
        let end = (start + HEIGHT_BLOCK).min(count);
        let mut acc = self.block_tops[block];
        for (offset, &height) in self.heights[start..end].iter().enumerate() {
            acc += f64::from(height);
            if acc >= y64 {
                return start + offset;
            }
        }
        end
    }

    fn first_top_greater_than(&self, limit64: f64, count: usize, num_blocks: usize) -> usize {
        let block = self.block_tops[1..=num_blocks].partition_point(|&bottom| bottom <= limit64);
        if block >= num_blocks {
            return count;
        }
        let start = block * HEIGHT_BLOCK;
        let end = (start + HEIGHT_BLOCK).min(count);
        let mut acc = self.block_tops[block];
        for (offset, &height) in self.heights[start..end].iter().enumerate() {
            if acc > limit64 {
                return start + offset;
            }
            acc += f64::from(height);
        }
        end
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
            let _ = self.set_exact(edited_line, est);
            return;
        }
        self.buffer_version = key.0;
        self.char_advance_bits = key.1;
        self.tab_width = key.2;
        let count = buffer.line_count();
        self.widths.clear();
        self.widths.reserve(count);
        let shaped_lines = (!shaped_lines.is_empty()).then_some(shaped_lines);
        let mut max_w = 0.0_f32;
        for idx in 0..count {
            let exact = shaped_lines.and_then(|lines| {
                let line = lines.get(&idx)?;
                (line.line_version == buffer.line_version(idx).unwrap_or(0)
                    && line.tab_width == tab_width
                    && line.preedit_hash == 0
                    && line.wrap_width_bits.is_none())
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

    fn set_exact(&mut self, line_idx: usize, width: f32) -> bool {
        let Some(slot) = self.widths.get_mut(line_idx) else {
            return false;
        };
        if slot.to_bits() == width.to_bits() {
            return false;
        }
        let prev_max = self.max_width;
        let was_max = *slot >= self.max_width;
        *slot = width;
        if width >= self.max_width {
            self.max_width = width;
        } else if was_max {
            self.max_width = self.widths.iter().copied().fold(0.0, f32::max);
        }
        self.max_width.to_bits() != prev_max.to_bits()
    }

    fn clear(&mut self) {
        self.buffer_version = 0;
        self.char_advance_bits = 0;
        self.tab_width = 0;
        self.widths.clear();
        self.max_width = 0.0;
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct VbarScope {
    buffer_version: u64,
    tab_width: usize,
    width_bits: u32,
    height_bits: u32,
    top_inset_bits: u32,
    bottom_inset_bits: u32,
    gutter_width_bits: u32,
    word_wrap: bool,
}

impl VbarScope {
    const UNSET: Self = Self {
        buffer_version: u64::MAX,
        tab_width: 0,
        width_bits: 0,
        height_bits: 0,
        top_inset_bits: 0,
        bottom_inset_bits: 0,
        gutter_width_bits: 0,
        word_wrap: false,
    };
}

pub(crate) struct LineLayoutCache {
    generation: u64,
    font: Font,
    line_height: f32,
    char_advance: f32,
    top_inset: f32,
    bottom_inset: f32,
    wrap_width: Option<f32>,
    vbar_reserved: bool,
    vbar_scope: VbarScope,
    lines: HashMap<usize, ShapedLine>,
    wrapped: WrappedHeights,
    wrapped_unreserved: WrappedHeights,
    unwrapped: UnwrappedWidths,
    cached_gutter_width: Option<(u32, f32)>,
    gutter_digits: CachedGutterDigits,
    last_gutter_width: f32,
    last_metrics: Option<ViewportMetrics>,
    metrics_ready: bool,
}

impl Default for LineLayoutCache {
    fn default() -> Self {
        Self {
            generation: 0,
            font: Font::MONOSPACE,
            line_height: 18.0,
            char_advance: 8.0,
            top_inset: 0.0,
            bottom_inset: 0.0,
            wrap_width: None,
            vbar_reserved: false,
            vbar_scope: VbarScope::UNSET,
            lines: HashMap::new(),
            wrapped: WrappedHeights::default(),
            wrapped_unreserved: WrappedHeights::default(),
            unwrapped: UnwrappedWidths::default(),
            cached_gutter_width: None,
            gutter_digits: CachedGutterDigits::Unchecked,
            last_gutter_width: 0.0,
            last_metrics: None,
            metrics_ready: false,
        }
    }
}

impl LineLayoutCache {
    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }

    pub(crate) fn set_insets(&mut self, (top, bottom): (f32, f32)) {
        if self.top_inset.to_bits() == top.to_bits()
            && self.bottom_inset.to_bits() == bottom.to_bits()
        {
            return;
        }
        self.top_inset = top;
        self.bottom_inset = bottom;
        let (pad_top, pad_bottom) = (self.pad_top(), self.pad_bottom());
        self.wrapped.set_padding(pad_top, pad_bottom);
        self.wrapped_unreserved.set_padding(pad_top, pad_bottom);
        self.vbar_scope = VbarScope::UNSET;
        self.last_metrics = None;
    }

    fn pad_top(&self) -> f32 {
        PAD_Y + self.top_inset
    }

    fn pad_bottom(&self) -> f32 {
        PAD_Y + self.bottom_inset
    }

    pub(crate) fn clear(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.lines.clear();
        self.metrics_ready = false;
        self.unwrapped.clear();
        self.vbar_reserved = false;
        self.vbar_scope = VbarScope::UNSET;
        self.wrapped_unreserved = WrappedHeights::default();
        self.wrapped_unreserved
            .set_padding(self.pad_top(), self.pad_bottom());
        self.cached_gutter_width = None;
        self.gutter_digits = CachedGutterDigits::Unchecked;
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
        let bits = self.wrap_width.map(f32::to_bits);
        self.lines
            .get(&line_idx)
            .filter(|line| line.wrap_width_bits == bits)
    }

    fn sync_font(&mut self, font: &Font, typesetter: &mut Typesetter) {
        if self.font == *font && self.metrics_ready {
            return;
        }
        self.generation = self.generation.wrapping_add(1);
        self.font = font.clone();
        let sample_space = typesetter.set(" ", &self.font, None);
        let sample_digit = typesetter.set("0", &self.font, None);
        self.line_height = sample_space.height.max(1.0);
        self.char_advance = sample_digit.width.max(1.0);
        self.metrics_ready = true;
        self.lines.clear();
        self.unwrapped.clear();
        self.vbar_reserved = false;
        self.vbar_scope = VbarScope::UNSET;
        self.wrapped_unreserved = WrappedHeights::default();
        self.wrapped_unreserved
            .set_padding(self.pad_top(), self.pad_bottom());
        self.cached_gutter_width = None;
        self.gutter_digits = CachedGutterDigits::Unchecked;
        self.last_metrics = None;
    }

    fn sync_wrap_width(&mut self, wrap_width: Option<f32>) {
        if self.wrap_width.map(f32::to_bits) != wrap_width.map(f32::to_bits) {
            self.wrap_width = wrap_width;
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
        let scope = VbarScope {
            buffer_version: buffer.version(),
            tab_width: buffer.tab_width(),
            width_bits: width.to_bits(),
            height_bits: height.to_bits(),
            top_inset_bits: self.top_inset.to_bits(),
            bottom_inset_bits: self.bottom_inset.to_bits(),
            gutter_width_bits: gutter_width.to_bits(),
            word_wrap,
        };
        if word_wrap {
            if self.vbar_scope != scope {
                let min_height = self.pad_top()
                    + self.pad_bottom()
                    + buffer.line_count() as f32 * self.line_height;
                if has_vertical_scrollbar(min_height, height, self.top_inset, self.bottom_inset) {
                    self.vbar_reserved = true;
                } else {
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
                    self.vbar_reserved = has_vertical_scrollbar(
                        est_height,
                        height,
                        self.top_inset,
                        self.bottom_inset,
                    );
                }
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
        self.vbar_scope = VbarScope {
            buffer_version: buffer.version(),
            tab_width: buffer.tab_width(),
            width_bits: width.to_bits(),
            height_bits: height.to_bits(),
            top_inset_bits: self.top_inset.to_bits(),
            bottom_inset_bits: self.bottom_inset.to_bits(),
            gutter_width_bits: gutter_width.to_bits(),
            word_wrap: true,
        };
        let wrap_w = text_width_for(width, gutter_width + TEXT_PAD_LEFT, true, reserved);
        self.sync_wrap_width(Some(wrap_w));
        self.metrics_with_gutter(buffer, (width, height), gutter_width, true)
    }

    pub(crate) fn gutter_width(
        &mut self,
        show_line_numbers: bool,
        line_count: usize,
        typesetter: &mut Typesetter,
    ) -> f32 {
        if !show_line_numbers {
            return 0.0;
        }
        let digits = line_count.max(1).ilog10().max(1) + 1;
        if let Some((cached_digits, cached_width)) = self.cached_gutter_width
            && cached_digits == digits
        {
            return cached_width;
        }
        let sample: String = std::iter::repeat_n('8', digits as usize).collect();
        let num_font = self.font.clone().tabular();
        let width = typesetter.set(&sample, &num_font, None).width;
        let total = (width + GUTTER_PAD_LEFT + GUTTER_PAD_RIGHT).ceil();
        self.cached_gutter_width = Some((digits, total));
        total
    }

    pub(crate) fn gutter_digits(&mut self, typesetter: &mut Typesetter) -> Option<&GutterDigits> {
        if matches!(self.gutter_digits, CachedGutterDigits::Unchecked) {
            self.gutter_digits = match build_gutter_digits(&self.font, typesetter) {
                Some(digits) => CachedGutterDigits::Ready(digits),
                None => CachedGutterDigits::Unsupported,
            };
        }
        match &self.gutter_digits {
            CachedGutterDigits::Ready(digits) => Some(digits),
            CachedGutterDigits::Unchecked | CachedGutterDigits::Unsupported => None,
        }
    }

    pub(crate) fn collect_line_tops(
        &mut self,
        buffer: &CodeBuffer,
        visible: Range<usize>,
        word_wrap: bool,
        text_width: f32,
    ) -> Vec<(usize, f32, f32)> {
        let mut tops = Vec::with_capacity(visible.len());
        if visible.is_empty() {
            return tops;
        }
        if word_wrap {
            self.sync_wrapped(buffer, text_width);
            let mut top = self.wrapped.line_top_f64(visible.start);
            for line_idx in visible {
                let line_h = self
                    .shaped_line(line_idx)
                    .map_or(self.line_height, |line| line.editable.height());
                let step_h = self
                    .wrapped
                    .heights
                    .get(line_idx)
                    .copied()
                    .unwrap_or(line_h);
                tops.push((line_idx, top as f32, line_h));
                top += f64::from(step_h);
            }
        } else {
            let pad_top = self.pad_top();
            for line_idx in visible {
                let top = pad_top + line_idx as f32 * self.line_height;
                let line_h = self
                    .shaped_line(line_idx)
                    .map_or(self.line_height, |line| line.editable.height());
                tops.push((line_idx, top, line_h));
            }
        }
        tops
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
        let pad_top = self.pad_top();
        let first = ((scroll_y - pad_top) / self.line_height).floor().max(0.0) as usize;
        let last = (((scroll_y + viewport_h - pad_top) / self.line_height)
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
        self.pad_top() + line_idx as f32 * self.line_height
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
        self.pad_top() + self.pad_bottom() + buffer.line_count() as f32 * self.line_height
    }

    pub(crate) fn line_at_y(
        &mut self,
        buffer: &CodeBuffer,
        doc_y: f32,
        word_wrap: bool,
        text_width: f32,
    ) -> usize {
        let count = buffer.line_count();
        let pad_top = self.pad_top();
        if count <= 1 || doc_y <= pad_top {
            return 0;
        }
        if word_wrap {
            self.sync_wrapped(buffer, text_width);
            return self.wrapped.line_at_y(doc_y);
        }
        let idx = ((doc_y - pad_top) / self.line_height).floor().max(0.0) as usize;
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
    pub(crate) fn ensure_line_measured(
        &mut self,
        buffer: &CodeBuffer,
        line_idx: usize,
        highlighter: Option<&Rc<dyn SyntaxHighlighter>>,
        highlights: &mut HighlightCache,
        preedit: Option<&Preedit>,
        visible_center: usize,
        typesetter: &mut Typesetter,
    ) -> bool {
        let line_version = buffer.line_version(line_idx).unwrap_or(0);
        let tab_width = buffer.tab_width();
        let scope = highlights.scope_generation();
        let active_preedit = preedit.filter(|_| buffer.cursor().line == line_idx);
        let preedit_hash = active_preedit.map_or(0, |composition| {
            hash_preedit(composition, buffer.cursor().col)
        });

        let wrap_width = self.wrap_width;
        let can_rewrap = self.lines.get_mut(&line_idx).is_some_and(|cached| {
            if cached.line_version == line_version
                && cached.highlight_scope == scope
                && cached.tab_width == tab_width
                && cached.preedit_hash == preedit_hash
            {
                cached.rewrap(wrap_width);
                true
            } else {
                false
            }
        });

        if !can_rewrap {
            let raw = buffer.line(line_idx).unwrap_or("");
            let code_spans = highlights.spans_for(highlighter, buffer, line_idx, visible_center);
            let shaped = shape_single_line(
                raw,
                code_spans,
                &self.font,
                wrap_width,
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
            self.wrapped.set_exact(line_idx, shaped.editable.height())
        } else {
            self.unwrapped.set_exact(line_idx, shaped.editable.width())
        }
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
        let _ = self.ensure_line_measured(
            buffer,
            line_idx,
            highlighter,
            highlights,
            preedit,
            visible_center,
            typesetter,
        );
        self.lines.get(&line_idx).expect("line just shaped")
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
            top_inset: self.top_inset,
            bottom_inset: self.bottom_inset,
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
    let pad_top = metrics.pad_top();
    let pad_bottom = metrics.pad_bottom();
    match reveal {
        RevealCaret::None => return (sx, sy),
        RevealCaret::Center => {
            let center_y = (metrics.height + metrics.top_inset - metrics.bottom_inset) * 0.5;
            sy = (caret_y + caret_h * 0.5 - center_y).clamp(0.0, metrics.max_scroll_y);
        }
        RevealCaret::EnsureVisible => {
            if caret_y < sy + pad_top {
                sy = (caret_y - pad_top).max(0.0);
            } else if caret_y + caret_h > sy + metrics.height - pad_bottom {
                sy = (caret_y + caret_h - metrics.height + pad_bottom)
                    .clamp(0.0, metrics.max_scroll_y);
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

fn build_gutter_digits(font: &Font, typesetter: &mut Typesetter) -> Option<GutterDigits> {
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

fn estimate_wrapped_rows(text: &str, chars_per_row: usize, tab_width: usize) -> usize {
    let limit = chars_per_row.max(1);
    let tab_width = tab_width.max(1);
    let mut rows = 1_usize;
    let mut col = 0_usize;
    let mut chars = text.chars().peekable();
    while let Some(&ch) = chars.peek() {
        if ch.is_whitespace() {
            chars.next();
            let advance = if ch == '\t' {
                tab_width - (col % tab_width)
            } else {
                1
            };
            if col + advance > limit && col > 0 {
                rows += 1;
                col = 0;
            } else {
                col += advance;
            }
            continue;
        }
        let mut word_len = 0_usize;
        while let Some(&next) = chars.peek() {
            if next.is_whitespace() {
                break;
            }
            chars.next();
            word_len += 1;
        }
        if col > 0 && col + word_len > limit {
            rows += 1;
            col = 0;
        }
        if word_len > limit {
            rows += (word_len - 1) / limit;
            col = (word_len - 1) % limit + 1;
        } else {
            col += word_len;
        }
    }
    rows
}

fn estimate_display_cols(text: &str, tab_width: usize) -> usize {
    let bytes = text.as_bytes();
    if bytes.iter().all(|&byte| byte < 0x80 && byte != b'\t') {
        return bytes.len();
    }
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
        assert_eq!(
            cache.wrapped_unreserved.full_syncs, before_unreserved,
            "tall documents skip unreserved wrapped height scans altogether"
        );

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

        // Short-wrapping document whose unwrapped height fits in the viewport still
        // updates wrapped_unreserved incrementally after its initial sync.
        let short_doc = (0..5)
            .map(|i| format!("line {i} {}", "wrapped_segment ".repeat(14)))
            .collect::<Vec<_>>()
            .join("\n");
        let mut short_buf = CodeBuffer::from_str(&short_doc);
        let mut short_cache = LineLayoutCache::default();
        let _ = short_cache.sync_font_and_viewport(
            &font,
            &short_buf,
            (260.0, 200.0),
            true,
            true,
            &mut typesetter,
        );
        assert!(short_cache.vbar_reserved());
        let short_unreserved_before = short_cache.wrapped_unreserved.full_syncs;
        short_buf.set_cursor(2, 0);
        for _ in 0..4 {
            short_buf.insert("z");
            let _ = short_cache.sync_font_and_viewport(
                &font,
                &short_buf,
                (260.0, 200.0),
                true,
                true,
                &mut typesetter,
            );
        }
        assert_eq!(
            short_cache.wrapped_unreserved.full_syncs,
            short_unreserved_before + 1
        );
    }

    #[test]
    fn wrapped_heights_block_sums_match_linear_prefix_across_block_boundaries() {
        let count = HEIGHT_BLOCK * 2 + 44;
        let doc = (0..count)
            .map(|i| format!("line {i:03} {}", "abcde ".repeat((i % 7) + 1)))
            .collect::<Vec<_>>()
            .join("\n");
        let buffer = CodeBuffer::from_str(&doc);
        let mut wrapped = WrappedHeights::default();
        wrapped.sync(&buffer, 240.0, 18.0, 8.0, None);

        // Apply exact height overrides spanning block 0, block 1 boundary, and block 2.
        for (line, height) in [
            (0, 36.5_f32),
            (HEIGHT_BLOCK - 1, 54.25),
            (HEIGHT_BLOCK, 18.75),
            (HEIGHT_BLOCK + 1, 72.5),
            (HEIGHT_BLOCK * 2 - 1, 37.25),
            (HEIGHT_BLOCK * 2, 90.5),
            (count - 1, 54.75),
        ] {
            assert!(wrapped.set_exact(line, height));
        }
        assert!(!wrapped.set_exact(HEIGHT_BLOCK, 18.75));

        let mut oracle_tops = Vec::with_capacity(count + 1);
        let mut acc = f64::from(PAD_Y);
        oracle_tops.push(acc);
        for &h in &wrapped.heights {
            acc += f64::from(h);
            oracle_tops.push(acc);
        }

        assert!(
            (wrapped.total_height() - (oracle_tops[count] + f64::from(PAD_Y)) as f32).abs() < 1e-3
        );
        for (idx, &oracle) in oracle_tops.iter().enumerate() {
            let got = wrapped.line_top(idx);
            let expected = oracle as f32;
            assert!(
                (got - expected).abs() < 1e-3,
                "line_top({idx}): got={got}, expected={expected}"
            );
        }

        let probe_ys = [
            0.0_f32,
            PAD_Y,
            PAD_Y + 0.1,
            oracle_tops[HEIGHT_BLOCK - 1] as f32,
            oracle_tops[HEIGHT_BLOCK] as f32 - 0.01,
            oracle_tops[HEIGHT_BLOCK] as f32,
            oracle_tops[HEIGHT_BLOCK] as f32 + 0.01,
            oracle_tops[HEIGHT_BLOCK * 2] as f32,
            oracle_tops[count] as f32 - 0.01,
            oracle_tops[count] as f32 + 500.0,
        ];
        for y in probe_ys {
            let expected_line = if y <= PAD_Y {
                0
            } else {
                oracle_tops[1..=count]
                    .partition_point(|&bottom| bottom <= f64::from(y))
                    .min(count - 1)
            };
            assert_eq!(wrapped.line_at_y(y), expected_line, "line_at_y({y})");

            let viewport_h = 220.0_f32;
            let expected_first =
                oracle_tops[1..=count].partition_point(|&bottom| bottom < f64::from(y));
            let expected_last =
                oracle_tops[..count].partition_point(|&top| top <= f64::from(y + viewport_h));
            let expected_range = expected_first.saturating_sub(OVERSCAN_LINES)
                ..expected_last.saturating_add(OVERSCAN_LINES).min(count);
            assert_eq!(
                wrapped.visible_range(y, viewport_h),
                expected_range,
                "visible_range({y}, {viewport_h})"
            );
        }
    }

    #[test]
    fn estimate_display_cols_matches_char_count_for_ascii_tabs_and_utf8() {
        assert_eq!(estimate_display_cols("", 4), 0);
        assert_eq!(estimate_display_cols("plain ascii 123", 4), 15);
        assert_eq!(estimate_display_cols("\tabc", 4), 7);
        assert_eq!(estimate_display_cols("a\tb", 4), 5);
        assert_eq!(estimate_display_cols("café\t🚀", 4), 9);
    }

    #[test]
    fn estimate_wrapped_rows_accounts_for_word_boundaries() {
        // Eight 7-char words separated by spaces (63 chars) at 20 cols/row:
        // "aaaaaaa bbbbbbb" (15) -> "ccccccc ddddddd" (15) -> "eeeeeee fffffff" (15)
        // -> "ggggggg hhhhhhh" (15) = 4 rows (raw char division gives 4; at 14 cols/row
        // only 1 word fits per row -> 8 rows vs raw division 5).
        let line = "aaaaaaa bbbbbbb ccccccc ddddddd eeeeeee fffffff ggggggg hhhhhhh";
        assert_eq!(estimate_wrapped_rows(line, 14, 4), 8);
        assert_eq!(estimate_wrapped_rows(line, 20, 4), 4);
        assert_eq!(estimate_wrapped_rows("", 20, 4), 1);
    }

    #[test]
    fn tab_width_change_updates_vbar_reservation_and_update_spec_layout_changed() {
        let doc = (0..6)
            .map(|i| format!("\t\t\tline_{i} alpha beta gamma delta"))
            .collect::<Vec<_>>()
            .join("\n");
        let mut buffer = CodeBuffer::from_str(&doc);
        let font = Font::MONOSPACE;
        let mut typesetter = Typesetter::default();
        let width = 240.0;

        buffer.set_tab_width(2);
        let mut probe_small = LineLayoutCache::default();
        let h_small = probe_small
            .sync_font_and_viewport(&font, &buffer, (width, 1000.0), true, true, &mut typesetter)
            .total_height;

        buffer.set_tab_width(8);
        let mut probe_large = LineLayoutCache::default();
        let h_large = probe_large
            .sync_font_and_viewport(&font, &buffer, (width, 1000.0), true, true, &mut typesetter)
            .total_height;
        assert!(
            h_large > h_small + 4.0,
            "wider tab_width must increase wrapped height: small={h_small}, large={h_large}"
        );

        let viewport_h = f32::midpoint(h_small, h_large).floor();
        buffer.set_tab_width(2);
        let mut cache = LineLayoutCache::default();
        let m_small = cache.sync_font_and_viewport(
            &font,
            &buffer,
            (width, viewport_h),
            true,
            true,
            &mut typesetter,
        );
        assert!(!cache.vbar_reserved());

        buffer.set_tab_width(8);
        let m_large = cache.sync_font_and_viewport(
            &font,
            &buffer,
            (width, viewport_h),
            true,
            true,
            &mut typesetter,
        );
        assert!(
            cache.vbar_reserved(),
            "increasing tab_width under word_wrap must re-evaluate vbar_reserved"
        );
        assert!(
            m_large.text_width < m_small.text_width,
            "reserving vertical scrollbar must narrow wrap text_width"
        );

        buffer.set_tab_width(2);
        let m_restored = cache.sync_font_and_viewport(
            &font,
            &buffer,
            (width, viewport_h),
            true,
            true,
            &mut typesetter,
        );
        assert!(
            !cache.vbar_reserved(),
            "decreasing tab_width under word_wrap must release vbar_reserved"
        );
        assert!((m_restored.text_width - m_small.text_width).abs() < 1e-3);

        let handle = crate::code_editor::CodeEditorHandle::from_str(&doc);
        let style = meridian_style::Style::new(meridian_style::Choices::default());
        let build_spec = |tw: usize| {
            let mut view: crate::view::View<()> = crate::code_editor::code_editor(&handle)
                .word_wrap(true)
                .tab_width(tw)
                .into();
            view.in_style(&style);
            match view.kind {
                crate::view::Kind::CodeEditor(spec) => *spec,
                _ => panic!("expected CodeEditor"),
            }
        };
        let mut editor = crate::code_editor::CodeEditorNode::new(build_spec(2));
        assert_eq!(
            editor.update_spec(build_spec(8)),
            (true, true),
            "changing tab_width must mark layout_changed"
        );
    }
}
