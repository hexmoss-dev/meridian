//! A decoded picture's luma and chroma made sRGB pixels.

use meridian_media::planes::{Chroma, Colour, Plane, Planes, Siting};
use moxcms::{
    CicpColorPrimaries, CicpProfile, ColorProfile, Layout, MatrixCoefficients,
    TransferCharacteristics, TransformOptions,
};

use super::HeifError;
use crate::Picture;

/// Paints `decoded` onto `picture` at `at`, cut to it, its luma and
/// chroma made red, green and blue as `signalled` says, else as its own
/// stream says.
pub fn paint(
    decoded: &Planes<'_>,
    signalled: Option<Colour>,
    picture: &mut Picture,
    at: (u32, u32),
) -> Result<(), HeifError> {
    let stream = decoded.colour;
    let full_range = signalled.map_or(stream.full_range, |signalled| signalled.full_range);
    let matrix = signalled
        .map(|signalled| signalled.matrix)
        .filter(|&matrix| matrix != 2)
        .unwrap_or(stream.matrix);
    let depth = decoded.depth;
    if !(8..=16).contains(&depth) {
        return Err(HeifError::Depth(depth));
    }
    let (width, height) = (decoded.luma.width, decoded.luma.height);
    let shown = (
        width.min(picture.width.saturating_sub(at.0)) as usize,
        height.min(picture.height.saturating_sub(at.1)) as usize,
    );
    if shown.0 == 0 || shown.1 == 0 {
        return Ok(());
    }
    let range = Range::new(depth, full_range);
    let matrix = Matrix::of(matrix);
    let luma = Samples::of(decoded.luma, depth);
    let target = PaintTarget::new(picture, at, shown.0)?;
    let Some([blue, red]) = decoded.chroma else {
        return paint_luma_rows(&luma, &range, picture, at.1, shown, &target);
    };
    if blue.width == 0 || blue.height == 0 || red.width < blue.width || red.height < blue.height {
        return Err(HeifError::Size {
            width: blue.width,
            height: blue.height,
        });
    }
    paint_chroma_rows(
        decoded,
        &luma,
        (&Samples::of(blue, depth), &Samples::of(red, depth)),
        (blue.width, blue.height),
        &range,
        matrix,
        picture,
        at.1,
        shown,
        &target,
    )
}

struct PaintTarget {
    row: usize,
    at_x_bytes: usize,
    line_len: usize,
}

impl PaintTarget {
    fn new(picture: &Picture, at: (u32, u32), shown_width: usize) -> Result<Self, HeifError> {
        let bad = || HeifError::Size {
            width: picture.width,
            height: picture.height,
        };
        let row = usize::try_from(picture.width)
            .ok()
            .and_then(|w| w.checked_mul(4))
            .ok_or_else(bad)?;
        let line_len = shown_width.checked_mul(4).ok_or_else(bad)?;
        let at_x_bytes = usize::try_from(at.0)
            .ok()
            .and_then(|x| x.checked_mul(4))
            .ok_or_else(bad)?;
        Ok(Self {
            row,
            at_x_bytes,
            line_len,
        })
    }

    fn row_slice_mut<'a>(
        &self,
        picture: &'a mut Picture,
        at_y: u32,
        y: usize,
    ) -> Result<&'a mut [u8], HeifError> {
        let bad = || HeifError::Size {
            width: picture.width,
            height: picture.height,
        };
        let start = usize::try_from(at_y)
            .ok()
            .and_then(|base| base.checked_add(y))
            .and_then(|row_y| row_y.checked_mul(self.row))
            .and_then(|row_start| row_start.checked_add(self.at_x_bytes))
            .ok_or_else(bad)?;
        let end = start.checked_add(self.line_len).ok_or_else(bad)?;
        picture.pixels.get_mut(start..end).ok_or_else(bad)
    }
}

fn paint_luma_rows(
    luma: &Samples<'_>,
    range: &Range,
    picture: &mut Picture,
    at_y: u32,
    shown: (usize, usize),
    target: &PaintTarget,
) -> Result<(), HeifError> {
    let mut lumas = vec![0.0; shown.0];
    for y in 0..shown.1 {
        luma.row(y, (range.black, range.luma), &mut lumas);
        let line = target.row_slice_mut(picture, at_y, y)?;
        for (pixel, &level) in line.as_chunks_mut::<4>().0.iter_mut().zip(&lumas) {
            let grey = byte(level);
            pixel.copy_from_slice(&[grey, grey, grey, 255]);
        }
    }
    Ok(())
}

#[expect(
    clippy::too_many_arguments,
    reason = "scanline painter receives already-validated planes and target geometry"
)]
fn paint_chroma_rows(
    decoded: &Planes<'_>,
    luma: &Samples<'_>,
    (blue, red): (&Samples<'_>, &Samples<'_>),
    (wide, high): (u32, u32),
    range: &Range,
    matrix: Matrix,
    picture: &mut Picture,
    at_y: u32,
    shown: (usize, usize),
    target: &PaintTarget,
) -> Result<(), HeifError> {
    // The planes of green, blue and red themselves take luma's range.
    let chroma_range = match matrix {
        Matrix::Identity => (range.black, range.luma),
        Matrix::Weighted { .. } => (range.middle, range.chroma),
    };
    let chroma = decoded.layout;
    // Chroma had half as often sits a quarter of its own sample before the
    // second of the two luma samples it goes with where it is centered
    // between them, else on the first.
    // Chroma past what shows, as where a grid is cut, is not blended in.
    let shown_chroma = |count: usize, halved: bool| {
        let count = u32::try_from(count).unwrap_or(u32::MAX);
        if halved { count.div_ceil(2) } else { count }
    };
    let halved_across = matches!(chroma, Chroma::Half | Chroma::HalfWidth);
    let wide_shown = wide.min(shown_chroma(shown.0, halved_across));
    let high_shown = high.min(shown_chroma(shown.1, chroma == Chroma::Half));
    let (across, down) = match decoded.siting {
        Siting::Centre => (0.25, 0.25),
        Siting::Left => (0.0, 0.25),
        Siting::TopLeft => (0.0, 0.0),
    };
    let columns: Vec<Between> = (0..shown.0)
        .map(|x| match chroma {
            Chroma::Half | Chroma::HalfWidth => Between::at(x as f32 / 2.0 - across, wide_shown),
            _ => Between::at(x as f32, wide_shown),
        })
        .collect();
    let mut lumas = vec![0.0; shown.0];
    let mut blues = vec![0.0; wide_shown as usize];
    let mut reds = vec![0.0; wide_shown as usize];
    let mut scratch = vec![0.0; wide_shown as usize];
    for y in 0..shown.1 {
        luma.row(y, (range.black, range.luma), &mut lumas);
        let line = target.row_slice_mut(picture, at_y, y)?;
        let rows = match chroma {
            Chroma::Half => Between::at(y as f32 / 2.0 - down, high_shown),
            _ => Between::at(y as f32, high_shown),
        };
        blue.blended(&rows, chroma_range, &mut blues, &mut scratch);
        red.blended(&rows, chroma_range, &mut reds, &mut scratch);
        for ((pixel, column), &level) in line
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(&columns)
            .zip(&lumas)
        {
            let at = |values: &[f32]| {
                let first = values[column.first];
                first + (values[column.second] - first) * column.share
            };
            pixel.copy_from_slice(&matrix.rgba(level, at(&blues), at(&reds)));
        }
    }
    Ok(())
}

struct Samples<'a> {
    samples: &'a [u8],
    stride: usize,
    wide: bool,
}

impl<'a> Samples<'a> {
    fn of(plane: Plane<'a>, depth: u8) -> Self {
        Self {
            samples: plane.samples,
            stride: plane.stride,
            wide: depth > 8,
        }
    }

    fn row(&self, y: usize, (middle, spread): (f32, f32), levels: &mut [f32]) {
        let sample_width = if self.wide { 2 } else { 1 };
        let range = y.checked_mul(self.stride).and_then(|start| {
            let length = levels.len().checked_mul(sample_width)?;
            Some(start..start.checked_add(length)?)
        });
        let Some(samples) = range.and_then(|range| self.samples.get(range)) else {
            levels.fill(0.0);
            return;
        };
        if self.wide {
            for (level, pair) in levels.iter_mut().zip(samples.as_chunks::<2>().0.iter()) {
                *level = (f32::from(u16::from_le_bytes([pair[0], pair[1]])) - middle) / spread;
            }
        } else {
            for (level, &sample) in levels.iter_mut().zip(samples) {
                *level = (f32::from(sample) - middle) / spread;
            }
        }
    }

    fn blended(&self, rows: &Between, range: (f32, f32), levels: &mut [f32], scratch: &mut [f32]) {
        self.row(rows.first, range, levels);
        if rows.share == 0.0 || rows.second == rows.first {
            return;
        }
        self.row(rows.second, range, scratch);
        for (level, &second) in levels.iter_mut().zip(scratch.iter()) {
            *level += (second - *level) * rows.share;
        }
    }
}

struct Between {
    first: usize,
    second: usize,
    share: f32,
}

impl Between {
    fn at(place: f32, count: u32) -> Self {
        let last = count.saturating_sub(1) as usize;
        let place = place.max(0.0);
        let first = (place.floor() as usize).min(last);
        Self {
            first,
            second: (first + 1).min(last),
            share: place - place.floor(),
        }
    }
}

struct Range {
    black: f32,
    luma: f32,
    middle: f32,
    chroma: f32,
}

impl Range {
    fn new(depth: u8, full: bool) -> Self {
        let scale = f32::from(1_u16 << (depth - 8));
        let most = scale * 256.0 - 1.0;
        if full {
            Self {
                black: 0.0,
                luma: most,
                middle: scale * 128.0,
                chroma: most,
            }
        } else {
            Self {
                black: 16.0 * scale,
                luma: 219.0 * scale,
                middle: 128.0 * scale,
                chroma: 224.0 * scale,
            }
        }
    }
}

#[derive(Clone, Copy)]
enum Matrix {
    Identity,
    Weighted {
        red: f32,
        green_blue: f32,
        green_red: f32,
        blue: f32,
    },
}

impl Matrix {
    fn of(matrix: u8) -> Self {
        let (weight_red, weight_blue) = match matrix {
            0 => return Self::Identity,
            1 => (0.2126, 0.0722),
            9 | 10 => (0.2627, 0.0593),
            _ => (0.299, 0.114),
        };
        let weight_green = 1.0 - weight_red - weight_blue;
        Self::Weighted {
            red: 2.0 * (1.0 - weight_red),
            green_blue: 2.0 * weight_blue * (1.0 - weight_blue) / weight_green,
            green_red: 2.0 * weight_red * (1.0 - weight_red) / weight_green,
            blue: 2.0 * (1.0 - weight_blue),
        }
    }

    fn rgba(self, luma: f32, blue_chroma: f32, red_chroma: f32) -> [u8; 4] {
        match self {
            Self::Identity => [byte(red_chroma), byte(luma), byte(blue_chroma), 255],
            Self::Weighted {
                red,
                green_blue,
                green_red,
                blue,
            } => [
                byte(luma + red * red_chroma),
                byte(luma - green_blue * blue_chroma - green_red * red_chroma),
                byte(luma + blue * blue_chroma),
                255,
            ],
        }
    }
}

fn byte(level: f32) -> u8 {
    (level.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}

/// Makes `picture`'s colors, which the ICC profile `profile` describes,
/// sRGB; left as they are when it cannot be read.
pub fn from_profile(picture: &mut Picture, profile: &[u8]) {
    if let Ok(profile) = ColorProfile::new_from_slice(profile) {
        to_srgb(picture, &profile);
    }
}

/// Makes `picture`'s colors, which `signalled` names, sRGB.
pub fn from_signalled(picture: &mut Picture, signalled: Colour) {
    let primaries = match signalled.primaries {
        2 => Ok(CicpColorPrimaries::Bt709),
        primaries => CicpColorPrimaries::try_from(primaries),
    };
    let transfer = match signalled.transfer {
        2 => Ok(TransferCharacteristics::Srgb),
        transfer => TransferCharacteristics::try_from(transfer),
    };
    let (Ok(primaries), Ok(transfer)) = (primaries, transfer) else {
        return;
    };
    if primaries == CicpColorPrimaries::Bt709 && transfer == TransferCharacteristics::Srgb {
        return;
    }
    let profile = ColorProfile::new_from_cicp(CicpProfile {
        color_primaries: primaries,
        transfer_characteristics: transfer,
        matrix_coefficients: MatrixCoefficients::Identity,
        full_range: true,
    });
    to_srgb(picture, &profile);
}

fn to_srgb(picture: &mut Picture, profile: &ColorProfile) {
    let Ok(transform) = profile.create_transform_8bit(
        Layout::Rgba,
        &ColorProfile::new_srgb(),
        Layout::Rgba,
        TransformOptions::default(),
    ) else {
        return;
    };
    let mut pixels = vec![0; picture.pixels.len()];
    if transform.transform(&picture.pixels, &mut pixels).is_ok() {
        picture.pixels = pixels;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_planes<'a>(luma_samples: &'a [u8], chroma: Option<[Plane<'a>; 2]>) -> Planes<'a> {
        Planes {
            luma: Plane {
                samples: luma_samples,
                stride: 2,
                width: 2,
                height: 2,
            },
            chroma,
            layout: Chroma::Half,
            depth: 8,
            siting: Siting::Centre,
            colour: Colour {
                primaries: 1,
                transfer: 13,
                matrix: 1,
                full_range: true,
            },
        }
    }

    #[test]
    fn paint_rejects_zero_width_chroma_without_panicking() {
        let luma = [128_u8; 4];
        let empty = Plane {
            samples: &[],
            stride: 0,
            width: 0,
            height: 2,
        };
        let planes = test_planes(&luma, Some([empty, empty]));
        let mut picture = Picture {
            width: 2,
            height: 2,
            pixels: vec![0; 16],
        };
        assert!(matches!(
            paint(&planes, None, &mut picture, (0, 0)),
            Err(HeifError::Size {
                width: 0,
                height: 2
            })
        ));
    }

    #[test]
    fn samples_row_handles_overflowing_stride_without_panicking() {
        let samples = Samples {
            samples: &[10, 20, 30, 40],
            stride: 4,
            wide: false,
        };
        let mut levels = [1.0_f32; 4];
        samples.row(usize::MAX, (0.0, 255.0), &mut levels);
        assert!(levels.iter().all(|&level| level.to_bits() == 0));
    }

    #[test]
    fn paint_rejects_short_target_buffer_without_panicking() {
        let luma = [128_u8; 4];
        let planes = test_planes(&luma, None);
        let mut picture = Picture {
            width: 2,
            height: 2,
            pixels: vec![0; 4],
        };
        assert!(matches!(
            paint(&planes, None, &mut picture, (0, 0)),
            Err(HeifError::Size { .. })
        ));
    }
}
