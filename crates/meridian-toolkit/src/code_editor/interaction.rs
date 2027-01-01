//! Pointer selection, scrollbar interaction, wheel scrolling, and touch fling on [`CodeEditorNode`].

use std::time::Instant;

use meridian_canvas::{Animation, Channel, Curve, Motion, NodeId};
use meridian_text::Typesetter;

use super::{
    CodeEditorNode, CodePos, input,
    layout::{self, RevealCaret, ViewportMetrics},
};
use crate::{tree::Place, view::Modifiers};

impl<M> CodeEditorNode<M> {
    pub(crate) fn handle_pointer_press(
        &mut self,
        local: (f32, f32),
        place: Place,
        click_count: u8,
        extend: bool,
        typesetter: &mut Typesetter,
    ) -> (CodePos, CodePos) {
        self.glide = None;
        self.preferred_visual_x = None;
        let metrics = self.current_metrics(place.width, place.height, typesetter);
        let (anchor, wake) = {
            let mut state = self.spec.handle.borrow_mut();
            let scroll = (state.scroll_x, state.scroll_y);
            let mut shape = layout::ShapeContext {
                buffer: &state.buffer,
                highlighter: self.spec.highlighter.as_ref(),
                highlights: &mut self.highlights,
                preedit: None,
                typesetter,
            };
            let pos =
                self.layout
                    .point_to_pos(&mut shape, local, scroll, metrics, self.spec.word_wrap);
            let span = match click_count {
                2 if !extend => {
                    state.buffer.select_word_at(pos);
                    state.buffer.word_span_at(pos)
                }
                3 if !extend => {
                    state.buffer.select_line(pos.line);
                    state.buffer.line_span(pos.line)
                }
                _ => {
                    state.buffer.set_cursor_extending(pos, extend);
                    (state.buffer.anchor(), state.buffer.anchor())
                }
            };
            state.reveal_caret = RevealCaret::EnsureVisible;
            (span, state.wake_handle())
        };
        if let Some(wake) = wake {
            wake();
        }
        anchor
    }

    pub(crate) fn handle_pointer_drag(
        &mut self,
        local: (f32, f32),
        place: Place,
        granularity: crate::focus::SelectionGranularity,
        anchor: (CodePos, CodePos),
        typesetter: &mut Typesetter,
    ) {
        let metrics = self.current_metrics(place.width, place.height, typesetter);
        let top_edge = metrics.top_inset;
        let bottom_edge = (place.height - metrics.bottom_inset).max(top_edge);
        let clamped_local = (
            local
                .0
                .clamp(metrics.text_x, place.width.max(metrics.text_x)),
            local.1.clamp(top_edge, bottom_edge),
        );
        let outside = local.1 < top_edge
            || local.1 > bottom_edge
            || (!self.spec.word_wrap && (local.0 < metrics.text_x || local.0 > place.width));
        let wake = {
            let mut state = self.spec.handle.borrow_mut();
            let scroll = (state.scroll_x, state.scroll_y);
            let mut shape = layout::ShapeContext {
                buffer: &state.buffer,
                highlighter: self.spec.highlighter.as_ref(),
                highlights: &mut self.highlights,
                preedit: None,
                typesetter,
            };
            let pos = self.layout.point_to_pos(
                &mut shape,
                clamped_local,
                scroll,
                metrics,
                self.spec.word_wrap,
            );
            match granularity {
                crate::focus::SelectionGranularity::Caret => {
                    state.buffer.set_cursor_extending(pos, false);
                }
                crate::focus::SelectionGranularity::Char => {
                    state.buffer.set_cursor_extending(pos, true);
                }
                crate::focus::SelectionGranularity::Word => {
                    let current = state.buffer.word_span_at(pos);
                    let (a, f) = crate::layout::text::extend_span(anchor, current);
                    state.buffer.set_selection(a, f);
                }
                crate::focus::SelectionGranularity::Line => {
                    let current = state.buffer.line_span(pos.line);
                    let (a, f) = crate::layout::text::extend_span(anchor, current);
                    state.buffer.set_selection(a, f);
                }
            }
            if !outside {
                state.reveal_caret = RevealCaret::EnsureVisible;
            }
            state.wake_handle()
        };
        if let Some(wake) = wake {
            wake();
        }
    }

    pub(crate) fn auto_scroll_edge(
        &mut self,
        local: (f32, f32),
        place: Place,
        dt: f32,
        typesetter: &mut Typesetter,
        told: &mut Vec<M>,
    ) -> (bool, bool) {
        let metrics = self.current_metrics(place.width, place.height, typesetter);
        let top_edge = metrics.top_inset;
        let bottom_edge = (place.height - metrics.bottom_inset).max(top_edge);
        let depth_y = crate::focus::outside_edge_depth(local.1, top_edge, bottom_edge);
        let depth_x = if self.spec.word_wrap {
            0.0
        } else {
            crate::focus::outside_edge_depth(local.0, metrics.text_x, place.width)
        };
        let (has_room, moved, wake) = {
            let mut state = self.spec.handle.borrow_mut();
            let room_y = (depth_y < 0.0 && state.scroll_y > 0.0)
                || (depth_y > 0.0 && state.scroll_y < metrics.max_scroll_y);
            let room_x = (depth_x < 0.0 && state.scroll_x > 0.0)
                || (depth_x > 0.0 && state.scroll_x < metrics.max_scroll_x);
            if !room_y && !room_x {
                return (false, false);
            }
            let prev = (state.scroll_x, state.scroll_y);
            if room_y && dt > 0.0 {
                let by = crate::focus::edge_scroll_delta(depth_y, dt);
                state.scroll_y = (state.scroll_y + by).clamp(0.0, metrics.max_scroll_y);
            }
            if room_x && dt > 0.0 {
                let by = crate::focus::edge_scroll_delta(depth_x, dt);
                state.scroll_x = (state.scroll_x + by).clamp(0.0, metrics.max_scroll_x);
            }
            let moved = state.scroll_x.to_bits() != prev.0.to_bits()
                || state.scroll_y.to_bits() != prev.1.to_bits();
            if moved {
                state.reveal_caret = RevealCaret::None;
                state.visible_lines = self.layout.visible_range(
                    &state.buffer,
                    state.scroll_y,
                    place.height,
                    self.spec.word_wrap,
                    metrics.text_width,
                );
            }
            (true, moved, moved.then(|| state.wake_handle()).flatten())
        };
        if moved {
            self.emit_callbacks(told);
            if let Some(wake) = wake {
                wake();
            }
        }
        (has_room, moved)
    }

    pub(crate) fn scrollbar_metrics(&self, place: Place) -> Option<ViewportMetrics> {
        let metrics = self.layout.last_metrics()?;
        (place.width > 0.0 && place.height > 0.0).then_some(metrics)
    }

    pub(crate) fn scrollbar_at(
        &self,
        place: Place,
        local: (f32, f32),
    ) -> Option<layout::ScrollbarTrack> {
        let metrics = self.scrollbar_metrics(place)?;
        layout::scrollbar_at(metrics, self.scroll_offset(), self.spec.word_wrap, local)
    }

    pub(crate) fn scrollbar_track(
        &self,
        place: Place,
        axis: crate::view::Axis,
    ) -> Option<layout::ScrollbarTrack> {
        let metrics = self.scrollbar_metrics(place)?;
        let (scroll_x, scroll_y) = self.scroll_offset();
        match axis {
            crate::view::Axis::Down => layout::ScrollbarTrack::vertical(metrics, scroll_y),
            crate::view::Axis::Across => {
                layout::ScrollbarTrack::horizontal(metrics, scroll_x, self.spec.word_wrap)
            }
        }
    }

    pub(crate) fn over_gutter_or_scrollbar(&self, place: Place, local: (f32, f32)) -> bool {
        if self.scrollbar_at(place, local).is_some() {
            return true;
        }
        self.spec.show_line_numbers
            && self
                .scrollbar_metrics(place)
                .is_some_and(|metrics| metrics.gutter_width > 0.0 && local.0 < metrics.gutter_width)
    }

    pub(crate) fn set_bar_hover(&mut self, v_hovered: bool, h_hovered: bool) -> bool {
        let changed = self.bars.v_hovered != v_hovered || self.bars.h_hovered != h_hovered;
        self.bars.v_hovered = v_hovered;
        self.bars.h_hovered = h_hovered;
        changed
    }

    pub(crate) fn set_bar_held(&mut self, axis: crate::view::Axis, held: bool) -> bool {
        let slot = match axis {
            crate::view::Axis::Down => &mut self.bars.v_held,
            crate::view::Axis::Across => &mut self.bars.h_held,
        };
        let changed = *slot != held;
        *slot = held;
        changed
    }

    pub(crate) fn scroll_along(&self, axis: crate::view::Axis) -> f32 {
        let (x, y) = self.scroll_offset();
        match axis {
            crate::view::Axis::Across => x,
            crate::view::Axis::Down => y,
        }
    }

    pub(crate) fn can_touch_scroll(&self, place: Place) -> bool {
        self.scrollbar_metrics(place).is_some_and(|metrics| {
            metrics.max_scroll_y > 0.5 || (!self.spec.word_wrap && metrics.max_scroll_x > 0.5)
        })
    }

    pub(crate) fn clear_glides(&mut self) {
        self.glide = None;
    }

    pub(crate) fn has_active_glide(&self) -> bool {
        self.glide.is_some()
    }

    pub(crate) fn set_scroll_along(
        &mut self,
        axis: crate::view::Axis,
        target: f32,
        place: Place,
        told: &mut Vec<M>,
    ) -> bool {
        self.glide = None;
        let (cur_x, cur_y) = self.scroll_offset();
        let wanted = match axis {
            crate::view::Axis::Across => (target, cur_y),
            crate::view::Axis::Down => (cur_x, target),
        };
        self.apply_scroll_xy(wanted, place, told)
    }

    pub(crate) fn set_scroll_xy(
        &mut self,
        wanted: (f32, f32),
        place: Place,
        told: &mut Vec<M>,
    ) -> bool {
        self.glide = None;
        self.apply_scroll_xy(wanted, place, told)
    }

    fn apply_scroll_xy(&mut self, wanted: (f32, f32), place: Place, told: &mut Vec<M>) -> bool {
        let (changed, wake) = {
            let mut state = self.spec.handle.borrow_mut();
            let metrics = self.layout.cached_metrics(
                &state.buffer,
                (place.width, place.height),
                self.spec.show_line_numbers,
                self.spec.word_wrap,
            );
            let before = (state.scroll_x, state.scroll_y);
            state.scroll_x = if self.spec.word_wrap {
                0.0
            } else {
                wanted.0.clamp(0.0, metrics.max_scroll_x)
            };
            state.scroll_y = wanted.1.clamp(0.0, metrics.max_scroll_y);
            let changed = before.0.to_bits() != state.scroll_x.to_bits()
                || before.1.to_bits() != state.scroll_y.to_bits();
            if changed {
                state.reveal_caret = RevealCaret::None;
                state.scroll_target_line = None;
                state.visible_lines = self.layout.visible_range(
                    &state.buffer,
                    state.scroll_y,
                    place.height,
                    self.spec.word_wrap,
                    metrics.text_width,
                );
            }
            (changed, changed.then(|| state.wake_handle()).flatten())
        };
        if changed {
            self.emit_callbacks(told);
            if let Some(wake) = wake {
                wake();
            }
        }
        changed
    }

    pub(crate) fn start_fling(
        &mut self,
        velocity: (f32, f32),
        rate: f32,
        bounds: Place,
        now: Instant,
        pace: f64,
    ) {
        if !pace.is_finite() {
            self.glide = None;
            return;
        }
        let (sx, sy, metrics) = {
            let state = self.spec.handle.borrow();
            let metrics = self.layout.cached_metrics(
                &state.buffer,
                (bounds.width, bounds.height),
                self.spec.show_line_numbers,
                self.spec.word_wrap,
            );
            (state.scroll_x, state.scroll_y, metrics)
        };
        let vx = if self.spec.word_wrap { 0.0 } else { velocity.0 };
        let vy = velocity.1;
        let to_x = if self.spec.word_wrap {
            0.0
        } else {
            (sx + vx / rate).clamp(0.0, metrics.max_scroll_x)
        };
        let to_y = (sy + vy / rate).clamp(0.0, metrics.max_scroll_y);
        if to_x.to_bits() == sx.to_bits() && to_y.to_bits() == sy.to_bits() {
            self.glide = None;
            return;
        }
        let animation = Animation {
            node: NodeId(std::num::NonZeroU32::MIN),
            channel: Channel::Translation,
            target: [to_x, to_y, 0.0, 0.0],
            velocity: Some([vx, vy, 0.0, 0.0]),
            curve: Curve::Decay { rate },
            cookie: 0,
        };
        let speed = if pace > 0.0 { pace } else { 1.0 };
        self.glide = Some(Motion::new(
            &animation,
            [sx, sy, 0.0, 0.0],
            [0.0; 4],
            now,
            speed,
        ));
    }

    pub(crate) fn step_glide(
        &mut self,
        place: Place,
        now: Instant,
        told: &mut Vec<M>,
    ) -> (bool, bool) {
        let Some(motion) = self.glide.as_ref() else {
            return (false, false);
        };
        let [x, y, ..] = motion.value(now);
        let done = motion.done(now);
        let moved = self.apply_scroll_xy((x, y), place, told);
        if done {
            self.glide = None;
        }
        (moved, self.glide.is_some())
    }

    pub(crate) fn stop_glide(&mut self, place: Place, now: Instant, told: &mut Vec<M>) -> bool {
        let Some(motion) = self.glide.take() else {
            return false;
        };
        let [x, y, ..] = motion.value(now);
        self.apply_scroll_xy((x, y), place, told)
    }

    pub(crate) fn handle_wheel(
        &mut self,
        delta: (f32, f32),
        notches: bool,
        keys: Modifiers,
        place: Place,
        told: &mut Vec<M>,
    ) -> bool {
        self.glide = None;
        let (changed, wake) = {
            let mut state = self.spec.handle.borrow_mut();
            let metrics = self.layout.cached_metrics(
                &state.buffer,
                (place.width, place.height),
                self.spec.show_line_numbers,
                self.spec.word_wrap,
            );
            let before = (state.scroll_x, state.scroll_y);
            let (next_x, next_y) = input::apply_wheel_delta(
                before,
                delta,
                notches,
                keys,
                self.spec.word_wrap,
                metrics,
            );
            let changed =
                before.0.to_bits() != next_x.to_bits() || before.1.to_bits() != next_y.to_bits();
            state.scroll_x = next_x;
            state.scroll_y = next_y;
            state.visible_lines = self.layout.visible_range(
                &state.buffer,
                next_y,
                place.height,
                self.spec.word_wrap,
                metrics.text_width,
            );
            (changed, changed.then(|| state.wake_handle()).flatten())
        };
        if changed {
            self.emit_callbacks(told);
            if let Some(wake) = wake {
                wake();
            }
        }
        true
    }

    #[cfg(any(test, feature = "testing"))]
    pub(crate) fn scroll_by_y(&mut self, dy: f32, place: Place, told: &mut Vec<M>) -> bool {
        self.handle_wheel((0.0, dy), false, Modifiers::default(), place, told)
    }
}
