use super::*;

#[test]
fn a_display_in_hdr_is_told_as_pq_with_its_peak_as_target() {
    let target = Target::of(Description::hdr(0.013, 427.0, 203.0));
    let told = told_as(&target, None);
    assert_eq!(
        told.transfer,
        ProtocolTransfer::Standard(TransferFunction::St2084Pq)
    );
    assert_eq!(told.named, Some(NamedPrimaries::Bt2020));
    assert!((told.luminances.reference - 203.0).abs() < 1e-9);
    assert_eq!(told.target_luminance, Some((0.013, 427.0)));
    assert_eq!(told.effective_peak(), Some(427.0));
    // Drawn in the space it is told as, a surface is not tone mapped:
    // 400 cd/m² shows as 400.
    let conversion = told.conversion_to(&target).expect("PQ is converted");
    let encoded = super::super::pq_encoded(400.0 / 10_000.0) as f32;
    let shown = conversion.apply([encoded, encoded, encoded, 1.0])[0];
    let light = 0.013 + (427.0 - 0.013) * f64::from(shown).powf(2.2);
    assert!((light - 400.0).abs() < 2.0, "{light}");
}

#[test]
fn the_same_description_keeps_its_identity_and_sdr_has_its_own() {
    let mut told = VecDeque::new();
    let hdr = Target::of(Description::hdr(0.0, 600.0, 203.0));
    let first = identify(&mut told, &hdr, None).1;
    assert_eq!(identify(&mut told, &hdr, None).1, first);
    assert_ne!(first, OUTPUT_IDENTITY);
    assert_eq!(identify(&mut told, &Target::SDR, None).1, OUTPUT_IDENTITY);
    for peak in 0..40 {
        identify(
            &mut told,
            &Target::of(Description::hdr(0.0, f64::from(peak) + 300.0, 203.0)),
            None,
        );
    }
    assert_eq!(told.len(), TOLD_KEPT);
}

#[test]
fn the_oldest_told_description_is_evicted_first() {
    let mut told = VecDeque::new();
    let target = |peak: u32| Target::of(Description::hdr(0.0, f64::from(peak) + 300.0, 203.0));
    let ids: Vec<u64> = (0..=TOLD_KEPT)
        .map(|peak| identify(&mut told, &target(peak as u32), None).1)
        .collect();
    assert_eq!(told.len(), TOLD_KEPT);
    for (offset, &expected) in ids[1..].iter().enumerate() {
        assert_eq!(
            identify(&mut told, &target((offset + 1) as u32), None).1,
            expected
        );
    }
    assert_ne!(identify(&mut told, &target(0), None).1, ids[0]);
}

#[test]
fn edid_primaries_become_target_primaries_and_fall_back_when_absent_or_invalid() {
    let p3 = NamedPrimaries::DisplayP3.primaries();
    let hdr = Target::of(Description::hdr(0.013, 427.0, 203.0));

    let with_edid = told_as(&hdr, Some(p3));
    assert_eq!(with_edid.primaries, NamedPrimaries::Bt2020.primaries());
    assert_eq!(with_edid.named, Some(NamedPrimaries::Bt2020));
    assert_eq!(with_edid.target_primaries, Some(p3));

    let without_edid = told_as(&hdr, None);
    assert_eq!(without_edid.target_primaries, None);

    let invalid = Primaries {
        red: (0.7, 0.7),
        ..p3
    };
    assert_eq!(told_as(&hdr, Some(invalid)).target_primaries, None);

    let mut told = VecDeque::new();
    let sdr_edid_id = identify(&mut told, &Target::SDR, Some(p3)).1;
    assert_ne!(sdr_edid_id, OUTPUT_IDENTITY);
    assert_eq!(told_as(&Target::SDR, Some(p3)).target_primaries, Some(p3));
}

#[test]
fn windows_scrgb_maps_eighty_and_reference_white_and_extended_highlights() {
    let scrgb = ColorDescription::windows_scrgb();
    let hdr = Target::of(Description::hdr(0.013, 427.0, 203.0));
    let conversion = scrgb.conversion_to(&hdr).expect("scRGB converts to HDR");

    let eighty = conversion.apply([1.0, 1.0, 1.0, 1.0])[0];
    let eighty_nits = 0.013 + (427.0 - 0.013) * f64::from(eighty).powf(2.2);
    assert!(
        (eighty_nits - 80.0).abs() < 2.0,
        "80 nit check: {eighty_nits}"
    );

    let white = conversion.apply([2.5375, 2.5375, 2.5375, 1.0])[0];
    let white_nits = 0.013 + (427.0 - 0.013) * f64::from(white).powf(2.2);
    assert!(
        (white_nits - 203.0).abs() < 2.0,
        "203 nit reference white check: {white_nits}"
    );

    let mid = conversion.apply([5.0, 5.0, 5.0, 1.0])[0];
    let peak = conversion.apply([125.0, 125.0, 125.0, 1.0])[0];
    assert!(mid < peak && peak <= 1.0, "mid={mid}, peak={peak}");
}

#[test]
fn params_preserve_mastering_metadata_and_reject_invalid_mastering_primaries() {
    let p3 = NamedPrimaries::DisplayP3.primaries();
    let params = Params {
        transfer: Some(ProtocolTransfer::Standard(TransferFunction::St2084Pq)),
        primaries: Some((
            NamedPrimaries::Bt2020.primaries(),
            Some(NamedPrimaries::Bt2020),
        )),
        luminances: None,
        mastering_primaries: Some(p3),
        mastering_luminance: Some((0.005, 1000.0)),
        max_cll: Some(800),
        max_fall: Some(300),
    };
    let built = params.build_description().expect("valid mastering params");
    assert_eq!(built.target_primaries, Some(p3));
    assert_eq!(built.target_luminance, Some((0.005, 1000.0)));
    assert_eq!(built.max_cll, Some(800));
    assert_eq!(built.max_fall, Some(300));
    assert_eq!(built.effective_peak(), Some(800.0));

    for named in NamedPrimaries::ALL {
        assert!(valid_mastering_primaries(&named.primaries()), "{named:?}");
    }
    for bad in [
        Primaries {
            red: (-0.1, 0.33),
            ..p3
        },
        Primaries {
            red: (0.7, 0.6),
            ..p3
        },
        Primaries {
            red: (0.2, 0.2),
            green: (0.3, 0.3),
            blue: (0.4, 0.4),
            white: p3.white,
        },
        Primaries {
            white: (0.9, 0.05),
            ..p3
        },
    ] {
        assert!(!valid_mastering_primaries(&bad), "accepted {bad:?}");
        let invalid = Params {
            mastering_primaries: Some(bad),
            ..params
        };
        assert!(invalid.build_description().is_err());
    }
}

#[test]
fn hlg_description_uses_bt2100_defaults_and_converts_reference_white() {
    let params = Params {
        transfer: Some(ProtocolTransfer::Hlg),
        primaries: Some((
            NamedPrimaries::Bt2020.primaries(),
            Some(NamedPrimaries::Bt2020),
        )),
        ..Params::default()
    };
    let built = params.build_description().expect("valid HLG params");
    assert_eq!(built.transfer, ProtocolTransfer::Hlg);
    assert_eq!(built.luminances, HLG_DEFAULT_LUMINANCES);

    let hdr = Target::of(Description::hdr(0.013, 427.0, 203.0));
    let conversion = built.conversion_to(&hdr).expect("HLG converts to HDR");
    let ref_white = conversion.apply([0.75, 0.75, 0.75, 1.0])[0];
    let nits = 0.013 + (427.0 - 0.013) * f64::from(ref_white).powf(2.2);
    assert!(
        (nits - 203.0).abs() < 4.0,
        "HLG 75% signal must map near 203 cd/m² reference white, got {nits}"
    );
    let peak = conversion.apply([1.0, 1.0, 1.0, 1.0])[0];
    assert!(
        peak > ref_white && peak <= 1.0,
        "ref={ref_white}, peak={peak}"
    );
}

#[test]
fn zero_max_cll_and_max_fall_are_treated_as_unspecified_in_v1() {
    let params = |max_cll, max_fall| Params {
        mastering_luminance: Some((0.0, 1000.0)),
        max_cll,
        max_fall,
        ..Params::default()
    };
    assert!(light_levels_fit(&params(Some(0), Some(0)), 1));
    assert!(light_levels_fit(&params(Some(0), Some(400)), 1));
    assert!(light_levels_fit(&params(Some(1000), Some(0)), 1));
    assert!(!light_levels_fit(&params(Some(400), Some(500)), 1));
    assert!(!light_levels_fit(&params(Some(1200), Some(400)), 1));
    assert!(light_levels_fit(&params(Some(1200), Some(400)), 2));
}
