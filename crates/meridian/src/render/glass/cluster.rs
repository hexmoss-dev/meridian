use std::collections::VecDeque;

use meridian_renderer::glass::{
    grown,
    pane::{Contrast, Optics},
    reach, thinned,
};

use super::{
    Found, GlassOptics, clipped_extent, needed_area_clipped,
    panes::{Panes, pixels},
};
use crate::{
    geometry::{Physical, Rectangle, Size},
    render::OutputElement,
    renderer::programs::{box_shadow, rounded_rect, rounded_texture},
    scene::{Draw, Id},
};

// Pixel slack around a sibling glass pane's extent to accept its own
// anti-aliased border, stroke, or icon glyph painted on top of it.
const SIBLING_GLYPH_SLACK: i32 = 2;
// Upper physical thickness for a 1 logical px header divider up to 4x scale.
const BAND_HAIRLINE_MAX_PX: i32 = 4;
// Maximum compatible panes considered in one pairwise coalescing group:
// covers frosted frames with mounted crystal controls and app glass groups
// while keeping worst-case clustering work bounded.
const MAX_CLUSTER_CANDIDATES: usize = 64;
// Maximum `elements` span scanned between the topmost and bottommost
// pane of a coalesced cluster.
const MAX_CLUSTER_ELEMENT_SPAN: usize = 512;

#[derive(Clone, Copy, PartialEq, Eq)]
enum ClusterScope {
    Local {
        behind_end: Option<usize>,
        within: Option<Rectangle<i32, Physical>>,
        clip: Option<Rectangle<i32, Physical>>,
        overlaps_behind_window: bool,
    },
    BehindWindow,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct ClusterKey {
    scope: ClusterScope,
    frost: u32,
    app: bool,
    has_room: bool,
}

pub(super) struct Prepared {
    pub(super) found: Found,
    raw_behind: usize,
    pub(super) key: Id,
    pub(super) optics: Optics,
    pub(super) blur: (u32, f32),
    pub(super) refraction: f32,
    pub(super) needed: Option<Rectangle<i32, Physical>>,
    pub(super) sample_bounds: Option<Rectangle<i32, Physical>>,
    pub(super) extents: Vec<Rectangle<i32, Physical>>,
    cluster_key: Option<ClusterKey>,
}

pub(super) struct Cluster {
    pub(super) anchor: Id,
    pub(super) members: Vec<Prepared>,
    pub(super) needed: Option<Rectangle<i32, Physical>>,
    pub(super) sample_bounds: Option<Rectangle<i32, Physical>>,
    pub(super) optics: Optics,
    pub(super) blur: (u32, f32),
    pub(super) within: Option<Rectangle<i32, Physical>>,
    pub(super) min_backdrop: Option<Size<i32, Physical>>,
    pub(super) app: bool,
    pub(super) content_stamp: Option<u64>,
    pub(super) surface_alpha: f32,
    pub(super) stretched: bool,
    pub(super) resizing: bool,
    pub(super) has_room: bool,
}

impl Cluster {
    fn max_index(&self) -> usize {
        self.members
            .iter()
            .map(|member| member.found.index)
            .max()
            .unwrap_or(0)
    }
}

pub(super) fn effective_whole(
    within: Option<Rectangle<i32, Physical>>,
    output_whole: Rectangle<i32, Physical>,
    intra_window: bool,
) -> Rectangle<i32, Physical> {
    match within {
        // Keep intra-window backdrops in full window coordinates when the
        // window fits on the output so sliding across output edges during
        // workspace swipes preserves exact local coordinates without re-blur.
        Some(win)
            if intra_window
                && win.size.w <= output_whole.size.w
                && win.size.h <= output_whole.size.h =>
        {
            win
        }
        Some(within) => within.intersection(output_whole).unwrap_or(output_whole),
        None => output_whole,
    }
}

fn pane_needed_area(
    found: &Found,
    extents: &[Rectangle<i32, Physical>],
    visible_clip: Option<Rectangle<i32, Physical>>,
    blur: (u32, f32),
    refraction: f32,
    whole: Rectangle<i32, Physical>,
) -> Option<Rectangle<i32, Physical>> {
    if visible_clip.is_some()
        && extents
            .iter()
            .all(|&ext| clipped_extent(ext, visible_clip).is_none())
    {
        return None;
    }
    needed_area_clipped(
        &found.placed,
        visible_clip,
        found.room,
        reach(blur.0, blur.1),
        refraction,
        whole,
    )
}

pub(super) fn prepare_found(
    found: Found,
    elements: &[OutputElement],
    whole: Rectangle<i32, Physical>,
    scale: f64,
    optics: GlassOptics,
) -> Prepared {
    let optics = optics.of(found.app);
    let key = elements[found.index].id;
    let clip = elements[found.index].clip;
    let intra_window = found.behind_end.is_some();
    let whole_effective = effective_whole(found.within, whole, intra_window);
    let refraction = if found.glass.bends {
        optics.refraction()
    } else {
        0.0
    };
    let blur = thinned(found.glass.frost, optics.clarity, scale);
    let extents: Vec<Rectangle<i32, Physical>> = found
        .placed
        .iter()
        .map(|shape| shape.extent().to_i32_up())
        .collect();
    let visible_clip = intra_window.then_some(clip).flatten();
    let needed = pane_needed_area(
        &found,
        &extents,
        visible_clip,
        blur,
        refraction,
        whole_effective,
    );
    let sample_bounds = needed.and_then(|_| {
        needed_area_clipped(
            &found.placed,
            visible_clip,
            found.room,
            0,
            refraction,
            whole_effective,
        )
    });
    // Intra-window panes inside horizontal scroll clips (such as tab bars and
    // path bars) share the window backdrop while keeping per-member clip in
    // `emit_cluster_member`.
    let cluster_clip = if intra_window { None } else { clip };
    let cluster_key = (!found.behind_window
        && found.behind == found.index + 1 + found.skip_below
        && needed.is_some()
        && !extents.is_empty())
    .then_some(ClusterKey {
        scope: ClusterScope::Local {
            behind_end: found.behind_end,
            within: found.within,
            clip: cluster_clip,
            overlaps_behind_window: false,
        },
        frost: found.glass.frost,
        app: found.app,
        has_room: found.room.is_some(),
    });
    let raw_behind = found.behind;
    Prepared {
        found,
        raw_behind,
        key,
        optics,
        blur,
        refraction,
        needed,
        sample_bounds,
        extents,
        cluster_key,
    }
}

fn efficient_merge(a: Rectangle<i32, Physical>, b: Rectangle<i32, Physical>) -> bool {
    let merged = a.merge(b);
    let merged_px = pixels(merged);
    let separate_px = pixels(a) + pixels(b);
    if merged_px <= separate_px * 2 {
        return true;
    }
    let max_h = a.size.h.max(b.size.h);
    i64::from(merged.size.h) * 20 <= i64::from(max_h) * 27 && merged_px * 10 <= separate_px * 22
}

fn is_backdrop_band(item: &Prepared) -> bool {
    item.found.glass.contrast == Contrast::None
        && !item.found.placed.is_empty()
        && item
            .found
            .placed
            .iter()
            .all(|shape| shape.fade > 0.0 || shape.at_edge == [true; 4])
}

fn shapes_compatible(a: &[usize], b: &[usize], prepared: &[Prepared]) -> bool {
    for &ia in a {
        for &ib in b {
            let pa = &prepared[ia];
            let pb = &prepared[ib];
            let band_under =
                (is_backdrop_band(pa) && !is_backdrop_band(pb) && pa.found.index > pb.found.index)
                    || (is_backdrop_band(pb)
                        && !is_backdrop_band(pa)
                        && pb.found.index > pa.found.index);
            if band_under {
                continue;
            }
            for ea in &pa.extents {
                if pb.extents.iter().any(|eb| ea.overlaps(*eb)) {
                    return false;
                }
            }
        }
    }
    true
}

fn element_on_sibling(
    element_index: usize,
    area: Rectangle<i32, Physical>,
    owner: usize,
    members: &[usize],
    prepared: &[Prepared],
) -> bool {
    members
        .iter()
        .copied()
        .filter(|&other| {
            other != owner
                && !is_backdrop_band(&prepared[other])
                && element_index < prepared[other].found.index
        })
        .any(|other| {
            prepared[other]
                .extents
                .iter()
                .any(|&extent| grown(extent, SIBLING_GLYPH_SLACK).contains_rect(area))
        })
}

fn is_member_shadow(
    element_index: usize,
    element: &OutputElement,
    members: &[usize],
    prepared: &[Prepared],
    elements: &[OutputElement],
) -> bool {
    let Draw::Effect { shader, .. } = &element.draw else {
        return false;
    };
    if shader.name != box_shadow::SHADER.name {
        return false;
    }
    members.iter().any(|&member| {
        let member_index = prepared[member].found.index;
        element_index < member_index
            && elements[element_index..member_index].iter().all(|el| {
                matches!(&el.draw, Draw::Effect { shader, .. } if shader.name == box_shadow::SHADER.name)
            })
    })
}

fn overlaps_foreground_member(
    area: Rectangle<i32, Physical>,
    members: &[usize],
    prepared: &[Prepared],
) -> bool {
    members.iter().copied().any(|member| {
        !is_backdrop_band(&prepared[member])
            && prepared[member]
                .extents
                .iter()
                .any(|&extent| extent.overlaps(area))
    })
}

fn is_pictured_band_layer(element: &OutputElement) -> bool {
    if !element.opaque.is_empty() {
        return false;
    }
    match &element.draw {
        Draw::Texture(_) => true,
        Draw::Effect { shader, .. } => shader.name == rounded_texture::SHADER.name,
        Draw::Solid(_) => false,
    }
}

fn band_edge_flags(area: Rectangle<i32, Physical>, visible: Rectangle<i32, Physical>) -> [bool; 4] {
    let slack = SIBLING_GLYPH_SLACK;
    [
        area.loc.y <= visible.loc.y + slack,
        area.loc.x + area.size.w >= visible.loc.x + visible.size.w - slack,
        area.loc.y + area.size.h >= visible.loc.y + visible.size.h - slack,
        area.loc.x <= visible.loc.x + slack,
    ]
}

fn is_cut_band_slice(
    area: Rectangle<i32, Physical>,
    visible: Rectangle<i32, Physical>,
    translucent_solid: bool,
    members: &[usize],
    prepared: &[Prepared],
) -> bool {
    let slack = SIBLING_GLYPH_SLACK;
    if !grown(visible, slack).contains_rect(area) {
        return false;
    }
    let [top, right, bottom, left] = band_edge_flags(area, visible);
    let full_width = area.size.w >= visible.size.w - slack;
    let full_height = area.size.h >= visible.size.h - slack;
    if full_width && full_height {
        return true;
    }
    if translucent_solid {
        if full_width {
            return true;
        }
        let left_inset = area.loc.x - visible.loc.x;
        let right_inset = (visible.loc.x + visible.size.w) - (area.loc.x + area.size.w);
        let trimmed_strip =
            (top || bottom) && (left || right || (left_inset - right_inset).abs() <= slack);
        if trimmed_strip {
            return true;
        }
        let hairline = area.size.h <= BAND_HAIRLINE_MAX_PX || area.size.w <= BAND_HAIRLINE_MAX_PX;
        return hairline && !overlaps_foreground_member(area, members, prepared);
    }
    // Rounded window corner pictures cut from the band touch one horizontal
    // and one vertical edge of the band's visible rectangle.
    (top || bottom) && (left || right)
}

fn is_translucent_band_fill(element: &OutputElement) -> bool {
    if !element.opaque.is_empty() {
        return false;
    }
    match &element.draw {
        Draw::Solid(color) => color[3] * element.alpha < 1.0,
        Draw::Effect { shader, .. } => shader.name == rounded_rect::SHADER.name,
        Draw::Texture(_) => false,
    }
}

fn element_on_backdrop_band(
    element_index: usize,
    element: &OutputElement,
    area: Rectangle<i32, Physical>,
    members: &[usize],
    prepared: &[Prepared],
    elements: &[OutputElement],
) -> bool {
    let translucent_fill = is_translucent_band_fill(element);
    let pictured_band = !translucent_fill && is_pictured_band_layer(element);
    if !translucent_fill && !pictured_band {
        return false;
    }
    members.iter().copied().any(|other| {
        let band = &prepared[other];
        if !is_backdrop_band(band) || element_index >= band.found.index {
            return false;
        }
        let clip = elements[band.found.index].clip;
        band.extents.iter().any(|&extent| {
            let visible = clipped_extent(extent, clip).unwrap_or(extent);
            is_cut_band_slice(area, visible, translucent_fill, members, prepared)
        })
    })
}

fn pane_intervening_clean(
    owner: usize,
    max_behind: usize,
    members: &[usize],
    prepared: &[Prepared],
    elements: &[OutputElement],
) -> bool {
    let Some(needed) = prepared[owner].needed else {
        return false;
    };
    let start = prepared[owner].found.behind;
    for (elem_idx, element) in elements.iter().enumerate().take(max_behind).skip(start) {
        if members.iter().any(|&m| prepared[m].found.index == elem_idx) {
            continue;
        }
        let Some(area) = element.area() else {
            continue;
        };
        if area.overlaps(needed)
            && !element_on_sibling(elem_idx, area, owner, members, prepared)
            && !is_member_shadow(elem_idx, element, members, prepared, elements)
            && !element_on_backdrop_band(elem_idx, element, area, members, prepared, elements)
        {
            return false;
        }
    }
    !prepared.iter().enumerate().any(|(other_idx, other)| {
        !members.contains(&other_idx)
            && other.found.index >= start
            && other.found.index < max_behind
            && other.extents.iter().any(|&ext| {
                clipped_extent(ext, elements[other.found.index].clip)
                    .is_some_and(|area| area.overlaps(needed))
            })
    })
}

fn can_coalesce_group(
    members: &[usize],
    prepared: &[Prepared],
    elements: &[OutputElement],
) -> bool {
    let Some(min_index) = members.iter().map(|&m| prepared[m].found.index).min() else {
        return false;
    };
    let Some(max_behind) = members.iter().map(|&m| prepared[m].found.behind).max() else {
        return false;
    };
    if max_behind.saturating_sub(min_index) > MAX_CLUSTER_ELEMENT_SPAN {
        return false;
    }
    members
        .iter()
        .all(|&owner| pane_intervening_clean(owner, max_behind, members, prepared, elements))
}

fn pair_coalesces(
    a: &[usize],
    b: &[usize],
    prepared: &[Prepared],
    elements: &[OutputElement],
    combined: &mut Vec<usize>,
) -> bool {
    combined.clear();
    combined.extend_from_slice(a);
    combined.extend_from_slice(b);
    can_coalesce_group(combined, prepared, elements)
}

fn behind_window_interval_valid(a: &[usize], b: &[usize], prepared: &[Prepared]) -> bool {
    let low = a
        .iter()
        .chain(b)
        .map(|&idx| prepared[idx].raw_behind)
        .max()
        .unwrap_or(0);
    let high = a
        .iter()
        .chain(b)
        .map(|&idx| prepared[idx].found.behind)
        .min()
        .unwrap_or(0);
    low <= high
}

fn best_merge_pair(
    groups: &[(Vec<usize>, Rectangle<i32, Physical>)],
    prepared: &[Prepared],
    elements: &[OutputElement],
    (behind_window, allow_wide): (bool, bool),
    combined: &mut Vec<usize>,
) -> Option<(usize, usize)> {
    let mut best: Option<(usize, usize, i128, i128)> = None;
    for i in 0..groups.len() {
        for j in (i + 1)..groups.len() {
            let (rect_i, rect_j) = (groups[i].1, groups[j].1);
            if (!allow_wide && !efficient_merge(rect_i, rect_j))
                || !shapes_compatible(&groups[i].0, &groups[j].0, prepared)
            {
                continue;
            }
            let merged_px = i128::from(pixels(rect_i.merge(rect_j)));
            let separate_px = i128::from(pixels(rect_i) + pixels(rect_j));
            if best.is_some_and(|(_, _, bm, bs)| merged_px * bs >= bm * separate_px) {
                continue;
            }
            let valid = if behind_window {
                behind_window_interval_valid(&groups[i].0, &groups[j].0, prepared)
            } else {
                pair_coalesces(&groups[i].0, &groups[j].0, prepared, elements, combined)
            };
            if !valid {
                continue;
            }
            best = Some((i, j, merged_px, separate_px));
        }
    }
    best.map(|(i, j, _, _)| (i, j))
}

fn merge_key_chunk(
    chunk: &[usize],
    prepared: &[Prepared],
    elements: &[OutputElement],
    behind_window: bool,
    app: bool,
) -> Vec<Vec<usize>> {
    let mut groups: Vec<(Vec<usize>, Rectangle<i32, Physical>)> = chunk
        .iter()
        .filter_map(|&idx| Some((vec![idx], prepared[idx].needed?)))
        .collect();
    let allow_wide = behind_window && app && groups.len() >= 3;
    let mut combined = Vec::new();
    while let Some((i, j)) = best_merge_pair(
        &groups,
        prepared,
        elements,
        (behind_window, allow_wide),
        &mut combined,
    ) {
        let (other_members, other_rect) = groups.swap_remove(j);
        groups[i].0.extend(other_members);
        groups[i].1 = groups[i].1.merge(other_rect);
    }
    groups.into_iter().map(|(members, _)| members).collect()
}

fn build_cluster(mut members: Vec<Prepared>, panes: &Panes) -> Cluster {
    members.sort_by_key(|member| std::cmp::Reverse(member.found.index));
    let anchor = members
        .iter()
        .filter(|member| panes.surfaces.contains_key(&member.key))
        .max_by_key(|member| {
            (
                pixels(panes.surfaces[&member.key].backdrop.area),
                member.found.index,
            )
        })
        .unwrap_or(&members[0])
        .key;
    let needed = members
        .iter()
        .filter_map(|member| member.needed)
        .reduce(Rectangle::merge);
    let sample_bounds = members
        .iter()
        .filter_map(|member| member.sample_bounds)
        .reduce(Rectangle::merge);
    let optics = members[0].optics;
    let blur = members[0].blur;
    let first_within = members[0].found.within;
    let within = if members.len() > 1 && members[0].found.behind_window {
        first_within.filter(|_| {
            members
                .iter()
                .all(|member| member.found.within == first_within)
        })
    } else {
        first_within
    };
    let app = members[0].found.app;
    let first_stamp = members[0].found.content_stamp;
    let content_stamp = first_stamp.filter(|_| {
        members
            .iter()
            .all(|member| member.found.content_stamp == first_stamp)
    });
    let first_alpha = members[0].found.surface_alpha;
    let surface_alpha = if members
        .iter()
        .all(|member| member.found.surface_alpha.to_bits() == first_alpha.to_bits())
    {
        first_alpha
    } else {
        1.0
    };
    let stretched = members.iter().any(|member| member.found.stretched);
    let resizing = members.iter().any(|member| member.found.resizing);
    let has_room = members.iter().any(|member| member.found.room.is_some());
    let min_backdrop = members
        .iter()
        .filter_map(|member| member.found.min_backdrop)
        .reduce(|a, b| Size::from((a.w.max(b.w), a.h.max(b.h))));
    Cluster {
        anchor,
        members,
        needed,
        sample_bounds,
        optics,
        blur,
        within,
        min_backdrop,
        app,
        content_stamp,
        surface_alpha,
        stretched,
        resizing,
        has_room,
    }
}

pub(super) fn build_clusters(
    prepared: Vec<Prepared>,
    elements: &[OutputElement],
    panes: &Panes,
) -> Vec<Cluster> {
    let mut keyed: Vec<(ClusterKey, Vec<usize>)> = Vec::new();
    let mut index_groups: Vec<Vec<usize>> = Vec::new();
    for (idx, item) in prepared.iter().enumerate() {
        let Some(key) = item.cluster_key else {
            index_groups.push(vec![idx]);
            continue;
        };
        if let Some((_, bucket)) = keyed.iter_mut().find(|(existing, _)| *existing == key) {
            bucket.push(idx);
        } else {
            keyed.push((key, vec![idx]));
        }
    }
    for (key, bucket) in keyed {
        let behind_window = matches!(key.scope, ClusterScope::BehindWindow);
        for chunk in bucket.chunks(MAX_CLUSTER_CANDIDATES) {
            index_groups.extend(merge_key_chunk(
                chunk,
                &prepared,
                elements,
                behind_window,
                key.app,
            ));
        }
    }
    let mut slots: Vec<Option<Prepared>> = prepared.into_iter().map(Some).collect();
    let mut clusters: Vec<Cluster> = index_groups
        .into_iter()
        .filter_map(|group| {
            let members: Vec<Prepared> = group
                .into_iter()
                .filter_map(|idx| slots[idx].take())
                .collect();
            (!members.is_empty()).then(|| build_cluster(members, panes))
        })
        .collect();
    clusters.sort_by_key(|cluster| std::cmp::Reverse(cluster.max_index()));
    clusters
}

pub(super) fn shift_clusters(clusters: &mut VecDeque<Cluster>, spliced: &[(usize, usize)]) {
    for &(splice_index, added) in spliced {
        for cluster in clusters.iter_mut() {
            for member in &mut cluster.members {
                if member.found.index > splice_index {
                    member.found.index += added;
                }
                if member.found.behind > splice_index {
                    member.found.behind += added;
                }
                if let Some(end) = &mut member.found.behind_end
                    && *end > splice_index
                {
                    *end += added;
                }
            }
        }
    }
}

fn shift_member_splice(member: &mut Prepared, start: usize, old_end: usize, delta: isize) {
    if member.found.index >= old_end {
        member.found.index = member.found.index.saturating_add_signed(delta);
    }
    if member.found.behind >= old_end {
        member.found.behind = member.found.behind.saturating_add_signed(delta);
    } else if member.found.behind >= start {
        member.found.behind = start;
    }
    let Some(end) = &mut member.found.behind_end else {
        return;
    };
    if *end >= old_end {
        *end = end.saturating_add_signed(delta);
    } else if *end > start {
        *end = start;
    }
}

pub(super) fn shift_clusters_splice(
    clusters: &mut VecDeque<Cluster>,
    splice: crate::render::canvas::CornerSplice,
) {
    let old_end = splice.start + splice.old_len;
    let delta = splice.delta();
    if delta == 0 && splice.old_len == 0 {
        return;
    }
    for cluster in clusters.iter_mut() {
        for member in &mut cluster.members {
            shift_member_splice(member, splice.start, old_end, delta);
        }
    }
}

fn spatial_behind(
    elements: &[OutputElement],
    glass_extents: &[(usize, Rectangle<i32, Physical>)],
    start: usize,
    needed: Rectangle<i32, Physical>,
) -> usize {
    let mut index = start;
    while let Some(element) = elements.get(index) {
        let overlaps_element = element.area().is_some_and(|area| area.overlaps(needed));
        let overlaps_glass = glass_extents
            .iter()
            .any(|&(glass_idx, ext)| glass_idx == index && ext.overlaps(needed));
        if overlaps_element || overlaps_glass {
            break;
        }
        index += 1;
    }
    index
}

pub(super) fn resolve_behind_window_spatial(prepared: &mut [Prepared], elements: &[OutputElement]) {
    let glass_extents: Vec<(usize, Rectangle<i32, Physical>)> = prepared
        .iter()
        .flat_map(|item| {
            let idx = item.found.index;
            let clip = elements[idx].clip;
            item.extents
                .iter()
                .filter_map(move |&ext| Some((idx, clipped_extent(ext, clip)?)))
        })
        .collect();
    for item in prepared.iter_mut() {
        if !item.found.behind_window || item.extents.is_empty() {
            continue;
        }
        let Some(needed) = item.needed else {
            continue;
        };
        let effective = spatial_behind(elements, &glass_extents, item.found.behind, needed);
        item.found.behind = effective;
        // Stretched overview app cards keep per-window anchors so flying cards
        // reuse their own backdrop without splitting/merging shared pyramids.
        if item.found.app && item.found.stretched {
            item.cluster_key = None;
            continue;
        }
        item.cluster_key = Some(ClusterKey {
            scope: ClusterScope::BehindWindow,
            frost: item.found.glass.frost,
            app: item.found.app,
            has_room: item.found.room.is_some(),
        });
    }
}

pub(super) fn mark_intra_overlaps_behind_window(prepared: &mut [Prepared]) {
    let bw_extents: Vec<(usize, Rectangle<i32, Physical>)> = prepared
        .iter()
        .filter(|item| item.found.behind_window)
        .flat_map(|item| {
            let idx = item.found.index;
            item.extents.iter().copied().map(move |ext| (idx, ext))
        })
        .collect();
    if bw_extents.is_empty() {
        return;
    }
    for item in prepared.iter_mut() {
        let Some(ClusterKey {
            scope:
                ClusterScope::Local {
                    behind_end: Some(end),
                    overlaps_behind_window,
                    ..
                },
            ..
        }) = &mut item.cluster_key
        else {
            continue;
        };
        *overlaps_behind_window = bw_extents.iter().any(|&(bw_idx, bw_ext)| {
            bw_idx > item.found.index
                && bw_idx < *end
                && item.extents.iter().any(|ext| bw_ext.overlaps(*ext))
        });
    }
}
