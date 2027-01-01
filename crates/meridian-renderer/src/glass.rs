//! Glass: what is behind a pane drawn again on its own, as far out as the
//! blur reaches, blurred, and shown under the pane cut to its shape.

pub mod atlas;
pub mod backdrop;
pub mod chain;
pub mod cluster;
pub mod gauge;
pub mod pane;
pub mod pool;

pub use self::pane::{Contrast, Placed, Shape};
use crate::geometry::{Physical, Rectangle};

/// What is behind is drawn this much further out than the blur reaches, so
/// that glass growing a little, as a dock does while its icons grow, keeps
/// what it has.
pub const SLACK: i32 = 32;
const CLEAREST: f64 = 3.60;
const GAUSSIAN_AT_ONE: f64 = 2.15;
const MIN_SIGMA: f64 = 0.50;
pub const FULL_RES_GAUSSIAN_MAX_SIGMA: f32 = 3.0;
// 2.5 standard deviations captures 98.8% of Gaussian mass (< 0.6% tail per side).
pub(crate) const GAUSSIAN_REACH_SIGMAS: f32 = 2.5;
pub const MAX_GAUSSIAN_SIGMA: f64 = 8.0;
const GAUSSIAN_MAX_LOGICAL_HALVINGS: f64 = 2.4;

/// Whether `(halvings, spread)` selects the half-resolution separable
/// Gaussian tier (`halvings == 0` with `spread > FULL_RES_GAUSSIAN_MAX_SIGMA`).
#[must_use]
pub fn is_half_gaussian(halvings: u32, spread: f32) -> bool {
    halvings == 0 && spread > FULL_RES_GAUSSIAN_MAX_SIGMA
}

/// Physical-pixel alignment unit so mip boundaries (including half-resolution
/// Gaussian downsampling) stay locked to integer texels across animations.
#[must_use]
pub fn blur_unit(halvings: u32, spread: f32) -> i32 {
    if is_half_gaussian(halvings, spread) {
        2
    } else {
        1_i32 << halvings.min(16)
    }
}

/// Scales a half-resolution Gaussian `spread` (in output pixels) into the
/// equivalent blur parameters on a source texture drawn at `scale`, handing
/// off smoothly to Dual Kawase past `MAX_GAUSSIAN_SIGMA`.
#[must_use]
pub fn scale_half_gaussian_blur(spread: f32, scale: f64) -> Option<(u32, f32)> {
    let wp_sigma = f64::from(spread) / scale;
    if !wp_sigma.is_finite() || wp_sigma <= f64::from(FULL_RES_GAUSSIAN_MAX_SIGMA) {
        return None;
    }
    if wp_sigma <= MAX_GAUSSIAN_SIGMA {
        return Some((0, wp_sigma as f32));
    }
    let wp_eff = 1.0 + (wp_sigma / GAUSSIAN_AT_ONE).log2();
    if !wp_eff.is_finite() || wp_eff <= 1.0 || wp_eff > 16.0 {
        return None;
    }
    let whole = wp_eff.ceil();
    Some((whole as u32, 2f64.powf(wp_eff - whole) as f32))
}

pub(crate) fn half_gaussian_sigma(spread: f32) -> f32 {
    // Subtract the 0.5 px^2 variance of blur_first's 3x3 tent prefilter before
    // converting the remaining standard deviation into half-resolution texels.
    let remaining_var = (f64::from(spread) * f64::from(spread) - 0.5).max(0.0);
    (remaining_var.sqrt() * 0.5).clamp(0.25, 8.0) as f32
}

/// How far around it what is behind glass is blurred into it, in output
/// pixels.
pub fn reach(halvings: u32, spread: f32) -> i32 {
    if halvings == 0 {
        if spread <= 0.0 {
            0
        } else if spread <= FULL_RES_GAUSSIAN_MAX_SIGMA {
            (spread * GAUSSIAN_REACH_SIGMAS).ceil() as i32 + 1
        } else {
            let reach_half = (half_gaussian_sigma(spread) * GAUSSIAN_REACH_SIGMAS)
                .ceil()
                .min(24.0) as i32;
            reach_half * 2 + 4
        }
    } else {
        let halvings = halvings.min(16);
        let spread = f64::from(spread.max(0.0));
        // Down passes clamp positive spread to at least 1.0 to prefilter 2x
        // decimation; up passes keep the requested spread.
        let down_spread = if spread > 0.0 { spread.max(1.0) } else { 0.0 };
        let down_taps = (1_i32 << halvings) - 1;
        let up_taps = (2_i32 << halvings) - 2;
        ((down_spread + 0.5) * f64::from(down_taps) + (spread + 0.5) * f64::from(up_taps)).ceil()
            as i32
            + 1
    }
}

/// How many times what is behind glass of `frost` is halved, and how far
/// each pass spreads, as clear as `clarity`, from 0 to 1, has it, scaled for
/// an output of `scale` physical pixels per logical pixel: the blur loses up
/// to `CLEAREST` halvings, and a part of one by spreading less, so that it
/// thins out smoothly. Within the separable Gaussian cap (`<= 8` physical px)
/// it switches to a separable Gaussian (`halvings == 0`, full-resolution up to
/// `3 px` and half-resolution FP16 for `(3, 8] px`) with `spread` as its
/// physical standard deviation.
pub fn thinned(frost: u32, clarity: f64, scale: f64) -> (u32, f32) {
    let base_frost = match frost {
        0 => return (0, 0.0),
        1 => 0.70,
        2 => 1.45,
        _ => f64::from(frost),
    };
    let clarity = clarity.clamp(0.0, 1.0);
    let scale = scale.max(1.0);
    let clarity_blur = clarity * (0.42 + 0.58 * clarity);
    let logical_halvings = base_frost - CLEAREST * clarity_blur;
    let halvings = logical_halvings + scale.log2();
    let gaussian_sigma = GAUSSIAN_AT_ONE * 2f64.powf(halvings - 1.0);
    if (logical_halvings < GAUSSIAN_MAX_LOGICAL_HALVINGS && gaussian_sigma <= MAX_GAUSSIAN_SIGMA)
        || halvings <= 1.0
    {
        let sigma = gaussian_sigma
            .max(MIN_SIGMA * scale)
            .min(MAX_GAUSSIAN_SIGMA);
        (0, sigma as f32)
    } else {
        let whole = halvings.ceil();
        (whole as u32, 2f64.powf(halvings - whole) as f32)
    }
}

pub fn grown(rect: Rectangle<i32, Physical>, by: i32) -> Rectangle<i32, Physical> {
    Rectangle::new(
        (rect.loc.x - by, rect.loc.y - by).into(),
        (rect.size.w + 2 * by, rect.size.h + 2 * by).into(),
    )
}

/// An area at least as large, whole times as wide and high as unit where
/// that fits within limit, about the same middle.
pub fn evened(
    area: Rectangle<i32, Physical>,
    unit: i32,
    limit: Rectangle<i32, Physical>,
) -> Rectangle<i32, Physical> {
    let span = |start: i32, size: i32, low: i32, length: i32| {
        let wanted = ((size + unit - 1) / unit * unit).min(length);
        let start = (start - (wanted - size) / 2).clamp(low, low + length - wanted);
        (start, wanted)
    };
    let (x, w) = span(area.loc.x, area.size.w, limit.loc.x, limit.size.w);
    let (y, h) = span(area.loc.y, area.size.h, limit.loc.y, limit.size.h);
    Rectangle::new((x, y).into(), (w, h).into())
}

#[cfg(test)]
mod tests;
