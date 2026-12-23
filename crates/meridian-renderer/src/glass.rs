//! Glass: what is behind a pane drawn again on its own, as far out as the
//! blur reaches, blurred, and shown under the pane cut to its shape.

pub mod backdrop;
pub mod chain;
pub mod gauge;
pub mod pane;

pub use self::pane::{Contrast, Placed, Shape};
use crate::geometry::{Physical, Rectangle};

/// What is behind is drawn this much further out than the blur reaches, so
/// that glass growing a little, as a dock does while its icons grow, keeps
/// what it has.
pub const SLACK: i32 = 32;
const CLEAREST: f64 = 3.25;
const GAUSSIAN_AT_ONE: f64 = 2.20;
const MIN_SIGMA: f64 = 1.25;
const MAX_GAUSSIAN_SIGMA: f64 = 8.0;

/// How far around it what is behind glass is blurred into it, in output
/// pixels.
pub fn reach(halvings: u32, spread: f32) -> i32 {
    if halvings == 0 {
        if spread <= 0.0 {
            0
        } else {
            (spread * 3.0).ceil() as i32 + 1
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
/// thins out smoothly. At or below one logical halving (while within the
/// Gaussian tap cap) it switches to a full-resolution separable Gaussian
/// (`halvings == 0`) with `spread` as its standard deviation in output pixels.
pub fn thinned(frost: u32, clarity: f64, scale: f64) -> (u32, f32) {
    if frost == 0 {
        return (0, 0.0);
    }
    let clarity = clarity.clamp(0.0, 1.0);
    let scale = scale.max(1.0);
    // Keep 0% frosted and 50% balanced while opening 50% -> 100% smoothly
    // into a light full-resolution Gaussian blur across 1x and HiDPI scales.
    let clarity_blur = clarity * (0.165 + 0.835 * clarity * clarity);
    let logical_halvings = f64::from(frost) - CLEAREST * clarity_blur;
    let halvings = logical_halvings + scale.log2();
    let gaussian_sigma = GAUSSIAN_AT_ONE * 2f64.powf(halvings - 1.0);
    if (logical_halvings <= 1.0 && gaussian_sigma <= MAX_GAUSSIAN_SIGMA) || halvings <= 1.0 {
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
