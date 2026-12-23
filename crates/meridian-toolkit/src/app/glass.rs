//! Per-surface dynamic adaptive glass: measures active floating/shell glass
//! bounds on shell layers, lock surfaces, app windows, and popups via
//! `meridian-canvas-v1` `gauge`/`behind` and resolves hysteresis- and
//! settle-guarded ink polarity per surface.

use std::{collections::HashMap, time::Instant};

use meridian_canvas::{Contrast, NodeId};
use meridian_style::{PolarityChange, Style};

use super::{Drawn, Popup, Shell, Shown, drawn::popover_ref};
use crate::{input::Frame, surface::Showing, tree::Node};

/// Minimum logical-pixel shift on any edge before an already-active glass
/// gauge rect is resent, preventing subpixel spring jitter from reallocating
/// compositor readback targets every frame.
const GAUGE_DRIFT_EPSILON: f64 = 2.0;

pub(crate) type GaugeRect = (f64, f64, f64, f64);

/// Resolved dynamic styles for open popups belonging to a surface, keyed by
/// each popup's anchor `NodeId`.
pub(crate) struct PopupStyles {
    base: Style,
    overrides: HashMap<NodeId, Style>,
}

pub(crate) fn surface_uses_dynamic_glass<M>(surface: &Shell<M>, style: &Style) -> bool {
    match surface {
        Shell::Layer { .. } | Shell::Lock { .. } => style.glass,
        Shell::Window { .. } => style.app_glass(),
        Shell::Copy { .. } => false,
    }
}

fn merge_wake(current: Option<Instant>, next: Option<Instant>) -> Option<Instant> {
    match (current, next) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (Some(a), None) => Some(a),
        (None, b) => b,
    }
}

impl PopupStyles {
    pub(crate) fn base(base: &Style) -> Self {
        Self {
            base: *base,
            overrides: HashMap::new(),
        }
    }

    pub(crate) fn from_drawn(base: &Style, drawn: &Drawn) -> Self {
        let mut overrides = HashMap::new();
        if base.glass || base.app_glass() {
            collect_popup_styles(base, &drawn.popups, &mut overrides);
        }
        Self {
            base: *base,
            overrides,
        }
    }

    pub(crate) fn style_for(&self, anchor: Option<NodeId>) -> Style {
        anchor
            .and_then(|id| self.overrides.get(&id).copied())
            .unwrap_or(self.base)
    }
}

fn collect_popup_styles(base: &Style, popups: &[Popup], out: &mut HashMap<NodeId, Style>) {
    for popup in popups {
        if popup.glass_polarity.measured().is_some() {
            out.insert(popup.anchor, popup.glass_polarity.style_for(base));
        }
        collect_popup_styles(base, &popup.drawn.popups, out);
    }
}

/// Computes the surface-local logical bounding box `(x, y, width, height)` of
/// active shell glass panes inside `root`, clipped to `surface_size` and
/// rounded outward to whole logical pixels. Returns `None` when no visible
/// frosted glass pane exists.
pub(crate) fn active_glass_bounds<M>(
    root: &Node<M>,
    surface_size: (u32, u32),
) -> Option<GaugeRect> {
    let (limit_w, limit_h) = (f64::from(surface_size.0), f64::from(surface_size.1));
    if limit_w <= 0.0 || limit_h <= 0.0 {
        return None;
    }
    let mut union: Option<(f64, f64, f64, f64)> = None;
    collect_glass_bounds(root, Frame::SURFACE, (limit_w, limit_h), &mut union);
    let (min_x, min_y, max_x, max_y) = union?;
    let x = min_x.floor().clamp(0.0, limit_w);
    let y = min_y.floor().clamp(0.0, limit_h);
    let right = max_x.ceil().clamp(x, limit_w);
    let bottom = max_y.ceil().clamp(y, limit_h);
    let width = right - x;
    let height = bottom - y;
    (width > 0.0 && height > 0.0).then_some((x, y, width, height))
}

fn collect_glass_bounds<M>(
    node: &Node<M>,
    parent: Frame,
    (limit_w, limit_h): (f64, f64),
    union: &mut Option<(f64, f64, f64, f64)>,
) {
    if node.look.opacity <= 0.0 {
        return;
    }
    let frame = parent.of(node);
    let width = f64::from(node.place.width * frame.scale);
    let height = f64::from(node.place.height * frame.scale);
    if width > 0.0
        && height > 0.0
        && let Some(glass) = node.look.glass
        && !glass.behind_window
        && glass.frost > 0
        && glass.contrast == Contrast::Adaptive
    {
        let visible = !node.look.touched_only
            || node.touched.hovered
            || node.touched.pressed
            || node.touched.focused;
        if visible {
            let x0 = f64::from(frame.x).clamp(0.0, limit_w);
            let y0 = f64::from(frame.y).clamp(0.0, limit_h);
            let x1 = (f64::from(frame.x) + width).clamp(0.0, limit_w);
            let y1 = (f64::from(frame.y) + height).clamp(0.0, limit_h);
            if x1 > x0 && y1 > y0 {
                *union = Some(match *union {
                    Some((ax0, ay0, ax1, ay1)) => {
                        (ax0.min(x0), ay0.min(y0), ax1.max(x1), ay1.max(y1))
                    }
                    None => (x0, y0, x1, y1),
                });
            }
        }
    }
    for (idx, child) in node
        .children
        .iter()
        .enumerate()
        .filter(|(_, child)| node.shown.shows(child))
    {
        collect_glass_bounds(
            child,
            frame.within_child(node, idx),
            (limit_w, limit_h),
            union,
        );
    }
}

pub(crate) fn gauge_rect_drifted(current: Option<GaugeRect>, wanted: Option<GaugeRect>) -> bool {
    match (current, wanted) {
        (None, None) => false,
        (Some(_), None) | (None, Some(_)) => true,
        (Some(a), Some(b)) => {
            (a.0 - b.0).abs() >= GAUGE_DRIFT_EPSILON
                || (a.1 - b.1).abs() >= GAUGE_DRIFT_EPSILON
                || (a.2 - b.2).abs() >= GAUGE_DRIFT_EPSILON
                || (a.3 - b.3).abs() >= GAUGE_DRIFT_EPSILON
        }
    }
}

/// Polls incoming `behind(light)` readings and pending settle timers on `shown`
/// and all open popups, updating per-surface ink polarity. Returns whether a
/// fresh describe pass is needed plus the next settle deadline if any surface
/// is cooling down.
pub(crate) fn poll_shown_glass<M: Clone + 'static>(
    shown: &mut Shown<M>,
    base_style: &Style,
    now: Instant,
) -> (bool, Option<Instant>) {
    let inactive = match &shown.surface {
        Shell::Layer { surface, .. } => surface.covered(),
        Shell::Window { surface, .. } => surface.state().suspended,
        Shell::Lock { .. } | Shell::Copy { .. } => false,
    };
    let eligible = surface_uses_dynamic_glass(&shown.surface, base_style)
        && !shown.hidden
        && shown.leaving.is_none()
        && !inactive
        && !shown.surface.closed();
    if !eligible {
        shown.glass_polarity.reset();
        shown.glass_snap = false;
        reset_popup_polarities(&mut shown.drawn.popups);
        return (false, None);
    }
    let mut redescribe = false;
    let mut wake_at = None;
    if shown.told_behind.is_none() && shown.glass_gauged.is_some() {
        let change = match shown.surface.showing().behind() {
            Some(light) => shown
                .glass_polarity
                .update_at(base_style, light.min(255) as u8, now),
            None => shown.glass_polarity.tick_at(base_style, now),
        };
        if change.changed() {
            shown.glass_snap |= change.snaps();
            redescribe = true;
        }
        wake_at = merge_wake(wake_at, shown.glass_polarity.next_wake());
    }
    let (popup_redescribe, popup_wake) = poll_popup_glass(
        &mut shown.drawn.popups,
        &mut shown.root,
        &shown.drawn.text_actions,
        base_style,
        now,
    );
    redescribe |= popup_redescribe;
    wake_at = merge_wake(wake_at, popup_wake);
    (redescribe, wake_at)
}

fn reset_popup_polarities(popups: &mut [Popup]) {
    for popup in popups {
        popup.glass_polarity.reset();
        popup.glass_snap = false;
        reset_popup_polarities(&mut popup.drawn.popups);
    }
}

fn poll_popup_glass<M: Clone + 'static>(
    popups: &mut [Popup],
    root: &mut Node<M>,
    text_actions: &std::rc::Rc<std::cell::RefCell<Vec<(NodeId, crate::focus::TextAction)>>>,
    base_style: &Style,
    now: Instant,
) -> (bool, Option<Instant>) {
    let mut redescribe = false;
    let mut wake_at = None;
    for popup in popups {
        if popup.dismissed || popup.surface.closed() {
            popup.glass_polarity.reset();
            popup.glass_snap = false;
            continue;
        }
        let anchor = popup.anchor;
        let change = if popup.glass_gauged.is_some() {
            match popup.surface.behind() {
                Some(light) => {
                    popup
                        .glass_polarity
                        .update_at(base_style, light.min(255) as u8, now)
                }
                None => popup.glass_polarity.tick_at(base_style, now),
            }
        } else {
            PolarityChange::Unchanged
        };
        if change.changed() {
            popup.glass_snap |= change.snaps();
            let next_style = popup.glass_polarity.style_for(base_style);
            if !root.restyle_lazy_popover(anchor, &next_style, text_actions)
                && !super::drawn::is_tooltip_anchor(root, anchor)
            {
                redescribe = true;
            }
        }
        wake_at = merge_wake(wake_at, popup.glass_polarity.next_wake());
        if let Some(popover) = super::drawn::popover_mut(root, anchor) {
            let (child_redescribe, child_wake) = poll_popup_glass(
                &mut popup.drawn.popups,
                &mut popover.root,
                &popup.drawn.text_actions,
                base_style,
                now,
            );
            redescribe |= child_redescribe;
            wake_at = merge_wake(wake_at, child_wake);
        }
    }
    (redescribe, wake_at)
}

/// Synchronizes `meridian-canvas-v1` `gauge` rectangles for `shown` and all of
/// its open popups, cancelling gauges whenever glass is disabled, hidden,
/// leaving, covered, suspended, or has no active adaptive glass panes.
pub(crate) fn sync_shown_glass_gauge<M>(shown: &mut Shown<M>, base_style: &Style) {
    let supports_glass = matches!(
        shown.surface,
        Shell::Layer { .. } | Shell::Lock { .. } | Shell::Window { .. }
    );
    if !supports_glass {
        return;
    }
    let inactive = match &shown.surface {
        Shell::Layer { surface, .. } => surface.covered(),
        Shell::Window { surface, .. } => surface.state().suspended,
        Shell::Lock { .. } | Shell::Copy { .. } => false,
    };
    let active = surface_uses_dynamic_glass(&shown.surface, base_style)
        && !shown.hidden
        && shown.leaving.is_none()
        && !inactive
        && !shown.surface.closed();
    if shown.told_behind.is_none() {
        let wanted = active
            .then(|| {
                shown
                    .drawn
                    .size
                    .and_then(|size| active_glass_bounds(&shown.root, size))
            })
            .flatten();
        if gauge_rect_drifted(shown.glass_gauged, wanted) {
            shown.surface.showing().gauge_rect(wanted);
            shown.glass_gauged = wanted;
            if wanted.is_none() {
                shown.glass_polarity.reset();
                shown.glass_snap = false;
            }
        }
    } else if shown.glass_gauged.take().is_some() {
        shown.glass_polarity.reset();
        shown.glass_snap = false;
    }
    sync_popup_glass_gauges(&mut shown.drawn.popups, &shown.root, active);
}

fn sync_popup_glass_gauges<M>(popups: &mut [Popup], root: &Node<M>, parent_active: bool) {
    for popup in popups {
        let popup_active = parent_active && !popup.dismissed && !popup.surface.closed();
        let wanted = popup_active
            .then(|| {
                popup
                    .drawn
                    .size
                    .zip(popover_ref(root, popup.anchor))
                    .and_then(|(size, popover)| active_glass_bounds(&popover.root, size))
            })
            .flatten();
        if gauge_rect_drifted(popup.glass_gauged, wanted) {
            popup.surface.gauge_rect(wanted);
            popup.glass_gauged = wanted;
            if wanted.is_none() {
                popup.glass_polarity.reset();
                popup.glass_snap = false;
            }
        }
        if let Some(popover) = popover_ref(root, popup.anchor) {
            sync_popup_glass_gauges(&mut popup.drawn.popups, &popover.root, popup_active);
        }
    }
}

/// Immediately clears any active glass gauges on `shown` and its popups.
pub(crate) fn clear_shown_glass_gauge<M>(shown: &mut Shown<M>) {
    if shown.told_behind.is_none() && shown.glass_gauged.take().is_some() {
        shown.surface.showing().gauge_rect(None);
    }
    shown.glass_polarity.reset();
    shown.glass_snap = false;
    clear_popup_glass_gauges(&mut shown.drawn.popups);
}

pub(crate) fn clear_popup_glass_gauges(popups: &mut [Popup]) {
    for popup in popups {
        clear_single_popup_gauge(popup);
    }
}

pub(crate) fn clear_single_popup_gauge(popup: &mut Popup) {
    if popup.glass_gauged.take().is_some() {
        popup.surface.gauge_rect(None);
    }
    popup.glass_polarity.reset();
    popup.glass_snap = false;
    clear_popup_glass_gauges(&mut popup.drawn.popups);
}

pub(crate) fn popup_style_for(
    popups: &[Popup],
    anchor: Option<NodeId>,
    base_style: &Style,
) -> Style {
    if !(base_style.glass || base_style.app_glass()) {
        return *base_style;
    }
    let Some(anchor) = anchor else {
        return *base_style;
    };
    popups
        .iter()
        .find(|popup| popup.anchor == anchor)
        .map_or(*base_style, |popup| {
            popup.glass_polarity.style_for(base_style)
        })
}

#[cfg(test)]
mod tests;
