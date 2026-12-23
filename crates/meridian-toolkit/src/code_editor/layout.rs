//! Viewport virtualization, per-line shaping cache, tab expansion mapping,
//! soft-wrap height tracking, caret geometry, and pointer hit-testing.

mod metrics;
mod scrollbar;
mod shaping;

pub(crate) use scrollbar::{
    RevealCaret, ScrollbarTrack, ViewportMetrics, has_vertical_scrollbar, reveal_scroll_targets,
    scrollbar_at,
};
pub(crate) use shaping::{GutterDigits, ShapedLine, build_editor_font};

use std::{collections::HashMap, ops::Range, rc::Rc};

use meridian_text::{Font, Typesetter};

#[cfg(test)]
use metrics::{HEIGHT_BLOCK, estimate_display_cols, estimate_wrapped_rows};
use metrics::{UnwrappedWidths, VbarScope, WrappedHeights};
use scrollbar::text_width_for;
use shaping::{CachedGutterDigits, build_gutter_digits, hash_preedit, shape_single_line};

use super::{
    buffer::{CodeBuffer, CodePos},
    highlight::{HighlightCache, SyntaxHighlighter},
};
use crate::entry::Preedit;

pub(crate) const PAD_Y: f32 = 8.0;
pub(crate) const TEXT_PAD_LEFT: f32 = 8.0;
pub(crate) const TEXT_PAD_RIGHT: f32 = 24.0;
pub(crate) const GUTTER_PAD_LEFT: f32 = 10.0;
pub(crate) const GUTTER_PAD_RIGHT: f32 = 10.0;

/// Extra lines shaped above and below the viewport to absorb smooth scroll steps.
const OVERSCAN_LINES: usize = 8;

/// Maximum shaped single-line layouts cached per editor instance.
const MAX_SHAPED_LINES: usize = 256;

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

#[cfg(test)]
mod tests;
