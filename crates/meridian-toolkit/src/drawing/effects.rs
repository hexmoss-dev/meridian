//! Frosted glass and shadows drawn round and under a canvas's panes.

use std::sync::atomic::Ordering;

use meridian_renderer::{
    canvas::{self, Painting, Spot, model::Pace},
    geometry::{Physical, Rectangle, Scale},
    glass::{
        SLACK,
        backdrop::Backdrop,
        blur_unit, evened, grown,
        pane::{Pane, derived_refraction, glass_thickness, match_glass_tint},
        reach, thinned,
    },
    rounded::{Radii, RoundedRect},
    scene::Id,
};
use meridian_vulkan::Renderer;

use super::{Bounds, CLEAR, Frame, Frosted, OwnCanvas, framed};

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
        elements: &mut Vec<meridian_renderer::OutputElement>,
        panes: &[canvas::GlassPane],
        renderer: &mut Renderer,
        window: Rectangle<i32, Physical>,
        scale: f64,
        defer_corners: bool,
    ) {
        let clarity = self.drawing.look.borrow().clarity;
        let refraction = derived_refraction(clarity);
        let mut frosted = self.frosted.borrow_mut();
        frosted.retain(|pane, _| panes.iter().any(|shown| shown.id == *pane));
        for pane in panes {
            if pane.behind_window {
                frosted.remove(&pane.id);
                continue;
            }
            let Some(index) = elements.iter().position(|element| element.id == pane.id) else {
                continue;
            };
            let blur = thinned(pane.frost, f64::from(clarity), scale);
            let clip = elements[index].clip;
            let Some(window) = clip.map_or(Some(window), |cut| cut.intersection(window)) else {
                frosted.remove(&pane.id);
                continue;
            };
            let pane_bounds = pane.placed.extent().to_i32_up();
            if pane_bounds.intersection(window).is_none() {
                frosted.remove(&pane.id);
                continue;
            }
            let behind = (index + 1 + pane.skip_below).min(elements.len());
            let bent_reach = pane.placed.bend_reach(refraction);
            let needed = grown(pane_bounds, reach(blur.0, blur.1) + bent_reach)
                .intersection(window)
                .filter(|needed| {
                    elements[behind..]
                        .iter()
                        .filter_map(meridian_renderer::OutputElement::area)
                        .any(|area| area.overlaps(*needed))
                });
            let Some(needed) = needed else {
                frosted.remove(&pane.id);
                continue;
            };
            let Some(kept) =
                ensure_frosted_backdrop(&mut frosted, pane.id, renderer, needed, window, blur)
            else {
                continue;
            };
            if let Err(error) = kept
                .backdrop
                .update(renderer, &elements[behind..], needed, CLEAR)
            {
                tracing::warn!("cannot blur under glass: {error}");
                continue;
            }
            let tint = if index > 0 {
                let matched = match_glass_tint(&elements[index - 1], &pane.placed, clip);
                if matched.is_some() {
                    let fill = &mut elements[index - 1];
                    fill.geometry.size = (0, 0).into();
                    fill.opaque.clear();
                    fill.hole = None;
                    fill.alpha = 0.0;
                }
                matched.unwrap_or([0.0; 4])
            } else {
                [0.0; 4]
            };
            let backdrop = &kept.backdrop;
            let mut glass = Pane {
                id: pane.id,
                inside_id: kept.inside,
                blur: backdrop.blurred().clone(),
                history: backdrop.history.clone(),
                area: backdrop.area,
                shape: pane.placed,
                contrast: pane.contrast,
                clarity,
                refraction,
                thickness: glass_thickness(pane.frost),
                white: 1.0,
                rimmed: pane.contrast != meridian_renderer::glass::Contrast::None
                    || pane.frost == 0,
                lens: pane.frost == 0,
                clip: (!defer_corners).then_some(pane.clip).flatten(),
                normalize_alpha: false,
                behind: None,
                tint,
            }
            .elements();
            // What the canvas draws under it may leave some of the blur
            // clear, where what is behind the surface shows.
            for element in &mut glass {
                element.opaque.clear();
                if let Some(cut) = clip {
                    element.clip_to(cut);
                }
            }
            elements.splice(index..=index, glass);
        }
    }

    pub(super) fn glass(
        &self,
        elements: &mut Vec<meridian_renderer::OutputElement>,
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
        let frosted = self.frosted.borrow();
        let behind: Vec<(&canvas::GlassPane, Option<Rectangle<i32, Physical>>)> = panes
            .iter()
            .filter(|pane| {
                pane.behind_window || (pane.frost > 0 && !frosted.contains_key(&pane.id))
            })
            .filter_map(|pane| {
                let clip = elements
                    .iter()
                    .find(|element| element.id == pane.id)
                    .and_then(|element| element.clip);
                if let Some(cut) = clip
                    && pane.placed.extent().to_i32_up().intersection(cut).is_none()
                {
                    return None;
                }
                Some((pane, clip))
            })
            .collect();
        let mut bases = self.bases.borrow_mut();
        bases.retain(|pane, _| behind.iter().any(|(shown, _)| shown.id == *pane));
        if let Some((manager, _)) = blurs {
            let region: Vec<Bounds> = behind
                .iter()
                .flat_map(|(pane, clip)| clipped_strips(&pane.shape, *clip, scale))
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
            for (pane, clip) in &behind {
                let Some(veil) = pane.contrast.veil() else {
                    continue;
                };
                let id = *bases.entry(pane.id).or_default();
                let replacement = glass_base_element(id, pane, *clip, scale, defer_corners, veil);
                replace_or_push(elements, pane.id, replacement);
            }
            return;
        }
        if let Some(effect) = self.effect.borrow_mut().take() {
            effect.destroy();
            self.blurred.borrow_mut().clear();
        }
        let fallback = drawing.look.borrow().glass;
        for (pane, clip) in &behind {
            let index = elements.iter().position(|element| element.id == pane.id);
            let color = fuse_glass_fallback(elements, index, pane, *clip, fallback);
            let id = *bases.entry(pane.id).or_default();
            let replacement = glass_base_element(id, pane, *clip, scale, defer_corners, color);
            replace_or_push(elements, pane.id, replacement);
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

fn ensure_frosted_backdrop<'a>(
    frosted: &'a mut std::collections::HashMap<Id, Frosted>,
    id: Id,
    renderer: &mut Renderer,
    needed: Rectangle<i32, Physical>,
    window: Rectangle<i32, Physical>,
    blur: (u32, f32),
) -> Option<&'a mut Frosted> {
    let fits = frosted.get(&id).is_some_and(|kept| {
        let backdrop = &kept.backdrop;
        backdrop.can_serve_blur(blur) && backdrop.area.contains_rect(needed)
    });
    if !fits {
        let area = grown(needed, SLACK).intersection(window).unwrap_or(needed);
        match Backdrop::new(
            renderer,
            evened(area, blur_unit(blur.0, blur.1), window),
            blur,
        ) {
            Ok(backdrop) => {
                let inside = frosted.remove(&id).map_or_else(Id::new, |kept| kept.inside);
                frosted.insert(id, Frosted { backdrop, inside });
            }
            Err(error) => {
                tracing::warn!("cannot blur under glass: {error}");
                return None;
            }
        }
    }
    let kept = frosted.get_mut(&id)?;
    if let Err(error) = kept.backdrop.set_blur(renderer, blur) {
        tracing::warn!("cannot update glass blur: {error}");
        return None;
    }
    Some(kept)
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
        pane.shape.opacity,
    )
    .element(scale);
    if let Some(cut) = clip {
        element.clip_to(cut);
    }
    element
}

fn fuse_glass_fallback(
    elements: &mut [meridian_renderer::OutputElement],
    index: Option<usize>,
    pane: &canvas::GlassPane,
    clip: Option<Rectangle<i32, Physical>>,
    fallback: [f32; 4],
) -> [f32; 4] {
    let Some(index) = index.filter(|&i| i > 0) else {
        return fallback;
    };
    let Some(tint) = match_glass_tint(&elements[index - 1], &pane.placed, clip) else {
        return fallback;
    };
    let fill = &mut elements[index - 1];
    fill.geometry.size = (0, 0).into();
    fill.opaque.clear();
    fill.hole = None;
    fill.alpha = 0.0;
    let inv = 1.0 - tint[3];
    [
        tint[0] + fallback[0] * inv,
        tint[1] + fallback[1] * inv,
        tint[2] + fallback[2] * inv,
        tint[3] + fallback[3] * inv,
    ]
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
