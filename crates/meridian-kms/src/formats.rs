//! The formats and modifiers a plane scans out, as its `IN_FORMATS` blob
//! lists them.

/// The modifier of a buffer laid out as its driver chose without saying.
pub const MOD_INVALID: u64 = 0x00ff_ffff_ffff_ffff;
pub const MOD_LINEAR: u64 = 0;

/// A fourcc and a modifier a buffer may have.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Format {
    pub fourcc: u32,
    pub modifier: u64,
}

const HEADER: usize = 24;
/// `struct drm_format_modifier`: a u64 bitmask of formats, a u32 offset
/// into the formats, padding, and the modifier.
const ENTRY: usize = 24;

/// The formats and modifiers an `IN_FORMATS` blob lists; none when it is
/// not one of version 1.
pub fn in_formats(blob: &[u8]) -> Option<Vec<Format>> {
    let word = |at: usize| -> Option<u32> {
        Some(u32::from_ne_bytes(blob.get(at..at + 4)?.try_into().ok()?))
    };
    let long = |at: usize| -> Option<u64> {
        Some(u64::from_ne_bytes(blob.get(at..at + 8)?.try_into().ok()?))
    };
    if blob.len() < HEADER || word(0)? != 1 {
        return None;
    }
    let count_formats = word(8)? as usize;
    let formats_offset = word(12)? as usize;
    let count_modifiers = word(16)? as usize;
    let modifiers_offset = word(20)? as usize;
    let fourccs: Vec<u32> = (0..count_formats)
        .map(|index| word(formats_offset + index * 4))
        .collect::<Option<_>>()?;
    let mut formats = Vec::new();
    for index in 0..count_modifiers {
        let at = modifiers_offset + index * ENTRY;
        let mask = long(at)?;
        let offset = word(at + 8)? as usize;
        let modifier = long(at + 16)?;
        for bit in 0..64 {
            if mask & (1 << bit) == 0 {
                continue;
            }
            if let Some(&fourcc) = fourccs.get(offset + bit) {
                formats.push(Format { fourcc, modifier });
            }
        }
    }
    formats.sort_unstable();
    formats.dedup();
    Some(formats)
}

#[cfg(test)]
mod tests;
