//! Rounded window clipping for canvases: immediate corner compositing for
//! non-glass corners and post-glass corner compositing when stacked runs or
//! glass panes overlap a corner.

use meridian_vulkan::Renderer;

use super::{
    Spot,
    layer::{Layer, Look},
    model::Model,
    surface::{marker, runs},
};
use crate::{
    OutputElement,
    geometry::{Physical, Rectangle},
    rounded::Radii,
    scene::{Id, Rotation},
};

type CornerSlots = [Option<Rectangle<i32, Physical>>; 4];

struct CornerPlan<'a> {
    immediate: CornerSlots,
    deferred: CornerSlots,
    keep_region: &'a [Rectangle<i32, Physical>],
    deferred_rects: &'a [Rectangle<i32, Physical>],
    bounds: Rectangle<i32, Physical>,
}

/// Window corners deferred past glass resolution so every layer and glass pane
/// overlapping a corner is composited once under a single rounded mask.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PendingCorners {
    pub(super) whole: Rectangle<i32, Physical>,
    pub(super) radii: Radii,
    pub(super) corners: CornerSlots,
}

/// Element slice replaced by [`shape_corners`] in the output scene list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CornerSplice {
    pub start: usize,
    pub old_len: usize,
    pub new_len: usize,
}

impl CornerSplice {
    /// Net change in element count (`new_len - old_len`).
    #[must_use]
    pub const fn delta(self) -> isize {
        self.new_len.cast_signed() - self.old_len.cast_signed()
    }
}

pub(super) fn clip_glass_to_window(
    canvas: &mut Model,
    (window, radii): (Rectangle<f64, Physical>, Radii),
    whole_f: Rectangle<f64, Physical>,
    spot: Spot,
) {
    let round = [
        radii.top_left,
        radii.top_right,
        radii.bottom_right,
        radii.bottom_left,
    ];
    let window_clip = (!radii.is_square()).then_some((whole_f, round));
    let logical = (
        spot.surface(window),
        round.map(|radius| radius / spot.scale.x),
    );
    let whole_rect = whole_f.to_i32_up();
    canvas.glass.retain_mut(|pane| {
        let placed = clip_pane_to_window((pane.placed.rect, pane.placed.radii), window, whole_f);
        let own = (pane.shape.rect.to_f64(), pane.shape.radii.map(f64::from));
        let (Some(placed), Some(own)) = (placed, within_window(own, logical)) else {
            return false;
        };
        (pane.placed.rect, pane.placed.radii) = placed;
        pane.room = pane.room.and_then(|room| room.intersection(whole_rect));
        pane.clip = window_clip;
        pane.shape.rect = own.0.to_i32_round();
        pane.shape.radii = own.1.map(|radius| radius.round() as i32);
        true
    });
}

/// Applies rounded window clipping directly to already-stretched run textures
/// so scaled animations (such as Overview zoom) do not allocate or re-draw
/// four per-frame corner offscreen layers as the window shrinks.
pub(super) fn round_stretched(
    canvas: &mut Model,
    renderer: &Renderer,
    drawn: Vec<OutputElement>,
    (shape, spot): ((Rectangle<f64, Physical>, Radii), Spot),
) -> Vec<OutputElement> {
    let (window, radii) = shape;
    let loc = window.loc.to_i32_round();
    let end = (window.loc + window.size.to_point()).to_i32_round();
    let whole = Rectangle::new(loc, (end - loc).to_size());
    clip_glass_to_window(canvas, shape, whole.to_f64(), spot);
    canvas.pending_corners = None;
    let floor = canvas.floor;
    let simple_corners = renderer.simple_corners;
    drawn
        .into_iter()
        .map(|element| {
            let is_marker =
                element.id == floor || canvas.glass.iter().any(|pane| pane.id == element.id);
            if is_marker {
                element.clipped(whole)
            } else {
                crate::rounded::rounded_surface(element, window, radii, false, simple_corners, None)
                    .clipped(whole)
            }
        })
        .collect()
}

fn corner_look(whole: Rectangle<i32, Physical>, radii: Radii) -> Look {
    Look {
        clip: Some((whole.to_f64(), radii)),
        blur: (0.0, 0.0),
        brightness: 1.0,
        saturation: 1.0,
        shadows: Vec::new(),
        fade: [0.0; 4],
        opacity: 1.0,
    }
}

fn bake_corner(
    layer: &mut Layer,
    renderer: &mut Renderer,
    look: &Look,
    corner: Rectangle<i32, Physical>,
    under: Vec<OutputElement>,
    out: &mut Vec<OutputElement>,
) {
    match layer.elements(renderer, under, look, (corner, false), "window corner") {
        Ok(elements) => out.extend(elements),
        Err(error) => tracing::warn!("cannot round a canvas window: {error}"),
    }
}

fn clip_direct_elements(
    inner: Vec<OutputElement>,
    keep_region: &[Rectangle<i32, Physical>],
    deferred_rects: &[Rectangle<i32, Physical>],
    out: &mut Vec<OutputElement>,
) {
    for element in inner {
        let Some(area) = element.area() else {
            continue;
        };
        for &rect in keep_region.iter().filter(|rect| rect.overlaps(area)) {
            let mut piece = element.clone().clipped(rect);
            let clipped_opaque: Vec<_> = piece
                .opaque
                .into_iter()
                .filter_map(|opaque| opaque.intersection(rect))
                .collect();
            piece.opaque = if deferred_rects.is_empty() {
                clipped_opaque
            } else {
                Rectangle::subtract_rects_many(clipped_opaque, deferred_rects.iter().copied())
            };
            out.push(piece);
        }
    }
}

fn select_deferred_corners(
    canvas: &Model,
    runs: &[(Vec<OutputElement>, Option<OutputElement>)],
    pictured: &[Rectangle<i32, Physical>],
    bounds: Rectangle<i32, Physical>,
    defer_glass_corners: bool,
) -> (CornerSlots, CornerSlots) {
    let mut deferred = [None; 4];
    let mut immediate = [None; 4];
    for index in 0..4 {
        let Some(corner) = pictured
            .get(index)
            .and_then(|corner| corner.intersection(bounds))
        else {
            continue;
        };
        let defer = defer_glass_corners && {
            let glass_overlaps = canvas
                .glass
                .iter()
                .any(|pane| pane.placed.extent().to_i32_up().overlaps(corner));
            let runs_touching = runs
                .iter()
                .filter(|(inner, _)| {
                    inner
                        .iter()
                        .any(|element| element.area().is_some_and(|area| area.overlaps(corner)))
                })
                .count();
            glass_overlaps || runs_touching > 1
        };
        if defer {
            deferred[index] = Some(corner);
        } else {
            immediate[index] = Some(corner);
        }
    }
    (deferred, immediate)
}

fn bake_deferred_runs(
    canvas: &mut Model,
    renderer: &mut Renderer,
    runs: Vec<(Vec<OutputElement>, Option<OutputElement>)>,
    look: &Look,
    plan: &CornerPlan<'_>,
) -> Vec<OutputElement> {
    canvas.pictures.shaped.resize_with(1, Default::default);
    let layers = &mut canvas.pictures.shaped[0];
    let mut baked_immediate = [false; 4];
    let mut kept = Vec::new();
    for (mut inner, mark) in runs {
        inner.reverse();
        let mut cut = Vec::new();
        for (index, layer) in layers.iter_mut().enumerate() {
            let Some(corner) = plan.immediate[index] else {
                continue;
            };
            let under: Vec<_> = inner
                .iter()
                .filter(|element| element.area().is_some_and(|area| area.overlaps(corner)))
                .cloned()
                .collect();
            if under.is_empty() {
                continue;
            }
            baked_immediate[index] = true;
            bake_corner(layer, renderer, look, corner, under, &mut cut);
        }
        clip_direct_elements(inner, plan.keep_region, plan.deferred_rects, &mut cut);
        cut.reverse();
        kept.extend(cut);
        kept.extend(mark);
    }
    for (index, layer) in canvas.pictures.shaped[0].iter_mut().enumerate() {
        if plan.deferred[index].is_none() && !baked_immediate[index] {
            let _ = layer.elements(
                renderer,
                Vec::new(),
                look,
                (plan.bounds, false),
                "window corner",
            );
        }
    }
    kept
}

fn bake_immediate_runs(
    canvas: &mut Model,
    renderer: &mut Renderer,
    runs: Vec<(Vec<OutputElement>, Option<OutputElement>)>,
    look: &Look,
    plan: &CornerPlan<'_>,
) -> Vec<OutputElement> {
    canvas
        .pictures
        .shaped
        .resize_with(runs.len(), Default::default);
    let mut kept = Vec::new();
    for ((mut inner, mark), layers) in runs.into_iter().zip(&mut canvas.pictures.shaped) {
        inner.reverse();
        let mut cut = Vec::new();
        for (index, layer) in layers.iter_mut().enumerate() {
            let Some(corner) = plan.immediate[index] else {
                let _ = layer.elements(
                    renderer,
                    Vec::new(),
                    look,
                    (plan.bounds, false),
                    "window corner",
                );
                continue;
            };
            let under = inner
                .iter()
                .filter(|element| element.area().is_some_and(|area| area.overlaps(corner)))
                .cloned()
                .collect();
            bake_corner(layer, renderer, look, corner, under, &mut cut);
        }
        clip_direct_elements(inner, plan.keep_region, &[], &mut cut);
        cut.reverse();
        kept.extend(cut);
        kept.extend(mark);
    }
    kept
}

fn corner_bounds(
    whole: Rectangle<i32, Physical>,
    radii: Radii,
    simple_corners: bool,
) -> (Vec<Rectangle<i32, Physical>>, bool) {
    let corners = radii.corners(whole, simple_corners);
    let overlapping = corners
        .iter()
        .enumerate()
        .any(|(i, a)| corners[i + 1..].iter().any(|b| a.overlaps(*b)));
    let pictured = if overlapping { vec![whole] } else { corners };
    (pictured, overlapping)
}

fn corner_keep_region(
    whole: Rectangle<i32, Physical>,
    pictured: &[Rectangle<i32, Physical>],
    deferred: &CornerSlots,
    overlapping: bool,
) -> Vec<Rectangle<i32, Physical>> {
    if overlapping {
        return if deferred.iter().any(Option::is_some) {
            vec![whole]
        } else {
            Vec::new()
        };
    }
    let immediate_rects = pictured
        .iter()
        .enumerate()
        .filter(|(index, _)| deferred[*index].is_none())
        .map(|(_, &rect)| rect);
    Rectangle::subtract_rects_many(vec![whole], immediate_rects)
}

pub(super) fn cut_to(
    canvas: &mut Model,
    renderer: &mut Renderer,
    drawn: Vec<OutputElement>,
    (shape, spot): ((Rectangle<f64, Physical>, Radii), Spot),
    bounds: Rectangle<i32, Physical>,
    defer_glass_corners: bool,
    live_slot_ids: &[Id],
) -> (Vec<OutputElement>, bool) {
    let loc = shape.0.loc.to_i32_round();
    let end = (shape.0.loc + shape.0.size.to_point()).to_i32_round();
    let whole = Rectangle::new(loc, (end - loc).to_size());
    clip_glass_to_window(canvas, shape, whole.to_f64(), spot);
    let floor = canvas.floor;
    let runs = runs(drawn, |element| {
        element.id == floor || canvas.glass.iter().any(|pane| pane.id == element.id)
    });
    // When unstretched, the canvas surface itself is snapped to whole output
    // pixels (`Spot::physical`). Aligning the window clip to those same whole
    // pixel edges avoids a full-window offscreen pass at fractional scales and
    // keeps only the four rounded corners pictured.
    let look = corner_look(whole, shape.1);
    let (pictured, overlapping) = corner_bounds(whole, shape.1, renderer.simple_corners);
    let (deferred, immediate) =
        select_deferred_corners(canvas, &runs, &pictured, bounds, defer_glass_corners);
    let immediate_overlaps_live_slot = !live_slot_ids.is_empty()
        && immediate.iter().flatten().any(|&corner| {
            runs.iter().any(|(inner, _)| {
                inner.iter().any(|element| {
                    live_slot_ids.contains(&element.id)
                        && element.area().is_some_and(|area| area.overlaps(corner))
                })
            })
        });
    let any_deferred = deferred.iter().any(Option::is_some);
    let deferred_rects: Vec<_> = deferred.into_iter().flatten().collect();
    let keep_region = corner_keep_region(whole, &pictured, &deferred, overlapping);
    let plan = CornerPlan {
        immediate,
        deferred,
        keep_region: &keep_region,
        deferred_rects: &deferred_rects,
        bounds,
    };
    let mut kept = if defer_glass_corners {
        bake_deferred_runs(canvas, renderer, runs, &look, &plan)
    } else {
        bake_immediate_runs(canvas, renderer, runs, &look, &plan)
    };
    canvas.pending_corners = any_deferred.then(|| {
        if !kept.iter().any(|element| element.id == floor) {
            kept.insert(0, marker(floor, whole.loc));
        }
        PendingCorners {
            whole,
            radii: shape.1,
            corners: deferred,
        }
    });
    (kept, immediate_overlaps_live_slot)
}

fn local_area(element: &OutputElement) -> Option<Rectangle<i32, Physical>> {
    match element.clip {
        Some(clip) => element.geometry.intersection(clip),
        None => (!element.geometry.is_empty()).then_some(element.geometry),
    }
}

fn bake_deferred_corners(
    layers: &mut [Layer],
    renderer: &mut Renderer,
    look: &Look,
    corners: CornerSlots,
    inner_slice: &[OutputElement],
    (ceiling_clip, ceiling_rotation): (Option<Rectangle<i32, Physical>>, Option<Rotation>),
) -> (Vec<OutputElement>, Vec<Rectangle<i32, Physical>>) {
    let mut replacement = Vec::new();
    let mut deferred_rects = Vec::with_capacity(4);
    for (index, slot) in corners.into_iter().enumerate() {
        let Some(corner) = slot else {
            continue;
        };
        deferred_rects.push(corner);
        let under: Vec<_> = inner_slice
            .iter()
            .filter(|element| local_area(element).is_some_and(|area| area.overlaps(corner)))
            .cloned()
            .map(|mut element| {
                element.rotation = None;
                element
            })
            .collect();
        let before = replacement.len();
        bake_corner(
            &mut layers[index],
            renderer,
            look,
            corner,
            under,
            &mut replacement,
        );
        for element in &mut replacement[before..] {
            if let Some(clip) = ceiling_clip {
                element.clip_to(clip);
            }
            if let Some(rotation) = ceiling_rotation {
                element.set_rotation(rotation);
            }
        }
    }
    (replacement, deferred_rects)
}

fn clip_drained_around_corners(
    drained: Vec<OutputElement>,
    deferred_rects: &[Rectangle<i32, Physical>],
    replacement: &mut Vec<OutputElement>,
) {
    let mut overlapping = Vec::with_capacity(4);
    for element in drained.into_iter().skip(1) {
        let Some(area) = local_area(&element) else {
            replacement.push(element);
            continue;
        };
        overlapping.clear();
        overlapping.extend(
            deferred_rects
                .iter()
                .copied()
                .filter(|corner| corner.overlaps(area)),
        );
        if overlapping.is_empty() {
            replacement.push(element);
            continue;
        }
        let rotation = element.rotation;
        for piece_rect in Rectangle::subtract_rects_many([area], overlapping.iter().copied()) {
            let mut piece = element.clone();
            if let Some(rot) = rotation {
                piece.rotation = None;
                piece.clip_to(piece_rect);
                piece.opaque.clear();
                piece.rotation = Some(rot);
            } else {
                piece.clip_to(piece_rect);
                piece.opaque = piece
                    .opaque
                    .into_iter()
                    .filter_map(|opaque| opaque.intersection(piece_rect))
                    .collect();
            }
            replacement.push(piece);
        }
    }
}

/// Composites any window corners deferred by `elements` once the canvas's
/// glass panes have been resolved into `elements`, applying the rounded window
/// mask once over the combined stack.
pub fn shape_corners(
    canvas: &mut Model,
    renderer: &mut Renderer,
    elements: &mut Vec<OutputElement>,
) -> Option<CornerSplice> {
    let pending = canvas.pending_corners.take()?;
    let ceiling_idx = elements
        .iter()
        .position(|element| element.id == canvas.ceiling)?;
    let end_idx = elements[ceiling_idx + 1..]
        .iter()
        .position(|element| element.id == canvas.content_floor || element.id == canvas.floor)
        .map_or(elements.len(), |offset| ceiling_idx + 1 + offset);
    let ceiling_clip = elements[ceiling_idx].clip;
    let ceiling_rotation = elements[ceiling_idx].rotation;
    let look = corner_look(pending.whole, pending.radii);
    canvas.pictures.shaped.resize_with(1, Default::default);
    let (mut replacement, deferred_rects) = bake_deferred_corners(
        &mut canvas.pictures.shaped[0],
        renderer,
        &look,
        pending.corners,
        &elements[ceiling_idx + 1..end_idx],
        (ceiling_clip, ceiling_rotation),
    );
    let old_len = end_idx - ceiling_idx;
    let drained: Vec<_> = elements.drain(ceiling_idx..end_idx).collect();
    clip_drained_around_corners(drained, &deferred_rects, &mut replacement);
    let new_len = replacement.len();
    elements.splice(ceiling_idx..ceiling_idx, replacement);
    Some(CornerSplice {
        start: ceiling_idx,
        old_len,
        new_len,
    })
}

fn clip_pane_to_window(
    (rect, radii): (Rectangle<f64, Physical>, [f64; 4]),
    window: Rectangle<f64, Physical>,
    whole: Rectangle<f64, Physical>,
) -> Option<(Rectangle<f64, Physical>, [f64; 4])> {
    let cut = rect.intersection(window)?;
    let snap = |edge: f64, target: f64, window_edge: f64| {
        if (edge - window_edge).abs() <= 0.55 {
            target
        } else {
            edge
        }
    };
    let left = snap(cut.loc.x, whole.loc.x, window.loc.x);
    let top = snap(cut.loc.y, whole.loc.y, window.loc.y);
    let right = snap(
        cut.loc.x + cut.size.w,
        whole.loc.x + whole.size.w,
        window.loc.x + window.size.w,
    );
    let bottom = snap(
        cut.loc.y + cut.size.h,
        whole.loc.y + whole.size.h,
        window.loc.y + window.size.h,
    );
    if right <= left || bottom <= top {
        return None;
    }
    let snapped = Rectangle::new((left, top).into(), (right - left, bottom - top).into());
    let past_left = rect.loc.x < window.loc.x;
    let past_top = rect.loc.y < window.loc.y;
    let past_right = rect.loc.x + rect.size.w > window.loc.x + window.size.w;
    let past_bottom = rect.loc.y + rect.size.h > window.loc.y + window.size.h;
    let past = [
        past_left || past_top,
        past_right || past_top,
        past_right || past_bottom,
        past_left || past_bottom,
    ];
    let radii = std::array::from_fn(|corner| {
        if past[corner] && radii[corner] > 0.0 {
            0.0
        } else {
            radii[corner]
        }
    });
    Some((snapped, radii))
}

fn within_window<Kind>(
    (rect, radii): (Rectangle<f64, Kind>, [f64; 4]),
    (window, round): (Rectangle<f64, Kind>, [f64; 4]),
) -> Option<(Rectangle<f64, Kind>, [f64; 4])> {
    let cut = rect.intersection(window)?;
    let left = cut.loc.x - window.loc.x;
    let top = cut.loc.y - window.loc.y;
    let right = window.loc.x + window.size.w - cut.loc.x - cut.size.w;
    let bottom = window.loc.y + window.size.h - cut.loc.y - cut.size.h;
    let past_left = rect.loc.x < window.loc.x;
    let past_top = rect.loc.y < window.loc.y;
    let past_right = rect.loc.x + rect.size.w > window.loc.x + window.size.w;
    let past_bottom = rect.loc.y + rect.size.h > window.loc.y + window.size.h;
    let corners = [
        (left.max(top), past_left || past_top),
        (right.max(top), past_right || past_top),
        (right.max(bottom), past_right || past_bottom),
        (left.max(bottom), past_left || past_bottom),
    ];
    let radii = std::array::from_fn(|corner| {
        let (inset, past) = corners[corner];
        // Cut there, its own corner is outside the window.
        let own = if past { 0.0 } else { radii[corner] };
        // A flare reaches out past the side, as no corner of a window does.
        if own < 0.0 {
            own
        } else {
            own.max(round[corner] - inset)
        }
    });
    Some((cut, radii))
}
