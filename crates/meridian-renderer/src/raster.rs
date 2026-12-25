//! Shapes rasterized on the GPU: an outline flattened into lines on the
//! CPU and cut into bands of rows, how much of each pixel it winds round
//! summed line by line on the GPU, then made coverage by its fill rule.
//! Glyphs, icons and paths all go through it.

use drm_fourcc::DrmFourcc;
use meridian_vulkan::{Renderer, Texture, VulkanError};
use skrifa::outline::OutlinePen;

use super::rounded::unit_space;
use crate::{
    geometry::{Physical, Point, Rectangle, Size, Transform},
    gpu::{
        self,
        programs::{covered, covered_even_odd, raster_16, raster_64, raster_256},
    },
    scene::{self, Draw, Drawn, Element, Id, Input, Sampled},
};

const TOLERANCE: f32 = 0.05;
const MAX_STEPS: f32 = 1024.0;
const BAND: i32 = 16;
/// The most lines one draw takes, as the largest raster shader holds.
const MAX_LINES: usize = 256;
/// The largest a scratch is a side.
const TILE: i32 = 1024;

/// Which pixels an outline covers: those it winds round at all, or those
/// it winds round an odd number of times.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Rule {
    NonZero,
    EvenOdd,
}

/// An outline in pixels, flattened into lines as it is drawn. Lines that
/// run straight across add nothing to a pixel's winding and are left out.
#[derive(Debug, Clone, Default)]
pub struct Outline {
    lines: Vec<[f32; 4]>,
    start: (f32, f32),
    at: (f32, f32),
}

impl Outline {
    pub fn move_to(&mut self, x: f32, y: f32) {
        self.close();
        self.start = (x, y);
        self.at = (x, y);
    }

    #[expect(
        clippy::float_cmp,
        reason = "only a line exactly straight across adds nothing to a winding"
    )]
    pub fn line_to(&mut self, x: f32, y: f32) {
        let (from_x, from_y) = self.at;
        if from_y != y {
            self.lines.push([from_x, from_y, x, y]);
        }
        self.at = (x, y);
    }

    pub fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        flatten_quad(self.at, (x1, y1), (x, y), |px, py| self.line_to(px, py));
    }

    pub fn cubic_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        flatten_cubic(self.at, (x1, y1), (x2, y2), (x, y), |px, py| {
            self.line_to(px, py);
        });
    }

    /// Back to where the contour started.
    pub fn close(&mut self) {
        let (x, y) = self.start;
        self.line_to(x, y);
    }

    /// The lines, the outline closed.
    pub fn lines(mut self) -> Vec<[f32; 4]> {
        self.close();
        self.lines
    }
}

pub(crate) fn flatten_quad(
    (x0, y0): (f32, f32),
    (x1, y1): (f32, f32),
    (x2, y2): (f32, f32),
    mut emit: impl FnMut(f32, f32),
) {
    // A quadratic strays from its chord by a quarter of its second
    // difference times the square of the share of it a line takes.
    let bend = (x0 - 2.0 * x1 + x2).hypot(y0 - 2.0 * y1 + y2);
    let steps = (bend / (4.0 * TOLERANCE))
        .sqrt()
        .ceil()
        .clamp(1.0, MAX_STEPS);
    for step in 1..=steps as u32 {
        let t = step as f32 / steps;
        let u = 1.0 - t;
        emit(
            u * u * x0 + 2.0 * u * t * x1 + t * t * x2,
            u * u * y0 + 2.0 * u * t * y1 + t * t * y2,
        );
    }
}

pub(crate) fn flatten_cubic(
    (x0, y0): (f32, f32),
    (x1, y1): (f32, f32),
    (x2, y2): (f32, f32),
    (x3, y3): (f32, f32),
    mut emit: impl FnMut(f32, f32),
) {
    // Wang's formula: steps enough for the largest second difference.
    let bend = (x0 - 2.0 * x1 + x2)
        .hypot(y0 - 2.0 * y1 + y2)
        .max((x1 - 2.0 * x2 + x3).hypot(y1 - 2.0 * y2 + y3));
    let steps = (0.75 * bend / TOLERANCE)
        .sqrt()
        .ceil()
        .clamp(1.0, MAX_STEPS);
    for step in 1..=steps as u32 {
        let t = step as f32 / steps;
        let u = 1.0 - t;
        let (first, second, third, last) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
        emit(
            first * x0 + second * x1 + third * x2 + last * x3,
            first * y0 + second * y1 + third * y2 + last * y3,
        );
    }
}

pub(crate) struct Pen<F> {
    pub(crate) outline: Outline,
    map: F,
}

impl<F: Fn(f32, f32) -> (f32, f32)> Pen<F> {
    pub(crate) fn new(map: F) -> Self {
        Self {
            outline: Outline::default(),
            map,
        }
    }
}

impl<F: Fn(f32, f32) -> (f32, f32)> OutlinePen for Pen<F> {
    fn move_to(&mut self, x: f32, y: f32) {
        let (x, y) = (self.map)(x, y);
        self.outline.move_to(x, y);
    }

    fn line_to(&mut self, x: f32, y: f32) {
        let (x, y) = (self.map)(x, y);
        self.outline.line_to(x, y);
    }

    fn quad_to(&mut self, cx0: f32, cy0: f32, x: f32, y: f32) {
        let (cx0, cy0) = (self.map)(cx0, cy0);
        let (x, y) = (self.map)(x, y);
        self.outline.quad_to(cx0, cy0, x, y);
    }

    fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
        let (cx0, cy0) = (self.map)(cx0, cy0);
        let (cx1, cy1) = (self.map)(cx1, cy1);
        let (x, y) = (self.map)(x, y);
        self.outline.cubic_to(cx0, cy0, cx1, cy1, x, y);
    }

    fn close(&mut self) {
        self.outline.close();
    }
}

/// A shape to rasterize: its lines, in the pixels of a mask `size` large,
/// and its rule.
#[derive(Debug, Clone, Copy)]
pub struct Shape<'a> {
    pub lines: &'a [[f32; 4]],
    pub size: Size<i32, Physical>,
    pub rule: Rule,
}

/// What shapes are summed in before they become coverage: half floats, a
/// pixel's winding added line by line.
#[derive(Debug, Default)]
pub struct Rasterizer {
    scratch: Option<Texture>,
}

impl Rasterizer {
    /// Rasterizes each shape into `target`, a texture of coverage, at the
    /// top left given with it; the rest of the target is left as it is.
    /// Shapes are summed a tile at most at a time, so the scratch stays
    /// small however large they are.
    ///
    /// # Errors
    /// When the GPU refuses a texture or a draw.
    pub fn rasterize(
        &mut self,
        renderer: &mut Renderer,
        target: &Texture,
        shapes: &[(Shape<'_>, Point<i32, Physical>)],
    ) -> Result<(), VulkanError> {
        let tiles: Vec<_> = shapes
            .iter()
            .filter(|(shape, _)| shape.size.w > TILE || shape.size.h > TILE)
            .flat_map(|(shape, at)| tiled(shape, *at))
            .collect();
        let pieces = shapes
            .iter()
            .filter(|(shape, _)| shape.size.w <= TILE && shape.size.h <= TILE)
            .copied()
            .chain(tiles.iter().map(|tile| {
                let shape = Shape {
                    lines: &tile.lines,
                    size: tile.size,
                    rule: tile.rule,
                };
                (shape, tile.at)
            }));
        let mut batch = Vec::new();
        let mut region: Option<Rectangle<i32, Physical>> = None;
        for (shape, at) in pieces {
            let rect = Rectangle::new(at, shape.size);
            let merged = region.map_or(rect, |region| region.merge(rect));
            if merged.size.w > TILE || merged.size.h > TILE {
                self.summed(renderer, target, &batch)?;
                batch.clear();
                region = Some(rect);
            } else {
                region = Some(merged);
            }
            batch.push((shape, at));
        }
        self.summed(renderer, target, &batch)
    }

    fn summed(
        &mut self,
        renderer: &mut Renderer,
        target: &Texture,
        shapes: &[(Shape<'_>, Point<i32, Physical>)],
    ) -> Result<(), VulkanError> {
        let rects: Vec<Rectangle<i32, Physical>> = shapes
            .iter()
            .map(|(shape, at)| Rectangle::new(*at, shape.size))
            .filter(|rect| !rect.is_empty())
            .collect();
        let Some(region) = rects.iter().copied().reduce(Rectangle::merge) else {
            return Ok(());
        };
        let scratch = self.scratch(renderer, region.size)?;
        let in_scratch = |rect: Rectangle<i32, Physical>| {
            Rectangle::new(rect.loc - region.loc.to_size().to_point(), rect.size)
        };
        let summed: Vec<OutputElement> = shapes
            .iter()
            .filter(|(shape, _)| !shape.size.is_empty())
            .flat_map(|(shape, at)| bands(shape, in_scratch(Rectangle::new(*at, shape.size)).loc))
            .collect();
        let (width, height) = scratch.size();
        let scratch_size = Size::from((width.cast_signed(), height.cast_signed()));
        // Clear the whole batch extent plus a 1-px guard border so bilinear
        // sampling on shape edges never reads NaN or stale winding sums from gaps.
        let clear = Rectangle::from_size(
            (
                region.size.w.saturating_add(1).min(scratch_size.w),
                region.size.h.saturating_add(1).min(scratch_size.h),
            )
                .into(),
        );
        let drawn = Drawn {
            damage: vec![clear],
            draws: summed
                .iter()
                .map(|element| (element, std::slice::from_ref(&element.geometry)))
                .collect(),
            clear: vec![clear],
            held: Vec::new(),
        };
        let mut frame = renderer.frame(&scratch, scratch.size())?;
        scene::draw(
            &mut frame,
            &drawn,
            scratch_size,
            Transform::Normal,
            [0.0; 4],
        )?;
        frame.finish()?;

        let resolved: Vec<OutputElement> = shapes
            .iter()
            .filter(|(shape, _)| !shape.size.is_empty())
            .map(|(shape, at)| {
                let rect = Rectangle::new(*at, shape.size);
                let from = in_scratch(rect);
                let sampled = Sampled {
                    image: scratch.clone(),
                    src: Rectangle::new(
                        (f64::from(from.loc.x), f64::from(from.loc.y)).into(),
                        (f64::from(from.size.w), f64::from(from.size.h)).into(),
                    ),
                    transform: Transform::Normal,
                    content: None,
                };
                let shader = match shape.rule {
                    Rule::NonZero => &covered::SHADER,
                    Rule::EvenOdd => &covered_even_odd::SHADER,
                };
                let draw = Draw::effect(shader, &(), Input::Texture(sampled));
                let mut element = Element::new(Id::new(), rect, draw);
                // Coverage takes the place of what was there.
                element.opaque = vec![rect];
                element
            })
            .collect();
        let (width, height) = target.size();
        let target_size = Size::from((width.cast_signed(), height.cast_signed()));
        let drawn = Drawn {
            damage: rects,
            draws: resolved
                .iter()
                .map(|element| (element, std::slice::from_ref(&element.geometry)))
                .collect(),
            clear: Vec::new(),
            held: Vec::new(),
        };
        let mut frame = renderer.frame(target, target.size())?;
        scene::draw(&mut frame, &drawn, target_size, Transform::Normal, [0.0; 4])?;
        frame.finish()?;
        Ok(())
    }

    fn scratch(
        &mut self,
        renderer: &mut Renderer,
        size: Size<i32, Physical>,
    ) -> Result<Texture, VulkanError> {
        if let Some(scratch) = &self.scratch {
            let (width, height) = scratch.size();
            if width.cast_signed() >= size.w && height.cast_signed() >= size.h {
                return Ok(scratch.clone());
            }
        }
        let scratch = gpu::texture_of(
            renderer,
            "raster scratch",
            DrmFourcc::Abgr16161616f,
            (size.w, size.h),
        )?;
        self.scratch = Some(scratch.clone());
        Ok(scratch)
    }
}

type OutputElement = Element<Texture>;

/// The whole pixels `lines` reach into; none for no lines.
pub fn extent(lines: &[[f32; 4]]) -> Option<Rectangle<i32, Physical>> {
    let (left, top, right, bottom) = lines.iter().fold(
        (f32::MAX, f32::MAX, f32::MIN, f32::MIN),
        |(left, top, right, bottom), &[x0, y0, x1, y1]| {
            (
                left.min(x0).min(x1),
                top.min(y0).min(y1),
                right.max(x0).max(x1),
                bottom.max(y0).max(y1),
            )
        },
    );
    if lines.is_empty()
        || !(left.is_finite() && top.is_finite() && right.is_finite() && bottom.is_finite())
    {
        return None;
    }
    let start = Point::from((left.floor() as i32, top.floor() as i32));
    let end = Point::from((right.ceil() as i32, bottom.ceil() as i32));
    Some(Rectangle::from_extremities(start, end))
}

struct Tile {
    lines: Vec<[f32; 4]>,
    size: Size<i32, Physical>,
    rule: Rule,
    at: Point<i32, Physical>,
}

fn tiled(shape: &Shape<'_>, at: Point<i32, Physical>) -> Vec<Tile> {
    let mut tiles = Vec::new();
    for top in (0..shape.size.h).step_by(TILE as usize) {
        for left in (0..shape.size.w).step_by(TILE as usize) {
            let size = Size::from((TILE.min(shape.size.w - left), TILE.min(shape.size.h - top)));
            let (x, y) = (left as f32, top as f32);
            let lines = shape
                .lines
                .iter()
                .filter(|line| {
                    line[1].min(line[3]) < y + size.h as f32
                        && line[1].max(line[3]) > y
                        && line[0].min(line[2]) < x + size.w as f32
                })
                .map(|line| [line[0] - x, line[1] - y, line[2] - x, line[3] - y])
                .collect();
            tiles.push(Tile {
                lines,
                size,
                rule: shape.rule,
                at: (at.x + left, at.y + top).into(),
            });
        }
    }
    tiles
}

fn bands(shape: &Shape<'_>, at: Point<i32, Physical>) -> Vec<OutputElement> {
    let mut drawn = Vec::new();
    let (width, height) = (shape.size.w, shape.size.h);
    for top in (0..height).step_by(BAND as usize) {
        let bottom = (top + BAND).min(height);
        let crossing: Vec<[f32; 4]> = shape
            .lines
            .iter()
            // One wholly right of the mask adds nothing to it.
            .filter(|line| {
                line[1].min(line[3]) < bottom as f32
                    && line[1].max(line[3]) > top as f32
                    && line[0].min(line[2]) < width as f32
            })
            .copied()
            .collect();
        let Some(least) = crossing
            .iter()
            .map(|line| line[0].min(line[2]))
            .reduce(f32::min)
        else {
            continue;
        };
        let left = (least.floor() as i32).clamp(0, width);
        if left >= width {
            continue;
        }
        let quad = Rectangle::new(
            (at.x + left, at.y + top).into(),
            (width - left, bottom - top).into(),
        );
        let origin = [left as f32, top as f32];
        let size = [quad.size.w as f32, quad.size.h as f32];
        for chunk in crossing.chunks(MAX_LINES) {
            let draw = summing(chunk, origin, size);
            drawn.push(Element::new(Id::new(), quad, draw));
        }
    }
    drawn
}

fn summing(lines: &[[f32; 4]], origin: [f32; 2], size: [f32; 2]) -> Draw<Texture> {
    fn held<const N: usize>(lines: &[[f32; 4]]) -> [[f32; 4]; N] {
        let mut held = [[0.0; 4]; N];
        held[..lines.len()].copy_from_slice(lines);
        held
    }
    let count = lines.len() as f32;
    match lines.len() {
        0..=16 => Draw::effect(
            &raster_16::SHADER,
            &raster_16::Params {
                origin,
                size,
                count,
                lines: held(lines),
            },
            unit_space(),
        ),
        17..=64 => Draw::effect(
            &raster_64::SHADER,
            &raster_64::Params {
                origin,
                size,
                count,
                lines: held(lines),
            },
            unit_space(),
        ),
        _ => Draw::effect(
            &raster_256::SHADER,
            &raster_256::Params {
                origin,
                size,
                count,
                lines: held(lines),
            },
            unit_space(),
        ),
    }
}

#[cfg(test)]
mod tests;
