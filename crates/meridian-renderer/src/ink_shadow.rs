//! Subtle single-pass foreground legibility shadows for text and monochrome
//! symbolic icons rendered over neutral translucent adaptive glass.

use meridian_vulkan::Texture;

use crate::{
    OutputElement,
    geometry::{Physical, Rectangle, Transform},
    gpu::programs::{glyphs_shadow, palette, palette_shadow, symbolic, symbolic_shadow},
    scene::{Draw, Element, Id, Input, Sampled},
    target::Target,
    text::{PAGE, Placed, RUN, drawn as plain_text, piece},
};

/// Minimum fill alpha of a rectangle drawn over adaptive glass that shields
/// foreground text and icons inside it from needing a legibility shadow.
pub(crate) const MIN_OPAQUE_COVER_ALPHA: f32 = 0.75;

const DARK_SHADOW_ALPHA: f32 = 0.58;
const DARK_SHADOW_OFFSET_Y: f32 = 0.65;
const DARK_SHADOW_RADIUS: f32 = 1.35;
const LIGHT_LIFT_ALPHA: f32 = 0.54;
const LIGHT_LIFT_RADIUS: f32 = 1.15;

/// Parameters for a single-pass legibility shadow behind text or monochrome
/// symbolic icons rendered over translucent adaptive glass.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InkShadow {
    /// Premultiplied shadow color in the target's color space.
    pub color: [f32; 4],
    /// Offset in output pixels from the foreground ink to its shadow.
    pub offset: [f32; 2],
    /// 9-tap Gaussian sample radius in output pixels.
    pub radius: f32,
}

impl InkShadow {
    /// Computes a legibility shadow tuned to `straight_srgb` ink at output
    /// `scale` in `target`'s color space: light ink gets a soft dark drop
    /// shadow, dark ink gets a crisp light lift, and mid-crossfade or
    /// transparent ink returns `None`.
    #[must_use]
    pub fn for_ink(straight_srgb: [f32; 4], scale: f64, target: &Target) -> Option<Self> {
        let opacity = straight_srgb[3].clamp(0.0, 1.0);
        if opacity <= 1e-3 {
            return None;
        }
        let px = scale.max(1.0) as f32;
        let luma = 0.2126 * straight_srgb[0].clamp(0.0, 1.0)
            + 0.7152 * straight_srgb[1].clamp(0.0, 1.0)
            + 0.0722 * straight_srgb[2].clamp(0.0, 1.0);
        let dark = smoothstep(0.50, 0.68, luma);
        let light = smoothstep(0.50, 0.32, luma);
        if dark >= light && dark > 1e-3 {
            let alpha = DARK_SHADOW_ALPHA * dark * opacity;
            return Some(Self {
                color: target.color([0.0, 0.0, 0.0, alpha]),
                offset: [0.0, DARK_SHADOW_OFFSET_Y * px],
                radius: DARK_SHADOW_RADIUS * px,
            });
        }
        if light > 1e-3 {
            let v = LIGHT_LIFT_ALPHA * light * opacity;
            return Some(Self {
                color: target.color([v, v, v, v]),
                offset: [0.0, 0.0],
                radius: LIGHT_LIFT_RADIUS * px,
            });
        }
        None
    }

    /// Extra pixels `[left, top, right, bottom]` required around the
    /// foreground bounding box so the shadow never clips.
    #[must_use]
    pub fn margins(self) -> [i32; 4] {
        let r = self.radius.max(0.0);
        [
            (r - self.offset[0]).max(0.0).ceil() as i32,
            (r - self.offset[1]).max(0.0).ceil() as i32,
            (r + self.offset[0]).max(0.0).ceil() as i32,
            (r + self.offset[1]).max(0.0).ceil() as i32,
        ]
    }

    /// Expands `rect` by [`Self::margins`] and returns `(expanded, inner_rect)`
    /// where `inner_rect` locates `rect` inside `expanded`.
    #[must_use]
    pub fn expand(self, rect: Rectangle<i32, Physical>) -> (Rectangle<i32, Physical>, [f32; 4]) {
        let [left, top, right, bottom] = self.margins();
        let expanded = Rectangle::new(
            (rect.loc.x - left, rect.loc.y - top).into(),
            (rect.size.w + left + right, rect.size.h + top + bottom).into(),
        );
        let inner = [
            left as f32,
            top as f32,
            rect.size.w as f32,
            rect.size.h as f32,
        ];
        (expanded, inner)
    }
}

/// Emits text glyph runs with an optional single-pass legibility shadow.
/// Color glyphs (emoji) are always emitted without a shadow.
pub fn drawn_text(
    placed: &[Placed],
    color: [f32; 4],
    shadow: Option<InkShadow>,
    pieces: &mut Vec<Id>,
    elements: &mut Vec<OutputElement>,
) -> usize {
    let Some(shadow) = shadow else {
        return plain_text(placed, color, pieces, elements);
    };
    let first = elements.len();
    let covered: Vec<&Placed> = placed.iter().filter(|glyph| !glyph.color).collect();
    elements.extend(
        covered
            .chunk_by(|one, other| one.page.same(&other.page))
            .flat_map(|page| page.chunks(RUN))
            .enumerate()
            .map(|(at, glyphs)| shadowed_glyph_run(piece(pieces, at), glyphs, color, shadow)),
    );
    if color[3] > 0.0 {
        for glyph in placed.iter().filter(|glyph| glyph.color) {
            let id = piece(pieces, elements.len() - first);
            let sampled = Sampled {
                image: glyph.page.clone(),
                src: Rectangle::new(
                    (f64::from(glyph.source.x), f64::from(glyph.source.y)).into(),
                    (f64::from(glyph.place.size.w), f64::from(glyph.place.size.h)).into(),
                ),
                transform: Transform::Normal,
                content: None,
            };
            elements.push(Element::new(id, glyph.place, Draw::Texture(sampled)));
        }
    }
    elements.len() - first
}

fn shadowed_glyph_run(
    id: Id,
    glyphs: &[&Placed],
    color: [f32; 4],
    shadow: InkShadow,
) -> OutputElement {
    let tight = glyphs
        .iter()
        .map(|glyph| glyph.place)
        .reduce(Rectangle::merge)
        .unwrap_or_default();
    let (geometry, _) = shadow.expand(tight);
    let mut places = [[0.0; 4]; RUN];
    let mut sources = [[0.0; 4]; RUN];
    for ((place, source), glyph) in places.iter_mut().zip(&mut sources).zip(glyphs) {
        let from = glyph.place.loc - geometry.loc;
        *place = [
            from.x as f32,
            from.y as f32,
            glyph.place.size.w as f32,
            glyph.place.size.h as f32,
        ];
        *source = [glyph.source.x as f32, glyph.source.y as f32, 0.0, 0.0];
    }
    let params = glyphs_shadow::Params {
        color,
        area: [geometry.size.w as f32, geometry.size.h as f32],
        page: [PAGE as f32; 2],
        count: glyphs.len() as f32,
        places,
        sources,
        shadow_color: shadow.color,
        shadow_offset: shadow.offset,
        shadow_radius: shadow.radius,
    };
    let sampled = Sampled {
        image: glyphs[0].page.clone(),
        src: Rectangle::from_size((f64::from(PAGE), f64::from(PAGE)).into()),
        transform: Transform::Normal,
        content: None,
    };
    Element::new(
        id,
        geometry,
        Draw::effect(&glyphs_shadow::SHADER, &params, Input::Texture(sampled)),
    )
}

/// Emits a palette-colored symbolic icon with an optional single-pass
/// legibility shadow.
#[must_use]
pub fn palette_icon(
    id: Id,
    geometry: Rectangle<i32, Physical>,
    sampled: Sampled<Texture>,
    [foreground, success, warning, error]: [[f32; 4]; 4],
    shadow: Option<InkShadow>,
) -> OutputElement {
    let Some(shadow) = shadow else {
        let params = palette::Params {
            foreground,
            success,
            warning,
            error,
        };
        return Element::new(
            id,
            geometry,
            Draw::effect(&palette::SHADER, &params, Input::Texture(sampled)),
        );
    };
    let (expanded, icon_rect) = shadow.expand(geometry);
    let params = palette_shadow::Params {
        foreground,
        success,
        warning,
        error,
        area: [expanded.size.w as f32, expanded.size.h as f32],
        icon_rect,
        shadow_color: shadow.color,
        shadow_offset: shadow.offset,
        shadow_radius: shadow.radius,
    };
    Element::new(
        id,
        expanded,
        Draw::effect(&palette_shadow::SHADER, &params, Input::Texture(sampled)),
    )
}

/// Emits a single-color symbolic icon with an optional single-pass legibility
/// shadow.
#[must_use]
pub fn symbolic_icon(
    id: Id,
    geometry: Rectangle<i32, Physical>,
    sampled: Sampled<Texture>,
    color: [f32; 4],
    shadow: Option<InkShadow>,
) -> OutputElement {
    let Some(shadow) = shadow else {
        let params = symbolic::Params { color };
        return Element::new(
            id,
            geometry,
            Draw::effect(&symbolic::SHADER, &params, Input::Texture(sampled)),
        );
    };
    let (expanded, icon_rect) = shadow.expand(geometry);
    let params = symbolic_shadow::Params {
        color,
        area: [expanded.size.w as f32, expanded.size.h as f32],
        icon_rect,
        shadow_color: shadow.color,
        shadow_offset: shadow.offset,
        shadow_radius: shadow.radius,
    };
    Element::new(
        id,
        expanded,
        Draw::effect(&symbolic_shadow::SHADER, &params, Input::Texture(sampled)),
    )
}

/// Tracks painted adaptive-glass regions and later opaque covers in paint order
/// so text and symbolic icons drawn over translucent adaptive glass receive
/// legibility shadows while opaque surfaces and solid controls stay unshadowed.
#[derive(Debug, Default)]
pub(crate) struct GlassCoverage {
    layers: Vec<(Rectangle<i32, Physical>, bool)>,
    has_glass: bool,
}

impl GlassCoverage {
    pub(crate) fn has_glass(&self) -> bool {
        self.has_glass
    }

    pub(crate) fn push_adaptive_glass(&mut self, rect: Rectangle<i32, Physical>) {
        if rect.is_empty() {
            return;
        }
        self.layers.push((rect, true));
        self.has_glass = true;
    }

    pub(crate) fn push_opaque_cover(&mut self, rect: Rectangle<i32, Physical>) {
        if !self.has_glass || rect.is_empty() {
            return;
        }
        self.layers.push((rect, false));
    }

    pub(crate) fn over_glass(&self, rect: Rectangle<i32, Physical>) -> bool {
        if !self.has_glass || rect.is_empty() {
            return false;
        }
        for &(layer, is_glass) in self.layers.iter().rev() {
            if !is_glass && layer.contains_rect(rect) {
                return false;
            }
            if is_glass && layer.overlaps(rect) {
                return true;
            }
        }
        false
    }
}

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[cfg(test)]
mod tests;
