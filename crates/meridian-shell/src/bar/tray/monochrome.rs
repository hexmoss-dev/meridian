use std::collections::VecDeque;

// Minimum alpha for a pixel to contribute to monochrome statistics.
const VISIBLE_ALPHA: u8 = 16;
// Interior pixels above this alpha avoid edge blending with neighbors.
const HIGH_ALPHA: u8 = 200;
// Fallback alpha floor for icons drawn exclusively with thin anti-aliased strokes.
const FALLBACK_HIGH_ALPHA: u8 = 128;
// Maximum sRGB channel spread considered achromatic; admits neutral and cool
// slate inks while excluding dark chromatic hues.
const ACHROMATIC_CHROMA: u8 = 20;
// Upper ramp bound for smooth separation between monochrome base and colored
// status badge pixels.
const BADGE_CHROMA_HIGH: u8 = 44;
// Minimum peak chroma required before splitting out a colored status badge.
const MIN_BADGE_PEAK_CHROMA: u8 = 48;
// Minimum alpha-weighted achromatic share for pure monochrome icons.
const PURE_ACHROMATIC_SHARE: f32 = 0.95;
// Minimum alpha-weighted achromatic share for monochrome icons carrying a
// small colored status badge.
const BADGED_ACHROMATIC_SHARE: f32 = 0.75;
// Maximum p95 - p05 luma spread among high-alpha achromatic pixels so
// multi-tone or shaded grayscale icons keep their own contrast.
const MAX_LUMA_SPREAD: f32 = 24.0;
// Upper alpha bound for detecting a baked opposite-polarity drop shadow.
const SHADOW_ALPHA_CEIL: u8 = 128;
// Minimum luma gap from the dominant tone to treat low-alpha pixels as a
// baked opposite-polarity shadow.
const SHADOW_LUMA_GAP: f32 = 128.0;
// Minimum share of visible alpha needed before stripping a baked shadow band.
const SHADOW_MIN_SHARE: f32 = 0.03;
const LIGHT_GLYPH_LUMA: f32 = 170.0;
const DARK_GLYPH_LUMA: f32 = 85.0;
// Minimum alpha and chroma for a chromatic badge perimeter pixel during
// enclosed-glyph flood fill.
const BADGE_WALL_ALPHA: u8 = 96;
const BADGE_WALL_CHROMA: u8 = 28;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Classified {
    Color,
    Monochrome {
        mask: Vec<u8>,
        overlay: Option<Vec<u8>>,
    },
}

#[derive(Clone, Copy)]
enum ShadowStrip {
    None,
    StripDark(f32),
    StripLight(f32),
}

struct Stats {
    total_alpha: u64,
    achrom_alpha: u64,
    max_chroma: u8,
    hi_lumas: Vec<u8>,
    mid_lumas: Vec<u8>,
}

fn chroma(r: u8, g: u8, b: u8) -> u8 {
    r.max(g).max(b) - r.min(g).min(b)
}

fn luma(r: u8, g: u8, b: u8) -> f32 {
    0.2126 * f32::from(r) + 0.7152 * f32::from(g) + 0.0722 * f32::from(b)
}

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn premultiply_shm(r: u8, g: u8, b: u8, a: u8) -> [u8; 4] {
    let scale = |channel: u8| {
        u8::try_from((u16::from(channel) * u16::from(a) + 127) / 255).unwrap_or(u8::MAX)
    };
    let (r, g, b) = (scale(r), scale(g), scale(b));
    if cfg!(target_endian = "little") {
        [b, g, r, a]
    } else {
        [a, r, g, b]
    }
}

fn collect_stats(pixels: &[[u8; 4]], excluded: Option<&[bool]>) -> Stats {
    let mut stats = Stats {
        total_alpha: 0,
        achrom_alpha: 0,
        max_chroma: 0,
        hi_lumas: Vec::new(),
        mid_lumas: Vec::new(),
    };
    for (idx, &[r, g, b, a]) in pixels.iter().enumerate() {
        if a < VISIBLE_ALPHA {
            continue;
        }
        let c = chroma(r, g, b);
        stats.total_alpha += u64::from(a);
        stats.max_chroma = stats.max_chroma.max(c);
        if excluded.is_some_and(|flags| flags[idx]) || c > ACHROMATIC_CHROMA {
            continue;
        }
        stats.achrom_alpha += u64::from(a);
        if a >= FALLBACK_HIGH_ALPHA {
            let y = luma(r, g, b).round().clamp(0.0, 255.0) as u8;
            stats.mid_lumas.push(y);
            if a >= HIGH_ALPHA {
                stats.hi_lumas.push(y);
            }
        }
    }
    stats
}

fn detect_shadow(
    pixels: &[[u8; 4]],
    excluded: Option<&[bool]>,
    total_alpha: u64,
    median_luma: f32,
) -> ShadowStrip {
    let is_light = median_luma >= LIGHT_GLYPH_LUMA;
    let is_dark = median_luma <= DARK_GLYPH_LUMA;
    if !is_light && !is_dark {
        return ShadowStrip::None;
    }
    let mut shadow_alpha: u64 = 0;
    for (idx, &[r, g, b, a]) in pixels.iter().enumerate() {
        if !(VISIBLE_ALPHA..SHADOW_ALPHA_CEIL).contains(&a)
            || excluded.is_some_and(|flags| flags[idx])
            || chroma(r, g, b) > ACHROMATIC_CHROMA
        {
            continue;
        }
        let y = luma(r, g, b);
        let opposite = if is_light {
            median_luma - y >= SHADOW_LUMA_GAP
        } else {
            y - median_luma >= SHADOW_LUMA_GAP
        };
        if opposite {
            shadow_alpha += u64::from(a);
        }
    }
    if (shadow_alpha as f32 / total_alpha as f32) < SHADOW_MIN_SHARE {
        return ShadowStrip::None;
    }
    if is_light {
        ShadowStrip::StripDark(median_luma)
    } else {
        ShadowStrip::StripLight(median_luma)
    }
}

fn effective_alpha(a: u8, y: f32, strip: ShadowStrip) -> f32 {
    let a_f = f32::from(a) / 255.0;
    match strip {
        ShadowStrip::None => a_f,
        ShadowStrip::StripDark(fg_luma) => a_f * (y / fg_luma.max(1.0)).clamp(0.0, 1.0),
        ShadowStrip::StripLight(fg_luma) => {
            a_f * ((255.0 - y) / (255.0 - fg_luma).max(1.0)).clamp(0.0, 1.0)
        }
    }
}

fn is_badge_wall([r, g, b, a]: [u8; 4]) -> bool {
    a >= BADGE_WALL_ALPHA && chroma(r, g, b) >= BADGE_WALL_CHROMA
}

fn is_outside_seed(x: usize, y: usize, width: usize, height: usize, pixel: [u8; 4]) -> bool {
    let on_border = x == 0 || y == 0 || x + 1 == width || y + 1 == height;
    pixel[3] < VISIBLE_ALPHA || (on_border && !is_badge_wall(pixel))
}

fn push_unwalled_neighbors(
    pos: (usize, usize),
    dims: (usize, usize),
    pixels: &[[u8; 4]],
    reachable: &mut [bool],
    queue: &mut VecDeque<(usize, usize)>,
) {
    let (x, y) = pos;
    let (width, height) = dims;
    let neighbors = [
        x.checked_sub(1).map(|nx| (nx, y)),
        (x + 1 < width).then_some((x + 1, y)),
        y.checked_sub(1).map(|ny| (x, ny)),
        (y + 1 < height).then_some((x, y + 1)),
    ];
    for (nx, ny) in neighbors.into_iter().flatten() {
        let nidx = ny * width + nx;
        if !reachable[nidx] && !is_badge_wall(pixels[nidx]) {
            reachable[nidx] = true;
            queue.push_back((nx, ny));
        }
    }
}

fn enclosed_in_badge(width: usize, height: usize, pixels: &[[u8; 4]]) -> Vec<bool> {
    let count = pixels.len();
    let mut reachable = vec![false; count];
    let mut queue = VecDeque::new();
    for y in 0..height {
        for x in 0..width {
            let idx = y * width + x;
            if is_outside_seed(x, y, width, height, pixels[idx]) {
                reachable[idx] = true;
                queue.push_back((x, y));
            }
        }
    }
    while let Some(pos) = queue.pop_front() {
        push_unwalled_neighbors(pos, (width, height), pixels, &mut reachable, &mut queue);
    }
    (0..count)
        .map(|idx| {
            !reachable[idx] && !is_badge_wall(pixels[idx]) && pixels[idx][3] >= VISIBLE_ALPHA
        })
        .collect()
}

fn has_enclosed_neighbor(
    x: usize,
    y: usize,
    width: usize,
    height: usize,
    enclosed: &[bool],
) -> bool {
    (x > 0 && enclosed[y * width + (x - 1)])
        || (x + 1 < width && enclosed[y * width + (x + 1)])
        || (y > 0 && enclosed[(y - 1) * width + x])
        || (y + 1 < height && enclosed[(y + 1) * width + x])
}

fn build_pure_mask(pixels: &[[u8; 4]], strip: ShadowStrip) -> Vec<u8> {
    let mut mask = Vec::with_capacity(pixels.len() * 4);
    for &[r, g, b, a] in pixels {
        let eff_a = effective_alpha(a, luma(r, g, b), strip);
        let mask_a = (eff_a * 255.0).round().clamp(0.0, 255.0) as u8;
        mask.extend_from_slice(&premultiply_shm(0, 0, 0, mask_a));
    }
    mask
}

fn build_split_layers(
    width: usize,
    height: usize,
    pixels: &[[u8; 4]],
    strip: ShadowStrip,
    enclosed: &[bool],
) -> (Vec<u8>, Option<Vec<u8>>) {
    let mut mask = Vec::with_capacity(pixels.len() * 4);
    let mut overlay = Vec::with_capacity(pixels.len() * 4);
    let mut any_overlay = false;
    for (idx, &[r, g, b, a]) in pixels.iter().enumerate() {
        let (x, y) = (idx % width, idx / width);
        let c = chroma(r, g, b);
        let badge_weight = if enclosed[idx]
            || (c > ACHROMATIC_CHROMA && has_enclosed_neighbor(x, y, width, height, enclosed))
        {
            1.0
        } else {
            smoothstep(
                f32::from(ACHROMATIC_CHROMA),
                f32::from(BADGE_CHROMA_HIGH),
                f32::from(c),
            )
        };
        let a_f = f32::from(a) / 255.0;
        let eff_a = effective_alpha(a, luma(r, g, b), strip);
        let a_badge = a_f * badge_weight;
        // Exact Porter-Duff inverse so `overlay over tinted(mask)` preserves
        // total coverage without seams or ink fringes at badge edges.
        let a_base = if a_badge >= 1.0 - 1e-6 {
            0.0
        } else {
            (eff_a * (1.0 - badge_weight) / (1.0 - a_badge)).clamp(0.0, 1.0)
        };
        let base_u8 = (a_base * 255.0).round().clamp(0.0, 255.0) as u8;
        let badge_u8 = (a_badge * 255.0).round().clamp(0.0, 255.0) as u8;
        any_overlay |= badge_u8 > 0;
        mask.extend_from_slice(&premultiply_shm(0, 0, 0, base_u8));
        overlay.extend_from_slice(&premultiply_shm(r, g, b, badge_u8));
    }
    (mask, any_overlay.then_some(overlay))
}

fn determine_median_luma(stats: &mut Stats, force_symbolic: bool) -> Option<f32> {
    let sample = if stats.hi_lumas.len() >= 8 {
        &mut stats.hi_lumas
    } else {
        &mut stats.mid_lumas
    };
    if force_symbolic {
        if sample.is_empty() {
            return Some(0.0);
        }
        sample.sort_unstable();
        return Some(f32::from(sample[sample.len() / 2]));
    }
    if sample.len() < 4 {
        return None;
    }
    sample.sort_unstable();
    let p05 = sample[sample.len() / 20];
    let p50 = sample[sample.len() / 2];
    let p95 = sample[(sample.len() * 19) / 20];
    let spread = f32::from(p95 - p05);
    let achrom_share = stats.achrom_alpha as f32 / stats.total_alpha as f32;
    let pure = achrom_share >= PURE_ACHROMATIC_SHARE && spread <= MAX_LUMA_SPREAD;
    let badged = achrom_share >= BADGED_ACHROMATIC_SHARE
        && spread <= MAX_LUMA_SPREAD
        && stats.max_chroma >= MIN_BADGE_PEAK_CHROMA;
    (pure || badged).then_some(f32::from(p50))
}

pub(super) fn classify(width: u32, height: u32, rgba: &[u8], force_symbolic: bool) -> Classified {
    let (Ok(w), Ok(h)) = (usize::try_from(width), usize::try_from(height)) else {
        return Classified::Color;
    };
    let Some(byte_len) = w
        .checked_mul(h)
        .filter(|&n| n > 0)
        .and_then(|n| n.checked_mul(4))
    else {
        return Classified::Color;
    };
    let Some(slice) = rgba.get(..byte_len) else {
        return Classified::Color;
    };
    let pixels = slice.as_chunks::<4>().0;
    let mut stats = collect_stats(pixels, None);
    if stats.total_alpha == 0 {
        return Classified::Color;
    }
    let has_badge = if force_symbolic {
        stats.max_chroma > ACHROMATIC_CHROMA
    } else {
        stats.max_chroma >= MIN_BADGE_PEAK_CHROMA
    };
    let enclosed = has_badge.then(|| enclosed_in_badge(w, h, pixels));
    if let Some(flags) = enclosed.as_deref()
        && flags.iter().any(|&inside| inside)
    {
        stats = collect_stats(pixels, Some(flags));
    }
    let Some(median_luma) = determine_median_luma(&mut stats, force_symbolic) else {
        return Classified::Color;
    };
    let strip = detect_shadow(pixels, enclosed.as_deref(), stats.total_alpha, median_luma);
    let (mask, overlay) = match enclosed.as_deref() {
        Some(flags) => build_split_layers(w, h, pixels, strip, flags),
        None => (build_pure_mask(pixels, strip), None),
    };
    Classified::Monochrome { mask, overlay }
}

pub(super) fn argb_to_rgba(width: u32, height: u32, argb: &[u8]) -> Option<Vec<u8>> {
    let count = usize::try_from(width)
        .ok()?
        .checked_mul(usize::try_from(height).ok()?)?;
    let bytes = count.checked_mul(4)?;
    let slice = argb.get(..bytes)?;
    let mut rgba = Vec::with_capacity(bytes);
    for &[a, r, g, b] in slice.as_chunks::<4>().0 {
        rgba.extend_from_slice(&[r, g, b, a]);
    }
    Some(rgba)
}

#[cfg(test)]
mod tests;
