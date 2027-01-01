//! Shared glass pane clustering, uniform-solid backdrop detection, and band
//! layer classification helpers.

use crate::{
    OutputElement,
    geometry::{Physical, Rectangle},
    gpu::programs::{box_shadow, rounded_rect, rounded_texture},
    rounded::uniform_rounded_fill,
    scene::Draw,
};

/// Slack around a sibling glass pane's extent for anti-aliased strokes,
/// borders, or icon glyphs painted over it.
pub const SIBLING_GLYPH_SLACK: i32 = 2;
/// Upper physical thickness for a 1 logical px header divider up to 4x scale.
pub const BAND_HAIRLINE_MAX_PX: i32 = 4;
/// Maximum compatible panes considered in one pairwise coalescing group.
pub const MAX_CLUSTER_CANDIDATES: usize = 64;
/// Maximum element span scanned between the topmost and bottommost pane in a
/// coalesced cluster.
pub const MAX_CLUSTER_ELEMENT_SPAN: usize = 512;
/// Maximum uniform translucent layers composited over an opaque cover in the
/// 1x1 solid backdrop fast path.
pub const MAX_SOLID_LAYERS: usize = 8;

/// Pixel count of `area` as a 64-bit integer to avoid 32-bit overflow.
pub fn pixels(area: Rectangle<i32, Physical>) -> i64 {
    i64::from(area.size.w) * i64::from(area.size.h)
}

/// Premultiplied color of `element` when it uniformly fills `needed` with no
/// rotation, clipping gap, corner cutout, or hole overlapping `needed`.
pub fn uniform_element_fill(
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
    let (color, is_square) = uniform_rounded_fill(&element.draw)?;
    let covers = is_square
        || element
            .opaque
            .iter()
            .any(|opaque| opaque.contains_rect(needed));
    covers.then_some(color.map(|c| c * element.alpha))
}

/// Porter-Duff source-over composition for premultiplied RGBA colors.
pub fn composite_over(top: [f32; 4], bottom: [f32; 4]) -> [f32; 4] {
    let inv = (1.0 - top[3]).max(0.0);
    [
        top[0] + bottom[0] * inv,
        top[1] + bottom[1] * inv,
        top[2] + bottom[2] * inv,
        top[3] + bottom[3] * inv,
    ]
}

/// Single premultiplied color covering `needed` when every overlapping element
/// in `below` (down to an opaque cover or opaque `clear`) is a uniform fill.
pub fn uniform_solid_below(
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

/// Whether merging two backdrop rectangles avoids excessive wasted blur area.
pub fn efficient_merge(a: Rectangle<i32, Physical>, b: Rectangle<i32, Physical>) -> bool {
    let merged = a.merge(b);
    let merged_px = pixels(merged);
    let separate_px = pixels(a) + pixels(b);
    if merged_px <= separate_px * 2 {
        return true;
    }
    let max_h = a.size.h.max(b.size.h);
    i64::from(merged.size.h) * 20 <= i64::from(max_h) * 27 && merged_px * 10 <= separate_px * 22
}

/// Whether `element` is a translucent solid or rounded-rect wash over a
/// backdrop band.
pub fn is_translucent_band_fill(element: &OutputElement) -> bool {
    if !element.opaque.is_empty() {
        return false;
    }
    match &element.draw {
        Draw::Solid(color) => color[3] * element.alpha < 1.0,
        Draw::Effect { shader, .. } => shader.name == rounded_rect::SHADER.name,
        Draw::Texture(_) => false,
    }
}

/// Whether `element` is a non-opaque texture or rounded-texture layer sliced
/// from a backdrop band (such as rounded window corner pictures).
pub fn is_pictured_band_layer(element: &OutputElement) -> bool {
    if !element.opaque.is_empty() {
        return false;
    }
    match &element.draw {
        Draw::Texture(_) => true,
        Draw::Effect { shader, .. } => shader.name == rounded_texture::SHADER.name,
        Draw::Solid(_) => false,
    }
}

/// Whether `element` at `element_index` is part of an unbroken run of box
/// shadows directly above one of the cluster's `member_indices`.
pub fn is_member_shadow(
    element_index: usize,
    element: &OutputElement,
    elements: &[OutputElement],
    mut member_indices: impl Iterator<Item = usize>,
) -> bool {
    if !is_box_shadow(element) {
        return false;
    }
    member_indices.any(|member_index| {
        element_index < member_index
            && elements[element_index..member_index]
                .iter()
                .all(is_box_shadow)
    })
}

fn is_box_shadow(element: &OutputElement) -> bool {
    matches!(
        &element.draw,
        Draw::Effect { shader, .. } if shader.name == box_shadow::SHADER.name
    )
}

fn band_edge_flags(area: Rectangle<i32, Physical>, visible: Rectangle<i32, Physical>) -> [bool; 4] {
    let slack = SIBLING_GLYPH_SLACK;
    [
        area.loc.y <= visible.loc.y + slack,
        area.loc.x + area.size.w >= visible.loc.x + visible.size.w - slack,
        area.loc.y + area.size.h >= visible.loc.y + visible.size.h - slack,
        area.loc.x <= visible.loc.x + slack,
    ]
}

/// Whether `area` is a cut strip, hairline divider, or corner piece belonging
/// to a backdrop band whose visible bounds are `visible`.
pub fn is_cut_band_slice(
    area: Rectangle<i32, Physical>,
    visible: Rectangle<i32, Physical>,
    translucent_fill: bool,
    hits_foreground: impl FnOnce() -> bool,
) -> bool {
    let slack = SIBLING_GLYPH_SLACK;
    if !super::grown(visible, slack).contains_rect(area) {
        return false;
    }
    let [top, right, bottom, left] = band_edge_flags(area, visible);
    let full_width = area.size.w >= visible.size.w - slack;
    let full_height = area.size.h >= visible.size.h - slack;
    if full_width && full_height {
        return true;
    }
    if translucent_fill {
        return is_translucent_band_slice(
            area,
            visible,
            [top, right, bottom, left],
            full_width,
            hits_foreground,
        );
    }
    // Rounded window corner pictures cut from the band touch one horizontal
    // and one vertical edge of the band's visible rectangle.
    (top || bottom) && (left || right)
}

fn is_translucent_band_slice(
    area: Rectangle<i32, Physical>,
    visible: Rectangle<i32, Physical>,
    [top, right, bottom, left]: [bool; 4],
    full_width: bool,
    hits_foreground: impl FnOnce() -> bool,
) -> bool {
    if full_width {
        return true;
    }
    let left_inset = area.loc.x - visible.loc.x;
    let right_inset = (visible.loc.x + visible.size.w) - (area.loc.x + area.size.w);
    if (top || bottom) && (left || right || (left_inset - right_inset).abs() <= SIBLING_GLYPH_SLACK)
    {
        return true;
    }
    let hairline = area.size.h <= BAND_HAIRLINE_MAX_PX || area.size.w <= BAND_HAIRLINE_MAX_PX;
    hairline && !hits_foreground()
}

#[cfg(test)]
mod tests;
