//! Coalesces compatible intra-window frosted glass panes into shared backdrop
//! clusters and checks uniform-solid / opaque-backing fast paths.

use std::collections::HashMap;

use meridian_renderer::{
    OutputElement, canvas,
    geometry::{Physical, Rectangle},
    glass::{
        grown,
        pane::{Contrast, Placed},
        reach, thinned,
    },
    gpu::programs::{box_shadow, rounded_rect, rounded_texture},
    scene::{Draw, Id},
};

// Slack around a sibling glass pane's extent for anti-aliased strokes, borders,
// or icon glyphs painted directly over it.
const SIBLING_GLYPH_SLACK: i32 = 2;
// Upper physical thickness for a 1 logical px header divider up to 4x scale.
const BAND_HAIRLINE_MAX_PX: i32 = 4;
// Bounds pairwise clustering work within one blur bucket.
const MAX_CLUSTER_CANDIDATES: usize = 64;
// Bounds intervening element scans between the topmost and bottommost pane in
// a coalesced cluster.
const MAX_CLUSTER_ELEMENT_SPAN: usize = 512;
// Bounds translucent uniform layers composited in the 1x1 solid fast path.
const MAX_SOLID_LAYERS: usize = 8;

pub(super) struct PreparedPane<'a> {
    pub(super) pane: &'a canvas::GlassPane,
    pub(super) index: usize,
    pub(super) behind: usize,
    pub(super) placed: Placed,
    pub(super) blur: (u32, f32),
    pub(super) extent: Rectangle<i32, Physical>,
    pub(super) clip: Option<Rectangle<i32, Physical>>,
    pub(super) needed: Rectangle<i32, Physical>,
}

pub(super) struct PaneCluster<'a> {
    pub(super) anchor: Id,
    pub(super) members: Vec<PreparedPane<'a>>,
    pub(super) needed: Rectangle<i32, Physical>,
    pub(super) blur: (u32, f32),
}

impl PaneCluster<'_> {
    pub(super) fn max_index(&self) -> usize {
        self.members.iter().map(|m| m.index).max().unwrap_or(0)
    }

    pub(super) fn behind(&self) -> usize {
        self.members.iter().map(|m| m.behind).max().unwrap_or(0)
    }
}

pub(super) fn pixels(area: Rectangle<i32, Physical>) -> i64 {
    i64::from(area.size.w) * i64::from(area.size.h)
}

pub(super) fn prepare_panes<'a>(
    elements: &[OutputElement],
    panes: &'a [canvas::GlassPane],
    window: Rectangle<i32, Physical>,
    (clarity, refraction, scale): (f32, f32, f64),
) -> Vec<PreparedPane<'a>> {
    let mut prepared = Vec::new();
    for pane in panes {
        if pane.behind_window {
            continue;
        }
        let Some(index) = elements.iter().position(|el| el.id == pane.id) else {
            continue;
        };
        let placed = Placed {
            opacity: pane.placed.opacity * elements[index].alpha,
            ..pane.placed
        };
        if placed.opacity <= 0.0 {
            continue;
        }
        let clip = elements[index].clip;
        let Some(pane_window) = clip.map_or(Some(window), |cut| cut.intersection(window)) else {
            continue;
        };
        let extent = placed.extent().to_i32_up();
        let Some(visible) = extent.intersection(pane_window) else {
            continue;
        };
        let blur = thinned(pane.frost, f64::from(clarity), scale);
        let behind = (index + 1 + pane.skip_below).min(elements.len());
        let pad = reach(blur.0, blur.1) + placed.bend_reach(refraction);
        let Some(needed) = grown(visible, pad).intersection(window).filter(|needed| {
            elements[behind..]
                .iter()
                .filter_map(OutputElement::area)
                .any(|area| area.overlaps(*needed))
        }) else {
            continue;
        };
        prepared.push(PreparedPane {
            pane,
            index,
            behind,
            placed,
            blur,
            extent,
            clip,
            needed,
        });
    }
    prepared
}

pub(super) fn build_clusters<'a>(
    prepared: Vec<PreparedPane<'a>>,
    elements: &[OutputElement],
    existing: &HashMap<Id, Rectangle<i32, Physical>>,
) -> Vec<PaneCluster<'a>> {
    let mut buckets: Vec<(u32, Vec<usize>)> = Vec::new();
    for (idx, item) in prepared.iter().enumerate() {
        if let Some((_, group)) = buckets.iter_mut().find(|(f, _)| *f == item.pane.frost) {
            group.push(idx);
        } else {
            buckets.push((item.pane.frost, vec![idx]));
        }
    }
    let mut index_groups = Vec::new();
    for (_, bucket) in buckets {
        for chunk in bucket.chunks(MAX_CLUSTER_CANDIDATES) {
            index_groups.extend(merge_chunk(chunk, &prepared, elements));
        }
    }
    let mut slots: Vec<Option<PreparedPane<'a>>> = prepared.into_iter().map(Some).collect();
    let mut clusters: Vec<PaneCluster<'a>> = index_groups
        .into_iter()
        .filter_map(|group| {
            let mut members: Vec<_> = group.into_iter().filter_map(|i| slots[i].take()).collect();
            if members.is_empty() {
                return None;
            }
            members.sort_by_key(|m| std::cmp::Reverse(m.index));
            let anchor = members
                .iter()
                .filter(|m| existing.contains_key(&m.pane.id))
                .max_by_key(|m| (pixels(existing[&m.pane.id]), m.index))
                .unwrap_or(&members[0])
                .pane
                .id;
            let needed = members
                .iter()
                .map(|m| m.needed)
                .reduce(Rectangle::merge)
                .expect("non-empty cluster");
            let blur = members[0].blur;
            Some(PaneCluster {
                anchor,
                members,
                needed,
                blur,
            })
        })
        .collect();
    clusters.sort_by_key(|cluster| std::cmp::Reverse(cluster.max_index()));
    clusters
}

pub(super) fn shift_clusters(clusters: &mut [PaneCluster<'_>], spliced: &[(usize, usize)]) {
    for &(splice_index, added) in spliced {
        if added == 0 {
            continue;
        }
        for cluster in clusters.iter_mut() {
            for member in &mut cluster.members {
                if member.index > splice_index {
                    member.index += added;
                }
                if member.behind > splice_index {
                    member.behind += added;
                }
            }
        }
    }
}

pub(super) fn uniform_solid_below(
    below: &[OutputElement],
    needed: Rectangle<i32, Physical>,
    clear: [f32; 4],
) -> Option<[f32; 4]> {
    let mut layers = [[0.0_f32; 4]; MAX_SOLID_LAYERS];
    let mut layer_count = 0usize;
    let mut base = None;
    for element in below {
        let Some(area) = element.area() else {
            continue;
        };
        if !area.overlaps(needed) {
            continue;
        }
        let color = uniform_element_fill(element, area, needed)?;
        if color[3] >= 1.0 {
            base = Some(color);
            break;
        }
        if color[3] <= 0.0 {
            continue;
        }
        if layer_count >= MAX_SOLID_LAYERS {
            return None;
        }
        layers[layer_count] = color;
        layer_count += 1;
    }
    let mut combined = base.or_else(|| (clear[3] >= 1.0).then_some(clear))?;
    for layer in layers[..layer_count].iter().rev() {
        combined = composite_over(*layer, combined);
    }
    Some(combined)
}

pub(super) fn opaque_covers_rect(
    below: &[OutputElement],
    target: Rectangle<i32, Physical>,
) -> bool {
    if target.is_empty() {
        return true;
    }
    let mut covers = Vec::new();
    for element in below {
        if element.opaque.is_empty() {
            continue;
        }
        let Some(area) = element.area() else {
            continue;
        };
        if !area.overlaps(target) {
            continue;
        }
        for &opaque in &element.opaque {
            let Some(clipped) = opaque.intersection(area) else {
                continue;
            };
            if clipped.contains_rect(target) {
                return true;
            }
            if clipped.overlaps(target) {
                covers.push(clipped);
            }
        }
    }
    !covers.is_empty() && Rectangle::subtract_rects_many([target], covers).is_empty()
}

fn uniform_element_fill(
    element: &OutputElement,
    area: Rectangle<i32, Physical>,
    needed: Rectangle<i32, Physical>,
) -> Option<[f32; 4]> {
    if element.rotation.is_some()
        || !area.contains_rect(needed)
        || element.hole.is_some_and(|hole| hole.overlaps(needed))
    {
        return None;
    }
    if let Draw::Solid(color) = &element.draw {
        return Some(color.map(|c| c * element.alpha));
    }
    let (color, is_square) = meridian_renderer::rounded::uniform_rounded_fill(&element.draw)?;
    let covers = is_square
        || element
            .opaque
            .iter()
            .any(|opaque| opaque.contains_rect(needed));
    covers.then_some(color.map(|c| c * element.alpha))
}

fn composite_over(top: [f32; 4], bottom: [f32; 4]) -> [f32; 4] {
    let inv = (1.0 - top[3]).max(0.0);
    [
        top[0] + bottom[0] * inv,
        top[1] + bottom[1] * inv,
        top[2] + bottom[2] * inv,
        top[3] + bottom[3] * inv,
    ]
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

fn is_backdrop_band(item: &PreparedPane<'_>) -> bool {
    item.pane.contrast == Contrast::None
        && (item.placed.fade > 0.0 || item.placed.at_edge == [true; 4])
}

fn shapes_compatible(a: &[usize], b: &[usize], prepared: &[PreparedPane<'_>]) -> bool {
    for &ia in a {
        for &ib in b {
            let (pa, pb) = (&prepared[ia], &prepared[ib]);
            let band_under = (is_backdrop_band(pa) && !is_backdrop_band(pb) && pa.index > pb.index)
                || (is_backdrop_band(pb) && !is_backdrop_band(pa) && pb.index > pa.index);
            if !band_under && pa.extent.overlaps(pb.extent) {
                return false;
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
    prepared: &[PreparedPane<'_>],
) -> bool {
    members.iter().copied().any(|other| {
        other != owner
            && !is_backdrop_band(&prepared[other])
            && element_index < prepared[other].index
            && grown(prepared[other].extent, SIBLING_GLYPH_SLACK).contains_rect(area)
    })
}

fn is_member_shadow(
    element_index: usize,
    element: &OutputElement,
    members: &[usize],
    prepared: &[PreparedPane<'_>],
    elements: &[OutputElement],
) -> bool {
    let Draw::Effect { shader, .. } = &element.draw else {
        return false;
    };
    if shader.name != box_shadow::SHADER.name {
        return false;
    }
    members.iter().any(|&member| {
        let member_index = prepared[member].index;
        element_index < member_index
            && elements[element_index..member_index].iter().all(|el| {
                matches!(&el.draw, Draw::Effect { shader, .. } if shader.name == box_shadow::SHADER.name)
            })
    })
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

fn is_cut_band_slice(
    area: Rectangle<i32, Physical>,
    visible: Rectangle<i32, Physical>,
    translucent_fill: bool,
    members: &[usize],
    prepared: &[PreparedPane<'_>],
) -> bool {
    let slack = SIBLING_GLYPH_SLACK;
    if !grown(visible, slack).contains_rect(area) {
        return false;
    }
    let top = area.loc.y <= visible.loc.y + slack;
    let right = area.loc.x + area.size.w >= visible.loc.x + visible.size.w - slack;
    let bottom = area.loc.y + area.size.h >= visible.loc.y + visible.size.h - slack;
    let left = area.loc.x <= visible.loc.x + slack;
    let full_width = area.size.w >= visible.size.w - slack;
    let full_height = area.size.h >= visible.size.h - slack;
    if full_width && full_height {
        return true;
    }
    if translucent_fill {
        if full_width {
            return true;
        }
        let left_inset = area.loc.x - visible.loc.x;
        let right_inset = (visible.loc.x + visible.size.w) - (area.loc.x + area.size.w);
        if (top || bottom) && (left || right || (left_inset - right_inset).abs() <= slack) {
            return true;
        }
        let hairline = area.size.h <= BAND_HAIRLINE_MAX_PX || area.size.w <= BAND_HAIRLINE_MAX_PX;
        let hits_foreground = members
            .iter()
            .copied()
            .any(|m| !is_backdrop_band(&prepared[m]) && prepared[m].extent.overlaps(area));
        return hairline && !hits_foreground;
    }
    (top || bottom) && (left || right)
}

fn element_on_backdrop_band(
    element_index: usize,
    element: &OutputElement,
    area: Rectangle<i32, Physical>,
    members: &[usize],
    prepared: &[PreparedPane<'_>],
) -> bool {
    let translucent_fill = is_translucent_band_fill(element);
    if !translucent_fill && !is_pictured_band_layer(element) {
        return false;
    }
    members.iter().copied().any(|other| {
        let band = &prepared[other];
        if !is_backdrop_band(band) || element_index >= band.index {
            return false;
        }
        let visible = band
            .clip
            .and_then(|cut| band.extent.intersection(cut))
            .unwrap_or(band.extent);
        is_cut_band_slice(area, visible, translucent_fill, members, prepared)
    })
}

fn pane_intervening_clean(
    owner: usize,
    max_behind: usize,
    members: &[usize],
    prepared: &[PreparedPane<'_>],
    elements: &[OutputElement],
) -> bool {
    let needed = prepared[owner].needed;
    let start = prepared[owner].behind;
    for (elem_idx, element) in elements.iter().enumerate().take(max_behind).skip(start) {
        if members.iter().any(|&m| prepared[m].index == elem_idx) {
            continue;
        }
        let Some(area) = element.area() else {
            continue;
        };
        if area.overlaps(needed)
            && !element_on_sibling(elem_idx, area, owner, members, prepared)
            && !is_member_shadow(elem_idx, element, members, prepared, elements)
            && !element_on_backdrop_band(elem_idx, element, area, members, prepared)
        {
            return false;
        }
    }
    !prepared.iter().enumerate().any(|(other_idx, other)| {
        !members.contains(&other_idx)
            && other.index >= start
            && other.index < max_behind
            && other
                .clip
                .and_then(|cut| other.extent.intersection(cut))
                .unwrap_or(other.extent)
                .overlaps(needed)
    })
}

fn can_coalesce_group(
    members: &[usize],
    prepared: &[PreparedPane<'_>],
    elements: &[OutputElement],
) -> bool {
    let Some(min_index) = members.iter().map(|&m| prepared[m].index).min() else {
        return false;
    };
    let Some(max_behind) = members.iter().map(|&m| prepared[m].behind).max() else {
        return false;
    };
    if max_behind.saturating_sub(min_index) > MAX_CLUSTER_ELEMENT_SPAN {
        return false;
    }
    members
        .iter()
        .all(|&owner| pane_intervening_clean(owner, max_behind, members, prepared, elements))
}

fn best_merge_pair(
    groups: &[(Vec<usize>, Rectangle<i32, Physical>)],
    prepared: &[PreparedPane<'_>],
    elements: &[OutputElement],
    combined: &mut Vec<usize>,
) -> Option<(usize, usize)> {
    let mut best: Option<(usize, usize, i128, i128)> = None;
    for i in 0..groups.len() {
        for j in (i + 1)..groups.len() {
            let (rect_i, rect_j) = (groups[i].1, groups[j].1);
            if !efficient_merge(rect_i, rect_j)
                || !shapes_compatible(&groups[i].0, &groups[j].0, prepared)
            {
                continue;
            }
            let merged_px = i128::from(pixels(rect_i.merge(rect_j)));
            let separate_px = i128::from(pixels(rect_i) + pixels(rect_j));
            if best.is_some_and(|(_, _, bm, bs)| merged_px * bs >= bm * separate_px) {
                continue;
            }
            combined.clear();
            combined.extend_from_slice(&groups[i].0);
            combined.extend_from_slice(&groups[j].0);
            if can_coalesce_group(combined, prepared, elements) {
                best = Some((i, j, merged_px, separate_px));
            }
        }
    }
    best.map(|(i, j, _, _)| (i, j))
}

fn merge_chunk(
    chunk: &[usize],
    prepared: &[PreparedPane<'_>],
    elements: &[OutputElement],
) -> Vec<Vec<usize>> {
    let mut groups: Vec<(Vec<usize>, Rectangle<i32, Physical>)> = chunk
        .iter()
        .map(|&idx| (vec![idx], prepared[idx].needed))
        .collect();
    let mut combined = Vec::new();
    while let Some((i, j)) = best_merge_pair(&groups, prepared, elements, &mut combined) {
        let (other_members, other_rect) = groups.swap_remove(j);
        groups[i].0.extend(other_members);
        groups[i].1 = groups[i].1.merge(other_rect);
    }
    groups.into_iter().map(|(members, _)| members).collect()
}
