use std::time::Instant;

use meridian_canvas::NodeId;

use super::super::{
    Fingers, Frame, Held, NOTCH, RECENT,
    gestures::dragged,
    hit::{bar_at_axis, deepest, find, find_mut, id_of, scroll_taker, turned, zoomed},
    scroll::{rest, rest_bars, speed, wheel},
};
use crate::{
    tree::{Node, Shown},
    view::{DragPhase, Modifiers, ScrollDelta, ScrollSource},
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
        let dragged_scrolls = self.snapshot_dragged_scrolls(root);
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
        self.notify_dragged_scrolls(root, &dragged_scrolls, told);
    }

    fn snapshot_dragged_scrolls<M>(&self, root: &Node<M>) -> Vec<(usize, Vec<(NodeId, f32)>)> {
        let mut snapshots = Vec::new();
        for (idx, press) in self.presses.iter().enumerate() {
            if !matches!(press.held, Held::Gesture { dragging: true, .. }) {
                continue;
            }
            let mut offsets = Vec::new();
            collect_ancestor_scroll_offsets(root, press.target, &mut offsets);
            if !offsets.is_empty() {
                snapshots.push((idx, offsets));
            }
        }
        snapshots
    }

    fn notify_dragged_scrolls<M>(
        &self,
        root: &Node<M>,
        snapshots: &[(usize, Vec<(NodeId, f32)>)],
        told: &mut Vec<M>,
    ) {
        for (idx, offsets) in snapshots {
            let moved = offsets.iter().any(|&(scroll_id, before)| {
                find(root, scroll_id, Frame::SURFACE).is_some_and(|(node, _)| {
                    matches!(&node.shown, Shown::Scroll(scrolled) if scrolled.offset.to_bits() != before.to_bits())
                })
            });
            if moved
                && let Some(press) = self.presses.get(*idx)
                && let Some((node, _)) = find(root, press.target, Frame::SURFACE)
            {
                dragged(node, press, DragPhase::Moved, (0.0, 0.0), told);
            }
        }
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
        const SNAP: f32 = 1e-5;
        let (step_x, step_y) = if notches {
            (dx, dy)
        } else {
            (dx / NOTCH, dy / NOTCH)
        };
        self.notched.0 += step_x;
        self.notched.1 += step_y;
        let take = |value: &mut f32| {
            let rounded = (*value + value.signum() * SNAP).trunc();
            if rounded == 0.0 {
                return 0.0;
            }
            *value -= rounded;
            if value.abs() < SNAP {
                *value = 0.0;
            }
            rounded
        };
        (take(&mut self.notched.0), take(&mut self.notched.1))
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

fn collect_ancestor_scroll_offsets<M>(
    node: &Node<M>,
    target: NodeId,
    out: &mut Vec<(NodeId, f32)>,
) -> bool {
    if id_of(node) == Some(target) {
        return true;
    }
    let pushed = if let Shown::Scroll(scrolled) = &node.shown
        && let Some(id) = id_of(node)
    {
        out.push((id, scrolled.offset));
        true
    } else {
        false
    };
    for child in &node.children {
        if node.shown.shows(child) && collect_ancestor_scroll_offsets(child, target, out) {
            return true;
        }
    }
    if pushed {
        out.pop();
    }
    false
}
