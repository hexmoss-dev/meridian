//! Leaf canvas nodes lowered to scene elements: rectangles, images, shadows,
//! glass panes, and group look parameters.

use meridian_canvas::{
    Contrast as CanvasContrast, Filter, Glass, Group, Image, Rect, Rectangle as Filled, Rim, Shadow,
};
use meridian_vulkan::Texture;

use super::{
    GlassPane, Painting, REACH, Spot,
    layer::{self, Cast, Look},
    model::Resources,
    premultiplied,
    transform::Placing,
};
use crate::{
    OutputElement,
    geometry::{Buffer, Logical, Physical, Point, Rectangle},
    glass::{Contrast, Placed},
    gpu::programs::{blocks, box_shadow},
    rounded::{RoundedRect, shaped, unit_space},
    scene::{Draw, Element, Id, Input, Sampled},
};

fn placed_glass_bounds(
    logical: Rectangle<f64, Logical>,
    exact: Rectangle<f64, Physical>,
    corners: crate::rounded::Radii,
    spot: Spot,
    snap_frosted: bool,
) -> (Rectangle<f64, Physical>, [f64; 4]) {
    if !snap_frosted {
        let radii = corners.scaled(spot.scale.x);
        return (
            exact,
            [
                radii.top_left,
                radii.top_right,
                radii.bottom_right,
                radii.bottom_left,
            ],
        );
    }
    // Align frosted glass panes to the same integer physical bounds as
    // sibling fills and rims so fractional display scales never drift.
    let factor = spot.scale.x.min(spot.scale.y);
    let snapped = rectangle_logical(logical, spot);
    let dst = snapped.to_physical_precise_round(spot.scale);
    let logical_half = snapped.size.w.min(snapped.size.h) / 2.0;
    let physical_half = f64::from(dst.size.w.min(dst.size.h)) / 2.0;
    let scale_radius = |r: f64| {
        if r > 0.0 && logical_half > 0.0 && r >= logical_half - 0.01 {
            physical_half
        } else {
            r * factor
        }
    };
    (
        dst.to_f64(),
        [
            scale_radius(corners.top_left),
            scale_radius(corners.top_right),
            scale_radius(corners.bottom_right),
            scale_radius(corners.bottom_left),
        ],
    )
}

const fn canvas_contrast(contrast: CanvasContrast) -> Contrast {
    match contrast {
        CanvasContrast::None => Contrast::None,
        CanvasContrast::Dark => Contrast::Dark,
        CanvasContrast::Light => Contrast::Light,
        CanvasContrast::Adaptive => Contrast::Adaptive,
        CanvasContrast::Clear => Contrast::Clear,
        CanvasContrast::AdaptiveDark => Contrast::AdaptiveDark,
    }
}

pub(super) fn pane(
    id: Id,
    glass: &Glass,
    placing: Placing,
    spot: Spot,
    snap: bool,
) -> Option<GlassPane> {
    let logical = placing.rect(glass.rect);
    let exact = spot.exact(logical);
    if exact.size.w <= 0.0 || exact.size.h <= 0.0 || glass.opacity <= 0.0 {
        return None;
    }
    let corners = placing.radii(glass.radii);
    let (rect, radii) = placed_glass_bounds(logical, exact, corners, spot, glass.frost > 0 && snap);
    if rect.size.w <= 0.0 || rect.size.h <= 0.0 {
        return None;
    }
    Some(GlassPane {
        id,
        shape: crate::glass::Shape {
            rect: logical.to_i32_round(),
            radii: [
                corners.top_left,
                corners.top_right,
                corners.bottom_right,
                corners.bottom_left,
            ]
            .map(|radius| radius.round() as i32),
            opacity: glass.opacity,
        },
        placed: Placed {
            rect,
            radii,
            opacity: glass.opacity,
            fade: f64::from(glass.fade) * placing.scale.1 * spot.scale.y,
            scale: placing.scale.0.min(placing.scale.1) * spot.scale.x,
            at_edge: glass.at_edge,
        },
        contrast: canvas_contrast(glass.contrast),
        frost: u32::from(glass.frost),
        behind_window: glass.behind_window,
        clip: None,
        skip_below: 0,
        room: None,
    })
}

pub(super) fn look(
    group: &Group,
    placed: Placing,
    spot: Spot,
    painting: Painting<'_>,
    fade: [f32; 4],
) -> Look {
    let pixels = (placed.scale.0 * spot.scale.x, placed.scale.1 * spot.scale.y);
    let output_scale = spot.scale.x.max(spot.scale.y);
    let max_blur =
        (f64::from(meridian_canvas::limits::BLUR) * output_scale).min(layer::MAX_BLUR_DEVIATION);
    let max_offset = f64::from(meridian_canvas::limits::COORDINATE) * output_scale;
    let filter = group.filter.unwrap_or(Filter {
        blur: 0.0,
        brightness: 1.0,
        saturation: 1.0,
    });
    Look {
        clip: group
            .clip
            .filter(|clip| {
                clip.radii.iter().any(|&radius| radius > 0.0)
                    || fade.iter().any(|&width| width > 0.0)
            })
            .map(|clip| {
                (
                    spot.exact(placed.rect(clip.rect)),
                    placed.radii(clip.radii).scaled(spot.scale.x),
                )
            }),
        blur: (
            (f64::from(filter.blur) * pixels.0).min(max_blur),
            (f64::from(filter.blur) * pixels.1).min(max_blur),
        ),
        brightness: filter.brightness,
        saturation: filter.saturation,
        shadows: group
            .shadows
            .iter()
            .filter(|shadow| shadow.color[3] > 0.0)
            .map(|shadow| Cast {
                offset: (
                    (f64::from(shadow.offset.x) * pixels.0).clamp(-max_offset, max_offset),
                    (f64::from(shadow.offset.y) * pixels.1).clamp(-max_offset, max_offset),
                ),
                // A drop shadow's blur is twice its deviation, as CSS's.
                deviation: (
                    (f64::from(shadow.blur) / 2.0 * pixels.0).min(max_blur),
                    (f64::from(shadow.blur) / 2.0 * pixels.1).min(max_blur),
                ),
                color: premultiplied(shadow.color, painting),
            })
            .collect(),
        fade,
        opacity: group.opacity,
    }
}

fn rectangle_logical(
    area: Rectangle<f64, crate::geometry::Logical>,
    spot: Spot,
) -> Rectangle<f64, crate::geometry::Logical> {
    let exact = spot.exact(area);
    let fractional = exact.loc.x.fract() != 0.0 || exact.loc.y.fract() != 0.0;
    if !fractional || exact.size.w <= 2.0 || exact.size.h <= 2.0 {
        return spot.logical(area);
    }
    // Round left/right and top/bottom edges independently when translating
    // unsnapped so left-edge quantization does not wobble the opposite edge.
    let dst = spot.physical(area);
    Rectangle::new(
        Point::from((
            f64::from(dst.loc.x) / spot.scale.x,
            f64::from(dst.loc.y) / spot.scale.y,
        )),
        (
            f64::from(dst.size.w) / spot.scale.x,
            f64::from(dst.size.h) / spot.scale.y,
        )
            .into(),
    )
}

pub(super) fn rectangle(
    drawn: &mut Vec<OutputElement>,
    [fill_id, border_id]: [Id; 2],
    filled: &Filled,
    placing: Placing,
    spot: Spot,
    painting: Painting<'_>,
) {
    let area = placing.rect(filled.rect);
    if area.size.w <= 0.0 || area.size.h <= 0.0 {
        return;
    }
    let radii = placing.radii(filled.radii);
    let logical = rectangle_logical(area, spot);
    let bottom = filled.bottom.unwrap_or(filled.color);
    if filled.color[3] > 0.0 || bottom[3] > 0.0 {
        let color = premultiplied(filled.color, painting);
        let bottom = premultiplied(bottom, painting);
        let element = RoundedRect::new(fill_id, logical, color, radii, 1.0)
            .shaded_to(bottom)
            .element(spot.scale);
        drawn.push(element);
    }
    if let Some(border) = filled
        .border
        .filter(|border| border.width > 0.0 && border.color[3] > 0.0)
    {
        let width = f64::from(border.width) * placing.scale.0.min(placing.scale.1);
        let color = premultiplied(border.color, painting);
        drawn.push(
            RoundedRect::new(border_id, logical, color, radii, 1.0)
                .hollowed([width; 4])
                .element(spot.scale),
        );
    }
}

pub(super) fn rim(
    id: Id,
    rim: &Rim,
    placing: Placing,
    spot: Spot,
    painting: Painting<'_>,
) -> Option<OutputElement> {
    let area = placing.rect(rim.rect);
    if area.size.w <= 0.0 || area.size.h <= 0.0 {
        return None;
    }
    let bottom = rim.bottom.unwrap_or(rim.color);
    if rim.color[3] <= 0.0 && bottom[3] <= 0.0 {
        return None;
    }
    let radii = placing.radii(rim.radii);
    let logical = rectangle_logical(area, spot);
    let color = premultiplied(rim.color, painting);
    let bottom = premultiplied(bottom, painting);
    let width = placing.scale.0.min(placing.scale.1);
    if rim.outer {
        let factor = spot.scale.x.min(spot.scale.y).max(f64::EPSILON);
        let px = 1.0 / factor;
        let tucked = px.min(logical.size.w * 0.25).min(logical.size.h * 0.25);
        return Some(
            RoundedRect::new(id, logical, color, radii, 1.0)
                .shaded_to(bottom)
                .outlined_hairline(width, tucked)
                .element(spot.scale),
        );
    }
    Some(
        RoundedRect::new(id, logical, color, radii, 1.0)
            .shaded_to(bottom)
            .hollowed([width; 4])
            .element(spot.scale),
    )
}

pub(super) fn picture(
    resources: &Resources,
    id: Id,
    image: &Image,
    placing: Placing,
    spot: Spot,
) -> Option<OutputElement> {
    let picture = resources.image(image.image).cloned()?;
    let area = placing.rect(image.rect);
    let geometry = spot.physical(area);
    if geometry.is_empty() {
        return None;
    }
    let (width, height) = picture.texture.size();
    let src = image.source.map_or_else(
        || Rectangle::<f64, Buffer>::from_size((f64::from(width), f64::from(height)).into()),
        |source| {
            Rectangle::new(
                (f64::from(source.x), f64::from(source.y)).into(),
                (f64::from(source.width), f64::from(source.height)).into(),
            )
        },
    );
    let sampled: Sampled<Texture> = Sampled {
        image: picture.texture.clone(),
        src,
        transform: crate::geometry::Transform::of_wire(u32::from(image.transform.wire())),
        content: picture.content,
    };
    let opaque_texture = !picture.texture.format().alpha;
    let (draw, opaque) = if image.blocks > 0 {
        let params = blocks::Params {
            size: [width as f32, height as f32],
            origin: [src.loc.x as f32, src.loc.y as f32],
            block: f32::from(image.blocks),
        };
        (
            Draw::effect(&blocks::SHADER, &params, Input::Texture(sampled)),
            Vec::new(),
        )
    } else {
        let radii = placing.radii(image.radii).scaled(spot.scale.x);
        let shape = spot.exact(area);
        let opaque = if opaque_texture {
            if radii.is_square() {
                vec![geometry]
            } else {
                crate::rounded::uncut_region(shape, radii, [0.0; 4])
                    .into_iter()
                    .filter_map(|rect| rect.intersection(geometry))
                    .collect()
            }
        } else {
            Vec::new()
        };
        (
            shaped(sampled, geometry, Some((shape, radii)), None),
            opaque,
        )
    };
    let mut element = Element::new(id, geometry, draw);
    element.opaque = opaque;
    element.held = picture.held;
    Some(element)
}

fn spread_radius(radius: f32, grow: f32) -> f32 {
    let change = grow.abs();
    let by = if radius < change {
        grow * (1.0 + (radius / change - 1.0).powi(3))
    } else {
        grow
    };
    (radius + by).max(0.0)
}

fn from(rect: Rectangle<f64, Physical>, origin: Point<i32, Physical>) -> ([f32; 2], [f32; 2]) {
    (
        [
            (rect.loc.x - f64::from(origin.x)) as f32,
            (rect.loc.y - f64::from(origin.y)) as f32,
        ],
        [rect.size.w as f32, rect.size.h as f32],
    )
}

fn inside(
    rect: Rectangle<f64, Physical>,
    radius: f64,
    margin: f64,
) -> Option<Rectangle<i32, Physical>> {
    let by = radius + margin;
    let start = Point::<f64, Physical>::from((rect.loc.x + by, rect.loc.y + by)).to_i32_ceil();
    let end = Point::<f64, Physical>::from((
        rect.loc.x + rect.size.w - by,
        rect.loc.y + rect.size.h - by,
    ))
    .to_i32_floor();
    (end.x > start.x && end.y > start.y).then(|| Rectangle::from_extremities(start, end))
}

pub(super) fn cast(
    id: Id,
    shadow: &Shadow,
    placing: Placing,
    spot: Spot,
    painting: Painting<'_>,
) -> Option<OutputElement> {
    if shadow.color[3] <= 0.0 {
        return None;
    }
    let grow = if shadow.inset {
        -shadow.spread
    } else {
        shadow.spread
    };
    let rect = shadow.rect;
    let cast = Rect {
        x: rect.x - grow + shadow.offset.x,
        y: rect.y - grow + shadow.offset.y,
        width: (rect.width + 2.0 * grow).max(0.0),
        height: (rect.height + 2.0 * grow).max(0.0),
    };
    let shape = spot.exact(placing.rect(rect));
    if shape.size.w <= 0.0 || shape.size.h <= 0.0 {
        return None;
    }
    let to_pixels = spot.scale.x;
    let shape_radii = placing.radii(shadow.radii).scaled(to_pixels);
    let cast_radii = placing
        .radii(shadow.radii.map(|radius| spread_radius(radius, grow)))
        .scaled(to_pixels);
    let cast = spot.exact(placing.rect(cast));
    // A blur radius is twice the deviation, as CSS's; a pixel's own width
    // blurs as a deviation of the square root of a twelfth would.
    let deviation = |scale: f64, spot: f64| {
        let pixels = f64::from(shadow.blur) / 2.0 * scale * spot;
        (pixels * pixels + 1.0 / 12.0).sqrt()
    };
    let deviation = (
        deviation(placing.scale.0, spot.scale.x),
        deviation(placing.scale.1, spot.scale.y),
    );
    let (geometry, hole) = if shadow.inset {
        let reach = REACH * deviation.0.max(deviation.1);
        (shape.to_i32_up(), inside(cast, cast_radii.largest(), reach))
    } else {
        if cast.size.w <= 0.0 || cast.size.h <= 0.0 {
            return None;
        }
        let reach = Rectangle::<f64, Physical>::new(
            (
                cast.loc.x - REACH * deviation.0,
                cast.loc.y - REACH * deviation.1,
            )
                .into(),
            (
                cast.size.w + 2.0 * REACH * deviation.0,
                cast.size.h + 2.0 * REACH * deviation.1,
            )
                .into(),
        );
        (reach.to_i32_up(), inside(shape, shape_radii.largest(), 1.0))
    };
    let (shape_origin, shape_size) = from(shape, geometry.loc);
    let (cast_origin, cast_size) = from(cast, geometry.loc);
    let params = box_shadow::Params {
        color: premultiplied(shadow.color, painting),
        area: [geometry.size.w as f32, geometry.size.h as f32],
        shape_origin,
        shape_size,
        shape_radii: shape_radii.params(),
        cast_origin,
        cast_size,
        cast_radii: cast_radii.params(),
        deviation: [deviation.0 as f32, deviation.1 as f32],
        inset: f32::from(u8::from(shadow.inset)),
    };
    let mut element = Element::new(
        id,
        geometry,
        Draw::effect(&box_shadow::SHADER, &params, unit_space()),
    );
    element.hole = hole.and_then(|hole| hole.intersection(geometry));
    Some(element)
}

#[cfg(test)]
mod tests;
