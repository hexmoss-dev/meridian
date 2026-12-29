//! Rotated-quad draw path using per-damage-rect hardware scissors.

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

const OPAQUE_FOURCCS: [u32; 4] = [
    u32::from_le_bytes(*b"XR24"),
    u32::from_le_bytes(*b"XB24"),
    u32::from_le_bytes(*b"XR30"),
    u32::from_le_bytes(*b"XB30"),
];
// Minimum inset (pre-rotation physical pixels) separating the interior plain
// fast path from outer straight-edge AA skirts.
const ROTATED_EDGE_INSET: i32 = 2;
const MIN_INTERIOR_SIDE: i32 = 8;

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
    let safe = inset_rect(local_rect, ROTATED_EDGE_INSET)?;
    uncut
        .iter()
        .filter_map(|&rect| rect.intersection(safe))
        .filter(|rect| rect.size.w >= MIN_INTERIOR_SIDE && rect.size.h >= MIN_INTERIOR_SIDE)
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

fn rotated_quad_within_opaque(
    opaque: &[Rectangle<i32, Physical>],
    rect: Rectangle<i32, Physical>,
    rotation: Rotation,
) -> bool {
    if opaque.is_empty() {
        return false;
    }
    let (sin, cos) = f64::from(rotation.radians).sin_cos();
    let (px, py) = (rotation.pivot.x, rotation.pivot.y);
    let x0 = f64::from(rect.loc.x);
    let y0 = f64::from(rect.loc.y);
    let x1 = f64::from(rect.loc.x + rect.size.w);
    let y1 = f64::from(rect.loc.y + rect.size.h);
    let corners = [(x0, y0), (x1, y0), (x1, y1), (x0, y1)].map(|(x, y)| {
        let (dx, dy) = (x - px, y - py);
        (px + dx * cos - dy * sin, py + dx * sin + dy * cos)
    });
    opaque.iter().any(|box_rect| {
        let bx0 = f64::from(box_rect.loc.x);
        let by0 = f64::from(box_rect.loc.y);
        let bx1 = f64::from(box_rect.loc.x + box_rect.size.w);
        let by1 = f64::from(box_rect.loc.y + box_rect.size.h);
        corners
            .iter()
            .all(|&(cx, cy)| cx >= bx0 && cx <= bx1 && cy >= by0 && cy <= by1)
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
            || rotated_quad_within_opaque(&element.opaque, interior, rotation))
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

pub(super) fn draw_rotated_element(
    frame: &mut vulkan::Frame<'_>,
    projection: Mat3,
    clip: FrameClip,
    element: &Element<Texture>,
    rotation: Rotation,
    rects: &[Rectangle<i32, Physical>],
) -> Result<(), VulkanError> {
    let dst = element.geometry;
    let Some(local_rect) = element
        .clip
        .map_or(Some(dst), |cut| dst.intersection(cut))
        .filter(|rect| !rect.is_empty())
    else {
        return Ok(());
    };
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
    let target_size = frame.size();
    let result = rects.iter().try_for_each(|&rect| {
        let clipped = match rotation.clip {
            Some(screen_clip) => match rect.intersection(screen_clip) {
                Some(cut) => cut,
                None => return Ok(()),
            },
            None => rect,
        };
        let Some(scissor) = clip.scissor(clipped, target_size) else {
            return Ok(());
        };
        frame.set_scissor(Some(scissor));
        draw_rotated_quads(frame, ctx, &quads, element)
    });
    frame.set_scissor(None);
    result
}

fn draw_rotated_whole_texture(
    frame: &mut vulkan::Frame<'_>,
    ctx: RotatedContext,
    quads: &[[f32; 4]],
    element: &Element<Texture>,
    sampled: &Sampled<Texture>,
) -> Result<(), VulkanError> {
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
    let mut block = [0u8; rounded_texture::Params::SIZE];
    params.write(&mut block);
    if element.hole.is_none()
        && let Some(interior) = inset_rect(ctx.local_rect, ROTATED_EDGE_INSET)
    {
        let blend = !texture_interior_opaque(element, sampled, interior, ctx.rotation);
        frame.texture(
            &sampled.image,
            standard,
            &[rect_quad(interior, [0.0; 4])],
            blend,
        )?;
        let edge_quads = strip_quads(ctx.local_rect, interior, ctx.expand);
        if !edge_quads.is_empty() {
            frame.effect_block(
                &rounded_texture::SHADER,
                &block,
                Some(&sampled.image),
                standard,
                &edge_quads,
                true,
            )?;
        }
        return Ok(());
    }
    frame.effect_block(
        &rounded_texture::SHADER,
        &block,
        Some(&sampled.image),
        standard,
        quads,
        true,
    )
}

fn draw_rotated_rounded_texture(
    frame: &mut vulkan::Frame<'_>,
    ctx: RotatedContext,
    element: &Element<Texture>,
    (shader, params, sampled): (&'static vulkan::Shader, &[u8], &Sampled<Texture>),
    interior: Rectangle<i32, Physical>,
) -> Result<(), VulkanError> {
    let tex_matrix = sampling_matrix(sampled, ctx.dst.size) * ctx.to_local;
    let standard = standard(ctx.matrix, tex_matrix, element.alpha);
    let blend = !texture_interior_opaque(element, sampled, interior, ctx.rotation);
    frame.texture(
        &sampled.image,
        standard,
        &[rect_quad(interior, [0.0; 4])],
        blend,
    )?;
    let edge_quads = strip_quads(ctx.local_rect, interior, ctx.expand);
    if !edge_quads.is_empty() {
        frame.effect_block(
            shader,
            params,
            Some(&sampled.image),
            standard,
            &edge_quads,
            true,
        )?;
    }
    Ok(())
}

fn draw_rotated_rounded_rect(
    frame: &mut vulkan::Frame<'_>,
    ctx: RotatedContext,
    element: &Element<Texture>,
    (shader, params, src, space): (
        &'static vulkan::Shader,
        &[u8],
        Rectangle<f64, crate::geometry::Buffer>,
        Size<i32, crate::geometry::Buffer>,
    ),
    (color, interior): ([f32; 4], Rectangle<i32, Physical>),
) -> Result<(), VulkanError> {
    let premul = color.map(|channel| channel * element.alpha);
    frame.solid(
        affine(ctx.matrix),
        &[rect_quad(interior, [0.0; 4])],
        premul,
        premul[3] < 1.0,
    );
    let edge_quads = strip_quads(ctx.local_rect, interior, ctx.expand);
    if !edge_quads.is_empty() {
        let tex_matrix = texture_matrix(src, ctx.dst, space, Transform::Normal) * ctx.to_local;
        let standard = standard(ctx.matrix, tex_matrix, element.alpha);
        frame.effect_block(shader, params, None, standard, &edge_quads, true)?;
    }
    Ok(())
}

fn draw_rotated_effect(
    frame: &mut vulkan::Frame<'_>,
    ctx: RotatedContext,
    quads: &[[f32; 4]],
    element: &Element<Texture>,
    (shader, params, input): (&'static vulkan::Shader, &[u8], &Input<Texture>),
) -> Result<(), VulkanError> {
    if element.hole.is_none()
        && let Input::Texture(sampled) = input
        && let Some(uncut) = rounded_texture_uncut(shader, params, sampled, ctx.dst)
        && let Some(interior) = largest_interior(ctx.local_rect, &uncut)
    {
        return draw_rotated_rounded_texture(
            frame,
            ctx,
            element,
            (shader, params, sampled),
            interior,
        );
    }
    if element.hole.is_none()
        && let Input::Space { src, size: space } = input
        && let Some(split) = rounded_rect_uncut(shader, params, *src, *space, ctx.dst)
        && let Some(interior) = largest_interior(ctx.local_rect, &split.uncut)
    {
        return draw_rotated_rounded_rect(
            frame,
            ctx,
            element,
            (shader, params, *src, *space),
            (split.color, interior),
        );
    }
    let (texture, second, tex_matrix) = match input {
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
    };
    let standard = standard(ctx.matrix, tex_matrix, element.alpha);
    let blend = !(shader.name == glass_inside::SHADER.name
        && (element.alpha - 1.0).abs() < f32::EPSILON
        && !element.opaque.is_empty());
    match (texture, second) {
        (Some(primary), Some(secondary)) => {
            frame.effect_dual_block(shader, params, primary, secondary, standard, quads, blend)
        }
        _ => frame.effect_block(shader, params, texture, standard, quads, blend),
    }
}

fn draw_rotated_quads(
    frame: &mut vulkan::Frame<'_>,
    ctx: RotatedContext,
    quads: &[[f32; 4]],
    element: &Element<Texture>,
) -> Result<(), VulkanError> {
    match &element.draw {
        Draw::Solid(color) => {
            let color = color.map(|channel| channel * element.alpha);
            frame.solid(affine(ctx.matrix), quads, color, true);
            Ok(())
        }
        Draw::Texture(sampled) if is_whole_texture(sampled) => {
            draw_rotated_whole_texture(frame, ctx, quads, element, sampled)
        }
        Draw::Texture(sampled) => {
            let tex_matrix = sampling_matrix(sampled, ctx.dst.size) * ctx.to_local;
            let standard = standard(ctx.matrix, tex_matrix, element.alpha);
            frame.texture(&sampled.image, standard, quads, true)
        }
        Draw::Effect {
            shader,
            params,
            input,
        } => draw_rotated_effect(frame, ctx, quads, element, (shader, params, input)),
    }
}
