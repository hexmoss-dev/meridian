//! Frosted glass and shadows drawn round and under a canvas's panes.

mod backdrops;
mod cluster;

use std::{collections::HashSet, sync::atomic::Ordering, time::Instant};

use meridian_renderer::{
    OutputElement,
    canvas::{self, Painting, Spot, model::Pace},
    geometry::{Physical, Rectangle, Scale},
    glass::{
        cluster::uniform_solid_below,
        grown,
        pane::{Pane, derived_refraction, fuse_glass_fallback, glass_thickness, match_glass_tint},
        reach,
    },
    rounded::{Radii, RoundedRect},
    scene::Id,
};
use meridian_vulkan::Renderer;

pub(super) use self::backdrops::FrostState;
use self::{
    backdrops::BackdropFit,
    cluster::{
        PaneCluster, PreparedPane, build_clusters, opaque_covers_rect, prepare_panes,
        shift_clusters,
    },
};
use super::{Bounds, CLEAR, Frame, OwnCanvas, framed};

struct BehindPane<'a> {
    pane: &'a canvas::GlassPane,
    clip: Option<Rectangle<i32, Physical>>,
    alpha: f32,
}

impl OwnCanvas {
    /// Puts the blur of what the canvas draws under each of `panes` in
    /// place of the pane's mark among `elements`, the lowest pane first, so
    /// that one over another blurs it too. Only what is within `window`,
    /// and within the cut of the group a pane is in, is blurred, and the
    /// blur runs on at their edges as it is there: what is round them is
    /// not behind the glass. A pane with nothing of the canvas under it
    /// shows what is behind the surface alone.
    pub(super) fn frost(
        &self,
        elements: &mut Vec<OutputElement>,
        panes: &[canvas::GlassPane],
        renderer: &mut Renderer,
        window: Rectangle<i32, Physical>,
        scale: f64,
        defer_corners: bool,
    ) {
        let clarity = self.drawing.look.borrow().clarity;
        let refraction = derived_refraction(clarity);
        let resizing = self.resizing.get();
        let now = Instant::now();
        let mut frosted = self.frosted.borrow_mut();
        frosted.clear_frosted_panes();
        let prepared = prepare_panes(elements, panes, window, (clarity, refraction, scale));
        let existing = frosted.existing_areas();
        let mut clusters = build_clusters(prepared, elements, &existing);
        let mut active_anchors = HashSet::with_capacity(clusters.len());
        let mut active_panes = HashSet::with_capacity(panes.len());
        for idx in 0..clusters.len() {
            let spliced = frost_cluster(
                &mut frosted,
                renderer,
                elements,
                &clusters[idx],
                (window, clarity, refraction, defer_corners, resizing, now),
                (&mut active_anchors, &mut active_panes),
            );
            if !spliced.is_empty() && idx + 1 < clusters.len() {
                shift_clusters(&mut clusters[idx + 1..], &spliced);
            }
        }
        frosted.retain_active(&active_anchors, &active_panes, now);
    }

    pub(super) fn glass(
        &self,
        elements: &mut Vec<OutputElement>,
        panes: &[canvas::GlassPane],
        scale: Scale<f64>,
        defer_corners: bool,
    ) {
        let drawing = &*self.drawing;
        let blurs = drawing
            .bound
            .effects
            .as_ref()
            .filter(|(_, blurs)| blurs.load(Ordering::Relaxed));
        let (window_behind, unfrosted_intra) =
            collect_unfrosted_panes(elements, panes, &self.frosted.borrow());
        let mut bases = self.bases.borrow_mut();
        bases.retain(|pane, _| {
            window_behind
                .iter()
                .chain(unfrosted_intra.iter())
                .any(|shown| shown.pane.id == *pane)
        });
        let fallback = drawing.look.borrow().glass;
        // Intra-window glass cannot be blurred by `ext_background_effect`
        // (which samples behind the window), so unfrosted intra-window panes
        // always take the opaque fallback backing.
        apply_fallback_panes(
            elements,
            &mut bases,
            &unfrosted_intra,
            scale,
            defer_corners,
            fallback,
        );
        if let Some((manager, _)) = blurs {
            self.apply_behind_blur_effect(
                manager,
                elements,
                &mut bases,
                &window_behind,
                scale,
                defer_corners,
            );
            return;
        }
        self.clear_behind_effect();
        apply_fallback_panes(
            elements,
            &mut bases,
            &window_behind,
            scale,
            defer_corners,
            fallback,
        );
    }

    fn clear_behind_effect(&self) {
        if let Some(effect) = self.effect.borrow_mut().take() {
            effect.destroy();
            self.blurred.borrow_mut().clear();
        }
    }

    fn apply_behind_blur_effect(
        &self,
        manager: &wayland_protocols::ext::background_effect::v1::client::ext_background_effect_manager_v1::ExtBackgroundEffectManagerV1,
        elements: &mut Vec<OutputElement>,
        bases: &mut std::collections::HashMap<Id, Id>,
        window_behind: &[BehindPane<'_>],
        scale: Scale<f64>,
        defer_corners: bool,
    ) {
        let drawing = &*self.drawing;
        let region: Vec<Bounds> = window_behind
            .iter()
            .flat_map(|entry| clipped_strips(&entry.pane.shape, entry.clip, scale))
            .collect();
        if *self.blurred.borrow() != region {
            let mut effect = self.effect.borrow_mut();
            let effect = effect.get_or_insert_with(|| {
                manager.get_background_effect(&self.surface, &drawing.handle, ())
            });
            if region.is_empty() {
                effect.set_blur_region(None);
            } else {
                let made = drawing.bound.compositor.create_region(&drawing.handle, ());
                for &(x, y, width, height) in &region {
                    made.add(x, y, width, height);
                }
                effect.set_blur_region(Some(&made));
                made.destroy();
            }
            self.blurred.replace(region);
        }
        for entry in window_behind {
            let Some(veil) = entry.pane.contrast.veil() else {
                continue;
            };
            let id = *bases.entry(entry.pane.id).or_default();
            let replacement = glass_base_element(
                id,
                entry.pane,
                entry.alpha,
                entry.clip,
                scale,
                defer_corners,
                veil,
            );
            replace_or_push(elements, entry.pane.id, replacement);
        }
    }

    pub(super) fn shadow(
        &self,
        frame: Frame,
        size: (u32, u32),
        scale: u32,
        renderer: &mut Renderer,
        spot: Spot,
        painting: Painting<'_>,
    ) -> Vec<meridian_renderer::OutputElement> {
        let framing = &mut *self.framing.borrow_mut();
        if framing.made_for != Some((frame, size, scale)) {
            let mut bytes = Vec::new();
            for edit in framed(frame, size, scale) {
                edit.write_within_limits(&mut bytes);
            }
            framing.model.apply(&bytes, painting.now, Pace::default());
            framing.made_for = Some((frame, size, scale));
        }
        let resources = self.drawing.resources.borrow();
        canvas::elements(&mut framing.model, &resources, renderer, spot, painting)
    }
}

struct ClusterBackdrop {
    blur: meridian_vulkan::Texture,
    history: std::rc::Rc<meridian_renderer::scene::History>,
    area: Rectangle<i32, Physical>,
    solid_opaque: bool,
}

fn frost_cluster(
    frosted: &mut FrostState,
    renderer: &mut Renderer,
    elements: &mut Vec<OutputElement>,
    cluster: &PaneCluster<'_>,
    (window, clarity, refraction, defer_corners, resizing, now): (
        Rectangle<i32, Physical>,
        f32,
        f32,
        bool,
        bool,
        Instant,
    ),
    (active_anchors, active_panes): (&mut HashSet<Id>, &mut HashSet<Id>),
) -> Vec<(usize, usize)> {
    let mut behind = cluster.behind();
    let Some(backdrop) = prepare_cluster_backdrop(
        frosted,
        renderer,
        cluster,
        &elements[behind..],
        (window, resizing, now),
    ) else {
        return Vec::new();
    };
    active_anchors.insert(cluster.anchor);
    let oversized = !window.contains_rect(backdrop.area);
    let blur_reach = reach(cluster.blur.0, cluster.blur.1);
    let mut spliced = Vec::with_capacity(cluster.members.len());
    for member in &cluster.members {
        active_panes.insert(member.pane.id);
        frosted.mark_frosted(member.pane.id);
        let inside_id = frosted.inside_id(member.pane.id);
        let added = emit_member(
            elements,
            member,
            &backdrop,
            inside_id,
            (clarity, refraction, defer_corners, oversized, blur_reach),
            behind,
        );
        if added > 0 {
            behind += added;
            spliced.push((member.index, added));
        }
    }
    spliced
}

fn prepare_cluster_backdrop(
    frosted: &mut FrostState,
    renderer: &mut Renderer,
    cluster: &PaneCluster<'_>,
    below: &[OutputElement],
    (window, resizing, now): (Rectangle<i32, Physical>, bool, Instant),
) -> Option<ClusterBackdrop> {
    if let Some(color) = uniform_solid_below(below, cluster.needed, CLEAR) {
        let backdrop = match frosted.fit_solid(
            renderer,
            cluster.anchor,
            cluster.needed,
            cluster.blur,
            color,
            now,
        ) {
            Ok(backdrop) => backdrop,
            Err(error) => {
                tracing::warn!("cannot draw solid glass: {error}");
                return None;
            }
        };
        return Some(ClusterBackdrop {
            blur: backdrop.blurred().clone(),
            history: backdrop.history.clone(),
            area: backdrop.area,
            solid_opaque: color[3] >= 1.0,
        });
    }
    let backdrop = match frosted.fit_backdrop(
        renderer,
        cluster.anchor,
        BackdropFit {
            needed: cluster.needed,
            window,
            blur: cluster.blur,
            resizing,
            now,
        },
    ) {
        Ok(backdrop) => backdrop,
        Err(error) => {
            tracing::warn!("cannot blur under glass: {error}");
            return None;
        }
    };
    if let Err(error) = backdrop.update(renderer, below, cluster.needed, CLEAR) {
        tracing::warn!("cannot blur under glass: {error}");
        return None;
    }
    Some(ClusterBackdrop {
        blur: backdrop.blurred().clone(),
        history: backdrop.history.clone(),
        area: backdrop.area,
        solid_opaque: false,
    })
}

fn fuse_member_tint(elements: &mut [OutputElement], member: &PreparedPane<'_>) -> [f32; 4] {
    if member.index == 0 {
        return [0.0; 4];
    }
    let Some(matched) = match_glass_tint(&elements[member.index - 1], &member.placed, member.clip)
    else {
        return [0.0; 4];
    };
    let fill = &mut elements[member.index - 1];
    fill.geometry.size = (0, 0).into();
    fill.opaque.clear();
    fill.hole = None;
    fill.alpha = 0.0;
    matched
}

fn clip_member_glass(
    glass: &mut [OutputElement],
    member: &PreparedPane<'_>,
    backdrop: &ClusterBackdrop,
    below: &[OutputElement],
    blur_reach: i32,
) {
    for element in glass {
        let opaque_ok = backdrop.solid_opaque
            || element.opaque.iter().all(|&rect| {
                let support = grown(rect, blur_reach)
                    .intersection(backdrop.area)
                    .unwrap_or(rect);
                opaque_covers_rect(below, support)
            });
        if !opaque_ok {
            element.opaque.clear();
        } else if let Some(cut) = member.clip {
            element.opaque.retain_mut(|rect| {
                let Some(clipped) = rect.intersection(cut) else {
                    return false;
                };
                *rect = clipped;
                true
            });
        }
        if let Some(cut) = member.clip {
            element.clip_to(cut);
        }
    }
}

fn emit_member(
    elements: &mut Vec<OutputElement>,
    member: &PreparedPane<'_>,
    backdrop: &ClusterBackdrop,
    inside_id: Id,
    (clarity, refraction, defer_corners, oversized, blur_reach): (f32, f32, bool, bool, i32),
    cluster_behind: usize,
) -> usize {
    let tint = fuse_member_tint(elements, member);
    let normalize_alpha = oversized
        && (backdrop.solid_opaque
            || opaque_covers_rect(&elements[cluster_behind..], member.needed));
    let mut glass = Pane {
        id: member.pane.id,
        inside_id,
        blur: backdrop.blur.clone(),
        history: backdrop.history.clone(),
        area: backdrop.area,
        shape: member.placed,
        contrast: member.pane.contrast,
        clarity,
        refraction,
        thickness: glass_thickness(member.pane.frost),
        white: 1.0,
        rimmed: member.pane.contrast != meridian_renderer::glass::Contrast::None
            || member.pane.frost == 0,
        lens: member.pane.frost == 0,
        clip: (!defer_corners).then_some(member.pane.clip).flatten(),
        normalize_alpha,
        behind: None,
        tint,
    }
    .elements();
    clip_member_glass(
        &mut glass,
        member,
        backdrop,
        &elements[cluster_behind..],
        blur_reach,
    );
    let added = glass.len().saturating_sub(1);
    elements.splice(member.index..=member.index, glass);
    added
}

fn strips(shape: &meridian_renderer::glass::Shape) -> Vec<Bounds> {
    let rect = shape.rect;
    let (x, y, width, height) = (rect.loc.x, rect.loc.y, rect.size.w, rect.size.h);
    if width <= 0 || height <= 0 {
        return Vec::new();
    }
    let [top_left, top_right, bottom_right, bottom_left] = shape
        .radii
        .map(|radius| radius.clamp(0, width.min(height) / 2));
    // How far in from its side a corner of `radius` is, `row` rows in from
    // its end.
    let inset = |radius: i32, row: i32| {
        if row >= radius {
            return 0;
        }
        let from = f64::from(radius - row) - 0.5;
        let radius = f64::from(radius);
        (radius - (radius * radius - from * from).max(0.0).sqrt()).round() as i32
    };
    let mut strips = Vec::new();
    let top = top_left.max(top_right);
    let bottom = bottom_left.max(bottom_right);
    for row in 0..top.min(height) {
        let (left, right) = (inset(top_left, row), inset(top_right, row));
        strips.push((x + left, y + row, width - left - right, 1));
    }
    let middle = height - top - bottom;
    if middle > 0 {
        strips.push((x, y + top, width, middle));
    }
    for row in 0..bottom.min(height - top) {
        let (left, right) = (inset(bottom_left, row), inset(bottom_right, row));
        strips.push((x + left, y + height - 1 - row, width - left - right, 1));
    }
    strips
}

fn clipped_strips(
    shape: &meridian_renderer::glass::Shape,
    clip: Option<Rectangle<i32, Physical>>,
    scale: Scale<f64>,
) -> Vec<Bounds> {
    let mut out = strips(shape);
    let Some(cut) = clip else {
        return out;
    };
    let sx = scale.x.max(1e-6);
    let sy = scale.y.max(1e-6);
    let cx0 = (f64::from(cut.loc.x) / sx).floor() as i32;
    let cy0 = (f64::from(cut.loc.y) / sy).floor() as i32;
    let cx1 = (f64::from(cut.loc.x + cut.size.w) / sx).ceil() as i32;
    let cy1 = (f64::from(cut.loc.y + cut.size.h) / sy).ceil() as i32;
    out.retain_mut(|(x, y, w, h)| {
        let x0 = (*x).max(cx0);
        let y0 = (*y).max(cy0);
        let x1 = (*x + *w).min(cx1);
        let y1 = (*y + *h).min(cy1);
        if x1 <= x0 || y1 <= y0 {
            return false;
        }
        *x = x0;
        *y = y0;
        *w = x1 - x0;
        *h = y1 - y0;
        true
    });
    out
}

fn glass_base_element(
    id: meridian_renderer::scene::Id,
    pane: &canvas::GlassPane,
    alpha: f32,
    clip: Option<Rectangle<i32, Physical>>,
    scale: Scale<f64>,
    defer_corners: bool,
    color: [f32; 4],
) -> meridian_renderer::OutputElement {
    let (rect, [top_left, top_right, bottom_right, bottom_left]) = if defer_corners {
        (
            pane.placed.rect.to_logical(scale),
            pane.placed.radii.map(|radius| (radius / scale.x).max(0.0)),
        )
    } else {
        (
            pane.shape.rect.to_f64(),
            pane.shape.radii.map(|radius| f64::from(radius.max(0))),
        )
    };
    let mut element = RoundedRect::new(
        id,
        rect,
        color,
        Radii {
            top_left,
            top_right,
            bottom_right,
            bottom_left,
        },
        pane.shape.opacity * alpha,
    )
    .element(scale);
    if let Some(cut) = clip {
        element.clip_to(cut);
    }
    element
}

fn collect_unfrosted_panes<'a>(
    elements: &[OutputElement],
    panes: &'a [canvas::GlassPane],
    frosted: &FrostState,
) -> (Vec<BehindPane<'a>>, Vec<BehindPane<'a>>) {
    let mut window_behind = Vec::new();
    let mut unfrosted_intra = Vec::new();
    for pane in panes {
        let is_unfrosted_intra =
            !pane.behind_window && pane.frost > 0 && !frosted.contains_pane(pane.id);
        if !pane.behind_window && !is_unfrosted_intra {
            continue;
        }
        let (clip, alpha) = elements
            .iter()
            .find(|element| element.id == pane.id)
            .map_or((None, 1.0), |element| (element.clip, element.alpha));
        if pane.shape.opacity * alpha <= 0.0 {
            continue;
        }
        if let Some(cut) = clip
            && pane.placed.extent().to_i32_up().intersection(cut).is_none()
        {
            continue;
        }
        let entry = BehindPane { pane, clip, alpha };
        if pane.behind_window {
            window_behind.push(entry);
        } else {
            unfrosted_intra.push(entry);
        }
    }
    (window_behind, unfrosted_intra)
}

fn apply_fallback_panes(
    elements: &mut Vec<meridian_renderer::OutputElement>,
    bases: &mut std::collections::HashMap<Id, Id>,
    entries: &[BehindPane<'_>],
    scale: Scale<f64>,
    defer_corners: bool,
    fallback: [f32; 4],
) {
    for entry in entries {
        let index = elements
            .iter()
            .position(|element| element.id == entry.pane.id);
        let placed = meridian_renderer::glass::Placed {
            opacity: entry.pane.placed.opacity * entry.alpha,
            ..entry.pane.placed
        };
        let color = fuse_glass_fallback(elements, index, &placed, entry.clip, fallback);
        let id = *bases.entry(entry.pane.id).or_default();
        let replacement = glass_base_element(
            id,
            entry.pane,
            entry.alpha,
            entry.clip,
            scale,
            defer_corners,
            color,
        );
        replace_or_push(elements, entry.pane.id, replacement);
    }
}

fn replace_or_push(
    elements: &mut Vec<meridian_renderer::OutputElement>,
    pane_id: meridian_renderer::scene::Id,
    replacement: meridian_renderer::OutputElement,
) {
    if let Some(index) = elements.iter().position(|element| element.id == pane_id) {
        elements[index] = replacement;
    } else {
        elements.push(replacement);
    }
}

#[cfg(test)]
mod tests;
