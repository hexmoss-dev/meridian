//! Multi-region dynamic blur scratch atlas: packs `K >= 3` dirty glass regions
//! sharing compatible blur parameters into one shared fragment pyramid so `K`
//! regions run in `passes` render passes instead of `K * passes`.

use std::rc::Rc;

use drm_fourcc::DrmFourcc;
use meridian_vulkan::{Params, Region, Renderer, Shader, Standard, Texture, VulkanError};

use super::{
    backdrop::{HALVED_FROM, buffer_rects},
    chain::{GaussianKernel, down_pass_spread, halved, up_count},
};
use crate::{
    OutputElement,
    geometry::{Physical, Point, Rectangle, Size, Transform},
    gpu::{
        self,
        programs::{
            blur_atlas_down, blur_atlas_first, blur_atlas_up, gaussian_atlas, gaussian_atlas_first,
        },
    },
    scene::{self, Draw, History, Id, Sampled, Tracker},
    shelves::Shelves,
};

type Rect = Rectangle<i32, Physical>;

/// Minimum dirty dynamic regions sharing a compatible blur bucket before
/// packing into a shared scratch atlas instead of individual backdrops.
pub const MIN_ATLAS_REGIONS: usize = 3;

/// Maximum width or height (physical pixels) of a shared scratch blur atlas,
/// keeping textures within mobile and desktop 2D limits while bounding VRAM.
pub const MAX_ATLAS_DIM: i32 = 4096;

/// Maximum total pixel area of a single scratch blur atlas (8 Mpx) so huge
/// regions fall back cleanly to standalone backdrops.
pub const MAX_ATLAS_PIXELS: i64 = 8_000_000;

/// Maximum regions packed into one atlas batch, keeping per-pass draw lists
/// bounded.
pub const MAX_ATLAS_REGIONS: usize = 64;

// Texture allocation bucket step (physical pixels) for reusing scratch atlas
// textures across frames without repeated `vkAllocateMemory` clears.
const ATLAS_SIZE_BUCKET: i32 = 256;

/// One region to pack and blur inside a [`BlurAtlas`].
pub struct AtlasRegion<'a> {
    /// Output-space rectangle of captured backdrop pixels.
    pub area: Rect,
    /// Scene elements behind this region, topmost first in output coordinates.
    pub below: &'a [OutputElement],
    /// Clear color for pixels inside `area` not covered by `below`.
    pub clear: [f32; 4],
}

/// One packed slot produced by [`pack_regions`] or [`BlurAtlas::blur_regions`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PackedSlot {
    /// Original output-space rectangle of this region.
    pub output_area: Rect,
    /// Unpadded content rectangle inside the full-resolution atlas texture.
    pub content: Rect,
    /// Padded rectangle (including guard margin) inside the full-resolution
    /// atlas texture.
    pub padded: Rect,
    /// Virtual output-space rectangle of the full atlas texture aligned so
    /// `content.loc` lands at `output_area.loc` for [`super::pane::Pane`].
    pub virtual_area: Rect,
}

/// Packing plan for a batch of regions into a shared scratch atlas.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AtlasLayout {
    /// Tight packed dimensions occupied by the slots, aligned to the blur unit.
    pub used_size: Size<i32, Physical>,
    /// Bucketed texture dimensions (`<= MAX_ATLAS_DIM`), aligned to the blur unit.
    pub texture_size: Size<i32, Physical>,
    /// Per-side guard padding in full-resolution pixels (`>= reach + 2`).
    pub pad: i32,
    /// One packed slot per input region in input order.
    pub slots: Vec<PackedSlot>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AtlasMode {
    FullGaussian,
    HalfGaussian,
    Pyramid { levels: u32, whole: bool },
}

impl AtlasMode {
    fn from_blur((halvings, spread): (u32, f32)) -> Option<Self> {
        if !spread.is_finite() || spread <= 0.0 {
            return None;
        }
        if halvings == 0 {
            Some(if super::is_half_gaussian(halvings, spread) {
                Self::HalfGaussian
            } else {
                Self::FullGaussian
            })
        } else {
            let levels = halvings.clamp(1, 16);
            Some(Self::Pyramid {
                levels,
                whole: levels < HALVED_FROM,
            })
        }
    }

    const fn unit(self) -> i32 {
        match self {
            Self::FullGaussian => 1,
            Self::HalfGaussian => 2,
            Self::Pyramid { levels, .. } => 1_i32 << levels,
        }
    }

    const fn final_shift(self) -> u32 {
        match self {
            Self::FullGaussian => 0,
            Self::HalfGaussian => 1,
            Self::Pyramid { whole, .. } => {
                if whole {
                    0
                } else {
                    1
                }
            }
        }
    }
}

/// Alignment granularity (physical pixels) so every mip boundary in the blur
/// chain lands on exact integer texels.
pub fn blur_unit(halvings: u32, spread: f32) -> i32 {
    AtlasMode::from_blur((halvings, spread)).map_or(1, AtlasMode::unit)
}

/// Per-side guard padding (physical pixels) reserved around each packed slot:
/// at least `reach + 2`, rounded up to [`blur_unit`].
pub fn slot_pad(halvings: u32, spread: f32) -> i32 {
    let unit = blur_unit(halvings, spread);
    let raw = super::reach(halvings, spread).saturating_add(2);
    align_up_checked(raw, unit).unwrap_or(MAX_ATLAS_DIM)
}

/// Whether `region_count` regions with `blur` meet the batching threshold and
/// use a blur mode supported by [`BlurAtlas`].
pub fn can_batch(region_count: usize, blur: (u32, f32)) -> bool {
    (MIN_ATLAS_REGIONS..=MAX_ATLAS_REGIONS).contains(&region_count)
        && AtlasMode::from_blur(blur).is_some()
}

/// Inclusive texel-center UV clamp bounds `(min_u, min_v, max_u, max_v)` for
/// `content` inside a texture of `level_size`.
pub fn slot_uv_bounds(content: Rect, level_size: Size<i32, Physical>) -> [f32; 4] {
    let inv_w = 1.0 / level_size.w.max(1) as f32;
    let inv_h = 1.0 / level_size.h.max(1) as f32;
    let min_u = (content.loc.x as f32 + 0.5) * inv_w;
    let min_v = (content.loc.y as f32 + 0.5) * inv_h;
    let max_u = ((content.loc.x + content.size.w).max(content.loc.x + 1) as f32 - 0.5) * inv_w;
    let max_v = ((content.loc.y + content.size.h).max(content.loc.y + 1) as f32 - 0.5) * inv_h;
    [min_u, min_v, max_u, max_v]
}

struct PaddedRegions {
    sizes: Vec<Size<i32, Physical>>,
    total_area: i64,
    max_w: i32,
}

struct PackedCandidate {
    used: Size<i32, Physical>,
    texture: Size<i32, Physical>,
    placements: Vec<Point<i32, Physical>>,
}

struct WidthPacking {
    used: Size<i32, Physical>,
    placements: Vec<Point<i32, Physical>>,
}

fn compute_padded_sizes(regions: &[Rect], pad: i32, step: i32) -> Option<PaddedRegions> {
    let double_pad = pad.checked_mul(2)?;
    let mut sizes = Vec::with_capacity(regions.len());
    let mut total_area = 0_i64;
    let mut max_w = 0_i32;
    for &rect in regions {
        if rect.size.w <= 0 || rect.size.h <= 0 {
            return None;
        }
        let pw = align_up_checked(rect.size.w.checked_add(double_pad)?, step)?;
        let ph = align_up_checked(rect.size.h.checked_add(double_pad)?, step)?;
        if pw > MAX_ATLAS_DIM || ph > MAX_ATLAS_DIM {
            return None;
        }
        total_area = total_area.checked_add(i64::from(pw) * i64::from(ph))?;
        max_w = max_w.max(pw);
        sizes.push(Size::from((pw, ph)));
    }
    (total_area <= MAX_ATLAS_PIXELS).then_some(PaddedRegions {
        sizes,
        total_area,
        max_w,
    })
}

/// Packs `regions` with per-slot `reach + 2` guard padding into a shelf layout
/// aligned to [`blur_unit`], returning `None` when dimensions exceed
/// [`MAX_ATLAS_DIM`] or [`MAX_ATLAS_PIXELS`], or when `blur` is unsupported.
pub fn pack_regions(regions: &[Rect], blur: (u32, f32)) -> Option<AtlasLayout> {
    if regions.is_empty() || regions.len() > MAX_ATLAS_REGIONS {
        return None;
    }
    let mode = AtlasMode::from_blur(blur)?;
    let step = mode.unit().max(4);
    let pad = slot_pad(blur.0, blur.1);
    let padded = compute_padded_sizes(regions, pad, step)?;
    let mut order: Vec<usize> = (0..regions.len()).collect();
    order.sort_by_key(|&idx| std::cmp::Reverse((padded.sizes[idx].h, padded.sizes[idx].w, idx)));
    let bucket = ATLAS_SIZE_BUCKET.max(step);
    let ideal_w = align_up_checked((padded.total_area as f64).sqrt().ceil() as i32, bucket)
        .unwrap_or(MAX_ATLAS_DIM)
        .max(align_up_checked(padded.max_w, step)?)
        .min(MAX_ATLAS_DIM);
    let best = pick_best_packing(
        &order,
        &padded.sizes,
        [
            ideal_w,
            ideal_w.saturating_mul(2).min(MAX_ATLAS_DIM),
            MAX_ATLAS_DIM,
        ],
        (step, bucket),
    )?;
    let slots = regions
        .iter()
        .zip(&padded.sizes)
        .zip(&best.placements)
        .map(|((&output_area, &padded_size), &at)| {
            let padded_rect = Rect::new(at, padded_size);
            let content = Rect::new(Point::from((at.x + pad, at.y + pad)), output_area.size);
            PackedSlot {
                output_area,
                content,
                padded: padded_rect,
                virtual_area: virtual_area_for(output_area, content, best.texture),
            }
        })
        .collect();
    Some(AtlasLayout {
        used_size: best.used,
        texture_size: best.texture,
        pad,
        slots,
    })
}

fn pick_best_packing(
    order: &[usize],
    padded_sizes: &[Size<i32, Physical>],
    candidates: [i32; 3],
    (step, bucket): (i32, i32),
) -> Option<PackedCandidate> {
    let mut best: Option<PackedCandidate> = None;
    for width in candidates {
        let Some(packed) = try_pack_width(order, padded_sizes, width, step) else {
            continue;
        };
        let Some(texture) = bucketed_size(packed.used, step, bucket) else {
            continue;
        };
        let tex_px = i64::from(texture.w) * i64::from(texture.h);
        if best
            .as_ref()
            .is_none_or(|cur| tex_px < i64::from(cur.texture.w) * i64::from(cur.texture.h))
        {
            best = Some(PackedCandidate {
                used: packed.used,
                texture,
                placements: packed.placements,
            });
        }
    }
    best
}

#[derive(Debug)]
enum AtlasPasses {
    Pyramid {
        down: Vec<Texture>,
        up: Vec<Texture>,
        whole: bool,
    },
    Gaussian {
        temp: Texture,
        blurred: Texture,
    },
    HalfGaussian {
        half: Texture,
        temp: Texture,
        blurred: Texture,
    },
}

/// Reusable multi-region fragment scratch atlas pyramid for batching `K >= 3`
/// dirty dynamic glass clusters into one shared sequence of render passes.
#[derive(Debug)]
pub struct BlurAtlas {
    size: Size<i32, Physical>,
    fourcc: DrmFourcc,
    behind: Texture,
    passes: AtlasPasses,
    behind_history: Rc<History>,
    history: Rc<History>,
    generation: u64,
}

impl BlurAtlas {
    /// Allocates a scratch atlas of `size` physical pixels for `blur` with its
    /// unblurred capture target in `fourcc`.
    ///
    /// # Errors
    /// When `size` or `blur` is invalid or the GPU refuses a texture.
    pub fn new(
        renderer: &mut Renderer,
        size: Size<i32, Physical>,
        blur: (u32, f32),
        fourcc: DrmFourcc,
    ) -> Result<Self, VulkanError> {
        let mode = AtlasMode::from_blur(blur)
            .ok_or(VulkanError::Misuse("blur mode does not use a blur atlas"))?;
        let unit = mode.unit();
        if size.w <= 0
            || size.h <= 0
            || size.w > MAX_ATLAS_DIM
            || size.h > MAX_ATLAS_DIM
            || size.w % unit != 0
            || size.h % unit != 0
        {
            return Err(VulkanError::Misuse("invalid blur atlas dimensions"));
        }
        let behind = gpu::texture_of(renderer, "glass backdrop", fourcc, (size.w, size.h))?;
        let passes = allocate_passes(renderer, size, mode)?;
        Ok(Self {
            size,
            fourcc,
            behind,
            passes,
            behind_history: Rc::new(History::default()),
            history: Rc::new(History::default()),
            generation: 0,
        })
    }

    /// Full-resolution physical dimensions of the allocated atlas textures.
    pub const fn size(&self) -> Size<i32, Physical> {
        self.size
    }

    /// Format of the unblurred `behind` capture texture.
    pub const fn fourcc(&self) -> DrmFourcc {
        self.fourcc
    }

    /// Monotonic counter incremented on each [`Self::blur_regions`] call.
    pub const fn generation(&self) -> u64 {
        self.generation
    }

    /// Unblurred atlas texture and its change history.
    pub fn behind(&self) -> (&Texture, &Rc<History>) {
        (&self.behind, &self.behind_history)
    }

    /// Final linear FP16 blurred atlas texture ready for single-tap sampling.
    pub fn blurred(&self) -> &Texture {
        match &self.passes {
            AtlasPasses::Pyramid { down, up, .. } => up.first().unwrap_or(&down[0]),
            AtlasPasses::Gaussian { blurred, .. } | AtlasPasses::HalfGaussian { blurred, .. } => {
                blurred
            }
        }
    }

    /// Change history of [`Self::blurred`].
    pub fn history(&self) -> &Rc<History> {
        &self.history
    }

    /// Whether this atlas can serve `layout`, `blur`, and `fourcc` in place
    /// without reallocating any textures.
    pub fn can_reuse(
        &self,
        renderer: &Renderer,
        layout: &AtlasLayout,
        blur: (u32, f32),
        fourcc: DrmFourcc,
    ) -> bool {
        let Some(mode) = AtlasMode::from_blur(blur) else {
            return false;
        };
        if !self.behind.on(renderer.device())
            || self.fourcc != fourcc
            || self.size.w < layout.used_size.w
            || self.size.h < layout.used_size.h
        {
            return false;
        }
        let unit = mode.unit();
        if self.size.w % unit != 0 || self.size.h % unit != 0 {
            return false;
        }
        let have_px = i64::from(self.size.w) * i64::from(self.size.h);
        let want_px = i64::from(layout.texture_size.w) * i64::from(layout.texture_size.h);
        if have_px > want_px.saturating_mul(4) {
            return false;
        }
        passes_match_mode(&self.passes, mode)
    }

    /// Draws all `regions` into the shared `behind` texture in one render pass
    /// and runs the shared blur chain across every slot, returning slots with
    /// `virtual_area` sized to this atlas.
    ///
    /// # Errors
    /// When the layout does not fit this atlas or the GPU rejects a pass.
    pub fn blur_regions(
        &mut self,
        renderer: &mut Renderer,
        regions: &[AtlasRegion<'_>],
        layout: &AtlasLayout,
        blur: (u32, f32),
    ) -> Result<Vec<PackedSlot>, VulkanError> {
        let mode = AtlasMode::from_blur(blur)
            .ok_or(VulkanError::Misuse("blur mode does not use a blur atlas"))?;
        if !passes_match_mode(&self.passes, mode) {
            return Err(VulkanError::Misuse("blur mode does not match blur atlas"));
        }
        if regions.len() != layout.slots.len()
            || self.size.w < layout.used_size.w
            || self.size.h < layout.used_size.h
        {
            return Err(VulkanError::Misuse("atlas layout does not fit blur atlas"));
        }
        draw_behind_atlas(renderer, &self.behind, self.size, regions, &layout.slots)?;
        run_blur_passes(renderer, &self.behind, &self.passes, &layout.slots, blur)?;
        self.generation += 1;
        self.behind_history
            .changed(buffer_rects(layout.slots.iter().map(|slot| slot.content)));
        let (bw, bh) = self.blurred().size();
        let blurred_size = Size::from((bw.cast_signed(), bh.cast_signed()));
        let shift = mode.final_shift();
        self.history.changed(buffer_rects(
            layout
                .slots
                .iter()
                .map(|slot| padded_rect_at_level(slot.padded, shift, blurred_size)),
        ));
        let atlas_size = self.size;
        Ok(layout
            .slots
            .iter()
            .map(|&slot| PackedSlot {
                virtual_area: virtual_area_for(slot.output_area, slot.content, atlas_size),
                ..slot
            })
            .collect())
    }
}

fn allocate_passes(
    renderer: &mut Renderer,
    size: Size<i32, Physical>,
    mode: AtlasMode,
) -> Result<AtlasPasses, VulkanError> {
    match mode {
        AtlasMode::FullGaussian => {
            let temp =
                gpu::texture_of(renderer, "blur", DrmFourcc::Abgr16161616f, (size.w, size.h))?;
            let blurred =
                gpu::texture_of(renderer, "blur", DrmFourcc::Abgr16161616f, (size.w, size.h))?;
            Ok(AtlasPasses::Gaussian { temp, blurred })
        }
        AtlasMode::HalfGaussian => {
            let dims = halved(size, 1);
            let half =
                gpu::texture_of(renderer, "blur", DrmFourcc::Abgr16161616f, (dims.w, dims.h))?;
            let temp =
                gpu::texture_of(renderer, "blur", DrmFourcc::Abgr16161616f, (dims.w, dims.h))?;
            let blurred =
                gpu::texture_of(renderer, "blur", DrmFourcc::Abgr16161616f, (dims.w, dims.h))?;
            Ok(AtlasPasses::HalfGaussian {
                half,
                temp,
                blurred,
            })
        }
        AtlasMode::Pyramid { levels, whole } => {
            let mut texture = |level| {
                let dims = halved(size, level);
                gpu::texture_of(renderer, "blur", DrmFourcc::Abgr16161616f, (dims.w, dims.h))
            };
            let down = (1..=levels).map(&mut texture).collect::<Result<_, _>>()?;
            let up = (u32::from(!whole)..levels)
                .map(&mut texture)
                .collect::<Result<_, _>>()?;
            Ok(AtlasPasses::Pyramid { down, up, whole })
        }
    }
}

fn draw_behind_atlas(
    renderer: &mut Renderer,
    behind: &Texture,
    atlas_size: Size<i32, Physical>,
    regions: &[AtlasRegion<'_>],
    slots: &[PackedSlot],
) -> Result<(), VulkanError> {
    let mut combined = Vec::new();
    for (region, slot) in regions.iter().zip(slots) {
        let offset = Point::from((
            slot.content.loc.x - region.area.loc.x,
            slot.content.loc.y - region.area.loc.y,
        ));
        for element in region.below {
            if element
                .area()
                .is_some_and(|bounds| bounds.overlaps(region.area))
            {
                combined.push(element.clone().clipped(region.area).moved(offset));
            }
        }
        if region.clear.map(f32::to_bits) != [0.0_f32; 4].map(f32::to_bits) {
            let mut clear_fill =
                OutputElement::new(Id::new(), slot.content, Draw::Solid(region.clear));
            clear_fill.opaque = vec![slot.content];
            combined.push(clear_fill);
        }
    }
    let mut tracker = Tracker::default();
    let drawn = tracker.frame(combined, atlas_size, 0, [0.0; 4]);
    let mut frame = renderer.frame(behind, behind.size())?;
    scene::draw(&mut frame, &drawn, atlas_size, Transform::Normal, [0.0; 4])?;
    frame.record()
}

fn passes_match_mode(passes: &AtlasPasses, mode: AtlasMode) -> bool {
    match (passes, mode) {
        (AtlasPasses::Gaussian { .. }, AtlasMode::FullGaussian)
        | (AtlasPasses::HalfGaussian { .. }, AtlasMode::HalfGaussian) => true,
        (
            AtlasPasses::Pyramid { down, whole, .. },
            AtlasMode::Pyramid {
                levels,
                whole: want_whole,
            },
        ) => *whole == want_whole && down.len() >= levels as usize,
        _ => false,
    }
}

fn run_blur_passes(
    renderer: &mut Renderer,
    behind: &Texture,
    passes: &AtlasPasses,
    slots: &[PackedSlot],
    (halvings, spread): (u32, f32),
) -> Result<(), VulkanError> {
    match passes {
        AtlasPasses::Pyramid { down, up, whole } => blur_pyramid_atlas(
            renderer,
            behind,
            (down, up),
            (halvings, spread, *whole),
            slots,
        ),
        AtlasPasses::Gaussian { temp, blurred } => {
            let clamped = spread.clamp(0.25, super::FULL_RES_GAUSSIAN_MAX_SIGMA);
            let kernel = GaussianKernel::new(clamped);
            blur_gaussian_atlas(renderer, behind, temp, blurred, &kernel, slots, true)
        }
        AtlasPasses::HalfGaussian {
            half,
            temp,
            blurred,
        } => {
            pass_blur_atlas(
                renderer,
                &blur_atlas_first::SHADER,
                behind,
                half,
                1.0,
                slots,
                (0, 1, false, false),
            )?;
            let kernel = GaussianKernel::new(super::half_gaussian_sigma(spread));
            blur_gaussian_atlas(renderer, half, temp, blurred, &kernel, slots, false)
        }
    }
}

fn blur_pyramid_atlas(
    renderer: &mut Renderer,
    behind: &Texture,
    (down, up): (&[Texture], &[Texture]),
    (halvings, spread, whole): (u32, f32, bool),
    slots: &[PackedSlot],
) -> Result<(), VulkanError> {
    let down_spread = if spread > 0.0 { spread.max(1.0) } else { 0.0 };
    let active = (halvings as usize).clamp(1, down.len());
    let mut from = behind;
    for (index, level_tex) in down[..active].iter().enumerate() {
        let level = index as u32 + 1;
        if index == 0 {
            pass_blur_atlas(
                renderer,
                &blur_atlas_first::SHADER,
                from,
                level_tex,
                down_spread,
                slots,
                (0, level, false, false),
            )?;
        } else {
            pass_blur_atlas(
                renderer,
                &blur_atlas_down::SHADER,
                from,
                level_tex,
                down_spread,
                slots,
                (level - 1, level, false, true),
            )?;
        }
        from = level_tex;
    }
    let up_end = up_count(active, whole).min(up.len());
    let base_level = u32::from(!whole);
    for idx in (0..up_end).rev() {
        let dst_level = idx as u32 + base_level;
        let target = &up[idx];
        pass_blur_atlas(
            renderer,
            &blur_atlas_up::SHADER,
            from,
            target,
            spread,
            slots,
            (dst_level + 1, dst_level, idx == 0, false),
        )?;
        from = target;
    }
    Ok(())
}

fn blur_gaussian_atlas(
    renderer: &mut Renderer,
    source: &Texture,
    temp: &Texture,
    blurred: &Texture,
    kernel: &GaussianKernel,
    slots: &[PackedSlot],
    full_res: bool,
) -> Result<(), VulkanError> {
    let level = u32::from(!full_res);
    let h_shader = if full_res {
        &gaussian_atlas_first::SHADER
    } else {
        &gaussian_atlas::SHADER
    };
    pass_gaussian_atlas(
        renderer,
        h_shader,
        source,
        temp,
        ([1.0, 0.0], kernel, !full_res),
        slots,
        (level, false),
    )?;
    pass_gaussian_atlas(
        renderer,
        &gaussian_atlas::SHADER,
        temp,
        blurred,
        ([0.0, 1.0], kernel, true),
        slots,
        (level, true),
    )
}

fn pass_blur_atlas(
    renderer: &mut Renderer,
    shader: &'static Shader,
    from: &Texture,
    into: &Texture,
    spread: f32,
    slots: &[PackedSlot],
    (src_level, dst_level, pad_dst, auto_down): (u32, u32, bool, bool),
) -> Result<(), VulkanError> {
    let (src_w, src_h) = from.size();
    let src_size = Size::from((src_w.cast_signed(), src_h.cast_signed()));
    let texel = [1.0 / src_w as f32, 1.0 / src_h as f32];
    record_atlas_pass(
        renderer,
        shader,
        from,
        into,
        slots,
        (dst_level, pad_dst),
        |slot| {
            let src_rect = slot_rect_at_level(slot.content, src_level);
            let slot_spread = if auto_down {
                down_pass_spread(
                    spread,
                    (
                        src_rect.size.w.cast_unsigned(),
                        src_rect.size.h.cast_unsigned(),
                    ),
                )
            } else {
                spread
            };
            blur_atlas_first::Params {
                texel,
                spread: slot_spread,
                uv_bounds: slot_uv_bounds(src_rect, src_size),
            }
        },
    )
}

fn pass_gaussian_atlas(
    renderer: &mut Renderer,
    shader: &'static Shader,
    from: &Texture,
    into: &Texture,
    (axis, kernel, linear_input): ([f32; 2], &GaussianKernel, bool),
    slots: &[PackedSlot],
    (level, pad_dst): (u32, bool),
) -> Result<(), VulkanError> {
    let (src_w, src_h) = from.size();
    let src_size = Size::from((src_w.cast_signed(), src_h.cast_signed()));
    let texel = [1.0 / src_w as f32, 1.0 / src_h as f32];
    record_atlas_pass(
        renderer,
        shader,
        from,
        into,
        slots,
        (level, pad_dst),
        |slot| {
            let src_rect = slot_rect_at_level(slot.content, level);
            kernel.atlas_params(
                texel,
                axis,
                linear_input,
                slot_uv_bounds(src_rect, src_size),
            )
        },
    )
}

fn record_atlas_pass<P: Params>(
    renderer: &mut Renderer,
    shader: &'static Shader,
    from: &Texture,
    into: &Texture,
    slots: &[PackedSlot],
    (dst_level, pad_dst): (u32, bool),
    mut make_params: impl FnMut(&PackedSlot) -> P,
) -> Result<(), VulkanError> {
    let (width, height) = into.size();
    let dst_size = Size::from((width.cast_signed(), height.cast_signed()));
    let dst_bounds = Rect::from_size(dst_size);
    let dst_rects: Vec<Rect> = slots
        .iter()
        .map(|slot| {
            let rect = if pad_dst {
                padded_rect_at_level(slot.padded, dst_level, dst_size)
            } else {
                slot_rect_at_level(slot.content, dst_level)
            };
            rect.intersection(dst_bounds).unwrap_or_default()
        })
        .collect();
    let Some(used) = dst_rects
        .iter()
        .copied()
        .filter(|rect| !rect.is_empty())
        .reduce(Rect::merge)
    else {
        return Ok(());
    };
    let (src_w, src_h) = from.size();
    let sampled = Sampled {
        image: from.clone(),
        src: Rectangle::from_size((f64::from(src_w), f64::from(src_h)).into()),
        transform: Transform::Normal,
        content: None,
    };
    let std_params = Standard {
        matrix: scene::affine(scene::projection(dst_size, Transform::Normal)),
        tex_matrix: scene::affine(scene::sampling_matrix(&sampled, dst_size)),
        alpha: 1.0,
        ..Standard::default()
    };
    let mut frame = renderer.frame(into, (width, height))?;
    frame.within(
        Region {
            x: used.loc.x.cast_unsigned(),
            y: used.loc.y.cast_unsigned(),
            width: used.size.w.cast_unsigned(),
            height: used.size.h.cast_unsigned(),
        },
        true,
    );
    for (slot, dst_rect) in slots.iter().zip(&dst_rects) {
        let quads = scene::instances(&[*dst_rect], dst_size, (0, 0));
        if quads.is_empty() {
            continue;
        }
        let params = make_params(slot);
        frame.effect(shader, &params, Some(from), std_params, &quads, false)?;
    }
    frame.record()
}

fn slot_rect_at_level(content: Rect, level: u32) -> Rect {
    if level == 0 {
        return content;
    }
    let shift = level.min(16);
    Rect::new(
        (content.loc.x >> shift, content.loc.y >> shift).into(),
        halved(content.size, shift),
    )
}

fn padded_rect_at_level(padded: Rect, level: u32, level_size: Size<i32, Physical>) -> Rect {
    let shift = level.min(16);
    let x0 = padded.loc.x >> shift;
    let y0 = padded.loc.y >> shift;
    let x1 = ((padded.loc.x + padded.size.w) >> shift).min(level_size.w);
    let y1 = ((padded.loc.y + padded.size.h) >> shift).min(level_size.h);
    Rect::new((x0, y0).into(), ((x1 - x0).max(1), (y1 - y0).max(1)).into())
}

fn virtual_area_for(output_area: Rect, content: Rect, atlas_size: Size<i32, Physical>) -> Rect {
    Rect::new(
        Point::from((
            output_area.loc.x - content.loc.x,
            output_area.loc.y - content.loc.y,
        )),
        atlas_size,
    )
}

fn align_up_checked(value: i32, step: i32) -> Option<i32> {
    if value <= 0 || step <= 0 {
        return None;
    }
    let rem = value % step;
    if rem == 0 {
        Some(value)
    } else {
        value.checked_add(step - rem)
    }
}

fn try_pack_width(
    order: &[usize],
    padded_sizes: &[Size<i32, Physical>],
    width: i32,
    step: i32,
) -> Option<WidthPacking> {
    let mut shelves = Shelves::new(Size::from((width, MAX_ATLAS_DIM)));
    let mut placements = vec![Point::default(); padded_sizes.len()];
    let mut used_w = 0_i32;
    for &idx in order {
        let size = padded_sizes[idx];
        let at = shelves.allocate(size)?;
        placements[idx] = at;
        used_w = used_w.max(at.x + size.w);
    }
    let used_h = shelves.bottom();
    let aligned_w = align_up_checked(used_w, step)?;
    let aligned_h = align_up_checked(used_h, step)?;
    if aligned_w > MAX_ATLAS_DIM
        || aligned_h > MAX_ATLAS_DIM
        || i64::from(aligned_w) * i64::from(aligned_h) > MAX_ATLAS_PIXELS
    {
        return None;
    }
    Some(WidthPacking {
        used: Size::from((aligned_w, aligned_h)),
        placements,
    })
}

fn bucketed_size(used: Size<i32, Physical>, step: i32, bucket: i32) -> Option<Size<i32, Physical>> {
    let bw = align_up_checked(used.w, bucket)
        .unwrap_or(MAX_ATLAS_DIM)
        .min(MAX_ATLAS_DIM);
    let bh = align_up_checked(used.h, bucket)
        .unwrap_or(MAX_ATLAS_DIM)
        .min(MAX_ATLAS_DIM);
    if bw % step == 0 && bh % step == 0 && i64::from(bw) * i64::from(bh) <= MAX_ATLAS_PIXELS {
        return Some(Size::from((bw, bh)));
    }
    if i64::from(used.w) * i64::from(used.h) <= MAX_ATLAS_PIXELS {
        Some(used)
    } else {
        None
    }
}

#[cfg(test)]
mod tests;
