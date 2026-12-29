//! Shapes with rounded corners: client surfaces cut to a window's corners,
//! textures, and rectangles of one color, all smooth at the edge.

use glam::{Mat3, Vec2};
use meridian_vulkan::Texture;

use super::OutputElement;
use crate::{
    color::Conversion,
    geometry::{Logical, Physical, Rectangle, Scale, Size},
    gpu::programs::{rounded_rect, rounded_texture, rounded_texture_converted},
    scene::{Draw, Element, Id, Image, Input, Sampled, opaque_within, sampling_matrix},
};

const CONTINUOUS: f64 = 1.4;

/// How far each corner is rounded.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Radii {
    pub top_left: f64,
    pub top_right: f64,
    pub bottom_right: f64,
    pub bottom_left: f64,
}

impl Radii {
    pub fn all(radius: f64) -> Self {
        Self {
            top_left: radius,
            top_right: radius,
            bottom_right: radius,
            bottom_left: radius,
        }
    }

    pub fn bottom(radius: f64) -> Self {
        Self {
            bottom_right: radius,
            bottom_left: radius,
            ..Self::default()
        }
    }

    #[must_use]
    pub fn scaled(self, scale: f64) -> Self {
        Self {
            top_left: self.top_left * scale,
            top_right: self.top_right * scale,
            bottom_right: self.bottom_right * scale,
            bottom_left: self.bottom_left * scale,
        }
    }

    pub fn is_square(&self) -> bool {
        self.largest() <= 0.0
    }

    pub fn largest(&self) -> f64 {
        self.top_left
            .max(self.top_right)
            .max(self.bottom_right)
            .max(self.bottom_left)
    }

    pub fn params(&self) -> [f32; 4] {
        [
            self.top_left as f32,
            self.top_right as f32,
            self.bottom_right as f32,
            self.bottom_left as f32,
        ]
    }

    pub(crate) fn from_params(radii: [f32; 4]) -> Self {
        Self {
            top_left: f64::from(radii[0]),
            top_right: f64::from(radii[1]),
            bottom_right: f64::from(radii[2]),
            bottom_left: f64::from(radii[3]),
        }
    }

    fn corner(&self, index: usize) -> f64 {
        match index {
            0 => self.top_left,
            1 => self.top_right,
            2 => self.bottom_right,
            _ => self.bottom_left,
        }
    }

    fn span(&self, shorter: f64, radius: f64, simple_corners: bool) -> f64 {
        let radius = radius.min(shorter);
        if radius <= 0.0 {
            return 0.0;
        }
        if simple_corners || radius >= shorter - 0.01 {
            return radius;
        }
        let largest = self.largest() * CONTINUOUS;
        radius * CONTINUOUS * (shorter / largest.max(1e-6)).min(1.0)
    }

    pub(super) fn corners(
        &self,
        shape: Rectangle<i32, Physical>,
        simple_corners: bool,
    ) -> Vec<Rectangle<i32, Physical>> {
        // The shader takes no corner past half the shape's shorter side.
        let most = f64::from(shape.size.w.min(shape.size.h)) / 2.0;
        let side = |radius: f64| self.span(most, radius, simple_corners).ceil() as i32;
        corner_squares(
            shape,
            [
                side(self.top_left),
                side(self.top_right),
                side(self.bottom_right),
                side(self.bottom_left),
            ],
        )
    }
}

fn corner_squares(
    shape: Rectangle<i32, Physical>,
    sides: [i32; 4],
) -> Vec<Rectangle<i32, Physical>> {
    let (x, y, w, h) = (shape.loc.x, shape.loc.y, shape.size.w, shape.size.h);
    let square = |side: i32, left: bool, top: bool| {
        (side > 0).then(|| {
            Rectangle::new(
                (
                    if left { x } else { x + w - side },
                    if top { y } else { y + h - side },
                )
                    .into(),
                (side, side).into(),
            )
        })
    };
    [
        square(sides[0], true, true),
        square(sides[1], false, true),
        square(sides[2], false, false),
        square(sides[3], true, false),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// A texture drawn over `dst`, cut to `shape`, rounded by `radii`, both in
/// output pixels, its colors converted as `conversion` says: as it is
/// when neither cuts nor converts it.
pub fn shaped(
    sampled: Sampled<Texture>,
    dst: Rectangle<i32, Physical>,
    shape: Option<(Rectangle<f64, Physical>, Radii)>,
    conversion: Option<Conversion>,
) -> Draw<Texture> {
    faded(sampled, dst, shape, [0.0; 4], conversion)
}

fn is_whole(shape: Rectangle<f64, Physical>) -> bool {
    let (whole_x, whole_y) = whole_axes(shape);
    whole_x && whole_y
}

fn whole_axes(shape: Rectangle<f64, Physical>) -> (bool, bool) {
    (
        shape.loc.x.fract() == 0.0 && (shape.loc.x + shape.size.w).fract() == 0.0,
        shape.loc.y.fract() == 0.0 && (shape.loc.y + shape.size.h).fract() == 0.0,
    )
}

fn shape_corners(
    shape: Rectangle<f64, Physical>,
    radii: Radii,
    in_place: bool,
    simple_corners: Option<bool>,
) -> Vec<Rectangle<i32, Physical>> {
    let whole = is_whole(shape);
    if in_place
        && whole
        && let Some(simple) = simple_corners
    {
        return radii.corners(shape.to_i32_round(), simple);
    }
    let (o_left, o_top) = (shape.loc.x.floor(), shape.loc.y.floor());
    let o_right = (shape.loc.x + shape.size.w).ceil();
    let o_bottom = (shape.loc.y + shape.size.h).ceil();
    let outer = Rectangle::new(
        (o_left as i32, o_top as i32).into(),
        ((o_right - o_left) as i32, (o_bottom - o_top) as i32).into(),
    );
    let pad = if in_place && whole { 0.0 } else { 1.0 };
    let most = shape.size.w.min(shape.size.h) / 2.0;
    let limit = outer.size.w.min(outer.size.h);
    let side = |radius: f64| {
        let span = match simple_corners {
            Some(simple) => radii.span(most, radius, simple),
            None => radii
                .span(most, radius, false)
                .max(radii.span(most, radius, true)),
        };
        if span > 0.0 {
            ((span + pad).ceil() as i32).min(limit)
        } else {
            0
        }
    };
    corner_squares(
        outer,
        [
            side(radii.top_left),
            side(radii.top_right),
            side(radii.bottom_right),
            side(radii.bottom_left),
        ],
    )
}

pub(crate) fn uncut_region(
    shape: Rectangle<f64, Physical>,
    radii: Radii,
    fade: [f32; 4],
) -> Vec<Rectangle<i32, Physical>> {
    let left = (shape.loc.x + f64::from(fade[0].max(0.0))).ceil();
    let right = (shape.loc.x + shape.size.w - f64::from(fade[1].max(0.0))).floor();
    let top = (shape.loc.y + f64::from(fade[2].max(0.0))).ceil();
    let bottom = (shape.loc.y + shape.size.h - f64::from(fade[3].max(0.0))).floor();
    if right <= left || bottom <= top {
        return Vec::new();
    }
    let inner = Rectangle::new(
        (left as i32, top as i32).into(),
        ((right - left) as i32, (bottom - top) as i32).into(),
    );
    if radii.is_square() {
        return vec![inner];
    }
    let corners = shape_corners(shape, radii, true, None);
    Rectangle::subtract_rects_many([inner], corners)
}

pub(crate) fn rect_uncut_by_rounded(
    rect: Rectangle<i32, Physical>,
    shape: Rectangle<f64, Physical>,
    radii: Radii,
    simple_corners: bool,
) -> bool {
    if rect.is_empty() {
        return true;
    }
    if shape.size.w <= 0.0 || shape.size.h <= 0.0 {
        return false;
    }
    let whole = whole_axes(shape);
    let x0 = f64::from(rect.loc.x) + 0.5;
    let x1 = f64::from(rect.loc.x + rect.size.w) - 0.5;
    let y0 = f64::from(rect.loc.y) + 0.5;
    let y1 = f64::from(rect.loc.y + rect.size.h) - 0.5;
    [(x0, y0), (x1, y0), (x1, y1), (x0, y1)]
        .into_iter()
        .all(|(px, py)| point_uncut_by_rounded(px, py, shape, radii, simple_corners, whole))
}

pub(crate) fn rounded_shape_uncut_by_rounded(
    drawn: Rectangle<i32, Physical>,
    (elem_shape, elem_radii, max_alpha): (Rectangle<f64, Physical>, Radii, f32),
    (clip_rect, clip_radii): (Rectangle<f64, Physical>, Radii),
    simple_corners: bool,
) -> bool {
    // Rounded rects snap to integer physical pixels, which can sit up to
    // 0.5 px outside a fractional logical clip edge at fractional scales.
    const EDGE_TOL: f64 = 0.55;
    const RADIUS_TOL: f64 = 0.05;
    const SPAN_TOL: f64 = 1.5;
    const LOW_ALPHA_MAX: f32 = 0.15;
    const LOW_ALPHA_SPAN_SHARE: f64 = 0.8;
    if drawn.is_empty() {
        return true;
    }
    if clip_rect.size.w <= 0.0 || clip_rect.size.h <= 0.0 {
        return false;
    }
    if rect_uncut_by_rounded(drawn, clip_rect, clip_radii, simple_corners) {
        return true;
    }
    let inside_box = elem_shape.loc.x >= clip_rect.loc.x - EDGE_TOL
        && elem_shape.loc.y >= clip_rect.loc.y - EDGE_TOL
        && elem_shape.loc.x + elem_shape.size.w <= clip_rect.loc.x + clip_rect.size.w + EDGE_TOL
        && elem_shape.loc.y + elem_shape.size.h <= clip_rect.loc.y + clip_rect.size.h + EDGE_TOL;
    if !inside_box || elem_shape.size.w <= 0.0 || elem_shape.size.h <= 0.0 {
        return false;
    }
    let whole = whole_axes(clip_rect);
    let clip_shorter = clip_rect.size.w.min(clip_rect.size.h) * 0.5;
    let elem_shorter = elem_shape.size.w.min(elem_shape.size.h) * 0.5;
    let x0 = f64::from(drawn.loc.x) + 0.5;
    let x1 = f64::from(drawn.loc.x + drawn.size.w) - 0.5;
    let y0 = f64::from(drawn.loc.y) + 0.5;
    let y1 = f64::from(drawn.loc.y + drawn.size.h) - 0.5;
    [(x0, y0), (x1, y0), (x1, y1), (x0, y1)]
        .into_iter()
        .enumerate()
        .all(|(corner, (px, py))| {
            if point_uncut_by_rounded(px, py, clip_rect, clip_radii, simple_corners, whole) {
                return true;
            }
            let clip_r = clip_radii.corner(corner).min(clip_shorter);
            if clip_r <= 0.0 {
                return true;
            }
            let elem_r = elem_radii.corner(corner).min(elem_shorter);
            if elem_r < clip_r - RADIUS_TOL {
                return false;
            }
            let clip_span = clip_radii.span(clip_shorter, clip_r, simple_corners);
            let elem_span = elem_radii.span(elem_shorter, elem_r, simple_corners);
            let min_span = if max_alpha <= LOW_ALPHA_MAX {
                (clip_span - SPAN_TOL).min(clip_span * LOW_ALPHA_SPAN_SHARE)
            } else {
                clip_span - SPAN_TOL
            };
            elem_span >= min_span
        })
}

pub(crate) fn element_uncut_by_rounded(
    element: &OutputElement,
    cut: Rectangle<i32, Physical>,
    clip_rect: Rectangle<f64, Physical>,
    clip_radii: Radii,
    simple_corners: bool,
) -> bool {
    let Some(drawn) = element.area().and_then(|area| area.intersection(cut)) else {
        return true;
    };
    if let Some((elem_radii, max_alpha)) = rounded_rect_params(&element.draw, element.alpha) {
        return rounded_shape_uncut_by_rounded(
            drawn,
            (element.geometry.to_f64(), elem_radii, max_alpha),
            (clip_rect, clip_radii),
            simple_corners,
        );
    }
    rect_uncut_by_rounded(drawn, clip_rect, clip_radii, simple_corners)
}

fn point_uncut_by_rounded(
    px: f64,
    py: f64,
    shape: Rectangle<f64, Physical>,
    radii: Radii,
    simple_corners: bool,
    (whole_x, whole_y): (bool, bool),
) -> bool {
    let half_w = shape.size.w * 0.5;
    let half_h = shape.size.h * 0.5;
    let shorter = half_w.min(half_h);
    let qx = (px - shape.loc.x) - half_w;
    let qy = (py - shape.loc.y) - half_h;
    let tol_x = if whole_x { -0.5 + 1e-6 } else { -0.55 };
    let tol_y = if whole_y { -0.5 + 1e-6 } else { -0.55 };
    if qx.abs() - half_w > tol_x || qy.abs() - half_h > tol_y {
        return false;
    }
    let radius = match (qx < 0.0, qy < 0.0) {
        (true, true) => radii.top_left,
        (false, true) => radii.top_right,
        (false, false) => radii.bottom_right,
        (true, false) => radii.bottom_left,
    }
    .min(shorter);
    let dist = if simple_corners || radius >= shorter - 0.01 {
        let dx = qx.abs() - half_w + radius;
        let dy = qy.abs() - half_h + radius;
        if !(dx > 0.0 && dy > 0.0) {
            return true;
        }
        dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - radius
    } else {
        let span = radii.span(shorter, radius, false);
        let dx = qx.abs() - half_w + span;
        let dy = qy.abs() - half_h + span;
        if !(dx > 0.0 && dy > 0.0) {
            return true;
        }
        let bx = dx.max(0.0);
        let by = dy.max(0.0);
        let norm = (bx * bx * bx + by * by * by).cbrt();
        let slope = if norm > 1e-6 {
            (bx * bx).hypot(by * by) / (norm * norm)
        } else {
            1.0
        };
        (norm - span) / slope + dx.max(dy).min(0.0)
    };
    dist <= -0.55
}

/// The same, what reaches past the left, right, top and bottom of `shape`
/// faded out over as many output pixels inside each as `fade` says.
pub fn faded(
    sampled: Sampled<Texture>,
    dst: Rectangle<i32, Physical>,
    shape: Option<(Rectangle<f64, Physical>, Radii)>,
    fade: [f32; 4],
    conversion: Option<Conversion>,
) -> Draw<Texture> {
    let fades = fade.iter().any(|&width| width > 0.0);
    let shape = shape.filter(|&(rect, radii)| {
        (fades || !radii.is_square())
            && !Rectangle::subtract_rects_many([dst], uncut_region(rect, radii, fade)).is_empty()
    });
    if shape.is_none() && conversion.is_none() {
        return Draw::Texture(sampled);
    }
    // A shape no point lies within cuts nothing.
    let (to_shape, shape_size, radii, fade) = match shape {
        Some((shape, radii)) => (
            to_shape(&sampled, dst, shape).to_cols_array_2d(),
            [shape.size.w as f32, shape.size.h as f32],
            radii.params(),
            fade,
        ),
        None => (
            Mat3::IDENTITY.to_cols_array_2d(),
            [-1.0, -1.0],
            [0.0; 4],
            [0.0; 4],
        ),
    };
    let input = Input::Texture(sampled);
    match conversion {
        Some(conversion) => Draw::effect(
            &rounded_texture_converted::SHADER,
            &rounded_texture_converted::Params {
                to_shape,
                shape_size,
                radii,
                fade,
                tf: conversion.transfer.0,
                tf_power: conversion.transfer.1,
                source_lum: conversion.source,
                output_lum: conversion.output,
                output_luma: conversion.output_luma,
                to_output: conversion.to_output(),
            },
            input,
        ),
        None => Draw::effect(
            &rounded_texture::SHADER,
            &rounded_texture::Params {
                to_shape,
                shape_size,
                radii,
                fade,
            },
            input,
        ),
    }
}

/// From a texture's coordinates, as it is drawn over `dst`, to the pixels
/// of `shape`: the inverse of the very matrix it is sampled with, so that a
/// texture turned, cropped or stored bottom first is cut where it shows.
fn to_shape<T: Image>(
    sampled: &Sampled<T>,
    dst: Rectangle<i32, Physical>,
    shape: Rectangle<f64, Physical>,
) -> Mat3 {
    let offset = Vec2::new(
        (f64::from(dst.loc.x) - shape.loc.x) as f32,
        (f64::from(dst.loc.y) - shape.loc.y) as f32,
    );
    Mat3::from_translation(offset) * sampling_matrix(sampled, dst.size).inverse()
}

fn shaped_solid(
    color: [f32; 4],
    dst: Rectangle<i32, Physical>,
    shape: Rectangle<f64, Physical>,
    radii: Radii,
) -> Draw<Texture> {
    if shape.size.w <= 0.0
        || shape.size.h <= 0.0
        || (radii.is_square() && is_whole(shape))
        || Rectangle::subtract_rects_many([dst], uncut_region(shape, radii, [0.0; 4])).is_empty()
    {
        return Draw::Solid(color);
    }
    let src = Rectangle::new(
        (
            (f64::from(dst.loc.x) - shape.loc.x) / shape.size.w,
            (f64::from(dst.loc.y) - shape.loc.y) / shape.size.h,
        )
            .into(),
        (
            f64::from(dst.size.w) / shape.size.w,
            f64::from(dst.size.h) / shape.size.h,
        )
            .into(),
    );
    let params = rounded_rect::Params {
        color,
        bottom: color,
        direction: [0.0, 1.0],
        shape_size: [shape.size.w as f32, shape.size.h as f32],
        radii: radii.params(),
        hollow: 0.0,
        inset: [0.0; 4],
        inner_radii: [0.0; 4],
    };
    Draw::effect(
        &rounded_rect::SHADER,
        &params,
        Input::Space {
            src,
            size: Size::from((1, 1)),
        },
    )
}

/// A client surface's element cut to a rounded `shape`, in output pixels,
/// its colors converted as `conversion` says: what the corners cut away is
/// not opaque. Unless it is drawn `in_place`, where its client put it, the
/// shape need not lie on whole pixels, and the corners take in every pixel
/// they may reach into.
pub fn rounded_surface(
    mut element: OutputElement,
    shape: Rectangle<f64, Physical>,
    radii: Radii,
    in_place: bool,
    simple_corners: bool,
    conversion: Option<Conversion>,
) -> OutputElement {
    let whole = is_whole(shape);
    if !radii.is_square() {
        let corners = shape_corners(shape, radii, in_place, Some(simple_corners));
        element.opaque =
            Rectangle::subtract_rects_many(std::mem::take(&mut element.opaque), corners);
    }
    // A pixel the shape's fractional edge only partly covers stays blended
    // even when drawn in place (e.g. fractional output or thumbnail scales).
    if !in_place || !whole {
        let inside = opaque_within(shape, (0.0, 0.0));
        element.opaque = std::mem::take(&mut element.opaque)
            .into_iter()
            .filter_map(|rect| rect.intersection(inside?))
            .collect();
    }
    match element.draw {
        Draw::Texture(sampled) => {
            element.draw = shaped(sampled, element.geometry, Some((shape, radii)), conversion);
        }
        Draw::Solid(color) => {
            let color = conversion.map_or(color, |convert| convert.apply(color));
            element.draw = shaped_solid(color, element.geometry, shape, radii);
        }
        Draw::Effect { .. } => {}
    }
    element
}

fn read_param_f32(params: &[u8], offset: usize) -> f32 {
    f32::from_ne_bytes([
        params[offset],
        params[offset + 1],
        params[offset + 2],
        params[offset + 3],
    ])
}

fn rounded_rect_params(draw: &Draw<Texture>, alpha: f32) -> Option<(Radii, f32)> {
    let Draw::Effect { shader, params, .. } = draw else {
        return None;
    };
    if shader.name != rounded_rect::SHADER.name || params.len() < 68 {
        return None;
    }
    let radii = Radii::from_params([
        read_param_f32(params, 48),
        read_param_f32(params, 52),
        read_param_f32(params, 56),
        read_param_f32(params, 60),
    ]);
    let max_alpha = read_param_f32(params, 12).max(read_param_f32(params, 28)) * alpha;
    Some((radii, max_alpha))
}

/// Returns `(color, radii)` when `draw` is a solid, non-hollow, uniform
/// `rounded_rect` fill whose top and bottom colors are equal.
pub fn uniform_rounded_fill_with_radii(draw: &Draw<Texture>) -> Option<([f32; 4], [f32; 4])> {
    let Draw::Effect { shader, params, .. } = draw else {
        return None;
    };
    if shader.name != rounded_rect::SHADER.name || params.len() < 68 {
        return None;
    }
    let hollow = read_param_f32(params, 64);
    if hollow != 0.0 {
        return None;
    }
    let color = [
        read_param_f32(params, 0),
        read_param_f32(params, 4),
        read_param_f32(params, 8),
        read_param_f32(params, 12),
    ];
    let bottom = [
        read_param_f32(params, 16),
        read_param_f32(params, 20),
        read_param_f32(params, 24),
        read_param_f32(params, 28),
    ];
    if color.map(f32::to_bits) != bottom.map(f32::to_bits) {
        return None;
    }
    let radii = [
        read_param_f32(params, 48),
        read_param_f32(params, 52),
        read_param_f32(params, 56),
        read_param_f32(params, 60),
    ];
    Some((color, radii))
}

/// Returns `(color, is_square)` when `draw` is a solid, non-hollow, uniform
/// `rounded_rect` fill whose top and bottom colors are equal.
pub fn uniform_rounded_fill(draw: &Draw<Texture>) -> Option<([f32; 4], bool)> {
    let (color, radii) = uniform_rounded_fill_with_radii(draw)?;
    let is_square = radii.into_iter().all(|radius| radius <= 0.0);
    Some((color, is_square))
}

#[derive(Debug, Clone, Copy)]
enum Hollow {
    Inset([f64; 4]),
    Outline {
        width: f64,
        tucked: f64,
        adapt_diagonal: bool,
    },
}

/// A rectangle of one color, with rounded corners.
#[derive(Debug, Clone)]
pub struct RoundedRect {
    id: Id,
    area: Rectangle<f64, Logical>,
    color: [f32; 4],
    bottom: Option<[f32; 4]>,
    angle: f64,
    radii: Radii,
    alpha: f32,
    hollow: Option<Hollow>,
}

impl RoundedRect {
    pub fn recolor(&mut self, convert: impl Fn([f32; 4]) -> [f32; 4]) {
        self.color = convert(self.color);
        self.bottom = self.bottom.map(convert);
    }

    /// The id is the caller's, kept from frame to frame so that only what
    /// changes is drawn again.
    pub fn new(
        id: Id,
        area: Rectangle<f64, Logical>,
        color: [f32; 4],
        radii: Radii,
        alpha: f32,
    ) -> Self {
        Self {
            id,
            area,
            color,
            bottom: None,
            angle: 90.0,
            radii,
            alpha,
            hollow: None,
        }
    }

    /// Shading from its color at its top to `bottom`, premultiplied, at
    /// its bottom.
    #[must_use]
    pub fn shaded_to(self, bottom: [f32; 4]) -> Self {
        Self {
            bottom: Some(bottom),
            ..self
        }
    }

    /// Shading from its color to `end`, premultiplied, along `angle`
    /// degrees: 0 from left to right, 90 from top to bottom.
    #[must_use]
    pub fn shaded_along(self, end: [f32; 4], angle: f64) -> Self {
        Self {
            bottom: Some(end),
            angle,
            ..self
        }
    }

    /// Only what of it is left with itself moved in by `inset`, from the
    /// left, top, right and bottom, cut out: by 1 all round its rim.
    #[must_use]
    pub fn hollowed(self, inset: [f64; 4]) -> Self {
        Self {
            hollow: Some(Hollow::Inset(inset)),
            ..self
        }
    }

    /// Draws an outer band `width` logical pixels past this shape's edge and
    /// `tucked` logical pixels inside it, sharing the shape's own distance
    /// field for constant normal thickness around rounded corners.
    #[must_use]
    pub fn outlined(self, width: f64, tucked: f64) -> Self {
        Self {
            hollow: Some(Hollow::Outline {
                width,
                tucked,
                adapt_diagonal: false,
            }),
            ..self
        }
    }

    /// As [`Self::outlined`], raising narrow diagonal strokes to the pixel's
    /// normal projection so 1 px hairlines stay continuous at 45 degrees.
    #[must_use]
    pub fn outlined_hairline(self, width: f64, tucked: f64) -> Self {
        Self {
            hollow: Some(Hollow::Outline {
                width,
                tucked,
                adapt_diagonal: true,
            }),
            ..self
        }
    }

    fn scaled_radii(&self, dst: Rectangle<i32, Physical>, factor: f64) -> Radii {
        let logical_half = self.area.size.w.min(self.area.size.h) / 2.0;
        let physical_half = f64::from(dst.size.w.min(dst.size.h)) / 2.0;
        let scale_radius = |r: f64| {
            if logical_half > 0.0 && r >= logical_half - 0.01 {
                physical_half
            } else {
                r * factor
            }
        };
        Radii {
            top_left: scale_radius(self.radii.top_left),
            top_right: scale_radius(self.radii.top_right),
            bottom_right: scale_radius(self.radii.bottom_right),
            bottom_left: scale_radius(self.radii.bottom_left),
        }
    }

    fn outline_element(
        &self,
        card_dst: Rectangle<i32, Physical>,
        card_radii: Radii,
        factor: f64,
        (width, tucked, adapt_diagonal): (f64, f64, bool),
    ) -> OutputElement {
        let width_px = (width * factor).max(0.0);
        let tucked_px = (tucked * factor).max(0.0);
        let outer_reach = if adapt_diagonal {
            width_px.max(std::f64::consts::SQRT_2)
        } else {
            width_px
        };
        let pad = (outer_reach + 0.5 * (std::f64::consts::SQRT_2 - 1.0)).ceil() as i32;
        let dst = Rectangle::new(
            (card_dst.loc.x - pad, card_dst.loc.y - pad).into(),
            (card_dst.size.w + 2 * pad, card_dst.size.h + 2 * pad).into(),
        );
        let params = rounded_rect::Params {
            color: self.color,
            bottom: self.bottom.unwrap_or(self.color),
            direction: {
                let (down, across) = self.angle.to_radians().sin_cos();
                [across as f32, down as f32]
            },
            shape_size: [dst.size.w as f32, dst.size.h as f32],
            radii: card_radii.params(),
            hollow: 2.0,
            inset: [pad as f32; 4],
            inner_radii: [
                width_px as f32,
                tucked_px as f32,
                f32::from(u8::from(adapt_diagonal)),
                0.0,
            ],
        };
        let mut element = Element::new(
            self.id,
            dst,
            Draw::effect(&rounded_rect::SHADER, &params, unit_space()),
        );
        element.alpha = self.alpha;
        let round = card_radii.largest();
        let hole_margin = (f64::from(pad) + tucked_px + round + 1.0).ceil() as i32;
        let (hole_w, hole_h) = (dst.size.w - 2 * hole_margin, dst.size.h - 2 * hole_margin);
        element.hole = (hole_w > 0 && hole_h > 0).then(|| {
            Rectangle::new(
                (dst.loc.x + hole_margin, dst.loc.y + hole_margin).into(),
                (hole_w, hole_h).into(),
            )
        });
        element
    }

    /// Where it is on an output at `scale`, the area being relative to the
    /// output.
    pub fn element(&self, scale: Scale<f64>) -> OutputElement {
        let dst = self.area.to_physical_precise_round(scale);
        self.element_in(dst, scale)
    }

    fn is_uniform_fill(&self) -> bool {
        self.bottom
            .is_none_or(|bottom| bottom.map(f32::to_bits) == self.color.map(f32::to_bits))
    }

    fn is_opaque_fill(&self) -> bool {
        self.hollow.is_none()
            && self.alpha >= 1.0
            && self.color[3] >= 1.0
            && self.bottom.is_none_or(|bottom| bottom[3] >= 1.0)
    }

    fn rounded_rect_params(
        &self,
        dst: Rectangle<i32, Physical>,
        radii: Radii,
        inset: [f64; 4],
        inner: Radii,
    ) -> rounded_rect::Params {
        let (down, across) = self.angle.to_radians().sin_cos();
        rounded_rect::Params {
            color: self.color,
            bottom: self.bottom.unwrap_or(self.color),
            direction: [across as f32, down as f32],
            shape_size: [dst.size.w as f32, dst.size.h as f32],
            radii: radii.params(),
            hollow: f32::from(u8::from(self.hollow.is_some())),
            inset: inset.map(|by| by as f32),
            inner_radii: inner.params(),
        }
    }

    /// As [`Self::element`], placing the shape on the pre-snapped physical
    /// rectangle `dst` while scaling radii and stroke insets by `scale`.
    pub fn element_in(&self, dst: Rectangle<i32, Physical>, scale: Scale<f64>) -> OutputElement {
        let factor = scale.x.min(scale.y);
        let radii = self.scaled_radii(dst, factor);
        if let Some(Hollow::Outline {
            width,
            tucked,
            adapt_diagonal,
        }) = self.hollow
        {
            return self.outline_element(dst, radii, factor, (width, tucked, adapt_diagonal));
        }
        let opaque = self.is_opaque_fill();
        if self.hollow.is_none() && radii.is_square() && self.is_uniform_fill() {
            let mut element = Element::new(self.id, dst, Draw::Solid(self.color));
            element.alpha = self.alpha;
            if opaque {
                element.opaque = vec![dst];
            }
            return element;
        }
        let inset_logical = match self.hollow {
            Some(Hollow::Inset(inset)) => inset,
            _ => [0.0; 4],
        };
        let inset = inset_logical.map(|by| by * factor);
        let inner = inset_radii(radii, inset);
        let params = self.rounded_rect_params(dst, radii, inset, inner);
        let mut element = Element::new(
            self.id,
            dst,
            Draw::effect(&rounded_rect::SHADER, &params, unit_space()),
        );
        element.alpha = self.alpha;
        if opaque {
            element.opaque = uncut_region(dst.to_f64(), radii, [0.0; 4]);
        }
        if self.hollow.is_some() {
            element.hole = inset_hole(dst, inset, inner);
        }
        element
    }
}

// Moved in all round, it is as much less round; moved along, as round.
fn inset_radii(radii: Radii, inset: [f64; 4]) -> Radii {
    Radii {
        top_left: (radii.top_left - inset[0].min(inset[1]).max(0.0)).max(0.0),
        top_right: (radii.top_right - inset[2].min(inset[1]).max(0.0)).max(0.0),
        bottom_right: (radii.bottom_right - inset[2].min(inset[3]).max(0.0)).max(0.0),
        bottom_left: (radii.bottom_left - inset[0].min(inset[3]).max(0.0)).max(0.0),
    }
}

// Clear of the inner corners, and of the pixel either side of the inner edge
// that is blended.
fn inset_hole(
    dst: Rectangle<i32, Physical>,
    inset: [f64; 4],
    inner: Radii,
) -> Option<Rectangle<i32, Physical>> {
    let round = inner.largest();
    let [left, top, right, bottom] = inset.map(|by| (by + round + 1.0).ceil() as i32);
    let (width, height) = (dst.size.w - left - right, dst.size.h - top - bottom);
    (width > 0 && height > 0).then(|| {
        Rectangle::new(
            (dst.loc.x + left, dst.loc.y + top).into(),
            (width, height).into(),
        )
    })
}

/// Coordinates from 0 to 1 across what is drawn, for a shape drawn from
/// nothing.
pub fn unit_space() -> Input<Texture> {
    Input::Space {
        src: Rectangle::from_size((1.0, 1.0).into()),
        size: Size::from((1, 1)),
    }
}

#[cfg(test)]
mod tests;
