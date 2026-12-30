use std::{rc::Rc, time::Instant};

use foldhash::HashMap;
use meridian_kms::drm::buffer::DrmFourcc;
use meridian_renderer::glass::pane::{
    Contrast, Optics, Pane, Placed, glass_thickness, match_glass_tint,
};
use meridian_vulkan::{Renderer, Texture, VulkanError};

use super::{
    backdrop::{WallpaperCtx, prepare_cluster_backdrop, try_wallpaper_backdrop},
    cluster::{Cluster, Prepared, effective_whole},
    panes::{BackdropView, Panes, wallpaper_view},
};
use crate::{
    color::NamedPrimaries,
    geometry::{Physical, Point, Rectangle, Transform},
    glass::Glass,
    render::{OutputElement, target::Target},
    renderer,
    scene::{self, Content, Draw, History, Id, Sampled},
};

#[derive(Debug, Default)]
pub(super) struct PaneSlots {
    pub(super) ids: Vec<Id>,
    pub(super) insides: Vec<Id>,
    pub(super) behinds: Vec<Id>,
    pub(super) baked: Vec<Option<BakedPane>>,
}

#[derive(Debug)]
pub(super) struct BakedPane {
    pub(super) key: BakeKey,
    pub(super) texture: Texture,
    pub(super) history: Rc<History>,
    pub(super) opaque: Vec<Rectangle<i32, Physical>>,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct WindowClip {
    pub(super) clip: Option<(Rectangle<f64, Physical>, [f64; 4])>,
    pub(super) normalize_alpha: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct BakeKey {
    area: Rectangle<i32, Physical>,
    backdrop_id: Id,
    backdrop_area: Rectangle<i32, Physical>,
    blur_count: u64,
    blur_spec: u64,
    fourcc: u32,
    rect: [u64; 4],
    radii: [u64; 4],
    opacity: u32,
    fade: u64,
    scale: u64,
    at_edge: [bool; 4],
    contrast: Contrast,
    thickness: u32,
    clarity: u32,
    refraction: u32,
    white: u32,
    rimmed: bool,
    lens: bool,
    clip: Option<([u64; 4], [u64; 4])>,
    normalize_alpha: bool,
    bt2020: bool,
    simple_corners: bool,
    tint: [u32; 4],
}

impl BakeKey {
    #[expect(
        clippy::too_many_arguments,
        reason = "captures every parameter that determines a baked 1x glass pane texture"
    )]
    pub(super) fn of(
        area: Rectangle<i32, Physical>,
        (backdrop_id, backdrop_area, blur_count, blur_spec): (
            Id,
            Rectangle<i32, Physical>,
            u64,
            u64,
        ),
        fourcc: DrmFourcc,
        shape: &Placed,
        glass: &Glass,
        (optics, refraction, rimmed): (Optics, f32, bool),
        window_clip: WindowClip,
        target: &Target,
        simple_corners: bool,
        tint: [f32; 4],
    ) -> Self {
        let bt2020 = target.description.named == Some(NamedPrimaries::Bt2020)
            || target.description.primaries == NamedPrimaries::Bt2020.primaries();
        Self {
            area,
            backdrop_id,
            backdrop_area,
            blur_count,
            blur_spec,
            fourcc: fourcc as u32,
            rect: [
                shape.rect.loc.x.to_bits(),
                shape.rect.loc.y.to_bits(),
                shape.rect.size.w.to_bits(),
                shape.rect.size.h.to_bits(),
            ],
            radii: shape.radii.map(f64::to_bits),
            opacity: shape.opacity.to_bits(),
            fade: shape.fade.to_bits(),
            scale: shape.scale.to_bits(),
            at_edge: shape.at_edge,
            contrast: glass.contrast,
            thickness: glass_thickness(glass.frost).to_bits(),
            clarity: (optics.clarity as f32).to_bits(),
            refraction: refraction.to_bits(),
            white: target.white().to_bits(),
            rimmed,
            lens: glass.frost == 0,
            clip: window_clip.clip.map(|(rect, radii)| {
                (
                    [
                        rect.loc.x.to_bits(),
                        rect.loc.y.to_bits(),
                        rect.size.w.to_bits(),
                        rect.size.h.to_bits(),
                    ],
                    radii.map(f64::to_bits),
                )
            }),
            normalize_alpha: window_clip.normalize_alpha,
            bt2020,
            simple_corners,
            tint: tint.map(f32::to_bits),
        }
    }
}

pub(super) fn emit_cluster_members(
    renderer: &mut Renderer,
    view: &BackdropView<'_>,
    slots: &mut HashMap<Id, PaneSlots>,
    cluster: &Cluster,
    visible_source: Option<Rectangle<i32, Physical>>,
    ctx: (
        &Target,
        Rectangle<i32, Physical>,
        [f32; 4],
        Optics,
        bool,
        bool,
        bool,
    ),
    elements: &mut Vec<OutputElement>,
) -> Vec<(usize, usize)> {
    cluster
        .members
        .iter()
        .filter(|member| {
            visible_source
                .is_none_or(|visible| member.needed.is_some_and(|needed| needed.overlaps(visible)))
        })
        .filter_map(|member| {
            let added = emit_cluster_member(renderer, view, slots, member, ctx, elements);
            (added > 0).then_some((member.found.index, added))
        })
        .collect()
}

pub(super) fn glaze_cluster(
    renderer: &mut Renderer,
    (target, output_whole, now, wallpaper_ctx): (
        &Target,
        Rectangle<i32, Physical>,
        Instant,
        Option<WallpaperCtx<'_>>,
    ),
    clear: [f32; 4],
    visible_source: Option<Rectangle<i32, Physical>>,
    panes: &mut Panes,
    elements: &mut Vec<OutputElement>,
    cluster: &Cluster,
) -> Vec<(usize, usize)> {
    let Some(cluster_needed) = cluster.needed else {
        return Vec::new();
    };
    let hidden = !cluster_needed.overlaps(output_whole)
        || visible_source.is_some_and(|visible| !cluster_needed.overlaps(visible));
    if hidden || renderer.device_lost() {
        return Vec::new();
    }
    let behind_window = cluster.members[0].found.behind_window;
    let cluster_behind = if behind_window {
        cluster.members.iter().map(|m| m.found.behind).min()
    } else {
        cluster.members.iter().map(|m| m.found.behind).max()
    };
    let Some(cluster_behind) = cluster_behind else {
        return Vec::new();
    };
    let behind_end = cluster.members[0].found.behind_end;
    let intra_window = behind_end.is_some();
    let whole = effective_whole(cluster.within, output_whole, intra_window);
    let below = behind_end.map_or(&elements[cluster_behind..], |end| {
        &elements[cluster_behind..end]
    });
    let single_member = cluster.members.len() == 1;
    if let Some(wp) = try_wallpaper_backdrop(
        renderer,
        wallpaper_ctx,
        panes,
        cluster,
        below,
        (target, intra_window, now),
    ) {
        let view = wallpaper_view(&wp.sampled, wp.area, wp.blur);
        let ctx = (
            target,
            whole,
            clear,
            cluster.optics,
            visible_source.is_some(),
            single_member,
            false,
        );
        return emit_cluster_members(
            renderer,
            &view,
            &mut panes.slots,
            cluster,
            visible_source,
            ctx,
            elements,
        );
    }
    if !prepare_cluster_backdrop(
        renderer,
        panes,
        cluster,
        (cluster_needed, whole, output_whole),
        below,
        (clear, backdrop_fourcc(target), intra_window, now),
    ) {
        return Vec::new();
    }
    let Some(glazed) = panes.surfaces.get(&cluster.anchor) else {
        return Vec::new();
    };
    let view = glazed.view();
    let oversized = !whole.contains_rect(view.content_area);
    let ctx = (
        target,
        whole,
        clear,
        cluster.optics,
        visible_source.is_some(),
        single_member,
        oversized,
    );
    emit_cluster_members(
        renderer,
        &view,
        &mut panes.slots,
        cluster,
        visible_source,
        ctx,
        elements,
    )
}

fn emit_cluster_member(
    renderer: &mut Renderer,
    view: &BackdropView<'_>,
    all_slots: &mut HashMap<Id, PaneSlots>,
    member: &Prepared,
    (target, whole, clear, optics, magnified, single_member, oversized): (
        &Target,
        Rectangle<i32, Physical>,
        [f32; 4],
        Optics,
        bool,
        bool,
        bool,
    ),
    elements: &mut Vec<OutputElement>,
) -> usize {
    let index = member.found.index;
    let clip = elements[index].clip;
    let rotation = elements[index].rotation;
    let slots = all_slots.entry(member.key).or_default();
    let count = member.found.placed.len();
    slots.ids.resize_with(count.max(slots.ids.len()), Id::new);
    slots
        .insides
        .resize_with(count.max(slots.insides.len()), Id::new);
    slots
        .behinds
        .resize_with(count.max(slots.behinds.len()), Id::new);
    let rimmed = member.found.glass.bends
        && (member.found.glass.contrast != Contrast::None || member.found.glass.frost == 0);
    let window_clip = WindowClip {
        clip: member.found.clip,
        normalize_alpha: member.found.behind_end.is_some() || oversized,
    };
    let rotated = rotation.is_some();
    let can_cull_behind = single_member
        && !oversized
        && !rotated
        && count == 1
        && member.found.behind == index + 1 + member.found.skip_below
        && member.found.behind_end.is_none()
        && clear[3] >= 1.0
        && *target == Target::SDR;
    let tint = if count == 1 && index > 0 && elements[index - 1].rotation == rotation {
        let matched = match_glass_tint(&elements[index - 1], &member.found.placed[0], clip);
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
    let built = build_glazed_elements(
        renderer,
        view,
        slots,
        &member.found.placed,
        &member.found.glass,
        (optics, member.refraction, rimmed),
        window_clip,
        (target, whole, magnified),
        can_cull_behind,
        tint,
    );
    let pane_els: Vec<OutputElement> = built
        .into_iter()
        .map(|mut element| {
            if let Some(clip) = clip {
                element = element.clipped(clip);
            }
            if let Some(rotation) = rotation {
                element.set_rotation(rotation);
            }
            element
        })
        .collect();
    let added = pane_els.len();
    elements.splice(index + 1..=index, pane_els);
    added
}

#[expect(
    clippy::too_many_arguments,
    reason = "selects baked or live shader glass elements for one surface"
)]
fn build_glazed_elements(
    renderer: &mut Renderer,
    view: &BackdropView<'_>,
    slots: &mut PaneSlots,
    placed: &[Placed],
    glass: &Glass,
    (optics, refraction, rimmed): (Optics, f32, bool),
    window_clip: WindowClip,
    (target, whole, magnified): (&Target, Rectangle<i32, Physical>, bool),
    can_cull_behind: bool,
    tint: [f32; 4],
) -> Vec<OutputElement> {
    if magnified
        && let Some(baked) = baked_pane_elements(
            renderer,
            view,
            slots,
            placed,
            glass,
            (optics, refraction, rimmed),
            window_clip,
            (target, whole),
            tint,
        )
    {
        return baked;
    }
    if !magnified {
        slots.baked.clear();
    }
    pane_elements(
        view,
        slots,
        placed,
        glass,
        (optics, refraction),
        window_clip,
        (target, can_cull_behind, tint),
    )
}

pub(super) fn backdrop_fourcc(target: &Target) -> DrmFourcc {
    if *target == Target::SDR {
        DrmFourcc::Abgr8888
    } else {
        DrmFourcc::Abgr16161616f
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "constructs one Pane with backdrop, optics, and optional window clip"
)]
pub(super) fn build_pane(
    view: &BackdropView<'_>,
    (id, inside_id): (Id, Id),
    shape: Placed,
    glass: &Glass,
    (optics, refraction, rimmed): (Optics, f32, bool),
    window_clip: WindowClip,
    white: f32,
    behind: Option<(Id, Texture, Rc<History>)>,
    tint: [f32; 4],
) -> Pane {
    Pane {
        id,
        inside_id,
        blur: view.blur.clone(),
        history: view.blur_history.clone(),
        area: view.area,
        shape,
        contrast: glass.contrast,
        clarity: optics.clarity as f32,
        refraction,
        thickness: glass_thickness(glass.frost),
        white,
        rimmed,
        lens: glass.frost == 0,
        clip: window_clip.clip,
        normalize_alpha: window_clip.normalize_alpha,
        behind,
        tint,
    }
}

fn pane_elements(
    view: &BackdropView<'_>,
    slots: &PaneSlots,
    placed: &[Placed],
    glass: &Glass,
    (optics, refraction): (Optics, f32),
    window_clip: WindowClip,
    (target, can_cull_behind, tint): (&Target, bool, [f32; 4]),
) -> Vec<OutputElement> {
    let rimmed = glass.bends && (glass.contrast != Contrast::None || glass.frost == 0);
    placed
        .iter()
        .zip(slots.ids.iter().zip(&slots.insides).zip(&slots.behinds))
        .rev()
        .flat_map(|(shape, ((id, inside_id), behind_id))| {
            let sharp_behind = (can_cull_behind && shape.opacity > 0.0 && shape.opacity < 1.0)
                .then(|| (*behind_id, view.behind.0.clone(), view.behind.1.clone()));
            let pane = build_pane(
                view,
                (*id, *inside_id),
                *shape,
                glass,
                (optics, refraction, rimmed),
                window_clip,
                target.white(),
                sharp_behind,
                tint,
            );
            pane.elements_for(target)
        })
        .collect()
}

/// Bakes each glass shape at 1x resolution into a cached texture so magnified
/// views sample a plain texture instead of running the refraction shader per
/// magnified screen fragment.
#[expect(
    clippy::too_many_arguments,
    reason = "bakes magnified 1x glass textures for a pane using its shared backdrop and slots"
)]
fn baked_pane_elements(
    renderer: &mut Renderer,
    view: &BackdropView<'_>,
    slots: &mut PaneSlots,
    placed: &[Placed],
    glass: &Glass,
    (optics, refraction, rimmed): (Optics, f32, bool),
    window_clip: WindowClip,
    (target, whole): (&Target, Rectangle<i32, Physical>),
    tint: [f32; 4],
) -> Option<Vec<OutputElement>> {
    let fourcc = backdrop_fourcc(target);
    let blur_count = view.blur_count;
    let backdrop_area = view.area;
    let simple_corners = renderer.simple_corners;
    slots.baked.resize_with(placed.len(), || None);
    let mut elements = Vec::with_capacity(placed.len());
    for (slot_idx, shape) in placed.iter().enumerate().rev() {
        let Some(area) = (shape.opacity > 0.0)
            .then(|| shape.extent().to_i32_up().intersection(whole))
            .flatten()
        else {
            slots.baked[slot_idx] = None;
            continue;
        };
        let key = BakeKey::of(
            area,
            (view.id, backdrop_area, blur_count, view.blur_spec),
            fourcc,
            shape,
            glass,
            (optics, refraction, rimmed),
            window_clip,
            target,
            simple_corners,
            tint,
        );
        if slots.baked[slot_idx]
            .as_ref()
            .is_none_or(|cached| cached.key != key)
            && let Err(error) = bake_pane_slot(
                renderer,
                view,
                slots,
                slot_idx,
                &key,
                shape,
                glass,
                (optics, refraction, rimmed),
                window_clip,
                (target, fourcc),
                tint,
            )
        {
            if !error.is_device_lost() {
                tracing::warn!("cannot cache magnified glass pane: {error}");
            }
            slots.baked[slot_idx] = None;
            return None;
        }
        if let Some(baked) = &slots.baked[slot_idx] {
            elements.push(baked_element(slots.ids[slot_idx], baked));
        }
    }
    Some(elements)
}

#[expect(
    clippy::too_many_arguments,
    reason = "bakes one 1x glass pane into its cached texture slot"
)]
fn bake_pane_slot(
    renderer: &mut Renderer,
    view: &BackdropView<'_>,
    slots: &mut PaneSlots,
    slot_idx: usize,
    key: &BakeKey,
    shape: &Placed,
    glass: &Glass,
    (optics, refraction, rimmed): (Optics, f32, bool),
    window_clip: WindowClip,
    (target, fourcc): (&Target, DrmFourcc),
    tint: [f32; 4],
) -> Result<(), VulkanError> {
    let area = key.area;
    let raw = build_pane(
        view,
        (slots.ids[slot_idx], slots.insides[slot_idx]),
        *shape,
        glass,
        (optics, refraction, rimmed),
        window_clip,
        target.white(),
        None,
        tint,
    )
    .elements_for(target);
    let opaque: Vec<Rectangle<i32, Physical>> = if shape.opacity >= 1.0 {
        raw.iter()
            .flat_map(|element| element.opaque.iter().copied())
            .filter_map(|rect| rect.intersection(area))
            .collect()
    } else {
        Vec::new()
    };
    let offset = Point::from((-area.loc.x, -area.loc.y));
    let shifted: Vec<OutputElement> = raw
        .into_iter()
        .map(|element| element.clipped(area).moved(offset))
        .collect();
    let wanted_size = (area.size.w.cast_unsigned(), area.size.h.cast_unsigned());
    let reused = slots.baked[slot_idx].take().filter(|cached| {
        cached.texture.size() == wanted_size && cached.texture.format().fourcc == fourcc as u32
    });
    let (texture, history) = match reused {
        Some(cached) => (cached.texture, cached.history),
        None => (
            renderer::texture_of(renderer, "baked glass", fourcc, (area.size.w, area.size.h))?,
            Rc::new(History::default()),
        ),
    };
    scene::record_into(
        renderer,
        &texture,
        shifted,
        area.size,
        Transform::Normal,
        [0.0; 4],
    )?;
    history.changed(vec![Rectangle::from_size(
        (area.size.w, area.size.h).into(),
    )]);
    slots.baked[slot_idx] = Some(BakedPane {
        key: *key,
        texture,
        history,
        opaque,
    });
    Ok(())
}

fn baked_element(id: Id, baked: &BakedPane) -> OutputElement {
    let (width, height) = baked.texture.size();
    let mut element = OutputElement::new(
        id,
        baked.key.area,
        Draw::Texture(Sampled {
            image: baked.texture.clone(),
            src: Rectangle::from_size((f64::from(width), f64::from(height)).into()),
            transform: Transform::Normal,
            content: Some(Content::of(&baked.history)),
        }),
    );
    element.opaque.clone_from(&baked.opaque);
    element
}
