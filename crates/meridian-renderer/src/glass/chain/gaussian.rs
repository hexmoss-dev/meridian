use meridian_vulkan::{Renderer, Texture, VulkanError};

use super::{READS, Rect, grown, halved_out, pass_blur, reached};
use crate::{
    gpu::programs::{blur_first, gaussian, gaussian_first},
    scene,
};

const MAX_GAUSSIAN_TAPS: usize = 24;

#[derive(Debug, Clone, Copy)]
pub(in crate::glass) struct GaussianKernel {
    pub(super) deviation: f32,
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
    pub(in crate::glass) fn new(deviation: f32) -> Self {
        Self::for_deviation(deviation.clamp(0.25, 8.0))
    }

    pub(in crate::glass) fn atlas_params(
        &self,
        texel: [f32; 2],
        axis: [f32; 2],
        linear_input: bool,
        uv_bounds: [f32; 4],
    ) -> crate::gpu::programs::gaussian_atlas::Params {
        let (pair_count, taps) = if linear_input {
            (self.paired_count, self.paired_taps)
        } else {
            (self.unpaired_count, self.unpaired_taps)
        };
        crate::gpu::programs::gaussian_atlas::Params {
            texel,
            axis,
            center_weight: self.center_weight,
            pair_count,
            taps,
            uv_bounds,
        }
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
        let reach = (deviation * crate::glass::GAUSSIAN_REACH_SIGMAS)
            .ceil()
            .min(MAX_GAUSSIAN_TAPS as f32) as u8;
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

// Linear sampling can touch one neighboring texel past an integer tap center
// when a texel center coordinate rounds down in float32.
fn expand(rect: Rect, dx: i32, dy: i32) -> Rect {
    Rect::new(
        (rect.loc.x - dx, rect.loc.y - dy).into(),
        (rect.size.w + 2 * dx, rect.size.h + 2 * dy).into(),
    )
}

pub(super) fn blur_gaussian(
    renderer: &mut Renderer,
    picture: &Texture,
    temp: &Texture,
    blurred: &Texture,
    kernel: &GaussianKernel,
    changed: &[Rect],
) -> Result<Vec<Rect>, VulkanError> {
    let reach = kernel.reach + 1;
    let horiz = reached(changed, temp, |rect| expand(rect, reach, 1));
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
    let rects = reached(&horiz, blurred, |rect| expand(rect, 1, reach));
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

pub(super) fn blur_half_from_down0(
    renderer: &mut Renderer,
    (half, temp, blurred): (&Texture, &Texture, &Texture),
    kernel: &GaussianKernel,
    down: &[Rect],
) -> Result<Vec<Rect>, VulkanError> {
    let reach = kernel.reach + 1;
    let paired = (
        kernel.center_weight,
        kernel.paired_count,
        &kernel.paired_taps,
    );
    let horiz = reached(down, temp, |rect| expand(rect, reach, 1));
    pass_gaussian(
        renderer,
        &gaussian::SHADER,
        half,
        temp,
        [1.0, 0.0],
        paired,
        &horiz,
    )?;
    let rects = reached(&horiz, blurred, |rect| expand(rect, 1, reach));
    pass_gaussian(
        renderer,
        &gaussian::SHADER,
        temp,
        blurred,
        [0.0, 1.0],
        paired,
        &rects,
    )?;
    Ok(rects)
}

pub(super) fn blur_half_gaussian(
    renderer: &mut Renderer,
    picture: &Texture,
    (half, temp, blurred): (&Texture, &Texture, &Texture),
    kernel: &GaussianKernel,
    changed: &[Rect],
) -> Result<Vec<Rect>, VulkanError> {
    let down = reached(changed, half, |rect| halved_out(grown(rect, READS)));
    pass_blur(renderer, &blur_first::SHADER, picture, half, 1.0, &down)?;
    blur_half_from_down0(renderer, (half, temp, blurred), kernel, &down)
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
