use glam::{Mat3, Vec2};
use meridian_vulkan::{self as vulkan, Shader, Texture, VulkanError};

use super::{
    Draw, Element, Input, Sampled, SolidSplit, affine, fill_instances, plain_rounded_texture,
    rotated::{FrameClip, draw_rotated_element},
    rounded_rect_uncut, rounded_texture_uncut, sampling_matrix, solid_rounded_rect, standard,
    texture_matrix,
};
use crate::geometry::{Buffer, Physical, Rectangle, Size, Transform};

#[derive(Default)]
pub(super) struct QuadScratch {
    shaped: Vec<Rectangle<i32, Physical>>,
    plain: Vec<Rectangle<i32, Physical>>,
    subtract: Vec<Rectangle<i32, Physical>>,
    pub(super) quads: Vec<[f32; 4]>,
}

#[derive(Default)]
pub(super) struct DrawScratch {
    opaque: Vec<Rectangle<i32, Physical>>,
    translucent: Vec<Rectangle<i32, Physical>>,
    pub(super) inner: QuadScratch,
}

#[derive(Clone, Copy)]
struct DrawTarget {
    projection: Mat3,
    matrix: Mat3,
    size: Size<i32, Physical>,
    dst: Rectangle<i32, Physical>,
    alpha: f32,
}

fn draw_slice(
    frame: &mut vulkan::Frame<'_>,
    projection: Mat3,
    size: Size<i32, Physical>,
    element: &Element<Texture>,
    rects: &[Rectangle<i32, Physical>],
    blend: bool,
    scratch: &mut QuadScratch,
) -> Result<(), VulkanError> {
    if rects.is_empty() {
        return Ok(());
    }
    if let Some((color, blend_solid)) = solid_color(&element.draw, element.alpha, blend) {
        fill_instances(&mut scratch.quads, rects, size, (0, 0));
        frame.solid(affine(projection), &scratch.quads, color, blend_solid);
        return Ok(());
    }
    let dst = element.geometry;
    let target = DrawTarget {
        projection,
        matrix: projection * Mat3::from_translation(Vec2::new(dst.loc.x as f32, dst.loc.y as f32)),
        size,
        dst,
        alpha: element.alpha,
    };
    draw_textured_or_effect(frame, target, &element.draw, rects, blend, scratch)
}

pub(super) fn element_into(
    frame: &mut vulkan::Frame<'_>,
    projection: Mat3,
    clip: FrameClip,
    element: &Element<Texture>,
    rects: &[Rectangle<i32, Physical>],
    damage: &[Rectangle<i32, Physical>],
    scratch: &mut DrawScratch,
) -> Result<(), VulkanError> {
    if let Some(rotation) = element.rotation {
        return draw_rotated_element(frame, projection, clip, element, rotation, (rects, damage));
    }
    let size = clip.size;
    let whole = (element.alpha - 1.0).abs() < f32::EPSILON;
    // Blending only where what is under the element may show.
    if whole && !element.opaque.is_empty() {
        scratch.translucent.clear();
        scratch.translucent.extend_from_slice(rects);
        Rectangle::subtract_rects_into(
            &mut scratch.translucent,
            &mut scratch.inner.subtract,
            element.opaque.iter().copied(),
        );
        scratch.opaque.clear();
        scratch.opaque.extend_from_slice(rects);
        Rectangle::subtract_rects_into(
            &mut scratch.opaque,
            &mut scratch.inner.subtract,
            scratch.translucent.iter().copied(),
        );
        draw_slice(
            frame,
            projection,
            size,
            element,
            &scratch.translucent,
            true,
            &mut scratch.inner,
        )?;
        draw_slice(
            frame,
            projection,
            size,
            element,
            &scratch.opaque,
            false,
            &mut scratch.inner,
        )?;
    } else {
        draw_slice(
            frame,
            projection,
            size,
            element,
            rects,
            true,
            &mut scratch.inner,
        )?;
    }
    Ok(())
}

fn solid_color(draw: &Draw<Texture>, alpha: f32, blend: bool) -> Option<([f32; 4], bool)> {
    match draw {
        Draw::Solid(color) => {
            let color = color.map(|channel| channel * alpha);
            Some((color, blend && color[3] < 1.0))
        }
        Draw::Effect {
            shader,
            params,
            input: Input::Space { .. },
        } if !blend => {
            let color = solid_rounded_rect(shader, params)?.map(|channel| channel * alpha);
            Some((color, false))
        }
        _ => None,
    }
}

pub(super) fn fill_local_quads(
    out: &mut Vec<[f32; 4]>,
    rects: &[Rectangle<i32, Physical>],
    dst: Rectangle<i32, Physical>,
) {
    out.clear();
    let bounds = Rectangle::from_size(dst.size);
    for rect in rects {
        let local = Rectangle::new(rect.loc - dst.loc, rect.size);
        if let Some(inside) = local.intersection(bounds)
            && !inside.is_empty()
        {
            out.push([
                inside.loc.x as f32,
                inside.loc.y as f32,
                inside.size.w as f32,
                inside.size.h as f32,
            ]);
        }
    }
}

fn draw_plain_texture(
    frame: &mut vulkan::Frame<'_>,
    target: DrawTarget,
    sampled: &Sampled<Texture>,
    rects: &[Rectangle<i32, Physical>],
    blend: bool,
    scratch: &mut QuadScratch,
) -> Result<(), VulkanError> {
    fill_local_quads(&mut scratch.quads, rects, target.dst);
    if !scratch.quads.is_empty() {
        let standard = standard(
            target.matrix,
            sampling_matrix(sampled, target.dst.size),
            target.alpha,
        );
        frame.texture(&sampled.image, standard, &scratch.quads, blend)?;
    }
    Ok(())
}

fn draw_effect(
    frame: &mut vulkan::Frame<'_>,
    target: DrawTarget,
    (shader, params, input): (&'static Shader, &[u8], &Input<Texture>),
    rects: &[Rectangle<i32, Physical>],
    blend: bool,
    scratch: &mut QuadScratch,
) -> Result<(), VulkanError> {
    if !blend
        && let Input::Texture(sampled) = input
        && plain_rounded_texture(shader, params)
    {
        return draw_plain_texture(frame, target, sampled, rects, false, scratch);
    }
    if blend
        && let Input::Texture(sampled) = input
        && let Some(uncut) = rounded_texture_uncut(shader, params, sampled, target.dst)
    {
        return draw_split_rounded_texture(
            frame,
            target,
            (shader, params),
            sampled,
            rects,
            uncut,
            scratch,
        );
    }
    if blend
        && let Input::Space { src, size: space } = input
        && let Some(split) = rounded_rect_uncut(shader, params, *src, *space, target.dst)
    {
        return draw_split_rounded_rect(
            frame,
            target,
            split,
            (shader, params),
            (*src, *space),
            rects,
            scratch,
        );
    }
    fill_local_quads(&mut scratch.quads, rects, target.dst);
    if scratch.quads.is_empty() {
        return Ok(());
    }
    let (texture, second, tex_matrix) = match input {
        Input::Texture(sampled) => (
            Some(&sampled.image),
            None,
            sampling_matrix(sampled, target.dst.size),
        ),
        Input::DualTexture { primary, secondary } => (
            Some(&primary.image),
            Some(&secondary.image),
            sampling_matrix(primary, target.dst.size),
        ),
        Input::Space { src, size } => (
            None,
            None,
            texture_matrix(*src, target.dst, *size, Transform::Normal),
        ),
    };
    let standard = standard(target.matrix, tex_matrix, target.alpha);
    match (texture, second) {
        (Some(primary), Some(secondary)) => frame.effect_dual_block(
            shader,
            params,
            primary,
            secondary,
            standard,
            &scratch.quads,
            blend,
        ),
        _ => frame.effect_block(shader, params, texture, standard, &scratch.quads, blend),
    }
}

fn draw_textured_or_effect(
    frame: &mut vulkan::Frame<'_>,
    target: DrawTarget,
    draw: &Draw<Texture>,
    rects: &[Rectangle<i32, Physical>],
    blend: bool,
    scratch: &mut QuadScratch,
) -> Result<(), VulkanError> {
    match draw {
        Draw::Solid(_) => unreachable!("drawn above"),
        Draw::Texture(sampled) => draw_plain_texture(frame, target, sampled, rects, blend, scratch),
        Draw::Effect {
            shader,
            params,
            input,
        } => draw_effect(
            frame,
            target,
            (shader, params, input),
            rects,
            blend,
            scratch,
        ),
    }
}

fn split_shaped_and_plain(
    rects: &[Rectangle<i32, Physical>],
    uncut: impl IntoIterator<Item = Rectangle<i32, Physical>>,
    scratch: &mut QuadScratch,
) {
    scratch.shaped.clear();
    scratch.shaped.extend_from_slice(rects);
    Rectangle::subtract_rects_into(&mut scratch.shaped, &mut scratch.subtract, uncut);
    scratch.plain.clear();
    scratch.plain.extend_from_slice(rects);
    Rectangle::subtract_rects_into(
        &mut scratch.plain,
        &mut scratch.subtract,
        scratch.shaped.iter().copied(),
    );
}

fn draw_split_rounded_texture(
    frame: &mut vulkan::Frame<'_>,
    target: DrawTarget,
    (shader, params): (&'static Shader, &[u8]),
    sampled: &Sampled<Texture>,
    rects: &[Rectangle<i32, Physical>],
    uncut: Vec<Rectangle<i32, Physical>>,
    scratch: &mut QuadScratch,
) -> Result<(), VulkanError> {
    split_shaped_and_plain(rects, uncut, scratch);
    let standard = standard(
        target.matrix,
        sampling_matrix(sampled, target.dst.size),
        target.alpha,
    );
    fill_local_quads(&mut scratch.quads, &scratch.plain, target.dst);
    if !scratch.quads.is_empty() {
        frame.texture(&sampled.image, standard, &scratch.quads, true)?;
    }
    fill_local_quads(&mut scratch.quads, &scratch.shaped, target.dst);
    if !scratch.quads.is_empty() {
        frame.effect_block(
            shader,
            params,
            Some(&sampled.image),
            standard,
            &scratch.quads,
            true,
        )?;
    }
    Ok(())
}

fn draw_split_rounded_rect(
    frame: &mut vulkan::Frame<'_>,
    target: DrawTarget,
    split: SolidSplit,
    (shader, params): (&'static Shader, &[u8]),
    (src, space): (Rectangle<f64, Buffer>, Size<i32, Buffer>),
    rects: &[Rectangle<i32, Physical>],
    scratch: &mut QuadScratch,
) -> Result<(), VulkanError> {
    split_shaped_and_plain(rects, split.uncut, scratch);
    if !scratch.plain.is_empty() {
        let color = split.color.map(|channel| channel * target.alpha);
        fill_instances(&mut scratch.quads, &scratch.plain, target.size, (0, 0));
        frame.solid(
            affine(target.projection),
            &scratch.quads,
            color,
            color[3] < 1.0,
        );
    }
    fill_local_quads(&mut scratch.quads, &scratch.shaped, target.dst);
    if !scratch.quads.is_empty() {
        let tex_matrix = texture_matrix(src, target.dst, space, Transform::Normal);
        let standard = standard(target.matrix, tex_matrix, target.alpha);
        frame.effect_block(shader, params, None, standard, &scratch.quads, true)?;
    }
    Ok(())
}
