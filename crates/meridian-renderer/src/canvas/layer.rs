//! Groups drawn on their own first: what is in one drawn into a texture,
//! or into tiles where the group is only cut to its clip, kept from frame
//! to frame and drawn again only where it changes, then
//! cut to the group's rounded clip, blurred and colored by its filter,
//! casting its shadows, and faded as one picture.

mod effects;
mod tiles;

use std::{
    rc::Rc,
    time::{Duration, Instant},
};

use foldhash::{HashMap, HashSet};
use meridian_canvas::NodeId;
use meridian_vulkan::{Renderer, Texture, VulkanError};

use crate::{
    OutputElement,
    geometry::{Physical, Point, Rectangle, Size, Transform},
    glass::grown,
    gpu,
    rounded::Radii,
    scene::{self, Content, Draw, Element, History, Id, Sampled, Tracker},
    target::Target,
    text::Hinting,
};

#[cfg(test)]
use crate::scene::Input;

pub(super) use self::effects::MAX_BLUR_DEVIATION;
use self::effects::{Passes, REACH, clamped_deviation, halvings, picture, shadows};
pub use self::tiles::tiles_cover;
#[cfg(test)]
use self::{
    effects::{MAX_DEVIATION, left},
    tiles::whole_pixels,
};

// Quantizes plain whole-picture layers to 128 px steps so bounding-box growth
// during stretched canvas animations reuses GPU memory without per-pixel churn.
const WHOLE_STEP: i32 = 128;
// Reclaims an oversized whole-picture backing texture once the active area
// shrinks below a quarter of its pixels (outside a small floor).
const WHOLE_MAX_OVERSIZE: i64 = 4;
const WHOLE_REUSE_FLOOR_PIXELS: i64 = 256 * 256;
// Caps inactive group layers kept per canvas so scrolling past nested clipped
// cards or hidden views bounds VRAM instead of growing until the idle TTL.
pub(super) const MAX_INACTIVE_LAYER_BYTES: u64 = 8 << 20;

pub(super) fn sanitize_bake_scale(scale: f64) -> f64 {
    if !scale.is_finite() || scale >= 1.0 {
        1.0
    } else {
        scale.clamp(0.25, 1.0)
    }
}

/// What a group does to its picture, in output pixels.
#[derive(Debug, Clone, PartialEq)]
pub struct Look {
    /// The rounded rectangle it is cut to.
    pub clip: Option<(Rectangle<f64, Physical>, Radii)>,
    /// The deviation of its blur, across and down.
    pub blur: (f64, f64),
    pub brightness: f32,
    pub saturation: f32,
    /// Topmost first.
    pub shadows: Vec<Cast>,
    /// How far in from its clip's left, right, top and bottom what reaches
    /// past them fades out.
    pub fade: [f32; 4],
    pub opacity: f32,
}

impl Look {
    #[expect(
        clippy::float_cmp,
        reason = "1 is exactly what leaves a colour as it is; anything else changes it"
    )]
    pub fn colored(&self) -> bool {
        self.brightness != 1.0 || self.saturation != 1.0
    }

    /// Whether it does nothing to the picture but fade it.
    pub fn plain(&self) -> bool {
        self.clip.is_none() && !self.blurred() && !self.colored() && self.shadows.is_empty()
    }

    /// Whether it only cuts and fades what is in it, which its picture's
    /// tiles can each do as they are drawn.
    pub fn cut_only(&self) -> bool {
        self.clip.is_some() && !self.blurred() && !self.colored() && self.shadows.is_empty()
    }

    fn blurred(&self) -> bool {
        self.blur.0 > 0.0 || self.blur.1 > 0.0
    }

    /// How far past what is drawn its blur and shadows may show, in whole
    /// pixels.
    pub fn spill(&self) -> i32 {
        (self.reach().ceil() as i32)
            .saturating_add(self.moved().ceil() as i32)
            .min(i32::MAX / 4)
    }

    fn reach(&self) -> f64 {
        self.shadows
            .iter()
            .map(|shadow| {
                let (x, y) = shadow.through(self.blur);
                REACH * clamped_deviation(x.max(y))
            })
            .fold(
                REACH * clamped_deviation(self.blur.0.max(self.blur.1)),
                f64::max,
            )
    }

    fn moved(&self) -> f64 {
        self.shadows
            .iter()
            .map(|shadow| shadow.offset.0.abs().max(shadow.offset.1.abs()))
            .fold(0.0, f64::max)
    }

    fn halvings(&self) -> u32 {
        self.shadows
            .iter()
            .map(|shadow| {
                let (x, y) = shadow.through(self.blur);
                halvings(x.max(y))
            })
            .fold(halvings(self.blur.0.max(self.blur.1)), u32::max)
    }

    fn passes(&self) -> Self {
        Self {
            opacity: 1.0,
            ..self.clone()
        }
    }
}

/// A shadow cast by a group's picture: its shape moved, blurred and
/// colored.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cast {
    pub offset: (f64, f64),
    pub deviation: (f64, f64),
    /// Premultiplied.
    pub color: [f32; 4],
}

impl Cast {
    fn through(&self, blur: (f64, f64)) -> (f64, f64) {
        (
            self.deviation.0.hypot(blur.0),
            self.deviation.1.hypot(blur.1),
        )
    }
}

#[derive(Debug)]
struct RunLayer {
    run: u64,
    layer: Layer,
    used: Instant,
    frame: u64,
}

/// The pictures of a canvas' groups, by node and run, and when each was
/// last drawn through. A group with glass in it is pictured in runs, what
/// is under each pane apart from what is over it.
#[derive(Debug, Default)]
pub struct Layers {
    by_node: HashMap<NodeId, Vec<RunLayer>>,
    frame: u64,
    touched: Vec<(NodeId, u64)>,
}

impl Layers {
    pub(super) fn begin_frame(&mut self) {
        self.frame = self.frame.wrapping_add(1);
        self.touched.clear();
    }

    pub(super) fn touched_len(&self) -> usize {
        self.touched.len()
    }

    pub(super) fn touched_since(&self, since: usize) -> Vec<(NodeId, u64)> {
        self.touched[since..].to_vec()
    }

    pub(super) fn has_all(&self, active: &[(NodeId, u64)]) -> bool {
        active.iter().all(|&(id, run)| {
            self.by_node
                .get(&id)
                .is_some_and(|runs| runs.iter().any(|entry| entry.run == run))
        })
    }

    pub(super) fn touch_entries(&mut self, active: &[(NodeId, u64)], now: Instant) {
        let frame = self.frame;
        for &(id, run) in active {
            if let Some(runs) = self.by_node.get_mut(&id)
                && let Some(entry) = runs.iter_mut().find(|entry| entry.run == run)
            {
                entry.used = now;
                entry.frame = frame;
                self.touched.push((id, run));
            }
        }
    }

    pub(super) fn get(&self, id: NodeId, run: u64) -> Option<&Layer> {
        self.by_node
            .get(&id)?
            .iter()
            .find(|entry| entry.run == run)
            .map(|entry| &entry.layer)
    }

    /// The picture of run `run` of the group `id`, drawn through `now`.
    pub fn of(&mut self, id: NodeId, run: u64, now: Instant) -> &mut Layer {
        let frame = self.frame;
        let runs = self.by_node.entry(id).or_default();
        let pos = if let Some(pos) = runs.iter().position(|entry| entry.run == run) {
            pos
        } else {
            runs.push(RunLayer {
                run,
                layer: Layer::default(),
                used: now,
                frame,
            });
            runs.len() - 1
        };
        let entry = &mut runs[pos];
        entry.used = now;
        entry.frame = frame;
        self.touched.push((id, run));
        &mut entry.layer
    }

    pub(super) fn remove_node(&mut self, id: NodeId) {
        self.by_node.remove(&id);
    }

    /// When the first picture not drawn through since is let go of, kept
    /// `kept_for` after it last was.
    pub fn until(&self, kept_for: Duration) -> Option<Instant> {
        self.by_node
            .values()
            .flatten()
            .map(|entry| entry.used + kept_for)
            .min()
    }

    /// Lets go of the pictures not drawn through for `kept_for`, of
    /// groups that may draw through them again soon, as a card opened
    /// again does.
    pub fn let_go(&mut self, now: Instant, kept_for: Duration) {
        self.by_node.retain(|_, runs| {
            runs.retain(|entry| now.saturating_duration_since(entry.used) < kept_for);
            !runs.is_empty()
        });
    }

    pub(super) fn evict_inactive(&mut self, now: Instant, kept_for: Duration, max_bytes: u64) {
        self.let_go(now, kept_for);
        let frame = self.frame;
        let mut inactive: Vec<(Instant, NodeId, u64, u64)> = self
            .by_node
            .iter()
            .flat_map(|(&id, runs)| {
                runs.iter()
                    .filter(move |entry| entry.frame != frame)
                    .map(move |entry| (entry.used, id, entry.run, entry.layer.bytes()))
            })
            .collect();
        let mut inactive_bytes = inactive
            .iter()
            .map(|&(_, _, _, bytes)| bytes)
            .fold(0u64, u64::saturating_add);
        if inactive_bytes <= max_bytes {
            return;
        }
        inactive.sort_by_key(|&(used, id, run, _)| (used, id.0, run));
        for (_, id, run, bytes) in inactive {
            if inactive_bytes <= max_bytes {
                break;
            }
            self.remove_run(id, run);
            inactive_bytes = inactive_bytes.saturating_sub(bytes);
        }
    }

    fn remove_run(&mut self, id: NodeId, run: u64) {
        let Some(runs) = self.by_node.get_mut(&id) else {
            return;
        };
        runs.retain(|entry| entry.run != run);
        if runs.is_empty() {
            self.by_node.remove(&id);
        }
    }

    pub(super) fn active_keys(&self) -> Vec<(NodeId, u64)> {
        let frame = self.frame;
        self.by_node
            .iter()
            .flat_map(|(&id, runs)| {
                runs.iter()
                    .filter(move |entry| entry.frame == frame)
                    .map(move |entry| (id, entry.run))
            })
            .collect()
    }

    pub(super) fn touch_active(
        &mut self,
        active: &[(NodeId, u64)],
        now: Instant,
        kept_for: Duration,
        max_inactive_bytes: u64,
    ) {
        self.begin_frame();
        let frame = self.frame;
        for &(id, run) in active {
            if let Some(runs) = self.by_node.get_mut(&id)
                && let Some(entry) = runs.iter_mut().find(|entry| entry.run == run)
            {
                entry.used = now;
                entry.frame = frame;
            }
        }
        self.evict_inactive(now, kept_for, max_inactive_bytes);
    }
}

/// One group's picture, and what is made of it.
#[derive(Debug, Default)]
pub struct Layer {
    ids: Ids,
    drawn: Option<Drawn>,
    passes: Option<Passes>,
    flat: Option<Flat>,
    tiles: HashMap<(i32, i32), Tile>,
    kept: Option<(Source, Point<i32, Physical>, [f32; 4])>,
    /// The tiles found to hold nothing, since it was kept.
    empty: HashSet<(i32, i32)>,
}

/// What a group's tiles are drawn from, but for where it is: tiles drawn
/// from the same hold the same, moved with it by whole pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Source {
    /// The tree's mark on the group, for it and all in it.
    pub changed: u64,
    /// How many times the fonts and images, and the icons, had changed.
    pub resources: u64,
    /// Hash of live image slot generations referenced inside this group, or 0.
    pub slot_stamp: u64,
    pub icons: u64,
    pub hinting: Hinting,
    /// Its scale on the output, across and down.
    pub scale: (f64, f64),
    /// Where the canvas starts within an output pixel.
    pub within_pixel: (f64, f64),
    pub target: Target,
    pub display: bool,
    /// Whether corners were circular arcs.
    pub simple_corners: bool,
    /// Framing glass-pane run tag when a tiled group is split across glass
    /// panes; `None` for single-run groups without glass.
    pub run_tag: Option<u64>,
}

#[derive(Debug)]
struct Tile {
    id: Id,
    drawn: Drawn,
    opaque: Vec<Rectangle<i32, Physical>>,
}

#[derive(Debug, Default)]
struct Ids {
    picture: Id,
    flat: Id,
    shadows: Vec<Id>,
}

#[derive(Debug)]
struct Drawn {
    texture: Texture,
    tracker: Tracker<Texture>,
    kept: bool,
    simple_corners: bool,
    history: Rc<History>,
}

impl Drawn {
    fn new(
        renderer: &mut Renderer,
        size: Size<i32, Physical>,
        what: &'static str,
    ) -> Result<Self, VulkanError> {
        Ok(Self {
            texture: gpu::texture(renderer, what, (size.w, size.h))?,
            tracker: Tracker::default(),
            kept: false,
            simple_corners: renderer.simple_corners,
            history: Rc::new(History::default()),
        })
    }

    fn size(&self) -> Size<i32, Physical> {
        let (width, height) = self.texture.size();
        Size::from((width.cast_signed(), height.cast_signed()))
    }

    fn update(
        &mut self,
        renderer: &mut Renderer,
        elements: Vec<OutputElement>,
    ) -> Result<bool, VulkanError> {
        self.update_in(renderer, elements, self.size())
    }

    fn update_in(
        &mut self,
        renderer: &mut Renderer,
        elements: Vec<OutputElement>,
        scene_size: Size<i32, Physical>,
    ) -> Result<bool, VulkanError> {
        let tex_size = self.size();
        if self.simple_corners != renderer.simple_corners {
            self.tracker.reset();
            self.kept = false;
            self.simple_corners = renderer.simple_corners;
        }
        let age = usize::from(self.kept);
        self.kept = false;
        let drawn = self.tracker.frame(elements, scene_size, age, [0.0; 4]);
        if drawn.is_empty() {
            self.kept = true;
            return Ok(false);
        }
        let mut frame = renderer.frame(&self.texture, self.texture.size())?;
        scene::draw(&mut frame, &drawn, scene_size, Transform::Normal, [0.0; 4])?;
        frame.record()?;
        self.kept = true;
        let damage = if scene_size == tex_size {
            drawn
                .damage
                .iter()
                .map(|rect| {
                    Rectangle::new(
                        (rect.loc.x, rect.loc.y).into(),
                        (rect.size.w, rect.size.h).into(),
                    )
                })
                .collect()
        } else {
            vec![Rectangle::from_size(Size::from((tex_size.w, tex_size.h)))]
        };
        self.history.changed(damage);
        Ok(true)
    }
}

#[derive(Debug)]
struct Flat {
    texture: Texture,
    history: Rc<History>,
}

fn sampled_area(
    texture: &Texture,
    history: &Rc<History>,
    size: Size<i32, Physical>,
    shift: (f64, f64),
) -> Sampled<Texture> {
    Sampled {
        image: texture.clone(),
        src: Rectangle::new(
            (-shift.0, -shift.1).into(),
            (f64::from(size.w), f64::from(size.h)).into(),
        ),
        transform: Transform::Normal,
        content: Some(Content::of(history)),
    }
}

fn sampled(texture: &Texture, history: &Rc<History>, shift: (f64, f64)) -> Sampled<Texture> {
    let (width, height) = texture.size();
    sampled_area(
        texture,
        history,
        Size::from((width.cast_signed(), height.cast_signed())),
        shift,
    )
}

fn fits_whole_backing(
    current: Size<i32, Physical>,
    needed: Size<i32, Physical>,
    bounds: Size<i32, Physical>,
) -> bool {
    if current.w < needed.w || current.h < needed.h {
        return false;
    }
    if current.w > bounds.w.max(needed.w) || current.h > bounds.h.max(needed.h) {
        return false;
    }
    let current_px = i64::from(current.w) * i64::from(current.h);
    let needed_px = i64::from(needed.w) * i64::from(needed.h);
    current_px
        <= needed_px
            .saturating_mul(WHOLE_MAX_OVERSIZE)
            .max(WHOLE_REUSE_FLOOR_PIXELS)
}

fn whole_backing_size(
    needed: Size<i32, Physical>,
    previous: Option<Size<i32, Physical>>,
    bounds: Size<i32, Physical>,
) -> Size<i32, Physical> {
    let Some(prev) = previous else {
        return needed;
    };
    let grow = |side: i32, was: i32, limit: i32| {
        let rounded = side.saturating_add(WHOLE_STEP - 1) / WHOLE_STEP * WHOLE_STEP;
        let target = if side > was {
            was.saturating_mul(2).max(rounded)
        } else {
            rounded
        };
        if limit >= side {
            target.min(limit)
        } else {
            target
        }
    };
    Size::from((
        grow(needed.w, prev.w, bounds.w),
        grow(needed.h, prev.h, bounds.h),
    ))
}

impl Layer {
    pub(super) fn bytes(&self) -> u64 {
        let drawn = self.drawn.as_ref().map_or(0, |d| d.texture.bytes());
        let passes = self.passes.as_ref().map_or(0, Passes::bytes);
        let flat = self.flat.as_ref().map_or(0, |f| f.texture.bytes());
        let tiles = self
            .tiles
            .values()
            .map(|tile| tile.drawn.texture.bytes())
            .fold(0u64, u64::saturating_add);
        drawn
            .saturating_add(passes)
            .saturating_add(flat)
            .saturating_add(tiles)
    }

    /// The group's elements, topmost first, from what is in it, topmost
    /// first: drawn into its picture, and what its look makes of it, over
    /// only what of the output may show within `bounds`; in one picture
    /// drawn whole when `whole`, for it to be scaled. Its picture is held
    /// for `what`.
    ///
    /// # Errors
    /// When the GPU has no memory for what it draws into, or fails.
    pub fn elements(
        &mut self,
        renderer: &mut Renderer,
        inner: Vec<OutputElement>,
        look: &Look,
        (bounds, whole): (Rectangle<i32, Physical>, bool),
        what: &'static str,
    ) -> Result<Vec<OutputElement>, VulkanError> {
        self.tiles.clear();
        self.kept = None;
        self.empty.clear();
        let Some(area) = area(&inner, look, bounds) else {
            *self = Self {
                ids: std::mem::take(&mut self.ids),
                ..Self::default()
            };
            return Ok(Vec::new());
        };
        let reuse_whole = whole && look.plain();
        let drawn = match &mut self.drawn {
            Some(drawn)
                if drawn.size() == area.size
                    || (reuse_whole
                        && fits_whole_backing(drawn.size(), area.size, bounds.size)) =>
            {
                drawn
            }
            unfit => {
                let target_size = if reuse_whole {
                    whole_backing_size(area.size, unfit.as_ref().map(Drawn::size), bounds.size)
                } else {
                    area.size
                };
                unfit.insert(Drawn::new(renderer, target_size, what)?)
            }
        };
        let offset = Point::from((-area.loc.x, -area.loc.y));
        let moved = inner
            .into_iter()
            .map(|element| element.moved(offset))
            .collect();
        let mut changed = drawn.update(renderer, moved)?;
        if look.plain() {
            self.passes = None;
        } else {
            let stale = self.passes.as_ref().is_none_or(|passes| {
                passes.look != look.passes()
                    || passes.size != area.size
                    || passes.simple_corners != renderer.simple_corners
            });
            if stale {
                self.passes = Some(Passes::new(renderer, look, area.size)?);
            }
            if let Some(passes) = &mut self.passes
                && (changed || stale)
            {
                passes.run(renderer, &drawn.texture, area)?;
                changed = true;
            }
        }
        self.ids.shadows.resize_with(look.shadows.len(), Id::new);
        let passes = self.passes.as_ref();
        let mut elements = vec![picture(self.ids.picture, passes, drawn, look, area)];
        if let Some(passes) = passes {
            elements.extend(shadows(&self.ids.shadows, passes, drawn, look, area));
        }
        let plain = elements.len() == 1 && matches!(elements[0].draw, Draw::Texture(_));
        if look.opacity >= 1.0 && (!whole || plain) {
            self.flat = None;
            return Ok(elements);
        }
        if elements.len() == 1 && (!whole || plain) {
            self.flat = None;
            elements[0].alpha = look.opacity;
            return Ok(elements);
        }
        self.flatten(renderer, elements, look.opacity, changed)
    }

    pub(super) fn elements_scaled(
        &mut self,
        renderer: &mut Renderer,
        inner: Vec<OutputElement>,
        look: &Look,
        (bounds, whole): (Rectangle<i32, Physical>, bool),
        bake_scale: f64,
        what: &'static str,
    ) -> Result<Vec<OutputElement>, VulkanError> {
        let bake_scale = sanitize_bake_scale(bake_scale);
        if whole && look.plain() {
            let Some(area) = area(&inner, look, bounds) else {
                *self = Self {
                    ids: std::mem::take(&mut self.ids),
                    ..Self::default()
                };
                return Ok(Vec::new());
            };
            let tex_size = tiles::scaled_tex_size(area.size, bake_scale);
            let grid = tiles::stretched_tile_grid(tex_size);
            if grid != (1, 1) {
                return self.elements_plain_tiled(
                    renderer,
                    &inner,
                    area,
                    (grid, bake_scale, look.opacity),
                    what,
                );
            }
            if bake_scale < 1.0 {
                return self.elements_plain_scaled(
                    renderer,
                    inner,
                    area,
                    (tex_size, look.opacity),
                    what,
                );
            }
        }
        self.elements(renderer, inner, look, (bounds, whole), what)
    }

    fn flatten(
        &mut self,
        renderer: &mut Renderer,
        elements: Vec<OutputElement>,
        opacity: f32,
        changed: bool,
    ) -> Result<Vec<OutputElement>, VulkanError> {
        let Some(whole) = elements
            .iter()
            .map(|element| element.geometry)
            .reduce(Rectangle::merge)
        else {
            return Ok(Vec::new());
        };
        let size = (whole.size.w, whole.size.h);
        let fits = self.flat.as_ref().is_some_and(|flat| {
            let (width, height) = flat.texture.size();
            (width.cast_signed(), height.cast_signed()) == size
        });
        if !fits {
            self.flat = Some(Flat {
                texture: gpu::texture(renderer, "group faded whole", size)?,
                history: Rc::new(History::default()),
            });
        }
        let Some(flat) = &self.flat else {
            return Ok(Vec::new());
        };
        if changed || !fits {
            let offset = Point::from((-whole.loc.x, -whole.loc.y));
            let moved = elements
                .into_iter()
                .map(|element| element.moved(offset))
                .collect();
            scene::record_into(
                renderer,
                &flat.texture,
                moved,
                whole.size,
                Transform::Normal,
                [0.0; 4],
            )?;
            flat.history
                .changed(vec![Rectangle::from_size(Size::from(size))]);
        }
        let mut element = Element::new(
            self.ids.flat,
            whole,
            Draw::Texture(sampled(&flat.texture, &flat.history, (0.0, 0.0))),
        );
        element.alpha = opacity;
        Ok(vec![element])
    }
}

fn area(
    inner: &[OutputElement],
    look: &Look,
    bounds: Rectangle<i32, Physical>,
) -> Option<Rectangle<i32, Physical>> {
    let reach = look.reach().ceil() as i32;
    let seen = grown(bounds, look.spill());
    let mut extent = inner
        .iter()
        .filter_map(OutputElement::area)
        .reduce(Rectangle::merge)?
        .intersection(seen)?;
    if let Some((clip, _)) = look.clip {
        extent = extent.intersection(clip.to_i32_up())?;
    }
    let texel = 1_i32 << look.halvings();
    let room = grown(extent, reach);
    let align = |side: i32| side.saturating_add(texel - 1) / texel * texel;
    Some(Rectangle::new(
        room.loc,
        (align(room.size.w), align(room.size.h)).into(),
    ))
}

#[cfg(test)]
mod tests;
