use libdisplay_info::info::Info;
use meridian_kms::drm::control::{Mode as DrmMode, ModeTypeFlags};

use super::{
    DrivenRefreshPlan, connector_edid_or_caps_changed, driven_refresh_plan, takes_ten_bits,
};
use crate::outputs::{Mode, Output, PhysicalProperties, Subpixel};

fn edid_13_with_cta(blocks: &[u8]) -> Vec<u8> {
    let mut edid = vec![0_u8; 256];
    edid[0..8].copy_from_slice(&[0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x00]);
    edid[8..10].copy_from_slice(&[0x52, 0x74]);
    edid[18..20].copy_from_slice(&[0x01, 0x03]);
    edid[20] = 0x80;
    edid[126] = 1;
    edid[127] = 0_u8.wrapping_sub(edid[..127].iter().copied().fold(0_u8, u8::wrapping_add));

    let cta = &mut edid[128..256];
    cta[0..4].copy_from_slice(&[0x02, 0x03, (4 + blocks.len()) as u8, 0x00]);
    cta[4..4 + blocks.len()].copy_from_slice(blocks);
    cta[127] = 0_u8.wrapping_sub(cta[..127].iter().copied().fold(0_u8, u8::wrapping_add));
    edid
}

fn edid_14_with_depth(depth_bits: u8) -> Vec<u8> {
    let mut edid = vec![0_u8; 128];
    edid[0..8].copy_from_slice(&[0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x00]);
    edid[8..10].copy_from_slice(&[0x52, 0x74]);
    edid[18..20].copy_from_slice(&[0x01, 0x04]);
    edid[20] = 0x80 | (depth_bits << 4);
    edid[127] = 0_u8.wrapping_sub(edid[..127].iter().copied().fold(0_u8, u8::wrapping_add));
    edid
}

fn edid_13_with_displayid_10bit() -> Vec<u8> {
    let mut edid = vec![0_u8; 256];
    edid[0..8].copy_from_slice(&[0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x00]);
    edid[8..10].copy_from_slice(&[0x52, 0x74]);
    edid[18..20].copy_from_slice(&[0x01, 0x03]);
    edid[20] = 0x80;
    edid[126] = 1;
    edid[127] = 0_u8.wrapping_sub(edid[..127].iter().copied().fold(0_u8, u8::wrapping_add));

    let ext = &mut edid[128..256];
    let body = [
        0x01, 0x00, 12, 0x58, 0x02, 0x54, 0x01, 0x00, 0x0A, 0xA0, 0x05, 0x00, 120, 78, 0x79,
    ];
    ext[0] = 0x70;
    ext[1] = 0x13;
    ext[2] = body.len() as u8;
    ext[3] = 0x03;
    ext[4] = 0x00;
    ext[5..5 + body.len()].copy_from_slice(&body);
    ext[5 + body.len()] = 0_u8.wrapping_sub(
        ext[1..5 + body.len()]
            .iter()
            .copied()
            .fold(0_u8, u8::wrapping_add),
    );
    ext[127] = 0_u8.wrapping_sub(ext[..127].iter().copied().fold(0_u8, u8::wrapping_add));
    edid
}

#[test]
fn takes_ten_bits_detects_vsdb_hf_vsdb_hf_scdb_displayid_and_hdr_pq() {
    let sdr_8bit = edid_14_with_depth(2);
    let parsed = Info::parse_edid(&sdr_8bit).expect("8-bit EDID");
    assert!(!takes_ten_bits(&parsed, &sdr_8bit));

    let base_10bit = edid_14_with_depth(3);
    let parsed = Info::parse_edid(&base_10bit).expect("10-bit EDID");
    assert!(takes_ten_bits(&parsed, &base_10bit));

    let sdr_13 = edid_13_with_cta(&[]);
    let parsed = Info::parse_edid(&sdr_13).expect("EDID 1.3");
    assert!(!takes_ten_bits(&parsed, &sdr_13));

    // HDMI 1.4b VSDB with DC_30bit.
    let hdmi_vsdb = edid_13_with_cta(&[0x66, 0x03, 0x0C, 0x00, 0x10, 0x00, 0x10]);
    let parsed = Info::parse_edid(&hdmi_vsdb).expect("HDMI VSDB EDID");
    assert!(takes_ten_bits(&parsed, &hdmi_vsdb));

    // HDMI Forum HF-VSDB with DC_30bit_420.
    let hf_vsdb = edid_13_with_cta(&[0x67, 0xD8, 0x5D, 0xC4, 0x01, 0x00, 0x00, 0x01]);
    let parsed = Info::parse_edid(&hf_vsdb).expect("HF-VSDB EDID");
    assert!(takes_ten_bits(&parsed, &hf_vsdb));

    // HDMI Forum HF-VSDB with DSC 1.2 + 10 bpc.
    let hf_vsdb_dsc = edid_13_with_cta(&[
        0x6D, 0xD8, 0x5D, 0xC4, 0x01, 0x00, 0x00, 0x10, 0x00, 0x00, 0x00, 0x81, 0x11, 0x00,
    ]);
    let parsed = Info::parse_edid(&hf_vsdb_dsc).expect("HF-VSDB DSC EDID");
    assert!(takes_ten_bits(&parsed, &hf_vsdb_dsc));

    // HDMI Forum HF-SCDB with DC_30bit_420.
    let hf_scdb = edid_13_with_cta(&[0xE8, 0x79, 0x00, 0x00, 0x01, 0x00, 0x00, 0x01, 0x00]);
    let parsed = Info::parse_edid(&hf_scdb).expect("HF-SCDB EDID");
    assert!(takes_ten_bits(&parsed, &hf_scdb));

    // CTA-861 HDR Static Metadata with PQ on an EDID 1.3 base block.
    let hdr_pq = edid_13_with_cta(&[0xE6, 0x06, 0x05, 0x01, 100, 96, 10]);
    let parsed = Info::parse_edid(&hdr_pq).expect("HDR PQ EDID");
    assert!(takes_ten_bits(&parsed, &hdr_pq));

    // DisplayID 1.3 Display Parameters reporting 10-bit native color depth.
    let displayid = edid_13_with_displayid_10bit();
    let parsed = Info::parse_edid(&displayid).expect("DisplayID EDID");
    assert!(takes_ten_bits(&parsed, &displayid));
}

#[test]
fn driven_connector_detects_edid_and_vrr_capability_changes() {
    use meridian_kms::{
        Prop, Props,
        drm::control::{from_u32, property},
    };

    let make = |edid: u64, vrr: u64| {
        Props::from(vec![
            Prop {
                name: "EDID".to_owned(),
                handle: from_u32(1).expect("prop handle"),
                value: edid,
                kind: property::ValueType::Blob,
                mutable: false,
            },
            Prop {
                name: "vrr_capable".to_owned(),
                handle: from_u32(2).expect("prop handle"),
                value: vrr,
                kind: property::ValueType::UnsignedRange(0, 1),
                mutable: false,
            },
        ])
    };
    assert!(!connector_edid_or_caps_changed(&make(10, 0), &make(10, 0)));
    assert!(connector_edid_or_caps_changed(&make(10, 0), &make(11, 0)));
    assert!(connector_edid_or_caps_changed(&make(10, 0), &make(10, 1)));
}

fn test_drm_mode(width: u16, height: u16, hz: u32, preferred: bool) -> DrmMode {
    let clock = (u64::from(width) * u64::from(height) * u64::from(hz) / 1000) as u32;
    let raw = drm_ffi::drm_mode_modeinfo {
        clock,
        hdisplay: width,
        hsync_start: width,
        hsync_end: width,
        htotal: width,
        hskew: 0,
        vdisplay: height,
        vsync_start: height,
        vsync_end: height,
        vtotal: height,
        vscan: 0,
        vrefresh: hz,
        flags: 0,
        type_: if preferred {
            ModeTypeFlags::PREFERRED.bits()
        } else {
            0
        },
        name: [0; 32],
    };
    DrmMode::from(raw)
}

#[test]
fn bad_link_selects_fallback_mode_when_configured_mode_was_pruned() {
    let pruned_4k = test_drm_mode(3840, 2160, 144, false);
    let fallback_1080_pref = test_drm_mode(1920, 1080, 60, true);
    let fallback_720 = test_drm_mode(1280, 720, 60, false);

    // Link went BAD and kernel pruned 4K@144: must fall back to preferred mode, force modeset,
    // and rebuild the swapchain.
    let plan = driven_refresh_plan(pruned_4k, &[fallback_720, fallback_1080_pref], true);
    assert_eq!(
        plan,
        DrivenRefreshPlan {
            preferred: Some(fallback_1080_pref),
            fallback_mode: Some(fallback_1080_pref),
            force_modeset: true,
            rebuild_swapchain: true,
        }
    );

    // Link went BAD while configured mode remained available: still forces modeset to retrain
    // link-status to GOOD without replacing the mode or swapchain.
    let kept = driven_refresh_plan(fallback_1080_pref, &[fallback_1080_pref], true);
    assert_eq!(
        kept,
        DrivenRefreshPlan {
            preferred: Some(fallback_1080_pref),
            fallback_mode: None,
            force_modeset: true,
            rebuild_swapchain: false,
        }
    );

    // Unchanged healthy link with configured mode still listed needs no fallback or modeset.
    let steady = driven_refresh_plan(fallback_1080_pref, &[fallback_1080_pref], false);
    assert_eq!(
        steady,
        DrivenRefreshPlan {
            preferred: Some(fallback_1080_pref),
            fallback_mode: None,
            force_modeset: false,
            rebuild_swapchain: false,
        }
    );
}

#[test]
fn replace_modes_prunes_removed_modes_and_keeps_current_mode_coherent() {
    let output = Output::new(
        "DP-1".to_owned(),
        PhysicalProperties {
            size: (600, 340).into(),
            subpixel: Subpixel::Unknown,
            make: "Test".to_owned(),
            model: "Monitor".to_owned(),
            serial_number: String::new(),
        },
    );
    let mode_4k = Mode::from(test_drm_mode(3840, 2160, 144, true));
    let mode_1080 = Mode::from(test_drm_mode(1920, 1080, 60, true));
    output.add_mode(mode_4k);
    output.add_mode(mode_1080);
    output.set_preferred(mode_4k);
    output.change_current_state(Some(mode_4k), None, None, None);

    output.replace_modes(&[mode_1080], Some(mode_1080));
    assert_eq!(output.modes(), vec![mode_1080]);
    assert_eq!(output.preferred_mode(), Some(mode_1080));
    assert_eq!(output.current_mode(), Some(mode_1080));
}

#[test]
fn edid_dropping_or_updating_hdr_retargets_metadata_and_sdr_lut() {
    use std::num::NonZeroU32;

    use meridian_kms::{
        self as kms,
        drm::control::{crtc, property},
    };

    use super::{ColorState, ScreenHdr, apply_edid_hdr, signal};
    use crate::{
        backend::tty::screen::Signal, color::Description, night_light, render::target::Target,
    };

    let crtc = kms::Crtc {
        handle: crtc::Handle::from(NonZeroU32::new(1).expect("non-zero handle")),
        index: 0,
        mode: None,
        framebuffer: None,
        gamma_length: 256,
        props: kms::Props::from(vec![kms::Prop {
            name: "GAMMA_LUT".to_owned(),
            handle: property::Handle::from(NonZeroU32::new(1).expect("non-zero handle")),
            value: 0,
            kind: property::ValueType::Blob,
            mutable: true,
        }]),
    };
    let info = signal::sample_hdr_info();
    let mut hdr = Some(ScreenHdr {
        info,
        peak: None,
        on: true,
        picture: 1.0,
    });
    let mut target = Target::of(Description::hdr(info.black, info.peak, 203.0));
    let mut wanted = Signal {
        colorspace: Some(9),
        metadata: Some(signal::metadata(&info, None)),
        lut: signal::pq_lut(&crtc, (info.black, info.peak), [1.0; 3]),
        ..Signal::default()
    };

    // Updating EDID peak while HDR is active recomputes metadata, target, and PQ LUT.
    let mut updated_info = info;
    updated_info.peak = info.peak + 200.0;
    let (hdr_changed, forget) = apply_edid_hdr(
        &mut ColorState {
            ten_bit: Some(true),
            hdr: &mut hdr,
            target: &mut target,
            wanted: &mut wanted,
            crtc: &crtc,
            gamma: None,
        },
        Some(updated_info),
        true,
        203.0,
        f64::from(night_light::NEUTRAL),
        |on| Some(if on { 9 } else { 0 }),
    );
    assert!(hdr_changed);
    assert!(forget);
    assert_eq!(
        target,
        Target::of(Description::hdr(
            updated_info.black,
            updated_info.peak,
            203.0
        ))
    );
    assert_eq!(wanted.metadata, Some(signal::metadata(&updated_info, None)));

    // Dropping HDR from EDID resets target to SDR, clears HDR signal, and restores warm SDR LUT.
    let (hdr_changed, forget) = apply_edid_hdr(
        &mut ColorState {
            ten_bit: Some(true),
            hdr: &mut hdr,
            target: &mut target,
            wanted: &mut wanted,
            crtc: &crtc,
            gamma: None,
        },
        None,
        true,
        203.0,
        3500.0,
        |on| Some(if on { 9 } else { 0 }),
    );
    assert!(hdr_changed);
    assert!(forget);
    assert!(hdr.is_none());
    assert_eq!(target, Target::SDR);
    assert_eq!(wanted.colorspace, Some(0));
    assert_eq!(wanted.metadata, None);
    assert_eq!(
        wanted.lut,
        Some(signal::ramps_lut(&night_light::ramps(3500.0, 256)))
    );
}

#[test]
fn retiring_screens_complete_on_matching_serial_and_drain_only_replugged_crtc() {
    use meridian_kms::drm::control::{crtc, from_u32};

    use super::{complete_retiring, drain_retiring_matching};

    let crtc_a: crtc::Handle = from_u32(10).expect("crtc a");
    let crtc_b: crtc::Handle = from_u32(20).expect("crtc b");

    let mut retiring = vec![((crtc_a, "DP-1"), 100), ((crtc_b, "HDMI-1"), 200)];

    // An earlier frame failure serial must not prematurely drop a retiring screen.
    assert!(complete_retiring(&mut retiring, crtc_a, 99, |entry| entry.0).is_none());
    assert_eq!(retiring.len(), 2);

    // Matching (crtc, serial) removes and returns the retired screen.
    assert_eq!(
        complete_retiring(&mut retiring, crtc_a, 100, |entry| entry.0),
        Some((crtc_a, "DP-1"))
    );
    assert_eq!(retiring, vec![((crtc_b, "HDMI-1"), 200)]);

    // Rapid replug of crtc_b drains and waits on crtc_b alone, leaving crtc_c untouched.
    let crtc_c: crtc::Handle = from_u32(30).expect("crtc c");
    retiring.push(((crtc_c, "eDP-1"), 300));
    let mut waited = Vec::new();
    drain_retiring_matching(
        &mut retiring,
        |entry| entry.0 == crtc_b,
        |entry| waited.push(entry.1),
    );
    assert_eq!(waited, vec!["HDMI-1"]);
    assert_eq!(retiring, vec![((crtc_c, "eDP-1"), 300)]);
}

#[test]
fn edid_without_serial_leaves_serial_number_empty() {
    use super::physical_properties;

    let missing_edid = physical_properties(None, Some((600, 340)), Subpixel::Unknown);
    assert_eq!(missing_edid.make, "Unknown");
    assert_eq!(missing_edid.model, "Unknown");
    assert!(
        missing_edid.serial_number.is_empty(),
        "missing EDID must leave serial_number empty, got {:?}",
        missing_edid.serial_number
    );

    let edid = edid_14_with_depth(2);
    let parsed = Info::parse_edid(&edid).expect("valid EDID");
    assert!(parsed.serial().is_none());
    let from_edid = physical_properties(Some(&parsed), Some((600, 340)), Subpixel::Unknown);
    assert!(
        from_edid.serial_number.is_empty(),
        "EDID without serial must leave serial_number empty, got {:?}",
        from_edid.serial_number
    );
}
