//! Box-filter downscaling for 8-bit RGB and RGBA pixel buffers.

use std::ops::Range;

/// Scales `width` by `height` 8-bit RGB (`channels == 3`) or RGBA
/// (`channels == 4`) pixels whose rows are `stride` bytes apart so the longest
/// side fits within `max_side`, returning tightly packed pixels.
///
/// Color channels are weighted by alpha when an alpha channel is present so
/// transparent pixels do not darken adjacent opaque edges.
pub fn shrunk(
    width: u32,
    height: u32,
    stride: usize,
    channels: usize,
    pixels: &[u8],
    max_side: u32,
) -> (u32, u32, Vec<u8>) {
    if width == 0 || height == 0 || max_side == 0 {
        return (0, 0, Vec::new());
    }
    let largest = width.max(height);
    if largest <= max_side {
        return shrunk_to(width, height, stride, channels, pixels, width, height);
    }
    let scale = |side: u32| (u64::from(side) * u64::from(max_side) / u64::from(largest)).max(1);
    let target_width = scale(width) as u32;
    let target_height = scale(height) as u32;
    shrunk_to(
        width,
        height,
        stride,
        channels,
        pixels,
        target_width,
        target_height,
    )
}

/// Scales `width` by `height` 8-bit RGB (`channels == 3`) or RGBA
/// (`channels == 4`) pixels whose rows are `stride` bytes apart to
/// `target_width` by `target_height` tightly packed pixels.
///
/// Images already within the target dimensions are packed without upscaling.
/// Invalid dimensions, channel counts, or truncated buffers return an empty
/// `(0, 0, Vec::new())` result.
pub fn shrunk_to(
    width: u32,
    height: u32,
    stride: usize,
    channels: usize,
    pixels: &[u8],
    target_width: u32,
    target_height: u32,
) -> (u32, u32, Vec<u8>) {
    let Some(row_bytes) = valid_buffer(width, height, stride, channels, pixels) else {
        return (0, 0, Vec::new());
    };
    if target_width == 0 || target_height == 0 {
        return (0, 0, Vec::new());
    }
    if target_width >= width && target_height >= height {
        let packed = (0..height as usize)
            .flat_map(|row| &pixels[row * stride..row * stride + row_bytes])
            .copied()
            .collect();
        return (width, height, packed);
    }
    let out_width = target_width.min(width);
    let out_height = target_height.min(height);
    let mut packed = Vec::with_capacity(out_width as usize * out_height as usize * channels);
    for y in 0..out_height {
        let rows = axis_span(y, height, out_height);
        for x in 0..out_width {
            let columns = axis_span(x, width, out_width);
            average_box(pixels, stride, channels, rows.clone(), columns, &mut packed);
        }
    }
    (out_width, out_height, packed)
}

fn valid_buffer(
    width: u32,
    height: u32,
    stride: usize,
    channels: usize,
    pixels: &[u8],
) -> Option<usize> {
    if width == 0 || height == 0 || !matches!(channels, 3 | 4) {
        return None;
    }
    let row_bytes = usize::try_from(width).ok()?.checked_mul(channels)?;
    if stride < row_bytes {
        return None;
    }
    let rows = usize::try_from(height).ok()?;
    let needed = stride.checked_mul(rows - 1)?.checked_add(row_bytes)?;
    (pixels.len() >= needed).then_some(row_bytes)
}

fn axis_span(index: u32, source: u32, target: u32) -> Range<usize> {
    let start = u64::from(index) * u64::from(source) / u64::from(target);
    let end = (u64::from(index) + 1) * u64::from(source) / u64::from(target);
    let end = end.max(start + 1).min(u64::from(source));
    start as usize..end as usize
}

fn average_box(
    pixels: &[u8],
    stride: usize,
    channels: usize,
    rows: Range<usize>,
    columns: Range<usize>,
    out: &mut Vec<u8>,
) {
    let mut color = [0_u64; 3];
    let mut weight = 0_u64;
    let mut count = 0_u64;
    for row in rows {
        let row_start = row * stride;
        for column in columns.clone() {
            let at = row_start + column * channels;
            let pixel = &pixels[at..at + channels];
            let alpha = pixel.get(3).map_or(1, |&value| u64::from(value));
            for (sum, &channel) in color.iter_mut().zip(pixel) {
                *sum += u64::from(channel) * alpha;
            }
            weight += alpha;
            count += 1;
        }
    }
    let mean = |sum: u64, of: u64| ((sum + of / 2) / of.max(1)) as u8;
    out.extend(color.map(|sum| mean(sum, weight)));
    if channels == 4 {
        out.push(mean(weight, count));
    }
}

#[cfg(test)]
mod tests {
    use super::{shrunk, shrunk_to};

    #[test]
    fn packs_padded_rows_without_scaling_when_already_within_bounds() {
        // 2x2 RGBA image with 4 padding bytes per row.
        let pixels = vec![
            1, 2, 3, 255, 4, 5, 6, 255, 99, 99, 99, 99, //
            7, 8, 9, 255, 10, 11, 12, 255, 88, 88, 88, 88,
        ];
        let (width, height, packed) = shrunk(2, 2, 12, 4, &pixels, 4);
        assert_eq!((width, height), (2, 2));
        assert_eq!(
            packed,
            [1, 2, 3, 255, 4, 5, 6, 255, 7, 8, 9, 255, 10, 11, 12, 255]
        );
    }

    #[test]
    fn weighs_rgba_color_by_alpha_during_downscale() {
        // 4x2 alternating opaque red and fully transparent green.
        let row = [255, 0, 0, 255, 0, 255, 0, 0].repeat(2);
        let pixels = [row.as_slice(), row.as_slice()].concat();
        let (width, height, packed) = shrunk(4, 2, 16, 4, &pixels, 2);
        assert_eq!((width, height), (2, 1));
        assert_eq!(packed, [255, 0, 0, 128, 255, 0, 0, 128]);
    }

    #[test]
    fn downscales_rgb_without_alpha_channel() {
        let pixels = [
            0, 100, 200, 100, 200, 0, //
            100, 200, 0, 0, 100, 200,
        ];
        let (width, height, packed) = shrunk_to(2, 2, 6, 3, &pixels, 1, 1);
        assert_eq!((width, height), (1, 1));
        assert_eq!(packed, [50, 150, 100]);
    }

    #[test]
    fn preserves_aspect_ratio_and_handles_invalid_inputs() {
        let pixels = vec![255_u8; 400 * 200 * 4];
        let (width, height, packed) = shrunk(400, 200, 400 * 4, 4, &pixels, 100);
        assert_eq!((width, height), (100, 50));
        assert_eq!(packed.len(), 100 * 50 * 4);

        assert_eq!(shrunk(0, 10, 0, 4, &[], 10), (0, 0, Vec::new()));
        assert_eq!(shrunk(10, 0, 40, 4, &[], 10), (0, 0, Vec::new()));
        assert_eq!(shrunk(10, 10, 40, 4, &pixels, 0), (0, 0, Vec::new()));
        assert_eq!(shrunk_to(2, 2, 4, 4, &pixels, 1, 1), (0, 0, Vec::new()));
        assert_eq!(shrunk_to(2, 2, 8, 2, &pixels, 1, 1), (0, 0, Vec::new()));
        assert_eq!(shrunk_to(2, 2, 8, 4, &[0; 10], 1, 1), (0, 0, Vec::new()));
    }
}
