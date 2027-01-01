//! Retained [`CodeEditorNode`] state, viewport synchronization, keyboard navigation, and IME/AT-SPI.

use std::{ops::Range, rc::Rc};

use meridian_canvas::Motion;
use meridian_text::Typesetter;

use super::{
    CodeAction, CodeBuffer, CodeEditorSpec, CodeEditorState, CodeMatch, CodePos,
    highlight::HighlightCache,
    input,
    layout::{self, LineLayoutCache, RevealCaret, ViewportMetrics, build_editor_font},
};
use crate::{
    entry::{Composed, Secret},
    view::Keystroke,
};

/// Cap on document text returned via AT-SPI `value` so screen readers and test
/// queries stay responsive on very large files.
const MAX_ACCESSIBLE_VALUE_BYTES: usize = 64 * 1024;

pub(crate) struct ImeSnapshot {
    pub(crate) surrounding: Option<(String, usize, usize)>,
    pub(crate) caret: (f32, f32, f32),
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct CodeEditorBars {
    pub(crate) v_hovered: bool,
    pub(crate) v_held: bool,
    pub(crate) h_hovered: bool,
    pub(crate) h_held: bool,
}

impl CodeEditorBars {
    pub(crate) fn v_wide(self) -> bool {
        self.v_hovered || self.v_held
    }

    pub(crate) fn h_wide(self) -> bool {
        self.h_hovered || self.h_held
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct MatchIndex {
    pub(crate) sorted: bool,
    pub(crate) max_line_span: usize,
}

impl MatchIndex {
    fn of(matches: &[CodeMatch]) -> Self {
        let mut sorted = true;
        let mut max_line_span = 0_usize;
        let mut prev_start_line = 0_usize;
        for (idx, hit) in matches.iter().enumerate() {
            if hit.start > hit.end || (idx > 0 && hit.start.line < prev_start_line) {
                sorted = false;
                break;
            }
            prev_start_line = hit.start.line;
            max_line_span = max_line_span.max(hit.end.line - hit.start.line);
        }
        Self {
            sorted,
            max_line_span,
        }
    }
}

pub(crate) struct CodeEditorNode<M> {
    pub(crate) spec: CodeEditorSpec<M>,
    pub(crate) layout: LineLayoutCache,
    pub(crate) highlights: HighlightCache,
    pub(crate) bars: CodeEditorBars,
    pub(crate) match_index: MatchIndex,
    font: meridian_text::Font,
    pub(super) glide: Option<Motion>,
    pub(super) preferred_visual_x: Option<f32>,
    told_version: u64,
    told_cursor: CodePos,
    told_scroll: (u32, u32),
}

impl<M> CodeEditorNode<M> {
    pub(crate) fn new(spec: CodeEditorSpec<M>) -> Self {
        spec.sync_buffer_options();
        let match_index = MatchIndex::of(&spec.highlights);
        let font = build_editor_font(spec.font_family.as_deref(), spec.font_size);
        let (version, cursor, sx, sy) = {
            let state = spec.handle.borrow();
            (
                state.buffer.version(),
                state.buffer.cursor(),
                state.scroll_x.to_bits(),
                state.scroll_y.to_bits(),
            )
        };
        let mut layout = LineLayoutCache::default();
        layout.set_insets(spec.scroll_insets);
        Self {
            spec,
            layout,
            highlights: HighlightCache::default(),
            bars: CodeEditorBars::default(),
            match_index,
            font,
            glide: None,
            preferred_visual_x: None,
            told_version: version,
            told_cursor: cursor,
            told_scroll: (sx, sy),
        }
    }

    pub(crate) fn update_spec(&mut self, new_spec: CodeEditorSpec<M>) -> (bool, bool) {
        let same_handle = self.spec.handle == new_spec.handle;
        let font_changed = self.spec.font_family != new_spec.font_family
            || self.spec.font_size.to_bits() != new_spec.font_size.to_bits();
        let wrap_changed = self.spec.word_wrap != new_spec.word_wrap;
        let gutter_changed = self.spec.show_line_numbers != new_spec.show_line_numbers;
        let tab_width_changed = self.spec.tab_width != new_spec.tab_width;
        let insets_changed = self.spec.scroll_insets.0.to_bits()
            != new_spec.scroll_insets.0.to_bits()
            || self.spec.scroll_insets.1.to_bits() != new_spec.scroll_insets.1.to_bits();
        let same_highlighter = match (&self.spec.highlighter, &new_spec.highlighter) {
            (Some(old), Some(new)) => Rc::ptr_eq(old, new),
            (None, None) => true,
            _ => false,
        };
        let layout_changed = font_changed
            || wrap_changed
            || gutter_changed
            || tab_width_changed
            || insets_changed
            || !same_handle;
        let look_changed = layout_changed
            || !same_highlighter
            || self.spec.shade_alternate_lines != new_spec.shade_alternate_lines
            || self.spec.highlight_current_line != new_spec.highlight_current_line
            || self.spec.highlights != new_spec.highlights
            || self.spec.active_match != new_spec.active_match
            || self.spec.color != new_spec.color
            || self.spec.read_only != new_spec.read_only
            || self.spec.dark_mode != new_spec.dark_mode
            || self.spec.accent_color.map(f32::to_bits) != new_spec.accent_color.map(f32::to_bits)
            || self.spec.warning_color.map(f32::to_bits)
                != new_spec.warning_color.map(f32::to_bits);
        self.spec = new_spec;
        self.spec.sync_buffer_options();
        self.layout.set_insets(self.spec.scroll_insets);
        self.match_index = MatchIndex::of(&self.spec.highlights);
        if font_changed {
            self.font = build_editor_font(self.spec.font_family.as_deref(), self.spec.font_size);
        }
        if !same_handle {
            self.layout.clear();
            self.highlights.clear();
            self.glide = None;
            self.preferred_visual_x = None;
            let state = self.spec.handle.borrow();
            self.told_version = state.buffer.version();
            self.told_cursor = state.buffer.cursor();
            self.told_scroll = (state.scroll_x.to_bits(), state.scroll_y.to_bits());
        } else if font_changed || wrap_changed || tab_width_changed {
            self.layout.clear();
            self.glide = None;
            self.preferred_visual_x = None;
        }
        (layout_changed, look_changed)
    }

    pub(crate) fn retypeset(&mut self) {
        self.layout.clear();
    }

    pub(crate) fn visible_lines(&self) -> Range<usize> {
        self.spec.handle.borrow().visible_lines.clone()
    }

    pub(crate) fn scroll_offset(&self) -> (f32, f32) {
        self.spec.handle.scroll_offset()
    }

    pub(crate) fn caret_revision(&self) -> usize {
        let state = self.spec.handle.borrow();
        let pos = state.buffer.cursor();
        (state.buffer.version() as usize) ^ pos.line.rotate_left(13) ^ pos.col.rotate_left(27)
    }

    pub(crate) fn current_metrics(
        &mut self,
        width: f32,
        height: f32,
        typesetter: &mut Typesetter,
    ) -> ViewportMetrics {
        let state = self.spec.handle.borrow();
        self.layout.sync_font_and_viewport(
            &self.font,
            &state.buffer,
            (width, height),
            self.spec.show_line_numbers,
            self.spec.word_wrap,
            typesetter,
        )
    }

    pub(crate) fn sync_viewport(
        &mut self,
        width: f32,
        height: f32,
        _typing: bool,
        typesetter: &mut Typesetter,
    ) -> ViewportMetrics {
        let mut metrics = self.current_metrics(width, height, typesetter);
        let handle = self.spec.handle.clone();
        let mut state = handle.borrow_mut();
        state.viewport_size = (width, height);
        if let Some(target_line) = state.scroll_target_line.take() {
            self.glide = None;
            let line_top = self.layout.line_top(
                &state.buffer,
                target_line,
                self.spec.word_wrap,
                metrics.text_width,
            );
            state.scroll_y = (line_top - metrics.pad_top()).clamp(0.0, metrics.max_scroll_y);
        }
        let reveal = std::mem::take(&mut state.reveal_caret);
        if reveal != RevealCaret::None {
            self.glide = None;
            metrics =
                self.apply_caret_reveal(&mut state, (width, height), metrics, reveal, typesetter);
        }
        self.converge_visible_viewport(&mut state, (width, height), metrics, typesetter)
    }

    fn converge_visible_viewport(
        &mut self,
        state: &mut CodeEditorState,
        viewport: (f32, f32),
        mut metrics: ViewportMetrics,
        typesetter: &mut Typesetter,
    ) -> ViewportMetrics {
        for _ in 0..4 {
            let probe_y = state.scroll_y.clamp(0.0, metrics.max_scroll_y);
            let visible = self.layout.visible_range(
                &state.buffer,
                probe_y,
                viewport.1,
                self.spec.word_wrap,
                metrics.text_width,
            );
            let geometry_changed = self.shape_visible_range(state, visible.clone(), typesetter);
            if !geometry_changed
                && (!self.spec.word_wrap
                    || layout::has_vertical_scrollbar(
                        metrics.total_height,
                        viewport.1,
                        metrics.top_inset,
                        metrics.bottom_inset,
                    ) == self.layout.vbar_reserved())
            {
                state.scroll_x = if self.spec.word_wrap {
                    0.0
                } else {
                    state.scroll_x.clamp(0.0, metrics.max_scroll_x)
                };
                state.scroll_y = probe_y;
                state.visible_lines = visible;
                break;
            }
            if let Some(updated) =
                self.sync_wrapped_scrollbar(&state.buffer, viewport, metrics, typesetter)
            {
                metrics = updated;
                continue;
            }
            let next_metrics = self.layout.metrics(
                &state.buffer,
                viewport,
                self.spec.show_line_numbers,
                self.spec.word_wrap,
                typesetter,
            );
            let next_x = if self.spec.word_wrap {
                0.0
            } else {
                state.scroll_x.clamp(0.0, next_metrics.max_scroll_x)
            };
            let next_y = state.scroll_y.clamp(0.0, next_metrics.max_scroll_y);
            let next_visible = self.layout.visible_range(
                &state.buffer,
                next_y,
                viewport.1,
                self.spec.word_wrap,
                next_metrics.text_width,
            );
            let settled = next_visible == visible
                && next_x.to_bits() == state.scroll_x.to_bits()
                && next_y.to_bits() == state.scroll_y.to_bits();
            state.scroll_x = next_x;
            state.scroll_y = next_y;
            state.visible_lines = next_visible;
            metrics = next_metrics;
            if settled {
                break;
            }
        }
        metrics
    }

    fn sync_wrapped_scrollbar(
        &mut self,
        buffer: &CodeBuffer,
        viewport: (f32, f32),
        metrics: ViewportMetrics,
        typesetter: &mut Typesetter,
    ) -> Option<ViewportMetrics> {
        if !self.spec.word_wrap {
            return None;
        }
        let exact_h = self.layout.total_height(buffer, true, metrics.text_width);
        let needs_vbar = layout::has_vertical_scrollbar(
            exact_h,
            viewport.1,
            metrics.top_inset,
            metrics.bottom_inset,
        );
        if needs_vbar == self.layout.vbar_reserved() {
            return None;
        }
        Some(self.layout.set_vbar_reserved(
            needs_vbar,
            buffer,
            viewport,
            self.spec.show_line_numbers,
            typesetter,
        ))
    }

    fn shape_visible_range(
        &mut self,
        state: &CodeEditorState,
        visible: Range<usize>,
        typesetter: &mut Typesetter,
    ) -> bool {
        let center = usize::midpoint(visible.start, visible.end);
        self.highlights.prepare(
            self.spec.highlighter.as_ref(),
            &state.buffer,
            visible.clone(),
            self.spec.dark_mode,
            state.highlight_generation,
        );
        let mut shape = layout::ShapeContext {
            buffer: &state.buffer,
            highlighter: self.spec.highlighter.as_ref(),
            highlights: &mut self.highlights,
            preedit: state.preedit.as_ref(),
            typesetter,
        };
        let mut geometry_changed = false;
        for line_idx in visible {
            geometry_changed |= self
                .layout
                .ensure_line_measured(&mut shape, line_idx, center);
        }
        geometry_changed
    }

    fn apply_caret_reveal(
        &mut self,
        state: &mut CodeEditorState,
        viewport: (f32, f32),
        metrics: ViewportMetrics,
        reveal: RevealCaret,
        typesetter: &mut Typesetter,
    ) -> ViewportMetrics {
        let mut shape = layout::ShapeContext {
            buffer: &state.buffer,
            highlighter: self.spec.highlighter.as_ref(),
            highlights: &mut self.highlights,
            preedit: state.preedit.as_ref(),
            typesetter,
        };
        let caret = self
            .layout
            .caret_geometry(&mut shape, self.spec.word_wrap, metrics.text_width);
        let updated = self.layout.metrics(
            &state.buffer,
            viewport,
            self.spec.show_line_numbers,
            self.spec.word_wrap,
            typesetter,
        );
        let (next_x, next_y) = layout::reveal_scroll_targets(
            (state.scroll_x, state.scroll_y),
            caret,
            updated,
            reveal,
            self.spec.word_wrap,
        );
        state.scroll_x = next_x;
        state.scroll_y = next_y;
        updated
    }

    pub(crate) fn handle_key(
        &mut self,
        keystroke: &Keystroke,
        typesetter: &mut Typesetter,
        told: &mut Vec<M>,
    ) -> CodeAction {
        self.glide = None;
        let viewport = self.spec.handle.borrow().viewport_size;
        let (action, wake) = if self.spec.word_wrap
            && viewport.0 > 0.0
            && viewport.1 > 0.0
            && let Some(wrapped_move) = input::wrapped_nav_for_key(keystroke)
        {
            self.apply_wrapped_nav(wrapped_move, viewport, typesetter)
        } else {
            self.preferred_visual_x = None;
            let line_h = self.layout.line_height().max(1.0);
            let usable_h =
                (viewport.1 - self.spec.scroll_insets.0 - self.spec.scroll_insets.1).max(line_h);
            let page_lines = ((usable_h / line_h).floor() as usize)
                .saturating_sub(1)
                .max(1);
            let mut state = self.spec.handle.borrow_mut();
            let (action, reveal) = input::handle_key(
                &mut state.buffer,
                keystroke,
                self.spec.read_only,
                page_lines,
            );
            if reveal != RevealCaret::None {
                state.reveal_caret = reveal;
            }
            let wake = (action != CodeAction::Passed)
                .then(|| state.wake_handle())
                .flatten();
            (action, wake)
        };
        if action != CodeAction::Passed {
            if viewport.0 > 0.0 && viewport.1 > 0.0 {
                let _ = self.sync_viewport(viewport.0, viewport.1, true, typesetter);
            }
            self.emit_callbacks(told);
            if let Some(wake) = wake {
                wake();
            }
        }
        action
    }

    fn apply_wrapped_nav(
        &mut self,
        wrapped_move: input::WrappedMove,
        viewport: (f32, f32),
        typesetter: &mut Typesetter,
    ) -> (CodeAction, Option<Rc<dyn Fn()>>) {
        let _ = self.current_metrics(viewport.0, viewport.1, typesetter);
        let handle = self.spec.handle.clone();
        let mut state = handle.borrow_mut();
        match wrapped_move {
            input::WrappedMove::Up { shift } => {
                self.move_wrapped_vertical(&mut state, false, shift, typesetter);
            }
            input::WrappedMove::Down { shift } => {
                self.move_wrapped_vertical(&mut state, true, shift, typesetter);
            }
            input::WrappedMove::Home { shift } => {
                self.preferred_visual_x = None;
                self.move_wrapped_row_end(&mut state, false, shift, typesetter);
            }
            input::WrappedMove::End { shift } => {
                self.preferred_visual_x = None;
                self.move_wrapped_row_end(&mut state, true, shift, typesetter);
            }
        }
        state.reveal_caret = RevealCaret::EnsureVisible;
        (CodeAction::Handled, state.wake_handle())
    }

    fn move_wrapped_vertical(
        &mut self,
        state: &mut CodeEditorState,
        down: bool,
        shift: bool,
        typesetter: &mut Typesetter,
    ) {
        let cursor = state.buffer.cursor();
        let (across, in_line) = {
            let mut shape = layout::ShapeContext {
                buffer: &state.buffer,
                highlighter: self.spec.highlighter.as_ref(),
                highlights: &mut self.highlights,
                preedit: state.preedit.as_ref(),
                typesetter,
            };
            let shaped = self
                .layout
                .ensure_line(&mut shape, cursor.line, cursor.line);
            let disp_col = shaped.raw_to_display(cursor.col);
            let across = self
                .preferred_visual_x
                .unwrap_or_else(|| shaped.editable.caret_place(disp_col).0);
            let next = shaped
                .editable
                .vertical(disp_col, across, down)
                .map(|disp| shaped.display_to_raw(disp));
            (across, next)
        };
        if let Some(raw_col) = in_line {
            state
                .buffer
                .set_cursor_extending(CodePos::new(cursor.line, raw_col), shift);
        } else if !down && cursor.line > 0 {
            let prev_line = cursor.line - 1;
            let raw_col = self.wrapped_col_at_x(state, prev_line, across, true, typesetter);
            state
                .buffer
                .set_cursor_extending(CodePos::new(prev_line, raw_col), shift);
        } else if down && cursor.line + 1 < state.buffer.line_count() {
            let next_line = cursor.line + 1;
            let raw_col = self.wrapped_col_at_x(state, next_line, across, false, typesetter);
            state
                .buffer
                .set_cursor_extending(CodePos::new(next_line, raw_col), shift);
        } else if !shift {
            state.buffer.clear_selection();
        }
        self.preferred_visual_x = Some(across);
    }

    fn wrapped_col_at_x(
        &mut self,
        state: &CodeEditorState,
        line_idx: usize,
        across: f32,
        last_row: bool,
        typesetter: &mut Typesetter,
    ) -> usize {
        let mut shape = layout::ShapeContext {
            buffer: &state.buffer,
            highlighter: self.spec.highlighter.as_ref(),
            highlights: &mut self.highlights,
            preedit: state.preedit.as_ref(),
            typesetter,
        };
        let shaped = self.layout.ensure_line(&mut shape, line_idx, line_idx);
        let y = if last_row {
            (shaped.editable.height() - 1.0).max(0.0)
        } else {
            0.0
        };
        shaped.display_to_raw(shaped.editable.index_at_point(across, y))
    }

    fn move_wrapped_row_end(
        &mut self,
        state: &mut CodeEditorState,
        to_end: bool,
        shift: bool,
        typesetter: &mut Typesetter,
    ) {
        let cursor = state.buffer.cursor();
        let raw_col = {
            let mut shape = layout::ShapeContext {
                buffer: &state.buffer,
                highlighter: self.spec.highlighter.as_ref(),
                highlights: &mut self.highlights,
                preedit: state.preedit.as_ref(),
                typesetter,
            };
            let shaped = self
                .layout
                .ensure_line(&mut shape, cursor.line, cursor.line);
            let disp_col = shaped.raw_to_display(cursor.col);
            let (row_start, row_end) = shaped.editable.line_ends(disp_col);
            let target_disp = if to_end {
                let (_, cur_y, _) = shaped.editable.caret_place(disp_col);
                let (_, end_y, _) = shaped.editable.caret_place(row_end);
                if row_end > row_start && end_y > cur_y + 0.5 {
                    shaped.editable.left(row_end)
                } else {
                    row_end
                }
            } else {
                row_start
            };
            shaped.display_to_raw(target_disp)
        };
        state
            .buffer
            .set_cursor_extending(CodePos::new(cursor.line, raw_col), shift);
    }

    pub(crate) fn handle_paste(&mut self, pasted: &Secret, told: &mut Vec<M>) {
        self.preferred_visual_x = None;
        let wake = {
            let mut state = self.spec.handle.borrow_mut();
            if !input::apply_paste(&mut state.buffer, pasted, self.spec.read_only) {
                return;
            }
            state.reveal_caret = RevealCaret::EnsureVisible;
            state.wake_handle()
        };
        self.emit_callbacks(told);
        if let Some(wake) = wake {
            wake();
        }
    }

    pub(crate) fn handle_compose(&mut self, composed: Composed, told: &mut Vec<M>) {
        self.preferred_visual_x = None;
        let wake = {
            let mut guard = self.spec.handle.borrow_mut();
            let state = &mut *guard;
            let changed = input::apply_compose(
                &mut state.buffer,
                &mut state.preedit,
                composed,
                self.spec.read_only,
            );
            if changed {
                state.reveal_caret = RevealCaret::EnsureVisible;
            }
            state.wake_handle()
        };
        self.emit_callbacks(told);
        if let Some(wake) = wake {
            wake();
        }
    }

    pub(crate) fn clear_preedit(&mut self) {
        self.spec.handle.borrow_mut().preedit = None;
    }

    pub(crate) fn cut_selection(&mut self, told: &mut Vec<M>) -> Option<String> {
        self.preferred_visual_x = None;
        if self.spec.read_only {
            return None;
        }
        let (cut, wake) = {
            let mut state = self.spec.handle.borrow_mut();
            let cut = state.buffer.cut_selection();
            if cut.is_some() {
                state.reveal_caret = RevealCaret::EnsureVisible;
            }
            (cut, state.wake_handle())
        };
        if cut.is_some() {
            self.emit_callbacks(told);
            if let Some(wake) = wake {
                wake();
            }
        }
        cut
    }

    pub(crate) fn select_all_text(&mut self, told: &mut Vec<M>) {
        self.preferred_visual_x = None;
        let wake = {
            let mut state = self.spec.handle.borrow_mut();
            state.buffer.select_all();
            state.wake_handle()
        };
        self.emit_callbacks(told);
        if let Some(wake) = wake {
            wake();
        }
    }

    pub(crate) fn ime_state(
        &mut self,
        width: f32,
        height: f32,
        typesetter: &mut Typesetter,
    ) -> ImeSnapshot {
        let metrics = self.sync_viewport(width, height, true, typesetter);
        let state = self.spec.handle.borrow();
        let surrounding = input::surrounding_for_ime(&state.buffer);
        let mut shape = layout::ShapeContext {
            buffer: &state.buffer,
            highlighter: self.spec.highlighter.as_ref(),
            highlights: &mut self.highlights,
            preedit: state.preedit.as_ref(),
            typesetter,
        };
        let (caret_x, caret_y, caret_h) =
            self.layout
                .caret_geometry(&mut shape, self.spec.word_wrap, metrics.text_width);
        let local_x = metrics.text_x + caret_x - state.scroll_x;
        let local_y = caret_y - state.scroll_y;
        ImeSnapshot {
            surrounding,
            caret: (local_x, local_y, caret_h),
        }
    }

    pub(crate) fn pos_local_geometry(
        &mut self,
        pos: CodePos,
        width: f32,
        height: f32,
        typesetter: &mut Typesetter,
    ) -> ((f32, f32, f32), f32) {
        let metrics = self.current_metrics(width, height, typesetter);
        let state = self.spec.handle.borrow();
        let mut shape = layout::ShapeContext {
            buffer: &state.buffer,
            highlighter: self.spec.highlighter.as_ref(),
            highlights: &mut self.highlights,
            preedit: None,
            typesetter,
        };
        let (x, y, h) =
            self.layout
                .pos_geometry(&mut shape, pos, self.spec.word_wrap, metrics.text_width);
        (
            (metrics.text_x + x - state.scroll_x, y - state.scroll_y, h),
            metrics.text_x,
        )
    }

    pub(crate) fn set_accessible_value(&self, text: &str) -> Vec<M> {
        if self.spec.read_only {
            return Vec::new();
        }
        let (version, cursor, wake) = {
            let mut state = self.spec.handle.borrow_mut();
            let last_line = state.buffer.line_count().saturating_sub(1);
            let last_col = state.buffer.line(last_line).map_or(0, str::len);
            state
                .buffer
                .replace_range(CodePos::new(0, 0), CodePos::new(last_line, last_col), text);
            state.reveal_caret = RevealCaret::EnsureVisible;
            (
                state.buffer.version(),
                state.buffer.cursor(),
                state.wake_handle(),
            )
        };
        if let Some(wake) = wake {
            wake();
        }
        let mut messages = Vec::new();
        if let Some(on_change) = &self.spec.on_change {
            messages.push(on_change(version));
        }
        if let Some(on_cursor) = &self.spec.on_cursor {
            messages.push(on_cursor(cursor));
        }
        messages
    }

    pub(crate) fn accessible_value(&self) -> String {
        let state = self.spec.handle.borrow();
        let sep = state.buffer.line_ending().as_str();
        let mut out = String::new();
        for idx in 0..state.buffer.line_count() {
            let line = state.buffer.line(idx).unwrap_or("");
            let needed = line.len() + if idx > 0 { sep.len() } else { 0 };
            if out.len() + needed > MAX_ACCESSIBLE_VALUE_BYTES {
                let remaining = MAX_ACCESSIBLE_VALUE_BYTES.saturating_sub(out.len());
                if idx > 0 && remaining >= sep.len() {
                    out.push_str(sep);
                }
                let room = MAX_ACCESSIBLE_VALUE_BYTES.saturating_sub(out.len());
                out.push_str(&line[..line.floor_char_boundary(room.min(line.len()))]);
                break;
            }
            if idx > 0 {
                out.push_str(sep);
            }
            out.push_str(line);
        }
        out
    }

    pub(crate) fn emit_callbacks(&mut self, told: &mut Vec<M>) {
        let (version, cursor, sx, sy) = {
            let state = self.spec.handle.borrow();
            (
                state.buffer.version(),
                state.buffer.cursor(),
                state.scroll_x,
                state.scroll_y,
            )
        };
        if version != self.told_version {
            self.told_version = version;
            if let Some(on_change) = &self.spec.on_change {
                told.push(on_change(version));
            }
        }
        if cursor != self.told_cursor {
            self.told_cursor = cursor;
            if let Some(on_cursor) = &self.spec.on_cursor {
                told.push(on_cursor(cursor));
            }
        }
        let scroll_bits = (sx.to_bits(), sy.to_bits());
        if scroll_bits != self.told_scroll {
            self.told_scroll = scroll_bits;
            if let Some(on_scroll) = &self.spec.on_scroll {
                told.push(on_scroll(sx, sy));
            }
        }
    }
}
