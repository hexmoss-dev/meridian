//! What is behind one glass surface on one output: drawn again on its own
//! where it changed, and blurred again only then.

use std::rc::Rc;

use drm_fourcc::DrmFourcc;
use meridian_vulkan::{Renderer, Texture, VulkanError};

use super::chain::Chain;
use crate::{
    OutputElement,
    geometry::{Buffer, Physical, Point, Rectangle, Size, Transform},
    gpu,
    scene::{self, History, Tracker},
};

pub const HALVED_FROM: u32 = 4;

#[derive(Debug)]
enum Storage {
    Full {
        damage: Box<Tracker<Texture>>,
        behind: Texture,
        chain: Option<Chain>,
    },
    Solid {
        color: [u32; 4],
        behind: Texture,
        blurred: Texture,
    },
}

#[derive(Debug)]
pub struct Backdrop {
    /// Where on the output it is, in its pixels.
    pub area: Rectangle<i32, Physical>,
    /// How many times it is halved, and how far each pass spreads.
    pub halvings: u32,
    pub spread: f32,
    storage: Storage,
    behind_history: Rc<History>,
    drawn: bool,
    valid: Option<Rectangle<i32, Physical>>,
    clean: Option<Rectangle<i32, Physical>>,
    last_clear: Option<[u32; 4]>,
    last_below: usize,
    /// Changes each time the blur does.
    pub history: Rc<History>,
}

impl Backdrop {
    /// A backdrop of `area`, blurred by `halvings` halvings each spreading
    /// `spread` of its usual reach.
    ///
    /// # Errors
    /// When the GPU has no memory for its pictures.
    pub fn new(
        renderer: &mut Renderer,
        area: Rectangle<i32, Physical>,
        (halvings, spread): (u32, f32),
    ) -> Result<Self, VulkanError> {
        Self::with_format(renderer, area, (halvings, spread), DrmFourcc::Abgr8888)
    }

    /// As [`Self::new`], allocating the unblurred backdrop in `fourcc` (for
    /// example FP16 for HDR displays to avoid 8-bit banding).
    ///
    /// # Errors
    /// When the GPU has no memory for its pictures.
    pub fn with_format(
        renderer: &mut Renderer,
        area: Rectangle<i32, Physical>,
        (halvings, spread): (u32, f32),
        fourcc: DrmFourcc,
    ) -> Result<Self, VulkanError> {
        let behind = gpu::texture_of(
            renderer,
            "glass backdrop",
            fourcc,
            (area.size.w, area.size.h),
        )?;
        let chain = if halvings == 0 && spread <= 0.0 {
            None
        } else {
            Some(Chain::new(
                renderer,
                area.size,
                halvings,
                spread,
                halvings < HALVED_FROM,
            )?)
        };
        Ok(Self {
            area,
            halvings,
            spread,
            storage: Storage::Full {
                damage: Box::default(),
                behind,
                chain,
            },
            behind_history: Rc::new(History::default()),
            drawn: false,
            valid: None,
            clean: None,
            last_clear: None,
            last_below: 0,
            history: Rc::new(History::default()),
        })
    }

    /// A uniform-solid backdrop backed by cached 1x1 textures with zero full-size
    /// backdrop allocation and zero Kawase blur passes.
    pub fn solid(
        area: Rectangle<i32, Physical>,
        (halvings, spread): (u32, f32),
        color: [f32; 4],
        behind: Texture,
        blurred: Texture,
    ) -> Self {
        Self {
            area,
            halvings,
            spread,
            storage: Storage::Solid {
                color: color.map(f32::to_bits),
                behind,
                blurred,
            },
            behind_history: Rc::new(History::default()),
            drawn: true,
            valid: None,
            clean: None,
            last_clear: None,
            last_below: 0,
            history: Rc::new(History::default()),
        }
    }

    /// Whether this backdrop can serve `blur` in place (same mode: lens,
    /// full-resolution Gaussian, or down-pyramid) without reallocating `behind`.
    #[must_use]
    pub fn can_serve_blur(&self, (halvings, spread): (u32, f32)) -> bool {
        if self.halvings == 0 && self.spread <= 0.0 {
            halvings == 0 && spread <= 0.0
        } else if self.halvings == 0 {
            halvings == 0 && spread > 0.0
        } else {
            halvings > 0
        }
    }

    /// Updates `(halvings, spread)` in place without reallocating `behind` or
    /// existing pyramid levels. Returns `Ok(true)` when served in place.
    ///
    /// # Errors
    /// When extending the pyramid or re-blurring a Gaussian chain fails.
    pub fn set_blur(
        &mut self,
        renderer: &mut Renderer,
        (halvings, spread): (u32, f32),
    ) -> Result<bool, VulkanError> {
        if (self.halvings, self.spread) == (halvings, spread) {
            return Ok(true);
        }
        if !self.can_serve_blur((halvings, spread)) {
            return Ok(false);
        }
        let Storage::Full {
            behind,
            chain: Some(chain),
            ..
        } = &mut self.storage
        else {
            self.halvings = halvings;
            self.spread = spread;
            return Ok(true);
        };
        if halvings > 0 {
            if halvings > chain.levels() {
                chain.extend_levels(renderer, halvings, self.drawn)?;
            }
            if !chain.set_blur(halvings, spread) {
                return Ok(false);
            }
            self.halvings = halvings;
            self.spread = spread;
            if self.drawn {
                let changed = chain.reblur_up(renderer)?;
                self.history.changed(buffer_rects(changed));
            }
            return Ok(true);
        }
        if !chain.set_blur(0, spread) {
            return Ok(false);
        }
        self.halvings = 0;
        self.spread = spread;
        if self.drawn {
            let (bw, bh) = behind.size();
            let whole = Rectangle::from_size((bw.cast_signed(), bh.cast_signed()).into());
            let changed = chain.blur(renderer, behind, &[whole])?;
            self.history.changed(buffer_rects(changed));
        }
        Ok(true)
    }

    /// Whether this backdrop uses the 1x1 uniform-solid fast path.
    pub fn is_solid(&self) -> bool {
        matches!(self.storage, Storage::Solid { .. })
    }

    /// Whether this backdrop currently holds a completed draw/blur pass.
    pub const fn is_drawn(&self) -> bool {
        self.drawn
    }

    /// Output-space rectangle of pixels currently populated and blurred in this
    /// backdrop (a subset of `self.area` when an oversized backdrop drew only
    /// a smaller `within` region).
    pub fn valid_area(&self) -> Rectangle<i32, Physical> {
        match self.valid {
            Some(valid) => Rectangle::new(self.area.loc + valid.loc, valid.size),
            None => self.area,
        }
    }

    /// Updates a uniform-solid backdrop's area and color in place without
    /// running any render or blur pass; bumps history only when the color
    /// changes.
    pub fn update_solid(
        &mut self,
        area: Rectangle<i32, Physical>,
        color: [f32; 4],
        behind: Texture,
        blurred: Texture,
    ) -> bool {
        self.area = area;
        let bits = color.map(f32::to_bits);
        if let Storage::Solid {
            color: prev,
            behind: prev_behind,
            blurred: prev_blurred,
        } = &mut self.storage
        {
            if *prev == bits {
                return false;
            }
            *prev = bits;
            *prev_behind = behind;
            *prev_blurred = blurred;
            self.behind_history
                .changed(vec![Rectangle::from_size((1, 1).into())]);
            self.history
                .changed(vec![Rectangle::from_size((1, 1).into())]);
            return true;
        }
        self.storage = Storage::Solid {
            color: bits,
            behind,
            blurred,
        };
        self.drawn = true;
        self.valid = None;
        self.clean = None;
        self.last_clear = None;
        self.behind_history
            .changed(vec![Rectangle::from_size((1, 1).into())]);
        self.history
            .changed(vec![Rectangle::from_size((1, 1).into())]);
        true
    }

    /// The same, drawn into a texture `size` large and halved `halvings`
    /// times, to be measured.
    ///
    /// # Errors
    /// When the GPU has no memory for its pictures.
    pub fn halved(
        renderer: &mut Renderer,
        area: Rectangle<i32, Physical>,
        size: Size<i32, Physical>,
        halvings: u32,
    ) -> Result<Self, VulkanError> {
        let size = Size::from((size.w.max(1), size.h.max(1)));
        let behind = gpu::texture(renderer, "gauge backdrop", (size.w, size.h))?;
        let chain = Some(Chain::halving(renderer, size, halvings)?);
        Ok(Self {
            area,
            halvings,
            spread: 0.0,
            storage: Storage::Full {
                damage: Box::default(),
                behind,
                chain,
            },
            behind_history: Rc::new(History::default()),
            drawn: false,
            valid: None,
            clean: None,
            last_clear: None,
            last_below: 0,
            history: Rc::new(History::default()),
        })
    }

    /// Moves it to `area`, as large as it is: what is behind is drawn and
    /// blurred again whole at the next update, into the textures it has.
    pub fn move_to(&mut self, area: Rectangle<i32, Physical>) {
        debug_assert_eq!(area.size, self.area.size, "a backdrop keeps its size");
        self.area = area;
        if let Storage::Full { damage, .. } = &mut self.storage {
            **damage = Tracker::default();
            self.drawn = false;
            self.valid = None;
            self.clean = None;
            self.last_clear = None;
        }
    }

    /// Shifts its output position by `delta` while preserving its rendered
    /// backdrop, blur chain, and damage tracker. Valid when every element
    /// behind this backdrop translated rigidly by `delta` (for example, an
    /// intra-window glass pane on a moving window).
    pub fn shift_by(&mut self, delta: Point<i32, Physical>) {
        self.area.loc += delta;
    }

    /// Draws what changed of what is `below` the glass within `within`, and
    /// blurs it again if anything did: whether it did.
    ///
    /// # Errors
    /// When the GPU has no memory for what it draws into, or fails.
    pub fn update(
        &mut self,
        renderer: &mut Renderer,
        below: &[OutputElement],
        within: Rectangle<i32, Physical>,
        clear: [f32; 4],
    ) -> Result<bool, VulkanError> {
        let Storage::Full {
            damage,
            behind,
            chain,
        } = &mut self.storage
        else {
            return Ok(false);
        };
        let area = self.area;
        let Some(within) = within.intersection(area) else {
            return Ok(false);
        };
        let offset = Point::from((-area.loc.x, -area.loc.y));
        let mut clipped = Vec::with_capacity(self.last_below);
        for element in below {
            if element.area().is_some_and(|bounds| bounds.overlaps(within)) {
                clipped.push(element.clone().clipped(within).moved(offset));
            }
        }
        self.last_below = clipped.len();
        let age = usize::from(self.drawn);
        self.drawn = false;
        let local_area = Rectangle::from_size(self.area.size);
        let local_within = Rectangle::new(within.loc + offset, within.size);
        let clear_bits = clear.map(f32::to_bits);
        let guard = guard_rect(local_within, local_area, (self.halvings, self.spread));
        let stale_border = guard_clear_rects(
            local_within,
            guard,
            local_area,
            age == 0 || self.last_clear != Some(clear_bits),
            GuardHistory {
                valid: self.valid,
                clean: self.clean,
            },
        );
        let mut drawn = damage.frame(clipped, self.area.size, age, clear);
        let skipped_outside = restrict_drawn_to_within(&mut drawn, local_within, self.valid);
        if !stale_border.is_empty() {
            drawn.damage.extend(stale_border.iter().copied());
            drawn.clear.extend(stale_border);
        }
        if drawn.is_empty() {
            self.drawn = true;
            if skipped_outside {
                self.valid = Some(local_within);
                self.clean = Some(guard);
            }
            self.last_clear = Some(clear_bits);
            return Ok(false);
        }
        let mut frame = renderer.frame(behind, behind.size())?;
        scene::draw(&mut frame, &drawn, self.area.size, Transform::Normal, clear)?;
        frame.record()?;
        let blurred = if let Some(chain) = chain {
            let (bw, bh) = behind.size();
            let behind_size = Size::from((bw.cast_signed(), bh.cast_signed()));
            let behind_damage: Vec<_> = drawn
                .damage
                .iter()
                .filter_map(|&rect| {
                    scene::scale_rect(rect, self.area.size, behind_size).map(|(scaled, _)| scaled)
                })
                .collect();
            chain.blur(renderer, behind, &behind_damage)?
        } else {
            drawn.damage.clone()
        };
        self.drawn = true;
        self.last_clear = Some(clear_bits);
        if local_within == local_area {
            self.valid = None;
            self.clean = None;
        } else {
            self.valid = Some(local_within);
            self.clean = Some(guard);
        }
        self.behind_history
            .changed(buffer_rects(drawn.damage.iter().copied()));
        self.history.changed(buffer_rects(blurred));
        Ok(true)
    }

    /// What is behind the glass before blurring, in physical pixels over
    /// `self.area`, and its change history.
    pub fn behind(&self) -> (&Texture, &Rc<History>) {
        let behind = match &self.storage {
            Storage::Full { behind, .. } | Storage::Solid { behind, .. } => behind,
        };
        (behind, &self.behind_history)
    }

    /// The blur, in light, as large as the area, or half as large from
    /// `HALVED_FROM` halvings. For a clear optical lens (`halvings == 0`
    /// and `spread <= 0.0`), returns the unblurred gamma-encoded backdrop
    /// directly without allocating a blur chain.
    pub fn blurred(&self) -> &Texture {
        match &self.storage {
            Storage::Full { behind, chain, .. } => chain.as_ref().map_or(behind, Chain::blurred),
            Storage::Solid { blurred, .. } => blurred,
        }
    }

    /// Its smallest halving, in light, or the unblurred backdrop when no
    /// blur chain was allocated.
    pub fn smallest(&self) -> &Texture {
        match &self.storage {
            Storage::Full { behind, chain, .. } => chain.as_ref().map_or(behind, Chain::smallest),
            Storage::Solid { blurred, .. } => blurred,
        }
    }
}

fn guard_rect(
    local_within: Rectangle<i32, Physical>,
    local_area: Rectangle<i32, Physical>,
    (halvings, spread): (u32, f32),
) -> Rectangle<i32, Physical> {
    let reach = crate::glass::reach(halvings, spread);
    if reach <= 0 {
        return local_within;
    }
    crate::glass::grown(local_within, reach)
        .intersection(local_area)
        .unwrap_or(local_within)
}

#[derive(Clone, Copy)]
struct GuardHistory {
    valid: Option<Rectangle<i32, Physical>>,
    clean: Option<Rectangle<i32, Physical>>,
}

fn guard_clear_rects(
    local_within: Rectangle<i32, Physical>,
    guard: Rectangle<i32, Physical>,
    local_area: Rectangle<i32, Physical>,
    reset: bool,
    previous: GuardHistory,
) -> Vec<Rectangle<i32, Physical>> {
    let border = Rectangle::subtract_rects_many([guard], [local_within]);
    if border.is_empty() || reset {
        return border;
    }
    let valid_region = previous.valid.unwrap_or(local_area);
    let clean_region = previous.clean.unwrap_or(local_area);
    let already_clear = Rectangle::subtract_rects_many([clean_region], [valid_region]);
    Rectangle::subtract_rects_many(border, already_clear)
}

fn clip_rects_to(rects: &mut Vec<Rectangle<i32, Physical>>, bounds: Rectangle<i32, Physical>) {
    rects.retain_mut(|rect| match rect.intersection(bounds) {
        Some(clipped) => {
            *rect = clipped;
            true
        }
        None => false,
    });
}

fn restrict_drawn_to_within(
    drawn: &mut scene::Drawn<'_, Texture>,
    local_within: Rectangle<i32, Physical>,
    prev_valid: Option<Rectangle<i32, Physical>>,
) -> bool {
    let skipped_outside = drawn
        .damage
        .iter()
        .any(|rect| !local_within.contains_rect(*rect));
    if skipped_outside {
        clip_rects_to(&mut drawn.damage, local_within);
        clip_rects_to(&mut drawn.clear, local_within);
        for (_, rects) in &mut drawn.draws {
            clip_rects_to(rects, local_within);
        }
        drawn.draws.retain(|(_, rects)| !rects.is_empty());
    }
    if let Some(prev) = prev_valid
        && !prev.contains_rect(local_within)
    {
        let missing = Rectangle::subtract_rects_many([local_within], [prev]);
        let unpainted = Rectangle::subtract_rects_many(missing, drawn.damage.iter().copied());
        drawn.damage.extend(unpainted.iter().copied());
        drawn.clear.extend(unpainted);
    }
    skipped_outside
}

fn buffer_rects(
    rects: impl IntoIterator<Item = Rectangle<i32, Physical>>,
) -> Vec<Rectangle<i32, Buffer>> {
    rects
        .into_iter()
        .map(|rect| {
            Rectangle::new(
                (rect.loc.x, rect.loc.y).into(),
                (rect.size.w, rect.size.h).into(),
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        gpu::testing::Gpu,
        scene::{Draw, Element, Id},
    };

    #[test]
    fn changes_outside_within_do_not_redraw_or_reblur_backdrop() {
        let mut gpu = Gpu::any().expect("a GPU");
        let area = Rectangle::new((0, 0).into(), (128, 128).into());
        let needed = Rectangle::new((0, 0).into(), (128, 64).into());
        let mut backdrop = Backdrop::new(&mut gpu.renderer, area, (2, 1.0)).expect("backdrop");
        let bg = Element::new(Id::new(), area, Draw::Solid([0.1, 0.2, 0.3, 1.0]));
        let window_id = Id::new();
        let win_a = Element::new(
            window_id,
            Rectangle::new((0, 80).into(), (128, 48).into()),
            Draw::Solid([1.0, 0.0, 0.0, 1.0]),
        );
        assert!(
            backdrop
                .update(&mut gpu.renderer, &[win_a, bg.clone()], needed, [0.0; 4])
                .expect("first update")
        );

        // Window changes inside unused SLACK margin (y=80..128, outside needed y=0..64).
        let win_b = Element::new(
            window_id,
            Rectangle::new((0, 80).into(), (128, 48).into()),
            Draw::Solid([0.0, 1.0, 0.0, 1.0]),
        );
        assert!(
            !backdrop
                .update(
                    &mut gpu.renderer,
                    &[win_b.clone(), bg.clone()],
                    needed,
                    [0.0; 4]
                )
                .expect("slack-only change skipped")
        );

        // Once needed expands to cover y=0..96, the backdrop updates for the newly exposed strip.
        let grown = Rectangle::new((0, 0).into(), (128, 96).into());
        assert!(
            backdrop
                .update(&mut gpu.renderer, &[win_b, bg], grown, [0.0; 4])
                .expect("growth into slack updates")
        );
    }

    #[test]
    fn fp16_backdrop_allocates_half_float_and_preserves_sub_8bit_steps() {
        let mut gpu = Gpu::any().expect("a GPU");
        let area = Rectangle::new((0, 0).into(), (32, 32).into());
        let mut backdrop =
            Backdrop::with_format(&mut gpu.renderer, area, (1, 1.0), DrmFourcc::Abgr16161616f)
                .expect("FP16 backdrop");
        assert_eq!(
            backdrop.behind().0.format().fourcc,
            DrmFourcc::Abgr16161616f as u32
        );
        let fine = 0.002_f32;
        let bg = Element::new(Id::new(), area, Draw::Solid([fine, fine, fine, 1.0]));
        assert!(
            backdrop
                .update(&mut gpu.renderer, &[bg], area, [0.0; 4])
                .expect("FP16 update")
        );
        let pixel = gpu
            .renderer
            .read_halves(
                backdrop.behind().0,
                meridian_vulkan::Region {
                    x: 16,
                    y: 16,
                    width: 1,
                    height: 1,
                },
            )
            .expect("readback")
            .halves()
            .expect("halves")[0];
        assert!(
            (pixel[0] - fine).abs() < 0.0005,
            "FP16 backdrop quantized sub-8-bit value {fine}: got {pixel:?}"
        );
    }

    #[test]
    fn dual_kawase_reach_prevents_slack_clear_color_bleeding_into_glass() {
        let mut gpu = Gpu::any().expect("a GPU");
        let halvings = 4;
        let spread = 1.0_f32;
        let bounds = Rectangle::new((160, 160).into(), (64, 64).into());
        let needed = crate::glass::grown(bounds, crate::glass::reach(halvings, spread));
        let area = crate::glass::grown(needed, crate::glass::SLACK);
        let mut backdrop =
            Backdrop::new(&mut gpu.renderer, area, (halvings, spread)).expect("backdrop");
        let green = Element::new(Id::new(), area, Draw::Solid([0.0, 1.0, 0.0, 1.0]));
        let magenta = [1.0, 0.0, 1.0, 1.0];
        assert!(
            backdrop
                .update(&mut gpu.renderer, &[green], needed, magenta)
                .expect("update")
        );
        let blurred = backdrop.blurred();
        let (bw, bh) = blurred.size();
        // Sample the blurred edge right inside `bounds` (halved texture at halvings >= 4).
        let x = ((bounds.loc.x - area.loc.x) * bw.cast_signed() / area.size.w).cast_unsigned();
        let y = ((bounds.loc.y - area.loc.y) * bh.cast_signed() / area.size.h).cast_unsigned();
        let edge = gpu
            .renderer
            .read_halves(
                blurred,
                meridian_vulkan::Region {
                    x,
                    y,
                    width: 1,
                    height: 1,
                },
            )
            .expect("readback")
            .halves()
            .expect("halves")[0];
        assert!(
            edge[0] < 1e-3 && edge[2] < 1e-3,
            "clear color bled from slack border into glass edge: {edge:?}"
        );
    }

    #[test]
    fn clear_backdrop_skips_blur_chain_and_preserves_sharp_pixels() {
        let mut gpu = Gpu::any().expect("a GPU");
        let area = Rectangle::new((0, 0).into(), (64, 32).into());
        let mut backdrop = Backdrop::new(&mut gpu.renderer, area, (0, 0.0)).expect("clear");
        assert!(std::ptr::eq(backdrop.blurred(), backdrop.behind().0));
        assert!(std::ptr::eq(backdrop.smallest(), backdrop.behind().0));

        let left = Element::new(
            Id::new(),
            Rectangle::new((0, 0).into(), (32, 32).into()),
            Draw::Solid([1.0, 0.0, 0.0, 1.0]),
        );
        let right = Element::new(
            Id::new(),
            Rectangle::new((32, 0).into(), (32, 32).into()),
            Draw::Solid([0.0, 0.0, 1.0, 1.0]),
        );
        assert!(
            backdrop
                .update(&mut gpu.renderer, &[left, right], area, [0.0; 4])
                .expect("clear update")
        );
        let seam = gpu
            .renderer
            .read(
                backdrop.blurred(),
                meridian_vulkan::Region {
                    x: 31,
                    y: 16,
                    width: 2,
                    height: 1,
                },
            )
            .and_then(|readback| readback.rgba())
            .expect("readback");
        assert!(
            seam[0] > 240 && seam[2] < 15,
            "left pixel blurred across seam: {:?}",
            &seam[0..4]
        );
        assert!(
            seam[4] < 15 && seam[6] > 240,
            "right pixel blurred across seam: {:?}",
            &seam[4..8]
        );
    }

    #[test]
    fn shift_by_preserves_backdrop_and_skips_reblur_on_rigid_translation() {
        let mut gpu = Gpu::any().expect("a GPU");
        let area = Rectangle::new((100, 80).into(), (128, 64).into());
        let mut backdrop = Backdrop::new(&mut gpu.renderer, area, (2, 1.0)).expect("backdrop");
        let id = Id::new();
        let make = |dx: i32, dy: i32| {
            vec![Element::new(
                id,
                Rectangle::new((100 + dx, 80 + dy).into(), (128, 64).into()),
                Draw::Solid([0.2, 0.4, 0.6, 1.0]),
            )]
        };
        assert!(
            backdrop
                .update(&mut gpu.renderer, &make(0, 0), area, [0.0; 4])
                .expect("initial update")
        );
        let delta = Point::from((37, -19));
        backdrop.shift_by(delta);
        let shifted_area = Rectangle::new((137, 61).into(), (128, 64).into());
        assert_eq!(backdrop.area, shifted_area);
        assert!(
            !backdrop
                .update(&mut gpu.renderer, &make(37, -19), shifted_area, [0.0; 4])
                .expect("rigid shift update"),
            "rigidly translated elements must not re-draw or re-blur after shift_by"
        );
    }

    #[test]
    fn oversized_backdrop_clips_initial_draw_to_within_and_clears_growth_cleanly() {
        let mut gpu = Gpu::any().expect("a GPU");
        let area = Rectangle::new((0, 0).into(), (256, 256).into());
        let mut backdrop = Backdrop::new(&mut gpu.renderer, area, (2, 1.0)).expect("backdrop");
        // Pre-fill the full texture with bright magenta before moving it.
        let magenta = Element::new(Id::new(), area, Draw::Solid([1.0, 0.0, 1.0, 1.0]));
        assert!(
            backdrop
                .update(&mut gpu.renderer, &[magenta], area, [0.0; 4])
                .expect("seed magenta")
        );

        // Move and redraw only a small 128x128 sub-region inside the 256x256 backdrop.
        backdrop.move_to(area);
        let small = Rectangle::new((0, 0).into(), (128, 128).into());
        let green = Element::new(Id::new(), area, Draw::Solid([0.0, 1.0, 0.0, 1.0]));
        assert!(
            backdrop
                .update(&mut gpu.renderer, &[green], small, [0.0; 4])
                .expect("small update after move_to")
        );
        // Pixels outside `small` must not have been cleared/redrawn during the small pass.
        let untouched = gpu
            .renderer
            .read(
                backdrop.behind().0,
                meridian_vulkan::Region {
                    x: 200,
                    y: 200,
                    width: 1,
                    height: 1,
                },
            )
            .and_then(|rb| rb.rgba())
            .expect("read untouched");
        assert!(
            untouched[0] > 240 && untouched[2] > 240,
            "oversized backdrop initial pass should skip clearing/drawing outside within, got {untouched:?}"
        );
        // Inside `small` away from its blur-reach edge, old magenta must not bleed in.
        let blurred = backdrop.blurred();
        let (bw, bh) = blurred.size();
        let inner = gpu
            .renderer
            .read_halves(
                blurred,
                meridian_vulkan::Region {
                    x: (40 * bw.cast_signed() / area.size.w).cast_unsigned(),
                    y: (40 * bh.cast_signed() / area.size.h).cast_unsigned(),
                    width: 1,
                    height: 1,
                },
            )
            .expect("read inner")
            .halves()
            .expect("halves")[0];
        assert!(
            inner[0] < 1e-3 && inner[1] > 0.9 && inner[2] < 1e-3,
            "old pixels outside within bled into inner glass region: {inner:?}"
        );

        let grown = Rectangle::new((0, 0).into(), (224, 224).into());
        let small_green = Element::new(Id::new(), small, Draw::Solid([0.0, 1.0, 0.0, 1.0]));
        assert!(
            backdrop
                .update(&mut gpu.renderer, &[small_green], grown, [0.0; 4])
                .expect("growth clears stale region")
        );
        let cleared = gpu
            .renderer
            .read(
                backdrop.behind().0,
                meridian_vulkan::Region {
                    x: 200,
                    y: 200,
                    width: 1,
                    height: 1,
                },
            )
            .and_then(|rb| rb.rgba())
            .expect("read cleared");
        assert_eq!(
            cleared,
            [0, 0, 0, 0],
            "growing within into previously skipped transparent area must clear stale pixels"
        );
    }

    #[test]
    fn guard_band_clears_stale_pixels_at_within_edge_on_move_and_shrink() {
        let mut gpu = Gpu::any().expect("a GPU");
        let area = Rectangle::new((0, 0).into(), (256, 256).into());
        let mut backdrop = Backdrop::new(&mut gpu.renderer, area, (2, 1.0)).expect("backdrop");
        let magenta = Element::new(Id::new(), area, Draw::Solid([1.0, 0.0, 1.0, 1.0]));
        assert!(
            backdrop
                .update(&mut gpu.renderer, &[magenta], area, [0.0; 4])
                .expect("seed full magenta")
        );

        // Move and update only a 128x128 sub-region touching x=128 with green:
        // stale magenta just past x=128 must not bleed into blurred pixels at x=126.
        backdrop.move_to(area);
        let small = Rectangle::new((0, 0).into(), (128, 128).into());
        let green = Element::new(Id::new(), small, Draw::Solid([0.0, 1.0, 0.0, 1.0]));
        assert!(
            backdrop
                .update(&mut gpu.renderer, &[green], small, [0.0; 4])
                .expect("small update after move_to")
        );
        let blurred = backdrop.blurred();
        let (bw, bh) = blurred.size();
        let edge_region = meridian_vulkan::Region {
            x: (126 * bw.cast_signed() / area.size.w).cast_unsigned(),
            y: (40 * bh.cast_signed() / area.size.h).cast_unsigned(),
            width: 1,
            height: 1,
        };
        let edge = gpu
            .renderer
            .read_halves(blurred, edge_region)
            .expect("read blurred edge")
            .halves()
            .expect("halves")[0];
        assert!(
            edge[0] < 1e-3 && edge[2] < 1e-3,
            "stale magenta outside within bled into blurred edge after move_to: {edge:?}"
        );

        // Draw full-area red, then shrink within to 128x128 with blue:
        // stale red outside 128x128 must be cleared in the guard band so x=126 has zero red bleed.
        let red = Element::new(Id::new(), area, Draw::Solid([1.0, 0.0, 0.0, 1.0]));
        assert!(
            backdrop
                .update(&mut gpu.renderer, &[red], area, [0.0; 4])
                .expect("full red")
        );
        let blue = Element::new(Id::new(), small, Draw::Solid([0.0, 0.0, 1.0, 1.0]));
        assert!(
            backdrop
                .update(&mut gpu.renderer, &[blue], small, [0.0; 4])
                .expect("shrink to blue")
        );
        let shrunk_edge = gpu
            .renderer
            .read_halves(backdrop.blurred(), edge_region)
            .expect("read shrunk blurred edge")
            .halves()
            .expect("halves")[0];
        assert!(
            shrunk_edge[0] < 1e-3,
            "stale red outside within bled into blurred edge after shrink: {shrunk_edge:?}"
        );
    }

    #[test]
    fn set_blur_updates_pyramid_and_gaussian_in_place_without_reallocating_behind() {
        let mut gpu = Gpu::any().expect("a GPU");
        let area = Rectangle::new((0, 0).into(), (128, 128).into());
        let bg = Element::new(Id::new(), area, Draw::Solid([0.2, 0.5, 0.8, 1.0]));

        let mut pyramid = Backdrop::new(&mut gpu.renderer, area, (3, 0.656)).expect("pyramid");
        assert!(
            pyramid
                .update(&mut gpu.renderer, std::slice::from_ref(&bg), area, [0.0; 4])
                .expect("initial pyramid")
        );
        let behind_before = pyramid.behind().0.clone();
        let behind_count_before = pyramid.behind().1.count();
        let blur_count_before = pyramid.history.count();
        assert!(
            pyramid
                .set_blur(&mut gpu.renderer, (4, 1.0))
                .expect("extend pyramid in place")
        );
        assert!(pyramid.behind().0.same(&behind_before));
        assert_eq!(pyramid.behind().1.count(), behind_count_before);
        assert!(pyramid.history.count() > blur_count_before);
        assert!(
            pyramid
                .set_blur(&mut gpu.renderer, (2, 0.7))
                .expect("shrink lod in place")
        );
        assert!(pyramid.behind().0.same(&behind_before));
        assert_eq!(pyramid.behind().1.count(), behind_count_before);
        assert!(!pyramid.can_serve_blur((0, 2.0)));

        let mut gauss = Backdrop::new(&mut gpu.renderer, area, (0, 1.5)).expect("gaussian");
        assert!(
            gauss
                .update(&mut gpu.renderer, &[bg], area, [0.0; 4])
                .expect("initial gaussian")
        );
        let g_behind = gauss.behind().0.clone();
        let g_count = gauss.history.count();
        assert!(
            gauss
                .set_blur(&mut gpu.renderer, (0, 3.0))
                .expect("update gaussian in place")
        );
        assert!(gauss.behind().0.same(&g_behind));
        assert!(gauss.history.count() > g_count);
    }
}
