//! Rotated-quad draw path using per-damage-rect hardware scissors.

use std::borrow::Cow;

use glam::{Mat3, Vec2, Vec3};
use meridian_vulkan::{self as vulkan, Params as _, Texture, VulkanError};

use super::{
    Draw, Element, Input, Rotation, Sampled, View, affine, read_f32, read_mat3, rounded_rect_uncut,
    rounded_texture_uncut, sampling_matrix, scale_rect, standard, texture_matrix,
};
use crate::{
    geometry::{Physical, Rectangle, Size, Transform},
    gpu::programs::{
        glass, glass_inside, rounded_rect, rounded_texture, rounded_texture_converted,
    },
};

type Rect = Rectangle<i32, Physical>;

const OPAQUE_FOURCCS: [u32; 4] = [
    u32::from_le_bytes(*b"XR24"),
    u32::from_le_bytes(*b"XB24"),
    u32::from_le_bytes(*b"XR30"),
    u32::from_le_bytes(*b"XB30"),
];
// Minimum inset (pre-rotation physical pixels) separating the interior plain
// fast path from outer straight-edge AA skirts and padded rounded-corner cuts.
const ROTATED_EDGE_INSET: i32 = 2;
const MIN_INTERIOR_SIDE: i32 = 8;
// Maximum overdraw pixels accepted when merging fragmented occlusion slivers
// of a rotated element into fewer hardware-scissor draw passes.
const COALESCE_MAX_WASTE: i64 = 196_608;
// Cap on sliver count considered for pairwise greedy coalescing.
const MAX_PAIRWISE_SLIVERS: usize = 48;

#[derive(Clone, Copy)]
pub(super) struct FrameClip {
    pub(super) size: Size<i32, Physical>,
    pub(super) transform: Transform,
    pub(super) view: Option<View>,
}

impl FrameClip {
    fn scissor(
        self,
        rect: Rectangle<i32, Physical>,
        target_size: (u32, u32),
    ) -> Option<vulkan::Region> {
        let screen = match self.view {
            Some(view) => view.to_screen_rect(rect, self.size)?,
            None => rect,
        };
        let buffer = self.transform.invert().transform_size(self.size);
        let area = self
            .transform
            .invert()
            .transform_rect_in(screen, &self.size);
        let target = Size::from((target_size.0.cast_signed(), target_size.1.cast_signed()));
        let (scaled, _) = scale_rect(area, buffer, target)?;
        Some(vulkan::Region {
            x: scaled.loc.x.cast_unsigned(),
            y: scaled.loc.y.cast_unsigned(),
            width: scaled.size.w.cast_unsigned(),
            height: scaled.size.h.cast_unsigned(),
        })
    }
}

// Whole-texture draws (unrounded windows, closing snapshots, thumbnails) get
// analytical straight-edge AA via `rounded_texture::SHADER`; sub-rect atlas
// draws (such as 9-slice shadow pieces) stay on the direct path so adjacent
// slices never double-blend at shared seams.
fn is_whole_texture(sampled: &Sampled<Texture>) -> bool {
    let (tw, th) = sampled.image.size();
    tw > 0
        && th > 0
        && sampled.src.loc.x <= 0.5
        && sampled.src.loc.y <= 0.5
        && sampled.src.loc.x + sampled.src.size.w >= f64::from(tw) - 0.5
        && sampled.src.loc.y + sampled.src.size.h >= f64::from(th) - 0.5
}

fn rounded_texture_edge_expand(
    params: &[u8],
    sampled: &Sampled<Texture>,
    dst: Rectangle<i32, Physical>,
    local_rect: Rectangle<i32, Physical>,
) -> [f32; 4] {
    let shape_w = read_f32(params, 48);
    let shape_h = read_f32(params, 52);
    if !shape_w.is_finite() || !shape_h.is_finite() || shape_w <= 0.0 || shape_h <= 0.0 {
        return [0.0; 4];
    }
    let m = read_mat3(params, 0) * sampling_matrix(sampled, dst.size);
    let lx = (local_rect.loc.x - dst.loc.x) as f32;
    let ty = (local_rect.loc.y - dst.loc.y) as f32;
    let rx = lx + local_rect.size.w as f32;
    let by = ty + local_rect.size.h as f32;
    let p0 = (m * Vec3::new(lx, ty, 1.0)).truncate();
    let p1 = (m * Vec3::new(rx, by, 1.0)).truncate();
    [
        if p0.x.min(p1.x) <= 0.6 { 1.0 } else { 0.0 },
        if p0.y.min(p1.y) <= 0.6 { 1.0 } else { 0.0 },
        if p0.x.max(p1.x) >= shape_w - 0.6 {
            1.0
        } else {
            0.0
        },
        if p0.y.max(p1.y) >= shape_h - 0.6 {
            1.0
        } else {
            0.0
        },
    ]
}

fn is_rounded_texture_shader(name: &str) -> bool {
    name == rounded_texture::SHADER.name || name == rounded_texture_converted::SHADER.name
}

fn edge_expand(
    element: &Element<Texture>,
    dst: Rectangle<i32, Physical>,
    local_rect: Rectangle<i32, Physical>,
) -> [f32; 4] {
    let outer = [
        f32::from(local_rect.loc.x == dst.loc.x),
        f32::from(local_rect.loc.y == dst.loc.y),
        f32::from(local_rect.loc.x + local_rect.size.w == dst.loc.x + dst.size.w),
        f32::from(local_rect.loc.y + local_rect.size.h == dst.loc.y + dst.size.h),
    ];
    match &element.draw {
        Draw::Texture(sampled) if is_whole_texture(sampled) => [1.0; 4],
        Draw::Effect { shader, .. }
            if shader.name == rounded_rect::SHADER.name || shader.name == glass::SHADER.name =>
        {
            outer
        }
        Draw::Effect {
            shader,
            params,
            input: Input::Texture(sampled),
        } if is_rounded_texture_shader(shader.name)
            && params.len() >= rounded_texture::Params::SIZE =>
        {
            rounded_texture_edge_expand(params, sampled, dst, local_rect)
        }
        _ => [0.0; 4],
    }
}

fn inset_rect(rect: Rectangle<i32, Physical>, by: i32) -> Option<Rectangle<i32, Physical>> {
    let w = rect.size.w - 2 * by;
    let h = rect.size.h - 2 * by;
    (w >= MIN_INTERIOR_SIDE && h >= MIN_INTERIOR_SIDE)
        .then(|| Rectangle::new((rect.loc.x + by, rect.loc.y + by).into(), (w, h).into()))
}

fn largest_interior(
    local_rect: Rectangle<i32, Physical>,
    uncut: &[Rectangle<i32, Physical>],
) -> Option<Rectangle<i32, Physical>> {
    uncut
        .iter()
        .filter_map(|&rect| rect.intersection(local_rect))
        .filter_map(|rect| inset_rect(rect, ROTATED_EDGE_INSET))
        .max_by_key(|rect| i64::from(rect.size.w) * i64::from(rect.size.h))
}

fn rect_quad(rect: Rectangle<i32, Physical>, expand: [f32; 4]) -> [f32; 4] {
    let [el, et, er, eb] = expand;
    [
        rect.loc.x as f32 - el,
        rect.loc.y as f32 - et,
        rect.size.w as f32 + el + er,
        rect.size.h as f32 + et + eb,
    ]
}

fn strip_quads(
    local_rect: Rectangle<i32, Physical>,
    cutout: Rectangle<i32, Physical>,
    outer_expand: [f32; 4],
) -> Vec<[f32; 4]> {
    let right = local_rect.loc.x + local_rect.size.w;
    let bottom = local_rect.loc.y + local_rect.size.h;
    Rectangle::subtract_rects_many([local_rect], [cutout])
        .into_iter()
        .map(|piece| {
            let expand = [
                if piece.loc.x == local_rect.loc.x {
                    outer_expand[0]
                } else {
                    0.0
                },
                if piece.loc.y == local_rect.loc.y {
                    outer_expand[1]
                } else {
                    0.0
                },
                if piece.loc.x + piece.size.w == right {
                    outer_expand[2]
                } else {
                    0.0
                },
                if piece.loc.y + piece.size.h == bottom {
                    outer_expand[3]
                } else {
                    0.0
                },
            ];
            rect_quad(piece, expand)
        })
        .collect()
}

pub(super) fn rotated_interior_opaque(
    opaque: &[Rectangle<i32, Physical>],
    interior: Rectangle<i32, Physical>,
    rotation: Rotation,
) -> bool {
    !opaque.is_empty()
        && rotation.inscribe(interior).is_some_and(|inscribed| {
            Rectangle::subtract_rects_many([inscribed], opaque.iter().copied()).is_empty()
        })
}

fn texture_interior_opaque(
    element: &Element<Texture>,
    sampled: &Sampled<Texture>,
    interior: Rectangle<i32, Physical>,
    rotation: Rotation,
) -> bool {
    (element.alpha - 1.0).abs() < f32::EPSILON
        && (OPAQUE_FOURCCS.contains(&sampled.image.format().fourcc)
            || rotated_interior_opaque(&element.opaque, interior, rotation))
}

#[derive(Clone, Copy)]
struct RotatedContext {
    matrix: Mat3,
    to_local: Mat3,
    dst: Rectangle<i32, Physical>,
    local_rect: Rectangle<i32, Physical>,
    expand: [f32; 4],
    rotation: Rotation,
}

#[derive(Clone)]
struct SplitRegion {
    interior_quad: [f32; 4],
    interior_bounds: Rectangle<i32, Physical>,
    interior_inscribed: Option<Rectangle<i32, Physical>>,
    edge_quads: Vec<[f32; 4]>,
    blend_interior: bool,
}

impl SplitRegion {
    fn new(ctx: RotatedContext, interior: Rectangle<i32, Physical>, blend_interior: bool) -> Self {
        Self {
            interior_quad: rect_quad(interior, [0.0; 4]),
            interior_bounds: ctx.rotation.bounds(interior),
            interior_inscribed: ctx.rotation.inscribe(interior),
            edge_quads: strip_quads(ctx.local_rect, interior, ctx.expand),
            blend_interior,
        }
    }

    fn needs_interior(&self, clipped: Rectangle<i32, Physical>) -> bool {
        clipped.overlaps(self.interior_bounds)
    }

    fn needs_edges(&self, clipped: Rectangle<i32, Physical>) -> bool {
        !self.edge_quads.is_empty()
            && !self
                .interior_inscribed
                .is_some_and(|inscribed| inscribed.contains_rect(clipped))
    }
    fn emit_texture(
        &self,
        frame: &mut vulkan::Frame<'_>,
        clipped: Rectangle<i32, Physical>,
        image: &Texture,
        (shader, params, standard): (&'static vulkan::Shader, &[u8], vulkan::Standard),
    ) -> Result<(), VulkanError> {
        if self.needs_interior(clipped) {
            frame.texture(image, standard, &[self.interior_quad], self.blend_interior)?;
        }
        if self.needs_edges(clipped) {
            frame.effect_block(
                shader,
                params,
                Some(image),
                standard,
                &self.edge_quads,
                true,
            )?;
        }
        Ok(())
    }

    fn emit_solid(
        &self,
        frame: &mut vulkan::Frame<'_>,
        clipped: Rectangle<i32, Physical>,
        (solid_matrix, color): (vulkan::Affine, [f32; 4]),
        (shader, params, standard): (&'static vulkan::Shader, &[u8], vulkan::Standard),
    ) -> Result<(), VulkanError> {
        if self.needs_interior(clipped) {
            frame.solid(
                solid_matrix,
                &[self.interior_quad],
                color,
                self.blend_interior,
            );
        }
        if self.needs_edges(clipped) {
            frame.effect_block(shader, params, None, standard, &self.edge_quads, true)?;
        }
        Ok(())
    }
}

struct PreparedEffect<'a> {
    shader: &'static vulkan::Shader,
    params: Cow<'a, [u8]>,
    texture: Option<&'a Texture>,
    second: Option<&'a Texture>,
    standard: vulkan::Standard,
    quads: Vec<[f32; 4]>,
    blend: bool,
}

impl PreparedEffect<'_> {
    fn emit(&self, frame: &mut vulkan::Frame<'_>) -> Result<(), VulkanError> {
        match (self.texture, self.second) {
            (Some(primary), Some(secondary)) => frame.effect_dual_block(
                self.shader,
                &self.params,
                primary,
                secondary,
                self.standard,
                &self.quads,
                self.blend,
            ),
            (texture, _) => frame.effect_block(
                self.shader,
                &self.params,
                texture,
                self.standard,
                &self.quads,
                self.blend,
            ),
        }
    }
}

enum PreparedRotated<'a> {
    Solid {
        matrix: vulkan::Affine,
        quads: Vec<[f32; 4]>,
        color: [f32; 4],
    },
    PlainTexture {
        image: &'a Texture,
        standard: vulkan::Standard,
        quads: Vec<[f32; 4]>,
    },
    SplitTexture {
        image: &'a Texture,
        shader: &'static vulkan::Shader,
        params: Cow<'a, [u8]>,
        standard: vulkan::Standard,
        split: SplitRegion,
    },
    SplitSolid {
        solid_matrix: vulkan::Affine,
        color: [f32; 4],
        shader: &'static vulkan::Shader,
        params: &'a [u8],
        standard: vulkan::Standard,
        split: SplitRegion,
    },
    Effect(PreparedEffect<'a>),
}

impl PreparedRotated<'_> {
    fn emit(
        &self,
        frame: &mut vulkan::Frame<'_>,
        clipped: Rectangle<i32, Physical>,
    ) -> Result<(), VulkanError> {
        match self {
            Self::Solid {
                matrix,
                quads,
                color,
            } => {
                frame.solid(*matrix, quads, *color, color[3] < 1.0);
                Ok(())
            }
            Self::PlainTexture {
                image,
                standard,
                quads,
            } => frame.texture(image, *standard, quads, true),
            Self::SplitTexture {
                image,
                shader,
                params,
                standard,
                split,
            } => split.emit_texture(frame, clipped, image, (shader, params, *standard)),
            Self::SplitSolid {
                solid_matrix,
                color,
                shader,
                params,
                standard,
                split,
            } => split.emit_solid(
                frame,
                clipped,
                (*solid_matrix, *color),
                (shader, params, *standard),
            ),
            Self::Effect(effect) => effect.emit(frame),
        }
    }
}

fn expanded_rotated_bounds(
    local_rect: Rectangle<i32, Physical>,
    expand: [f32; 4],
    rotation: Rotation,
) -> Rectangle<i32, Physical> {
    let left = expand[0].ceil() as i32;
    let top = expand[1].ceil() as i32;
    let right = expand[2].ceil() as i32;
    let bottom = expand[3].ceil() as i32;
    let padded = Rectangle::new(
        (local_rect.loc.x - left, local_rect.loc.y - top).into(),
        (
            local_rect.size.w + left + right,
            local_rect.size.h + top + bottom,
        )
            .into(),
    );
    rotation.bounds(padded)
}

fn rect_area(rect: Rectangle<i32, Physical>) -> i64 {
    i64::from(rect.size.w.max(0)) * i64::from(rect.size.h.max(0))
}

fn covered_by_damage(rect: Rectangle<i32, Physical>, damage: &[Rectangle<i32, Physical>]) -> bool {
    damage.iter().any(|piece| piece.contains_rect(rect))
        || Rectangle::subtract_rects_many([rect], damage.iter().copied()).is_empty()
}

struct MergeCandidate {
    step_waste: i64,
    first: usize,
    second: usize,
    merged: Rect,
    covered: i64,
}

fn overlaps_other_group(groups: &[(Rect, i64)], first: usize, second: usize, merged: Rect) -> bool {
    groups
        .iter()
        .enumerate()
        .any(|(k, &(other, _))| k != first && k != second && merged.overlaps(other))
}

fn best_merge_pair(groups: &[(Rect, i64)], damage: &[Rect]) -> Option<MergeCandidate> {
    let mut best: Option<MergeCandidate> = None;
    for i in 0..groups.len() {
        for j in (i + 1)..groups.len() {
            let merged = groups[i].0.merge(groups[j].0);
            let covered = groups[i].1 + groups[j].1;
            if rect_area(merged) - covered > COALESCE_MAX_WASTE {
                continue;
            }
            let step_waste = rect_area(merged) - rect_area(groups[i].0) - rect_area(groups[j].0);
            if best
                .as_ref()
                .is_some_and(|candidate| step_waste >= candidate.step_waste)
            {
                continue;
            }
            if !overlaps_other_group(groups, i, j, merged) && covered_by_damage(merged, damage) {
                best = Some(MergeCandidate {
                    step_waste,
                    first: i,
                    second: j,
                    merged,
                    covered,
                });
            }
        }
    }
    best
}

pub(super) fn coalesce_rotated_rects(
    rects: &[Rect],
    damage: &[Rect],
    screen_clip: Option<Rect>,
    use_damage: bool,
) -> Vec<Rect> {
    let clipped: Vec<_> = rects
        .iter()
        .filter_map(|&rect| match screen_clip {
            Some(limit) => rect.intersection(limit),
            None => Some(rect),
        })
        .filter(|rect| !rect.is_empty())
        .collect();
    if clipped.len() <= 1 || !use_damage || damage.is_empty() {
        return clipped;
    }
    let total_covered: i64 = clipped.iter().copied().map(rect_area).sum();
    if let Some(whole) = clipped.iter().copied().reduce(Rectangle::merge)
        && rect_area(whole) - total_covered <= COALESCE_MAX_WASTE
        && covered_by_damage(whole, damage)
    {
        return vec![whole];
    }
    if clipped.len() > MAX_PAIRWISE_SLIVERS {
        return clipped;
    }
    let mut groups: Vec<_> = clipped.into_iter().map(|r| (r, rect_area(r))).collect();
    while let Some(pair) = best_merge_pair(&groups, damage) {
        groups[pair.first] = (pair.merged, pair.covered);
        groups.swap_remove(pair.second);
    }
    groups.into_iter().map(|(rect, _)| rect).collect()
}

pub(super) fn draw_rotated_element(
    frame: &mut vulkan::Frame<'_>,
    projection: Mat3,
    clip: FrameClip,
    element: &Element<Texture>,
    rotation: Rotation,
    (rects, damage): (&[Rect], &[Rect]),
) -> Result<(), VulkanError> {
    let dst = element.geometry;
    let Some(local_rect) = element
        .clip
        .map_or(Some(dst), |cut| dst.intersection(cut))
        .filter(|rect| !rect.is_empty())
    else {
        return Ok(());
    };
    let draw_rects = coalesce_rotated_rects(rects, damage, rotation.clip, clip.view.is_none());
    if draw_rects.is_empty() {
        return Ok(());
    }
    let expand = edge_expand(element, dst, local_rect);
    let quads = match element.hole {
        Some(hole) if hole.overlaps(local_rect) => strip_quads(local_rect, hole, expand),
        _ => vec![rect_quad(local_rect, expand)],
    };
    if quads.is_empty() {
        return Ok(());
    }
    let ctx = RotatedContext {
        matrix: projection * rotation.matrix(),
        to_local: Mat3::from_translation(Vec2::new(-(dst.loc.x as f32), -(dst.loc.y as f32))),
        dst,
        local_rect,
        expand,
        rotation,
    };
    let prepared = prepare_rotated_quads(ctx, quads, element);
    let full_bounds = expanded_rotated_bounds(local_rect, expand, rotation);
    if let [only] = draw_rects.as_slice()
        && only.contains_rect(full_bounds)
    {
        return prepared.emit(frame, *only);
    }
    let target_size = frame.size();
    let result = draw_rects.iter().try_for_each(|&clipped| {
        let Some(scissor) = clip.scissor(clipped, target_size) else {
            return Ok(());
        };
        frame.set_scissor(Some(scissor));
        prepared.emit(frame, clipped)
    });
    frame.set_scissor(None);
    result
}

fn prepare_rotated_whole_texture<'a>(
    ctx: RotatedContext,
    quads: Vec<[f32; 4]>,
    element: &'a Element<Texture>,
    sampled: &'a Sampled<Texture>,
) -> PreparedRotated<'a> {
    let local_tex = sampling_matrix(sampled, ctx.dst.size);
    let tex_matrix = local_tex * ctx.to_local;
    let standard = standard(ctx.matrix, tex_matrix, element.alpha);
    let offset = Vec2::new(
        (ctx.dst.loc.x - ctx.local_rect.loc.x) as f32,
        (ctx.dst.loc.y - ctx.local_rect.loc.y) as f32,
    );
    let to_shape = Mat3::from_translation(offset) * local_tex.inverse();
    let params = rounded_texture::Params {
        to_shape: to_shape.to_cols_array_2d(),
        shape_size: [ctx.local_rect.size.w as f32, ctx.local_rect.size.h as f32],
        radii: [0.0; 4],
        fade: [0.0; 4],
    };
    let mut block = vec![0u8; rounded_texture::Params::SIZE];
    params.write(&mut block);
    if element.hole.is_none()
        && let Some(interior) = inset_rect(ctx.local_rect, ROTATED_EDGE_INSET)
    {
        let blend_interior = !texture_interior_opaque(element, sampled, interior, ctx.rotation);
        return PreparedRotated::SplitTexture {
            image: &sampled.image,
            shader: &rounded_texture::SHADER,
            params: Cow::Owned(block),
            standard,
            split: SplitRegion::new(ctx, interior, blend_interior),
        };
    }
    PreparedRotated::Effect(PreparedEffect {
        shader: &rounded_texture::SHADER,
        params: Cow::Owned(block),
        texture: Some(&sampled.image),
        second: None,
        standard,
        quads,
        blend: true,
    })
}

fn effect_input_textures(
    ctx: RotatedContext,
    input: &Input<Texture>,
) -> (Option<&Texture>, Option<&Texture>, Mat3) {
    match input {
        Input::Texture(sampled) => (
            Some(&sampled.image),
            None,
            sampling_matrix(sampled, ctx.dst.size) * ctx.to_local,
        ),
        Input::DualTexture { primary, secondary } => (
            Some(&primary.image),
            Some(&secondary.image),
            sampling_matrix(primary, ctx.dst.size) * ctx.to_local,
        ),
        Input::Space { src, size } => (
            None,
            None,
            texture_matrix(*src, ctx.dst, *size, Transform::Normal) * ctx.to_local,
        ),
    }
}

fn prepare_rotated_effect<'a>(
    ctx: RotatedContext,
    quads: Vec<[f32; 4]>,
    element: &'a Element<Texture>,
    (shader, params, input): (&'static vulkan::Shader, &'a [u8], &'a Input<Texture>),
) -> PreparedRotated<'a> {
    if element.hole.is_none()
        && let Input::Texture(sampled) = input
        && let Some(uncut) = rounded_texture_uncut(shader, params, sampled, ctx.dst)
        && let Some(interior) = largest_interior(ctx.local_rect, &uncut)
    {
        let tex_matrix = sampling_matrix(sampled, ctx.dst.size) * ctx.to_local;
        let blend_interior = !texture_interior_opaque(element, sampled, interior, ctx.rotation);
        return PreparedRotated::SplitTexture {
            image: &sampled.image,
            shader,
            params: Cow::Borrowed(params),
            standard: standard(ctx.matrix, tex_matrix, element.alpha),
            split: SplitRegion::new(ctx, interior, blend_interior),
        };
    }
    if element.hole.is_none()
        && let Input::Space { src, size: space } = input
        && let Some(split) = rounded_rect_uncut(shader, params, *src, *space, ctx.dst)
        && let Some(interior) = largest_interior(ctx.local_rect, &split.uncut)
    {
        let premul = split.color.map(|channel| channel * element.alpha);
        let tex_matrix = texture_matrix(*src, ctx.dst, *space, Transform::Normal) * ctx.to_local;
        return PreparedRotated::SplitSolid {
            solid_matrix: affine(ctx.matrix),
            color: premul,
            shader,
            params,
            standard: standard(ctx.matrix, tex_matrix, element.alpha),
            split: SplitRegion::new(ctx, interior, premul[3] < 1.0),
        };
    }
    let (texture, second, tex_matrix) = effect_input_textures(ctx, input);
    let blend = !(shader.name == glass_inside::SHADER.name
        && (element.alpha - 1.0).abs() < f32::EPSILON
        && !element.opaque.is_empty());
    PreparedRotated::Effect(PreparedEffect {
        shader,
        params: Cow::Borrowed(params),
        texture,
        second,
        standard: standard(ctx.matrix, tex_matrix, element.alpha),
        quads,
        blend,
    })
}

fn prepare_rotated_quads(
    ctx: RotatedContext,
    quads: Vec<[f32; 4]>,
    element: &Element<Texture>,
) -> PreparedRotated<'_> {
    match &element.draw {
        Draw::Solid(color) => PreparedRotated::Solid {
            matrix: affine(ctx.matrix),
            quads,
            color: color.map(|channel| channel * element.alpha),
        },
        Draw::Texture(sampled) if is_whole_texture(sampled) => {
            prepare_rotated_whole_texture(ctx, quads, element, sampled)
        }
        Draw::Texture(sampled) => {
            let tex_matrix = sampling_matrix(sampled, ctx.dst.size) * ctx.to_local;
            PreparedRotated::PlainTexture {
                image: &sampled.image,
                standard: standard(ctx.matrix, tex_matrix, element.alpha),
                quads,
            }
        }
        Draw::Effect {
            shader,
            params,
            input,
        } => prepare_rotated_effect(ctx, quads, element, (shader, params, input)),
    }
}

#[cfg(test)]
pub(super) fn split_texture_blend_interior(
    element: &Element<Texture>,
    rotation: Rotation,
) -> Option<bool> {
    let dst = element.geometry;
    let local_rect = element
        .clip
        .map_or(Some(dst), |cut| dst.intersection(cut))
        .filter(|rect| !rect.is_empty())?;
    let expand = edge_expand(element, dst, local_rect);
    let quads = vec![rect_quad(local_rect, expand)];
    let ctx = RotatedContext {
        matrix: rotation.matrix(),
        to_local: Mat3::from_translation(Vec2::new(-(dst.loc.x as f32), -(dst.loc.y as f32))),
        dst,
        local_rect,
        expand,
        rotation,
    };
    match prepare_rotated_quads(ctx, quads, element) {
        PreparedRotated::SplitTexture { split, .. } => Some(split.blend_interior),
        _ => None,
    }
}
