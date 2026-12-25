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
    glass::grown,
    rounded::Radii,
    scene::{Draw, Element, Id},
};

// Pad disjoint stretched-run clusters by 2 physical pixels so linear sampling
// and rounded edge coordinates never mix neighboring clusters across a seam.
const CLUSTER_PAD: i32 = 2;
// Skip sparse cluster splitting below 256x256 px where a single shared-heap
// texture is already small.
const MIN_SPLIT_UNION_PIXELS: i64 = 256 * 256;
// Limit disjoint textures per stretched run so sparse icon grids never explode
// into dozens of offscreen render passes.
const MAX_STRETCHED_CLUSTERS: usize = 4;
// Merge nearby clusters when their combined box adds at most a 128x128 px
// block of empty space, keeping neighboring toolbar pills together.
const CHEAP_MERGE_WASTE_PIXELS: i64 = 128 * 128;
// Bound per-run element count considered for clustering so huge lists stay linear.
const MAX_SPLIT_ELEMENTS: usize = 512;
// Coalesce sparse runs into a coarse spatial grid before pairwise closure once
// element counts pass this threshold, keeping clustering linear on icon grids.
const EXACT_MERGE_LIMIT: usize = 24;
const SPATIAL_GRID_DIM: i32 = 4;
const SPATIAL_GRID_CELLS: usize = (SPATIAL_GRID_DIM * SPATIAL_GRID_DIM) as usize;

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

pub(super) fn clamp_stretched_src(element: &mut OutputElement) {
    let Draw::Texture(sampled) = &mut element.draw else {
        return;
    };
    let (tex_w, tex_h) = sampled.image.size();
    let (tex_w, tex_h) = (f64::from(tex_w), f64::from(tex_h));
    let clamp_axis = |loc: f64, src_len: &mut f64, dst_len: i32, tex_len: f64| {
        let dst = f64::from(dst_len);
        if loc + *src_len < tex_len && dst > *src_len && *src_len >= 1.0 && dst > 1.0 {
            // Keep the farthest fragment center at or inside the last active
            // texel center (`src_len - 0.5`) so linear filtering never samples
            // transparent padding past the active sub-rect while upscaling.
            let max_len = (*src_len - 0.5) * dst / (dst - 0.5) - 1e-4;
            *src_len = (*src_len).min(max_len.max(0.5));
        }
    };
    clamp_axis(
        sampled.src.loc.x,
        &mut sampled.src.size.w,
        element.geometry.size.w,
        tex_w,
    );
    clamp_axis(
        sampled.src.loc.y,
        &mut sampled.src.size.h,
        element.geometry.size.h,
        tex_h,
    );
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
            clamp_stretched_src(&mut scaled);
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

struct Cluster {
    bbox: Rectangle<i32, Physical>,
    indices: Vec<usize>,
}

fn rect_pixels(rect: Rectangle<i32, Physical>) -> i64 {
    i64::from(rect.size.w.max(0)) * i64::from(rect.size.h.max(0))
}

fn disjoint_components(items: &[(usize, Rectangle<i32, Physical>)]) -> Vec<Cluster> {
    let mut ordered = items.to_vec();
    ordered.sort_by_key(|&(_, rect)| (rect.loc.x, rect.loc.y));
    let mut clusters: Vec<Cluster> = Vec::new();
    for (index, rect) in ordered {
        let mut bbox = rect;
        let mut indices = vec![index];
        loop {
            let padded = grown(bbox, CLUSTER_PAD);
            let mut merged_any = false;
            let mut i = 0;
            while i < clusters.len() {
                if clusters[i].bbox.overlaps(padded) {
                    let other = clusters.swap_remove(i);
                    bbox = bbox.merge(other.bbox);
                    indices.extend(other.indices);
                    merged_any = true;
                } else {
                    i += 1;
                }
            }
            if !merged_any {
                break;
            }
        }
        clusters.push(Cluster { bbox, indices });
    }
    clusters
}

#[derive(Default)]
struct MergeScratch {
    stamp: Vec<u32>,
    generation: u32,
    absorbed: Vec<usize>,
    best_absorbed: Vec<usize>,
}

impl MergeScratch {
    fn begin(&mut self, len: usize) -> u32 {
        self.generation = self.generation.wrapping_add(1);
        if self.generation == 0 {
            self.stamp.fill(0);
            self.generation = 1;
        }
        if self.stamp.len() < len {
            self.stamp.resize(len, 0);
        }
        self.absorbed.clear();
        self.generation
    }
}

fn merge_overlapping_clusters(input: Vec<Cluster>) -> Vec<Cluster> {
    let mut out: Vec<Cluster> = Vec::with_capacity(input.len());
    for mut cluster in input {
        loop {
            let padded = grown(cluster.bbox, CLUSTER_PAD);
            let mut merged_any = false;
            let mut i = 0;
            while i < out.len() {
                if out[i].bbox.overlaps(padded) {
                    let other = out.swap_remove(i);
                    cluster.bbox = cluster.bbox.merge(other.bbox);
                    cluster.indices.extend(other.indices);
                    merged_any = true;
                } else {
                    i += 1;
                }
            }
            if !merged_any {
                break;
            }
        }
        out.push(cluster);
    }
    out
}

fn coalesce_spatial_grid(
    items: &[(usize, Rectangle<i32, Physical>)],
    union_rect: Rectangle<i32, Physical>,
) -> Vec<Cluster> {
    let mut cells: [Option<Cluster>; SPATIAL_GRID_CELLS] = std::array::from_fn(|_| None);
    let span_w = i64::from(union_rect.size.w.max(1));
    let span_h = i64::from(union_rect.size.h.max(1));
    let dim = i64::from(SPATIAL_GRID_DIM);
    for &(index, rect) in items {
        let cx = i64::from(rect.loc.x) + i64::from(rect.size.w) / 2;
        let cy = i64::from(rect.loc.y) + i64::from(rect.size.h) / 2;
        let gx = ((cx - i64::from(union_rect.loc.x)) * dim / span_w).clamp(0, dim - 1) as usize;
        let gy = ((cy - i64::from(union_rect.loc.y)) * dim / span_h).clamp(0, dim - 1) as usize;
        let slot = &mut cells[gy * (SPATIAL_GRID_DIM as usize) + gx];
        match slot {
            Some(cluster) => {
                cluster.bbox = cluster.bbox.merge(rect);
                cluster.indices.push(index);
            }
            None => {
                *slot = Some(Cluster {
                    bbox: rect,
                    indices: vec![index],
                });
            }
        }
    }
    merge_overlapping_clusters(cells.into_iter().flatten().collect())
}

fn merge_closure(
    clusters: &[Cluster],
    first: usize,
    second: usize,
    scratch: &mut MergeScratch,
) -> (i64, Rectangle<i32, Physical>) {
    let mark = scratch.begin(clusters.len());
    let mut bbox = clusters[first].bbox.merge(clusters[second].bbox);
    scratch.stamp[first] = mark;
    scratch.stamp[second] = mark;
    scratch.absorbed.push(first);
    scratch.absorbed.push(second);
    loop {
        let padded = grown(bbox, CLUSTER_PAD);
        let mut grew = false;
        for (idx, cluster) in clusters.iter().enumerate() {
            if scratch.stamp[idx] != mark && cluster.bbox.overlaps(padded) {
                bbox = bbox.merge(cluster.bbox);
                scratch.stamp[idx] = mark;
                scratch.absorbed.push(idx);
                grew = true;
            }
        }
        if !grew {
            break;
        }
    }
    let parts: i64 = scratch
        .absorbed
        .iter()
        .map(|&idx| rect_pixels(clusters[idx].bbox))
        .fold(0, i64::saturating_add);
    (rect_pixels(bbox).saturating_sub(parts), bbox)
}

fn merge_sparse_clusters(clusters: &mut Vec<Cluster>) {
    let mut scratch = MergeScratch::default();
    while clusters.len() > 1 {
        let mut best: Option<(i64, Rectangle<i32, Physical>)> = None;
        for a in 0..clusters.len() {
            for b in (a + 1)..clusters.len() {
                let candidate = merge_closure(clusters, a, b, &mut scratch);
                if best.is_none_or(|cur| candidate.0 < cur.0) {
                    best = Some(candidate);
                    scratch.best_absorbed.clear();
                    scratch.best_absorbed.extend_from_slice(&scratch.absorbed);
                }
            }
        }
        let Some((waste, bbox)) = best else {
            break;
        };
        if clusters.len() <= MAX_STRETCHED_CLUSTERS && waste > CHEAP_MERGE_WASTE_PIXELS {
            break;
        }
        scratch.best_absorbed.sort_unstable();
        let mut indices = Vec::new();
        for &idx in scratch.best_absorbed.iter().rev() {
            indices.extend(clusters.swap_remove(idx).indices);
        }
        clusters.push(Cluster { bbox, indices });
    }
}

pub(super) fn split_sparse_clusters(
    inner: Vec<OutputElement>,
    all: Rectangle<i32, Physical>,
) -> Vec<Vec<OutputElement>> {
    if inner.len() <= 1 || inner.len() > MAX_SPLIT_ELEMENTS {
        return vec![inner];
    }
    let items: Vec<(usize, Rectangle<i32, Physical>)> = inner
        .iter()
        .enumerate()
        .filter_map(|(idx, el)| Some((idx, el.area()?.intersection(all)?)))
        .collect();
    let Some(union_rect) = items.iter().map(|&(_, rect)| rect).reduce(Rectangle::merge) else {
        return vec![inner];
    };
    let union_pixels = rect_pixels(union_rect);
    if union_pixels < MIN_SPLIT_UNION_PIXELS {
        return vec![inner];
    }
    let mut clusters = if items.len() > EXACT_MERGE_LIMIT {
        coalesce_spatial_grid(&items, union_rect)
    } else {
        disjoint_components(&items)
    };
    merge_sparse_clusters(&mut clusters);
    let split_pixels: i64 = clusters
        .iter()
        .map(|cluster| rect_pixels(cluster.bbox))
        .fold(0, i64::saturating_add);
    if clusters.len() <= 1 || split_pixels.saturating_mul(2) > union_pixels {
        return vec![inner];
    }
    clusters.sort_by_key(|cluster| (cluster.bbox.loc.x, cluster.bbox.loc.y));
    let mut slots: Vec<Option<OutputElement>> = inner.into_iter().map(Some).collect();
    clusters
        .into_iter()
        .map(|mut cluster| {
            cluster.indices.sort_unstable();
            cluster
                .indices
                .into_iter()
                .filter_map(|idx| slots[idx].take())
                .collect()
        })
        .collect()
}

fn bake_stretched_run(
    renderer: &mut Renderer,
    (inner, marks): (Vec<OutputElement>, Vec<OutputElement>),
    layers: &mut Vec<Layer>,
    layer_index: &mut usize,
    look: &Look,
    all: Rectangle<i32, Physical>,
) -> (StretchedRun, bool) {
    let opaque: Vec<_> = inner
        .iter()
        .flat_map(|element| element.opaque.iter().copied())
        .collect();
    let mut elements = Vec::new();
    let mut has_held = false;
    for mut cluster in split_sparse_clusters(inner, all) {
        if cluster.is_empty() {
            continue;
        }
        if let Some(solid) = single_opaque_solid(&cluster) {
            elements.push(solid);
            continue;
        }
        if layers.len() <= *layer_index {
            layers.push(Layer::default());
        }
        let layer = &mut layers[*layer_index];
        *layer_index += 1;
        cluster.reverse();
        match layer.elements(renderer, cluster, look, (all, true), "stretched canvas") {
            Ok(mut baked) => {
                baked.reverse();
                has_held |= baked.iter().any(|element| element.held.is_some());
                elements.extend(baked);
            }
            Err(error) => {
                tracing::warn!("cannot draw a canvas stretched as one picture: {error}");
            }
        }
    }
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
    let mut cached_runs = Vec::with_capacity(split.len());
    let mut has_held = false;
    let mut layer_index = 0;
    for run in split {
        let (built_run, held) = bake_stretched_run(
            renderer,
            run,
            &mut canvas.pictures.stretched,
            &mut layer_index,
            &look,
            all,
        );
        has_held |= held;
        cached_runs.push(built_run);
    }
    canvas.pictures.stretched.truncate(layer_index);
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
