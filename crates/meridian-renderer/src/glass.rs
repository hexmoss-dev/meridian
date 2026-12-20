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
const CLEAREST: f64 = 3.2;
const GAUSSIAN_AT_ONE: f64 = 2.3;
const MIN_SIGMA: f64 = 1.15;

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
        // Down passes tap levels 0..halvings-1 and up passes tap levels
        // halvings..1, each reaching spread + 0.5 bilinear texels at its level.
        let taps = (3_i32 << halvings) - 3;
        ((f64::from(spread.max(0.0)) + 0.5) * f64::from(taps)).ceil() as i32 + 1
    }
}

/// How many times what is behind glass of `frost` is halved, and how far
/// each pass spreads, as clear as `clarity`, from 0 to 1, has it, scaled for
/// an output of `scale` physical pixels per logical pixel: the blur loses up
/// to `CLEAREST` halvings, and a part of one by spreading less, so that it
/// thins out smoothly. At or below one halving it switches to a
/// full-resolution separable Gaussian (`halvings == 0`) with `spread` as its
/// standard deviation in output pixels.
pub fn thinned(frost: u32, clarity: f64, scale: f64) -> (u32, f32) {
    if frost == 0 {
        return (0, 0.0);
    }
    let clarity = clarity.clamp(0.0, 1.0);
    let scale = scale.max(1.0);
    // Keep logical blur smoothness consistent across HiDPI scales while
    // opening smoothly from frosted diffusion at 0% through balanced glass at
    // 50% to crisp crystal blur at 100%.
    let clarity_blur = clarity * clarity * (0.4 + 0.6 * clarity);
    let halvings = f64::from(frost) + scale.log2() - CLEAREST * clarity_blur;
    if halvings > 1.0 {
        let whole = halvings.ceil();
        (whole as u32, 2f64.powf(halvings - whole) as f32)
    } else {
        let sigma = (GAUSSIAN_AT_ONE * 2f64.powf(halvings - 1.0))
            .max(MIN_SIGMA * scale)
            .min(8.0);
        (0, sigma as f32)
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
            halvings == wanted.0 && (spread - wanted.1).abs() < 1e-6
        };
        assert!(near(thinned(4, 0.0, 1.0), (4, 1.0)));
        let mid_spread = 2f64.powf(-CLEAREST * (0.25 * (0.4 + 0.6 * 0.5))) as f32;
        assert!(near(thinned(4, 0.5, 1.0), (4, mid_spread)));
        assert!(near(thinned(3, 0.5, 1.0), (3, mid_spread)));
        let clear_card_sigma = (GAUSSIAN_AT_ONE * 2f64.powf(4.0 - CLEAREST - 1.0)) as f32;
        assert!(near(thinned(4, 1.0, 1.0), (0, clear_card_sigma)));
        assert!(near(thinned(3, 1.0, 1.0), (0, MIN_SIGMA as f32)));
        // Never drops below the minimum full-res Gaussian deviation.
        assert!(near(thinned(1, 1.0, 1.0), (0, MIN_SIGMA as f32)));
        assert!(near(thinned(4, 3.0, 1.0), (0, clear_card_sigma)));
        // HiDPI scales add log2(scale) halvings so logical blur stays matched.
        assert!(near(thinned(3, 0.0, 2.0), (4, 1.0)));
        let clear_hidpi_bar =
            ((GAUSSIAN_AT_ONE * 2f64.powf(3.0 + 1.0 - CLEAREST - 1.0)).max(MIN_SIGMA * 2.0)) as f32;
        assert!(near(thinned(3, 1.0, 2.0), (0, clear_hidpi_bar)));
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
    fn an_output_too_small_to_even_takes_all_of_it() {
        let output = Rectangle::from_size((50, 50).into());
        let area = evened(output, 64, output);
        assert_eq!(area, output);
    }
}
