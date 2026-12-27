use std::num::NonZeroU32;

use meridian_kms::{
    self as kms,
    drm::control::{crtc, property},
};

use super::{
    ColorState, FallbackScreen, adopt_hdr_signal, clear_ten_bit_and_hdr, connect_ten_bit_bpc_range,
    listed_mode, reapply_color_state, set_hdr_signal, shade_signal, switch_hdr_state,
    with_ten_bit_bpc,
};
use crate::{
    backend::{
        signal,
        tty::screen::{ScreenHdr, Signal},
    },
    color::Description,
    night_light,
    outputs::Mode,
    render::target::Target,
};

fn prop(handle: u32, name: &str, value: u64, kind: property::ValueType) -> kms::Prop {
    kms::Prop {
        name: name.to_owned(),
        handle: property::Handle::from(NonZeroU32::new(handle).expect("non-zero handle")),
        value,
        kind,
        mutable: true,
    }
}

fn crtc_with_lut() -> kms::Crtc {
    kms::Crtc {
        handle: crtc::Handle::from(NonZeroU32::new(1).expect("non-zero handle")),
        index: 0,
        mode: None,
        framebuffer: None,
        gamma_length: 256,
        props: kms::Props::from(vec![
            prop(1, "GAMMA_LUT", 0, property::ValueType::Blob),
            prop(
                2,
                "GAMMA_LUT_SIZE",
                256,
                property::ValueType::UnsignedRange(0, 256),
            ),
        ]),
    }
}

#[test]
fn set_ten_bit_updates_max_bpc_before_swapchain_test_and_rolls_back_on_error() {
    let mut wanted = Some(8_u64);
    let mut observed_during_test = None;
    let failed: Result<(), &str> = with_ten_bit_bpc(
        &mut wanted,
        |bpc| bpc,
        Some((6, 12)),
        true,
        |bpc| {
            observed_during_test = *bpc;
            Err("swapchain refused")
        },
    );
    assert!(failed.is_err());
    assert_eq!(observed_during_test, Some(12));
    assert_eq!(wanted, Some(8));

    let succeeded: Result<(), &str> = with_ten_bit_bpc(
        &mut wanted,
        |bpc| bpc,
        Some((6, 12)),
        true,
        |bpc| {
            observed_during_test = *bpc;
            Ok(())
        },
    );
    assert!(succeeded.is_ok());
    assert_eq!(observed_during_test, Some(12));
    assert_eq!(wanted, Some(12));

    let eight_bit: Result<(), &str> = with_ten_bit_bpc(
        &mut wanted,
        |bpc| bpc,
        Some((10, 12)),
        false,
        |bpc| {
            observed_during_test = *bpc;
            Ok(())
        },
    );
    assert!(eight_bit.is_ok());
    assert_eq!(observed_during_test, Some(10));
    assert_eq!(wanted, Some(10));
}

#[test]
fn listed_mode_rejects_unlisted_modes() {
    let wanted = Mode {
        size: (1920, 1080).into(),
        refresh: 60_000,
    };
    assert!(listed_mode(&[], "DP-1", wanted).is_err());
}

#[test]
fn connect_ten_bit_bpc_range_bumps_only_when_below_ten_and_link_supports_ten() {
    let below_ten = kms::Props::from(vec![prop(
        1,
        "max bpc",
        8,
        property::ValueType::UnsignedRange(8, 16),
    )]);
    assert_eq!(connect_ten_bit_bpc_range(&below_ten), Some((8, 16)));

    let already_ten = kms::Props::from(vec![prop(
        1,
        "max bpc",
        10,
        property::ValueType::UnsignedRange(8, 16),
    )]);
    assert_eq!(connect_ten_bit_bpc_range(&already_ten), None);

    let already_sixteen = kms::Props::from(vec![prop(
        1,
        "max bpc",
        16,
        property::ValueType::UnsignedRange(8, 16),
    )]);
    assert_eq!(connect_ten_bit_bpc_range(&already_sixteen), None);

    let capped_at_eight = kms::Props::from(vec![prop(
        1,
        "max bpc",
        8,
        property::ValueType::UnsignedRange(8, 8),
    )]);
    assert_eq!(connect_ten_bit_bpc_range(&capped_at_eight), None);

    assert_eq!(connect_ten_bit_bpc_range(&kms::Props::default()), None);
}

#[test]
fn adopt_clears_stale_hdr_signal_when_connector_resets_to_sdr() {
    let info = signal::sample_hdr_info();
    let mut hdr = Some(ScreenHdr {
        info,
        peak: None,
        on: true,
        picture: 1.0,
    });
    let mut wanted = Signal {
        colorspace: Some(9),
        metadata: Some(signal::metadata(&info, None)),
        ..Signal::default()
    };

    adopt_hdr_signal(false, Some(true), hdr.as_mut(), &mut wanted, |on| {
        Some(if on { 9 } else { 0 })
    });

    assert!(!hdr.as_ref().expect("hdr kept").on);
    assert_eq!(wanted.colorspace, Some(0));
    assert_eq!(wanted.metadata, None);

    // Fresh SDR connect without prior HDR signal leaves colorspace untouched.
    let mut fresh_wanted = Signal::default();
    adopt_hdr_signal(false, Some(true), hdr.as_mut(), &mut fresh_wanted, |on| {
        Some(if on { 9 } else { 0 })
    });
    assert_eq!(fresh_wanted.colorspace, None);
    assert_eq!(fresh_wanted.metadata, None);
}

#[test]
fn fallback_to_eight_bit_or_software_clears_hdr_signal_bpc_and_pq_lut() {
    let info = signal::sample_hdr_info();
    let crtc = crtc_with_lut();
    let mut ten_bit = Some(true);
    let mut hdr = Some(ScreenHdr {
        info,
        peak: None,
        on: true,
        picture: 1.0,
    });
    let mut target = Target::of(Description::hdr(info.black, info.peak, 203.0));
    let pq = signal::pq_lut(&crtc, (info.black, info.peak), [1.0; 3]).expect("PQ LUT");
    let mut wanted = Signal {
        colorspace: Some(9),
        metadata: Some(signal::metadata(&info, None)),
        max_bpc: Some(16),
        lut: Some(pq.clone()),
        ..Signal::default()
    };

    let changed = clear_ten_bit_and_hdr(
        &mut FallbackScreen {
            ten_bit: &mut ten_bit,
            hdr: &mut hdr,
            target: &mut target,
            wanted: &mut wanted,
            max_bpc_range: Some((8, 16)),
            crtc: &crtc,
            gamma: None,
        },
        f64::from(night_light::NEUTRAL),
        |on| Some(if on { 9 } else { 0 }),
    );

    assert!(changed);
    assert_eq!(ten_bit, None);
    assert!(hdr.is_none());
    assert_eq!(target, Target::SDR);
    assert_eq!(wanted.colorspace, Some(0));
    assert_eq!(wanted.metadata, None);
    assert_eq!(wanted.max_bpc, Some(8));
    assert_eq!(wanted.lut, None);

    // Warm night light replaces the PQ LUT with warm SDR ramps instead of leaving PQ active.
    let mut ten_bit_warm = Some(true);
    let mut hdr_warm = Some(ScreenHdr {
        info,
        peak: None,
        on: true,
        picture: 1.0,
    });
    let mut target_warm = Target::of(Description::hdr(info.black, info.peak, 203.0));
    let mut wanted_warm = Signal {
        colorspace: Some(9),
        metadata: Some(signal::metadata(&info, None)),
        lut: Some(pq),
        ..Signal::default()
    };
    assert!(clear_ten_bit_and_hdr(
        &mut FallbackScreen {
            ten_bit: &mut ten_bit_warm,
            hdr: &mut hdr_warm,
            target: &mut target_warm,
            wanted: &mut wanted_warm,
            max_bpc_range: None,
            crtc: &crtc,
            gamma: None,
        },
        3500.0,
        |on| Some(if on { 9 } else { 0 }),
    ));
    assert_eq!(
        wanted_warm.lut,
        Some(signal::ramps_lut(&night_light::ramps(3500.0, 256)))
    );
    assert_eq!(wanted_warm.max_bpc, None);
}

#[test]
fn set_hdr_tests_modeset_and_rolls_back_on_rejection() {
    let info = signal::sample_hdr_info();
    let crtc = crtc_with_lut();
    let mut pair = (
        Some(ScreenHdr {
            info,
            peak: None,
            on: false,
            picture: 1.0,
        }),
        Signal::default(),
    );
    let mut tested = false;
    let rejected = switch_hdr_state(
        "DP-1",
        &mut pair,
        true,
        |(hdr, wanted)| (hdr, wanted),
        |(hdr, wanted)| {
            set_hdr_signal(hdr.as_ref(), wanted, |on| Some(if on { 9 } else { 0 }));
            shade_signal(
                &crtc,
                hdr.as_ref(),
                None,
                wanted,
                f64::from(night_light::NEUTRAL),
            )
        },
        |(hdr, wanted)| {
            tested = true;
            assert!(hdr.as_ref().expect("hdr present").on);
            assert_eq!(wanted.colorspace, Some(9));
            assert!(wanted.metadata.is_some());
            assert!(wanted.lut.is_some());
            false
        },
    );
    assert!(tested);
    assert!(rejected.is_err());
    assert!(!pair.0.as_ref().expect("hdr kept").on);
    assert_eq!(pair.1, Signal::default());

    let accepted = switch_hdr_state(
        "DP-1",
        &mut pair,
        true,
        |(hdr, wanted)| (hdr, wanted),
        |(hdr, wanted)| {
            set_hdr_signal(hdr.as_ref(), wanted, |on| Some(if on { 9 } else { 0 }));
            shade_signal(
                &crtc,
                hdr.as_ref(),
                None,
                wanted,
                f64::from(night_light::NEUTRAL),
            )
        },
        |_| true,
    );
    assert!(accepted.is_ok());
    assert!(pair.0.as_ref().expect("hdr kept").on);
    assert_eq!(pair.1.colorspace, Some(9));
    assert!(pair.1.metadata.is_some());
    assert!(pair.1.lut.is_some());
}

#[test]
fn reapply_preserves_active_hdr_when_connector_lost_metadata_on_resume() {
    let info = signal::sample_hdr_info();
    let crtc = crtc_with_lut();
    let mut hdr = Some(ScreenHdr {
        info,
        peak: None,
        on: true,
        picture: 1.0,
    });
    let mut target = Target::SDR;
    let mut wanted = Signal::default();

    let target_changed = reapply_color_state(
        &mut ColorState {
            ten_bit: Some(true),
            hdr: &mut hdr,
            target: &mut target,
            wanted: &mut wanted,
            crtc: &crtc,
            gamma: None,
        },
        false,
        203.0,
        f64::from(night_light::NEUTRAL),
        |on| Some(if on { 9 } else { 0 }),
    );

    assert!(target_changed);
    assert!(hdr.as_ref().expect("hdr kept").on);
    assert_eq!(wanted.colorspace, Some(9));
    assert!(wanted.metadata.is_some());
    assert!(wanted.lut.is_some());
    assert_ne!(target, Target::SDR);

    // Without 10-bit capability, reapply drops HDR back to SDR and clears metadata.
    let target_changed = reapply_color_state(
        &mut ColorState {
            ten_bit: Some(false),
            hdr: &mut hdr,
            target: &mut target,
            wanted: &mut wanted,
            crtc: &crtc,
            gamma: None,
        },
        false,
        203.0,
        f64::from(night_light::NEUTRAL),
        |on| Some(if on { 9 } else { 0 }),
    );
    assert!(target_changed);
    assert!(!hdr.as_ref().expect("hdr kept").on);
    assert_eq!(wanted.colorspace, Some(0));
    assert_eq!(wanted.metadata, None);
    assert_eq!(wanted.lut, None);
    assert_eq!(target, Target::SDR);
}
