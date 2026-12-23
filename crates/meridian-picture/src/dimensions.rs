//! Fast, allocation-free header parsers for reading upright image dimensions
//! from encoded PNG, JPEG (with EXIF orientation), WebP, and GIF bytes.

const MAX_EXIF_ENTRIES: usize = 256;

/// Maximum JPEG markers scanned before giving up on finding an SOF frame.
const MAX_JPEG_MARKERS: usize = 512;

/// Maximum consecutive `0xFF` fill bytes before a JPEG marker; bounds
/// untrusted input scanned synchronously on the UI thread.
const MAX_JPEG_FILL: usize = 64;

/// Returns the upright `(width, height)` in pixels parsed from encoded image
/// headers (`PNG`, `JPEG` with EXIF orientation, `WebP`, `GIF`), or `None` if
/// the header is truncated, corrupt, or an unsupported format.
#[must_use]
pub fn dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return png(bytes);
    }
    if bytes.starts_with(&[0xFF, 0xD8]) {
        return jpeg(bytes);
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return webp(bytes);
    }
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        return gif(bytes);
    }
    None
}

fn non_zero(width: u32, height: u32) -> Option<(u32, u32)> {
    (width > 0 && height > 0).then_some((width, height))
}

fn read_u16_be(bytes: &[u8], at: usize) -> Option<u16> {
    let slice: [u8; 2] = bytes.get(at..at.checked_add(2)?)?.try_into().ok()?;
    Some(u16::from_be_bytes(slice))
}

fn read_u16_le(bytes: &[u8], at: usize) -> Option<u16> {
    let slice: [u8; 2] = bytes.get(at..at.checked_add(2)?)?.try_into().ok()?;
    Some(u16::from_le_bytes(slice))
}

fn read_u32_be(bytes: &[u8], at: usize) -> Option<u32> {
    let slice: [u8; 4] = bytes.get(at..at.checked_add(4)?)?.try_into().ok()?;
    Some(u32::from_be_bytes(slice))
}

fn read_u32_le(bytes: &[u8], at: usize) -> Option<u32> {
    let slice: [u8; 4] = bytes.get(at..at.checked_add(4)?)?.try_into().ok()?;
    Some(u32::from_le_bytes(slice))
}

fn png(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.get(12..16)? != b"IHDR" {
        return None;
    }
    non_zero(read_u32_be(bytes, 16)?, read_u32_be(bytes, 20)?)
}

fn gif(bytes: &[u8]) -> Option<(u32, u32)> {
    non_zero(
        u32::from(read_u16_le(bytes, 6)?),
        u32::from(read_u16_le(bytes, 8)?),
    )
}

fn webp(bytes: &[u8]) -> Option<(u32, u32)> {
    let chunk = bytes.get(12..16)?;
    match chunk {
        b"VP8X" => {
            let w = u32::from_le_bytes([*bytes.get(24)?, *bytes.get(25)?, *bytes.get(26)?, 0]) + 1;
            let h = u32::from_le_bytes([*bytes.get(27)?, *bytes.get(28)?, *bytes.get(29)?, 0]) + 1;
            non_zero(w, h)
        }
        b"VP8L" => {
            if *bytes.get(20)? != 0x2F {
                return None;
            }
            let bits = read_u32_le(bytes, 21)?;
            non_zero((bits & 0x3FFF) + 1, ((bits >> 14) & 0x3FFF) + 1)
        }
        b"VP8 " => {
            if bytes.get(23..26)? != [0x9D, 0x01, 0x2A] {
                return None;
            }
            let w = u32::from(read_u16_le(bytes, 26)? & 0x3FFF);
            let h = u32::from(read_u16_le(bytes, 28)? & 0x3FFF);
            non_zero(w, h)
        }
        _ => None,
    }
}

fn is_sof_marker(marker: u8) -> bool {
    matches!(
        marker,
        0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF
    )
}

fn jpeg(bytes: &[u8]) -> Option<(u32, u32)> {
    let mut pos = 2;
    let mut swap_axes = false;
    for _ in 0..MAX_JPEG_MARKERS {
        if bytes.get(pos) != Some(&0xFF) {
            return None;
        }
        let mut fill = 0;
        while bytes.get(pos) == Some(&0xFF) {
            pos += 1;
            fill += 1;
            if fill > MAX_JPEG_FILL {
                return None;
            }
        }
        let marker = *bytes.get(pos)?;
        pos += 1;
        if marker == 0x00 || marker == 0xD9 || marker == 0xDA {
            return None;
        }
        if matches!(marker, 0x01 | 0xD0..=0xD8) {
            continue;
        }
        let length = usize::from(read_u16_be(bytes, pos)?);
        if length < 2 {
            return None;
        }
        let payload = bytes.get(pos + 2..pos.checked_add(length)?)?;
        if marker == 0xE1 && !swap_axes {
            swap_axes = exif_swaps_axes(payload);
        } else if is_sof_marker(marker) {
            let height = u32::from(read_u16_be(payload, 1)?);
            let width = u32::from(read_u16_be(payload, 3)?);
            let (w, h) = if swap_axes {
                (height, width)
            } else {
                (width, height)
            };
            return non_zero(w, h);
        }
        pos = pos.checked_add(length)?;
    }
    None
}

fn exif_swaps_axes(payload: &[u8]) -> bool {
    let Some(tiff) = payload.strip_prefix(b"Exif\0\0") else {
        return false;
    };
    let little = match tiff.get(0..2) {
        Some(b"II") => true,
        Some(b"MM") => false,
        _ => return false,
    };
    let read_u16 = |at: usize| {
        if little {
            read_u16_le(tiff, at)
        } else {
            read_u16_be(tiff, at)
        }
    };
    let read_u32 = |at: usize| {
        if little {
            read_u32_le(tiff, at)
        } else {
            read_u32_be(tiff, at)
        }
    };
    if read_u16(2) != Some(42) {
        return false;
    }
    let Some(ifd_offset) = read_u32(4).and_then(|v| usize::try_from(v).ok()) else {
        return false;
    };
    let Some(count) = read_u16(ifd_offset).map(usize::from) else {
        return false;
    };
    let entries = count.min(MAX_EXIF_ENTRIES);
    for i in 0..entries {
        let Some(entry) = ifd_offset.checked_add(2 + i * 12) else {
            break;
        };
        if read_u16(entry) == Some(0x0112) && entry.checked_add(2).and_then(&read_u16) == Some(3) {
            return matches!(entry.checked_add(8).and_then(&read_u16), Some(5..=8));
        }
    }
    false
}

#[cfg(test)]
mod tests;
