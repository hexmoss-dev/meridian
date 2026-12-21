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
mod tests {
    use super::*;

    #[test]
    fn evened_areas_halve_evenly_and_stay_on_the_output() {
        let output = Rectangle::from_size((800, 500).into());
        let area = evened(Rectangle::new((5, 7).into(), (100, 30).into()), 16, output);
        assert_eq!(area.size, (112, 32).into());
        assert!(output.contains_rect(area));

        let at_edge = evened(Rectangle::new((780, 0).into(), (20, 20).into()), 16, output);
        assert_eq!(at_edge, Rectangle::new((768, 0).into(), (32, 32).into()));
    }

    #[test]
    fn clearer_glass_is_halved_fewer_times_and_spreads_less() {
        let near = |(halvings, spread): (u32, f32), wanted: (u32, f32)| {
            halvings == wanted.0 && (spread - wanted.1).abs() < 1e-5
        };
        assert!(near(thinned(4, 0.0, 1.0), (4, 1.0)));
        let mid_drop = CLEAREST * 0.5 * (0.165 + 0.835 * 0.25);
        let mid_spread = 2f64.powf(-mid_drop) as f32;
        assert!(near(thinned(4, 0.5, 1.0), (4, mid_spread)));
        assert!(near(thinned(3, 0.5, 1.0), (3, mid_spread)));
        // At clarity = 1.0, both frost = 3 and frost = 4 hand off cleanly to
        // light silky full-resolution Gaussian blur across 1x and HiDPI scales.
        let clear_card_logical = GAUSSIAN_AT_ONE * 2f64.powf(4.0 - CLEAREST - 1.0);
        assert!((1.5..=2.2).contains(&clear_card_logical));
        for scale in [1.0, 1.75, 2.0] {
            let card = thinned(4, 1.0, scale);
            let bar = thinned(3, 1.0, scale);
            assert!(
                near(card, (0, (clear_card_logical * scale) as f32)),
                "frost=4 scale={scale}: got {card:?}"
            );
            assert!(
                near(bar, (0, (MIN_SIGMA * scale) as f32)),
                "frost=3 scale={scale}: got {bar:?}"
            );
        }
        // Never drops below the minimum full-res Gaussian deviation.
        assert!(near(thinned(1, 1.0, 1.0), (0, MIN_SIGMA as f32)));
        assert!(near(thinned(4, 3.0, 1.0), (0, clear_card_logical as f32)));
        // HiDPI scales add log2(scale) halvings so logical blur stays matched.
        assert!(near(thinned(3, 0.0, 2.0), (4, 1.0)));
        assert!(reach(0, 2.5) >= 8);
        assert!(reach(3, 1.0) >= 32);
        assert!(reach(4, 1.0) >= 68);
        assert!(reach(5, 1.0) >= 140);
        assert!(reach(4, 0.5) < reach(4, 1.0));
        assert!(near(thinned(0, 0.0, 1.0), (0, 0.0)));
        assert!(near(thinned(0, 0.5, 2.0), (0, 0.0)));
        assert!(near(thinned(0, 1.0, 2.0), (0, 0.0)));
        assert_eq!(reach(0, 0.0), 0);
    }

    #[test]
    fn kawase_to_gaussian_handoff_stays_monotonic_across_scales() {
        // Approximate physical sigma: Kawase doubles per halving around
        // ~2.14 px at (2, 0.5); verify reach and logical blur never jump up.
        let approx_logical_sigma = |(halvings, spread): (u32, f32), scale: f64| -> f64 {
            if halvings == 0 {
                f64::from(spread) / scale
            } else {
                // Continuous log-linear proxy anchored at (2, 0.5) ~= 2.15 px.
                let eff_h = f64::from(halvings) + f64::from(spread).log2();
                (2.15 * 2f64.powf(eff_h - 1.0)) / scale
            }
        };
        for frost in [3, 4] {
            for scale in [1.0, 1.75, 2.0] {
                let mut prev_sigma = f64::INFINITY;
                let mut prev_reach = i32::MAX;
                let mut saw_kawase = false;
                let mut saw_gaussian = false;
                for step in 0..=100 {
                    let clarity = f64::from(step) / 100.0;
                    let (halvings, spread) = thinned(frost, clarity, scale);
                    saw_kawase |= halvings > 0;
                    saw_gaussian |= halvings == 0;
                    let sigma = approx_logical_sigma((halvings, spread), scale);
                    let r = reach(halvings, spread);
                    assert!(
                        sigma <= prev_sigma + 0.06,
                        "frost={frost} scale={scale} c={clarity:.2}: sigma jumped {prev_sigma:.3} -> {sigma:.3} ({halvings}, {spread})"
                    );
                    assert!(
                        r <= prev_reach,
                        "frost={frost} scale={scale} c={clarity:.2}: reach jumped {prev_reach} -> {r} ({halvings}, {spread})"
                    );
                    prev_sigma = sigma;
                    prev_reach = r;
                }
                assert!(saw_kawase && saw_gaussian);
            }
        }
    }

    #[test]
    fn an_output_too_small_to_even_takes_all_of_it() {
        let output = Rectangle::from_size((50, 50).into());
        let area = evened(output, 64, output);
        assert_eq!(area, output);
    }
}
