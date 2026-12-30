//! Per-surface dynamic adaptive glass: measures active floating/shell glass
//! bounds on shell layers, lock surfaces, app windows, and popups via
//! `meridian-canvas-v1` `gauge`/`behind` and resolves hysteresis- and
//! settle-guarded ink polarity per surface.

use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

use meridian_canvas::{Edit, Group, NodeData, NodeId};
use meridian_style::{BackdropPolarity, PolarityChange, Style};

use super::{Drawn, Popup, Shell, Shown, drawn::popover_ref};
use crate::{input::Frame, surface::Showing, tree::Node};

/// Minimum logical-pixel shift on any edge before an already-active glass
/// gauge rect is resent, preventing subpixel spring jitter from reallocating
/// compositor readback targets every frame.
const GAUGE_DRIFT_EPSILON: f64 = 2.0;

/// Maximum wait for the compositor's initial `behind(light)` reading before a
/// probing glass surface reveals itself in the default theme polarity anyway.
pub(crate) const PROBE_TIMEOUT: Duration = Duration::from_millis(50);

pub(crate) type GaugeRect = (f64, f64, f64, f64);

/// Maximum adaptive glass panes considered when clustering a surface's
/// backdrop gauge rect so clustering stays bounded even on deep trees.
const MAX_GAUGE_PANES: usize = 64;

/// Minimum aspect ratio of a narrow edge bar surface (such as a floating top
/// panel or dock) whose separate glass islands share one edge strip gauge.
const EDGE_STRIP_ASPECT: f64 = 3.0;

/// Maximum ratio of combined bounding-box area to sum of member pane areas
/// when merging nearby adaptive glass capsules into one gauge rect.
const MAX_CLUSTER_WASTE_RATIO: f64 = 1.5;

/// Pre-show backdrop probe lifecycle for transient adaptive glass surfaces.
///
/// Before committing its first visible root, an eligible surface commits an
/// empty `Group` root paired with its glass `gauge` rect so the compositor
/// measures what is behind it without displaying a wrong-polarity frame.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum GlassProbe {
    /// No probe started for the current visibility cycle yet.
    #[default]
    Idle,
    /// Invisible empty root and gauge committed; waiting for `behind(light)` or `deadline`.
    /// `scrim` holds `(luma, alpha)` (`0..=255`) for translucent intra-canvas
    /// scrims behind the gauged glass pane so the probe accounts for dimming
    /// before the real tree commits.
    Pending {
        node: NodeId,
        deadline: Instant,
        scrim: Option<(u8, u8)>,
    },
    /// Probe resolved (reading arrived or timed out); `node` is destroyed when
    /// the real visible root commits.
    Ready { node: NodeId },
    /// Visibility settled for this cycle; do not re-probe until hidden or covered.
    Done,
}

impl GlassProbe {
    pub(crate) const fn is_pending(self) -> bool {
        matches!(self, Self::Pending { .. })
    }

    pub(crate) const fn is_ready(self) -> bool {
        matches!(self, Self::Ready { .. })
    }

    pub(crate) const fn needs_check(self) -> bool {
        !matches!(self, Self::Done)
    }

    pub(crate) const fn needs_layout(self) -> bool {
        matches!(self, Self::Idle | Self::Pending { .. })
    }

    pub(crate) const fn deadline(self) -> Option<Instant> {
        match self {
            Self::Pending { deadline, .. } => Some(deadline),
            Self::Idle | Self::Ready { .. } | Self::Done => None,
        }
    }

    pub(crate) fn resolve_if_pending(&mut self) -> bool {
        if let Self::Pending { node, .. } = *self {
            *self = Self::Ready { node };
            return true;
        }
        false
    }

    pub(crate) fn reset_for_inactive(&mut self) {
        match *self {
            Self::Pending { node, .. } => *self = Self::Ready { node },
            Self::Ready { .. } => {}
            Self::Idle | Self::Done => *self = Self::Idle,
        }
    }

    pub(crate) fn reset(&mut self) -> Option<NodeId> {
        let node = match *self {
            Self::Pending { node, .. } | Self::Ready { node } => Some(node),
            Self::Idle | Self::Done => None,
        };
        *self = Self::Idle;
        node
    }

    pub(crate) const fn pending_scrim(self) -> Option<(u8, u8)> {
        match self {
            Self::Pending { scrim, .. } => scrim,
            Self::Idle | Self::Ready { .. } | Self::Done => None,
        }
    }

    pub(crate) fn poll_deadline(&mut self, now: Instant) -> Option<Instant> {
        let Self::Pending { deadline, .. } = *self else {
            return None;
        };
        if now >= deadline {
            self.resolve_if_pending();
            None
        } else {
            Some(deadline)
        }
    }
}

/// Runs the pre-show backdrop probe state machine before a visible draw.
/// Returns `true` while an invisible empty-root probe is active and the caller
/// must defer drawing real content until `behind(light)` arrives or times out.
#[expect(
    clippy::too_many_arguments,
    reason = "probe coordinates polarity, gauge, layout, and canvas surface state"
)]
pub(crate) fn probe_step<M>(
    probe: &mut GlassProbe,
    polarity: BackdropPolarity,
    gauged: &mut Option<GaugeRect>,
    drawn: &mut Drawn,
    surface: &dyn Showing,
    root: &Node<M>,
    size: (u32, u32),
    eligible: bool,
    now: Instant,
) -> bool {
    match *probe {
        GlassProbe::Done => false,
        GlassProbe::Ready { node } => {
            finish_probe(probe, drawn, node, eligible);
            false
        }
        GlassProbe::Pending { node, deadline, .. } => {
            if !eligible || polarity.measured().is_some() || now >= deadline {
                finish_probe(probe, drawn, node, eligible);
                return false;
            }
            let Some(wanted) = active_glass_bounds(root, size) else {
                finish_probe(probe, drawn, node, true);
                return false;
            };
            let scrim = intra_canvas_scrim(root, wanted);
            if let GlassProbe::Pending { scrim: stored, .. } = probe {
                *stored = scrim;
            }
            refresh_pending_probe(gauged, drawn, surface, size, wanted);
            true
        }
        GlassProbe::Idle => {
            if !eligible {
                return false;
            }
            if polarity.measured().is_some() {
                *probe = GlassProbe::Done;
                return false;
            }
            let Some(rect) = active_glass_bounds(root, size) else {
                *probe = GlassProbe::Done;
                return false;
            };
            let scrim = intra_canvas_scrim(root, rect);
            start_probe(probe, gauged, drawn, surface, size, rect, scrim, now);
            true
        }
    }
}

fn finish_probe(probe: &mut GlassProbe, drawn: &mut Drawn, node: NodeId, mark_done: bool) {
    drawn.pending_probe_destroy = Some(node);
    *probe = if mark_done {
        GlassProbe::Done
    } else {
        GlassProbe::Idle
    };
}

fn refresh_pending_probe(
    gauged: &mut Option<GaugeRect>,
    drawn: &mut Drawn,
    surface: &dyn Showing,
    size: (u32, u32),
    wanted: GaugeRect,
) {
    let size_changed = drawn.size != Some(size);
    let gauge_changed = gauge_rect_drifted(*gauged, Some(wanted));
    if gauge_changed {
        surface.stage_gauge_rect(Some(wanted));
        *gauged = Some(wanted);
    }
    if size_changed {
        drawn.size = Some(size);
        surface.edit(&[Edit::Size {
            width: size.0,
            height: size.1,
        }]);
    } else if gauge_changed || surface.pending() {
        surface.edit(&[]);
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "starting a probe initializes canvas root, gauge rect, scrim, and deadline together"
)]
fn start_probe(
    probe: &mut GlassProbe,
    gauged: &mut Option<GaugeRect>,
    drawn: &mut Drawn,
    surface: &dyn Showing,
    size: (u32, u32),
    rect: GaugeRect,
    scrim: Option<(u8, u8)>,
    now: Instant,
) {
    let node = drawn.ids.take();
    drawn.root = None;
    drawn.size = Some(size);
    surface.stage_gauge_rect(Some(rect));
    *gauged = Some(rect);
    surface.edit(&[
        Edit::Size {
            width: size.0,
            height: size.1,
        },
        Edit::Node {
            id: node,
            node: NodeData::Group(Group::default()),
        },
        Edit::Root(Some(node)),
    ]);
    *probe = GlassProbe::Pending {
        node,
        deadline: now + PROBE_TIMEOUT,
        scrim,
    };
}

fn fold_scrim_light(raw_light: u8, scrim: Option<(u8, u8)>) -> u8 {
    let Some((luma, alpha)) = scrim else {
        return raw_light;
    };
    let a = f32::from(alpha) / 255.0;
    let out = f32::from(luma) * a + f32::from(raw_light) * (1.0 - a);
    out.round().clamp(0.0, 255.0) as u8
}

struct ScrimState {
    luma: f32,
    alpha: f32,
    reached_glass: bool,
}

fn rect_covers_center((x0, y0, x1, y1): (f64, f64, f64, f64), target: GaugeRect) -> bool {
    let cx = target.0 + target.2 * 0.5;
    let cy = target.1 + target.3 * 0.5;
    x0 <= cx && cx <= x1 && y0 <= cy && cy <= y1
}

fn walk_intra_canvas_backdrop<M>(
    node: &Node<M>,
    parent: Frame,
    parent_opacity: f32,
    target: GaugeRect,
    state: &mut ScrimState,
) {
    if state.reached_glass || node.look.opacity <= 0.0 {
        return;
    }
    let opacity = parent_opacity * node.look.opacity;
    let frame = parent.of(node);
    let width = f64::from(node.place.width * frame.scale);
    let height = f64::from(node.place.height * frame.scale);
    let rect = (
        f64::from(frame.x),
        f64::from(frame.y),
        f64::from(frame.x) + width,
        f64::from(frame.y) + height,
    );
    let overlaps_target = rect.2 > target.0
        && rect.0 < target.0 + target.2
        && rect.3 > target.1
        && rect.1 < target.1 + target.3;
    if overlaps_target
        && let Some(glass) = node.look.glass
        && !glass.behind_window
        && glass.frost > 0
        && glass.contrast.is_adaptive()
        && !node.look.touched_only
    {
        state.reached_glass = true;
        return;
    }
    if width > 0.0 && height > 0.0 && rect_covers_center(rect, target) {
        let fill_color = match node.look.fill {
            Some(crate::view::Fill::Paint(crate::view::Paint::Color(color))) => Some(color),
            Some(crate::view::Fill::Gradient { top, bottom }) => Some([
                f32::midpoint(top[0], bottom[0]),
                f32::midpoint(top[1], bottom[1]),
                f32::midpoint(top[2], bottom[2]),
                f32::midpoint(top[3], bottom[3]),
            ]),
            _ => None,
        };
        if let Some([r, g, b, a]) = fill_color {
            let eff_a = (a * opacity).clamp(0.0, 1.0);
            if eff_a > 0.0 {
                let luma = (0.2126 * r + 0.7152 * g + 0.0722 * b).clamp(0.0, 1.0);
                let out_a = eff_a + state.alpha * (1.0 - eff_a);
                if out_a > 0.0 {
                    state.luma = (luma * eff_a + state.luma * state.alpha * (1.0 - eff_a)) / out_a;
                    state.alpha = out_a;
                }
            }
        }
    }
    for (idx, child) in node
        .children
        .iter()
        .enumerate()
        .filter(|(_, child)| node.shown.shows(child))
    {
        walk_intra_canvas_backdrop(child, frame.within_child(node, idx), opacity, target, state);
        if state.reached_glass {
            return;
        }
    }
}

fn intra_canvas_scrim<M>(root: &Node<M>, target: GaugeRect) -> Option<(u8, u8)> {
    let mut state = ScrimState {
        luma: 0.0,
        alpha: 0.0,
        reached_glass: false,
    };
    walk_intra_canvas_backdrop(root, Frame::SURFACE, 1.0, target, &mut state);
    if state.alpha <= 0.0 {
        return None;
    }
    let luma = (state.luma * 255.0).round().clamp(0.0, 255.0) as u8;
    let alpha = (state.alpha * 255.0).round().clamp(0.0, 255.0) as u8;
    (alpha > 0).then_some((luma, alpha))
}

pub(crate) fn next_probe_wake<M>(shown: &[Shown<M>]) -> Option<Instant> {
    let mut wake = None;
    for entry in shown {
        wake = merge_wake(wake, entry.glass_probe.deadline());
        wake = merge_wake(wake, next_popup_probe_wake(&entry.drawn.popups));
    }
    wake
}

fn next_popup_probe_wake(popups: &[Popup]) -> Option<Instant> {
    let mut wake = None;
    for popup in popups {
        wake = merge_wake(wake, popup.glass_probe.deadline());
        wake = merge_wake(wake, next_popup_probe_wake(&popup.drawn.popups));
    }
    wake
}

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
/// the dominant cluster of active adaptive glass panes inside `root`, clipped
/// to `surface_size` and rounded outward to whole logical pixels. Excludes
/// hover-only (`touched_only`) panes and refuses to bridge large empty or
/// opaque gaps between disconnected chrome clusters.
pub(crate) fn active_glass_bounds<M>(
    root: &Node<M>,
    surface_size: (u32, u32),
) -> Option<GaugeRect> {
    let (limit_w, limit_h) = (f64::from(surface_size.0), f64::from(surface_size.1));
    if limit_w <= 0.0 || limit_h <= 0.0 {
        return None;
    }
    let mut panes = Vec::new();
    collect_glass_bounds(root, Frame::SURFACE, (limit_w, limit_h), &mut panes);
    let (min_x, min_y, max_x, max_y) = dominant_glass_cluster(panes, (limit_w, limit_h))?;
    let x = min_x.floor().clamp(0.0, limit_w);
    let y = min_y.floor().clamp(0.0, limit_h);
    let right = max_x.ceil().clamp(x, limit_w);
    let bottom = max_y.ceil().clamp(y, limit_h);
    let width = right - x;
    let height = bottom - y;
    (width > 0.0 && height > 0.0).then_some((x, y, width, height))
}

struct ClusterMerge {
    first: usize,
    second: usize,
    ratio: f64,
    union: (f64, f64, f64, f64),
    area: f64,
}

fn edge_strip_union(
    panes: &[(f64, f64, f64, f64)],
    (limit_w, limit_h): (f64, f64),
) -> Option<(f64, f64, f64, f64)> {
    let horizontal = limit_w >= EDGE_STRIP_ASPECT * limit_h;
    let vertical = limit_h >= EDGE_STRIP_ASPECT * limit_w;
    if panes.len() < 2 || (!horizontal && !vertical) {
        return None;
    }
    let mut union = panes[0];
    let mut max_w = union.2 - union.0;
    let mut max_h = union.3 - union.1;
    for &rect in &panes[1..] {
        union = (
            union.0.min(rect.0),
            union.1.min(rect.1),
            union.2.max(rect.2),
            union.3.max(rect.3),
        );
        max_w = max_w.max(rect.2 - rect.0);
        max_h = max_h.max(rect.3 - rect.1);
    }
    let same_band = if horizontal {
        (union.3 - union.1) <= MAX_CLUSTER_WASTE_RATIO * max_h
    } else {
        (union.2 - union.0) <= MAX_CLUSTER_WASTE_RATIO * max_w
    };
    same_band.then_some(union)
}

type RectBounds = (f64, f64, f64, f64);
type GlassCluster = (RectBounds, f64);

fn merge_cluster_pair(
    first: usize,
    second: usize,
    clusters: &[GlassCluster],
) -> Option<ClusterMerge> {
    let (a, area_a) = clusters[first];
    let (b, area_b) = clusters[second];
    let union = (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3));
    let union_area = (union.2 - union.0) * (union.3 - union.1);
    let combined = area_a + area_b;
    if combined <= 0.0 || union_area > MAX_CLUSTER_WASTE_RATIO * combined {
        return None;
    }
    Some(ClusterMerge {
        first,
        second,
        ratio: union_area / combined,
        union,
        area: combined.min(union_area),
    })
}

fn best_cluster_merge(clusters: &[GlassCluster]) -> Option<ClusterMerge> {
    (0..clusters.len())
        .flat_map(|first| {
            ((first + 1)..clusters.len())
                .filter_map(move |second| merge_cluster_pair(first, second, clusters))
        })
        .min_by(|a, b| a.ratio.total_cmp(&b.ratio))
}

fn dominant_glass_cluster(
    panes: Vec<(f64, f64, f64, f64)>,
    surface_size: (f64, f64),
) -> Option<(f64, f64, f64, f64)> {
    if panes.is_empty() {
        return None;
    }
    if let Some(strip) = edge_strip_union(&panes, surface_size) {
        return Some(strip);
    }
    let mut clusters: Vec<((f64, f64, f64, f64), f64)> = panes
        .into_iter()
        .map(|rect| (rect, (rect.2 - rect.0) * (rect.3 - rect.1)))
        .collect();
    while let Some(merged) = best_cluster_merge(&clusters) {
        clusters[merged.first] = (merged.union, merged.area);
        clusters.swap_remove(merged.second);
    }
    clusters
        .into_iter()
        .max_by(|(a_rect, a_area), (b_rect, b_area)| {
            a_area
                .total_cmp(b_area)
                .then_with(|| b_rect.1.total_cmp(&a_rect.1))
                .then_with(|| b_rect.0.total_cmp(&a_rect.0))
        })
        .map(|(rect, _)| rect)
}

fn is_locked_glass_scope(scope: Option<crate::view::GlassScope>) -> bool {
    matches!(
        scope,
        Some(
            crate::view::GlassScope::Scheme
                | crate::view::GlassScope::Light
                | crate::view::GlassScope::Dark
        )
    )
}

fn adaptive_glass_rect<M>(
    node: &Node<M>,
    frame: Frame,
    (limit_w, limit_h): (f64, f64),
) -> Option<(f64, f64, f64, f64)> {
    let glass = node.look.glass?;
    if glass.behind_window
        || glass.frost == 0
        || !glass.contrast.is_adaptive()
        || node.look.touched_only
    {
        return None;
    }
    let width = f64::from(node.place.width * frame.scale);
    let height = f64::from(node.place.height * frame.scale);
    if width <= 0.0 || height <= 0.0 {
        return None;
    }
    let x0 = f64::from(frame.x).clamp(0.0, limit_w);
    let y0 = f64::from(frame.y).clamp(0.0, limit_h);
    let x1 = (f64::from(frame.x) + width).clamp(0.0, limit_w);
    let y1 = (f64::from(frame.y) + height).clamp(0.0, limit_h);
    (x1 > x0 && y1 > y0).then_some((x0, y0, x1, y1))
}

fn is_occluding_modal<M>(shown: &crate::tree::Shown<M>, child: &Node<M>) -> bool {
    shown.shows(child)
        && child.holds.modal
        && child.leaving.is_none()
        && child.look.opacity > 0.0
        && !child.handlers.insensitive()
}

fn overlay_visible_start<M>(node: &Node<M>) -> usize {
    if !matches!(node.shown, crate::tree::Shown::Overlay) {
        return 0;
    }
    node.children
        .iter()
        .enumerate()
        .rev()
        .find_map(|(idx, child)| is_occluding_modal(&node.shown, child).then_some(idx))
        .unwrap_or(0)
}

fn collect_glass_bounds<M>(
    node: &Node<M>,
    parent: Frame,
    limit: (f64, f64),
    panes: &mut Vec<(f64, f64, f64, f64)>,
) {
    if node.look.opacity <= 0.0
        || is_locked_glass_scope(node.look.glass_scope)
        || panes.len() >= MAX_GAUGE_PANES
    {
        return;
    }
    let frame = parent.of(node);
    if let Some(rect) = adaptive_glass_rect(node, frame, limit) {
        panes.push(rect);
    }
    let start = overlay_visible_start(node);
    for (idx, child) in node
        .children
        .iter()
        .enumerate()
        .skip(start)
        .filter(|(_, child)| node.shown.shows(child))
    {
        if panes.len() >= MAX_GAUGE_PANES {
            return;
        }
        collect_glass_bounds(child, frame.within_child(node, idx), limit, panes);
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

fn surface_inactive<M>(shown: &Shown<M>) -> bool {
    match &shown.surface {
        Shell::Layer { surface, .. } => surface.covered(),
        Shell::Window { surface, .. } => surface.state().suspended,
        Shell::Lock { .. } | Shell::Copy { .. } => false,
    }
}

fn surface_structurally_eligible<M>(shown: &Shown<M>, base_style: &Style) -> bool {
    surface_uses_dynamic_glass(&shown.surface, base_style)
        && !shown.hidden
        && shown.leaving.is_none()
        && !shown.surface.closed()
}

pub(crate) fn preserves_polarity_while_inactive<M>(shown: &Shown<M>, base_style: &Style) -> bool {
    surface_structurally_eligible(shown, base_style)
        && surface_inactive(shown)
        && shown.drawn.root.is_some()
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
    let eligible = surface_structurally_eligible(shown, base_style);
    let inactive = surface_inactive(shown);
    if !eligible || (inactive && shown.drawn.root.is_none()) {
        shown.glass_polarity.reset();
        shown.glass_snap = false;
        shown.glass_probe.reset_for_inactive();
        reset_popup_polarities(&mut shown.drawn.popups);
        return (false, None);
    }
    if inactive {
        shown.glass_polarity.follow_scheme(base_style);
        shown.glass_snap = false;
        reset_popup_polarities(&mut shown.drawn.popups);
        return (false, None);
    }
    let mut redescribe = false;
    let mut wake_at = None;
    if shown.told_behind.is_none() && shown.glass_gauged.is_some() {
        let was_pending = shown.glass_probe.is_pending();
        let pending_scrim = shown.glass_probe.pending_scrim();
        let change = match shown.surface.showing().behind() {
            Some(light) => {
                let effective = fold_scrim_light(light.min(255) as u8, pending_scrim);
                shown.glass_polarity.update_at(base_style, effective, now)
            }
            None => shown.glass_polarity.tick_at(base_style, now),
        };
        if was_pending && shown.glass_polarity.measured().is_some() {
            shown.glass_probe.resolve_if_pending();
            let resolved = shown.glass_polarity.style_for(base_style);
            if shown.drawn.style.is_some_and(|was| was != resolved) {
                shown.glass_snap = true;
                redescribe = true;
            }
        } else {
            wake_at = merge_wake(wake_at, shown.glass_probe.poll_deadline(now));
        }
        if change.changed() {
            shown.glass_snap |= change.snaps();
            redescribe = true;
        }
        wake_at = merge_wake(wake_at, shown.glass_polarity.next_wake());
    } else {
        wake_at = merge_wake(wake_at, shown.glass_probe.poll_deadline(now));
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
        popup.glass_probe.reset_for_inactive();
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
            popup.glass_probe.reset_for_inactive();
            continue;
        }
        let anchor = popup.anchor;
        let was_pending = popup.glass_probe.is_pending();
        let pending_scrim = popup.glass_probe.pending_scrim();
        let change = if popup.glass_gauged.is_some() {
            match popup.surface.behind() {
                Some(light) => {
                    let effective = fold_scrim_light(light.min(255) as u8, pending_scrim);
                    popup.glass_polarity.update_at(base_style, effective, now)
                }
                None => popup.glass_polarity.tick_at(base_style, now),
            }
        } else {
            PolarityChange::Unchanged
        };
        if was_pending && popup.glass_polarity.measured().is_some() {
            popup.glass_probe.resolve_if_pending();
        } else {
            wake_at = merge_wake(wake_at, popup.glass_probe.poll_deadline(now));
        }
        let next_style = popup.glass_polarity.style_for(base_style);
        let style_mismatch = popup.glass_polarity.measured().is_some()
            && popover_ref(root, anchor).is_some_and(|popover| {
                (popover.lazy || super::drawn::is_tooltip_anchor(root, anchor))
                    && popover.styled_with.as_deref() != Some(&next_style)
            });
        if change.changed() || style_mismatch {
            popup.glass_snap |= change.snaps() || (was_pending && style_mismatch);
            if !root.restyle_lazy_popover(anchor, &next_style, text_actions)
                && !root.restyle_tooltip(anchor, &next_style)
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

/// Whether `shown` currently wants an adaptive glass backdrop gauge.
pub(crate) fn shown_glass_gauge_active<M>(shown: &Shown<M>, base_style: &Style) -> bool {
    let supports_glass = matches!(
        shown.surface,
        Shell::Layer { .. } | Shell::Lock { .. } | Shell::Window { .. }
    );
    supports_glass && surface_structurally_eligible(shown, base_style) && !surface_inactive(shown)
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
    let active = shown_glass_gauge_active(shown, base_style);
    // ext-session-lock-v1 rejects commits without a mapped buffer, so lock
    // surfaces stage gauge updates atomically on real drawn frames only.
    if matches!(shown.surface, Shell::Lock { .. }) {
        if !active && shown.glass_gauged.take().is_some() {
            shown.glass_polarity.reset();
            shown.glass_snap = false;
        }
        sync_popup_glass_gauges(&mut shown.drawn.popups, &shown.root, active);
        return;
    }
    let preserve_polarity = preserves_polarity_while_inactive(shown, base_style);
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
                if !preserve_polarity {
                    shown.glass_polarity.reset();
                }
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
    let probe_node = shown.glass_probe.reset();
    if matches!(shown.surface, Shell::Lock { .. }) {
        if let Some(node) = probe_node {
            shown.drawn.ids.release(node);
        }
        shown.glass_gauged = None;
        shown.glass_polarity.reset();
        shown.glass_snap = false;
        clear_popup_glass_gauges(&mut shown.drawn.popups);
        return;
    }
    if let Some(node) = probe_node
        && !shown.surface.closed()
    {
        if shown.told_behind.is_none() && shown.glass_gauged.take().is_some() {
            shown.surface.showing().stage_gauge_rect(None);
        }
        shown
            .surface
            .showing()
            .edit(&[Edit::Root(None), Edit::Destroy(node)]);
        shown.drawn.ids.release(node);
        shown.drawn.ids.sent();
    } else if shown.told_behind.is_none() && shown.glass_gauged.take().is_some() {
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
    let _ = popup.glass_probe.reset();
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
