//! Per-surface dynamic shell glass: measures active glass bounds on shell
//! layers, lock surfaces, and popups via `meridian-canvas-v1` `gauge`/`behind`
//! and resolves hysteresis-held ink polarity per surface.

use std::collections::HashMap;

use meridian_canvas::NodeId;
use meridian_style::Style;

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

impl PopupStyles {
    pub(crate) fn base(base: &Style) -> Self {
        Self {
            base: *base,
            overrides: HashMap::new(),
        }
    }

    pub(crate) fn from_drawn(base: &Style, drawn: &Drawn) -> Self {
        let mut overrides = HashMap::new();
        if base.glass {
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

/// Polls incoming `behind(light)` readings on `shown` and all open popups,
/// updating per-surface hysteresis polarity. Returns `true` when `shown` or
/// any declarative popup flipped polarity and requires a fresh describe pass.
pub(crate) fn poll_shown_glass<M: Clone + 'static>(
    shown: &mut Shown<M>,
    base_style: &Style,
) -> bool {
    let eligible = base_style.glass
        && !shown.hidden
        && shown.leaving.is_none()
        && !shown.surface.closed()
        && matches!(shown.surface, Shell::Layer { .. } | Shell::Lock { .. });
    if !eligible {
        shown.glass_polarity.reset();
        reset_popup_polarities(&mut shown.drawn.popups);
        return false;
    }
    let mut redescribe = false;
    if shown.told_behind.is_none()
        && shown.glass_gauged.is_some()
        && let Some(light) = shown.surface.showing().behind()
    {
        redescribe |= shown
            .glass_polarity
            .update(base_style, light.min(255) as u8);
    }
    redescribe |= poll_popup_glass(
        &mut shown.drawn.popups,
        &mut shown.root,
        &shown.drawn.text_actions,
        base_style,
    );
    redescribe
}

fn reset_popup_polarities(popups: &mut [Popup]) {
    for popup in popups {
        popup.glass_polarity.reset();
        reset_popup_polarities(&mut popup.drawn.popups);
    }
}

fn poll_popup_glass<M: Clone + 'static>(
    popups: &mut [Popup],
    root: &mut Node<M>,
    text_actions: &std::rc::Rc<std::cell::RefCell<Vec<(NodeId, crate::focus::TextAction)>>>,
    base_style: &Style,
) -> bool {
    let mut redescribe = false;
    for popup in popups {
        if popup.dismissed || popup.surface.closed() {
            popup.glass_polarity.reset();
            continue;
        }
        let anchor = popup.anchor;
        if popup.glass_gauged.is_some()
            && let Some(light) = popup.surface.behind()
            && popup
                .glass_polarity
                .update(base_style, light.min(255) as u8)
        {
            let next_style = popup.glass_polarity.style_for(base_style);
            if !root.restyle_lazy_popover(anchor, &next_style, text_actions)
                && !super::drawn::is_tooltip_anchor(root, anchor)
            {
                redescribe = true;
            }
        }
        if let Some(popover) = super::drawn::popover_mut(root, anchor) {
            redescribe |= poll_popup_glass(
                &mut popup.drawn.popups,
                &mut popover.root,
                &popup.drawn.text_actions,
                base_style,
            );
        }
    }
    redescribe
}

/// Synchronizes `meridian-canvas-v1` `gauge` rectangles for `shown` and all of
/// its open popups, cancelling gauges whenever glass is disabled, hidden,
/// leaving, covered, or has no active glass panes.
pub(crate) fn sync_shown_glass_gauge<M>(shown: &mut Shown<M>, base_style: &Style) {
    let supports_glass = matches!(shown.surface, Shell::Layer { .. } | Shell::Lock { .. });
    if !supports_glass {
        return;
    }
    let covered = matches!(&shown.surface, Shell::Layer { surface, .. } if surface.covered());
    let active = base_style.glass
        && !shown.hidden
        && shown.leaving.is_none()
        && !covered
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
            }
        }
    } else if shown.glass_gauged.take().is_some() {
        shown.glass_polarity.reset();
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
    clear_popup_glass_gauges(&mut popup.drawn.popups);
}

pub(crate) fn popup_style_for(
    popups: &[Popup],
    anchor: Option<NodeId>,
    base_style: &Style,
) -> Style {
    if !base_style.glass {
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
