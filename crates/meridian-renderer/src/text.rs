//! Text drawn from glyph outlines: each glyph rasterized once at the size
//! and the quarter pixel across it is drawn at, kept in pages of coverage
//! all text shares, and drawn [`RUN`] glyphs of a page to an element.
//! Color glyphs, as emoji are, are drawn once each into pages of color
//! beside them, and drawn from there as pictures.

use std::{cell::RefCell, sync::Arc};

use foldhash::HashMap;

use drm_fourcc::DrmFourcc;
use meridian_vulkan::{Renderer, Texture, VulkanError};
use skrifa::{
    GlyphId, MetadataProvider,
    instance::Size as Ppem,
    outline::{
        DrawSettings, Engine, HintingInstance, HintingOptions, OutlinePen, SmoothMode, Target,
    },
};

use super::{
    OutputElement,
    color_glyphs::{self, Painted},
    raster::{Outline, Rasterizer, Rule, Shape, extent},
    shelves::Shelves,
    strikes::{self, Strike},
};
use crate::{
    face::Face,
    geometry::{Physical, Point, Rectangle, Size, Transform},
    gpu::programs::glyphs,
    scene::{Draw, Element, Id, Input, Sampled},
};

/// The most glyphs an element draws, as `glyphs.frag` is built for.
pub const RUN: usize = 32;
/// A page's side, in pixels.
pub const PAGE: i32 = 1024;
/// The pages kept while the glyphs drawn fit in them; more are made only
/// for glyphs drawn in the same frame, and go once they are not.
const MAX_PAGES: usize = 4;
/// Bounds total resident glyph atlas GPU memory across monochrome and color
/// pages so one frame of oversized or many-tinted glyphs cannot exhaust VRAM.
const MAX_ATLAS_BYTES: u64 = 64 << 20;
const SUBPIXELS: f64 = 4.0;
/// Clear pixels round each glyph in its page, so that none is sampled
/// from beside another.
const PADDING: i32 = 1;

/// A glyph as rasterized: of which face, at what size and stretch across,
/// in 64ths and 256ths, at which step across a pixel, and with what
/// synthetic slant and bolding; a color glyph painted in the color of its
/// text, in that color too.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Key {
    face: u64,
    glyph: u32,
    ppem: u32,
    stretch: u32,
    step: u8,
    skew: i16,
    embolden: bool,
    tint: [u32; 4],
}

/// What is known of a glyph: the pixels its coverage takes from the pixel
/// its pen is at, padding included, none when it covers nothing; where it
/// is in a page, once drawn; whether it is a color glyph, and one painted
/// in the color of its text, kept by that color.
#[derive(Debug, Clone, Copy)]
struct Entry {
    bounds: Option<Rectangle<i32, Physical>>,
    slot: Option<Slot>,
    used: u64,
    color: Option<Tinted>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tinted {
    No,
    Yes,
}

type Slot = (u64, Point<i32, Physical>);

type Outlined = (Rectangle<i32, Physical>, Vec<[f32; 4]>);

#[derive(Debug)]
struct Page {
    id: u64,
    texture: Texture,
    shelves: Shelves,
    color: bool,
    used: u64,
}

impl Page {
    fn bytes(&self) -> u64 {
        let (width, height) = self.texture.size();
        let bpp = if self.color { 4_u64 } else { 1_u64 };
        u64::from(width)
            .saturating_mul(u64::from(height))
            .saturating_mul(bpp)
    }
}

#[derive(Debug)]
struct Pending {
    page: u64,
    lines: Vec<[f32; 4]>,
    size: Size<i32, Physical>,
    at: Point<i32, Physical>,
}

/// A glyph placed: the page it is drawn from, where in it, and where it
/// goes, in output pixels, padding included; whether it is drawn in its
/// own colors.
#[derive(Debug, Clone)]
pub struct Placed {
    pub page: Texture,
    pub source: Point<i32, Physical>,
    pub place: Rectangle<i32, Physical>,
    pub color: bool,
}

/// A glyph too large for a page, and where it goes, in output pixels,
/// padding included: drawn from coverage of its own.
#[derive(Debug, Clone, Copy)]
pub struct Large {
    pub key: Key,
    pub place: Rectangle<i32, Physical>,
}

/// Glyphs of one face at one size, in output pixels: ems across and down;
/// and the color of their text, straight sRGB, for color glyphs that
/// take it.
#[derive(Debug, Clone, Copy)]
pub struct Run<'a> {
    pub face: &'a Arc<Face>,
    pub ppem: f64,
    pub stretch: f64,
    pub skew: f32,
    pub embolden: bool,
    pub foreground: [f32; 4],
}

#[derive(Debug, Default)]
pub struct Glyphs(RefCell<Atlas>);

#[derive(Default)]
struct Atlas {
    hinting: Hinting,
    generation: u64,
    changes: u64,
    entries: HashMap<Key, Entry>,
    pages: Vec<Page>,
    pages_made: u64,
    hinters: HashMap<(u64, u32), (Option<HintingInstance>, u64)>,
    pending: Vec<Pending>,
    painted: Vec<(Painted, Slot)>,
    struck: Vec<(Strike, Slot)>,
}

impl std::fmt::Debug for Atlas {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Atlas")
            .field("hinting", &self.hinting)
            .field("entries", &self.entries.len())
            .field("pages", &self.pages.len())
            .finish_non_exhaustive()
    }
}

impl Glyphs {
    /// Starts an output's frame, glyphs fitted to the grid as `hinting`
    /// says: what the last but one frame did not draw from may go.
    pub fn prepare(&self, hinting: Hinting) {
        let atlas = &mut *self.0.borrow_mut();
        if atlas.hinting != hinting {
            atlas.hinting = hinting;
            atlas.changes += 1;
            atlas.entries.clear();
            atlas.hinters.clear();
            atlas.pages.clear();
            atlas.pending.clear();
            atlas.painted.clear();
            atlas.struck.clear();
        }
        atlas.generation += 1;
        let kept = atlas.generation - 1;
        while atlas.pages.len() > MAX_PAGES {
            let Some(oldest) = atlas
                .pages
                .iter()
                .enumerate()
                .filter(|(_, page)| page.used < kept)
                .min_by_key(|(_, page)| page.used)
                .map(|(at, _)| at)
            else {
                break;
            };
            atlas.drop_page(oldest);
        }
        atlas
            .entries
            .retain(|_, entry| entry.slot.is_some() || entry.used >= kept);
        atlas.hinters.retain(|_, (_, used)| *used >= kept);
    }

    /// How glyphs are fitted to the grid this frame.
    pub fn hinting(&self) -> Hinting {
        self.0.borrow().hinting
    }

    pub(crate) fn changes(&self) -> u64 {
        self.0.borrow().changes
    }

    /// Places glyphs of `run` with their pens at `pens`, in output pixels,
    /// those that show within `bounds`: the glyphs not drawn before are
    /// rasterized by the next [`Glyphs::flush`]; those too large for a
    /// page are given apart.
    ///
    /// # Errors
    /// When a page cannot be made.
    pub fn place(
        &self,
        renderer: &mut Renderer,
        run: Run<'_>,
        pens: impl IntoIterator<Item = (u32, Point<f64, Physical>)>,
        bounds: Rectangle<i32, Physical>,
    ) -> Result<(Vec<Placed>, Vec<Large>), VulkanError> {
        let atlas = &mut *self.0.borrow_mut();
        let ppem = (run.ppem * 64.0).round();
        let stretch = (run.stretch * 256.0).round();
        let mut placed = Vec::new();
        let mut large = Vec::new();
        if !ppem.is_finite()
            || !stretch.is_finite()
            || ppem < 1.0
            || stretch < 1.0
            || ppem > f64::from(u32::MAX)
            || stretch > f64::from(u32::MAX)
        {
            return Ok((placed, large));
        }
        let snap_x = atlas.hinting == Hinting::Full;
        let skew = if run.skew.is_finite() {
            (run.skew.clamp(-85.0, 85.0) * 100.0).round() as i16
        } else {
            0
        };
        for (glyph, pen) in pens {
            let (pixel_x, step) = if snap_x {
                (pen.x.round() as i32, 0)
            } else {
                let steps = ((pen.x - pen.x.floor()) * SUBPIXELS).round();
                (
                    (pen.x.floor() + (steps / SUBPIXELS).floor()) as i32,
                    (steps % SUBPIXELS) as u8,
                )
            };
            let pixel = Point::<i32, Physical>::from((pixel_x, pen.y.round() as i32));
            let key = Key {
                face: run.face.id,
                glyph,
                ppem: ppem as u32,
                stretch: stretch as u32,
                step,
                skew,
                embolden: run.embolden,
                tint: [0; 4],
            };
            let generation = atlas.generation;
            let (key, entry, mut made) = atlas.entry(run, key);
            let Some(extent) = entry.bounds else {
                continue;
            };
            let place = Rectangle::new(
                (pixel.x + extent.loc.x, pixel.y + extent.loc.y).into(),
                extent.size,
            );
            if !place.overlaps(bounds) {
                continue;
            }
            let color = entry.color.is_some();
            if !color && (extent.size.w > PAGE || extent.size.h > PAGE) {
                large.push(Large { key, place });
                continue;
            }
            let (page, source) = if let Some(slot) = entry.slot {
                slot
            } else {
                let Some(made) = made.take().or_else(|| atlas.made(run, key)) else {
                    continue;
                };
                let Some(slot) = atlas.allocate(renderer, extent.size, color)? else {
                    continue;
                };
                match made {
                    Made::Outline((_, lines)) => atlas.pending.push(Pending {
                        page: slot.0,
                        lines,
                        size: extent.size,
                        at: slot.1,
                    }),
                    Made::Painted(painted) => atlas.painted.push((painted, slot)),
                    Made::Strike(strike) => atlas.struck.push((strike, slot)),
                }
                if let Some(entry) = atlas.entries.get_mut(&key) {
                    entry.slot = Some(slot);
                }
                slot
            };
            let Some(page) = atlas.pages.iter_mut().find(|kept| kept.id == page) else {
                continue;
            };
            page.used = generation;
            placed.push(Placed {
                page: page.texture.clone(),
                source,
                place,
                color,
            });
        }
        Ok((placed, large))
    }

    /// A large glyph's outline, in its pixels.
    pub fn outline(&self, face: &Face, large: &Large) -> Vec<[f32; 4]> {
        self.0
            .borrow_mut()
            .outline(face, large.key)
            .map(|(_, lines)| lines)
            .unwrap_or_default()
    }

    /// Rasterizes the glyphs placed since the last time into their pages.
    ///
    /// # Errors
    /// When the GPU refuses a draw: the page it was for goes, its glyphs
    /// rasterized again into another as they are next drawn.
    pub fn flush(
        &self,
        renderer: &mut Renderer,
        rasterizer: &mut Rasterizer,
    ) -> Result<(), VulkanError> {
        let atlas = &mut *self.0.borrow_mut();
        if atlas.pending.is_empty() && atlas.painted.is_empty() && atlas.struck.is_empty() {
            return Ok(());
        }
        let mut pending = std::mem::take(&mut atlas.pending);
        pending.sort_by_key(|glyph| glyph.page);
        let mut failed = None;
        for glyphs in pending.chunk_by(|one, other| one.page == other.page) {
            let Some(at) = atlas
                .pages
                .iter()
                .position(|page| page.id == glyphs[0].page)
            else {
                continue;
            };
            let shapes: Vec<_> = glyphs
                .iter()
                .map(|glyph| {
                    let shape = Shape {
                        lines: &glyph.lines,
                        size: glyph.size,
                        rule: Rule::NonZero,
                    };
                    (shape, glyph.at)
                })
                .collect();
            let page = atlas.pages[at].texture.clone();
            if let Err(error) = rasterizer.rasterize(renderer, &page, &shapes) {
                atlas.drop_page(at);
                failed.get_or_insert(error);
            }
        }
        let painted = std::mem::take(&mut atlas.painted);
        let jobs: Vec<_> = painted
            .iter()
            .filter_map(|(painted, (page, at))| {
                let page = atlas.pages.iter().find(|kept| kept.id == *page)?;
                Some(color_glyphs::Job {
                    painted,
                    target: &page.texture,
                    at: *at,
                })
            })
            .collect();
        if let Err(error) = color_glyphs::draw(renderer, rasterizer, &jobs) {
            atlas.drop_pages(painted.iter().map(|(_, (page, _))| *page));
            failed.get_or_insert(error);
        }
        let struck = std::mem::take(&mut atlas.struck);
        let jobs: Vec<_> = struck
            .iter()
            .filter_map(|(strike, (page, at))| {
                let page = atlas.pages.iter().find(|kept| kept.id == *page)?;
                Some(strikes::Job {
                    strike,
                    target: &page.texture,
                    at: *at,
                })
            })
            .collect();
        if let Err(error) = strikes::draw(renderer, &jobs) {
            atlas.drop_pages(struck.iter().map(|(_, (page, _))| *page));
            failed.get_or_insert(error);
        }
        failed.map_or(Ok(()), Err)
    }
}

enum Made {
    Outline(Outlined),
    Painted(Painted),
    Strike(Strike),
}

impl Atlas {
    fn entry(&mut self, run: Run<'_>, key: Key) -> (Key, Entry, Option<Made>) {
        let generation = self.generation;
        let tinted = Key {
            tint: run.foreground.map(f32::to_bits),
            ..key
        };
        if let Some(entry) = self.entries.get_mut(&key) {
            entry.used = generation;
            let entry = *entry;
            if entry.color != Some(Tinted::Yes) {
                return (key, entry, None);
            }
            if let Some(entry) = self.entries.get_mut(&tinted) {
                entry.used = generation;
                return (tinted, *entry, None);
            }
        } else if tinted != key
            && let Some(entry) = self.entries.get_mut(&tinted)
        {
            entry.used = generation;
            let entry = *entry;
            self.entries.insert(
                key,
                Entry {
                    slot: None,
                    ..entry
                },
            );
            return (tinted, entry, None);
        }
        let made = self.made(run, key);
        let (bounds, color) = match &made {
            Some(Made::Outline((bounds, _))) => (Some(*bounds), None),
            Some(Made::Strike(strike)) => (Some(strike.bounds), Some(Tinted::No)),
            Some(Made::Painted(painted)) => (
                Some(painted.bounds),
                Some(if painted.foreground {
                    Tinted::Yes
                } else {
                    Tinted::No
                }),
            ),
            None => (None, None),
        };
        let entry = Entry {
            bounds,
            slot: None,
            used: generation,
            color,
        };
        if color == Some(Tinted::Yes) {
            self.entries.entry(key).or_insert(entry);
            self.entries.insert(tinted, entry);
            return (tinted, entry, made);
        }
        self.entries.insert(key, entry);
        (key, entry, made)
    }

    /// What the glyph `key` of `run` is drawn from: its paint where it is
    /// a color glyph, its picture where the face keeps one, its outline
    /// otherwise; none for a glyph that draws nothing.
    fn made(&mut self, run: Run<'_>, key: Key) -> Option<Made> {
        let drawing = color_glyphs::Drawing {
            ppem: key.ppem as f32 / 64.0,
            stretch: key.stretch as f32 / 256.0,
            shift: f32::from(key.step) / SUBPIXELS as f32,
            foreground: run.foreground,
        };
        if color_glyphs::colored(run.face, key.glyph)
            && let Some(painted) = color_glyphs::paint(run.face, key.glyph, drawing)
        {
            return Some(Made::Painted(painted));
        }
        if let Some(strike) = strikes::strike(run.face, key.glyph, drawing) {
            return Some(Made::Strike(strike));
        }
        self.outline(run.face, key).map(Made::Outline)
    }

    /// A glyph's outline in its pixels, padding included, and the pixels it
    /// takes from the one its pen is at; none when it covers nothing or
    /// the face has no such glyph.
    fn outline(&mut self, face: &Face, key: Key) -> Option<Outlined> {
        let ppem = key.ppem as f32 / 64.0;
        let font = face.font();
        let outlines = font.outline_glyphs();
        let glyph = outlines.get(GlyphId::new(key.glyph))?;
        let stretch = key.stretch as f32 / 256.0;
        let shift = f32::from(key.step) / SUBPIXELS as f32;
        let shear = (f32::from(key.skew) / 100.0).to_radians().tan();
        let options = match self.hinting {
            Hinting::None => None,
            Hinting::Slight => Some(HintingOptions {
                engine: Engine::Auto(None),
                target: Target::Smooth {
                    mode: SmoothMode::Light,
                    symmetric_rendering: true,
                    preserve_linear_metrics: true,
                },
            }),
            Hinting::Full => Some(HintingOptions {
                engine: Engine::AutoFallback,
                target: Target::Smooth {
                    mode: SmoothMode::Normal,
                    symmetric_rendering: true,
                    preserve_linear_metrics: true,
                },
            }),
        };
        let generation = self.generation;
        let hinter = options.and_then(|options| {
            let (hinter, used) = self.hinters.entry((face.id, key.ppem)).or_insert_with(|| {
                let made =
                    HintingInstance::new(&outlines, Ppem::new(ppem), face.location(), options);
                (made.ok(), generation)
            });
            *used = generation;
            hinter.as_ref()
        });
        let settings = match hinter {
            Some(hinter) => DrawSettings::hinted(hinter, false),
            None => DrawSettings::unhinted(Ppem::new(ppem), face.location()),
        };
        let mut lines = if key.embolden {
            let mut pen = ContourPen::new(stretch);
            glyph.draw(settings, &mut pen).ok()?;
            embolden_contours(&pen.finish(), ppem, stretch, shear, shift)
        } else {
            let mut pen = crate::raster::Pen::new(|x, y| ((x + y * shear) * stretch + shift, -y));
            glyph.draw(settings, &mut pen).ok()?;
            pen.outline.lines()
        };
        let reach = extent(&lines)?;
        let (x, y) = (
            (reach.loc.x - PADDING) as f32,
            (reach.loc.y - PADDING) as f32,
        );
        for line in &mut lines {
            line[0] -= x;
            line[2] -= x;
            line[1] -= y;
            line[3] -= y;
        }
        let bounds = Rectangle::new(
            (reach.loc.x - PADDING, reach.loc.y - PADDING).into(),
            (reach.size.w + 2 * PADDING, reach.size.h + 2 * PADDING).into(),
        );
        Some((bounds, lines))
    }

    fn bytes(&self) -> u64 {
        self.pages
            .iter()
            .map(Page::bytes)
            .fold(0_u64, u64::saturating_add)
    }

    fn allocate(
        &mut self,
        renderer: &mut Renderer,
        size: Size<i32, Physical>,
        color: bool,
    ) -> Result<Option<Slot>, VulkanError> {
        if size.w <= 0 || size.h <= 0 || size.w > PAGE || size.h > PAGE {
            return Ok(None);
        }
        if let Some(found) = self
            .pages
            .iter_mut()
            .filter(|page| page.color == color)
            .find_map(|page| Some((page.id, page.shelves.allocate(size)?)))
        {
            return Ok(Some(found));
        }
        let page_size = Size::from((PAGE, PAGE));
        let needed = u64::try_from(page_size.w)
            .unwrap_or(0)
            .saturating_mul(u64::try_from(page_size.h).unwrap_or(0))
            .saturating_mul(if color { 4 } else { 1 });
        while self.pages.len() >= MAX_PAGES || self.bytes().saturating_add(needed) > MAX_ATLAS_BYTES
        {
            let Some(stale) = self
                .pages
                .iter()
                .enumerate()
                .filter(|(_, page)| page.used < self.generation)
                .min_by_key(|(_, page)| page.used)
                .map(|(at, _)| at)
            else {
                break;
            };
            self.drop_page(stale);
        }
        if self.bytes().saturating_add(needed) > MAX_ATLAS_BYTES {
            return Ok(None);
        }
        // A page drawn from may still be in a frame not yet shown, so one
        // let go is replaced, never drawn over.
        let format = if color {
            DrmFourcc::Abgr8888
        } else {
            DrmFourcc::R8
        };
        let texture =
            crate::gpu::texture_of(renderer, "glyph page", format, (page_size.w, page_size.h))?;
        self.pages_made += 1;
        let mut page = Page {
            id: self.pages_made,
            texture,
            shelves: Shelves::new(page_size),
            color,
            used: self.generation,
        };
        let found = page.shelves.allocate(size).map(|at| (page.id, at));
        self.pages.push(page);
        Ok(found)
    }

    fn drop_page(&mut self, at: usize) {
        let id = self.pages.remove(at).id;
        self.changes += 1;
        for entry in self.entries.values_mut() {
            if entry.slot.is_some_and(|(page, _)| page == id) {
                entry.slot = None;
            }
        }
    }

    fn drop_pages(&mut self, ids: impl IntoIterator<Item = u64>) {
        for id in ids {
            if let Some(at) = self.pages.iter().position(|page| page.id == id) {
                self.drop_page(at);
            }
        }
    }
}

struct ContourPen {
    contours: Vec<Vec<(f32, f32)>>,
    current: Vec<(f32, f32)>,
    at: (f32, f32),
    stretch: f32,
}

impl ContourPen {
    fn new(stretch: f32) -> Self {
        Self {
            contours: Vec::new(),
            current: Vec::new(),
            at: (0.0, 0.0),
            stretch,
        }
    }

    fn push(&mut self, x: f32, y: f32) {
        if self
            .current
            .last()
            .is_none_or(|&(px, py)| (x - px).hypot(y - py) >= 1e-4)
        {
            self.current.push((x, y));
        }
        self.at = (x, y);
    }

    fn flush_contour(&mut self) {
        if let (Some(&first), Some(&last)) = (self.current.first(), self.current.last())
            && self.current.len() > 1
            && (first.0 - last.0).hypot(first.1 - last.1) < 1e-4
        {
            self.current.pop();
        }
        if self.current.len() >= 3 {
            self.contours.push(std::mem::take(&mut self.current));
        } else {
            self.current.clear();
        }
    }

    fn finish(mut self) -> Vec<Vec<(f32, f32)>> {
        self.flush_contour();
        self.contours
    }
}

impl OutlinePen for ContourPen {
    fn move_to(&mut self, x: f32, y: f32) {
        self.flush_contour();
        self.push(x * self.stretch, -y);
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.push(x * self.stretch, -y);
    }

    fn quad_to(&mut self, cx0: f32, cy0: f32, x: f32, y: f32) {
        let stretch = self.stretch;
        crate::raster::flatten_quad(
            self.at,
            (cx0 * stretch, -cy0),
            (x * stretch, -y),
            |px, py| {
                self.push(px, py);
            },
        );
    }

    fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
        let stretch = self.stretch;
        crate::raster::flatten_cubic(
            self.at,
            (cx0 * stretch, -cy0),
            (cx1 * stretch, -cy1),
            (x * stretch, -y),
            |px, py| self.push(px, py),
        );
    }

    fn close(&mut self) {
        self.flush_contour();
    }
}

fn contour_signed_area(contour: &[(f32, f32)]) -> f32 {
    let count = contour.len();
    (0..count)
        .map(|i| {
            let (x0, y0) = contour[i];
            let (x1, y1) = contour[(i + 1) % count];
            x0 * y1 - x1 * y0
        })
        .sum()
}

fn edge_normal(from: (f32, f32), to: (f32, f32), orientation: f32) -> (f32, f32) {
    let dx = to.0 - from.0;
    let dy = to.1 - from.1;
    let len = dx.hypot(dy);
    if len < 1e-6 {
        (0.0, 0.0)
    } else {
        (orientation * dy / len, -orientation * dx / len)
    }
}

fn embolden_contours(
    contours: &[Vec<(f32, f32)>],
    ppem: f32,
    stretch: f32,
    shear: f32,
    shift: f32,
) -> Vec<[f32; 4]> {
    let total_area: f32 = contours.iter().map(|c| contour_signed_area(c)).sum();
    let orientation = if total_area >= 0.0 { 1.0_f32 } else { -1.0_f32 };
    let radius = (ppem / 48.0).max(0.25);
    let rx = radius * stretch;
    let ry = radius;
    let mut outline = Outline::default();
    let project = |(x, y): (f32, f32)| (x - y * shear * stretch + shift, y);

    for contour in contours {
        let count = contour.len();
        if count < 3 {
            continue;
        }
        let mut started = false;
        for i in 0..count {
            let prev = contour[(i + count - 1) % count];
            let curr = contour[i];
            let next = contour[(i + 1) % count];
            let n_in = edge_normal(prev, curr, orientation);
            let n_out = edge_normal(curr, next, orientation);
            let denom = 1.0 + n_in.0 * n_out.0 + n_in.1 * n_out.1;
            let mut emit = |pt: (f32, f32)| {
                let (px, py) = project(pt);
                if started {
                    outline.line_to(px, py);
                } else {
                    outline.move_to(px, py);
                    started = true;
                }
            };
            if denom > 0.5 {
                let scale = 1.0 / denom;
                emit((
                    curr.0 + (n_in.0 + n_out.0) * scale * rx + rx,
                    curr.1 + (n_in.1 + n_out.1) * scale * ry,
                ));
            } else {
                emit((curr.0 + n_in.0 * rx + rx, curr.1 + n_in.1 * ry));
                emit((curr.0 + n_out.0 * rx + rx, curr.1 + n_out.1 * ry));
            }
        }
        if started {
            outline.close();
        }
    }
    outline.lines()
}

/// Glyphs placed, drawn [`RUN`] of a page to an element in `color`,
/// premultiplied, and color glyphs each as a picture of its own at full
/// opacity (still multiplied by any group or surface fade), added to
/// `elements`: the `n`th added is the one `pieces` keeps `n`th. How many were
/// added.
pub fn drawn(
    placed: &[Placed],
    color: [f32; 4],
    pieces: &mut Vec<Id>,
    elements: &mut Vec<OutputElement>,
) -> usize {
    let first = elements.len();
    let covered: Vec<&Placed> = placed.iter().filter(|glyph| !glyph.color).collect();
    elements.extend(
        covered
            .chunk_by(|one, other| one.page.same(&other.page))
            .flat_map(|page| page.chunks(RUN))
            .enumerate()
            .map(|(at, glyphs)| glyph_run(piece(pieces, at), glyphs, color)),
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

/// The element a text keeps for its `at`th piece.
pub fn piece(pieces: &mut Vec<Id>, at: usize) -> Id {
    while pieces.len() <= at {
        pieces.push(Id::new());
    }
    pieces[at]
}

fn glyph_run(id: Id, glyphs: &[&Placed], color: [f32; 4]) -> OutputElement {
    let geometry = glyphs
        .iter()
        .map(|glyph| glyph.place)
        .reduce(Rectangle::merge)
        .unwrap_or_default();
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
    let params = glyphs::Params {
        color,
        area: [geometry.size.w as f32, geometry.size.h as f32],
        page: [PAGE as f32; 2],
        count: glyphs.len() as f32,
        places,
        sources,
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
        Draw::effect(&glyphs::SHADER, &params, Input::Texture(sampled)),
    )
}

/// How far glyph outlines are fitted to the pixel grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Hinting {
    /// Drawn as the font shapes them.
    None,
    /// Fitted up and down only, keeping their shapes and widths.
    #[default]
    Slight,
    /// Fitted both ways, as the font's own instructions say where it has
    /// them.
    Full,
}

impl Hinting {
    pub fn parse(value: &str) -> Self {
        match value {
            "none" => Self::None,
            "medium" | "full" => Self::Full,
            _ => Self::Slight,
        }
    }
}

#[cfg(test)]
mod tests;
