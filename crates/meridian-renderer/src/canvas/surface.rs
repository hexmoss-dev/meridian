//! Whole-canvas compositing passes: stretching, fading, and clipping a built
//! canvas to a rounded window shape.

use std::time::Instant;

use meridian_canvas::NodeId;
use meridian_vulkan::Renderer;

use super::{
    GlassPane, Painting, Spot,
    builder::built,
    layer::{self, Layer, Look},
    model::{self, Model, Resources, StretchedCache, StretchedRun},
    refresh_marks,
    transform::Resize,
};
use crate::{
    OutputElement,
    geometry::{Logical, Physical, Point, Rectangle, Scale},
    rounded::Radii,
    scene::{Draw, Element, Id},
};

pub(super) fn whole(canvas: &Model) -> Rectangle<f64, Logical> {
    let (width, height) = canvas.tree.size();
    Rectangle::from_size((f64::from(width), f64::from(height)).into())
}

fn resize_glass(glass: &mut [GlassPane], resize: Resize, stretch: Scale<f64>) {
    let least = stretch.x.min(stretch.y);
    for pane in glass {
        pane.placed.rect = resize.exact(pane.placed.rect);
        pane.placed.radii = pane.placed.radii.map(|radius| radius * least);
        pane.placed.fade *= stretch.y;
        pane.placed.scale *= least;
    }
}

fn scale_mark(mark: &OutputElement, resize: Resize, alpha: f32) -> OutputElement {
    let mut scaled = mark.clone();
    scaled.geometry = resize.physical(scaled.geometry);
    scaled.clip = scaled.clip.map(|clip| resize.physical(clip));
    scaled.alpha *= alpha;
    if alpha < 1.0 {
        scaled.opaque.clear();
    }
    scaled
}

fn emit_stretched_runs(
    runs: &[StretchedRun],
    resize: Resize,
    margin: (f64, f64),
    alpha: f32,
) -> Vec<OutputElement> {
    let mut kept = Vec::new();
    for run in runs {
        let opaque: Vec<_> = run
            .opaque
            .iter()
            .filter(|_| alpha >= 1.0)
            .filter_map(|&rect| crate::scene::opaque_within(resize.exact(rect.to_f64()), margin))
            .collect();
        for element in &run.elements {
            let mut scaled = element.clone();
            scaled.geometry = resize.physical(scaled.geometry);
            scaled.clip = scaled.clip.map(|clip| resize.physical(clip));
            scaled.alpha *= alpha;
            scaled.opaque = opaque
                .iter()
                .filter_map(|rect| rect.intersection(scaled.geometry))
                .collect();
            kept.push(scaled);
        }
        kept.extend(run.marks.iter().map(|mark| scale_mark(mark, resize, alpha)));
    }
    kept
}

fn single_opaque_solid(inner: &[OutputElement]) -> Option<OutputElement> {
    let [element] = inner else {
        return None;
    };
    if element.alpha < 1.0 || element.opaque.is_empty() || element.hole.is_some() {
        return None;
    }
    match &element.draw {
        Draw::Solid(color) if color[3] >= 1.0 => Some(element.clone()),
        _ => {
            let (color, is_square) = crate::rounded::uniform_rounded_fill(&element.draw)?;
            (is_square && color[3] >= 1.0).then(|| {
                let mut plain = element.clone();
                plain.draw = Draw::Solid(color);
                plain
            })
        }
    }
}

fn bake_stretched_run(
    renderer: &mut Renderer,
    (mut inner, marks): (Vec<OutputElement>, Vec<OutputElement>),
    layer: &mut Layer,
    look: &Look,
    all: Rectangle<i32, Physical>,
) -> (StretchedRun, bool) {
    let opaque: Vec<_> = inner
        .iter()
        .flat_map(|element| element.opaque.iter().copied())
        .collect();
    if let Some(solid) = single_opaque_solid(&inner) {
        *layer = Layer::default();
        return (
            StretchedRun {
                elements: vec![solid],
                opaque,
                marks,
            },
            false,
        );
    }
    inner.reverse();
    let (elements, has_held) =
        match layer.elements(renderer, inner, look, (all, true), "stretched canvas") {
            Ok(mut elements) => {
                elements.reverse();
                let held = elements.iter().any(|element| element.held.is_some());
                (elements, held)
            }
            Err(error) => {
                tracing::warn!("cannot draw a canvas stretched as one picture: {error}");
                (Vec::new(), false)
            }
        };
    (
        StretchedRun {
            elements,
            opaque,
            marks,
        },
        has_held,
    )
}

fn flush_barrier(
    runs: &mut Vec<(Vec<OutputElement>, Vec<OutputElement>)>,
    below: &mut Vec<OutputElement>,
    marks: &mut Vec<OutputElement>,
    mark_rects: &mut Vec<Rectangle<i32, Physical>>,
    above: &mut Vec<OutputElement>,
    glass: &[GlassPane],
) {
    if marks.is_empty() {
        return;
    }
    // Keep behind_window markers at the end of a shared disjoint barrier so
    // intra-window markers stay contiguous in the reversed scene list.
    marks.sort_by_key(|mark| {
        glass
            .iter()
            .any(|pane| pane.id == mark.id && pane.behind_window)
    });
    runs.push((std::mem::take(below), std::mem::take(marks)));
    mark_rects.clear();
    *below = std::mem::take(above);
}

fn stretched_runs(
    drawn: Vec<OutputElement>,
    floor: Id,
    glass: &[GlassPane],
) -> Vec<(Vec<OutputElement>, Vec<OutputElement>)> {
    let mut grouped = Vec::new();
    let mut below = Vec::new();
    let mut marks = Vec::new();
    let mut mark_rects: Vec<Rectangle<i32, Physical>> = Vec::new();
    let mut above: Vec<OutputElement> = Vec::new();
    for element in drawn {
        if element.id == floor {
            flush_barrier(
                &mut grouped,
                &mut below,
                &mut marks,
                &mut mark_rects,
                &mut above,
                glass,
            );
            grouped.push((std::mem::take(&mut below), vec![element]));
            continue;
        }
        if let Some(pane) = glass.iter().find(|pane| pane.id == element.id) {
            let rect = pane.placed.rect.to_i32_up();
            let conflicts = mark_rects.iter().any(|r| r.overlaps(rect))
                || above
                    .iter()
                    .any(|el| el.area().is_some_and(|area| area.overlaps(rect)));
            if conflicts {
                flush_barrier(
                    &mut grouped,
                    &mut below,
                    &mut marks,
                    &mut mark_rects,
                    &mut above,
                    glass,
                );
            }
            marks.push(element);
            mark_rects.push(rect);
            continue;
        }
        if marks.is_empty() {
            below.push(element);
        } else {
            above.push(element);
        }
    }
    flush_barrier(
        &mut grouped,
        &mut below,
        &mut marks,
        &mut mark_rects,
        &mut above,
        glass,
    );
    grouped.push((below, Vec::new()));
    grouped
}

fn build_stretched_runs(
    canvas: &mut Model,
    resources: &Resources,
    renderer: &mut Renderer,
    (root, own_scale, painting): (NodeId, Scale<f64>, Painting<'_>),
) -> (Vec<StretchedRun>, bool) {
    let own = Spot {
        origin: Point::default(),
        scale: own_scale,
        alpha: 1.0,
    };
    let unstretched = Painting {
        area: None,
        shape: None,
        stretch: Scale::from(1.0),
        ..painting
    };
    let all = own.physical(whole(canvas));
    let drawn = built(
        canvas,
        resources,
        renderer,
        root,
        own,
        unstretched,
        (all, all),
    );
    let split = stretched_runs(drawn, canvas.floor, &canvas.glass);
    let look = Look {
        clip: None,
        blur: (0.0, 0.0),
        brightness: 1.0,
        saturation: 1.0,
        shadows: Vec::new(),
        fade: [0.0; 4],
        opacity: 1.0,
    };
    canvas
        .pictures
        .stretched
        .resize_with(split.len(), Layer::default);
    let mut cached_runs = Vec::with_capacity(split.len());
    let mut has_held = false;
    for (run, layer) in split.into_iter().zip(&mut canvas.pictures.stretched) {
        let (built_run, held) = bake_stretched_run(renderer, run, layer, &look, all);
        has_held |= held;
        cached_runs.push(built_run);
    }
    (cached_runs, has_held)
}

fn stretched_cache_hit(
    canvas: &mut Model,
    stamp: u64,
    (resize, margin, stretch, spot, now): (
        Resize,
        (f64, f64),
        Scale<f64>,
        Spot,
        std::time::Instant,
    ),
) -> Option<Vec<OutputElement>> {
    let (glass, kept) = {
        let cache = canvas
            .pictures
            .stretched_cache
            .as_ref()
            .filter(|cached| cached.stamp == stamp)?;
        canvas.pictures.layers.touch_active(
            &cache.active_layers,
            now,
            model::PICTURES_KEPT_FOR,
            layer::MAX_INACTIVE_LAYER_BYTES,
        );
        (
            cache.glass.clone(),
            emit_stretched_runs(&cache.runs, resize, margin, spot.alpha),
        )
    };
    canvas.glass = glass;
    resize_glass(&mut canvas.glass, resize, stretch);
    refresh_marks(canvas, spot);
    Some(kept)
}

pub(super) fn stretched(
    canvas: &mut Model,
    resources: &Resources,
    renderer: &mut Renderer,
    (root, spot, own_scale, painting): (NodeId, Spot, Scale<f64>, Painting<'_>),
    cache_stamp: Option<u64>,
) -> Vec<OutputElement> {
    let stretch = painting.stretch;
    let resize = Resize {
        times: (stretch.x, stretch.y),
        by: (spot.origin.x, spot.origin.y),
        logical: (0.0, 0.0),
    };
    let margin = crate::scene::texel_margin((stretch.x, stretch.y));
    canvas.pictures.stretched_used = Some(painting.now);
    if let Some(stamp) = cache_stamp
        && let Some(kept) =
            stretched_cache_hit(canvas, stamp, (resize, margin, stretch, spot, painting.now))
    {
        return kept;
    }
    canvas.pictures.stretched_cache = None;
    let glyphs_before = painting.glyphs.changes();
    let icons_before = painting.icons.changes();
    let (cached_runs, has_held) =
        build_stretched_runs(canvas, resources, renderer, (root, own_scale, painting));
    let kept = emit_stretched_runs(&cached_runs, resize, margin, spot.alpha);
    let cacheable = cache_stamp.filter(|_| {
        !canvas.animating()
            && !canvas.spinning
            && !renderer.device_lost()
            && !has_held
            && painting.glyphs.changes() == glyphs_before
            && painting.icons.changes() == icons_before
    });
    if let Some(stamp) = cacheable {
        canvas.pictures.stretched_cache = Some(StretchedCache {
            stamp,
            runs: cached_runs,
            glass: canvas.glass.clone(),
            active_layers: canvas.pictures.layers.active_keys(),
        });
    }
    resize_glass(&mut canvas.glass, resize, stretch);
    refresh_marks(canvas, spot);
    kept
}

// `drawn`, bottom first, faded to `alpha` as one picture so overlapping
// elements do not show through; glass fades on its own between runs.
pub(super) fn faded(
    canvas: &mut Model,
    renderer: &mut Renderer,
    drawn: Vec<OutputElement>,
    alpha: f32,
    bounds: Rectangle<i32, Physical>,
    now: Instant,
) -> Vec<OutputElement> {
    let floor = canvas.floor;
    let runs = runs(drawn, |element| {
        element.id == floor || canvas.glass.iter().any(|pane| pane.id == element.id)
    });
    let look = Look {
        clip: None,
        blur: (0.0, 0.0),
        brightness: 1.0,
        saturation: 1.0,
        shadows: Vec::new(),
        fade: [0.0; 4],
        opacity: alpha,
    };
    canvas.pictures.faded_used = Some(now);
    canvas
        .pictures
        .faded
        .resize_with(runs.len(), Layer::default);
    let mut kept = Vec::new();
    for ((mut inner, mark), layer) in runs.into_iter().zip(&mut canvas.pictures.faded) {
        inner.reverse();
        match layer.elements(renderer, inner, &look, (bounds, false), "faded canvas") {
            Ok(mut elements) => {
                elements.reverse();
                kept.extend(elements);
            }
            Err(error) => tracing::warn!("cannot fade a canvas as one picture: {error}"),
        }
        if let Some(mut mark) = mark {
            mark.alpha *= alpha;
            mark.opaque.clear();
            kept.push(mark);
        }
    }
    kept
}

fn clip_glass_to_window(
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
    canvas.glass.retain_mut(|pane| {
        let placed = clip_pane_to_window((pane.placed.rect, pane.placed.radii), window, whole_f);
        let own = (pane.shape.rect.to_f64(), pane.shape.radii.map(f64::from));
        let (Some(placed), Some(own)) = (placed, within_window(own, logical)) else {
            return false;
        };
        (pane.placed.rect, pane.placed.radii) = placed;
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
    canvas.pictures.shaped.clear();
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

pub(super) fn cut_to(
    canvas: &mut Model,
    renderer: &mut Renderer,
    drawn: Vec<OutputElement>,
    (shape, spot): ((Rectangle<f64, Physical>, Radii), Spot),
    bounds: Rectangle<i32, Physical>,
) -> Vec<OutputElement> {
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
    let look = Look {
        clip: Some((whole.to_f64(), shape.1)),
        blur: (0.0, 0.0),
        brightness: 1.0,
        saturation: 1.0,
        shadows: Vec::new(),
        fade: [0.0; 4],
        opacity: 1.0,
    };
    let corners = shape.1.corners(whole, renderer.simple_corners);
    let overlapping = corners
        .iter()
        .enumerate()
        .any(|(i, a)| corners[i + 1..].iter().any(|b| a.overlaps(*b)));
    let (pictured, within) = if overlapping {
        (vec![whole], Vec::new())
    } else {
        let within = Rectangle::subtract_rects_many(vec![whole], corners.iter().copied());
        (corners, within)
    };
    canvas
        .pictures
        .shaped
        .resize_with(runs.len(), Default::default);
    let mut kept = Vec::new();
    for ((mut inner, mark), layers) in runs.into_iter().zip(&mut canvas.pictures.shaped) {
        inner.reverse();
        let mut cut = Vec::new();
        for (index, layer) in layers.iter_mut().enumerate() {
            let Some(corner) = pictured
                .get(index)
                .and_then(|corner| corner.intersection(bounds))
            else {
                let _ = layer.elements(
                    renderer,
                    Vec::new(),
                    &look,
                    (bounds, false),
                    "window corner",
                );
                continue;
            };
            let under = inner
                .iter()
                .filter(|element| element.area().is_some_and(|area| area.overlaps(corner)))
                .cloned()
                .collect();
            match layer.elements(renderer, under, &look, (corner, false), "window corner") {
                Ok(elements) => cut.extend(elements),
                Err(error) => tracing::warn!("cannot round a canvas window: {error}"),
            }
        }
        for element in inner {
            let Some(area) = element.area() else {
                continue;
            };
            cut.extend(
                within
                    .iter()
                    .filter(|rect| rect.overlaps(area))
                    .map(|&rect| {
                        let mut piece = element.clone().clipped(rect);
                        piece.opaque = piece
                            .opaque
                            .into_iter()
                            .filter_map(|opaque| opaque.intersection(rect))
                            .collect();
                        piece
                    }),
            );
        }
        cut.reverse();
        kept.extend(cut);
        kept.extend(mark);
    }
    kept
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

// Split `drawn` at glass boundaries so a picture holds only what is under
// or over a glass pane, never both.
pub(super) fn runs(
    drawn: Vec<OutputElement>,
    marks: impl Fn(&OutputElement) -> bool,
) -> Vec<(Vec<OutputElement>, Option<OutputElement>)> {
    let mut runs = Vec::new();
    let mut run = Vec::new();
    for element in drawn {
        if marks(&element) {
            runs.push((std::mem::take(&mut run), Some(element)));
        } else {
            run.push(element);
        }
    }
    runs.push((run, None));
    runs
}

pub(super) fn marker(id: Id, at: Point<i32, Physical>) -> OutputElement {
    Element::new(id, Rectangle::new(at, (0, 0).into()), Draw::Solid([0.0; 4]))
}
