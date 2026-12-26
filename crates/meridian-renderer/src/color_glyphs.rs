//! Color glyphs, as emoji are: a glyph's paint from its font's COLR table
//! worked out in its pixels, as fills of brushes cut to clips and layers
//! merged down by composite modes, for the GPU to draw.

mod batch;

use skrifa::{
    GlyphId, MetadataProvider,
    color::{Brush as FontBrush, ColorPainter, ColorStop, CompositeMode, Extend, Transform},
    instance::{LocationRef, Size as Ppem},
    outline::{DrawSettings, OutlinePen},
    raw::{TableProvider, types::BoundingBox},
};

#[cfg(test)]
use super::raster::Rasterizer;
use super::raster::{Outline, Rule, extent};
use crate::{
    face::Face,
    geometry::{Physical, Rectangle},
};
#[cfg(test)]
use crate::{geometry::Point, gpu};

pub(super) use self::batch::drawn_into;
pub use self::batch::{Job, draw};

/// The most clips one fill or merge is cut to in one draw; more are taken
/// in layers of their own.
pub const MAX_CLIPS: usize = 4;
/// The most stops a brush's color line has, as the fill shader holds.
pub const MAX_STOPS: usize = 32;
/// Bounds a single color glyph side to one atlas page (4 MiB ABGR8888) so
/// untrusted fonts cannot exhaust CPU or GPU memory.
pub(super) const LARGEST: i32 = 1024;
/// Clear pixels round each glyph, so that none is sampled from beside
/// another.
pub(super) const PADDING: i32 = 1;
const FOREGROUND: u16 = 0xffff;

/// Points from where they are described to where they are drawn: across
/// is `xx x + xy y + dx`, down `yx x + yy y + dy`.
pub type Affine = Transform;

/// What a brush paints, in the space it is described in.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    Solid,
    Linear {
        from: [f32; 2],
        to: [f32; 2],
    },
    /// Between two circles, the color line running from the first to the
    /// second.
    Radial {
        from: [f32; 2],
        from_radius: f32,
        to: [f32; 2],
        to_radius: f32,
    },
    /// Round a center, clockwise in degrees, as skrifa gives it.
    Sweep {
        center: [f32; 2],
        start: f32,
        end: f32,
    },
}

/// A color line, or one color, over the space a brush is described in.
#[derive(Debug, Clone, PartialEq)]
pub struct Brush {
    pub kind: Kind,
    /// Offsets from 0 to 1, each with its color premultiplied; one stop
    /// for a solid brush.
    pub stops: Vec<(f32, [f32; 4])>,
    pub extend: Extend,
    /// From the glyph's pixels to the brush's space.
    pub inverse: Affine,
}

/// A clip: an outline in the glyph's pixels, from its top left, the
/// pixels it reaches, and which of them it covers.
#[derive(Debug, Clone, PartialEq)]
pub struct Clip {
    pub lines: Vec<[f32; 4]>,
    pub extent: Rectangle<i32, Physical>,
    pub rule: Rule,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    /// What the clips all cover, painted with the brush over what is there.
    Fill { clips: Vec<usize>, brush: Brush },
    /// What is in it, drawn on its own, merged down over what is there by
    /// the mode, as far as the clips cover; `opacity` of it, merged over
    /// what is there.
    Layer {
        mode: CompositeMode,
        clips: Vec<usize>,
        items: Vec<Item>,
        opacity: f32,
    },
}

/// A color glyph worked out in its pixels.
#[derive(Debug, Clone, PartialEq)]
pub struct Painted {
    /// The pixels it takes from the one its pen is at, padding included.
    pub bounds: Rectangle<i32, Physical>,
    pub clips: Vec<Clip>,
    pub items: Vec<Item>,
    /// Whether it is painted in the color of its text, anywhere.
    pub foreground: bool,
}

/// How a color glyph is drawn: at `ppem` pixels to the em, stretched
/// across by `stretch` and moved `shift` of a pixel right; in `foreground`
/// where it takes the color of its text, straight sRGB.
#[derive(Debug, Clone, Copy)]
pub struct Drawing {
    pub ppem: f32,
    pub stretch: f32,
    pub shift: f32,
    pub foreground: [f32; 4],
}

/// Whether `face` has a color glyph `glyph`.
pub fn colored(face: &Face, glyph: u32) -> bool {
    face.font()
        .color_glyphs()
        .get(GlyphId::new(glyph))
        .is_some()
}

/// The color glyph `glyph` of `face` worked out for `drawing`; none when
/// the face has no such glyph, it paints nothing, or its paint cannot be
/// followed.
pub fn paint(face: &Face, glyph: u32, drawing: Drawing) -> Option<Painted> {
    let font = face.font();
    let color_glyph = font.color_glyphs().get(GlyphId::new(glyph))?;
    let upem = font.head().ok()?.units_per_em();
    let scale = drawing.ppem / f32::from(upem);
    let palettes = font.color_palettes();
    let palette = palettes.get(0);
    let mut painter = Painter {
        face,
        location: face.location().into(),
        palette: palette.as_ref().map_or(&[], |palette| palette.colors()),
        foreground: drawing.foreground,
        transforms: vec![Transform {
            xx: scale * drawing.stretch,
            yx: 0.0,
            xy: 0.0,
            yy: -scale,
            dx: drawing.shift,
            dy: 0.0,
        }],
        clips: Vec::new(),
        clip_stack: Vec::new(),
        layers: vec![Frame {
            mode: CompositeMode::SrcOver,
            base: 0,
            items: Vec::new(),
        }],
        failed: false,
        foreground_used: false,
    };
    color_glyph.paint(face.location(), &mut painter).ok()?;
    if painter.failed || painter.layers.len() != 1 {
        return None;
    }
    let items = painter.layers.pop()?.items;
    let clips = painter.clips;
    let reach = items
        .iter()
        .filter_map(|item| reach(item, &clips))
        .reduce(Rectangle::merge)?;
    let max_reach = LARGEST - 2 * PADDING;
    if reach.size.w <= 0
        || reach.size.h <= 0
        || reach.size.w > max_reach
        || reach.size.h > max_reach
    {
        return None;
    }
    let bounds = Rectangle::new(
        (reach.loc.x - PADDING, reach.loc.y - PADDING).into(),
        (reach.size.w + 2 * PADDING, reach.size.h + 2 * PADDING).into(),
    );
    let (x, y) = (bounds.loc.x as f32, bounds.loc.y as f32);
    let clips = clips
        .into_iter()
        .map(|clip| Clip {
            rule: clip.rule,
            lines: clip
                .lines
                .into_iter()
                .map(|[x0, y0, x1, y1]| [x0 - x, y0 - y, x1 - x, y1 - y])
                .collect(),
            extent: Rectangle::new(
                (
                    clip.extent.loc.x - bounds.loc.x,
                    clip.extent.loc.y - bounds.loc.y,
                )
                    .into(),
                clip.extent.size,
            ),
        })
        .collect();
    let moved = Transform {
        dx: x,
        dy: y,
        ..Transform::IDENTITY
    };
    let mut items = items;
    for item in &mut items {
        place(item, moved);
    }
    Some(Painted {
        bounds,
        clips,
        items,
        foreground: painter.foreground_used,
    })
}

fn reach(item: &Item, clips: &[Clip]) -> Option<Rectangle<i32, Physical>> {
    let (cut, inner) = match item {
        Item::Fill { clips, .. } => (clips, None),
        Item::Layer {
            clips: cut, items, ..
        } => (
            cut,
            Some(
                items
                    .iter()
                    .filter_map(|item| reach(item, clips))
                    .reduce(Rectangle::merge),
            ),
        ),
    };
    let clipped = cut
        .iter()
        .map(|&at| Some(clips[at].extent))
        .reduce(|one, other| one?.intersection(other?));
    match (clipped, inner) {
        (Some(clipped), Some(inner)) => clipped?.intersection(inner?),
        (Some(clipped), None) => clipped,
        (None, Some(inner)) => inner,
        (None, None) => None,
    }
}

fn place(item: &mut Item, moved: Transform) {
    match item {
        Item::Fill { brush, .. } => brush.inverse *= moved,
        Item::Layer { items, .. } => {
            for item in items {
                place(item, moved);
            }
        }
    }
}

struct Frame {
    mode: CompositeMode,
    base: usize,
    items: Vec<Item>,
}

struct Painter<'a> {
    face: &'a Face,
    location: LocationRef<'a>,
    palette: &'a [skrifa::color::Color],
    foreground: [f32; 4],
    transforms: Vec<Transform>,
    clips: Vec<Clip>,
    clip_stack: Vec<usize>,
    layers: Vec<Frame>,
    failed: bool,
    foreground_used: bool,
}

impl Painter<'_> {
    fn transform(&self) -> Transform {
        *self.transforms.last().unwrap_or(&Transform::IDENTITY)
    }

    fn layer(&mut self) -> &mut Frame {
        self.layers
            .last_mut()
            .expect("the glyph's own layer is never popped")
    }

    fn base(&self) -> usize {
        self.layers
            .last()
            .map_or(0, |frame| frame.base)
            .min(self.clip_stack.len())
    }

    fn clips(&self) -> &[usize] {
        &self.clip_stack[self.base()..]
    }

    fn clip(&mut self, outline: Outline) {
        let lines = outline.lines();
        let extent = extent(&lines).unwrap_or_default();
        self.clips.push(Clip {
            lines,
            extent,
            rule: Rule::NonZero,
        });
        self.clip_stack.push(self.clips.len() - 1);
    }

    fn color(&mut self, palette_index: u16, alpha: f32) -> [f32; 4] {
        let [red, green, blue, own] = if palette_index == FOREGROUND {
            self.foreground_used = true;
            self.foreground
        } else if let Some(color) = self.palette.get(usize::from(palette_index)) {
            [color.red, color.green, color.blue, color.alpha]
                .map(|channel| f32::from(channel) / 255.0)
        } else {
            self.failed = true;
            [0.0; 4]
        };
        let alpha = own * alpha.clamp(0.0, 1.0);
        [red * alpha, green * alpha, blue * alpha, alpha]
    }

    fn stops(&mut self, stops: &[ColorStop]) -> Vec<(f32, [f32; 4])> {
        if stops.len() > MAX_STOPS {
            self.failed = true;
        }
        stops
            .iter()
            .take(MAX_STOPS)
            .map(|stop| (stop.offset, self.color(stop.palette_index, stop.alpha)))
            .collect()
    }
}

impl ColorPainter for Painter<'_> {
    fn push_transform(&mut self, transform: Transform) {
        let outer = self.transform();
        self.transforms.push(outer * transform);
    }

    fn pop_transform(&mut self) {
        if self.transforms.len() > 1 {
            self.transforms.pop();
        }
    }

    fn push_clip_glyph(&mut self, glyph_id: GlyphId) {
        let transform = self.transform();
        let mut pen = crate::raster::Pen::new(|x, y| transform.transform(x, y));
        let drawn = self
            .face
            .font()
            .outline_glyphs()
            .get(glyph_id)
            .map(|glyph| {
                glyph.draw(
                    DrawSettings::unhinted(Ppem::unscaled(), self.location),
                    &mut pen,
                )
            });
        if !matches!(drawn, Some(Ok(_))) {
            self.failed = true;
        }
        self.clip(pen.outline);
    }

    fn push_clip_box(&mut self, clip_box: BoundingBox<f32>) {
        let transform = self.transform();
        let mut pen = crate::raster::Pen::new(|x, y| transform.transform(x, y));
        pen.move_to(clip_box.x_min, clip_box.y_min);
        pen.line_to(clip_box.x_max, clip_box.y_min);
        pen.line_to(clip_box.x_max, clip_box.y_max);
        pen.line_to(clip_box.x_min, clip_box.y_max);
        pen.close();
        self.clip(pen.outline);
    }

    fn pop_clip(&mut self) {
        self.clip_stack.pop();
    }

    fn fill(&mut self, brush: FontBrush<'_>) {
        let transform = self.transform();
        let Some(inverse) = inverted(transform) else {
            // A paint squashed flat covers nothing.
            return;
        };
        let (kind, stops, extend) = match brush {
            FontBrush::Solid {
                palette_index,
                alpha,
            } => (
                Kind::Solid,
                vec![(0.0, self.color(palette_index, alpha))],
                Extend::Pad,
            ),
            FontBrush::LinearGradient {
                p0,
                p1,
                color_stops,
                extend,
            } => (
                Kind::Linear {
                    from: [p0.x, p0.y],
                    to: [p1.x, p1.y],
                },
                self.stops(color_stops),
                extend,
            ),
            FontBrush::RadialGradient {
                c0,
                r0,
                c1,
                r1,
                color_stops,
                extend,
            } => (
                Kind::Radial {
                    from: [c0.x, c0.y],
                    from_radius: r0,
                    to: [c1.x, c1.y],
                    to_radius: r1,
                },
                self.stops(color_stops),
                extend,
            ),
            FontBrush::SweepGradient {
                c0,
                start_angle,
                end_angle,
                color_stops,
                extend,
            } => (
                Kind::Sweep {
                    center: [c0.x, c0.y],
                    start: start_angle,
                    end: end_angle,
                },
                self.stops(color_stops),
                extend,
            ),
        };
        if stops.is_empty() {
            return;
        }
        let brush = Brush {
            kind,
            stops,
            extend,
            inverse,
        };
        let item = cut(self.clips(), |clips| Item::Fill { clips, brush });
        self.layer().items.push(item);
    }

    fn push_layer(&mut self, composite_mode: CompositeMode) {
        let base = self.clip_stack.len();
        self.layers.push(Frame {
            mode: composite_mode,
            base,
            items: Vec::new(),
        });
    }

    fn pop_layer(&mut self) {
        if self.layers.len() < 2 {
            self.failed = true;
            return;
        }
        let Some(frame) = self.layers.pop() else {
            return;
        };
        // Those in force where it began, which its own are all off by now.
        let clips = self
            .clip_stack
            .get(self.base()..frame.base)
            .unwrap_or_default();
        let item = cut(clips, |clips| Item::Layer {
            mode: frame.mode,
            clips,
            items: frame.items,
            opacity: 1.0,
        });
        self.layer().items.push(item);
    }
}

fn cut(clips: &[usize], item: impl FnOnce(Vec<usize>) -> Item) -> Item {
    let split = clips.len().saturating_sub(MAX_CLIPS);
    let mut made = item(clips[split..].to_vec());
    let mut outer = &clips[..split];
    while !outer.is_empty() {
        let at = outer.len().saturating_sub(MAX_CLIPS);
        made = Item::Layer {
            mode: CompositeMode::SrcOver,
            clips: outer[at..].to_vec(),
            items: vec![made],
            opacity: 1.0,
        };
        outer = &outer[..at];
    }
    made
}

/// The inverse of `transform`; none for one that squashes the plane flat.
pub fn inverted(transform: Transform) -> Option<Transform> {
    let determinant = transform.xx * transform.yy - transform.xy * transform.yx;
    if determinant.abs() < f32::EPSILON * 16.0 {
        return None;
    }
    let (xx, yx, xy, yy) = (
        transform.yy / determinant,
        -transform.yx / determinant,
        -transform.xy / determinant,
        transform.xx / determinant,
    );
    Some(Transform {
        xx,
        yx,
        xy,
        yy,
        dx: -(xx * transform.dx + xy * transform.dy),
        dy: -(yx * transform.dx + yy * transform.dy),
    })
}

#[cfg(test)]
mod tests;
