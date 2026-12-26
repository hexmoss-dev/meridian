use drm_fourcc::DrmFourcc;
use meridian_vulkan::{Renderer, Texture, VulkanError};
use skrifa::color::{CompositeMode, Extend};

use crate::{
    geometry::{Physical, Point, Rectangle, Size, Transform as Turned},
    gpu::{
        self,
        programs::{colr_fill, colr_merge},
    },
    raster::{Rasterizer, Rule, Shape},
    scene::{self, Draw, Drawn, Element, Id, Input, Sampled},
    shelves::Shelves,
};

use super::{Brush, Clip, Item, Kind, LARGEST, MAX_STOPS, Painted};

const SIDE: i32 = 2048;
// Bounds nested COLR composite scratch levels so a crafted paint tree cannot
// multiply full-size offscreen RGBA textures in one flush.
const MAX_LEVELS: usize = 8;
// Bounds total clip and composite scratch texture VRAM per flush batch.
const MAX_SCRATCH_BYTES: u64 = 64 << 20;

/// A color glyph to draw: worked out, and where its pixels go in which
/// texture.
pub struct Job<'a> {
    pub painted: &'a Painted,
    pub target: &'a Texture,
    pub at: Point<i32, Physical>,
}

/// Draws `jobs` into their textures, as many together as fit in scratch
/// textures at once: the clips of fills rasterized first, then the layers
/// deepest first, each level in one texture, then the glyphs themselves.
///
/// # Errors
/// When the GPU refuses a texture or a draw.
pub fn draw(
    renderer: &mut Renderer,
    rasterizer: &mut Rasterizer,
    jobs: &[Job<'_>],
) -> Result<(), VulkanError> {
    let mut batch = Batch::new(SIDE);
    for job in jobs {
        let size = job.painted.bounds.size;
        if size.w <= 0 || size.h <= 0 || size.w > LARGEST || size.h > LARGEST {
            tracing::warn!("a color glyph {size:?} large is too much to draw");
            continue;
        }
        let mut planned = batch.clone();
        if planned.glyph(job).is_ok() {
            batch = planned;
            continue;
        }
        batch.draw(renderer, rasterizer)?;
        batch = Batch::new(SIDE);
        if batch.glyph(job).is_err() {
            tracing::warn!("a color glyph {size:?} large is too much to draw");
            batch = Batch::new(SIDE);
        }
    }
    batch.draw(renderer, rasterizer)
}

#[derive(Debug, Clone)]
enum Paints {
    Fill(Box<colr_fill::Params>),
    Merge(colr_merge::Params),
}

#[derive(Debug, Clone)]
struct Op {
    geometry: Rectangle<i32, Physical>,
    paints: Paints,
    alpha: f32,
}

#[derive(Debug, Clone)]
struct Pending {
    lines: Vec<[f32; 4]>,
    size: Size<i32, Physical>,
    at: Point<i32, Physical>,
    rule: Rule,
}

#[derive(Debug, Clone)]
struct Level {
    shelves: Shelves,
    places: Vec<Rectangle<i32, Physical>>,
    ops: Vec<Op>,
    clips: Vec<Pending>,
}

impl Level {
    fn new(width: i32) -> Self {
        Self {
            shelves: Shelves::new((width, LARGEST).into()),
            places: Vec::new(),
            ops: Vec::new(),
            clips: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Place {
    level: usize,
    at: Point<i32, Physical>,
}

#[derive(Debug, Clone, Copy)]
struct Rasterized {
    at: Point<i32, Physical>,
    region: Rectangle<i32, Physical>,
}

#[derive(Clone)]
struct Target<'a> {
    texture: &'a Texture,
    places: Vec<Rectangle<i32, Physical>>,
    ops: Vec<Op>,
}

#[derive(Clone)]
struct Batch<'a> {
    width: i32,
    clip_shelves: Shelves,
    clips: Vec<Pending>,
    levels: Vec<Level>,
    glyphs: Vec<Target<'a>>,
}

struct Full;

impl<'a> Batch<'a> {
    fn new(width: i32) -> Self {
        Self {
            width,
            clip_shelves: Shelves::new((width, LARGEST).into()),
            clips: Vec::new(),
            levels: Vec::new(),
            glyphs: Vec::new(),
        }
    }

    fn glyph(&mut self, job: &Job<'a>) -> Result<(), Full> {
        let painted = job.painted;
        let size = painted.bounds.size;
        if size.w <= 0 || size.h <= 0 || size.w > LARGEST || size.h > LARGEST || size.w > self.width
        {
            return Err(Full);
        }
        self.glyphs.push(Target {
            texture: job.target,
            places: vec![Rectangle::new(job.at, size)],
            ops: Vec::new(),
        });
        let mut fill_clips = vec![None; painted.clips.len()];
        let place = Place {
            level: 0,
            at: job.at,
        };
        self.items(painted, &painted.items, place, &mut fill_clips)
    }

    fn items(
        &mut self,
        painted: &Painted,
        items: &[Item],
        place: Place,
        fill_clips: &mut [Option<Rasterized>],
    ) -> Result<(), Full> {
        let moded = items.iter().rposition(
            |item| matches!(item, Item::Layer { mode, .. } if *mode != CompositeMode::SrcOver),
        );
        let rest = if let Some(at) = moded {
            let Item::Layer {
                mode,
                clips,
                items: inner,
                opacity,
            } = &items[at]
            else {
                unreachable!("found as a layer");
            };
            let below = items.get(..at).filter(|below| !below.is_empty());
            let layer = (*mode, clips.as_slice(), inner.as_slice(), *opacity);
            self.layer(painted, layer, below, place, fill_clips)?;
            at + 1
        } else {
            0
        };
        for item in &items[rest..] {
            match item {
                Item::Fill { clips, brush } => {
                    self.fill(painted, clips, brush, place, fill_clips)?;
                }
                // A layer merged down over what is there whole, with nothing
                // to cut it, is drawn over it as well in place.
                Item::Layer {
                    clips,
                    items,
                    opacity,
                    ..
                } if clips.is_empty() && *opacity >= 1.0 => {
                    self.items(painted, items, place, fill_clips)?;
                }
                Item::Layer {
                    mode,
                    clips,
                    items,
                    opacity,
                } => {
                    let layer = (*mode, clips.as_slice(), items.as_slice(), *opacity);
                    self.layer(painted, layer, None, place, fill_clips)?;
                }
            }
        }
        Ok(())
    }

    fn layer(
        &mut self,
        painted: &Painted,
        (mode, clips, items, opacity): (CompositeMode, &[usize], &[Item], f32),
        below: Option<&[Item]>,
        place: Place,
        fill_clips: &mut [Option<Rasterized>],
    ) -> Result<(), Full> {
        if opacity < 1.0 && mode != CompositeMode::SrcOver {
            // Faded on its own first: the merge's alpha would fade what is
            // under it as well.
            let faded = [Item::Layer {
                mode: CompositeMode::SrcOver,
                clips: Vec::new(),
                items: items.to_vec(),
                opacity,
            }];
            return self.layer(
                painted,
                (mode, clips, &faded, 1.0),
                below,
                place,
                fill_clips,
            );
        }
        let level = place.level + 1;
        let source = self.room(level, painted.bounds.size)?;
        self.items(painted, items, Place { level, at: source }, fill_clips)?;
        let backdrop = match below {
            Some(below) => {
                let at = self.room(level, painted.bounds.size)?;
                self.items(painted, below, Place { level, at }, fill_clips)?;
                Some(at)
            }
            None => None,
        };
        let whole = Rectangle::from_size(painted.bounds.size);
        let mut covered = Some(whole);
        let mut params = colr_merge::Params {
            source: [source.x as f32, source.y as f32],
            backdrop: backdrop.map_or([0.0; 4], |at| [at.x as f32, at.y as f32, 1.0, 0.0]),
            mode: f32::from(mode_number(mode)),
            clip_count: clips.len() as f32,
            ..colr_merge::Params::default()
        };
        for (slot, &clip) in clips.iter().enumerate() {
            let Some(region) = region(&painted.clips[clip], whole) else {
                // Merged down nowhere: what is under it stays as it is.
                covered = None;
                break;
            };
            let at = self.levels[level - 1]
                .shelves
                .allocate(region.size)
                .ok_or(Full)?;
            if self.scratch_bytes() > MAX_SCRATCH_BYTES {
                return Err(Full);
            }
            self.levels[level - 1].clips.push(Pending {
                lines: moved(&painted.clips[clip].lines, region.loc),
                size: region.size,
                at,
                rule: painted.clips[clip].rule,
            });
            params.clip_places[slot] = [
                at.x as f32,
                at.y as f32,
                region.loc.x as f32,
                region.loc.y as f32,
            ];
            params.clip_sizes[slot] = [region.size.w as f32, region.size.h as f32, 0.0, 0.0];
            covered = covered.and_then(|covered| covered.intersection(region));
        }
        // With what is under it drawn apart, the merge takes its place
        // everywhere; without, it is drawn over it where it covers.
        let area = if backdrop.is_some() {
            Some(whole)
        } else {
            covered
        };
        if backdrop.is_some() && covered.is_none() {
            params.clip_count = 0.0;
            params.source = params.backdrop[..2].try_into().unwrap_or_default();
            params.mode = f32::from(mode_number(CompositeMode::Dest));
        }
        let Some(area) = area else {
            return Ok(());
        };
        params.area = [area.size.w as f32, area.size.h as f32];
        params.origin = [area.loc.x as f32, area.loc.y as f32];
        self.op(place, area, Paints::Merge(params), opacity);
        Ok(())
    }

    fn fill(
        &mut self,
        painted: &Painted,
        clips: &[usize],
        brush: &Brush,
        place: Place,
        fill_clips: &mut [Option<Rasterized>],
    ) -> Result<(), Full> {
        let whole = Rectangle::from_size(painted.bounds.size);
        let mut area = whole;
        let mut params = colr_fill::Params {
            clip_count: clips.len() as f32,
            ..colr_fill::Params::default()
        };
        for (slot, &clip) in clips.iter().enumerate() {
            let Rasterized { at, region } = if let Some(rasterized) = fill_clips[clip] {
                rasterized
            } else {
                let Some(region) = region(&painted.clips[clip], whole) else {
                    return Ok(());
                };
                let at = self.clip_shelves.allocate(region.size).ok_or(Full)?;
                if self.scratch_bytes() > MAX_SCRATCH_BYTES {
                    return Err(Full);
                }
                self.clips.push(Pending {
                    lines: moved(&painted.clips[clip].lines, region.loc),
                    size: region.size,
                    at,
                    rule: painted.clips[clip].rule,
                });
                let rasterized = Rasterized { at, region };
                fill_clips[clip] = Some(rasterized);
                rasterized
            };
            params.clip_places[slot] = [
                at.x as f32,
                at.y as f32,
                region.loc.x as f32,
                region.loc.y as f32,
            ];
            params.clip_sizes[slot] = [region.size.w as f32, region.size.h as f32, 0.0, 0.0];
            let Some(cut) = area.intersection(region) else {
                return Ok(());
            };
            area = cut;
        }
        params.area = [area.size.w as f32, area.size.h as f32];
        params.origin = [area.loc.x as f32, area.loc.y as f32];
        let inverse = brush.inverse;
        params.across = [inverse.xx, inverse.xy, inverse.dx, 0.0];
        params.down = [inverse.yx, inverse.yy, inverse.dy, 0.0];
        params.extend = match brush.extend {
            Extend::Repeat => 1.0,
            Extend::Reflect => 2.0,
            _ => 0.0,
        };
        (params.kind, params.geometry, params.radii) = match brush.kind {
            Kind::Solid => (0.0, [0.0; 4], [0.0; 2]),
            Kind::Linear { from, to } => (1.0, [from[0], from[1], to[0], to[1]], [0.0; 2]),
            Kind::Radial {
                from,
                from_radius,
                to,
                to_radius,
            } => (
                2.0,
                [from[0], from[1], to[0], to[1]],
                [from_radius, to_radius],
            ),
            Kind::Sweep { center, start, end } => {
                (3.0, [center[0], center[1], start, end], [0.0; 2])
            }
        };
        params.stop_count = brush.stops.len() as f32;
        for (at, (offset, color)) in brush.stops.iter().enumerate().take(MAX_STOPS) {
            params.offsets[at / 4][at % 4] = *offset;
            params.colors[at] = *color;
        }
        self.op(place, area, Paints::Fill(Box::new(params)), 1.0);
        Ok(())
    }

    fn scratch_bytes(&self) -> u64 {
        let width = u64::try_from(self.width).unwrap_or(0);
        let clips = width.saturating_mul(u64::try_from(self.clip_shelves.bottom()).unwrap_or(0));
        let layers = self
            .levels
            .iter()
            .map(|level| {
                width
                    .saturating_mul(u64::try_from(level.shelves.bottom()).unwrap_or(0))
                    .saturating_mul(4)
            })
            .fold(0_u64, u64::saturating_add);
        clips.saturating_add(layers)
    }

    fn room(
        &mut self,
        level: usize,
        size: Size<i32, Physical>,
    ) -> Result<Point<i32, Physical>, Full> {
        if level > MAX_LEVELS {
            return Err(Full);
        }
        while self.levels.len() < level {
            self.levels.push(Level::new(self.width));
        }
        let at = self.levels[level - 1].shelves.allocate(size).ok_or(Full)?;
        if self.scratch_bytes() > MAX_SCRATCH_BYTES {
            return Err(Full);
        }
        self.levels[level - 1].places.push(Rectangle::new(at, size));
        Ok(at)
    }

    fn op(&mut self, place: Place, area: Rectangle<i32, Physical>, paints: Paints, alpha: f32) {
        let geometry = Rectangle::new(
            (place.at.x + area.loc.x, place.at.y + area.loc.y).into(),
            area.size,
        );
        let op = Op {
            geometry,
            paints,
            alpha,
        };
        if place.level == 0 {
            if let Some(glyph) = self.glyphs.last_mut() {
                glyph.ops.push(op);
            }
        } else {
            self.levels[place.level - 1].ops.push(op);
        }
    }

    fn draw(self, renderer: &mut Renderer, rasterizer: &mut Rasterizer) -> Result<(), VulkanError> {
        if self.glyphs.is_empty() {
            return Ok(());
        }
        let clip_texture = gpu::texture_of(
            renderer,
            "colour glyph clips",
            DrmFourcc::R8,
            (self.width, self.clip_shelves.bottom()),
        )?;
        rasterize(renderer, rasterizer, &clip_texture, &self.clips)?;
        let mut below: Option<Texture> = None;
        for level in self.levels.iter().rev() {
            let texture = gpu::texture_of(
                renderer,
                "colour glyph layer",
                DrmFourcc::Abgr8888,
                (self.width, level.shelves.bottom()),
            )?;
            let elements = elements(&level.ops, &clip_texture, below.as_ref());
            drawn_into(renderer, &texture, &level.places, &elements)?;
            rasterize(renderer, rasterizer, &texture, &level.clips)?;
            below = Some(texture);
        }
        let mut targets: Vec<Target<'_>> = Vec::new();
        for glyph in self.glyphs {
            if let Some(kept) = targets
                .iter_mut()
                .find(|kept| kept.texture.same(glyph.texture))
            {
                kept.places.extend(glyph.places);
                kept.ops.extend(glyph.ops);
            } else {
                targets.push(glyph);
            }
        }
        for target in targets {
            let elements = elements(&target.ops, &clip_texture, below.as_ref());
            drawn_into(renderer, target.texture, &target.places, &elements)?;
        }
        Ok(())
    }
}

fn mode_number(mode: CompositeMode) -> u8 {
    match mode {
        CompositeMode::Clear => 0,
        CompositeMode::Src => 1,
        CompositeMode::Dest => 2,
        CompositeMode::DestOver => 4,
        CompositeMode::SrcIn => 5,
        CompositeMode::DestIn => 6,
        CompositeMode::SrcOut => 7,
        CompositeMode::DestOut => 8,
        CompositeMode::SrcAtop => 9,
        CompositeMode::DestAtop => 10,
        CompositeMode::Xor => 11,
        CompositeMode::Plus => 12,
        CompositeMode::Screen => 13,
        CompositeMode::Overlay => 14,
        CompositeMode::Darken => 15,
        CompositeMode::Lighten => 16,
        CompositeMode::ColorDodge => 17,
        CompositeMode::ColorBurn => 18,
        CompositeMode::HardLight => 19,
        CompositeMode::SoftLight => 20,
        CompositeMode::Difference => 21,
        CompositeMode::Exclusion => 22,
        CompositeMode::Multiply => 23,
        CompositeMode::HslHue => 24,
        CompositeMode::HslSaturation => 25,
        CompositeMode::HslColor => 26,
        CompositeMode::HslLuminosity => 27,
        _ => 3,
    }
}

fn region(clip: &Clip, whole: Rectangle<i32, Physical>) -> Option<Rectangle<i32, Physical>> {
    clip.extent
        .intersection(whole)
        .filter(|region| !region.is_empty())
}

fn moved(lines: &[[f32; 4]], origin: Point<i32, Physical>) -> Vec<[f32; 4]> {
    let (x, y) = (origin.x as f32, origin.y as f32);
    lines
        .iter()
        .map(|[x0, y0, x1, y1]| [x0 - x, y0 - y, x1 - x, y1 - y])
        .collect()
}

fn rasterize(
    renderer: &mut Renderer,
    rasterizer: &mut Rasterizer,
    target: &Texture,
    clips: &[Pending],
) -> Result<(), VulkanError> {
    let shapes: Vec<_> = clips
        .iter()
        .map(|clip| {
            let shape = Shape {
                lines: &clip.lines,
                size: clip.size,
                rule: clip.rule,
            };
            (shape, clip.at)
        })
        .collect();
    rasterizer.rasterize(renderer, target, &shapes)
}

fn elements(ops: &[Op], clips: &Texture, below: Option<&Texture>) -> Vec<Element<Texture>> {
    let whole = |texture: &Texture| {
        let (width, height) = texture.size();
        Sampled {
            image: texture.clone(),
            src: Rectangle::from_size((f64::from(width), f64::from(height)).into()),
            transform: Turned::Normal,
            content: None,
        }
    };
    ops.iter()
        .filter_map(|op| {
            let draw = match &op.paints {
                Paints::Fill(params) => {
                    let mut params = **params;
                    let (width, height) = clips.size();
                    params.clipped = [width as f32, height as f32];
                    Draw::effect(&colr_fill::SHADER, &params, Input::Texture(whole(clips)))
                }
                Paints::Merge(params) => {
                    let below = below?;
                    let mut params = *params;
                    let (width, height) = below.size();
                    params.size = [width as f32, height as f32];
                    Draw::effect(&colr_merge::SHADER, &params, Input::Texture(whole(below)))
                }
            };
            let mut element = Element::new(Id::new(), op.geometry, draw);
            element.alpha = op.alpha;
            Some(element)
        })
        .collect()
}

pub(crate) fn drawn_into(
    renderer: &mut Renderer,
    target: &Texture,
    places: &[Rectangle<i32, Physical>],
    elements: &[Element<Texture>],
) -> Result<(), VulkanError> {
    let (width, height) = target.size();
    let size = Size::from((width.cast_signed(), height.cast_signed()));
    let drawn = Drawn {
        damage: places.to_vec(),
        draws: elements
            .iter()
            .map(|element| (element, std::slice::from_ref(&element.geometry)))
            .collect(),
        clear: places.to_vec(),
        held: elements
            .iter()
            .filter_map(|element| element.held.clone())
            .collect(),
    };
    let mut frame = renderer.frame(target, target.size())?;
    scene::draw(&mut frame, &drawn, size, Turned::Normal, [0.0; 4])?;
    frame.finish()?;
    Ok(())
}
