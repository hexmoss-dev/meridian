//! What a surface last drew, its laid-out views and what they take.

mod measure;
mod opaque;
mod pictures;
mod popup;
mod popup_motion;
mod submit;

use std::time::Instant;

pub(super) use measure::GaugeSync;
#[cfg(test)]
pub(super) use opaque::{WindowOpaqueContext, window_opaque_region};
#[cfg(any(test, feature = "testing"))]
pub(crate) use popup::anchor_of;
use popup::popover;
#[cfg(test)]
use popup::{DrawContext, anchored, tooltips};
pub(super) use popup::{is_tooltip_anchor, popover as popover_mut, popover_ref};
pub(super) use popup_motion::PopupMotion;
#[cfg(test)]
use submit::in_safe_triangle;

use super::{Drawn, KeysHeld};
use crate::tree::Node;

impl Drawn {
    pub(super) fn set_pace(&mut self, pace: crate::draw::Pace) {
        self.fingers.set_pace(pace);
        for popup in &mut self.popups {
            popup.drawn.set_pace(pace);
        }
    }

    pub(super) fn with_active_style<R>(&self, f: impl FnOnce() -> R) -> R {
        match &self.style {
            Some(style) => crate::density::with_style(style, f),
            None => f(),
        }
    }

    pub(super) fn keys_held(&self) -> bool {
        self.keys == KeysHeld::ForDrawing || self.popups.iter().any(|popup| popup.drawn.keys_held())
    }

    pub(super) fn has_ready_popup_probe(&self) -> bool {
        self.popups
            .iter()
            .any(|popup| popup.glass_probe.is_ready() || popup.drawn.has_ready_popup_probe())
    }

    pub(super) fn take_sent(&mut self) -> bool {
        let mut sent = std::mem::take(&mut self.sent);
        for popup in &mut self.popups {
            sent |= popup.drawn.take_sent();
        }
        sent
    }

    pub(super) fn blinks_until(&self) -> Option<Instant> {
        self.popups
            .iter()
            .filter_map(|popup| popup.drawn.blinks_until())
            .chain(self.blinks_until)
            .min()
    }

    /// Tells the views reading the focus on the surface and its popups,
    /// in `told`, where it went since they were last told: whether it moved
    /// since it was marked.
    pub(super) fn tell_focus<M>(&mut self, root: &mut Node<M>, told: &mut Vec<M>) -> bool {
        let mut moved = self.focus.tell(root, told);
        for popup in &mut self.popups {
            if let Some(popover) = popover(root, popup.anchor) {
                moved |= popup.drawn.tell_focus(&mut popover.root, told);
            }
        }
        moved
    }

    pub(super) fn tell_settled<M: Clone>(&mut self, root: &mut Node<M>, told: &mut Vec<M>) {
        if root.sent.subtree_settled_now {
            root.tell_settled(told);
        }
        for popup in &mut self.popups {
            if let Some(popover) = popover(root, popup.anchor) {
                popup.drawn.tell_settled(&mut popover.root, told);
            }
        }
    }

    pub(super) fn settle_arrivals(&mut self, cookies: &[u32]) {
        self.ids.settle_arrivals(cookies);
    }

    pub(super) fn has_pending_arrivals(&self) -> bool {
        self.ids.has_pending_arrivals()
    }

    #[cfg(test)]
    pub(super) fn pending_arrival_cookies(&self) -> Vec<u32> {
        self.ids.arrival_cookies()
    }
}

#[cfg(test)]
mod tests;
