use std::collections::hash_map::Entry;

use foldhash::HashSet;
use meridian_vulkan::{Renderer, VulkanError};

use crate::{
    OutputElement,
    geometry::{Physical, Point, Rectangle, Size},
    glass::grown,
    rounded::faded,
    scene::{Draw, Element, Id},
};

use super::{Drawn, Layer, Look, Source, Tile, sampled, sampled_area};

const TILE: i32 = 512;
// Keeps each stretched backing tile strictly below Vulkan's 4 MiB shared-heap
// block threshold (including tiled/UBWC alignment) so Overview entries bind
// into pre-warmed shared memory without synchronous kernel zero-clear stalls.
const MAX_STRETCHED_TILE_PIXELS: i64 = 640 * 1024;
// Quantizes edge tiles to 128 px steps so interactive resizes reuse Vulkan tile
// textures across small dimension changes instead of reallocating every pixel.
const TILE_STEP: i32 = 128;
// Half-tile overdraw margin avoids thrashing on short scroll reversals while
// evicting off-viewport tiles promptly during sustained scrolling.
const TILE_MARGIN: i32 = TILE / 2;
// Maximum opaque rectangles tracked per 512x512 group tile.
const MAX_TILE_OPAQUE_RECTS: usize = 8;

impl Layer {
    /// The group's elements, topmost first, from what is in it, topmost
    /// first, for a group its look only cuts and fades: its picture in
    /// tiles laid from `origin`, which moves with what is in it, those that
    /// show within `bounds` drawn where they changed and shown cut to the
    /// clip. What is in it comes uncut by the clip, so that a tile holds
    /// the same while it moves past the clip's edges. Those near enough to
    /// come into sight again are kept.
    ///
    /// Drawn `from` what [`Layer::kept_from`] kept them from, the tiles
    /// drawn are shown as they are and `inner` need hold only what is in
    /// those [`Layer::missing`]; from anything else, all that show are
    /// drawn, and with no source they are drawn again every time.
    ///
    /// # Errors
    /// When the GPU has no memory for what it draws into, or fails.
    pub fn tiled(
        &mut self,
        renderer: &mut Renderer,
        inner: &[OutputElement],
        look: &Look,
        (origin, bounds): (Point<i32, Physical>, Rectangle<i32, Physical>),
        from: Option<Source>,
    ) -> Result<Vec<OutputElement>, VulkanError> {
        self.drawn = None;
        self.passes = None;
        self.flat = None;
        let Some((shape, _)) = look.clip else {
            self.tiles.clear();
            return Ok(Vec::new());
        };
        let cut = whole_pixels(shape);
        let grid = Grid { origin, cut };
        let same = from.is_some() && self.kept.is_some_and(|(kept, _, _)| Some(kept) == from);
        if !same {
            self.kept = from.map(|from| (from, origin, look.fade));
            self.empty.clear();
        }
        let Some(seen) = cut.intersection(bounds) else {
            let near = grown(bounds, TILE_MARGIN);
            self.tiles.retain(|&at, tile| {
                grid.tile(at).is_some_and(|rect| {
                    rect.overlaps(cut) && rect.overlaps(near) && tile.drawn.size() == rect.size
                })
            });
            if self.tiles.is_empty() {
                self.empty.clear();
            }
            return Ok(Vec::new());
        };
        let near = grown(seen, TILE_MARGIN);
        let (first, last) = grid.over(seen);
        let showing = |(across, down): (i32, i32)| {
            (first.0..=last.0).contains(&across) && (first.1..=last.1).contains(&down)
        };
        // Drawn from something else, those out of sight hold what is no
        // longer so.
        let fresh = from.is_some() && !same;
        self.tiles.retain(|&at, tile| {
            (!fresh || showing(at))
                && grid
                    .tile(at)
                    .is_some_and(|rect| rect.overlaps(near) && tile.drawn.size() == rect.size)
        });
        let mut elements = Vec::new();
        for down in first.1..=last.1 {
            for across in first.0..=last.0 {
                let Some(rect) = grid.tile((across, down)) else {
                    continue;
                };
                if same && self.empty.contains(&(across, down)) {
                    continue;
                }
                let drawn = same
                    && self
                        .tiles
                        .get(&(across, down))
                        .is_some_and(|tile| tile.drawn.size() == rect.size);
                if drawn {
                    let tile = &self.tiles[&(across, down)];
                    elements.extend(shown_tile(tile, rect, seen, look));
                    continue;
                }
                let offset = Point::from((-rect.loc.x, -rect.loc.y));
                // Each cut by only what of its clip crosses the tile, for
                // the tile to be the same while edges away from it move.
                let within: Vec<_> = inner
                    .iter()
                    .filter(|element| element.area().is_some_and(|area| area.overlaps(rect)))
                    .map(|element| element.clone().clipped(rect).moved(offset))
                    .collect();
                if within.is_empty() {
                    self.tiles.remove(&(across, down));
                    if self.kept.is_some() {
                        self.empty.insert((across, down));
                    }
                    continue;
                }
                let tile = match self.tiles.entry((across, down)) {
                    Entry::Occupied(kept) if kept.get().drawn.size() == rect.size => {
                        kept.into_mut()
                    }
                    Entry::Occupied(mut unfit) => {
                        unfit.insert(Tile {
                            id: Id::new(),
                            drawn: Drawn::new(renderer, rect.size, "group tile")?,
                            opaque: Vec::new(),
                        });
                        unfit.into_mut()
                    }
                    Entry::Vacant(vacant) => vacant.insert(Tile {
                        id: Id::new(),
                        drawn: Drawn::new(renderer, rect.size, "group tile")?,
                        opaque: Vec::new(),
                    }),
                };
                tile.opaque = tile_opaque_rects(&within, rect.size);
                tile.drawn.update(renderer, within)?;
                elements.extend(shown_tile(tile, rect, seen, look));
            }
        }
        Ok(elements)
    }

    /// The tile origin and clip fade from when its tiles were drawn `from`
    /// that, which they still hold; none when they were not.
    pub fn kept_from(&self, from: &Source) -> Option<(Point<i32, Physical>, [f32; 4])> {
        self.kept
            .filter(|(kept, _, _)| kept == from)
            .map(|(_, origin, fade)| (origin, fade))
    }

    /// The tiles of a group cut to `cut`, laid from `origin`, that show
    /// within `bounds` and are neither drawn nor known to hold nothing.
    pub fn missing(
        &self,
        origin: Point<i32, Physical>,
        cut: Rectangle<i32, Physical>,
        bounds: Rectangle<i32, Physical>,
    ) -> Vec<Rectangle<i32, Physical>> {
        let grid = Grid { origin, cut };
        let Some(seen) = cut.intersection(bounds) else {
            return Vec::new();
        };
        let (first, last) = grid.over(seen);
        (first.1..=last.1)
            .flat_map(|down| (first.0..=last.0).map(move |across| (across, down)))
            .filter(|at| !self.empty.contains(at))
            .filter_map(|at| {
                let rect = grid.tile(at)?;
                let drawn = self
                    .tiles
                    .get(&at)
                    .is_some_and(|tile| tile.drawn.size() == rect.size);
                (!drawn).then_some(rect)
            })
            .collect()
    }
}

fn tile_opaque_rects(
    within: &[OutputElement],
    size: Size<i32, Physical>,
) -> Vec<Rectangle<i32, Physical>> {
    let whole = Rectangle::from_size(size);
    let mut rects = Vec::new();
    for element in within {
        let Some(area) = element.area() else {
            continue;
        };
        for &opaque in &element.opaque {
            let Some(covered) = opaque
                .intersection(area)
                .and_then(|r| r.intersection(whole))
            else {
                continue;
            };
            if covered == whole {
                return vec![whole];
            }
            if rects
                .iter()
                .any(|existing: &Rectangle<i32, Physical>| existing.contains_rect(covered))
            {
                continue;
            }
            rects.retain(|existing| !covered.contains_rect(*existing));
            if rects.len() < MAX_TILE_OPAQUE_RECTS {
                rects.push(covered);
            }
        }
    }
    rects
}

fn visible_tile_opaque(
    tile_opaque: &[Rectangle<i32, Physical>],
    rect_loc: Point<i32, Physical>,
    shown: Rectangle<i32, Physical>,
    look: &Look,
) -> Vec<Rectangle<i32, Physical>> {
    if look.opacity < 1.0 || tile_opaque.is_empty() {
        return Vec::new();
    }
    let uncut = match look.clip {
        Some((shape, radii)) => crate::rounded::uncut_region(shape, radii, look.fade),
        None => vec![shown],
    };
    tile_opaque
        .iter()
        .filter_map(|local| Rectangle::new(local.loc + rect_loc, local.size).intersection(shown))
        .flat_map(|visible| {
            uncut
                .iter()
                .filter_map(move |&region| visible.intersection(region))
        })
        .collect()
}

/// A tile over `rect` as it shows: faded and cut by only what of the clip
/// crosses it, so that it is the same while edges of the clip away from it
/// move.
fn shown_tile(
    tile: &Tile,
    rect: Rectangle<i32, Physical>,
    seen: Rectangle<i32, Physical>,
    look: &Look,
) -> Option<OutputElement> {
    let shown = seen.intersection(rect)?;
    let sampled = sampled(&tile.drawn.texture, &tile.drawn.history, (0.0, 0.0));
    let mut element = Element::new(
        tile.id,
        rect,
        faded(sampled, rect, look.clip, look.fade, None),
    );
    element.alpha = look.opacity;
    element.opaque = visible_tile_opaque(&tile.opaque, rect.loc, shown, look);
    Some(element.clipped(shown))
}

pub(super) fn whole_pixels(shape: Rectangle<f64, Physical>) -> Rectangle<i32, Physical> {
    let loc = shape.loc.to_i32_round();
    let end = (shape.loc + shape.size).to_i32_round();
    Rectangle::new(loc, (end - loc).to_size())
}

struct Grid {
    origin: Point<i32, Physical>,
    cut: Rectangle<i32, Physical>,
}

/// What the tiles of a picture laid from `origin` over the clip `cut`
/// that show within `bounds` cover; none where nothing of it shows.
pub fn tiles_cover(
    origin: Point<i32, Physical>,
    cut: Rectangle<i32, Physical>,
    bounds: Rectangle<i32, Physical>,
) -> Option<Rectangle<i32, Physical>> {
    let grid = Grid { origin, cut };
    let (first, last) = grid.over(cut.intersection(bounds)?);
    Some(grid.tile(first)?.merge(grid.tile(last)?))
}

impl Grid {
    fn over(&self, seen: Rectangle<i32, Physical>) -> ((i32, i32), (i32, i32)) {
        let cell = |x: i32, y: i32| {
            (
                (x - self.origin.x).div_euclid(TILE),
                (y - self.origin.y).div_euclid(TILE),
            )
        };
        (
            cell(seen.loc.x, seen.loc.y),
            cell(seen.loc.x + seen.size.w - 1, seen.loc.y + seen.size.h - 1),
        )
    }

    fn tile(&self, (across, down): (i32, i32)) -> Option<Rectangle<i32, Physical>> {
        let (x, width) = span(
            self.origin.x + across * TILE,
            self.origin.x == self.cut.loc.x,
            (self.cut.loc.x, self.cut.size.w),
        )?;
        let (y, height) = span(
            self.origin.y + down * TILE,
            self.origin.y == self.cut.loc.y,
            (self.cut.loc.y, self.cut.size.h),
        )?;
        Some(Rectangle::new((x, y).into(), (width, height).into()))
    }
}

fn span(start: i32, cut: bool, (from, length): (i32, i32)) -> Option<(i32, i32)> {
    if !cut {
        return Some((start, TILE));
    }
    let (start, end) = (start.max(from), (start + TILE).min(from + length));
    if end <= start {
        return None;
    }
    let rounded = ((end - start + TILE_STEP - 1) / TILE_STEP * TILE_STEP).min(TILE);
    Some((start, rounded))
}

pub(super) fn scaled_tex_size(size: Size<i32, Physical>, bake_scale: f64) -> Size<i32, Physical> {
    if bake_scale >= 1.0 {
        return size;
    }
    Size::from((
        ((f64::from(size.w) * bake_scale).ceil() as i32).max(1),
        ((f64::from(size.h) * bake_scale).ceil() as i32).max(1),
    ))
}

pub(super) fn stretched_tile_grid(tex_size: Size<i32, Physical>) -> (i32, i32) {
    let (mut cols, mut rows) = (1i32, 1i32);
    loop {
        let tile_w = i64::from(tex_size.w.saturating_add(cols - 1) / cols);
        let tile_h = i64::from(tex_size.h.saturating_add(rows - 1) / rows);
        if tile_w.saturating_mul(tile_h) <= MAX_STRETCHED_TILE_PIXELS {
            return (cols, rows);
        }
        if tile_w >= tile_h && cols < tex_size.w {
            cols = cols.saturating_mul(2);
        } else if rows < tex_size.h {
            rows = rows.saturating_mul(2);
        } else {
            return (cols, rows);
        }
    }
}

fn stretched_subrect(
    area: Rectangle<i32, Physical>,
    (col, row): (i32, i32),
    (cols, rows): (i32, i32),
) -> Rectangle<i32, Physical> {
    let x0 = area.loc.x + (i64::from(area.size.w) * i64::from(col) / i64::from(cols)) as i32;
    let x1 = area.loc.x + (i64::from(area.size.w) * i64::from(col + 1) / i64::from(cols)) as i32;
    let y0 = area.loc.y + (i64::from(area.size.h) * i64::from(row) / i64::from(rows)) as i32;
    let y1 = area.loc.y + (i64::from(area.size.h) * i64::from(row + 1) / i64::from(rows)) as i32;
    Rectangle::new((x0, y0).into(), (x1 - x0, y1 - y0).into())
}

impl Layer {
    pub(super) fn elements_plain_scaled(
        &mut self,
        renderer: &mut Renderer,
        inner: Vec<OutputElement>,
        area: Rectangle<i32, Physical>,
        (tex_size, opacity): (Size<i32, Physical>, f32),
        what: &'static str,
    ) -> Result<Vec<OutputElement>, VulkanError> {
        self.tiles.clear();
        self.kept = None;
        self.empty.clear();
        self.passes = None;
        self.flat = None;
        let drawn = match &mut self.drawn {
            Some(drawn) if drawn.size() == tex_size => drawn,
            unfit => unfit.insert(Drawn::new(renderer, tex_size, what)?),
        };
        let offset = Point::from((-area.loc.x, -area.loc.y));
        let moved = inner
            .into_iter()
            .map(|element| element.moved(offset))
            .collect();
        drawn.update_in(renderer, moved, area.size)?;
        let mut element = Element::new(
            self.ids.picture,
            area,
            Draw::Texture(sampled_area(
                &drawn.texture,
                &drawn.history,
                tex_size,
                (0.0, 0.0),
            )),
        );
        element.alpha = opacity;
        Ok(vec![element])
    }

    pub(super) fn elements_plain_tiled(
        &mut self,
        renderer: &mut Renderer,
        inner: &[OutputElement],
        area: Rectangle<i32, Physical>,
        ((cols, rows), bake_scale, opacity): ((i32, i32), f64, f32),
        what: &'static str,
    ) -> Result<Vec<OutputElement>, VulkanError> {
        self.drawn = None;
        self.passes = None;
        self.flat = None;
        self.kept = None;
        self.empty.clear();
        let mut active = HashSet::default();
        let mut elements = Vec::with_capacity((cols * rows) as usize);
        for row in 0..rows {
            for col in 0..cols {
                let rect = stretched_subrect(area, (col, row), (cols, rows));
                if rect.is_empty() {
                    continue;
                }
                if let Some(element) = self.draw_stretched_tile(
                    renderer,
                    inner,
                    (col, row),
                    rect,
                    (bake_scale, opacity),
                    what,
                )? {
                    active.insert((col, row));
                    elements.push(element);
                }
            }
        }
        self.tiles.retain(|key, _| active.contains(key));
        Ok(elements)
    }

    fn draw_stretched_tile(
        &mut self,
        renderer: &mut Renderer,
        inner: &[OutputElement],
        key: (i32, i32),
        rect: Rectangle<i32, Physical>,
        (bake_scale, opacity): (f64, f32),
        what: &'static str,
    ) -> Result<Option<OutputElement>, VulkanError> {
        let offset = Point::from((-rect.loc.x, -rect.loc.y));
        let within: Vec<_> = inner
            .iter()
            .filter(|element| element.area().is_some_and(|bound| bound.overlaps(rect)))
            .map(|element| element.clone().clipped(rect).moved(offset))
            .collect();
        if within.is_empty() {
            return Ok(None);
        }
        let tex_size = scaled_tex_size(rect.size, bake_scale);
        let tile = match self.tiles.entry(key) {
            Entry::Occupied(entry) if entry.get().drawn.size() == tex_size => entry.into_mut(),
            Entry::Occupied(mut entry) => {
                entry.insert(Tile {
                    id: Id::new(),
                    drawn: Drawn::new(renderer, tex_size, what)?,
                    opaque: Vec::new(),
                });
                entry.into_mut()
            }
            Entry::Vacant(entry) => entry.insert(Tile {
                id: Id::new(),
                drawn: Drawn::new(renderer, tex_size, what)?,
                opaque: Vec::new(),
            }),
        };
        tile.drawn.update_in(renderer, within, rect.size)?;
        let mut element = Element::new(
            tile.id,
            rect,
            Draw::Texture(sampled_area(
                &tile.drawn.texture,
                &tile.drawn.history,
                tex_size,
                (0.0, 0.0),
            )),
        );
        element.alpha = opacity;
        Ok(Some(element))
    }
}
