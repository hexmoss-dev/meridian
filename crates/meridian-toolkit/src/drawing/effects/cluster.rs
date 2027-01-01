//! Coalesces compatible intra-window frosted glass panes into shared backdrop
//! clusters and checks uniform-solid / opaque-backing fast paths.

use std::collections::HashMap;

use meridian_renderer::{
    OutputElement, canvas,
    geometry::{Physical, Rectangle},
    glass::{
        cluster::{
            MAX_CLUSTER_CANDIDATES, MAX_CLUSTER_ELEMENT_SPAN, SIBLING_GLYPH_SLACK, efficient_merge,
            is_cut_band_slice, is_member_shadow, is_pictured_band_layer, is_translucent_band_fill,
            pixels,
        },
        grown,
        pane::{Contrast, Placed},
        reach, thinned,
    },
    scene::Id,
};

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
        is_cut_band_slice(area, visible, translucent_fill, || {
            members
                .iter()
                .copied()
                .any(|m| !is_backdrop_band(&prepared[m]) && prepared[m].extent.overlaps(area))
        })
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
            && !is_member_shadow(
                elem_idx,
                element,
                elements,
                members.iter().map(|&m| prepared[m].index),
            )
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
