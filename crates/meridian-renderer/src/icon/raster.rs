use std::{fmt::Write as _, path::Path};

use resvg::{
    tiny_skia::{FilterQuality, Pixmap, PixmapPaint, Transform},
    usvg,
};

use super::Picture;
use crate::svg;

/// Caps in-process PNG icon decodes to 64 MiB of RGBA pixels (4096x4096x4).
const MAX_ICON_SOURCE_DIM: u32 = 4096;

/// How symbolic icons are colored as they are drawn: each part by the
/// class symbolic icons mark it with, the rest as foreground as far as it
/// is filled or stroked at all, over any color the icon gives. Rules are
/// sorted by specificity and usvg keeps the first important declaration
/// it meets, so those that must win come first, and the shapes' own rule
/// is made more specific with an attribute every shape drawn has.
pub(super) const SYMBOLIC: &str = r#"
.success, .success-fill { fill: #ff0000 !important; }
.warning, .warning-fill { fill: #00ff00 !important; }
.error, .error-fill { fill: #0000ff !important; }
.success-stroke { stroke: #ff0000 !important; }
.warning-stroke { stroke: #00ff00 !important; }
.error-stroke { stroke: #0000ff !important; }
.foreground-fill { fill: #000000 !important; }
.foreground-stroke { stroke: #000000 !important; }
[fill="none"] { fill: none !important; }
[stroke="none"] { stroke: none !important; }
[stroke] { stroke: #000000 !important; }
rect[width], circle[r], ellipse[rx], path[d], polygon[points], polyline[points] {
    fill: #000000 !important;
}
"#;

/// How the parts of a full-color icon marked as the accent's are drawn,
/// over the color the file gives them: `accent` for the front of a body,
/// `accent-deep` and the other tones of the accent's hue for the rest, each
/// with `-stroke` for lines and `-stop` for gradient stops.
pub fn accent_sheet(accent: u32) -> String {
    let tones = meridian_accent::icon_tones(accent);
    [
        ("accent", tones.base),
        ("accent-deep", tones.deep),
        ("accent-light", tones.light),
        ("accent-page", tones.page),
        ("accent-fold", tones.fold),
        ("accent-pale", tones.pale),
        ("accent-ink", tones.ink),
    ]
    .iter()
    .fold(String::new(), |mut sheet, (class, tone)| {
        let _ = writeln!(
            sheet,
            ".{class} {{ fill: #{tone:06x} !important; }}\n\
             .{class}-stroke {{ stroke: #{tone:06x} !important; }}\n\
             .{class}-stop {{ stop-color: #{tone:06x} !important; }}"
        );
        sheet
    })
}

fn marks_accent(data: &[u8]) -> bool {
    const MARK: &[u8] = b"class=\"accent";
    data.windows(MARK.len()).any(|window| window == MARK)
}

#[derive(Debug, thiserror::Error)]
pub(super) enum DrawError {
    #[cfg(test)]
    #[error("unread: {0}")]
    Unread(#[from] std::io::Error),
    #[error("no pixels to draw it in at {0}x{1}")]
    NoPixels(u32, u32),
    #[error("not an SVG: {0}")]
    Svg(#[from] usvg::Error),
    #[error("not a PNG: {0}")]
    Png(#[from] png::DecodingError),
    #[error("PNG icon {0}x{1} exceeds source size limit")]
    TooLarge(u32, u32),
}

#[cfg(test)]
pub(super) fn drawn(
    file: &Path,
    pixels: (u32, u32),
    symbolic: bool,
    accent: u32,
) -> Result<(Picture, bool), DrawError> {
    let data = std::fs::read(file)?;
    drawn_bytes(file, &data, pixels, symbolic, accent)
}

fn drawn_svg(
    data: &[u8],
    (width, height): (u32, u32),
    symbolic: bool,
    accent: u32,
) -> Result<(Picture, bool), DrawError> {
    let accented = !symbolic && marks_accent(data);
    let style_sheet = if symbolic {
        Some(SYMBOLIC.to_owned())
    } else {
        accented.then(|| accent_sheet(accent))
    };
    let options = usvg::Options {
        style_sheet,
        // An icon is drawn from itself alone, never from other files.
        image_href_resolver: usvg::ImageHrefResolver {
            resolve_data: usvg::ImageHrefResolver::default_data_resolver(),
            resolve_string: Box::new(|_, _| None),
        },
        ..usvg::Options::default()
    };
    let tree = usvg::Tree::from_data(data, &options)?;
    if let Ok(painted) = svg::painted(&tree, (width, height)) {
        return Ok((Picture::Painted(painted), accented));
    }
    let mut pixmap = Pixmap::new(width, height).ok_or(DrawError::NoPixels(width, height))?;
    let size = tree.size();
    let scale = Transform::from_scale(width as f32 / size.width(), height as f32 / size.height());
    resvg::render(&tree, scale, &mut pixmap.as_mut());
    Ok((Picture::Pixels(pixmap), accented))
}

fn check_png_dimensions(data: &[u8]) -> Result<(), DrawError> {
    const PNG_SIGNATURE: &[u8; 8] = b"\x89PNG\r\n\x1a\n";
    if data.len() < 24 || &data[..8] != PNG_SIGNATURE {
        return Ok(());
    }
    let length = u32::from_be_bytes([data[8], data[9], data[10], data[11]]);
    if length != 13 || &data[12..16] != b"IHDR" {
        return Ok(());
    }
    let width = u32::from_be_bytes([data[16], data[17], data[18], data[19]]);
    let height = u32::from_be_bytes([data[20], data[21], data[22], data[23]]);
    if width == 0 || height == 0 || width > MAX_ICON_SOURCE_DIM || height > MAX_ICON_SOURCE_DIM {
        return Err(DrawError::TooLarge(width, height));
    }
    Ok(())
}

pub(super) fn drawn_bytes(
    file: &Path,
    data: &[u8],
    (width, height): (u32, u32),
    symbolic: bool,
    accent: u32,
) -> Result<(Picture, bool), DrawError> {
    if width == 0 || height == 0 {
        return Err(DrawError::NoPixels(width, height));
    }
    if file.extension().is_some_and(|extension| extension == "svg") {
        return drawn_svg(data, (width, height), symbolic, accent);
    }
    check_png_dimensions(data)?;
    let mut pixmap = Pixmap::new(width, height).ok_or(DrawError::NoPixels(width, height))?;
    let image = Pixmap::decode_png(data)?;
    pixmap.draw_pixmap(
        0,
        0,
        image.as_ref(),
        &PixmapPaint {
            quality: FilterQuality::Bicubic,
            ..PixmapPaint::default()
        },
        Transform::from_scale(
            width as f32 / image.width() as f32,
            height as f32 / image.height() as f32,
        ),
        None,
    );
    if symbolic {
        // A symbolic picture is all foreground, as far as it covers.
        for pixel in pixmap.data_mut().as_chunks_mut::<4>().0 {
            pixel[..3].fill(0);
        }
    }
    Ok((Picture::Pixels(pixmap), false))
}
