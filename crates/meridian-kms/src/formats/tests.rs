use super::*;

const XR24: u32 = u32::from_le_bytes(*b"XR24");
const AR24: u32 = u32::from_le_bytes(*b"AR24");
const AR30: u32 = u32::from_le_bytes(*b"AR30");

fn blob(fourccs: &[u32], modifiers: &[(u64, u32, u64)]) -> Vec<u8> {
    let formats_offset = HEADER;
    let modifiers_offset = (formats_offset + fourccs.len() * 4).next_multiple_of(8);
    let mut bytes = Vec::new();
    for word in [
        1,
        0,
        fourccs.len() as u32,
        formats_offset as u32,
        modifiers.len() as u32,
        modifiers_offset as u32,
    ] {
        bytes.extend(word.to_ne_bytes());
    }
    for fourcc in fourccs {
        bytes.extend(fourcc.to_ne_bytes());
    }
    bytes.resize(modifiers_offset, 0);
    for &(mask, offset, modifier) in modifiers {
        bytes.extend(mask.to_ne_bytes());
        bytes.extend(offset.to_ne_bytes());
        bytes.extend(0u32.to_ne_bytes());
        bytes.extend(modifier.to_ne_bytes());
    }
    bytes
}

#[test]
fn each_modifier_goes_with_the_formats_its_mask_names_from_its_offset() {
    const TILED: u64 = 0x0200_0000_0000_0001;
    let blob = blob(
        &[XR24, AR24, AR30],
        &[(0b111, 0, MOD_LINEAR), (0b10, 1, TILED)],
    );
    let formats = in_formats(&blob).expect("a version 1 blob");
    let pairs: Vec<(u32, u64)> = formats.iter().map(|f| (f.fourcc, f.modifier)).collect();
    // Sorted by fourcc, then modifier.
    assert_eq!(
        pairs,
        [
            (AR30, MOD_LINEAR),
            (AR30, TILED),
            (AR24, MOD_LINEAR),
            (XR24, MOD_LINEAR),
        ]
    );
}

#[test]
fn a_blob_of_another_version_or_cut_short_is_refused() {
    let mut other = blob(&[XR24], &[(1, 0, MOD_LINEAR)]);
    other[0] = 2;
    assert_eq!(in_formats(&other), None);
    let whole = blob(&[XR24], &[(1, 0, MOD_LINEAR)]);
    assert_eq!(in_formats(&whole[..whole.len() - 1]), None);
}

#[test]
fn extreme_offsets_and_counts_in_blob_return_none_without_overflow() {
    let mut bad = Vec::new();
    for word in [1_u32, 0, u32::MAX, u32::MAX, u32::MAX, u32::MAX] {
        bad.extend(word.to_ne_bytes());
    }
    assert_eq!(in_formats(&bad), None);

    let huge_offset = blob(&[XR24], &[(1, u32::MAX, MOD_LINEAR)]);
    assert_eq!(in_formats(&huge_offset), Some(Vec::new()));
}
