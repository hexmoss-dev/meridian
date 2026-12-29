//! How light what is behind part of a canvas is, for a bar with no plate
//! to draw its text light or dark over, or the color along the top of a
//! window, for a bar to take: what is there drawn again on its own where
//! it changed, halved on the GPU down to a few texels, and read back once
//! the GPU is done with it, never waited for.

use std::{
    os::fd::BorrowedFd,
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};

use drm_fourcc::DrmFourcc;
use meridian_vulkan::{Readback, Region, Renderer, VulkanError};

use super::backdrop::Backdrop;
use crate::{
    OutputElement,
    color::NamedPrimaries,
    geometry::{Physical, Rectangle, Size},
    target::Target,
};

/// What is behind is read at most this often while it keeps changing; the
/// last change is read once this is over.
const EVERY: Duration = Duration::from_millis(33);
/// It is halved until its longest side is this many texels or fewer: few
/// to read, each from little enough around it that a bright edge stays
/// apart from the dark beside it.
const TEXELS: i32 = 32;
/// Longest side of the offscreen backdrop texture a gauge draws into before
/// halving down to `TEXELS`.
const MAX_BACKDROP: i32 = 128;
/// How far the lightness moves, of 255, before it is told again.
const STEP: u8 = 6;
/// Polarity crossover thresholds (matching `meridian-style` `BackdropPolarity`)
/// so readings crossing a band boundary are emitted without waiting for `STEP`.
const LIGHT_INK_THRESHOLD: u8 = 138;
const DARK_INK_THRESHOLD: u8 = 166;
/// Deadband center (`152 / 255`), half-width, and maximum dark-side bias
/// applied to high-variance split backdrops sitting inside the deadband.
const SPLIT_DEADBAND_CENTER: f32 = 0.596;
const SPLIT_DEADBAND_HALF_WIDTH: f32 = 0.085;
const SPLIT_DEADBAND_BIAS: f32 = 0.09;
static NEXT_READING_SEQ: AtomicU64 = AtomicU64::new(1);

/// What a gauge makes of what it reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Measure {
    /// How light it is, the same in all three channels.
    Light,
    /// The color most of it is, told whenever it changes at all: a bar
    /// filled with it has to meet what it is taken from without a seam.
    Tint,
}

#[derive(Debug)]
pub struct Gauge {
    measure: Measure,
    sdr_white: f32,
    bt2020: bool,
    backdrop: Backdrop,
    reading: Option<Readback>,
    reading_seq: u64,
    read_at: Option<Instant>,
    /// What is there changed since it was last read.
    stale: bool,
    told: Option<[u8; 3]>,
}

fn target_color_space(target: &Target) -> (f32, bool) {
    let sdr_white = target.white().abs().max(1e-6);
    let bt2020 = target.description.named == Some(NamedPrimaries::Bt2020)
        || target.description.primaries == NamedPrimaries::Bt2020.primaries();
    (sdr_white, bt2020)
}

impl Gauge {
    /// A gauge taking `measure` of what is behind `area` on an SDR display.
    ///
    /// # Errors
    /// When the GPU has no memory for its pictures.
    pub fn new(
        renderer: &mut Renderer,
        area: Rectangle<i32, Physical>,
        measure: Measure,
    ) -> Result<Self, VulkanError> {
        Self::for_target(renderer, area, measure, &Target::SDR)
    }

    /// A gauge taking `measure` of what is behind `area` on a display drawn
    /// in `target`, normalizing HDR linear values by SDR white.
    ///
    /// # Errors
    /// When the GPU has no memory for its pictures.
    pub fn for_target(
        renderer: &mut Renderer,
        area: Rectangle<i32, Physical>,
        measure: Measure,
        target: &Target,
    ) -> Result<Self, VulkanError> {
        let (sdr_white, bt2020) = target_color_space(target);
        let hdr = (sdr_white - 1.0).abs() > 1e-4 || bt2020;
        let fourcc = if hdr {
            DrmFourcc::Abgr16161616f
        } else {
            DrmFourcc::Abgr8888
        };
        let size = backdrop_size(area.size);
        let backdrop = match measure {
            Measure::Light => Backdrop::halved_perceptual_with_format(
                renderer,
                area,
                size,
                halvings(size),
                fourcc,
            )?,
            Measure::Tint => {
                Backdrop::halved_with_format(renderer, area, size, halvings(size), fourcc)?
            }
        };
        Ok(Self {
            measure,
            sdr_white,
            bt2020,
            backdrop,
            reading: None,
            reading_seq: 0,
            read_at: None,
            stale: true,
            told: None,
        })
    }

    pub fn area(&self) -> Rectangle<i32, Physical> {
        self.backdrop.area
    }

    /// Whether this gauge's color space and SDR white match `target`.
    #[must_use]
    pub fn matches_target(&self, target: &Target) -> bool {
        let (sdr_white, bt2020) = target_color_space(target);
        self.sdr_white.to_bits() == sdr_white.to_bits() && self.bt2020 == bt2020
    }

    /// Retargets this gauge to `area` in place when the downscaled backdrop
    /// dimensions stay unchanged, preserving cadence throttling and last told
    /// value. Returns `false` when reallocation is required.
    pub fn set_area(&mut self, area: Rectangle<i32, Physical>) -> bool {
        if self.backdrop.area == area {
            return true;
        }
        let wanted = backdrop_size(area.size);
        let (bw, bh) = self.backdrop.behind().0.size();
        if (bw.cast_signed(), bh.cast_signed()) != (wanted.w, wanted.h) {
            return false;
        }
        self.backdrop.retarget_area(area);
        self.stale = true;
        true
    }

    /// Preserves cadence throttling and the last reported value across a
    /// backdrop reallocation when measure and target color space match.
    pub fn carry_state_from(&mut self, prior: &Self) {
        if self.measure == prior.measure
            && self.sdr_white.to_bits() == prior.sdr_white.to_bits()
            && self.bt2020 == prior.bt2020
        {
            self.read_at = prior.read_at;
            self.told = prior.told;
        }
    }

    fn take_ready_reading(&mut self) -> Result<Option<[u8; 3]>, ()> {
        let Some(reading) = self
            .reading
            .take_if(|reading| reading.ready().unwrap_or(true))
        else {
            return Ok(None);
        };
        match reading.halves() {
            Ok(texels) => {
                let (read, step) = match self.measure {
                    Measure::Light => ([lightness(&texels, self.sdr_white, self.bt2020); 3], STEP),
                    Measure::Tint => (tint(&texels, self.sdr_white, self.bt2020), 1),
                };
                let moved = |was: [u8; 3]| {
                    let crossed = self.measure == Measure::Light
                        && polarity_band(was[0]) != polarity_band(read[0]);
                    crossed
                        || was
                            .iter()
                            .zip(read)
                            .any(|(was, read)| was.abs_diff(read) >= step)
                };
                if self.told.is_none_or(moved) {
                    self.told = Some(read);
                    return Ok(Some(read));
                }
                Ok(None)
            }
            Err(error) if !error.is_device_lost() => {
                tracing::warn!("cannot read what is behind a gauge: {error}");
                Ok(None)
            }
            Err(_) => Err(()),
        }
    }

    fn start_readback(&mut self, renderer: &mut Renderer, now: Instant) {
        let smallest = self.backdrop.smallest();
        let (width, height) = smallest.size();
        let region = Region {
            x: 0,
            y: 0,
            width,
            height,
        };
        match renderer.read_halves(smallest, region) {
            Ok(reading) => {
                self.reading = Some(reading);
                self.reading_seq = NEXT_READING_SEQ.fetch_add(1, Ordering::Relaxed);
                self.read_at = Some(now);
                self.stale = false;
            }
            Err(error) if !error.is_device_lost() => {
                tracing::warn!("cannot read what is behind a gauge: {error}");
            }
            Err(_) => {}
        }
    }

    /// Takes up a reading the GPU is done with, marks changes cheaply while
    /// throttled within `EVERY`, and only draws and reads back what is
    /// `below` once `EVERY` has elapsed after a change.
    pub fn measure(
        &mut self,
        renderer: &mut Renderer,
        below: &[OutputElement],
        clear: [f32; 4],
        now: Instant,
    ) -> Option<[u8; 3]> {
        if renderer.device_lost() {
            self.reading = None;
            return None;
        }
        let Ok(told) = self.take_ready_reading() else {
            return None;
        };
        let area = self.backdrop.area;
        if self.reading.is_some() || self.read_at.is_some_and(|at| now < at + EVERY) {
            if !self.stale && !self.backdrop.is_unchanged(below, area, clear) {
                self.stale = true;
            }
            return told;
        }
        if !self.stale && self.backdrop.is_unchanged(below, area, clear) {
            return told;
        }
        match self.backdrop.update(renderer, below, area, clear) {
            Ok(changed) => self.stale |= changed,
            Err(error) => {
                if !error.is_device_lost() {
                    tracing::warn!("cannot draw what is behind a gauge: {error}");
                }
                return told;
            }
        }
        if self.stale {
            self.start_readback(renderer, now);
        }
        told
    }

    /// Sequence number of the in-flight GPU readback, if one is running.
    #[must_use]
    pub const fn reading_seq(&self) -> Option<u64> {
        if self.reading.is_some() {
            Some(self.reading_seq)
        } else {
            None
        }
    }

    /// Sync file that signals once the in-flight GPU readback finishes copying.
    #[must_use]
    pub fn sync_file(&self) -> Option<BorrowedFd<'_>> {
        self.reading.as_ref().and_then(Readback::sync_file)
    }

    /// Harvests a completed GPU readback without drawing a new frame.
    pub fn poll_ready(&mut self) -> Option<[u8; 3]> {
        self.take_ready_reading().ok().flatten()
    }

    /// When a dirty backdrop next wants a frame once `EVERY` elapses,
    /// independent of any already-watched in-flight readback.
    #[must_use]
    pub fn next_measure_due(&self) -> Option<Instant> {
        self.stale
            .then(|| self.read_at.map(|at| at + EVERY))
            .flatten()
    }

    /// When it wants a frame: the next while a reading runs, and once its
    /// while is over when what is behind changed since it was read.
    pub fn due(&self) -> Option<Instant> {
        if self.reading.is_some() {
            return self.read_at;
        }
        self.next_measure_due()
    }
}

fn backdrop_size(area: Size<i32, Physical>) -> Size<i32, Physical> {
    let (w, h) = (area.w.max(1), area.h.max(1));
    let longest = w.max(h);
    if longest <= MAX_BACKDROP {
        return (w, h).into();
    }
    let scale = |side: i32| {
        let scaled = ((i64::from(side) * i64::from(MAX_BACKDROP) + i64::from(longest) / 2)
            / i64::from(longest)) as i32;
        scaled.max(side.min(TEXELS))
    };
    (scale(w), scale(h)).into()
}

fn halvings(size: Size<i32, Physical>) -> u32 {
    let mut longest = size.w.max(size.h).max(1);
    let mut times = 0;
    while longest > TEXELS {
        longest = (longest + 1) / 2;
        times += 1;
    }
    times.max(1)
}

fn luminance([red, green, blue, _]: [f32; 4], bt2020: bool) -> f32 {
    if bt2020 {
        0.2627 * red + 0.6780 * green + 0.0593 * blue
    } else {
        0.2126 * red + 0.7152 * green + 0.0722 * blue
    }
}

fn polarity_band(light: u8) -> u8 {
    if light <= LIGHT_INK_THRESHOLD {
        0
    } else if light >= DARK_INK_THRESHOLD {
        2
    } else {
        1
    }
}

/// Perceptual lightness of display-encoded `texels`, normalized by `sdr_white`.
/// High-variance splits whose mean falls inside the polarity deadband are
/// biased toward dark glass so split backdrops do not stall in the deadband.
fn lightness(texels: &[[f32; 4]], sdr_white: f32, bt2020: bool) -> u8 {
    if texels.is_empty() {
        return 0;
    }
    let inv_white = 1.0 / sdr_white.max(1e-6);
    let mut samples: Vec<f32> = texels
        .iter()
        .map(|&[r, g, b, _]| {
            let linear = [
                r.max(0.0).powf(2.2),
                g.max(0.0).powf(2.2),
                b.max(0.0).powf(2.2),
                1.0,
            ];
            (luminance(linear, bt2020) * inv_white)
                .clamp(0.0, 1.0)
                .powf(1.0 / 2.2)
        })
        .collect();
    let mean = samples.iter().sum::<f32>() / samples.len() as f32;
    samples.sort_by(f32::total_cmp);
    let last = samples.len() - 1;
    let p10 = samples[last / 10];
    let p90 = samples[(last * 9 + 5) / 10];
    let split = (p90 - p10).clamp(0.0, 1.0);
    let dist = (mean - SPLIT_DEADBAND_CENTER).abs();
    let band_weight = (1.0 - dist / SPLIT_DEADBAND_HALF_WIDTH).max(0.0);
    let adjusted = (mean - SPLIT_DEADBAND_BIAS * split * band_weight).clamp(0.0, 1.0);
    (adjusted * 255.0).round() as u8
}

fn tint(texels: &[[f32; 4]], sdr_white: f32, bt2020: bool) -> [u8; 3] {
    let mut sorted = texels.to_vec();
    sorted.sort_by(|a, b| luminance(*a, bt2020).total_cmp(&luminance(*b, bt2020)));
    let Some(&[red, green, blue, _]) = sorted.get(sorted.len() / 2) else {
        return [0; 3];
    };
    let inv_white = 1.0 / sdr_white.max(1e-6);
    [red, green, blue].map(|channel| encoded(channel * inv_white))
}

fn encoded(light: f32) -> u8 {
    let encoded = light.clamp(0.0, 1.0).powf(1.0 / 2.2);
    (encoded * 255.0).round() as u8
}

#[cfg(test)]
mod tests;
