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

    /// Whether this backdrop can serve `blur` in place without reallocating
    /// `behind` (down-pyramids also serve half-resolution Gaussian via `down[0]`).
    #[must_use]
    pub fn can_serve_blur(&self, (halvings, spread): (u32, f32)) -> bool {
        match &self.storage {
            Storage::Full {
                chain: Some(chain), ..
            } => chain.can_serve_blur((halvings, spread)),
            Storage::Full { chain: None, .. } => halvings == 0 && spread <= 0.0,
            Storage::Solid { .. } => {
                let was_lens = self.halvings == 0 && self.spread <= 0.0;
                let wants_lens = halvings == 0 && spread <= 0.0;
                was_lens == wants_lens
            }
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
        if super::is_half_gaussian(halvings, spread) && chain.levels() > 0 {
            if !chain.prepare_half_gaussian(renderer, spread)? {
                return Ok(false);
            }
            self.halvings = 0;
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
        Self::halved_with_format(renderer, area, size, halvings, DrmFourcc::Abgr8888)
    }

    /// As [`Self::halved`], allocating the downscaled backdrop in `fourcc`.
    ///
    /// # Errors
    /// When the GPU has no memory for its pictures.
    pub fn halved_with_format(
        renderer: &mut Renderer,
        area: Rectangle<i32, Physical>,
        size: Size<i32, Physical>,
        halvings: u32,
        fourcc: DrmFourcc,
    ) -> Result<Self, VulkanError> {
        Self::halved_in_space(renderer, area, size, halvings, fourcc, false)
    }

    /// As [`Self::halved_with_format`], halving directly in display-encoded
    /// perceptual space so spatial frequency does not skew lightness readings.
    ///
    /// # Errors
    /// When the GPU has no memory for its pictures.
    pub fn halved_perceptual_with_format(
        renderer: &mut Renderer,
        area: Rectangle<i32, Physical>,
        size: Size<i32, Physical>,
        halvings: u32,
        fourcc: DrmFourcc,
    ) -> Result<Self, VulkanError> {
        Self::halved_in_space(renderer, area, size, halvings, fourcc, true)
    }

    fn halved_in_space(
        renderer: &mut Renderer,
        area: Rectangle<i32, Physical>,
        size: Size<i32, Physical>,
        halvings: u32,
        fourcc: DrmFourcc,
        perceptual: bool,
    ) -> Result<Self, VulkanError> {
        let size = Size::from((size.w.max(1), size.h.max(1)));
        let behind = gpu::texture_of(renderer, "gauge backdrop", fourcc, (size.w, size.h))?;
        let chain = if perceptual {
            Chain::halving_perceptual(renderer, size, halvings)?
        } else {
            Chain::halving(renderer, size, halvings)?
        };
        Ok(Self {
            area,
            halvings,
            spread: 0.0,
            storage: Storage::Full {
                damage: Box::default(),
                behind,
                chain: Some(chain),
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
        self.retarget_area(area);
    }

    /// Retargets a downscaled backdrop to a new output `area` while keeping
    /// its existing textures and resetting damage for the next update.
    pub fn retarget_area(&mut self, area: Rectangle<i32, Physical>) {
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
        // Clip to the full backdrop area (not `within`) so shifting or
        // shrinking `within` inside an already-populated backdrop keeps
        // tracker element identity intact and avoids redundant re-blurs.
        let mut clipped = Vec::with_capacity(self.last_below);
        for element in below {
            if element.area().is_some_and(|bounds| bounds.overlaps(area)) {
                clipped.push(element.clone().clipped(area).moved(offset));
            }
        }
        self.last_below = clipped.len();
        let age = usize::from(self.drawn);
        self.drawn = false;
        let local_area = Rectangle::from_size(self.area.size);
        let local_within = Rectangle::new(within.loc + offset, within.size);
        let clear_bits = clear.map(f32::to_bits);
        let reset = age == 0 || self.last_clear != Some(clear_bits);
        let guard = guard_rect(local_within, local_area, (self.halvings, self.spread));
        let missing = if reset {
            Vec::new()
        } else {
            missing_valid_rects(local_within, self.valid)
        };
        let (mut drawn, skipped_outside, outside_hits_guard) = damage.frame_within_extra(
            clipped,
            self.area.size,
            age,
            clear,
            (local_within, guard),
            &missing,
        );
        let stale_border = guard_clear_rects(
            local_within,
            guard,
            local_area,
            reset,
            outside_hits_guard,
            self.clean,
        );
        if !stale_border.is_empty() {
            drawn.damage.extend(stale_border.iter().copied());
            drawn.clear.extend(stale_border);
        }
        let prev_valid = self.valid.unwrap_or(local_area);
        let keep_wider = !reset && !skipped_outside && prev_valid.contains_rect(local_within);
        if drawn.is_empty() {
            self.drawn = true;
            if !keep_wider && skipped_outside {
                self.valid = Some(local_within);
                self.clean = Some(guard);
            }
            self.last_clear = Some(clear_bits);
            return Ok(false);
        }
        let mut frame = renderer.frame(behind, behind.size())?;
        scene::draw(&mut frame, &drawn, self.area.size, Transform::Normal, clear)?;
        frame.record()?;
        let blurred = blur_damage(
            renderer,
            behind,
            chain.as_mut(),
            self.area.size,
            &drawn.damage,
        )?;
        self.drawn = true;
        self.last_clear = Some(clear_bits);
        if local_within == local_area {
            self.valid = None;
            self.clean = None;
        } else if !keep_wider {
            self.valid = Some(local_within);
            self.clean = Some(guard);
        }
        self.behind_history
            .changed(buffer_rects(drawn.damage.iter().copied()));
        self.history.changed(buffer_rects(blurred));
        Ok(true)
    }

    /// Whether `below` within `within` and `clear` match the exact elements
    /// last rendered into this backdrop, so redraw and reblur can be skipped
    /// without mutating its damage tracker.
    pub fn is_unchanged(
        &self,
        below: &[OutputElement],
        within: Rectangle<i32, Physical>,
        clear: [f32; 4],
    ) -> bool {
        let Storage::Full { damage, .. } = &self.storage else {
            return false;
        };
        if !self.drawn || self.last_clear != Some(clear.map(f32::to_bits)) {
            return false;
        }
        let Some(within) = within.intersection(self.area) else {
            return true;
        };
        let offset = Point::from((-self.area.loc.x, -self.area.loc.y));
        let local_within = Rectangle::new(within.loc + offset, within.size);
        let valid = self
            .valid
            .unwrap_or_else(|| Rectangle::from_size(self.area.size));
        if !valid.contains_rect(local_within) {
            return false;
        }
        elements_match(damage.elements(), below, self.area, offset)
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

fn blur_damage(
    renderer: &mut Renderer,
    behind: &Texture,
    chain: Option<&mut Chain>,
    area_size: Size<i32, Physical>,
    damage: &[Rectangle<i32, Physical>],
) -> Result<Vec<Rectangle<i32, Physical>>, VulkanError> {
    let Some(chain) = chain else {
        return Ok(damage.to_vec());
    };
    let (bw, bh) = behind.size();
    let behind_size = Size::from((bw.cast_signed(), bh.cast_signed()));
    let behind_damage: Vec<_> = damage
        .iter()
        .filter_map(|&rect| scene::scale_rect(rect, area_size, behind_size).map(|(s, _)| s))
        .collect();
    chain.blur(renderer, behind, &behind_damage)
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

fn guard_clear_rects(
    local_within: Rectangle<i32, Physical>,
    guard: Rectangle<i32, Physical>,
    local_area: Rectangle<i32, Physical>,
    reset: bool,
    outside_hits_guard: bool,
    previous_clean: Option<Rectangle<i32, Physical>>,
) -> Vec<Rectangle<i32, Physical>> {
    let border = Rectangle::subtract_rects_many([guard], [local_within]);
    if border.is_empty() || reset || outside_hits_guard {
        return border;
    }
    let clean_region = previous_clean.unwrap_or(local_area);
    Rectangle::subtract_rects_many(border, [clean_region])
}

fn missing_valid_rects(
    local_within: Rectangle<i32, Physical>,
    prev_valid: Option<Rectangle<i32, Physical>>,
) -> Vec<Rectangle<i32, Physical>> {
    match prev_valid {
        Some(prev) if !prev.contains_rect(local_within) => {
            Rectangle::subtract_rects_many([local_within], [prev])
        }
        _ => Vec::new(),
    }
}

/// Whether `below` clipped to `within` and shifted by `offset` matches `prev`
/// element-for-element (including texture content revisions).
pub fn elements_match(
    prev: &[OutputElement],
    below: &[OutputElement],
    within: Rectangle<i32, Physical>,
    offset: Point<i32, Physical>,
) -> bool {
    let mut prev_iter = prev.iter();
    for element in below {
        if !element.area().is_some_and(|bounds| bounds.overlaps(within)) {
            continue;
        }
        let Some(last) = prev_iter.next() else {
            return false;
        };
        let shifted = element.clone().clipped(within).moved(offset);
        if shifted.id != last.id
            || !shifted.same_as(last)
            || shifted.content_counts() != last.content_counts()
        {
            return false;
        }
    }
    prev_iter.next().is_none()
}

/// Snapshots bare, clipped, area-local copies of `below` overlapping `area`
/// for subsequent [`elements_match`] checks without holding client buffers.
pub fn snapshot_below(
    below: &[OutputElement],
    area: Rectangle<i32, Physical>,
) -> Vec<OutputElement> {
    let offset = Point::from((-area.loc.x, -area.loc.y));
    below
        .iter()
        .filter(|element| element.area().is_some_and(|bounds| bounds.overlaps(area)))
        .map(|element| element.bare().clipped(area).moved(offset))
        .collect()
}

pub(super) fn buffer_rects(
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
mod tests;
