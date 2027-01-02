//! The blur itself: a linear half-float Dual Kawase pyramid with 4-tap
//! bilinear downsampling, or a full/half-resolution separable Gaussian with
//! precomputed weights and bilinear tap pairing.

mod gaussian;

pub(super) use self::gaussian::GaussianKernel;
pub(crate) use gaussian::gaussian_params;

use drm_fourcc::DrmFourcc;
use meridian_vulkan::{Renderer, Texture, VulkanError};

use self::gaussian::{blur_gaussian, blur_half_from_down0, blur_half_gaussian};
use crate::{
    geometry::{Physical, Rectangle, Size},
    gpu::{
        self,
        programs::{blur_down, blur_first, blur_up, halved},
    },
    scene,
};

type Rect = Rectangle<i32, Physical>;

/// How far around a texel a pass reads, in the texels of the texture it
/// reads: taps a texel away at most, each filtered over the texels next to
/// it, and half a texel more where a size halved was rounded up.
const READS: i32 = 2;

const MAX_RECTS: usize = 4;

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
        perceptual: bool,
        half_gaussian: Option<(Texture, Texture, Box<GaussianKernel>)>,
        populated_down: usize,
    },
    Gaussian {
        temp: Texture,
        blurred: Texture,
        kernel: Box<GaussianKernel>,
    },
    HalfGaussian {
        half: Texture,
        temp: Texture,
        blurred: Texture,
        kernel: Box<GaussianKernel>,
    },
}

impl Chain {
    /// For pictures `size` large, halved `halvings` times, each pass
    /// spreading `spread` of its usual reach, the blur ending at their size
    /// when `whole`, at half of it otherwise. When `halvings == 0`, blurs with
    /// a separable Gaussian of physical deviation `spread` (full-resolution
    /// through `4 px`, half-resolution FP16 above `4 px`).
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
        let base_size = Size::from((size.w.max(1), size.h.max(1)));
        if halvings == 0 && spread > super::FULL_RES_GAUSSIAN_MAX_SIGMA {
            let dims = halved(base_size, 1);
            let half =
                gpu::texture_of(renderer, "blur", DrmFourcc::Abgr16161616f, (dims.w, dims.h))?;
            let temp =
                gpu::texture_of(renderer, "blur", DrmFourcc::Abgr16161616f, (dims.w, dims.h))?;
            let blurred =
                gpu::texture_of(renderer, "blur", DrmFourcc::Abgr16161616f, (dims.w, dims.h))?;
            return Ok(Self {
                passes: Passes::HalfGaussian {
                    half,
                    temp,
                    blurred,
                    kernel: Box::new(GaussianKernel::new(super::half_gaussian_sigma(spread))),
                },
            });
        }
        if halvings == 0 {
            let size = (base_size.w, base_size.h);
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
                perceptual: false,
                half_gaussian: None,
                populated_down: levels as usize,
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
                perceptual: false,
                half_gaussian: None,
                populated_down: levels as usize,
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
        Self::halving_in_space(renderer, size, halvings, false)
    }

    /// Halvings alone in display-encoded perceptual space so spatial frequency
    /// (e.g. fine text vs. macro splits) does not skew lightness measurements.
    ///
    /// # Errors
    /// When the GPU has no memory for its pictures.
    pub fn halving_perceptual(
        renderer: &mut Renderer,
        size: Size<i32, Physical>,
        halvings: u32,
    ) -> Result<Self, VulkanError> {
        Self::halving_in_space(renderer, size, halvings, true)
    }

    fn halving_in_space(
        renderer: &mut Renderer,
        size: Size<i32, Physical>,
        halvings: u32,
        perceptual: bool,
    ) -> Result<Self, VulkanError> {
        let base_size = Size::from((size.w.max(1), size.h.max(1)));
        let levels = halvings.clamp(1, 16);
        let down = (1..=levels)
            .map(|level| {
                let dims = halved(base_size, level);
                gpu::texture_of(
                    renderer,
                    "gauge backdrop",
                    DrmFourcc::Abgr16161616f,
                    (dims.w, dims.h),
                )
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
                perceptual,
                half_gaussian: None,
                populated_down: levels as usize,
            },
        })
    }

    /// Number of allocated downsample levels (`0` for a Gaussian chain).
    #[must_use]
    pub fn levels(&self) -> u32 {
        match &self.passes {
            Passes::Pyramid { down, .. } => down.len() as u32,
            Passes::Gaussian { .. } | Passes::HalfGaussian { .. } => 0,
        }
    }

    /// Whether this chain can serve `(halvings, spread)` in place without
    /// reallocating the source texture.
    #[must_use]
    pub fn can_serve_blur(&self, (halvings, spread): (u32, f32)) -> bool {
        match &self.passes {
            Passes::Pyramid {
                box_only: false, ..
            } => halvings > 0 || super::is_half_gaussian(halvings, spread),
            Passes::Pyramid { box_only: true, .. } => halvings > 0,
            Passes::HalfGaussian { .. } => super::is_half_gaussian(halvings, spread),
            Passes::Gaussian { .. } => {
                halvings == 0 && spread > 0.0 && spread <= super::FULL_RES_GAUSSIAN_MAX_SIGMA
            }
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
            Passes::Pyramid {
                active_halvings,
                spread: active_spread,
                box_only: false,
                half_gaussian: Some((_, _, kernel)),
                ..
            } if super::is_half_gaussian(halvings, spread) => {
                let half_sigma = super::half_gaussian_sigma(spread);
                if (kernel.deviation - half_sigma).abs() > 1e-6 {
                    **kernel = GaussianKernel::new(half_sigma);
                }
                *active_halvings = 0;
                *active_spread = spread;
                true
            }
            Passes::Gaussian { kernel, .. }
                if halvings == 0
                    && spread > 0.0
                    && spread <= super::FULL_RES_GAUSSIAN_MAX_SIGMA =>
            {
                let clamped = spread.clamp(0.25, super::FULL_RES_GAUSSIAN_MAX_SIGMA);
                if (kernel.deviation - clamped).abs() > 1e-6 {
                    **kernel = GaussianKernel::new(clamped);
                }
                true
            }
            Passes::HalfGaussian { kernel, .. } if super::is_half_gaussian(halvings, spread) => {
                let half_sigma = super::half_gaussian_sigma(spread);
                if (kernel.deviation - half_sigma).abs() > 1e-6 {
                    **kernel = GaussianKernel::new(half_sigma);
                }
                true
            }
            _ => false,
        }
    }

    /// Switches a pyramid chain into half-resolution Gaussian mode in place,
    /// reusing `down[0]` and lazily allocating its two half-res Gaussian
    /// scratch textures once.
    ///
    /// # Errors
    /// When the GPU refuses the half-resolution textures.
    pub fn prepare_half_gaussian(
        &mut self,
        renderer: &mut Renderer,
        spread: f32,
    ) -> Result<bool, VulkanError> {
        if !super::is_half_gaussian(0, spread) {
            return Ok(false);
        }
        let Passes::Pyramid {
            base_size,
            active_halvings,
            spread: active_spread,
            box_only: false,
            half_gaussian,
            ..
        } = &mut self.passes
        else {
            return Ok(self.set_blur(0, spread));
        };
        let half_sigma = super::half_gaussian_sigma(spread);
        if let Some((_, _, kernel)) = half_gaussian {
            if (kernel.deviation - half_sigma).abs() > 1e-6 {
                **kernel = GaussianKernel::new(half_sigma);
            }
        } else {
            let dims = halved(*base_size, 1);
            let temp =
                gpu::texture_of(renderer, "blur", DrmFourcc::Abgr16161616f, (dims.w, dims.h))?;
            let blurred =
                gpu::texture_of(renderer, "blur", DrmFourcc::Abgr16161616f, (dims.w, dims.h))?;
            *half_gaussian = Some((temp, blurred, Box::new(GaussianKernel::new(half_sigma))));
        }
        *active_halvings = 0;
        *active_spread = spread;
        Ok(true)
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
            perceptual,
            populated_down,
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
        if populated && *populated_down < down.len() {
            populate_down_range(
                renderer,
                down,
                (*populated_down).max(1)..down.len(),
                down_spread,
                *perceptual,
            )?;
        }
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
                let rect = [Rect::from_size(dims)];
                if *perceptual {
                    scene::pass_over(renderer, &halved::SHADER, &(), Some(prev), &tex, &rect)?;
                } else {
                    pass_down(renderer, prev, &tex, down_spread, &rect)?;
                }
            }
            down.push(tex);
        }
        if populated {
            *populated_down = down.len();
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
            box_only,
            perceptual,
            half_gaussian,
            populated_down,
            ..
        } = &mut self.passes
        else {
            return Ok(Vec::new());
        };
        if *active_halvings == 0 {
            let Some((temp, blurred, kernel)) = half_gaussian.as_ref() else {
                return Ok(Vec::new());
            };
            let (w, h) = down[0].size();
            let rect = Rect::from_size((w.cast_signed(), h.cast_signed()).into());
            return blur_half_from_down0(renderer, (&down[0], temp, blurred), kernel, &[rect]);
        }
        let active = (*active_halvings as usize).clamp(1, down.len());
        if *populated_down < active {
            let down_spread = if *box_only {
                0.0
            } else if *spread > 0.0 {
                spread.max(1.0)
            } else {
                0.0
            };
            populate_down_range(
                renderer,
                down,
                (*populated_down).max(1)..active,
                down_spread,
                *perceptual,
            )?;
            *populated_down = active;
        }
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

    /// Blurs `down[0]` (half-resolution linear FP16) with a separable Gaussian
    /// matching physical `spread` (> `FULL_RES_GAUSSIAN_MAX_SIGMA`), writing
    /// into `dst` in place when its size and device match and reusing
    /// `scratch[0]` for the horizontal intermediate.
    ///
    /// # Errors
    /// When the GPU refuses a texture or pass, or when `self` is not a pyramid
    /// chain or `spread` is outside the half-resolution Gaussian tier.
    pub fn blur_half_gaussian_into(
        &self,
        renderer: &mut Renderer,
        spread: f32,
        dst: &mut Option<Texture>,
        scratch: &mut Vec<Option<Texture>>,
    ) -> Result<Texture, VulkanError> {
        let Passes::Pyramid {
            base_size, down, ..
        } = &self.passes
        else {
            return Err(VulkanError::Misuse(
                "half-res Gaussian blur requires a pyramid chain",
            ));
        };
        if !super::is_half_gaussian(0, spread) {
            return Err(VulkanError::Misuse("half-res Gaussian spread out of range"));
        }
        let dims = halved(*base_size, 1);
        if scratch.is_empty() {
            scratch.push(None);
        }
        let temp = reuse_or_alloc_blur(renderer, &mut scratch[0], dims)?;
        let blurred = reuse_or_alloc_blur(renderer, dst, dims)?;
        let kernel = GaussianKernel::new(super::half_gaussian_sigma(spread));
        let rect = Rect::from_size(dims);
        blur_half_from_down0(renderer, (&down[0], &temp, &blurred), &kernel, &[rect])?;
        Ok(blurred)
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
            Passes::Gaussian { blurred, .. } | Passes::HalfGaussian { blurred, .. } => blurred,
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
        match &mut self.passes {
            Passes::Gaussian {
                temp,
                blurred,
                kernel,
            } => blur_gaussian(renderer, picture, temp, blurred, kernel, changed),
            Passes::HalfGaussian {
                half,
                temp,
                blurred,
                kernel,
            } => blur_half_gaussian(renderer, picture, (half, temp, blurred), kernel, changed),
            Passes::Pyramid {
                down,
                active_halvings: 0,
                half_gaussian: Some((temp, blurred, kernel)),
                populated_down,
                ..
            } => {
                *populated_down = 1;
                blur_half_gaussian(
                    renderer,
                    picture,
                    (&down[0], temp, blurred),
                    kernel,
                    changed,
                )
            }
            Passes::Pyramid {
                down,
                up,
                active_halvings,
                spread,
                whole,
                box_only,
                perceptual,
                populated_down,
                ..
            } => {
                let active = (*active_halvings as usize).clamp(1, down.len());
                let whole_rect = if *populated_down < active {
                    let (w, h) = picture.size();
                    Some([Rect::from_size((w.cast_signed(), h.cast_signed()).into())])
                } else {
                    None
                };
                *populated_down = active;
                blur_pyramid(
                    renderer,
                    picture,
                    (down, up),
                    PyramidBlur {
                        active_halvings: *active_halvings,
                        spread: *spread,
                        whole: *whole,
                        box_only: *box_only,
                        perceptual: *perceptual,
                    },
                    whole_rect.as_ref().map_or(changed, |r| r.as_slice()),
                )
            }
        }
    }

    /// The blur, in light, ready for single-tap bilinear sampling.
    pub fn blurred(&self) -> &Texture {
        match &self.passes {
            Passes::Pyramid {
                active_halvings: 0,
                half_gaussian: Some((_, blurred, _)),
                ..
            }
            | Passes::Gaussian { blurred, .. }
            | Passes::HalfGaussian { blurred, .. } => blurred,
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
        }
    }
}

pub(super) fn up_count(active_halvings: usize, whole: bool) -> usize {
    if whole {
        active_halvings
    } else {
        active_halvings.saturating_sub(1)
    }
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

pub(super) fn halved(size: Size<i32, Physical>, times: u32) -> Size<i32, Physical> {
    let (mut w, mut h) = (size.w.max(1), size.h.max(1));
    for _ in 0..times {
        (w, h) = ((w + 1) / 2, (h + 1) / 2);
    }
    (w, h).into()
}

#[derive(Clone, Copy)]
struct PyramidBlur {
    active_halvings: u32,
    spread: f32,
    whole: bool,
    box_only: bool,
    perceptual: bool,
}

fn populate_down_range(
    renderer: &mut Renderer,
    down: &[Texture],
    range: std::ops::Range<usize>,
    down_spread: f32,
    perceptual: bool,
) -> Result<(), VulkanError> {
    for index in range {
        let (w, h) = down[index].size();
        let rect = Rect::from_size((w.cast_signed(), h.cast_signed()).into());
        if perceptual {
            scene::pass_over(
                renderer,
                &halved::SHADER,
                &(),
                Some(&down[index - 1]),
                &down[index],
                &[rect],
            )?;
        } else {
            pass_down(
                renderer,
                &down[index - 1],
                &down[index],
                down_spread,
                &[rect],
            )?;
        }
    }
    Ok(())
}

fn blur_pyramid(
    renderer: &mut Renderer,
    picture: &Texture,
    (down, up): (&[Texture], &[Texture]),
    params: PyramidBlur,
    changed: &[Rect],
) -> Result<Vec<Rect>, VulkanError> {
    // Clamp positive down-pass spread to at least 1.0 so the prefilter always
    // spans the full 2x decimation footprint even at high clarity.
    let down_spread = if params.box_only {
        0.0
    } else if params.spread > 0.0 {
        params.spread.max(1.0)
    } else {
        0.0
    };
    let active = (params.active_halvings as usize).clamp(1, down.len());
    let mut from = picture.clone();
    let mut rects = changed.to_vec();
    for (index, level) in down[..active].iter().enumerate() {
        rects = reached(&rects, level, |rect| halved_out(grown(rect, READS)));
        if params.perceptual {
            scene::pass_over(renderer, &halved::SHADER, &(), Some(&from), level, &rects)?;
        } else if index == 0 {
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
        from = level.clone();
    }
    let up_end = up_count(active, params.whole).min(up.len());
    if up_end == 0 {
        return Ok(rects);
    }
    from = down[active - 1].clone();
    for level in up[..up_end].iter().rev() {
        rects = reached(&rects, level, |rect| doubled(grown(rect, READS)));
        pass_blur(
            renderer,
            &blur_up::SHADER,
            &from,
            level,
            params.spread,
            &rects,
        )?;
        from = level.clone();
    }
    Ok(rects)
}

pub(super) fn down_pass_spread(down_spread: f32, (width, height): (u32, u32)) -> f32 {
    if down_spread > 0.0
        && (down_spread - 1.0).abs() < 1e-5
        && width.is_multiple_of(2)
        && height.is_multiple_of(2)
    {
        -1.0
    } else {
        down_spread
    }
}

fn pass_down(
    renderer: &mut Renderer,
    from: &Texture,
    into: &Texture,
    down_spread: f32,
    rects: &[Rect],
) -> Result<(), VulkanError> {
    let spread = down_pass_spread(down_spread, from.size());
    pass_blur(renderer, &blur_down::SHADER, from, into, spread, rects)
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
mod tests;
