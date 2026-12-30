//! A planned frame drawn on the GPU: each element over its rectangles,
//! bottom first, with the matrices the compositor's shaders were written
//! for, which the GLES renderer they come from gave them.

mod rotated;

use glam::{Affine2, Mat3, Vec2, Vec3};
use meridian_vulkan::{
    self as vulkan, Ended, Params, Renderer, Shader, Standard, Texture, VulkanError,
};

use self::rotated::{FrameClip, draw_rotated_element};
use super::{Draw, Drawn, Element, Image, Input, Rotation, Sampled, Tracker};
use crate::{
    geometry::{Buffer, Physical, Point, Rectangle, Size, Transform},
    gpu::programs::{rounded_rect, rounded_texture},
    rounded::{Radii, uncut_region},
};

impl Image for Texture {
    fn same(&self, other: &Self) -> bool {
        Texture::same(self, other)
    }

    fn size(&self) -> Size<i32, Buffer> {
        let (w, h) = Texture::size(self);
        Size::from((w.cast_signed(), h.cast_signed()))
    }

    fn y_inverted(&self) -> bool {
        Texture::y_inverted(self)
    }
}

/// Magnified viewport over an output in upright physical pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct View {
    /// Top-left corner of the visible region in upright output pixels.
    pub origin: Point<f64, Physical>,
    /// Magnification factor strictly greater than `1.0`.
    pub zoom: f64,
}

impl View {
    /// Clamps `origin` into `size` for `zoom`, returning `None` at identity (`<= 1.0`).
    #[must_use]
    pub fn normalized(
        origin: Point<f64, Physical>,
        zoom: f64,
        size: Size<i32, Physical>,
    ) -> Option<Self> {
        if !zoom.is_finite() || zoom <= 1.0 || size.w <= 0 || size.h <= 0 {
            return None;
        }
        let width = f64::from(size.w);
        let height = f64::from(size.h);
        let view_w = width / zoom;
        let view_h = height / zoom;
        let clamped = Point::from((
            origin.x.clamp(0.0, (width - view_w).max(0.0)),
            origin.y.clamp(0.0, (height - view_h).max(0.0)),
        ));
        Some(Self {
            origin: clamped,
            zoom,
        })
    }

    #[must_use]
    pub fn bits(self) -> [u64; 3] {
        [
            self.origin.x.to_bits(),
            self.origin.y.to_bits(),
            self.zoom.to_bits(),
        ]
    }

    /// Projects a 1x source rect into zoomed screen pixels rounded outward.
    #[must_use]
    pub fn to_screen_rect(
        self,
        rect: Rectangle<i32, Physical>,
        size: Size<i32, Physical>,
    ) -> Option<Rectangle<i32, Physical>> {
        if rect.is_empty() || size.w <= 0 || size.h <= 0 {
            return None;
        }
        let x0 = ((f64::from(rect.loc.x) - self.origin.x) * self.zoom)
            .floor()
            .clamp(0.0, f64::from(size.w)) as i32;
        let y0 = ((f64::from(rect.loc.y) - self.origin.y) * self.zoom)
            .floor()
            .clamp(0.0, f64::from(size.h)) as i32;
        let x1 = ((f64::from(rect.loc.x + rect.size.w) - self.origin.x) * self.zoom)
            .ceil()
            .clamp(0.0, f64::from(size.w)) as i32;
        let y1 = ((f64::from(rect.loc.y + rect.size.h) - self.origin.y) * self.zoom)
            .ceil()
            .clamp(0.0, f64::from(size.h)) as i32;
        (x1 > x0 && y1 > y0).then(|| Rectangle::new((x0, y0).into(), (x1 - x0, y1 - y0).into()))
    }

    /// Maps a zoomed screen rect back into 1x source pixels rounded outward.
    #[must_use]
    pub fn to_source_rect(
        self,
        screen: Rectangle<i32, Physical>,
        size: Size<i32, Physical>,
    ) -> Option<Rectangle<i32, Physical>> {
        if screen.is_empty() || size.w <= 0 || size.h <= 0 {
            return None;
        }
        let x0 = (self.origin.x + f64::from(screen.loc.x) / self.zoom)
            .floor()
            .clamp(0.0, f64::from(size.w)) as i32;
        let y0 = (self.origin.y + f64::from(screen.loc.y) / self.zoom)
            .floor()
            .clamp(0.0, f64::from(size.h)) as i32;
        let x1 = (self.origin.x + f64::from(screen.loc.x + screen.size.w) / self.zoom)
            .ceil()
            .clamp(0.0, f64::from(size.w)) as i32;
        let y1 = (self.origin.y + f64::from(screen.loc.y + screen.size.h) / self.zoom)
            .ceil()
            .clamp(0.0, f64::from(size.h)) as i32;
        (x1 > x0 && y1 > y0).then(|| Rectangle::new((x0, y0).into(), (x1 - x0, y1 - y0).into()))
    }

    /// Maps a 1x pixel coordinate to its zoomed screen pixel coordinate.
    #[must_use]
    pub fn to_screen_pixel(
        self,
        pixel: Point<i32, Physical>,
        size: Size<i32, Physical>,
    ) -> Point<i32, Physical> {
        let sx = (((f64::from(pixel.x) + 0.5) - self.origin.x) * self.zoom).floor() as i32;
        let sy = (((f64::from(pixel.y) + 0.5) - self.origin.y) * self.zoom).floor() as i32;
        Point::from((
            sx.clamp(0, (size.w - 1).max(0)),
            sy.clamp(0, (size.h - 1).max(0)),
        ))
    }

    #[must_use]
    pub fn camera_matrix(self) -> Mat3 {
        let zoom = self.zoom as f32;
        Mat3::from(Affine2::from_cols_array(&[
            zoom,
            0.0,
            0.0,
            zoom,
            -(self.origin.x as f32) * zoom,
            -(self.origin.y as f32) * zoom,
        ]))
    }
}

/// Draws `drawn` into `frame`, an output `size` large turned by
/// `transform`, cleared to `clear` where no element covers it opaque.
///
/// # Errors
/// When the GPU fails to take a draw.
pub fn draw(
    frame: &mut vulkan::Frame<'_>,
    drawn: &Drawn<'_, Texture>,
    size: Size<i32, Physical>,
    transform: Transform,
    clear: [f32; 4],
) -> Result<(), VulkanError> {
    draw_view(frame, drawn, size, transform, clear, None)
}

/// Draws `drawn` into `frame` through optional magnified `view`.
///
/// # Errors
/// When the GPU fails to take a draw.
pub fn draw_view(
    frame: &mut vulkan::Frame<'_>,
    drawn: &Drawn<'_, Texture>,
    size: Size<i32, Physical>,
    transform: Transform,
    clear: [f32; 4],
    view: Option<View>,
) -> Result<(), VulkanError> {
    // Each damaged pixel is cleared or drawn opaque before anything is
    // blended over it.
    within_drawn(frame, &drawn.damage, size, transform);
    let base_projection = projection(size, transform);
    let projection = match view {
        Some(view) => base_projection * view.camera_matrix(),
        None => base_projection,
    };
    let cleared = instances(&drawn.clear, size, (0, 0));
    if !cleared.is_empty() {
        frame.solid(affine(projection), &cleared, clear, false);
    }
    let clip = FrameClip {
        size,
        transform,
        view,
    };
    for (element, rects) in &drawn.draws {
        element_into(frame, projection, clip, element, rects, &drawn.damage)?;
    }
    for held in &drawn.held {
        frame.hand_back(held.clone());
    }
    Ok(())
}

fn draw_frame<'r>(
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

/// Draws `elements`, topmost first, into all of `target` from nothing, as
/// an output `size` large turned by `transform` shows them, cleared to
/// `clear` where no element covers it opaque: a picture drawn once, not an
/// output followed from frame to frame.
///
/// # Errors
/// When the GPU fails to take a draw.
pub fn draw_into(
    renderer: &mut Renderer,
    target: &Texture,
    elements: Vec<Element<Texture>>,
    size: Size<i32, Physical>,
    transform: Transform,
    clear: [f32; 4],
) -> Result<Ended, VulkanError> {
    draw_frame(renderer, target, elements, size, transform, clear, None)?.finish()
}

/// Draws `elements` into `target` through optional magnified `view`.
///
/// # Errors
/// When the GPU fails to take a draw.
pub fn draw_into_view(
    renderer: &mut Renderer,
    target: &Texture,
    elements: Vec<Element<Texture>>,
    size: Size<i32, Physical>,
    transform: Transform,
    clear: [f32; 4],
    view: Option<View>,
) -> Result<Ended, VulkanError> {
    draw_frame(renderer, target, elements, size, transform, clear, view)?.finish()
}

/// Records `elements`, topmost first, into all of `target` from nothing, as
/// an output `size` large turned by `transform` shows them, cleared to
/// `clear` where no element covers it opaque, batched into the renderer's
/// open submission.
///
/// # Errors
/// When the GPU fails to take a draw.
pub fn record_into(
    renderer: &mut Renderer,
    target: &Texture,
    elements: Vec<Element<Texture>>,
    size: Size<i32, Physical>,
    transform: Transform,
    clear: [f32; 4],
) -> Result<(), VulkanError> {
    draw_frame(renderer, target, elements, size, transform, clear, None)?.record()
}

/// Draws all of `target` with `shader`, from all of `from` when it samples
/// a texture: one pass of an effect that takes a picture into another.
///
/// # Errors
/// When the GPU fails to take the draw.
pub fn pass<P: Params>(
    renderer: &mut Renderer,
    shader: &'static Shader,
    params: &P,
    from: Option<&Texture>,
    target: &Texture,
) -> Result<(), VulkanError> {
    let (width, height) = target.size();
    let whole = Rectangle::from_size(Size::from((width.cast_signed(), height.cast_signed())));
    pass_over(renderer, shader, params, from, target, &[whole])
}

/// Draws all of `target` with a dual-texture `shader`, binding `primary` at
/// slot 0 and `secondary` at slot 2.
///
/// # Errors
/// When the GPU fails to take the draw.
pub fn pass_dual<P: Params>(
    renderer: &mut Renderer,
    shader: &'static Shader,
    params: &P,
    primary: &Texture,
    secondary: &Texture,
    target: &Texture,
) -> Result<(), VulkanError> {
    let (width, height) = target.size();
    let whole = Rectangle::from_size(Size::from((width.cast_signed(), height.cast_signed())));
    pass_with(
        renderer,
        shader,
        params,
        Some(primary),
        Some(secondary),
        target,
        &[whole],
    )
}

/// The same pass drawing only `rects` of `target`, the rest of it kept.
/// Recorded into the open run so offscreen blur and filter chains batch
/// with the frame that submits next.
///
/// # Errors
/// When the GPU fails to take the draw.
pub fn pass_over<P: Params>(
    renderer: &mut Renderer,
    shader: &'static Shader,
    params: &P,
    from: Option<&Texture>,
    target: &Texture,
    rects: &[Rectangle<i32, Physical>],
) -> Result<(), VulkanError> {
    pass_with(renderer, shader, params, from, None, target, rects)
}

fn pass_with<P: Params>(
    renderer: &mut Renderer,
    shader: &'static Shader,
    params: &P,
    from: Option<&Texture>,
    second: Option<&Texture>,
    target: &Texture,
    rects: &[Rectangle<i32, Physical>],
) -> Result<(), VulkanError> {
    let (width, height) = target.size();
    let size = Size::from((width.cast_signed(), height.cast_signed()));
    let whole = Rectangle::from_size(size);
    let tex_matrix = match from {
        Some(texture) => {
            let (width, height) = texture.size();
            let sampled = Sampled {
                image: texture.clone(),
                src: Rectangle::from_size((f64::from(width), f64::from(height)).into()),
                transform: Transform::Normal,
                content: None,
            };
            sampling_matrix(&sampled, size)
        }
        None => texture_matrix(
            Rectangle::from_size((1.0, 1.0).into()),
            whole,
            Size::from((1, 1)),
            Transform::Normal,
        ),
    };
    let quads = instances(rects, size, (0, 0));
    let std_params = standard(projection(size, Transform::Normal), tex_matrix, 1.0);
    let mut frame = renderer.frame(target, (width, height))?;
    within_drawn(&mut frame, rects, size, Transform::Normal);
    match (from, second) {
        (Some(primary), Some(secondary)) => {
            frame.effect_dual(
                shader, params, primary, secondary, std_params, &quads, false,
            )?;
        }
        _ => frame.effect(shader, params, from, std_params, &quads, false)?,
    }
    frame.record()
}

/// Maps `rect` from `from` pixel coordinates into `to` pixel coordinates,
/// rounding outward to whole texels. Returns `(scaled, exact)` where `exact`
/// is true when every edge lands on an integer texel boundary.
pub(crate) fn scale_rect(
    rect: Rectangle<i32, Physical>,
    from: Size<i32, Physical>,
    to: Size<i32, Physical>,
) -> Option<(Rectangle<i32, Physical>, bool)> {
    if from.w <= 0 || from.h <= 0 || to.w <= 0 || to.h <= 0 {
        return None;
    }
    let clipped = rect.intersection(Rectangle::from_size(from))?;
    if clipped.is_empty() {
        return None;
    }
    if from == to {
        return Some((clipped, true));
    }
    let axis = |start: i32, len: i32, src: i32, dst: i32| {
        let (s, e, src, dst) = (
            i64::from(start),
            i64::from(start) + i64::from(len),
            i64::from(src),
            i64::from(dst),
        );
        let lo = (s * dst) / src;
        let hi = (e * dst + src - 1) / src;
        let exact = (s * dst) % src == 0 && (e * dst) % src == 0;
        (lo as i32, (hi - lo) as i32, exact)
    };
    let (x, w, exact_x) = axis(clipped.loc.x, clipped.size.w, from.w, to.w);
    let (y, h, exact_y) = axis(clipped.loc.y, clipped.size.h, from.h, to.h);
    Some((
        Rectangle::new((x, y).into(), (w, h).into()),
        exact_x && exact_y,
    ))
}

fn within_drawn(
    frame: &mut vulkan::Frame<'_>,
    rects: &[Rectangle<i32, Physical>],
    size: Size<i32, Physical>,
    transform: Transform,
) {
    let Some(bounds) = rects.iter().copied().reduce(Rectangle::merge) else {
        return;
    };
    let covered = Rectangle::subtract_rects_many([bounds], rects.iter().copied()).is_empty();
    let buffer = transform.invert().transform_size(size);
    let area = transform.invert().transform_rect_in(bounds, &size);
    let (fw, fh) = frame.size();
    let target = Size::from((fw.cast_signed(), fh.cast_signed()));
    let Some((scaled, exact)) = scale_rect(area, buffer, target) else {
        return;
    };
    frame.within(
        vulkan::Region {
            x: scaled.loc.x.cast_unsigned(),
            y: scaled.loc.y.cast_unsigned(),
            width: scaled.size.w.cast_unsigned(),
            height: scaled.size.h.cast_unsigned(),
        },
        covered && exact,
    );
}

fn element_into(
    frame: &mut vulkan::Frame<'_>,
    projection: Mat3,
    clip: FrameClip,
    element: &Element<Texture>,
    rects: &[Rectangle<i32, Physical>],
    damage: &[Rectangle<i32, Physical>],
) -> Result<(), VulkanError> {
    if let Some(rotation) = element.rotation {
        return draw_rotated_element(frame, projection, clip, element, rotation, (rects, damage));
    }
    let size = clip.size;
    let dst = element.geometry;
    let whole = (element.alpha - 1.0).abs() < f32::EPSILON;
    // Blending only where what is under the element may show.
    let (opaque, translucent) = if whole && !element.opaque.is_empty() {
        let translucent =
            Rectangle::subtract_rects_many(rects.iter().copied(), element.opaque.iter().copied());
        let opaque =
            Rectangle::subtract_rects_many(rects.iter().copied(), translucent.iter().copied());
        (opaque, translucent)
    } else {
        (Vec::new(), rects.to_vec())
    };
    for (rects, blend) in [(translucent, true), (opaque, false)] {
        if rects.is_empty() {
            continue;
        }
        if let Some((color, blend_solid)) = solid_color(&element.draw, element.alpha, blend) {
            let quads = instances(&rects, size, (0, 0));
            frame.solid(affine(projection), &quads, color, blend_solid);
            continue;
        }
        let target = DrawTarget {
            projection,
            matrix: projection
                * Mat3::from_translation(Vec2::new(dst.loc.x as f32, dst.loc.y as f32)),
            size,
            dst,
            alpha: element.alpha,
        };
        draw_textured_or_effect(frame, target, &element.draw, &rects, blend)?;
    }
    Ok(())
}

#[derive(Clone, Copy)]
struct DrawTarget {
    projection: Mat3,
    matrix: Mat3,
    size: Size<i32, Physical>,
    dst: Rectangle<i32, Physical>,
    alpha: f32,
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

fn local_quads(rects: &[Rectangle<i32, Physical>], dst: Rectangle<i32, Physical>) -> Vec<[f32; 4]> {
    let local: Vec<_> = rects
        .iter()
        .map(|rect| Rectangle::new(rect.loc - dst.loc, rect.size))
        .collect();
    instances(&local, dst.size, (0, 0))
}

fn draw_plain_texture(
    frame: &mut vulkan::Frame<'_>,
    target: DrawTarget,
    sampled: &Sampled<Texture>,
    rects: &[Rectangle<i32, Physical>],
    blend: bool,
) -> Result<(), VulkanError> {
    let quads = local_quads(rects, target.dst);
    if !quads.is_empty() {
        let standard = standard(
            target.matrix,
            sampling_matrix(sampled, target.dst.size),
            target.alpha,
        );
        frame.texture(&sampled.image, standard, &quads, blend)?;
    }
    Ok(())
}

fn draw_effect(
    frame: &mut vulkan::Frame<'_>,
    target: DrawTarget,
    (shader, params, input): (&'static Shader, &[u8], &Input<Texture>),
    rects: &[Rectangle<i32, Physical>],
    blend: bool,
) -> Result<(), VulkanError> {
    if !blend
        && let Input::Texture(sampled) = input
        && plain_rounded_texture(shader, params)
    {
        return draw_plain_texture(frame, target, sampled, rects, false);
    }
    if blend
        && let Input::Texture(sampled) = input
        && let Some(uncut) = rounded_texture_uncut(shader, params, sampled, target.dst)
    {
        return draw_split_rounded_texture(frame, target, shader, params, sampled, rects, uncut);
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
        );
    }
    let quads = local_quads(rects, target.dst);
    if quads.is_empty() {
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
        (Some(primary), Some(secondary)) => {
            frame.effect_dual_block(shader, params, primary, secondary, standard, &quads, blend)
        }
        _ => frame.effect_block(shader, params, texture, standard, &quads, blend),
    }
}

fn draw_textured_or_effect(
    frame: &mut vulkan::Frame<'_>,
    target: DrawTarget,
    draw: &Draw<Texture>,
    rects: &[Rectangle<i32, Physical>],
    blend: bool,
) -> Result<(), VulkanError> {
    match draw {
        Draw::Solid(_) => unreachable!("drawn above"),
        Draw::Texture(sampled) => draw_plain_texture(frame, target, sampled, rects, blend),
        Draw::Effect {
            shader,
            params,
            input,
        } => draw_effect(frame, target, (shader, params, input), rects, blend),
    }
}

fn draw_split_rounded_texture(
    frame: &mut vulkan::Frame<'_>,
    target: DrawTarget,
    shader: &'static Shader,
    params: &[u8],
    sampled: &Sampled<Texture>,
    rects: &[Rectangle<i32, Physical>],
    uncut: Vec<Rectangle<i32, Physical>>,
) -> Result<(), VulkanError> {
    let shaped = Rectangle::subtract_rects_many(rects.iter().copied(), uncut);
    let plain = Rectangle::subtract_rects_many(rects.iter().copied(), shaped.iter().copied());
    let standard = standard(
        target.matrix,
        sampling_matrix(sampled, target.dst.size),
        target.alpha,
    );
    let plain_quads = local_quads(&plain, target.dst);
    if !plain_quads.is_empty() {
        frame.texture(&sampled.image, standard, &plain_quads, true)?;
    }
    let shaped_quads = local_quads(&shaped, target.dst);
    if !shaped_quads.is_empty() {
        frame.effect_block(
            shader,
            params,
            Some(&sampled.image),
            standard,
            &shaped_quads,
            true,
        )?;
    }
    Ok(())
}

pub(super) struct SolidSplit {
    pub(super) color: [f32; 4],
    pub(super) uncut: Vec<Rectangle<i32, Physical>>,
}

fn draw_split_rounded_rect(
    frame: &mut vulkan::Frame<'_>,
    target: DrawTarget,
    split: SolidSplit,
    (shader, params): (&'static Shader, &[u8]),
    (src, space): (Rectangle<f64, Buffer>, Size<i32, Buffer>),
    rects: &[Rectangle<i32, Physical>],
) -> Result<(), VulkanError> {
    let shaped = Rectangle::subtract_rects_many(rects.iter().copied(), split.uncut);
    let plain = Rectangle::subtract_rects_many(rects.iter().copied(), shaped.iter().copied());
    if !plain.is_empty() {
        let color = split.color.map(|channel| channel * target.alpha);
        let quads = instances(&plain, target.size, (0, 0));
        frame.solid(affine(target.projection), &quads, color, color[3] < 1.0);
    }
    let shaped_quads = local_quads(&shaped, target.dst);
    if !shaped_quads.is_empty() {
        let tex_matrix = texture_matrix(src, target.dst, space, Transform::Normal);
        let standard = standard(target.matrix, tex_matrix, target.alpha);
        frame.effect_block(shader, params, None, standard, &shaped_quads, true)?;
    }
    Ok(())
}

fn read_f32(block: &[u8], offset: usize) -> f32 {
    f32::from_ne_bytes([
        block[offset],
        block[offset + 1],
        block[offset + 2],
        block[offset + 3],
    ])
}

fn read_vec4(block: &[u8], offset: usize) -> [f32; 4] {
    [
        read_f32(block, offset),
        read_f32(block, offset + 4),
        read_f32(block, offset + 8),
        read_f32(block, offset + 12),
    ]
}

fn read_mat3(block: &[u8], offset: usize) -> Mat3 {
    let col = |at| {
        Vec3::new(
            read_f32(block, at),
            read_f32(block, at + 4),
            read_f32(block, at + 8),
        )
    };
    Mat3::from_cols(col(offset), col(offset + 16), col(offset + 32))
}

fn plain_rounded_texture(shader: &Shader, params: &[u8]) -> bool {
    if shader.name != rounded_texture::SHADER.name || params.len() < rounded_texture::Params::SIZE {
        return false;
    }
    read_vec4(params, 80).iter().all(|&width| width <= 0.0)
}

/// Output pixels where a plain SDR `rounded_texture` effect evaluates to full
/// coverage (`1.0`) and full fade (`1.0`), so translucent interior tiles can
/// draw directly through `frame.texture` without running the SDF shader.
pub(super) fn rounded_texture_uncut(
    shader: &Shader,
    params: &[u8],
    sampled: &Sampled<Texture>,
    dst: Rectangle<i32, Physical>,
) -> Option<Vec<Rectangle<i32, Physical>>> {
    // Snap edges within f32 roundoff of an integer so integer-aligned shapes
    // keep whole boundaries; inset genuinely fractional edges conservatively.
    const SNAP: f64 = 1e-4;
    const EPS: f64 = 1e-3;
    if shader.name != rounded_texture::SHADER.name || params.len() < rounded_texture::Params::SIZE {
        return None;
    }
    let shape_w = f64::from(read_f32(params, 48));
    let shape_h = f64::from(read_f32(params, 52));
    if !shape_w.is_finite() || !shape_h.is_finite() || shape_w <= 0.0 || shape_h <= 0.0 {
        return None;
    }
    let m = read_mat3(params, 0) * sampling_matrix(sampled, dst.size);
    let pure_translation = (m.x_axis - Vec3::X).length() < 1e-3
        && (m.y_axis - Vec3::Y).length() < 1e-3
        && (m.z_axis.z - 1.0).abs() < 1e-3;
    if !pure_translation {
        return None;
    }
    let edge = |value: f64, inset: f64| {
        let rounded = value.round();
        if (value - rounded).abs() < SNAP {
            rounded
        } else {
            value + inset
        }
    };
    let x = f64::from(dst.loc.x) - f64::from(m.z_axis.x);
    let y = f64::from(dst.loc.y) - f64::from(m.z_axis.y);
    let left = edge(x, EPS);
    let top = edge(y, EPS);
    let right = edge(x + shape_w, -EPS);
    let bottom = edge(y + shape_h, -EPS);
    if right <= left || bottom <= top {
        return None;
    }
    let shape = Rectangle::new((left, top).into(), (right - left, bottom - top).into());
    let radii = Radii::from_params(read_vec4(params, 64));
    let fade = read_vec4(params, 80);
    let uncut = uncut_region(shape, radii, fade);
    (!uncut.is_empty()).then_some(uncut)
}

pub(super) fn rounded_rect_uncut(
    shader: &Shader,
    params: &[u8],
    src: Rectangle<f64, Buffer>,
    space: Size<i32, Buffer>,
    dst: Rectangle<i32, Physical>,
) -> Option<SolidSplit> {
    let color = solid_rounded_rect(shader, params)?;
    if src != Rectangle::from_size(space.to_f64()) {
        return None;
    }
    let shape_w = f64::from(read_f32(params, 40));
    let shape_h = f64::from(read_f32(params, 44));
    if (shape_w - f64::from(dst.size.w)).abs() > 1e-3
        || (shape_h - f64::from(dst.size.h)).abs() > 1e-3
    {
        return None;
    }
    let radii = Radii::from_params(read_vec4(params, 48));
    let uncut = uncut_region(dst.to_f64(), radii, [0.0; 4]);
    (!uncut.is_empty()).then_some(SolidSplit { color, uncut })
}

fn solid_rounded_rect(shader: &Shader, params: &[u8]) -> Option<[f32; 4]> {
    if shader.name != rounded_rect::SHADER.name || params.len() < rounded_rect::Params::SIZE {
        return None;
    }
    if read_f32(params, 64) > 0.5 {
        return None;
    }
    let color = read_vec4(params, 0);
    let bottom = read_vec4(params, 16);
    (color.map(f32::to_bits) == bottom.map(f32::to_bits)).then_some(color)
}

fn standard(matrix: Mat3, tex_matrix: Mat3, alpha: f32) -> Standard {
    Standard {
        matrix: affine(matrix),
        tex_matrix: affine(tex_matrix),
        alpha,
        ..Standard::default()
    }
}

/// From the pixels of a texture's draw over a rectangle `dst` large,
/// relative to it, to the texture's coordinates.
pub fn sampling_matrix<T: Image>(sampled: &Sampled<T>, dst: Size<i32, Physical>) -> Mat3 {
    let matrix = texture_matrix(
        sampled.src,
        Rectangle::from_size(dst),
        Image::size(&sampled.image),
        sampled.transform,
    );
    if sampled.image.y_inverted() {
        Mat3::from_cols_array(&[1.0, 0.0, 0.0, 0.0, -1.0, 0.0, 0.0, 1.0, 1.0]) * matrix
    } else {
        matrix
    }
}

/// The projection: from the pixels of an output `size`
/// large as it shows them, to clip space in its buffer turned by
/// `transform`, rows top first.
pub fn projection(size: Size<i32, Physical>, transform: Transform) -> Mat3 {
    // The output's transform turns its buffer into what it shows; drawing
    // goes the other way.
    let undo = transform.invert();
    let shown = size.to_f64();
    let to_buffer = |x: f64, y: f64| {
        let point = undo.transform_point_in(Point::new(x, y), &shown);
        Vec2::new(point.x as f32, point.y as f32)
    };
    let origin = to_buffer(0.0, 0.0);
    let into_buffer = Affine2::from_cols(
        to_buffer(1.0, 0.0) - origin,
        to_buffer(0.0, 1.0) - origin,
        origin,
    );
    let buffer = undo.transform_size(shown);
    let (w, h) = (buffer.w as f32, buffer.h as f32);
    let into_clip = Affine2::from_cols_array(&[2.0 / w, 0.0, 0.0, 2.0 / h, -1.0, -1.0]);
    Mat3::from(into_clip * into_buffer)
}

fn turn(transform: Transform) -> Affine2 {
    let columns = match transform {
        Transform::Normal => [1.0, 0.0, 0.0, 1.0],
        Transform::_90 => [0.0, -1.0, 1.0, 0.0],
        Transform::_180 => [-1.0, 0.0, 0.0, -1.0],
        Transform::_270 => [0.0, 1.0, -1.0, 0.0],
        Transform::Flipped => [-1.0, 0.0, 0.0, 1.0],
        Transform::Flipped90 => [0.0, 1.0, 1.0, 0.0],
        Transform::Flipped180 => [1.0, 0.0, 0.0, -1.0],
        Transform::Flipped270 => [0.0, -1.0, -1.0, 0.0],
    };
    Affine2::from_cols_array(&[columns[0], columns[1], columns[2], columns[3], 0.0, 0.0])
}

/// The texture matrix: from the pixels drawn to, relative
/// to `dst`, to the texture's coordinates of `src`, turned by `transform`.
pub fn texture_matrix(
    src: Rectangle<f64, Buffer>,
    dst: Rectangle<i32, Physical>,
    texture: Size<i32, Buffer>,
    transform: Transform,
) -> Mat3 {
    let turned = transform.transform_size(src.size);
    let scale = turned.to_f64() / dst.size.to_f64();
    let translation = match transform {
        Transform::Normal | Transform::Flipped90 => Vec2::ZERO,
        Transform::_90 => Vec2::new(0.0, turned.w as f32),
        Transform::_180 => Vec2::new(turned.w as f32, turned.h as f32),
        Transform::_270 => Vec2::new(turned.h as f32, 0.0),
        Transform::Flipped => Vec2::new(turned.w as f32, 0.0),
        Transform::Flipped180 => Vec2::new(0.0, turned.h as f32),
        Transform::Flipped270 => Vec2::new(turned.h as f32, turned.w as f32),
    };
    let matrix = Affine2::from_scale(Vec2::new(
        (1.0 / f64::from(texture.w)) as f32,
        (1.0 / f64::from(texture.h)) as f32,
    )) * Affine2::from_translation(Vec2::new(src.loc.x as f32, src.loc.y as f32))
        * Affine2::from_translation(translation)
        * turn(transform)
        * Affine2::from_scale(Vec2::new(scale.x as f32, scale.y as f32));
    Mat3::from(matrix)
}

/// The two columns and translation of an affine matrix.
pub fn affine(matrix: Mat3) -> vulkan::Affine {
    [
        [matrix.x_axis.x, matrix.x_axis.y],
        [matrix.y_axis.x, matrix.y_axis.y],
        [matrix.z_axis.x, matrix.z_axis.y],
    ]
}

/// The damage inside a rectangle `size` large, each piece as a rectangle
/// of the quad's instances, offset by `origin`.
pub fn instances(
    damage: &[Rectangle<i32, Physical>],
    size: Size<i32, Physical>,
    origin: (i32, i32),
) -> Vec<[f32; 4]> {
    damage
        .iter()
        .filter_map(|rect| {
            let inside = rect.intersection(Rectangle::from_size(size))?;
            (!inside.is_empty()).then(|| {
                [
                    (origin.0 + inside.loc.x) as f32,
                    (origin.1 + inside.loc.y) as f32,
                    inside.size.w as f32,
                    inside.size.h as f32,
                ]
            })
        })
        .collect()
}

#[cfg(test)]
mod tests;
