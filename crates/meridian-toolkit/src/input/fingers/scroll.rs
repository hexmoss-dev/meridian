use std::time::Instant;

use meridian_canvas::NodeId;

use super::super::{
    Fingers, Frame, NOTCH, RECENT,
    hit::{bar_at_axis, deepest, find_mut, scroll_taker, turned, zoomed},
    scroll::{rest, rest_bars, speed, wheel},
};
use crate::{
    tree::Node,
    view::{Modifiers, ScrollDelta, ScrollSource},
};

impl Fingers {
    #[expect(
        clippy::too_many_arguments,
        reason = "scroll event dispatch takes coordinates, source, modifiers, and timestamps"
    )]
    pub(super) fn scroll<M>(
        &mut self,
        root: &mut Node<M>,
        (dx, dy): (f32, f32),
        notches: bool,
        keys: Modifiers,
        source: ScrollSource,
        (at, now): (Instant, Instant),
        told: &mut Vec<M>,
    ) {
        let Some(pointer) = self.pointer else {
            return;
        };
        if Self::direct_scroll(root, pointer, (dx, dy), notches, keys, source) {
            return;
        }
        if let Some(scrolled) = scroll_taker(root, pointer) {
            told.push(scrolled(ScrollDelta {
                dx,
                dy,
                notches,
                keys,
                x: pointer.0,
                y: pointer.1,
                source,
            }));
            return;
        }
        if keys.control
            && let Some(zoomed) = zoomed(root, pointer)
        {
            let (_, dy) = self.whole_notches((dx, dy), notches);
            if dy != 0.0 {
                told.push(zoomed(-dy));
            }
            return;
        }
        if let Some(turned) = turned(root, pointer) {
            let (dx, dy) = self.whole_notches((dx, dy), notches);
            if dx != 0.0 || dy != 0.0 {
                told.push(turned(dx, dy));
            }
            return;
        }
        if let Some(target) = deepest(root, Frame::SURFACE, pointer, &|node| {
            matches!(node.shown, crate::tree::Shown::CodeEditor(_))
        }) && let Some((node, _)) = find_mut(root, target, Frame::SURFACE)
        {
            let place = node.place;
            if let crate::tree::Shown::CodeEditor(editor) = &mut node.shown
                && editor.handle_wheel((dx, dy), notches, keys, place, told)
            {
                return;
            }
        }
        // Shift turns a wheel turning up and down into one turning across.
        let (dx, dy, across) = if keys.shift && dx == 0.0 {
            (dy, 0.0, true)
        } else {
            (dx, dy, false)
        };
        if notches {
            self.let_go_of_pages(root, at, now);
        }
        let paged = wheel(
            root,
            pointer,
            (dx, dy),
            notches,
            across,
            now,
            self.motion_pace().spatial_pace(),
        );
        self.track_wheeled_pages(root, paged, at, now);
    }

    fn track_wheeled_pages<M>(
        &mut self,
        root: &mut Node<M>,
        paged: Option<(NodeId, f32)>,
        at: Instant,
        now: Instant,
    ) {
        let Some((id, offset)) = paged else {
            self.let_go_of_pages(root, at, now);
            return;
        };
        if self
            .wheeled
            .as_ref()
            .is_some_and(|(previous, _)| *previous != id)
        {
            self.let_go_of_pages(root, at, now);
        }
        let (_, recent) = self.wheeled.get_or_insert_with(|| (id, Vec::new()));
        recent.retain(|(when, _)| at.saturating_duration_since(*when) <= RECENT);
        // As a finger moving the other way.
        recent.push((at, -offset));
    }

    fn whole_notches(&mut self, (dx, dy): (f32, f32), notches: bool) -> (f32, f32) {
        if notches {
            return (dx, dy);
        }
        self.notched.0 += dx / NOTCH;
        self.notched.1 += dy / NOTCH;
        let whole = (self.notched.0.trunc(), self.notched.1.trunc());
        self.notched = (self.notched.0 - whole.0, self.notched.1 - whole.1);
        whole
    }

    pub(super) fn let_go_of_pages<M>(&mut self, root: &mut Node<M>, at: Instant, now: Instant) {
        if let Some((id, recent)) = self.wheeled.take() {
            rest(
                root,
                id,
                speed(&recent, at),
                now,
                self.motion_pace().spatial_pace(),
            );
        }
    }

    #[cfg(any(test, feature = "testing"))]
    pub(crate) fn sync_bars<M>(&self, root: &mut Node<M>, now: Instant) -> Option<Instant> {
        self.bars(root, now)
    }

    pub(super) fn bars<M>(&self, root: &mut Node<M>, now: Instant) -> Option<Instant> {
        let over = self
            .pointer
            .and_then(|pointer| bar_at_axis(root, pointer, false));
        rest_bars(root, over, now)
    }
}
