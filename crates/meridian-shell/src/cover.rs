//! Cover art loading and high-DPI decoding for Now Playing, Control Center, and
//! the song OSD: single sandboxed decode per cover at physical display scale,
//! box-filtered small thumbnails, dominant tint color, and app-icon filtering.

use std::{
    fs::File,
    io::Read,
    path::{Path, PathBuf},
};

use meridian_toolkit::{Display, Image, canvas::Transform, style::Color, surface::Output};

/// What shows where there is no cover.
pub const NO_COVER: &str = "audio-x-generic-symbolic";

const SAMPLED: u32 = 6;
/// Comparison side and per-channel distance threshold used to tell whether a
/// square cover is only the app's own icon.
const COMPARED: u32 = 16;
const SAME_ICON: f32 = 0.02;
/// Maximum aspect ratio (long/short) shown full-bleed inside the square card;
/// wider or taller artwork (such as 16:9 video thumbnails) is framed whole
/// over a frosted backdrop instead of cropping off the sides.
const FULL_BLEED_MAX_ASPECT: f32 = 1.4;
/// Upper bound on header bytes read to probe image dimensions before choosing
/// fitted vs. covering decode.
const HEADER_PROBE_BYTES: usize = 64 * 1024;
const MIN_TARGET_PX: u32 = 16;
const MAX_TARGET_PX: u32 = 2048;

/// Premultiplied `wl_shm` ARGB8888 bitmap ready to upload to the compositor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bitmap {
    pub width: u32,
    pub height: u32,
    pub stride: u32,
    pub pixels: Vec<u8>,
}

impl Bitmap {
    pub fn upload(&self, display: &Display) -> Option<Image> {
        display.image_from_pixels(self.width, self.height, self.stride, &self.pixels)
    }
}

/// Decoded cover bitmaps and tint color for one track at the active display
/// scale.
#[derive(Debug, Clone)]
pub struct LoadedCover {
    pub card: Bitmap,
    /// Pre-downscaled bitmap for small pills and tiles, or `None` when `card`
    /// already fits within the small target.
    pub small: Option<Bitmap>,
    pub color: Option<Color>,
    pub framed: bool,
}

/// Computes the highest physical-to-logical scale factor across `outputs`,
/// accounting for orthogonal output rotations.
pub fn scale_of(outputs: &[Output]) -> f32 {
    let mut scale = 1.0_f32;
    for output in outputs {
        if output.width <= 0 || output.height <= 0 {
            continue;
        }
        let Some((mode_w, mode_h)) = output.mode else {
            continue;
        };
        if mode_w <= 0 || mode_h <= 0 {
            continue;
        }
        let rotated = matches!(
            output.transform,
            Transform::_90 | Transform::_270 | Transform::Flipped90 | Transform::Flipped270
        );
        let (phys_w, phys_h) = if rotated {
            (mode_h, mode_w)
        } else {
            (mode_w, mode_h)
        };
        let sx = phys_w as f32 / output.width as f32;
        let sy = phys_h as f32 / output.height as f32;
        scale = scale.max(sx.max(sy));
    }
    scale.clamp(1.0, 4.0)
}

/// Converts a logical cover size into physical pixels at `scale`.
pub fn target_pixels(logical: f32, scale: f32) -> u32 {
    let pixels = (logical * scale.clamp(1.0, 4.0)).ceil();
    (pixels as u32).clamp(MIN_TARGET_PX, MAX_TARGET_PX)
}

/// Whether artwork of `width` by `height` should be aspect-fitted over a
/// frosted backdrop inside the large square card.
pub fn is_framed_aspect(width: u32, height: u32) -> bool {
    if width == 0 || height == 0 {
        return false;
    }
    let long = width.max(height) as f32;
    let short = width.min(height) as f32;
    long / short > FULL_BLEED_MAX_ASPECT
}

/// Resolves, validates, and decodes cover art for the Now Playing card and
/// pills in a single sandboxed loader pass at physical pixel dimensions.
pub async fn load_playback(
    url: &str,
    entry: &str,
    player: &str,
    card_px: u32,
    small_px: u32,
) -> Option<LoadedCover> {
    let path = resolve_file(url, player).await?;
    let card_px = card_px.clamp(MIN_TARGET_PX, MAX_TARGET_PX);
    let small_px = small_px.clamp(MIN_TARGET_PX, card_px);
    let decoded = decode_for_card(&path, card_px).await?;
    let decoded = reject_app_icon(decoded, entry).await?;
    meridian_loop::off_thread(move || build_loaded_cover(decoded, card_px, small_px))
        .await
        .ok()
        .flatten()
}

/// Resolves, validates, and decodes a single square-covering bitmap for
/// small cover surfaces such as the song OSD.
pub async fn load_sized(url: &str, entry: &str, player: &str, target_px: u32) -> Option<Bitmap> {
    let path = resolve_file(url, player).await?;
    let target_px = target_px.clamp(MIN_TARGET_PX, MAX_TARGET_PX);
    let decoded = meridian_picture::load_covering(&path, (target_px, target_px))
        .await
        .ok()?;
    let decoded = reject_app_icon(decoded, entry).await?;
    meridian_loop::off_thread(move || to_shm_bitmap(decoded))
        .await
        .ok()
        .flatten()
}

async fn resolve_file(url: &str, player: &str) -> Option<PathBuf> {
    let covers = meridian_dirs::runtime_dir()?.join("meridian-shell/covers");
    meridian_mpris::cover::file(url, player, &covers).await
}

async fn decode_for_card(path: &Path, card_px: u32) -> Option<meridian_picture::Picture> {
    let probe_path = path.to_path_buf();
    let dims = meridian_loop::off_thread(move || probe_dimensions(&probe_path))
        .await
        .ok()
        .flatten();
    if dims.is_some_and(|(width, height)| is_framed_aspect(width, height)) {
        meridian_picture::load(path, Some(card_px)).await.ok()
    } else {
        meridian_picture::load_covering(path, (card_px, card_px))
            .await
            .ok()
    }
}

fn probe_dimensions(path: &Path) -> Option<(u32, u32)> {
    let file = File::open(path).ok()?;
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let mut header = Vec::new();
    file.take(HEADER_PROBE_BYTES as u64)
        .read_to_end(&mut header)
        .ok()?;
    meridian_picture::dimensions(&header)
}

fn build_loaded_cover(
    decoded: meridian_picture::Picture,
    card_px: u32,
    small_px: u32,
) -> Option<LoadedCover> {
    if decoded.width == 0 || decoded.height == 0 {
        return None;
    }
    let framed = is_framed_aspect(decoded.width, decoded.height);
    let small = downscale_covering(&decoded, small_px);
    let color = dominant_color(small.as_ref().unwrap_or(&decoded));
    let card_pic = if framed && decoded.width.max(decoded.height) > card_px {
        let (width, height, pixels) = meridian_picture::shrunk(
            decoded.width,
            decoded.height,
            decoded.width as usize * 4,
            4,
            &decoded.pixels,
            card_px,
        );
        meridian_picture::Picture {
            width,
            height,
            pixels,
            drawing: decoded.drawing,
        }
    } else {
        decoded
    };
    let card = to_shm_bitmap(card_pic)?;
    let small_bitmap = small.and_then(to_shm_bitmap);
    Some(LoadedCover {
        card,
        small: small_bitmap,
        color,
        framed,
    })
}

fn downscale_covering(
    picture: &meridian_picture::Picture,
    target_px: u32,
) -> Option<meridian_picture::Picture> {
    let (tw, th) = covering_target((picture.width, picture.height), target_px)?;
    let (width, height, pixels) = meridian_picture::shrunk_to(
        picture.width,
        picture.height,
        picture.width as usize * 4,
        4,
        &picture.pixels,
        tw,
        th,
    );
    (width > 0 && height > 0).then_some(meridian_picture::Picture {
        width,
        height,
        pixels,
        drawing: picture.drawing,
    })
}

fn covering_target((width, height): (u32, u32), target_px: u32) -> Option<(u32, u32)> {
    let short = width.min(height);
    if short <= target_px || short == 0 {
        return None;
    }
    let long = width.max(height);
    let scaled_long =
        u32::try_from((u64::from(long) * u64::from(target_px)).div_ceil(u64::from(short)))
            .unwrap_or(MAX_TARGET_PX)
            .clamp(target_px, MAX_TARGET_PX);
    if width >= height {
        Some((scaled_long, target_px))
    } else {
        Some((target_px, scaled_long))
    }
}

fn to_shm_bitmap(mut picture: meridian_picture::Picture) -> Option<Bitmap> {
    if picture.width == 0 || picture.height == 0 {
        return None;
    }
    let stride = picture.width.checked_mul(4)?;
    picture.premultiply();
    for pixel in picture.pixels.as_chunks_mut::<4>().0 {
        let [red, green, blue, alpha] = [pixel[0], pixel[1], pixel[2], pixel[3]];
        let ordered = if cfg!(target_endian = "little") {
            [blue, green, red, alpha]
        } else {
            [alpha, red, green, blue]
        };
        pixel.copy_from_slice(&ordered);
    }
    Some(Bitmap {
        width: picture.width,
        height: picture.height,
        stride,
        pixels: picture.pixels,
    })
}

async fn reject_app_icon(
    cover: meridian_picture::Picture,
    entry: &str,
) -> Option<meridian_picture::Picture> {
    if entry.is_empty() || cover.width == 0 || cover.width != cover.height {
        return Some(cover);
    }
    let Some(icon) = find_app_icon(entry) else {
        return Some(cover);
    };
    let size = cover.width;
    let file = match icon {
        meridian_desktop::Icon::File(path) => Some(path),
        meridian_desktop::Icon::Named(name) => meridian_loop::off_thread(move || {
            let theme = meridian_icons::IconTheme::cached(&meridian_apps::theme_name());
            theme.find_first(&[name], size, 1).map(|(_, file)| file)
        })
        .await
        .ok()
        .flatten(),
    };
    let Some(icon_path) = file else {
        return Some(cover);
    };
    let Ok(icon) = meridian_picture::load(&icon_path, Some(64)).await else {
        return Some(cover);
    };
    meridian_loop::off_thread(move || {
        let cover_cells = shrunk_cells(&cover, COMPARED);
        let icon_cells = shrunk_cells(&icon, COMPARED);
        let apart: f32 = cover_cells
            .iter()
            .flatten()
            .zip(icon_cells.iter().flatten())
            .map(|(one, other)| (one - other).abs())
            .sum();
        (apart / (cover_cells.len() * 4).max(1) as f32 > SAME_ICON).then_some(cover)
    })
    .await
    .ok()
    .flatten()
}

fn find_app_icon(entry: &str) -> Option<meridian_desktop::Icon> {
    if let Some(app) = crate::apps::find(entry) {
        return app.icon();
    }
    let bare = entry.strip_suffix(".desktop").unwrap_or(entry);
    crate::apps::installed()
        .iter()
        .find(|app| {
            let id = app.app_id();
            id.eq_ignore_ascii_case(bare)
                || id
                    .rsplit('.')
                    .next()
                    .is_some_and(|leaf| leaf.eq_ignore_ascii_case(bare))
        })
        .and_then(meridian_desktop::DesktopEntry::icon)
}

fn dominant_color(picture: &meridian_picture::Picture) -> Option<Color> {
    let cells = shrunk_cells(picture, SAMPLED);
    most(
        cells
            .into_iter()
            .filter(|[.., alpha]| *alpha > 0.0)
            .map(|[red, green, blue, alpha]| [red / alpha, green / alpha, blue / alpha]),
    )
    .map(|[red, green, blue]| [red, green, blue, 1.0])
}

fn shrunk_cells(picture: &meridian_picture::Picture, cells: u32) -> Vec<[f32; 4]> {
    let stride = picture.width as usize * 4;
    let cells = cells as usize;
    let mut sums = vec![([0.0_f32; 4], 0_u32); cells * cells];
    for (y, row) in picture
        .pixels
        .chunks(stride)
        .take(picture.height as usize)
        .enumerate()
    {
        let down = y * cells / picture.height.max(1) as usize;
        for (x, pixel) in row
            .as_chunks::<4>()
            .0
            .iter()
            .take(picture.width as usize)
            .enumerate()
        {
            let (sum, count) = &mut sums[down * cells + x * cells / picture.width.max(1) as usize];
            let alpha = f32::from(pixel[3]) / 255.0;
            for (channel, &value) in sum.iter_mut().zip(&pixel[..3]) {
                *channel += f32::from(value) / 255.0 * alpha;
            }
            sum[3] += alpha;
            *count += 1;
        }
    }
    sums.into_iter()
        .filter(|(_, count)| *count > 0)
        .map(|(sum, count)| sum.map(|channel| channel / count as f32))
        .collect()
}

fn most(pixels: impl Iterator<Item = [f32; 3]>) -> Option<[f32; 3]> {
    let (mut sum, mut weights) = ([0.0_f32; 3], 0.0_f32);
    for [red, green, blue] in pixels {
        let (high, low) = (red.max(green).max(blue), red.min(green).min(blue));
        let weight = 0.1 + (high - low) * high;
        sum = [
            sum[0] + red * weight,
            sum[1] + green * weight,
            sum[2] + blue * weight,
        ];
        weights += weight;
    }
    (weights > 0.0).then(|| sum.map(|channel| channel / weights))
}

/// Whether text reads better on `color`, sRGB, dark than light.
pub fn reads_dark([red, green, blue, _]: Color) -> bool {
    0.2126 * red + 0.7152 * green + 0.0722 * blue > 0.6
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_picture(width: u32, height: u32, rgba: [u8; 4]) -> meridian_picture::Picture {
        meridian_picture::Picture {
            width,
            height,
            pixels: rgba.repeat((width * height) as usize),
            drawing: false,
        }
    }

    #[test]
    fn scale_of_handles_rotated_hidpi_tablet_output() {
        let mut portrait_panel = Output::new("DSI-1", 1440, 900);
        portrait_panel.transform = Transform::_90;
        portrait_panel.mode = Some((1800, 2880));
        assert!((scale_of(&[portrait_panel]) - 2.0).abs() < 0.01);

        let mut desktop = Output::new("DP-1", 2560, 1440);
        desktop.mode = Some((2560, 1440));
        assert!((scale_of(&[desktop]) - 1.0).abs() < 0.01);
        assert!((scale_of(&[]) - 1.0).abs() < 0.01);
    }

    #[test]
    fn hidpi_target_pixels_scales_cleanly_for_card_and_pill() {
        assert_eq!(target_pixels(280.0, 1.0), 280);
        assert_eq!(target_pixels(280.0, 2.0), 560);
        assert_eq!(target_pixels(48.0, 2.0), 96);
        assert_eq!(target_pixels(280.0, 3.0), 840);
    }

    #[test]
    fn aspect_framing_distinguishes_album_art_from_wide_video_thumbnails() {
        assert!(!is_framed_aspect(560, 560));
        assert!(!is_framed_aspect(480, 360));
        assert!(is_framed_aspect(1280, 720));
        assert!(is_framed_aspect(320, 180));
        assert!(is_framed_aspect(720, 1280));
    }

    #[test]
    fn loaded_cover_keeps_hidpi_card_and_downscales_small_variant_without_upscaling() {
        let wide = make_picture(1280, 720, [200, 60, 40, 255]);
        let loaded = build_loaded_cover(wide, 560, 96).expect("wide cover built");
        assert!(loaded.framed);
        assert_eq!((loaded.card.width, loaded.card.height), (560, 315));
        let small = loaded.small.expect("small pill bitmap generated");
        assert_eq!(small.height, 96);
        assert!(small.width >= 170);

        // Small source art must never be upscaled on CPU.
        let tiny = make_picture(32, 32, [10, 200, 20, 255]);
        let tiny_loaded = build_loaded_cover(tiny, 560, 96).expect("tiny cover built");
        assert!(!tiny_loaded.framed);
        assert_eq!((tiny_loaded.card.width, tiny_loaded.card.height), (32, 32));
        assert!(tiny_loaded.small.is_none());
    }
}
