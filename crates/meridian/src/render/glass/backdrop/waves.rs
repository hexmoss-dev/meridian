use std::{collections::VecDeque, time::Instant};

use foldhash::{HashMap, HashSet};
use meridian_kms::drm::buffer::DrmFourcc;
use meridian_renderer::glass::{
    atlas::{AtlasRegion, MIN_ATLAS_REGIONS, PackedSlot, can_batch, pack_regions, slot_pad},
    backdrop::{elements_match, snapshot_below},
    grown,
};
use meridian_vulkan::Renderer;

use super::{
    ClusterArea, SCALED_VALID_SLACK, WallpaperBackdrop, WallpaperCtx, cluster_update_within,
    log_glass_err, map_rect, prepare_cluster_backdrop, prepare_intra_below,
    shift_intra_window_backdrop, tracked_within, try_wallpaper_backdrop, under_glass_stamp,
    uniform_solid_below,
};
use crate::{
    geometry::{Physical, Point, Rectangle},
    render::{
        OutputElement,
        glass::{
            DeferredCanvas,
            bake::{PaneSlots, backdrop_fourcc, emit_cluster_members, glaze_cluster},
            clipped_extent,
            cluster::{Cluster, effective_whole, shift_clusters, shift_clusters_splice},
            panes::{
                AtlasGlazed, BackdropView, Panes, aligned_capture_area, blur_at_least,
                wallpaper_view,
            },
        },
        target::Target,
    },
    scene::Id,
};

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct AtlasBucketKey {
    halvings: u32,
    spread_bits: u32,
    fourcc: u32,
}

struct WaveCtx<'a> {
    target: &'a Target,
    output_whole: Rectangle<i32, Physical>,
    now: Instant,
    wallpaper: Option<WallpaperCtx<'a>>,
    clear: [f32; 4],
    visible_source: Option<Rectangle<i32, Physical>>,
}

struct DirtyItem {
    wave_idx: usize,
    bucket: Option<AtlasBucketKey>,
    capture_area: Rectangle<i32, Physical>,
    needed: Rectangle<i32, Physical>,
    whole: Rectangle<i32, Physical>,
    behind: usize,
    behind_end: Option<usize>,
    intra_window: bool,
    fourcc: DrmFourcc,
    update_clear: [f32; 4],
}

#[derive(Clone, Copy)]
struct IntraArea {
    needed: Rectangle<i32, Physical>,
    base_within: Rectangle<i32, Physical>,
    new_within: Rectangle<i32, Physical>,
}

enum WaveOutcome {
    Skip,
    Wallpaper(WallpaperBackdrop),
    Standalone,
    Atlas,
}

fn canvas_span(canvas: &DeferredCanvas, elements: &[OutputElement]) -> Option<(usize, usize)> {
    let ceiling = elements.iter().position(|el| el.id == canvas.ceiling)?;
    let end = elements[ceiling + 1..]
        .iter()
        .position(|el| el.id == canvas.content_floor || el.id == canvas.floor)
        .map_or(elements.len(), |offset| ceiling + 1 + offset);
    Some((ceiling, end))
}

fn has_cluster_in_span(clusters: &VecDeque<Cluster>, ceiling: usize, end: usize) -> bool {
    clusters.iter().any(|cluster| {
        cluster
            .members
            .iter()
            .any(|member| member.found.index > ceiling && member.found.index < end)
    })
}

fn flush_ready_corners(
    renderer: &mut Renderer,
    elements: &mut Vec<OutputElement>,
    deferred: &mut Vec<DeferredCanvas>,
    first: &mut VecDeque<Cluster>,
    second: &mut VecDeque<Cluster>,
) {
    let mut index = 0;
    while index < deferred.len() {
        let Some((ceiling, end)) = canvas_span(&deferred[index], elements) else {
            deferred.swap_remove(index);
            continue;
        };
        if has_cluster_in_span(first, ceiling, end) || has_cluster_in_span(second, ceiling, end) {
            index += 1;
            continue;
        }
        let canvas = deferred.swap_remove(index);
        if let Some(splice) = crate::canvas::shape_corners(&canvas.surface, renderer, elements) {
            shift_clusters_splice(first, splice);
            shift_clusters_splice(second, splice);
        }
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "the renderer, wave target context, clear color, visible source, panes, scene elements, clusters, and deferred corner canvases"
)]
pub(in crate::render::glass) fn glaze_waves(
    renderer: &mut Renderer,
    (target, output_whole, now, wallpaper): (
        &Target,
        Rectangle<i32, Physical>,
        Instant,
        Option<WallpaperCtx<'_>>,
    ),
    clear: [f32; 4],
    visible_source: Option<Rectangle<i32, Physical>>,
    panes: &mut Panes,
    elements: &mut Vec<OutputElement>,
    clusters: Vec<Cluster>,
    mut deferred_canvases: Vec<DeferredCanvas>,
) {
    let mut empty = VecDeque::new();
    if clusters.len() < MIN_ATLAS_REGIONS && panes.atlas_surfaces.is_empty() {
        let mut queue = VecDeque::from(clusters);
        flush_ready_corners(
            renderer,
            elements,
            &mut deferred_canvases,
            &mut queue,
            &mut empty,
        );
        while let Some(cluster) = queue.pop_front() {
            let spliced = glaze_cluster(
                renderer,
                (target, output_whole, now, wallpaper),
                clear,
                visible_source,
                panes,
                elements,
                &cluster,
            );
            if !spliced.is_empty() {
                shift_clusters(&mut queue, &spliced);
            }
            flush_ready_corners(
                renderer,
                elements,
                &mut deferred_canvases,
                &mut queue,
                &mut empty,
            );
        }
        panes.refresh_atlas_usage(now);
        return;
    }
    let ctx = WaveCtx {
        target,
        output_whole,
        now,
        wallpaper,
        clear,
        visible_source,
    };
    let mut remaining = VecDeque::from(clusters);
    flush_ready_corners(
        renderer,
        elements,
        &mut deferred_canvases,
        &mut remaining,
        &mut empty,
    );
    while !remaining.is_empty() {
        let (wave, deferred) = peel_ready_wave(remaining, elements, &deferred_canvases);
        remaining = deferred;
        let mut protected = collect_deferred_atlases(panes, &remaining);
        let (mut outcomes, dirty) =
            classify_wave(renderer, &ctx, panes, elements, &wave, &mut protected);
        resolve_dirty_items(
            renderer,
            &ctx,
            panes,
            elements,
            (&wave, &dirty),
            &mut protected,
            &mut outcomes,
        );
        emit_wave_outcomes(
            renderer,
            &ctx,
            panes,
            elements,
            wave,
            outcomes,
            &mut remaining,
        );
        flush_ready_corners(
            renderer,
            elements,
            &mut deferred_canvases,
            &mut remaining,
            &mut empty,
        );
    }
    panes.refresh_atlas_usage(now);
}

fn cluster_behind_index(cluster: &Cluster) -> Option<usize> {
    if cluster.members.first()?.found.behind_window {
        cluster.members.iter().map(|m| m.found.behind).min()
    } else {
        cluster.members.iter().map(|m| m.found.behind).max()
    }
}

fn cluster_reads_cluster(later: &Cluster, earlier: &Cluster, elements: &[OutputElement]) -> bool {
    let (Some(later_needed), Some(later_behind)) = (later.needed, cluster_behind_index(later))
    else {
        return false;
    };
    let later_end = later.members.first().and_then(|m| m.found.behind_end);
    let intra = later_end.is_some();
    earlier.members.iter().any(|member| {
        let idx = member.found.index;
        if idx < later_behind || later_end.is_some_and(|end| idx >= end) {
            return false;
        }
        intra
            || member.extents.iter().any(|&ext| {
                clipped_extent(ext, elements[idx].clip)
                    .is_some_and(|area| area.overlaps(later_needed))
            })
    })
}

fn cluster_reads_deferred_canvas(
    later: &Cluster,
    earlier: &Cluster,
    spans: &[(usize, usize, Rectangle<i32, Physical>)],
) -> bool {
    let (Some(later_needed), Some(later_behind)) = (later.needed, cluster_behind_index(later))
    else {
        return false;
    };
    let later_end = later.members.first().and_then(|m| m.found.behind_end);
    spans.iter().any(|&(ceiling, end, area)| {
        later_behind <= ceiling
            && later_end.is_none_or(|e| e > ceiling)
            && later_needed.overlaps(area)
            && earlier
                .members
                .iter()
                .any(|m| m.found.index > ceiling && m.found.index < end)
    })
}

fn peel_ready_wave(
    remaining: VecDeque<Cluster>,
    elements: &[OutputElement],
    deferred_canvases: &[DeferredCanvas],
) -> (Vec<Cluster>, VecDeque<Cluster>) {
    let items: Vec<Cluster> = remaining.into_iter().collect();
    let spans: Vec<_> = deferred_canvases
        .iter()
        .filter_map(|canvas| {
            let (ceiling, end) = canvas_span(canvas, elements)?;
            Some((ceiling, end, canvas.area))
        })
        .collect();
    let mut blocked = vec![false; items.len()];
    for later_idx in 1..items.len() {
        blocked[later_idx] = (0..later_idx).any(|earlier_idx| {
            cluster_reads_cluster(&items[later_idx], &items[earlier_idx], elements)
                || cluster_reads_deferred_canvas(&items[later_idx], &items[earlier_idx], &spans)
        });
    }
    let mut wave = Vec::new();
    let mut deferred = VecDeque::new();
    for (cluster, is_blocked) in items.into_iter().zip(blocked) {
        if is_blocked {
            deferred.push_back(cluster);
        } else {
            wave.push(cluster);
        }
    }
    (wave, deferred)
}

fn collect_deferred_atlases(panes: &Panes, deferred: &VecDeque<Cluster>) -> HashSet<Id> {
    deferred
        .iter()
        .filter_map(|cluster| panes.atlas_surfaces.get(&cluster.anchor))
        .map(|entry| entry.atlas_id)
        .collect()
}

fn is_clean_standalone(
    panes: &mut Panes,
    cluster: &Cluster,
    area: ClusterArea,
    below: &[OutputElement],
    (clear, fourcc, intra_window, now): ([f32; 4], DrmFourcc, bool, Instant),
) -> bool {
    if shift_intra_window_backdrop(panes, cluster, area, (fourcc, intra_window, now), below) {
        return true;
    }
    let Some(glazed) = panes.surfaces.get_mut(&cluster.anchor) else {
        return false;
    };
    if glazed.backdrop.is_solid()
        || !glazed.backdrop.is_drawn()
        || (glazed.backdrop.halvings, glazed.backdrop.spread) != cluster.blur
        || glazed.backdrop.behind().0.format().fourcc != fourcc as u32
        || !glazed.backdrop.area.contains_rect(area.needed)
        || (!area.whole.contains_rect(glazed.backdrop.area) && !cluster.app)
    {
        return false;
    }
    if glazed.should_shrink(
        area.needed,
        area.whole,
        cluster.min_backdrop,
        (cluster.blur, cluster.resizing || cluster.stretched, now),
    ) {
        return false;
    }
    let oversized = !area.whole.contains_rect(glazed.backdrop.area);
    let update_clear = if intra_window || oversized {
        [0.0; 4]
    } else {
        clear
    };
    let update_within =
        cluster_update_within(area.needed, area.whole, glazed.backdrop.area, intra_window);
    if glazed
        .backdrop
        .is_unchanged(below, update_within, update_clear)
    {
        glazed.display_area = None;
        return true;
    }
    false
}

fn try_reuse_clean_atlas(
    panes: &mut Panes,
    cluster: &Cluster,
    area: ClusterArea,
    below: &[OutputElement],
    (clear, fourcc, intra_window): ([f32; 4], DrmFourcc, bool),
) -> Option<Id> {
    let entry = panes.atlas_surfaces.get_mut(&cluster.anchor)?;
    let live = panes
        .atlases
        .iter()
        .any(|s| s.id == entry.atlas_id && s.atlas.generation() == entry.generation);
    if !live || entry.fourcc != fourcc {
        return None;
    }
    if let (Some(new_within), Some(base_within)) = (area.tracked_within, entry.base_within) {
        let intra = IntraArea {
            needed: area.needed,
            base_within,
            new_within,
        };
        if let Some(id) = reuse_atlas_intra_window(entry, cluster, intra, below, intra_window) {
            return Some(id);
        }
        if intra_window && new_within.size != base_within.size {
            return None;
        }
    }
    let update_clear = if intra_window { [0.0; 4] } else { clear };
    if entry.blur != cluster.blur
        || entry.last_clear != update_clear.map(f32::to_bits)
        || !entry.slot.output_area.contains_rect(area.needed)
        || !area.whole.contains_rect(entry.slot.output_area)
    {
        return None;
    }
    let offset = Point::from((-entry.slot.output_area.loc.x, -entry.slot.output_area.loc.y));
    if elements_match(&entry.last_elements, below, entry.slot.output_area, offset) {
        entry.display_area = None;
        entry.display_content = None;
        return Some(entry.atlas_id);
    }
    None
}

fn reuse_atlas_stretched_behind_window(
    entry: &mut AtlasGlazed,
    cluster: &Cluster,
    area: IntraArea,
) -> Option<Id> {
    if !cluster.stretched || !blur_at_least(entry.blur, cluster.blur) {
        return None;
    }
    let sample_bounds = cluster.sample_bounds?;
    let mapped_valid = map_rect(entry.slot.output_area, area.base_within, area.new_within);
    let required = sample_bounds
        .intersection(area.new_within)
        .unwrap_or(sample_bounds);
    if !grown(mapped_valid, SCALED_VALID_SLACK).contains_rect(required) {
        return None;
    }
    entry.display_area = Some(map_rect(
        entry.slot.virtual_area,
        area.base_within,
        area.new_within,
    ));
    entry.display_content = Some(mapped_valid);
    Some(entry.atlas_id)
}

fn reuse_atlas_intra_window(
    entry: &mut AtlasGlazed,
    cluster: &Cluster,
    area: IntraArea,
    below: &[OutputElement],
    intra_window: bool,
) -> Option<Id> {
    if !intra_window {
        return reuse_atlas_stretched_behind_window(entry, cluster, area);
    }
    if area.new_within.size != area.base_within.size {
        if !blur_at_least(entry.blur, cluster.blur)
            || !cluster.stretched
            || cluster.content_stamp.is_none()
            || entry.last_stamp != cluster.content_stamp
        {
            return None;
        }
        let sample_bounds = cluster.sample_bounds?;
        if under_glass_stamp(below, sample_bounds) != entry.last_under_glass {
            return None;
        }
        let mapped_valid = map_rect(entry.slot.output_area, area.base_within, area.new_within);
        let slack_valid = grown(mapped_valid, SCALED_VALID_SLACK)
            .intersection(area.new_within)
            .unwrap_or(mapped_valid);
        if !slack_valid.contains_rect(sample_bounds) {
            return None;
        }
        entry.display_area = Some(map_rect(
            entry.slot.virtual_area,
            area.base_within,
            area.new_within,
        ));
        entry.display_content = Some(mapped_valid);
        return Some(entry.atlas_id);
    }
    if entry.blur != cluster.blur {
        return None;
    }
    let delta = area.new_within.loc - area.base_within.loc;
    let shifted_output = Rectangle::new(
        entry.slot.output_area.loc + delta,
        entry.slot.output_area.size,
    );
    let under_bounds = cluster.sample_bounds.unwrap_or(area.needed);
    let matches = cluster.content_stamp.is_some()
        && entry.last_stamp == cluster.content_stamp
        && entry.last_below_len == below.len()
        && under_glass_stamp(below, under_bounds) == entry.last_under_glass
        && shifted_output.contains_rect(area.needed);
    if !matches {
        return None;
    }
    if delta != Point::default() {
        entry.slot.output_area = shifted_output;
        entry.slot.virtual_area.loc += delta;
        entry.base_within = Some(area.new_within);
    }
    entry.display_area = None;
    entry.display_content = None;
    Some(entry.atlas_id)
}

fn classify_wave(
    renderer: &mut Renderer,
    ctx: &WaveCtx<'_>,
    panes: &mut Panes,
    elements: &[OutputElement],
    wave: &[Cluster],
    protected: &mut HashSet<Id>,
) -> (Vec<WaveOutcome>, Vec<DirtyItem>) {
    let mut outcomes = Vec::with_capacity(wave.len());
    let mut dirty = Vec::new();
    let fourcc = backdrop_fourcc(ctx.target);
    for (wave_idx, cluster) in wave.iter().enumerate() {
        let outcome = classify_one_cluster(
            renderer,
            ctx,
            panes,
            elements,
            (wave_idx, cluster, fourcc),
            protected,
            &mut dirty,
        );
        outcomes.push(outcome);
    }
    (outcomes, dirty)
}

fn glass_overshoot_fits_pad(cluster: &Cluster, capture_area: Rectangle<i32, Physical>) -> bool {
    let pad = slot_pad(cluster.blur.0, cluster.blur.1);
    let safe_bounds = grown(capture_area, (pad - 2).max(0));
    cluster.members.iter().all(|member| {
        member.found.placed.iter().all(|placed| {
            let ext = placed.extent().to_i32_up();
            let spill = if member.found.glass.bends && cluster.optics.refraction() > 0.0 {
                (4.0 * placed.scale.max(1.0)).ceil() as i32 + 2
            } else {
                2
            };
            let shorter = placed.rect.size.w.min(placed.rect.size.h).floor() as i32;
            let outward_bend = (placed.bend_reach(member.refraction) - shorter).max(0);
            safe_bounds.contains_rect(grown(ext, spill.max(outward_bend)))
        })
    })
}

fn try_reuse_or_solid(
    renderer: &mut Renderer,
    ctx: &WaveCtx<'_>,
    panes: &mut Panes,
    cluster: &Cluster,
    area: ClusterArea,
    (below, fourcc, intra_window, update_clear): (&[OutputElement], DrmFourcc, bool, [f32; 4]),
    protected: &mut HashSet<Id>,
) -> Option<WaveOutcome> {
    if fourcc == DrmFourcc::Abgr8888
        && let Some(solid_color) = uniform_solid_below(below, area.needed, update_clear)
    {
        let stamp = intra_window.then_some(cluster.content_stamp).flatten();
        let ok = log_glass_err(
            panes.fit_solid(
                renderer,
                cluster.anchor,
                (area.needed, area.tracked_within),
                (cluster.blur, fourcc),
                (solid_color, stamp),
            ),
            "cannot draw solid glass",
        );
        return Some(if ok {
            WaveOutcome::Standalone
        } else {
            WaveOutcome::Skip
        });
    }
    if is_clean_standalone(
        panes,
        cluster,
        area,
        below,
        (ctx.clear, fourcc, intra_window, ctx.now),
    ) {
        return Some(WaveOutcome::Standalone);
    }
    if let Some(atlas_id) = try_reuse_clean_atlas(
        panes,
        cluster,
        area,
        below,
        (ctx.clear, fourcc, intra_window),
    ) {
        protected.insert(atlas_id);
        return Some(WaveOutcome::Atlas);
    }
    None
}

fn classify_one_cluster(
    renderer: &mut Renderer,
    ctx: &WaveCtx<'_>,
    panes: &mut Panes,
    elements: &[OutputElement],
    (wave_idx, cluster, fourcc): (usize, &Cluster, DrmFourcc),
    protected: &mut HashSet<Id>,
    dirty: &mut Vec<DirtyItem>,
) -> WaveOutcome {
    let Some(needed) = cluster.needed else {
        return WaveOutcome::Skip;
    };
    let hidden = !needed.overlaps(ctx.output_whole)
        || ctx
            .visible_source
            .is_some_and(|visible| !needed.overlaps(visible));
    let Some(behind) = (!hidden && !renderer.device_lost())
        .then(|| cluster_behind_index(cluster))
        .flatten()
    else {
        return WaveOutcome::Skip;
    };
    let behind_end = cluster.members.first().and_then(|m| m.found.behind_end);
    let intra_window = behind_end.is_some();
    let whole = effective_whole(cluster.within, ctx.output_whole, intra_window);
    let below = behind_end.map_or(&elements[behind..], |end| &elements[behind..end]);
    if let Some(wp) = try_wallpaper_backdrop(
        renderer,
        ctx.wallpaper,
        panes,
        cluster,
        below,
        (ctx.target, intra_window, ctx.now),
    ) {
        return WaveOutcome::Wallpaper(wp);
    }
    let area = ClusterArea {
        needed,
        whole,
        tracked_within: tracked_within(cluster, intra_window),
    };
    let update_clear = if intra_window { [0.0; 4] } else { ctx.clear };
    let captured_below = prepare_intra_below(below, intra_window, cluster.surface_alpha);
    if let Some(outcome) = try_reuse_or_solid(
        renderer,
        ctx,
        panes,
        cluster,
        area,
        (&captured_below, fourcc, intra_window, update_clear),
        protected,
    ) {
        return outcome;
    }
    let capture_area = aligned_capture_area(needed, whole, cluster.blur);
    let bucket = (can_batch(MIN_ATLAS_REGIONS, cluster.blur)
        && glass_overshoot_fits_pad(cluster, capture_area))
    .then_some(AtlasBucketKey {
        halvings: cluster.blur.0,
        spread_bits: cluster.blur.1.to_bits(),
        fourcc: fourcc as u32,
    });
    dirty.push(DirtyItem {
        wave_idx,
        bucket,
        capture_area,
        needed,
        whole,
        behind,
        behind_end,
        intra_window,
        fourcc,
        update_clear,
    });
    WaveOutcome::Skip
}

fn resolve_dirty_items(
    renderer: &mut Renderer,
    ctx: &WaveCtx<'_>,
    panes: &mut Panes,
    elements: &[OutputElement],
    (wave, dirty): (&[Cluster], &[DirtyItem]),
    protected: &mut HashSet<Id>,
    outcomes: &mut [WaveOutcome],
) {
    let mut buckets: Vec<(AtlasBucketKey, Vec<usize>)> = Vec::new();
    let mut standalone = Vec::new();
    for (idx, item) in dirty.iter().enumerate() {
        let Some(key) = item.bucket else {
            standalone.push(idx);
            continue;
        };
        if let Some((_, group)) = buckets.iter_mut().find(|(existing, _)| *existing == key) {
            group.push(idx);
        } else {
            buckets.push((key, vec![idx]));
        }
    }
    for (key, indices) in buckets {
        let blur = (key.halvings, f32::from_bits(key.spread_bits));
        if !can_batch(indices.len(), blur)
            || !run_atlas_bucket(
                renderer,
                ctx,
                panes,
                elements,
                (wave, dirty, &indices),
                protected,
                outcomes,
            )
        {
            standalone.extend(indices);
        }
    }
    for idx in standalone {
        let item = &dirty[idx];
        let cluster = &wave[item.wave_idx];
        let below = item
            .behind_end
            .map_or(&elements[item.behind..], |end| &elements[item.behind..end]);
        let ok = prepare_cluster_backdrop(
            renderer,
            panes,
            cluster,
            (item.needed, item.whole, ctx.output_whole),
            below,
            (ctx.clear, item.fourcc, item.intra_window, ctx.now),
        );
        if ok {
            outcomes[item.wave_idx] = WaveOutcome::Standalone;
        }
    }
}

fn run_atlas_bucket(
    renderer: &mut Renderer,
    ctx: &WaveCtx<'_>,
    panes: &mut Panes,
    elements: &[OutputElement],
    (wave, dirty, indices): (&[Cluster], &[DirtyItem], &[usize]),
    protected: &mut HashSet<Id>,
    outcomes: &mut [WaveOutcome],
) -> bool {
    let first = &dirty[indices[0]];
    let blur = wave[first.wave_idx].blur;
    let capture_areas: Vec<Rectangle<i32, Physical>> =
        indices.iter().map(|&idx| dirty[idx].capture_area).collect();
    let Some(layout) = pack_regions(&capture_areas, blur) else {
        return false;
    };
    let atlas_idx =
        match panes.acquire_atlas(renderer, &layout, blur, first.fourcc, protected, ctx.now) {
            Ok(Some(idx)) => idx,
            Ok(None) => return false,
            Err(error) => {
                if !error.is_device_lost() {
                    tracing::warn!("cannot allocate glass blur atlas: {error}");
                }
                return false;
            }
        };
    let prepared_below: Vec<std::borrow::Cow<'_, [OutputElement]>> = indices
        .iter()
        .map(|&idx| {
            let item = &dirty[idx];
            let cluster = &wave[item.wave_idx];
            let raw = item
                .behind_end
                .map_or(&elements[item.behind..], |end| &elements[item.behind..end]);
            prepare_intra_below(raw, item.intra_window, cluster.surface_alpha)
        })
        .collect();
    let regions: Vec<AtlasRegion<'_>> = indices
        .iter()
        .zip(&prepared_below)
        .map(|(&idx, below)| {
            let item = &dirty[idx];
            AtlasRegion {
                area: item.capture_area,
                below,
                clear: item.update_clear,
            }
        })
        .collect();
    let packed = match panes.atlases[atlas_idx]
        .atlas
        .blur_regions(renderer, &regions, &layout, blur)
    {
        Ok(slots) => slots,
        Err(error) => {
            if !error.is_device_lost() {
                tracing::warn!("cannot blur glass atlas: {error}");
            }
            return false;
        }
    };
    let atlas_id = panes.atlases[atlas_idx].id;
    let generation = panes.atlases[atlas_idx].atlas.generation();
    protected.insert(atlas_id);
    panes.note_atlas_packed(atlas_id, indices.len(), layout.texture_size);
    record_atlas_slots(
        panes,
        &prepared_below,
        (wave, dirty, indices),
        packed,
        (atlas_id, generation, blur, ctx.now),
        outcomes,
    );
    true
}

fn record_atlas_slots(
    panes: &mut Panes,
    prepared_below: &[std::borrow::Cow<'_, [OutputElement]>],
    (wave, dirty, indices): (&[Cluster], &[DirtyItem], &[usize]),
    packed: Vec<PackedSlot>,
    (atlas_id, generation, blur, now): (Id, u64, (u32, f32), Instant),
    outcomes: &mut [WaveOutcome],
) {
    for ((&idx, below), slot) in indices.iter().zip(prepared_below).zip(packed) {
        let item = &dirty[idx];
        let cluster = &wave[item.wave_idx];
        if let Some(old) = panes.surfaces.remove(&cluster.anchor) {
            panes.keep(old.backdrop, now);
        }
        let under_bounds = cluster.sample_bounds.unwrap_or(item.needed);
        panes.atlas_surfaces.insert(
            cluster.anchor,
            AtlasGlazed {
                atlas_id,
                generation,
                slot,
                blur,
                fourcc: item.fourcc,
                last_elements: snapshot_below(below, slot.output_area),
                last_clear: item.update_clear.map(f32::to_bits),
                base_within: tracked_within(cluster, item.intra_window),
                display_area: None,
                display_content: None,
                last_stamp: item.intra_window.then_some(cluster.content_stamp).flatten(),
                last_below_len: below.len(),
                last_under_glass: item
                    .intra_window
                    .then(|| under_glass_stamp(below, under_bounds))
                    .flatten(),
            },
        );
        outcomes[item.wave_idx] = WaveOutcome::Atlas;
    }
}

fn emit_with_view(
    renderer: &mut Renderer,
    view: &BackdropView<'_>,
    ctx: &WaveCtx<'_>,
    slots: &mut HashMap<Id, PaneSlots>,
    cluster: &Cluster,
    (whole, oversized): (Rectangle<i32, Physical>, bool),
    elements: &mut Vec<OutputElement>,
) -> Vec<(usize, usize)> {
    let emit_ctx = (
        ctx.target,
        whole,
        ctx.clear,
        cluster.optics,
        ctx.visible_source.is_some(),
        cluster.members.len() == 1,
        oversized,
    );
    emit_cluster_members(
        renderer,
        view,
        slots,
        cluster,
        ctx.visible_source,
        emit_ctx,
        elements,
    )
}

fn emit_wave_outcomes(
    renderer: &mut Renderer,
    ctx: &WaveCtx<'_>,
    panes: &mut Panes,
    elements: &mut Vec<OutputElement>,
    wave: Vec<Cluster>,
    outcomes: Vec<WaveOutcome>,
    remaining: &mut VecDeque<Cluster>,
) {
    let mut pending: VecDeque<Cluster> = wave.into();
    for outcome in outcomes {
        let Some(cluster) = pending.pop_front() else {
            break;
        };
        let intra_window = cluster
            .members
            .first()
            .is_some_and(|m| m.found.behind_end.is_some());
        let whole = effective_whole(cluster.within, ctx.output_whole, intra_window);
        let spliced = match outcome {
            WaveOutcome::Skip => Vec::new(),
            WaveOutcome::Wallpaper(wp) => {
                let view = wallpaper_view(&wp.sampled, wp.area, wp.blur);
                emit_with_view(
                    renderer,
                    &view,
                    ctx,
                    &mut panes.slots,
                    &cluster,
                    (whole, false),
                    elements,
                )
            }
            WaveOutcome::Standalone => {
                let Some(glazed) = panes.surfaces.get(&cluster.anchor) else {
                    continue;
                };
                let view = glazed.view();
                let oversized = !whole.contains_rect(view.content_area);
                emit_with_view(
                    renderer,
                    &view,
                    ctx,
                    &mut panes.slots,
                    &cluster,
                    (whole, oversized),
                    elements,
                )
            }
            WaveOutcome::Atlas => {
                let Some((view, slots)) = panes.atlas_view_and_slots(cluster.anchor) else {
                    continue;
                };
                let oversized = !whole.contains_rect(view.content_area);
                emit_with_view(
                    renderer,
                    &view,
                    ctx,
                    slots,
                    &cluster,
                    (whole, oversized),
                    elements,
                )
            }
        };
        if !spliced.is_empty() {
            shift_clusters(&mut pending, &spliced);
            shift_clusters(remaining, &spliced);
        }
    }
}
