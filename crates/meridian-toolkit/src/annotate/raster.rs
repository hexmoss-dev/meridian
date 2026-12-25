use meridian_canvas::Color;
use meridian_text::{Font, Typesetter, outline_segments};

use super::{CropRect, Mark, arrow_segments_points, between, contrast_ink};
use crate::image::Pixels;

/// Upper bound on either image edge accepted by the annotation rasterizer,
/// matching [`Pixels::from_png`] and 16K GPU texture limits.
const MAX_RASTER_DIMENSION: u32 = 16_384;
/// Upper bound on pixel buffer bytes (256 MiB) processed by the rasterizer.
const MAX_RASTER_BYTES: usize = 256 * 1024 * 1024;
/// Tile side used for single-pass stroke max-coverage compositing, bounding
/// temporary coverage scratch to 256 KiB regardless of image resolution.
const STROKE_TILE: u32 = 256;
/// Vertical sub-row samples per scanline for anti-aliased glyph fill.
const GLYPH_SUBSAMPLES: usize = 4;

type Segment = ((f32, f32), (f32, f32));

/// Errors returned when rasterizing annotations or applying a crop to [`Pixels`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum RasterError {
    /// Source pixel buffer has a zero width or height.
    #[error("cannot rasterize into an empty {width}x{height} image")]
    EmptySource { width: u32, height: u32 },
    /// Source dimensions or byte size exceed the rasterizer budget.
    #[error("image dimensions {width}x{height} exceed the rasterizer limit")]
    TooLarge { width: u32, height: u32 },
    /// Source stride or byte slice is shorter than required for its dimensions.
    #[error("pixel buffer stride {stride} or length {actual} is invalid for {width}x{height}")]
    InvalidBuffer {
        width: u32,
        height: u32,
        stride: u32,
        actual: usize,
    },
    /// Crop rectangle is non-finite or cannot fit within the source dimensions.
    #[error("crop rectangle is invalid for {width}x{height} image")]
    InvalidCrop { width: u32, height: u32 },
}

/// Crops `source` to `crop` in image-space pixels without painting marks.
///
/// # Errors
/// Returns [`RasterError`] when `source` or `crop` is invalid.
pub fn crop_pixels(source: &Pixels, crop: CropRect) -> Result<Pixels, RasterError> {
    rasterize_marks(source, &[], Some(crop))
}

/// Rasterizes `marks` onto a copy of `source` in image-space pixel coordinates
/// and applies `crop` when present, returning premultiplied ARGB8888 [`Pixels`].
///
/// # Errors
/// Returns [`RasterError`] when `source` or `crop` is invalid.
pub fn rasterize_marks(
    source: &Pixels,
    marks: &[Mark],
    crop: Option<CropRect>,
) -> Result<Pixels, RasterError> {
    validate_source(source)?;
    let (width, height) = (source.width, source.height);
    let bounds = match crop {
        Some(rect) => rect
            .to_pixel_bounds((width, height))
            .ok_or(RasterError::InvalidCrop { width, height })?,
        None => (0, 0, width, height),
    };
    let mut canvas = Canvas::from_pixels(source);
    let mut typesetter: Option<Typesetter> = None;
    let mut tile_mask = Vec::new();
    for mark in marks {
        canvas.paint_mark(mark, &mut typesetter, &mut tile_mask);
    }
    Ok(canvas.into_cropped_pixels(bounds))
}

fn validate_source(source: &Pixels) -> Result<(), RasterError> {
    let (width, height) = (source.width, source.height);
    if width == 0 || height == 0 {
        return Err(RasterError::EmptySource { width, height });
    }
    if width > MAX_RASTER_DIMENSION || height > MAX_RASTER_DIMENSION {
        return Err(RasterError::TooLarge { width, height });
    }
    let min_stride = width
        .checked_mul(4)
        .ok_or(RasterError::TooLarge { width, height })?;
    if source.stride < min_stride {
        return Err(RasterError::InvalidBuffer {
            width,
            height,
            stride: source.stride,
            actual: source.bytes.len(),
        });
    }
    let tight_bytes = usize::try_from(min_stride)
        .ok()
        .and_then(|row| {
            usize::try_from(height)
                .ok()
                .and_then(|h| row.checked_mul(h))
        })
        .ok_or(RasterError::TooLarge { width, height })?;
    if tight_bytes > MAX_RASTER_BYTES {
        return Err(RasterError::TooLarge { width, height });
    }
    let required_bytes = usize::try_from(source.stride)
        .ok()
        .and_then(|row| {
            usize::try_from(height - 1)
                .ok()
                .and_then(|rows| row.checked_mul(rows))
                .and_then(|base| base.checked_add(min_stride as usize))
        })
        .ok_or(RasterError::TooLarge { width, height })?;
    if source.bytes.len() < required_bytes {
        return Err(RasterError::InvalidBuffer {
            width,
            height,
            stride: source.stride,
            actual: source.bytes.len(),
        });
    }
    Ok(())
}

/// Premultiplied RGBA8 working buffer (`[r, g, b, a]` tightly packed).
struct Canvas {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
}

impl Canvas {
    fn from_pixels(source: &Pixels) -> Self {
        let (width, height) = (source.width, source.height);
        let row_bytes = source.stride as usize;
        let mut rgba = Vec::with_capacity(width as usize * height as usize * 4);
        for line in source.bytes.chunks(row_bytes).take(height as usize) {
            for pixel in line.as_chunks::<4>().0.iter().take(width as usize) {
                let [alpha, red, green, blue] =
                    u32::from_ne_bytes([pixel[0], pixel[1], pixel[2], pixel[3]]).to_be_bytes();
                rgba.extend_from_slice(&[red, green, blue, alpha]);
            }
        }
        Self {
            width,
            height,
            rgba,
        }
    }

    fn into_cropped_pixels(self, (cx, cy, cw, ch): (u32, u32, u32, u32)) -> Pixels {
        let stride = cw * 4;
        let mut bytes = Vec::with_capacity(stride as usize * ch as usize);
        let src_row = self.width as usize * 4;
        for row in cy..(cy + ch) {
            let start = row as usize * src_row + cx as usize * 4;
            let slice = &self.rgba[start..start + cw as usize * 4];
            for pixel in slice.as_chunks::<4>().0 {
                let [red, green, blue, alpha] = *pixel;
                bytes.extend_from_slice(
                    &u32::from_be_bytes([alpha, red, green, blue]).to_ne_bytes(),
                );
            }
        }
        Pixels {
            width: cw,
            height: ch,
            stride,
            bytes,
        }
    }

    fn paint_mark(
        &mut self,
        mark: &Mark,
        typesetter: &mut Option<Typesetter>,
        tile_mask: &mut Vec<f32>,
    ) {
        match mark {
            Mark::Line {
                points,
                color,
                width,
            } => self.paint_polyline(points, *width, *color, tile_mask),
            Mark::Arrow {
                from,
                to,
                color,
                width,
            } => {
                let segments = arrow_segments_points(*from, *to, *width);
                self.paint_segments(&segments, *width, *color, tile_mask);
            }
            Mark::Box {
                from,
                to,
                color,
                width,
            } => {
                let [x, y, across, down] = between(*from, *to);
                let segments = [
                    ((x, y), (x + across, y)),
                    ((x + across, y), (x + across, y + down)),
                    ((x + across, y + down), (x, y + down)),
                    ((x, y + down), (x, y)),
                ];
                self.paint_segments(&segments, *width, *color, tile_mask);
            }
            Mark::Redact { from, to, block } => {
                self.pixelate(between(*from, *to), u32::from((*block).max(1)));
            }
            Mark::Text {
                at,
                text,
                color,
                size,
            } => {
                let ts = typesetter.get_or_insert_with(Typesetter::default);
                self.paint_text(ts, *at, text, *size, *color);
            }
            Mark::Step {
                at,
                number,
                color,
                radius,
            } => {
                self.paint_disc(*at, *radius, *color);
                let ts = typesetter.get_or_insert_with(Typesetter::default);
                self.paint_step_number(ts, *at, *number, *radius, contrast_ink(*color));
            }
        }
    }

    fn paint_polyline(
        &mut self,
        points: &[(f32, f32)],
        width: f32,
        color: Color,
        tile_mask: &mut Vec<f32>,
    ) {
        let Some(&first) = points.first() else {
            return;
        };
        if points.len() == 1 {
            self.paint_segments(&[(first, first)], width, color, tile_mask);
            return;
        }
        let segments: Vec<Segment> = points.windows(2).map(|pair| (pair[0], pair[1])).collect();
        self.paint_segments(&segments, width, color, tile_mask);
    }

    fn paint_segments(
        &mut self,
        segments: &[Segment],
        width: f32,
        color: Color,
        tile_mask: &mut Vec<f32>,
    ) {
        if segments.is_empty() || !width.is_finite() || width <= 0.0 || color[3] <= 0.0 {
            return;
        }
        let radius = width * 0.5;
        let pad = radius + 1.0;
        let Some((min_x, min_y, max_x, max_y)) =
            segments_bounds(segments, pad, self.width, self.height)
        else {
            return;
        };
        let mut tile_y = min_y;
        while tile_y < max_y {
            let end_y = (tile_y + STROKE_TILE).min(max_y);
            let mut tile_x = min_x;
            while tile_x < max_x {
                let end_x = (tile_x + STROKE_TILE).min(max_x);
                self.paint_segments_tile(
                    segments,
                    radius,
                    color,
                    (tile_x, tile_y, end_x, end_y),
                    tile_mask,
                );
                tile_x = end_x;
            }
            tile_y = end_y;
        }
    }

    fn paint_segments_tile(
        &mut self,
        segments: &[Segment],
        radius: f32,
        color: Color,
        (x0, y0, x1, y1): (u32, u32, u32, u32),
        tile_mask: &mut Vec<f32>,
    ) {
        let tile_w = (x1 - x0) as usize;
        let tile_h = (y1 - y0) as usize;
        tile_mask.clear();
        tile_mask.resize(tile_w * tile_h, 0.0);
        let pad = radius + 1.0;
        let mut touched = false;
        for &(start, end) in segments {
            let left = (start.0.min(end.0) - pad).floor().max(x0 as f32) as u32;
            let top = (start.1.min(end.1) - pad).floor().max(y0 as f32) as u32;
            let right = (start.0.max(end.0) + pad).ceil().min(x1 as f32) as u32;
            let bottom = (start.1.max(end.1) + pad).ceil().min(y1 as f32) as u32;
            if left >= right || top >= bottom {
                continue;
            }
            touched = true;
            let (dx, dy) = (end.0 - start.0, end.1 - start.1);
            let len_sq = dx * dx + dy * dy;
            for py in top..bottom {
                let cy = py as f32 + 0.5;
                let row_off = (py - y0) as usize * tile_w;
                for px in left..right {
                    let cx = px as f32 + 0.5;
                    let dist = point_segment_distance((cx, cy), start, (dx, dy), len_sq);
                    let cov = (radius + 0.5 - dist).clamp(0.0, 1.0);
                    let slot = &mut tile_mask[row_off + (px - x0) as usize];
                    if cov > *slot {
                        *slot = cov;
                    }
                }
            }
        }
        if !touched {
            return;
        }
        for py in y0..y1 {
            let row_off = (py - y0) as usize * tile_w;
            for px in x0..x1 {
                let cov = tile_mask[row_off + (px - x0) as usize];
                if cov > 0.0 {
                    self.blend_pixel(px, py, color, cov);
                }
            }
        }
    }

    fn paint_disc(&mut self, center: (f32, f32), radius: f32, color: Color) {
        if !radius.is_finite() || radius <= 0.0 || color[3] <= 0.0 {
            return;
        }
        let pad = radius + 1.0;
        let x0 = (center.0 - pad).floor().max(0.0) as u32;
        let y0 = (center.1 - pad).floor().max(0.0) as u32;
        let x1 = (center.0 + pad).ceil().min(self.width as f32) as u32;
        let y1 = (center.1 + pad).ceil().min(self.height as f32) as u32;
        for py in y0..y1 {
            let dy = py as f32 + 0.5 - center.1;
            for px in x0..x1 {
                let dx = px as f32 + 0.5 - center.0;
                let cov = (radius + 0.5 - dx.hypot(dy)).clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.blend_pixel(px, py, color, cov);
                }
            }
        }
    }

    fn pixelate(&mut self, area: [f32; 4], block: u32) {
        let [x, y, w, h] = area;
        if !(x.is_finite() && y.is_finite() && w.is_finite() && h.is_finite()) {
            return;
        }
        let rx0 = x.floor().max(0.0) as u32;
        let ry0 = y.floor().max(0.0) as u32;
        let rx1 = (x + w).ceil().min(self.width as f32) as u32;
        let ry1 = (y + h).ceil().min(self.height as f32) as u32;
        if rx1 <= rx0 || ry1 <= ry0 {
            return;
        }
        let mut by = ry0;
        while by < ry1 {
            let end_y = (by + block).min(ry1);
            let mut bx = rx0;
            while bx < rx1 {
                let end_x = (bx + block).min(rx1);
                self.average_block(bx, by, end_x, end_y);
                bx = end_x;
            }
            by = end_y;
        }
    }

    fn average_block(&mut self, x0: u32, y0: u32, x1: u32, y1: u32) {
        let mut sum = [0_u64; 4];
        let mut count = 0_u64;
        for py in y0..y1 {
            for px in x0..x1 {
                let idx = (py as usize * self.width as usize + px as usize) * 4;
                for (acc, &val) in sum.iter_mut().zip(&self.rgba[idx..idx + 4]) {
                    *acc += u64::from(val);
                }
                count += 1;
            }
        }
        if count == 0 {
            return;
        }
        let avg = [
            ((sum[0] + count / 2) / count) as u8,
            ((sum[1] + count / 2) / count) as u8,
            ((sum[2] + count / 2) / count) as u8,
            ((sum[3] + count / 2) / count) as u8,
        ];
        for py in y0..y1 {
            for px in x0..x1 {
                let idx = (py as usize * self.width as usize + px as usize) * 4;
                self.rgba[idx..idx + 4].copy_from_slice(&avg);
            }
        }
    }

    fn paint_text(
        &mut self,
        typesetter: &mut Typesetter,
        origin: (f32, f32),
        text: &str,
        size: f32,
        color: Color,
    ) {
        if text.is_empty() || !size.is_finite() || size <= 0.0 {
            return;
        }
        let set = typesetter.set_styled(text, &Font::HEADING.pixel_size(size), None, &[]);
        let edges = outline_segments(&set);
        self.fill_edges(&edges, origin, color);
    }

    fn paint_step_number(
        &mut self,
        typesetter: &mut Typesetter,
        center: (f32, f32),
        number: usize,
        radius: f32,
        color: Color,
    ) {
        if !radius.is_finite() || radius <= 0.0 {
            return;
        }
        let label_text = number.to_string();
        let set = typesetter.set_styled(&label_text, &Font::HEADING.pixel_size(radius), None, &[]);
        let origin = (center.0 - set.width * 0.5, center.1 - set.height * 0.5);
        let edges = outline_segments(&set);
        self.fill_edges(&edges, origin, color);
    }

    fn fill_edges(&mut self, edges: &[[f32; 4]], origin: (f32, f32), color: Color) {
        if edges.is_empty() || color[3] <= 0.0 {
            return;
        }
        let (mut min_x, mut min_y, mut max_x, mut max_y) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for &[ex0, ey0, ex1, ey1] in edges {
            let (sx0, sy0) = (ex0 + origin.0, ey0 + origin.1);
            let (sx1, sy1) = (ex1 + origin.0, ey1 + origin.1);
            min_x = min_x.min(sx0).min(sx1);
            min_y = min_y.min(sy0).min(sy1);
            max_x = max_x.max(sx0).max(sx1);
            max_y = max_y.max(sy0).max(sy1);
        }
        let x0 = min_x.floor().max(0.0) as u32;
        let y0 = min_y.floor().max(0.0) as u32;
        let x1 = max_x.ceil().min(self.width as f32) as u32;
        let y1 = max_y.ceil().min(self.height as f32) as u32;
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        let row_len = (x1 - x0) as usize;
        let mut row_cov = vec![0.0_f32; row_len];
        let mut crossings: Vec<(f32, i32)> = Vec::new();
        let sample_weight = 1.0 / GLYPH_SUBSAMPLES as f32;
        for py in y0..y1 {
            row_cov.fill(0.0);
            for sub in 0..GLYPH_SUBSAMPLES {
                let scan_y = py as f32 + (sub as f32 + 0.5) * sample_weight;
                collect_crossings(edges, origin, scan_y, &mut crossings);
                accumulate_scanline(&crossings, x0, x1, sample_weight, &mut row_cov);
            }
            for (offset, &cov) in row_cov.iter().enumerate() {
                if cov > 0.0 {
                    self.blend_pixel(x0 + offset as u32, py, color, cov);
                }
            }
        }
    }

    fn blend_pixel(&mut self, px: u32, py: u32, color: Color, coverage: f32) {
        let src_a = (color[3] * coverage).clamp(0.0, 1.0);
        if src_a <= 0.0 {
            return;
        }
        let idx = (py as usize * self.width as usize + px as usize) * 4;
        let dst = &mut self.rgba[idx..idx + 4];
        let inv_a = 1.0 - src_a;
        let out_r = color[0].clamp(0.0, 1.0) * src_a + (f32::from(dst[0]) / 255.0) * inv_a;
        let out_g = color[1].clamp(0.0, 1.0) * src_a + (f32::from(dst[1]) / 255.0) * inv_a;
        let out_b = color[2].clamp(0.0, 1.0) * src_a + (f32::from(dst[2]) / 255.0) * inv_a;
        let out_a = src_a + (f32::from(dst[3]) / 255.0) * inv_a;
        dst[0] = (out_r * 255.0).round().clamp(0.0, 255.0) as u8;
        dst[1] = (out_g * 255.0).round().clamp(0.0, 255.0) as u8;
        dst[2] = (out_b * 255.0).round().clamp(0.0, 255.0) as u8;
        dst[3] = (out_a * 255.0).round().clamp(0.0, 255.0) as u8;
    }
}

fn segments_bounds(
    segments: &[Segment],
    pad: f32,
    width: u32,
    height: u32,
) -> Option<(u32, u32, u32, u32)> {
    let (mut min_x, mut min_y, mut max_x, mut max_y) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for &(start, end) in segments {
        if !(start.0.is_finite() && start.1.is_finite() && end.0.is_finite() && end.1.is_finite()) {
            continue;
        }
        min_x = min_x.min(start.0).min(end.0);
        min_y = min_y.min(start.1).min(end.1);
        max_x = max_x.max(start.0).max(end.0);
        max_y = max_y.max(start.1).max(end.1);
    }
    if min_x > max_x {
        return None;
    }
    let x0 = (min_x - pad).floor().max(0.0) as u32;
    let y0 = (min_y - pad).floor().max(0.0) as u32;
    let x1 = (max_x + pad).ceil().min(width as f32) as u32;
    let y1 = (max_y + pad).ceil().min(height as f32) as u32;
    (x0 < x1 && y0 < y1).then_some((x0, y0, x1, y1))
}

fn point_segment_distance(
    point: (f32, f32),
    start: (f32, f32),
    delta: (f32, f32),
    len_sq: f32,
) -> f32 {
    let px = point.0 - start.0;
    let py = point.1 - start.1;
    if len_sq <= f32::EPSILON {
        return px.hypot(py);
    }
    let t = ((px * delta.0 + py * delta.1) / len_sq).clamp(0.0, 1.0);
    (px - t * delta.0).hypot(py - t * delta.1)
}

fn collect_crossings(
    edges: &[[f32; 4]],
    origin: (f32, f32),
    scan_y: f32,
    crossings: &mut Vec<(f32, i32)>,
) {
    crossings.clear();
    for &[ex0, ey0, ex1, ey1] in edges {
        let y0 = ey0 + origin.1;
        let y1 = ey1 + origin.1;
        let (low, high, dir) = if y0 < y1 { (y0, y1, 1) } else { (y1, y0, -1) };
        if scan_y < low || scan_y >= high {
            continue;
        }
        let t = (scan_y - y0) / (y1 - y0);
        let cross_x = (ex0 + origin.0) + t * (ex1 - ex0);
        if cross_x.is_finite() {
            crossings.push((cross_x, dir));
        }
    }
    crossings.sort_by(|a, b| a.0.total_cmp(&b.0));
}

fn accumulate_scanline(
    crossings: &[(f32, i32)],
    x0: u32,
    x1: u32,
    weight: f32,
    row_cov: &mut [f32],
) {
    let mut winding = 0_i32;
    let mut span_start = 0.0_f32;
    for &(cross_x, dir) in crossings {
        let was_inside = winding != 0;
        winding += dir;
        let is_inside = winding != 0;
        if !was_inside && is_inside {
            span_start = cross_x;
        } else if was_inside && !is_inside {
            add_horizontal_span(span_start, cross_x, x0, x1, weight, row_cov);
        }
    }
}

fn add_horizontal_span(start: f32, end: f32, x0: u32, x1: u32, weight: f32, row_cov: &mut [f32]) {
    let left = start.max(x0 as f32);
    let right = end.min(x1 as f32);
    if right <= left {
        return;
    }
    let first = left.floor() as u32;
    let last = right.ceil().min(x1 as f32) as u32;
    for px in first..last {
        let cov = (right.min((px + 1) as f32) - left.max(px as f32)).clamp(0.0, 1.0);
        row_cov[(px - x0) as usize] += cov * weight;
    }
}
