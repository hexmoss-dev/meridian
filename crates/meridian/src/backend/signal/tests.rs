use std::num::NonZeroU32;

use libdisplay_info::info::Info;
use meridian_kms::{
    Crtc, Prop, Props,
    drm::control::{crtc, property},
};

use super::{HdrInfo, display_primaries, hdr_info_for, metadata};

fn hdr_edid_with_descriptor(descriptor: u8) -> Vec<u8> {
    let mut edid = vec![0_u8; 256];
    edid[0..8].copy_from_slice(&[0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x00]);
    edid[8..10].copy_from_slice(&[0x52, 0x74]);
    edid[18..20].copy_from_slice(&[0x01, 0x04]);
    edid[20] = 0xB0;
    edid[21..24].copy_from_slice(&[60, 34, 120]);
    edid[25..35].copy_from_slice(&[0xEE, 0x91, 0xA3, 0x54, 0x4C, 0x99, 0x26, 0x0F, 0x50, 0x54]);
    edid[126] = 1;
    edid[127] = 0_u8.wrapping_sub(edid[..127].iter().copied().fold(0_u8, u8::wrapping_add));

    let cta = &mut edid[128..256];
    cta[0..4].copy_from_slice(&[0x02, 0x03, 11, 0x00]);
    cta[4..11].copy_from_slice(&[0xE6, 0x06, 0x05, descriptor, 100, 96, 10]);
    cta[127] = 0_u8.wrapping_sub(cta[..127].iter().copied().fold(0_u8, u8::wrapping_add));
    edid
}

fn hdr_edid() -> Vec<u8> {
    hdr_edid_with_descriptor(0x01)
}

fn crtc_with(props: Vec<Prop>) -> Crtc {
    Crtc {
        handle: crtc::Handle::from(NonZeroU32::new(1).expect("non-zero handle")),
        index: 0,
        mode: None,
        framebuffer: None,
        gamma_length: 256,
        props: Props::from(props),
    }
}

fn prop(handle: u32, name: &str, value: u64, kind: property::ValueType) -> Prop {
    Prop {
        name: name.to_owned(),
        handle: property::Handle::from(NonZeroU32::new(handle).expect("non-zero handle")),
        value,
        kind,
        mutable: true,
    }
}

#[test]
fn hdr_requires_crtc_gamma_lut_with_at_least_two_entries() {
    let info = Info::parse_edid(&hdr_edid()).expect("valid HDR EDID");
    assert!(info.hdr_static_metadata().pq);

    let no_lut = crtc_with(Vec::new());
    assert!(hdr_info_for(&info, true, &no_lut).is_none());

    let missing_size = crtc_with(vec![prop(1, "GAMMA_LUT", 0, property::ValueType::Blob)]);
    assert!(hdr_info_for(&info, true, &missing_size).is_none());

    let tiny_lut = crtc_with(vec![
        prop(1, "GAMMA_LUT", 0, property::ValueType::Blob),
        prop(
            2,
            "GAMMA_LUT_SIZE",
            1,
            property::ValueType::UnsignedRange(0, 1),
        ),
    ]);
    assert!(hdr_info_for(&info, true, &tiny_lut).is_none());

    let ready = crtc_with(vec![
        prop(1, "GAMMA_LUT", 0, property::ValueType::Blob),
        prop(
            2,
            "GAMMA_LUT_SIZE",
            4096,
            property::ValueType::UnsignedRange(0, 4096),
        ),
    ]);
    assert!(hdr_info_for(&info, true, &ready).is_some());
    assert!(hdr_info_for(&info, false, &ready).is_none());
}

#[test]
fn hdr_requires_static_metadata_type1() {
    let info = Info::parse_edid(&hdr_edid_with_descriptor(0x00)).expect("valid EDID");
    assert!(info.hdr_static_metadata().pq);
    assert!(!info.hdr_static_metadata().type1);
    let ready = crtc_with(vec![
        prop(1, "GAMMA_LUT", 0, property::ValueType::Blob),
        prop(
            2,
            "GAMMA_LUT_SIZE",
            4096,
            property::ValueType::UnsignedRange(0, 4096),
        ),
    ]);
    assert!(hdr_info_for(&info, true, &ready).is_none());
}

#[test]
fn metadata_uses_effective_peak_when_raised_above_edid_peak() {
    let unsaid = HdrInfo {
        peak: 400.0,
        peak_said: false,
        frame_average: 400.0,
        frame_average_said: false,
        black: 0.0,
        primaries: None,
    };
    let raised_unsaid = metadata(&unsaid, Some(1000.0));
    assert_eq!(raised_unsaid.max_mastering, 1000);
    assert_eq!(raised_unsaid.max_cll, 1000);
    assert_eq!(raised_unsaid.max_fall, 1000);

    let said = super::sample_hdr_info();
    let raised_said = metadata(&said, Some(1000.0));
    assert_eq!(raised_said.max_mastering, 1000);
    assert_eq!(raised_said.max_cll, 375);
    assert_eq!(raised_said.max_fall, 375);

    let lowered = metadata(&said, Some(300.0));
    assert_eq!(lowered.max_mastering, 427);
    assert_eq!(lowered.max_cll, 375);
    assert_eq!(lowered.max_fall, 375);
}

#[test]
fn display_primaries_validates_edid_chromaticity() {
    let valid = Info::parse_edid(&hdr_edid()).expect("valid EDID");
    assert!(display_primaries(&valid).is_some());

    let mut zeroed = hdr_edid();
    zeroed[25..35].fill(0);
    zeroed[127] = 0_u8.wrapping_sub(zeroed[..127].iter().copied().fold(0_u8, u8::wrapping_add));
    let invalid = Info::parse_edid(&zeroed).expect("EDID with zeroed chromaticity");
    assert!(display_primaries(&invalid).is_none());
}
