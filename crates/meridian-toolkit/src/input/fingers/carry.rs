use std::time::Instant;

use meridian_canvas::NodeId;
use meridian_motion::SPRING_LOADING;

use super::super::{
    Edging, Fingers, Frame, Springing,
    band::{EDGE_TICK, scroll_on},
    hit::{deepest, drawn_over, edge_in, find, scroll_at_edge, scrolled},
};
use crate::{
    tree::Node,
    view::{Carry, DropAction, DropEvent, DropPhase, Placed},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Taken {
    pub(crate) taken: bool,
    pub(crate) prefers: Option<DropAction>,
}

impl Fingers {
    pub(crate) fn carried<M>(
        &mut self,
        root: &Node<M>,
        carry: &Carry,
        now: Instant,
        told: &mut Vec<M>,
    ) -> Taken {
        let resting = match carry.phase {
            DropPhase::Over => deepest(root, Frame::SURFACE, (carry.x, carry.y), &|node| {
                node.handlers
                    .get()
                    .is_some_and(|h| h.spring_loaded.is_some())
            }),
            DropPhase::Left | DropPhase::Dropped(_) => None,
        };
        let edged = match carry.phase {
            DropPhase::Over => scroll_at_edge(root, Frame::SURFACE, (carry.x, carry.y)),
            DropPhase::Left | DropPhase::Dropped(_) => None,
        };
        let since = self
            .edging
            .take()
            .filter(|edging| edged.is_some_and(|(scroll, _)| scroll == edging.scroll))
            .and_then(|edging| edging.since);
        self.edging = edged.map(|(scroll, _)| Edging {
            scroll,
            carry: carry.clone(),
            since,
        });
        self.springing = resting.map(|view| match self.springing.take() {
            Some(springing) if springing.view == view => Springing {
                carried: carry.carried.clone(),
                ..springing
            },
            _ => Springing {
                view,
                opens: Some(now + SPRING_LOADING),
                carried: carry.carried.clone(),
            },
        });
        let under = deepest(root, Frame::SURFACE, (carry.x, carry.y), &|node| {
            node.handlers.get().is_some_and(|h| h.carried.is_some())
        });
        let tell = |id: NodeId, phase: DropPhase| {
            let (node, frame) = find(root, id, Frame::SURFACE)?;
            let [x, y, width, height] = drawn_over(node, frame);
            node.handlers
                .get()
                .and_then(|h| h.carried.as_ref())
                .and_then(|carried| {
                    carried(DropEvent {
                        carried: carry.carried.clone(),
                        phase,
                        action: carry.action,
                        x: carry.x,
                        y: carry.y,
                        place: Placed {
                            x,
                            y,
                            width,
                            height,
                        },
                    })
                })
        };
        let taking = self.taking.take();
        let stays = taking.filter(|&taking| Some(taking) == under);
        let left = match carry.phase {
            DropPhase::Over | DropPhase::Dropped(_) => taking.filter(|_| stays.is_none()),
            DropPhase::Left => taking,
        };
        if let Some(left) = left {
            told.extend(tell(left, DropPhase::Left));
        }
        match &carry.phase {
            DropPhase::Over => {
                let taken = under.and_then(|id| tell(id, DropPhase::Over).map(|told| (id, told)));
                self.taking = taken.as_ref().map(|(id, _)| *id);
                self.carried_at = self.taking.map(|_| (carry.x, carry.y));
                told.extend(taken.map(|(_, taken)| taken));
            }
            // Only where it was taken.
            DropPhase::Dropped(text) => {
                self.carried_at = None;
                told.extend(stays.and_then(|id| tell(id, DropPhase::Dropped(text.clone()))));
            }
            DropPhase::Left => {
                self.carried_at = None;
            }
        }
        Taken {
            taken: self.taking.is_some(),
            prefers: self
                .taking
                .and_then(|id| find(root, id, Frame::SURFACE))
                .and_then(|(node, _)| node.handlers.get()?.drop_action),
        }
    }

    /// Scrolls the view what a drag carries rests near an end of on, as
    /// far as the time since it last did at `now` takes it, and tells the
    /// views under it again, as what is under it moved: when to again,
    /// none once nothing is left to scroll that way.
    pub(super) fn carried_at_edge<M>(
        &mut self,
        root: &mut Node<M>,
        now: Instant,
        told: &mut Vec<M>,
    ) -> Option<Instant> {
        let edging = self.edging.as_mut()?;
        let at = (edging.carry.x, edging.carry.y);
        let depth = find(root, edging.scroll, Frame::SURFACE)
            .and_then(|(node, frame)| edge_in(node, frame, at));
        let Some(depth) = depth else {
            self.edging = None;
            return None;
        };
        let since = edging.since.replace(now).unwrap_or(now);
        let carry = edging.carry.clone();
        if let Some(scrolled) = scrolled(root, edging.scroll) {
            scroll_on(scrolled, depth, since, now);
        }
        self.carried(root, &carry, now, told);
        Some(now + EDGE_TICK)
    }
}
