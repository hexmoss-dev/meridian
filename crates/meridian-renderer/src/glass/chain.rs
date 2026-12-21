//! The blur itself: a linear half-float Dual Kawase pyramid with 4-tap
//! bilinear downsampling, or a full-resolution separable Gaussian with
//! precomputed weights and bilinear tap pairing.

use drm_fourcc::DrmFourcc;
use meridian_vulkan::{Renderer, Texture, VulkanError};

use crate::{
    geometry::{Physical, Rectangle, Size},
    gpu::{
        self,
        programs::{blur_down, blur_first, blur_up, gaussian, gaussian_first},
    },
    scene,
};

type Rect = Rectangle<i32, Physical>;

/// How far around a texel a pass reads, in the texels of the texture it
/// reads: taps a texel away at most, each filtered over the texels next to
/// it, and half a texel more where a size halved was rounded up.
const READS: i32 = 2;

const MAX_RECTS: usize = 4;

const MAX_GAUSSIAN_TAPS: usize = 24;

#[derive(Debug, Clone, Copy)]
struct GaussianKernel {
    deviation: f32,
    reach: i32,
    center_weight: f32,
    unpaired_count: f32,
    unpaired_taps: [[f32; 4]; 12],
    paired_count: f32,
    paired_taps: [[f32; 4]; 12],
}

/// Precomputed Gaussian pass parameters for `deviation` in texels along `axis`.
/// Uses bilinear tap pairing when `linear_input` is true (linear FP16 input).
pub(crate) fn gaussian_params(
    texel: [f32; 2],
    axis: [f32; 2],
    deviation: f32,
    linear_input: bool,
) -> gaussian::Params {
    let kernel = GaussianKernel::for_deviation(deviation);
    let (pair_count, taps) = if linear_input {
        (kernel.paired_count, kernel.paired_taps)
    } else {
        (kernel.unpaired_count, kernel.unpaired_taps)
    };
    gaussian::Params {
        texel,
        axis,
        center_weight: kernel.center_weight,
        pair_count,
        taps,
    }
}

impl GaussianKernel {
    fn new(deviation: f32) -> Self {
        Self::for_deviation(deviation.clamp(0.25, 8.0))
    }

    fn for_deviation(deviation: f32) -> Self {
        let deviation = deviation.clamp(0.0, 8.0);
        if deviation < 0.05 {
            return Self {
                deviation,
                reach: 0,
                center_weight: 1.0,
                unpaired_count: 0.0,
                unpaired_taps: [[0.0; 4]; 12],
                paired_count: 0.0,
                paired_taps: [[0.0; 4]; 12],
            };
        }
        let reach = (deviation * 3.0).ceil().min(MAX_GAUSSIAN_TAPS as f32) as u8;
        let reach_usize = usize::from(reach);
        let weights = gaussian_weights(f64::from(deviation), reach_usize);
        let (unpaired_taps, unpaired_count) = pack_unpaired(&weights, reach_usize);
        let (paired_taps, paired_count) = pack_paired(&weights, reach_usize);
        Self {
            deviation,
            reach: i32::from(reach),
            center_weight: weights[0] as f32,
            unpaired_count,
            unpaired_taps,
            paired_count,
            paired_taps,
        }
    }
}

/// The textures a picture of one size is blurred through. They hold light,
/// in half floats: averaged as encoded, dark and light meeting make a
/// darker middle than the light they add up to, and eight bits band.
#[derive(Debug)]
pub struct Chain {
    passes: Passes,
}

#[derive(Debug)]
enum Passes {
    Pyramid {
        base_size: Size<i32, Physical>,
        down: Vec<Texture>,
        /// Each doubling back, largest first, the deepest halving left out:
        /// as large as the picture first when `whole`, as its first halving
        /// otherwise. Empty for down-only pyramids (`Chain::pyramid` / `halving`).
        up: Vec<Texture>,
        active_halvings: u32,
        spread: f32,
        whole: bool,
        box_only: bool,
    },
    Gaussian {
        temp: Texture,
        blurred: Texture,
        kernel: Box<GaussianKernel>,
    },
}

impl Chain {
    /// For pictures `size` large, halved `halvings` times, each pass
    /// spreading `spread` of its usual reach, the blur ending at their size
    /// when `whole`, at half of it otherwise. When `halvings == 0`, blurs at
    /// full resolution with a separable Gaussian of deviation `spread`.
    ///
    /// # Errors
    /// When the GPU has no memory for its pictures.
    pub fn new(
        renderer: &mut Renderer,
        size: Size<i32, Physical>,
        halvings: u32,
        spread: f32,
        whole: bool,
    ) -> Result<Self, VulkanError> {
        if halvings == 0 {
            let size = (size.w.max(1), size.h.max(1));
            let temp = gpu::texture_of(renderer, "blur", DrmFourcc::Abgr16161616f, size)?;
            let blurred = gpu::texture_of(renderer, "blur", DrmFourcc::Abgr16161616f, size)?;
            return Ok(Self {
                passes: Passes::Gaussian {
                    temp,
                    blurred,
                    kernel: Box::new(GaussianKernel::new(spread)),
                },
            });
        }
        let base_size = Size::from((size.w.max(1), size.h.max(1)));
        let levels = halvings.clamp(1, 16);
        let mut texture = |level| {
            let dims = halved(base_size, level);
            gpu::texture_of(renderer, "blur", DrmFourcc::Abgr16161616f, (dims.w, dims.h))
        };
        let down = (1..=levels).map(&mut texture).collect::<Result<_, _>>()?;
        let up = (u32::from(!whole)..levels)
            .map(&mut texture)
            .collect::<Result<_, _>>()?;
        Ok(Self {
            passes: Passes::Pyramid {
                base_size,
                down,
                up,
                active_halvings: levels,
                spread,
                whole,
                box_only: false,
            },
        })
    }

    /// A `levels`-deep linear FP16 downsample pyramid for pictures `size`
    /// large, with no resident `up` textures: call [`Self::upsample`] to
    /// produce 1-tap pre-upsampled FP16 textures for arbitrary `(halvings, spread)`.
    ///
    /// # Errors
    /// When the GPU has no memory for its pictures.
    pub fn pyramid(
        renderer: &mut Renderer,
        size: Size<i32, Physical>,
        levels: u32,
    ) -> Result<Self, VulkanError> {
        let base_size = Size::from((size.w.max(1), size.h.max(1)));
        let levels = levels.clamp(1, 16);
        let down = (1..=levels)
            .map(|level| {
                let dims = halved(base_size, level);
                gpu::texture_of(renderer, "blur", DrmFourcc::Abgr16161616f, (dims.w, dims.h))
            })
            .collect::<Result<_, _>>()?;
        Ok(Self {
            passes: Passes::Pyramid {
                base_size,
                down,
                up: Vec::new(),
                active_halvings: levels,
                spread: 1.0,
                whole: false,
                box_only: false,
            },
        })
    }

    /// Halvings alone, `halvings` of them, of pictures `size` large: each
    /// texel the mean of the four under it, spread no further.
    ///
    /// # Errors
    /// When the GPU has no memory for its pictures.
    pub fn halving(
        renderer: &mut Renderer,
        size: Size<i32, Physical>,
        halvings: u32,
    ) -> Result<Self, VulkanError> {
        let base_size = Size::from((size.w.max(1), size.h.max(1)));
        let levels = halvings.clamp(1, 16);
        let down = (1..=levels)
            .map(|level| {
                let dims = halved(base_size, level);
                gpu::texture_of(renderer, "blur", DrmFourcc::Abgr16161616f, (dims.w, dims.h))
            })
            .collect::<Result<_, _>>()?;
        Ok(Self {
            passes: Passes::Pyramid {
                base_size,
                down,
                up: Vec::new(),
                active_halvings: levels,
                spread: 0.0,
                whole: false,
                box_only: true,
            },
        })
    }

    /// Number of allocated downsample levels (`0` for a full-res Gaussian chain).
    #[must_use]
    pub fn levels(&self) -> u32 {
        match &self.passes {
            Passes::Pyramid { down, .. } => down.len() as u32,
            Passes::Gaussian { .. } => 0,
        }
    }

    /// Updates active blur parameters in place without reallocating textures.
    /// Returns `false` when switching modes or when more pyramid levels are
    /// required than currently allocated.
    pub fn set_blur(&mut self, halvings: u32, spread: f32) -> bool {
        match &mut self.passes {
            Passes::Pyramid {
                down,
                active_halvings,
                spread: active_spread,
                box_only,
                ..
            } if halvings > 0 && !*box_only => {
                if halvings > down.len() as u32 {
                    return false;
                }
                *active_halvings = halvings;
                *active_spread = spread;
                true
            }
            Passes::Gaussian { kernel, .. } if halvings == 0 && spread > 0.0 => {
                let clamped = spread.clamp(0.25, 8.0);
                if (kernel.deviation - clamped).abs() > 1e-6 {
                    **kernel = GaussianKernel::new(clamped);
                }
                true
            }
            _ => false,
        }
    }

    /// Appends missing deeper levels up to `levels` without reallocating
    /// existing levels. When `populated` is true, blurs only the newly
    /// appended `down` levels from the previous deepest level.
    ///
    /// # Errors
    /// When the GPU refuses a texture or pass.
    pub fn extend_levels(
        &mut self,
        renderer: &mut Renderer,
        levels: u32,
        populated: bool,
    ) -> Result<bool, VulkanError> {
        let Passes::Pyramid {
            base_size,
            down,
            up,
            spread,
            box_only,
            ..
        } = &mut self.passes
        else {
            return Ok(false);
        };
        let target = levels.clamp(1, 16) as usize;
        if target <= down.len() {
            return Ok(false);
        }
        let had_up = !up.is_empty();
        let down_spread = if *box_only { 0.0 } else { spread.max(1.0) };
        for level in (down.len() as u32 + 1)..=(target as u32) {
            if had_up {
                let up_dims = halved(*base_size, level - 1);
                up.push(gpu::texture_of(
                    renderer,
                    "blur",
                    DrmFourcc::Abgr16161616f,
                    (up_dims.w, up_dims.h),
                )?);
            }
            let dims = halved(*base_size, level);
            let tex =
                gpu::texture_of(renderer, "blur", DrmFourcc::Abgr16161616f, (dims.w, dims.h))?;
            if populated {
                let prev = &down[down.len() - 1];
                pass_down(renderer, prev, &tex, down_spread, &[Rect::from_size(dims)])?;
            }
            down.push(tex);
        }
        Ok(true)
    }

    /// Re-runs only the `blur_up` passes using the already-populated `down`
    /// pyramid (for in-place clarity/spread changes with zero `behind` redraw
    /// and zero `blur_down` work).
    ///
    /// # Errors
    /// When the GPU fails.
    pub fn reblur_up(&mut self, renderer: &mut Renderer) -> Result<Vec<Rect>, VulkanError> {
        let Passes::Pyramid {
            down,
            up,
            active_halvings,
            spread,
            whole,
            ..
        } = &self.passes
        else {
            return Ok(Vec::new());
        };
        let active = (*active_halvings as usize).clamp(1, down.len());
        let up_end = up_count(active, *whole).min(up.len());
        if up_end == 0 {
            let (w, h) = down[active - 1].size();
            return Ok(vec![Rect::from_size(
                (w.cast_signed(), h.cast_signed()).into(),
            )]);
        }
        let mut from = down[active - 1].clone();
        let mut final_rect = Rect::default();
        for level in up[..up_end].iter().rev() {
            let (w, h) = level.size();
            final_rect = Rect::from_size((w.cast_signed(), h.cast_signed()).into());
            pass_blur(
                renderer,
                &blur_up::SHADER,
                &from,
                level,
                *spread,
                &[final_rect],
            )?;
            from = level.clone();
        }
        Ok(vec![final_rect])
    }

    /// Expected texture dimensions for [`Self::upsample_into`] stopping at
    /// `stop_level`.
    #[must_use]
    pub fn upsample_size(&self, stop_level: u32) -> Option<(u32, u32)> {
        let Passes::Pyramid { base_size, .. } = &self.passes else {
            return None;
        };
        let dims = halved(*base_size, stop_level.min(16));
        Some((dims.w.cast_unsigned(), dims.h.cast_unsigned()))
    }

    /// Upsamples from `down[halvings - 1]` up to `stop_level`, writing the
    /// final pass into `dst` in place when its size and device match and
    /// reusing `scratch` for intermediate levels.
    ///
    /// # Errors
    /// When the GPU refuses a texture or pass, or when `halvings` is zero or
    /// exceeds `self.levels()`.
    pub fn upsample_into(
        &self,
        renderer: &mut Renderer,
        halvings: u32,
        spread: f32,
        stop_level: u32,
        dst: &mut Option<Texture>,
        scratch: &mut Vec<Option<Texture>>,
    ) -> Result<Texture, VulkanError> {
        let Passes::Pyramid {
            base_size, down, ..
        } = &self.passes
        else {
            return Err(VulkanError::Misuse("upsample requires a pyramid chain"));
        };
        if halvings == 0 || halvings as usize > down.len() {
            return Err(VulkanError::Misuse(
                "upsample halvings out of pyramid range",
            ));
        }
        let stop = stop_level.min(halvings);
        let mut from = down[halvings as usize - 1].clone();
        for level in (stop..halvings).rev() {
            let dims = halved(*base_size, level);
            let target = if level == stop {
                reuse_or_alloc_blur(renderer, dst, dims)?
            } else {
                let idx = level as usize;
                if scratch.len() <= idx {
                    scratch.resize(idx + 1, None);
                }
                reuse_or_alloc_blur(renderer, &mut scratch[idx], dims)?
            };
            let rect = Rect::from_size(dims);
            pass_blur(renderer, &blur_up::SHADER, &from, &target, spread, &[rect])?;
            from = target;
        }
        Ok(from)
    }

    /// Upsamples from `down[halvings - 1]` back up to half size (`!whole`) or
    /// full size (`whole`) with `spread`, returning a single 1-tap FP16 texture.
    ///
    /// # Errors
    /// When the GPU refuses a texture or pass, or when `halvings` is zero or
    /// exceeds `self.levels()`.
    pub fn upsample(
        &self,
        renderer: &mut Renderer,
        halvings: u32,
        spread: f32,
        whole: bool,
    ) -> Result<Texture, VulkanError> {
        self.upsample_into(
            renderer,
            halvings,
            spread,
            u32::from(!whole),
            &mut None,
            &mut Vec::new(),
        )
    }

    /// The smallest halving, in light.
    pub fn smallest(&self) -> &Texture {
        match &self.passes {
            Passes::Pyramid { down, .. } => down.last().unwrap_or_else(|| self.blurred()),
            Passes::Gaussian { blurred, .. } => blurred,
        }
    }

    /// Blurs `picture`, encoded as drawn, again where `changed` reaches,
    /// in its pixels: where the blur changed, in `self.blurred()`'s pixels.
    ///
    /// # Errors
    /// When the GPU fails.
    pub fn blur(
        &mut self,
        renderer: &mut Renderer,
        picture: &Texture,
        changed: &[Rect],
    ) -> Result<Vec<Rect>, VulkanError> {
        match &self.passes {
            Passes::Gaussian {
                temp,
                blurred,
                kernel,
            } => blur_gaussian(renderer, picture, temp, blurred, kernel, changed),
            Passes::Pyramid {
                down,
                up,
                active_halvings,
                spread,
                whole,
                box_only,
                ..
            } => blur_pyramid(
                renderer,
                picture,
                (down, up),
                (*active_halvings, *spread, *whole, *box_only),
                changed,
            ),
        }
    }

    /// The blur, in light, ready for single-tap bilinear sampling.
    pub fn blurred(&self) -> &Texture {
        match &self.passes {
            Passes::Pyramid {
                down,
                up,
                active_halvings,
                whole,
                ..
            } => {
                if up_count(*active_halvings as usize, *whole) == 0 {
                    &down[0]
                } else {
                    up.first().unwrap_or_else(|| &down[0])
                }
            }
            Passes::Gaussian { blurred, .. } => blurred,
        }
    }
}

fn up_count(active_halvings: usize, whole: bool) -> usize {
    if whole {
        active_halvings
    } else {
        active_halvings.saturating_sub(1)
    }
}

fn erfc_approx(x: f64) -> f64 {
    let z = x.abs();
    let t = 1.0 / (1.0 + 0.5 * z);
    let poly = -1.26551223
        + t * (1.00002368
            + t * (0.37409196
                + t * (0.09678418
                    + t * (-0.18628806
                        + t * (0.27886807
                            + t * (-1.13520398
                                + t * (1.48851587 + t * (-0.82215223 + t * 0.17087277))))))));
    let val = t * (-z * z + poly).exp();
    if x >= 0.0 { val } else { 2.0 - val }
}

fn gaussian_weights(deviation: f64, reach: usize) -> [f64; MAX_GAUSSIAN_TAPS + 1] {
    let across = deviation * std::f64::consts::SQRT_2;
    let mut weights = [0.0; MAX_GAUSSIAN_TAPS + 1];
    let mut near = erfc_approx(0.5 / across);
    weights[0] = 1.0 - near;
    let mut total = weights[0];
    for (k, slot) in weights.iter_mut().enumerate().skip(1).take(reach) {
        let far = erfc_approx((k as f64 + 0.5) / across);
        let share = 0.5 * (near - far);
        *slot = share;
        total += 2.0 * share;
        near = far;
    }
    if total > 0.0 {
        for slot in weights.iter_mut().take(reach + 1) {
            *slot /= total;
        }
    }
    weights
}

fn pack_unpaired(weights: &[f64; MAX_GAUSSIAN_TAPS + 1], reach: usize) -> ([[f32; 4]; 12], f32) {
    let mut taps = [[0.0; 4]; 12];
    for (k, &weight) in weights.iter().enumerate().take(reach + 1).skip(1) {
        let idx = k - 1;
        let slot = idx / 2;
        if idx.is_multiple_of(2) {
            taps[slot][0] = k as f32;
            taps[slot][1] = weight as f32;
        } else {
            taps[slot][2] = k as f32;
            taps[slot][3] = weight as f32;
        }
    }
    (taps, reach as f32)
}

fn pack_paired(weights: &[f64; MAX_GAUSSIAN_TAPS + 1], reach: usize) -> ([[f32; 4]; 12], f32) {
    let mut taps = [[0.0; 4]; 12];
    let mut count = 0usize;
    let mut k = 1usize;
    while k <= reach {
        let (offset, weight) = if k < reach {
            let wa = weights[k];
            let wb = weights[k + 1];
            let sum = wa + wb;
            let off = if sum > 0.0 {
                (k as f64 * wa + (k + 1) as f64 * wb) / sum
            } else {
                k as f64
            };
            k += 2;
            (off as f32, sum as f32)
        } else {
            let off = k as f32;
            let w = weights[k] as f32;
            k += 1;
            (off, w)
        };
        let slot = count / 2;
        if count.is_multiple_of(2) {
            taps[slot][0] = offset;
            taps[slot][1] = weight;
        } else {
            taps[slot][2] = offset;
            taps[slot][3] = weight;
        }
        count += 1;
    }
    (taps, count as f32)
}

fn reached(rects: &[Rect], level: &Texture, reach: impl Fn(Rect) -> Rect) -> Vec<Rect> {
    let (width, height) = level.size();
    let whole = Rect::from_size((width.cast_signed(), height.cast_signed()).into());
    let rects: Vec<Rect> = rects
        .iter()
        .filter_map(|&rect| reach(rect).intersection(whole))
        .collect();
    if rects.len() > MAX_RECTS {
        rects.into_iter().reduce(Rect::merge).into_iter().collect()
    } else {
        rects
    }
}

fn grown(rect: Rect, by: i32) -> Rect {
    Rect::new(
        (rect.loc.x - by, rect.loc.y - by).into(),
        (rect.size.w + 2 * by, rect.size.h + 2 * by).into(),
    )
}

fn halved_out(rect: Rect) -> Rect {
    let (left, top) = (rect.loc.x.div_euclid(2), rect.loc.y.div_euclid(2));
    let right = (rect.loc.x + rect.size.w + 1).div_euclid(2);
    let bottom = (rect.loc.y + rect.size.h + 1).div_euclid(2);
    Rect::new((left, top).into(), (right - left, bottom - top).into())
}

fn doubled(rect: Rect) -> Rect {
    Rect::new(
        (rect.loc.x * 2, rect.loc.y * 2).into(),
        (rect.size.w * 2, rect.size.h * 2).into(),
    )
}

fn reuse_or_alloc_blur(
    renderer: &mut Renderer,
    slot: &mut Option<Texture>,
    dims: Size<i32, Physical>,
) -> Result<Texture, VulkanError> {
    let wanted = (dims.w.cast_unsigned(), dims.h.cast_unsigned());
    if let Some(tex) = slot
        .as_ref()
        .filter(|tex| tex.size() == wanted && tex.on(renderer.device()))
    {
        return Ok(tex.clone());
    }
    let tex = gpu::texture_of(renderer, "blur", DrmFourcc::Abgr16161616f, (dims.w, dims.h))?;
    *slot = Some(tex.clone());
    Ok(tex)
}

fn halved(size: Size<i32, Physical>, times: u32) -> Size<i32, Physical> {
    let (mut w, mut h) = (size.w.max(1), size.h.max(1));
    for _ in 0..times {
        (w, h) = ((w + 1) / 2, (h + 1) / 2);
    }
    (w, h).into()
}

fn blur_gaussian(
    renderer: &mut Renderer,
    picture: &Texture,
    temp: &Texture,
    blurred: &Texture,
    kernel: &GaussianKernel,
    changed: &[Rect],
) -> Result<Vec<Rect>, VulkanError> {
    let reach = kernel.reach;
    let horiz = reached(changed, temp, |rect| {
        Rect::new(
            (rect.loc.x - reach, rect.loc.y).into(),
            (rect.size.w + 2 * reach, rect.size.h).into(),
        )
    });
    pass_gaussian(
        renderer,
        &gaussian_first::SHADER,
        picture,
        temp,
        [1.0, 0.0],
        (
            kernel.center_weight,
            kernel.unpaired_count,
            &kernel.unpaired_taps,
        ),
        &horiz,
    )?;
    let rects = reached(&horiz, blurred, |rect| {
        Rect::new(
            (rect.loc.x, rect.loc.y - reach).into(),
            (rect.size.w, rect.size.h + 2 * reach).into(),
        )
    });
    pass_gaussian(
        renderer,
        &gaussian::SHADER,
        temp,
        blurred,
        [0.0, 1.0],
        (
            kernel.center_weight,
            kernel.paired_count,
            &kernel.paired_taps,
        ),
        &rects,
    )?;
    Ok(rects)
}

fn blur_pyramid(
    renderer: &mut Renderer,
    picture: &Texture,
    (down, up): (&[Texture], &[Texture]),
    (active_halvings, spread, whole, box_only): (u32, f32, bool, bool),
    changed: &[Rect],
) -> Result<Vec<Rect>, VulkanError> {
    // Clamp positive down-pass spread to at least 1.0 so the prefilter always
    // spans the full 2x decimation footprint even at high clarity.
    let down_spread = if box_only {
        0.0
    } else if spread > 0.0 {
        spread.max(1.0)
    } else {
        0.0
    };
    let active = (active_halvings as usize).clamp(1, down.len());
    let mut from = picture.clone();
    let mut rects = changed.to_vec();
    let mut active_rects = Vec::new();
    for (index, level) in down.iter().enumerate() {
        rects = reached(&rects, level, |rect| halved_out(grown(rect, READS)));
        if index == 0 {
            pass_blur(
                renderer,
                &blur_first::SHADER,
                &from,
                level,
                down_spread,
                &rects,
            )?;
        } else {
            pass_down(renderer, &from, level, down_spread, &rects)?;
        }
        if index + 1 == active {
            active_rects.clone_from(&rects);
        }
        from = level.clone();
    }
    let up_end = up_count(active, whole).min(up.len());
    if up_end == 0 {
        return Ok(active_rects);
    }
    from = down[active - 1].clone();
    let mut up_rects = active_rects;
    for level in up[..up_end].iter().rev() {
        up_rects = reached(&up_rects, level, |rect| doubled(grown(rect, READS)));
        pass_blur(renderer, &blur_up::SHADER, &from, level, spread, &up_rects)?;
        from = level.clone();
    }
    Ok(up_rects)
}

fn pass_down(
    renderer: &mut Renderer,
    from: &Texture,
    into: &Texture,
    down_spread: f32,
    rects: &[Rect],
) -> Result<(), VulkanError> {
    let (width, height) = from.size();
    let spread = if down_spread > 0.0
        && (down_spread - 1.0).abs() < 1e-5
        && width.is_multiple_of(2)
        && height.is_multiple_of(2)
    {
        -1.0
    } else {
        down_spread
    };
    pass_blur(renderer, &blur_down::SHADER, from, into, spread, rects)
}

fn pass_gaussian(
    renderer: &mut Renderer,
    shader: &'static meridian_vulkan::Shader,
    from: &Texture,
    into: &Texture,
    axis: [f32; 2],
    (center_weight, pair_count, taps): (f32, f32, &[[f32; 4]; 12]),
    rects: &[Rect],
) -> Result<(), VulkanError> {
    let (width, height) = from.size();
    scene::pass_over(
        renderer,
        shader,
        &gaussian::Params {
            texel: [1.0 / width as f32, 1.0 / height as f32],
            axis,
            center_weight,
            pair_count,
            taps: *taps,
        },
        Some(from),
        into,
        rects,
    )?;
    Ok(())
}

fn pass_blur(
    renderer: &mut Renderer,
    shader: &'static meridian_vulkan::Shader,
    from: &Texture,
    into: &Texture,
    spread: f32,
    rects: &[Rect],
) -> Result<(), VulkanError> {
    let (width, height) = from.size();
    scene::pass_over(
        renderer,
        shader,
        &blur_first::Params {
            texel: [1.0 / width as f32, 1.0 / height as f32],
            spread,
        },
        Some(from),
        into,
        rects,
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::fs::File;

    use meridian_vulkan::Region;

    use super::*;

    const ABGR: u32 = u32::from_le_bytes(*b"AB24");
    const SIZE: (i32, i32) = (397, 261);

    fn renderer() -> Renderer {
        let node = crate::gpu::testing::test_node().map(|path| {
            let file = File::open(path).expect("the node opens");
            rustix::fs::fstat(&file).expect("the node stats").st_rdev
        });
        gpu::open(node, true).expect("a renderer")
    }

    fn picture(renderer: &mut Renderer, lit: Option<Rect>) -> Texture {
        let (width, height) = SIZE;
        let mut bytes = Vec::new();
        for y in 0..height {
            for x in 0..width {
                let white = lit.is_some_and(|lit| lit.contains((x, y)));
                let stripe = if (x / 7 + y / 5) % 2 == 0 { 230 } else { 20 };
                let [r, g, b] = if white {
                    [255; 3]
                } else {
                    [stripe, (x * 2) as u8, (y * 4) as u8]
                };
                bytes.extend([r, g, b, 255]);
            }
        }
        renderer
            .import_memory(
                &bytes,
                ABGR,
                (width as u32, height as u32),
                width as usize * 4,
                false,
            )
            .expect("the picture uploads")
    }

    fn pixels(renderer: &mut Renderer, tex: &Texture) -> Vec<u8> {
        let (width, height) = tex.size();
        let region = Region {
            x: 0,
            y: 0,
            width,
            height,
        };
        renderer
            .read(tex, region)
            .and_then(|readback| readback.rgba())
            .expect("the blur reads back")
    }

    fn light(renderer: &mut Renderer, tex: &Texture) -> (usize, usize, Vec<[f32; 4]>) {
        let (width, height) = tex.size();
        let region = Region {
            x: 0,
            y: 0,
            width,
            height,
        };
        let texels = renderer
            .read_halves(tex, region)
            .and_then(|readback| readback.halves())
            .expect("the blur reads back");
        (width as usize, height as usize, texels)
    }

    fn half_bits(v: f32) -> u16 {
        let bits = v.to_bits();
        let sign = ((bits >> 16) & 0x8000) as u16;
        let exp = ((bits >> 23) & 0xff).cast_signed() - 127 + 15;
        let mant = (bits >> 13) & 0x03ff;
        if exp <= 0 {
            sign
        } else if exp >= 31 {
            sign | 0x7c00
        } else {
            sign | ((exp as u16) << 10) | mant as u16
        }
    }

    #[test]
    fn a_blur_again_where_the_picture_changed_matches_one_of_all_of_it() {
        let mut renderer = renderer();
        let whole = Rect::from_size(SIZE.into());
        let lits = [
            Rect::new((200, 120).into(), (5, 3).into()),
            Rect::new((0, 0).into(), (1, 1).into()),
            Rect::new((391, 258).into(), (6, 3).into()),
            Rect::new((180, 90).into(), (4, 4).into()),
        ];
        for ((halvings, spread, whole_size), lit) in [
            (4, 1.0, true),
            (3, 0.7, false),
            (5, 1.0, true),
            (0, 1.5, true),
        ]
        .into_iter()
        .zip(lits)
        {
            let before = picture(&mut renderer, None);
            let after = picture(&mut renderer, Some(lit));
            let mut kept = Chain::new(&mut renderer, SIZE.into(), halvings, spread, whole_size)
                .expect("a chain");
            kept.blur(&mut renderer, &before, &[whole]).expect("a blur");
            let changed = kept.blur(&mut renderer, &after, &[lit]).expect("a blur");
            let mut fresh = Chain::new(&mut renderer, SIZE.into(), halvings, spread, whole_size)
                .expect("a chain");
            fresh.blur(&mut renderer, &after, &[whole]).expect("a blur");
            let width = kept.blurred().size().0.cast_signed();
            let (kept, fresh) = (
                pixels(&mut renderer, kept.blurred()),
                pixels(&mut renderer, fresh.blurred()),
            );
            for ((kept, fresh), at) in kept.chunks(4).zip(fresh.chunks(4)).zip(0..) {
                let apart = kept.iter().zip(fresh).map(|(k, f)| k.abs_diff(*f)).max();
                if apart == Some(0) {
                    continue;
                }
                let point = (at % width, at / width);
                assert!(
                    apart <= Some(1) && changed.iter().any(|rect| rect.contains(point)),
                    "{halvings} halvings: {kept:?} kept at {point:?}, {fresh:?} anew, {changed:?} changed"
                );
            }
            assert!(
                changed.iter().all(|rect| rect.size.w < width),
                "{changed:?} spans the blur"
            );
        }
    }

    #[test]
    fn a_blur_far_enough_ends_at_half_size_and_looks_as_one_at_whole_size() {
        let mut renderer = renderer();
        let whole = Rect::from_size(SIZE.into());
        let encoded = |light: f32| light.clamp(0.0, 1.0).powf(1.0 / 2.2) * 255.0;
        for halvings in super::super::backdrop::HALVED_FROM..=6 {
            let stripes = picture(&mut renderer, None);
            let mut kept = Vec::new();
            for whole_size in [true, false] {
                let mut chain = Chain::new(&mut renderer, SIZE.into(), halvings, 1.0, whole_size)
                    .expect("a chain");
                chain
                    .blur(&mut renderer, &stripes, &[whole])
                    .expect("a blur");
                kept.push(light(&mut renderer, chain.blurred()));
            }
            let ((width, height, full), (half_width, half_height, half)) = (&kept[0], &kept[1]);
            assert_eq!((*width, *height), (397, 261));
            let at = |x: usize, size: usize, half: usize| {
                let place = ((x as f32 + 0.5) / size as f32 * half as f32 - 0.5)
                    .clamp(0.0, half as f32 - 1.0);
                let low = place.floor() as usize;
                (low, (low + 1).min(half - 1), place - low as f32)
            };
            for y in 0..*height {
                let (top, bottom, down) = at(y, *height, *half_height);
                for x in 0..*width {
                    let (left, right, across) = at(x, *width, *half_width);
                    for channel in 0..3 {
                        let texel = |x: usize, y: usize| half[y * half_width + x][channel];
                        let row =
                            |y: usize| texel(left, y) * (1.0 - across) + texel(right, y) * across;
                        let up = row(top) * (1.0 - down) + row(bottom) * down;
                        let apart = (encoded(up) - encoded(full[y * width + x][channel])).abs();
                        assert!(
                            apart < 0.5,
                            "{halvings} halvings: {apart} of 255 apart at {x}, {y}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn four_tap_blur_down_matches_nine_tap_tent_on_even_dimensions() {
        let mut renderer = renderer();
        let (width, height) = (128u32, 96u32);
        let mut halves_in = Vec::with_capacity((width * height * 4) as usize);
        for y in 0..height {
            for x in 0..width {
                let red = ((x * 7 + y * 3) % 256) as f32 / 255.0;
                let green = ((x * 13 + y * 5) % 256) as f32 / 255.0;
                let blue = ((x + y * 11) % 256) as f32 / 255.0;
                for v in [red, green, blue, 1.0_f32] {
                    halves_in.extend_from_slice(&half_bits(v).to_le_bytes());
                }
            }
        }
        let src = renderer
            .import_memory(
                &halves_in,
                DrmFourcc::Abgr16161616f as u32,
                (width, height),
                width as usize * 8,
                false,
            )
            .expect("upload fp16");
        let fast_dst = gpu::texture_of(
            &mut renderer,
            "fast_down",
            DrmFourcc::Abgr16161616f,
            (64, 48),
        )
        .expect("fast dst");
        let tent_dst = gpu::texture_of(
            &mut renderer,
            "tent_down",
            DrmFourcc::Abgr16161616f,
            (64, 48),
        )
        .expect("tent dst");
        let whole = Rect::from_size((64, 48).into());
        pass_blur(
            &mut renderer,
            &blur_down::SHADER,
            &src,
            &fast_dst,
            -1.0,
            &[whole],
        )
        .expect("4-tap pass");
        pass_blur(
            &mut renderer,
            &blur_down::SHADER,
            &src,
            &tent_dst,
            1.0,
            &[whole],
        )
        .expect("9-tap pass");
        let (_, _, fast) = light(&mut renderer, &fast_dst);
        let (_, _, tent) = light(&mut renderer, &tent_dst);
        let max_diff = fast
            .iter()
            .zip(&tent)
            .flat_map(|(a, b)| a.iter().zip(b).map(|(x, y)| (x - y).abs()))
            .fold(0.0_f32, f32::max);
        assert!(
            max_diff < 1e-3,
            "4-tap bilinear blur_down diverged from 9-tap tent by {max_diff}"
        );
    }

    #[test]
    fn pyramid_upsample_matches_full_chain_blurred_texture() {
        let mut renderer = renderer();
        let whole = Rect::from_size(SIZE.into());
        let stripes = picture(&mut renderer, None);
        let mut shared = Chain::pyramid(&mut renderer, SIZE.into(), 5).expect("pyramid");
        shared
            .blur(&mut renderer, &stripes, &[whole])
            .expect("down");

        for (halvings, spread, whole_size) in
            [(4, 0.656_f32, false), (3, 0.8, true), (5, 1.0, false)]
        {
            let upsampled = shared
                .upsample(&mut renderer, halvings, spread, whole_size)
                .expect("upsample");
            let mut full = Chain::new(&mut renderer, SIZE.into(), halvings, spread, whole_size)
                .expect("full chain");
            full.blur(&mut renderer, &stripes, &[whole]).expect("full");
            assert_eq!(upsampled.size(), full.blurred().size());
            let (_, _, up_px) = light(&mut renderer, &upsampled);
            let (_, _, full_px) = light(&mut renderer, full.blurred());
            let max_diff = up_px
                .iter()
                .zip(&full_px)
                .flat_map(|(a, b)| a.iter().zip(b).map(|(x, y)| (x - y).abs()))
                .fold(0.0_f32, f32::max);
            assert!(
                max_diff < 1e-4,
                "pyramid upsample ({halvings}, {spread}, {whole_size}) differed by {max_diff}"
            );
        }
    }

    #[test]
    fn upsample_into_reuses_destination_and_scratch_in_place() {
        let mut renderer = renderer();
        let whole = Rect::from_size(SIZE.into());
        let stripes = picture(&mut renderer, None);
        let mut shared = Chain::pyramid(&mut renderer, SIZE.into(), 5).expect("pyramid");
        shared
            .blur(&mut renderer, &stripes, &[whole])
            .expect("down");

        let mut dst = None;
        let mut scratch = Vec::new();
        let first = shared
            .upsample_into(&mut renderer, 5, 0.9, 2, &mut dst, &mut scratch)
            .expect("first upsample");
        assert_eq!(first.size(), shared.upsample_size(2).expect("quarter size"));
        let scratch3 = scratch[3].as_ref().expect("level 3 scratch").clone();
        let scratch4 = scratch[4].as_ref().expect("level 4 scratch").clone();

        let second = shared
            .upsample_into(&mut renderer, 4, 0.6, 2, &mut dst, &mut scratch)
            .expect("second upsample");
        assert!(
            second.same(&first),
            "upsample_into must reuse same-size dst texture in place"
        );
        assert!(
            scratch[3].as_ref().is_some_and(|tex| tex.same(&scratch3)),
            "upsample_into must reuse intermediate scratch textures in place"
        );
        assert!(scratch[4].as_ref().is_some_and(|tex| tex.same(&scratch4)));
    }

    #[test]
    fn a_rectangle_halved_keeps_every_texel_it_touches() {
        let halved = halved_out(Rect::new((3, 4).into(), (2, 1).into()));
        assert_eq!(halved, Rect::new((1, 2).into(), (2, 1).into()));
        let halved = halved_out(Rect::new((-3, 0).into(), (1, 1).into()));
        assert_eq!(halved, Rect::new((-2, 0).into(), (1, 1).into()));
    }

    #[test]
    fn halving_rounds_up_and_never_empties() {
        assert_eq!(halved((100, 30).into(), 2), (25, 8).into());
        assert_eq!(halved((5, 5).into(), 6), (1, 1).into());
        assert_eq!(halved((0, 7).into(), 0), (1, 7).into());
    }

    #[test]
    fn thin_glyph_scrolling_at_default_clarity_spread_stays_free_of_aliasing_shimmer() {
        let mut renderer = renderer();
        let size = (96_i32, 96_i32);
        let whole = Rect::from_size(size.into());
        let (width, height) = (size.0 as usize, size.1 as usize);

        let mut peaks = Vec::new();
        for dx in 0..8usize {
            let mut bytes = vec![0u8; width * height * 4];
            for px in bytes.as_chunks_mut::<4>().0 {
                px[3] = 255;
            }
            let mut put = |x: usize, y: usize| {
                let at = (y * width + x) * 4;
                bytes[at..at + 4].copy_from_slice(&[255, 255, 255, 255]);
            };
            let (ox, oy) = (40 + dx, 40);
            for y in 0..9 {
                put(ox, oy + y);
                put(ox + 6, oy + y);
            }
            for x in 0..7 {
                put(ox + x, oy + 4);
            }
            let src = renderer
                .import_memory(
                    &bytes,
                    ABGR,
                    (width as u32, height as u32),
                    width * 4,
                    false,
                )
                .expect("glyph uploads");
            let mut chain = Chain::new(&mut renderer, size.into(), 3, 0.656, true).expect("chain");
            chain.blur(&mut renderer, &src, &[whole]).expect("blur");
            let (_, _, halves) = light(&mut renderer, chain.blurred());
            let peak = halves.iter().map(|texel| texel[0]).fold(0.0_f32, f32::max);
            peaks.push(peak);
        }
        let min_peak = peaks.iter().copied().fold(f32::INFINITY, f32::min);
        let max_peak = peaks.iter().copied().fold(0.0_f32, f32::max);
        let mean = peaks.iter().sum::<f32>() / peaks.len() as f32;
        let ripple = (max_peak - min_peak) / mean;
        assert!(
            ripple < 0.08,
            "thin glyph peak pulsed by {:.1}% across 1 px scroll steps (peaks={peaks:?})",
            ripple * 100.0
        );
    }
}
