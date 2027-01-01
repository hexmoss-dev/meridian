//! Progressive 2x GPU halving for large scene-to-target minification so
//! single-level textures cover every source texel without aliasing.

use meridian_vulkan::{self as vulkan, Filter, Renderer, Texture, VulkanError};

use super::{Element, Sampled, Tracker, View, draw_view, projection, sampling_matrix, standard};
use crate::geometry::{Physical, Rectangle, Size, Transform};

const DOWNSAMPLE_LABEL: &str = "scene downsample";

fn source_extent(
    size: Size<i32, Physical>,
    transform: Transform,
    view: Option<View>,
) -> Option<(u32, u32)> {
    let buffer = transform.invert().transform_size(size);
    if buffer.w <= 0 || buffer.h <= 0 {
        return None;
    }
    let (width, height) = match view {
        Some(view) => (
            (f64::from(buffer.w) / view.zoom).ceil().max(1.0) as u32,
            (f64::from(buffer.h) / view.zoom).ceil().max(1.0) as u32,
        ),
        None => (buffer.w.cast_unsigned(), buffer.h.cast_unsigned()),
    };
    Some((width, height))
}

fn next_extent((cur_w, cur_h): (u32, u32), (dst_w, dst_h): (u32, u32)) -> (u32, u32) {
    (cur_w.div_ceil(2).max(dst_w), cur_h.div_ceil(2).max(dst_h))
}

fn draw_direct<'r>(
    renderer: &'r mut Renderer,
    target: &Texture,
    elements: Vec<Element<Texture>>,
    size: Size<i32, Physical>,
    transform: Transform,
    clear: [f32; 4],
    view: Option<View>,
) -> Result<vulkan::Frame<'r>, VulkanError> {
    let mut tracker = Tracker::default();
    let drawn = tracker.frame_view(elements, size, 0, clear, view);
    let mut frame = renderer.frame(target, target.size())?;
    draw_view(&mut frame, &drawn, size, transform, clear, view)?;
    Ok(frame)
}

fn record_initial_pass(
    renderer: &mut Renderer,
    scratch: &Texture,
    elements: Vec<Element<Texture>>,
    size: Size<i32, Physical>,
    transform: Transform,
    clear: [f32; 4],
    view: Option<View>,
) -> Result<(), VulkanError> {
    let previous = renderer.downscale;
    renderer.downscale = Filter::Linear;
    let drawn = draw_direct(renderer, scratch, elements, size, transform, clear, view)
        .and_then(vulkan::Frame::record);
    renderer.downscale = previous;
    drawn
}

fn blit_half_frame<'r>(
    renderer: &'r mut Renderer,
    source: &Texture,
    target: &Texture,
) -> Result<vulkan::Frame<'r>, VulkanError> {
    let (width, height) = target.size();
    let dst = Size::from((width.cast_signed(), height.cast_signed()));
    let (src_w, src_h) = source.size();
    let sampled = Sampled {
        image: source.clone(),
        src: Rectangle::from_size((f64::from(src_w), f64::from(src_h)).into()),
        transform: Transform::Normal,
        content: None,
    };
    let std_params = standard(
        projection(dst, Transform::Normal),
        sampling_matrix(&sampled, dst),
        1.0,
    );
    let quads = [[0.0, 0.0, width as f32, height as f32]];
    let mut frame = renderer.frame(target, (width, height))?;
    frame.within(
        vulkan::Region {
            x: 0,
            y: 0,
            width,
            height,
        },
        true,
    );
    let previous = frame.renderer().downscale;
    frame.renderer().downscale = Filter::Linear;
    let drawn = frame.texture(source, std_params, &quads, false);
    frame.renderer().downscale = previous;
    drawn?;
    Ok(frame)
}

pub(super) fn draw_frame<'r>(
    renderer: &'r mut Renderer,
    target: &Texture,
    elements: Vec<Element<Texture>>,
    size: Size<i32, Physical>,
    transform: Transform,
    clear: [f32; 4],
    view: Option<View>,
) -> Result<vulkan::Frame<'r>, VulkanError> {
    let dst = target.size();
    let Some(src) = source_extent(size, transform, view) else {
        return draw_direct(renderer, target, elements, size, transform, clear, view);
    };
    let needs_halving = target.on(renderer.device())
        && dst.0 > 0
        && dst.1 > 0
        && (src.0 > dst.0.saturating_mul(2) || src.1 > dst.1.saturating_mul(2));
    if !needs_halving {
        return draw_direct(renderer, target, elements, size, transform, clear, view);
    }

    let fourcc = target.format().fourcc;
    let mut cur = next_extent(src, dst);
    let mut prev = renderer.create_texture(fourcc, cur, DOWNSAMPLE_LABEL)?;
    record_initial_pass(renderer, &prev, elements, size, transform, clear, view)?;

    loop {
        let next = next_extent(cur, dst);
        if next == dst {
            return blit_half_frame(renderer, &prev, target);
        }
        let scratch = renderer.create_texture(fourcc, next, DOWNSAMPLE_LABEL)?;
        blit_half_frame(renderer, &prev, &scratch)?.record()?;
        prev = scratch;
        cur = next;
    }
}
