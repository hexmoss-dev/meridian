use meridian_renderer::glass::{cluster::pixels, grown, pane::Placed};

use super::cluster::Prepared;
use crate::{
    geometry::{Physical, Rectangle},
    render::OutputElement,
};

// Cap on accumulated opaque occlusion rects while culling covered glass
// clusters, keeping cross-window subtraction bounded in complex scenes.
const MAX_CULL_OPAQUE_RECTS: usize = 64;

fn push_element_opaque(
    element: &OutputElement,
    whole: Rectangle<i32, Physical>,
    out: &mut Vec<Rectangle<i32, Physical>>,
) {
    if element.alpha < 1.0 || element.opaque.is_empty() || element.hole.is_some() {
        return;
    }
    let Some(on) = element.area().and_then(|area| area.intersection(whole)) else {
        return;
    };
    for rect in element
        .opaque
        .iter()
        .filter_map(|rect| rect.intersection(on))
    {
        if out.iter().any(|existing| existing.contains_rect(rect)) {
            continue;
        }
        out.retain(|existing| !rect.contains_rect(*existing));
        if out.len() < MAX_CULL_OPAQUE_RECTS {
            out.push(rect);
        } else if let Some((idx, smallest)) = out
            .iter()
            .enumerate()
            .min_by_key(|(_, existing)| pixels(**existing))
            && pixels(rect) > pixels(*smallest)
        {
            out[idx] = rect;
        }
    }
}

fn cluster_seen_by_upper_sampler(
    visible: &[Rectangle<i32, Physical>],
    (top_index, bottom_index): (usize, usize),
    samplers: &[(usize, Option<usize>, Rectangle<i32, Physical>)],
    elements: &[OutputElement],
    whole: Rectangle<i32, Physical>,
) -> bool {
    let mut between_opaque = Vec::new();
    for &(u_behind, u_behind_end, u_needed) in samplers {
        if u_behind > top_index || u_behind_end.is_some_and(|end| bottom_index >= end) {
            continue;
        }
        let sampled: Vec<Rectangle<i32, Physical>> = visible
            .iter()
            .filter_map(|rect| rect.intersection(u_needed))
            .collect();
        if sampled.is_empty() {
            continue;
        }
        between_opaque.clear();
        for element in &elements[u_behind..top_index] {
            push_element_opaque(element, whole, &mut between_opaque);
        }
        if !Rectangle::subtract_rects_many(sampled, between_opaque.iter().copied()).is_empty() {
            return true;
        }
    }
    false
}

fn prepared_visible_extents(
    item: &Prepared,
    elements: &[OutputElement],
    whole: Rectangle<i32, Physical>,
) -> Vec<Rectangle<i32, Physical>> {
    let element = &elements[item.found.index];
    let clip = element.clip;
    let rotation = element.rotation;
    item.extents
        .iter()
        .filter_map(|&ext| {
            let local = clipped_extent(ext, clip)?;
            let bounds = match rotation {
                Some(rotation) => {
                    let rotated = rotation.bounds(local);
                    match rotation.clip {
                        Some(screen_clip) => rotated.intersection(screen_clip)?,
                        None => rotated,
                    }
                }
                None => local,
            };
            bounds.intersection(whole)
        })
        .collect()
}

pub(super) fn cull_occluded_prepared(
    prepared: Vec<Prepared>,
    elements: &[OutputElement],
    whole: Rectangle<i32, Physical>,
) -> Vec<Prepared> {
    if prepared.is_empty() {
        return prepared;
    }
    let mut order: Vec<usize> = (0..prepared.len()).collect();
    order.sort_by_key(|&idx| prepared[idx].found.index);
    let mut keep = vec![false; prepared.len()];
    let mut screen_opaque = Vec::new();
    let mut opaque_cursor = 0usize;
    let mut samplers: Vec<(usize, Option<usize>, Rectangle<i32, Physical>)> = Vec::new();

    for idx in order {
        let item = &prepared[idx];
        let elem_idx = item.found.index;
        while opaque_cursor < elem_idx {
            push_element_opaque(&elements[opaque_cursor], whole, &mut screen_opaque);
            opaque_cursor += 1;
        }
        let visible = prepared_visible_extents(item, elements, whole);
        let on_screen =
            !Rectangle::subtract_rects_many(visible.clone(), screen_opaque.iter().copied())
                .is_empty();
        let needed_by_sampler = !on_screen
            && cluster_seen_by_upper_sampler(
                &visible,
                (elem_idx, elem_idx),
                &samplers,
                elements,
                whole,
            );
        if on_screen || needed_by_sampler {
            keep[idx] = true;
            if let Some(needed) = item.needed {
                samplers.push((item.found.behind, item.found.behind_end, needed));
            }
        }
    }

    prepared
        .into_iter()
        .zip(keep)
        .filter_map(|(item, kept)| kept.then_some(item))
        .collect()
}

pub(super) fn clipped_extent(
    extent: Rectangle<i32, Physical>,
    clip: Option<Rectangle<i32, Physical>>,
) -> Option<Rectangle<i32, Physical>> {
    match clip {
        Some(clip) => extent.intersection(clip),
        None => Some(extent).filter(|rect| !rect.is_empty()),
    }
}

/// Outward pixels beyond `shape.extent()` sampled by `glass.frag` on `[top, right, bottom, left]`.
pub(super) fn outward_sample(shape: &Placed, refraction: f32) -> [i32; 4] {
    let (bezel, bend_px) = shape.bevel(refraction);
    if bend_px <= 0.0 || bezel <= 0.0 {
        return [0; 4];
    }
    // Inward bevel rays fold back into the pane; only edge spill (4 logical px)
    // plus bilinear and 4-tap supersampling footprint reach outside.
    let extra = (4.0 * shape.scale.max(1.0)).ceil() as i32 + 2;
    shape
        .runs_on()
        .map(|runs_on| if runs_on { 0 } else { extra })
}

fn side_capture_pad(shape: &Placed, blur_reach: i32, refraction: f32) -> [i32; 4] {
    let outward = outward_sample(shape, refraction);
    if blur_reach <= 0 {
        return outward;
    }
    let inward = shape.inward_sample_margin(refraction);
    let bend_reach = shape.bend_reach(refraction);
    let overshoot_y = (bend_reach - shape.rect.size.h.floor() as i32).max(0);
    let overshoot_x = (bend_reach - shape.rect.size.w.floor() as i32).max(0);
    let overshoots = [overshoot_y, overshoot_x, overshoot_y, overshoot_x];
    let runs_on = shape.runs_on();
    std::array::from_fn(|side| {
        if runs_on[side] || inward[side] <= 0 {
            outward[side] + blur_reach
        } else if overshoots[side] > 0 {
            overshoots[side].max(outward[side]) + blur_reach
        } else {
            // Primary inward bevel rays sample at least `inward[side]` inside the edge,
            // so only the outer `blur_reach - inward[side]` blur tail or the edge spill
            // footprint extends past `shape.extent()`.
            (blur_reach - inward[side]).max(outward[side])
        }
    })
}

pub(super) fn needed_area_clipped(
    placed: &[Placed],
    clip: Option<Rectangle<i32, Physical>>,
    room: Option<Rectangle<i32, Physical>>,
    blur_reach: i32,
    refraction: f32,
    whole: Rectangle<i32, Physical>,
) -> Option<Rectangle<i32, Physical>> {
    let mut max_pad = blur_reach;
    let mut merged: Option<Rectangle<i32, Physical>> = None;
    for shape in placed {
        let [top, right, bottom, left] = side_capture_pad(shape, blur_reach, refraction);
        max_pad = max_pad.max(top).max(right).max(bottom).max(left);
        let Some(ext) = clipped_extent(shape.extent().to_i32_up(), clip) else {
            continue;
        };
        let rect = Rectangle::new(
            (ext.loc.x - left, ext.loc.y - top).into(),
            (ext.size.w + left + right, ext.size.h + top + bottom).into(),
        );
        merged = Some(merged.map_or(rect, |acc| acc.merge(rect)));
    }
    if let Some(room) = room {
        let rect = grown(room, max_pad);
        merged = Some(merged.map_or(rect, |acc| acc.merge(rect)));
    }
    merged?.intersection(whole)
}
