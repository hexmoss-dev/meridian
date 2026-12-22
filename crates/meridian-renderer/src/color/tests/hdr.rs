use super::super::*;
use super::{close, draw_converted_fp16, ext_linear_description};

#[test]
fn highlights_keep_their_steps_on_a_dim_hdr_display() {
    // A 427 cd/m² display, SDR white at 203, content up to 10000.
    let (peak, white) = (427.0, 203.0 / 427.0);
    let brightest = 10_000.0 / 203.0 * white;
    let shown = |nits: f64| eased(DVec3::splat(nits / peak), brightest, white).x * peak;
    let steps = [300.0, 400.0, 600.0, 1000.0, 10_000.0].map(shown);
    assert!(close(steps[0], 300.0), "{steps:?}");
    assert!(
        steps.windows(2).all(|pair| pair[1] - pair[0] > 10.0),
        "{steps:?}"
    );
    assert!(close(steps[4], peak), "{steps:?}");
}

#[test]
fn without_room_above_reference_white_light_is_cut_at_the_peak() {
    let shown = eased(DVec3::new(2.0, 1.0, 0.5), 10.0, 1.0);
    assert!(close(shown.x, 1.0) && close(shown.y, 0.5), "{shown:?}");
}

fn pq_conversion() -> Conversion {
    let source = Description {
        transfer: TransferFunction::St2084Pq,
        primaries: NamedPrimaries::Bt2020.primaries(),
        named: Some(NamedPrimaries::Bt2020),
        luminances: TransferFunction::St2084Pq.default_luminances(),
        peak: Some(10_000.0),
    };
    Conversion::between(&source, &OUTPUT).expect("PQ conversion")
}

#[test]
fn pq_clamps_out_of_range_inputs() {
    assert!(close(pq(0.0), 0.0));
    assert!(close(pq(1.0), 1.0));
    for encoded in [1.9922_f64, 2.0, 100.0] {
        let light = pq(encoded);
        assert!(
            light.is_finite() && close(light, 1.0),
            "pq({encoded}) = {light}"
        );
    }
    let conversion = pq_conversion();
    let converted = conversion.apply([1.0, 1.0, 1.0, 0.5]);
    assert!(
        converted.iter().all(|channel| channel.is_finite()),
        "non-finite converted PQ color: {converted:?}"
    );
    assert!(close(f64::from(converted[0]), 0.5), "{converted:?}");
}

#[test]
fn pq_shader_clamps_out_of_range_fp16_texels() {
    let mut gpu = crate::gpu::testing::Gpu::any().expect("a GPU");
    let conversion = pq_conversion();
    for pixel in draw_converted_fp16(&mut gpu, conversion, [1.0, 1.0, 1.0, 0.5]) {
        assert!(
            pixel.iter().all(|channel| channel.is_finite()),
            "non-finite PQ shader pixel: {pixel:?}"
        );
        assert!(
            (pixel[0] - 0.5).abs() < 0.02,
            "expected clamped white at half alpha, got {pixel:?}"
        );
    }
}

#[test]
fn ext_linear_hdr_highlights_tone_map_instead_of_hard_clipping() {
    let hdr_display = Description::hdr(0.013, 427.0, 203.0);
    let default_scrgb =
        ext_linear_description(TransferFunction::ExtLinear.default_luminances(), None);
    let conversion = Conversion::between(&default_scrgb, &hdr_display).expect("scRGB to HDR");
    let white_shown = conversion.apply([1.0, 1.0, 1.0, 1.0])[0];
    let white_nits = 0.013 + (427.0 - 0.013) * f64::from(white_shown).powf(2.2);
    assert!((white_nits - 203.0).abs() < 2.0, "SDR white: {white_nits}");
    let mid = conversion.apply([5.0, 5.0, 5.0, 1.0])[0];
    let bright = conversion.apply([12.5, 12.5, 12.5, 1.0])[0];
    assert!(
        mid < bright && bright <= 1.0,
        "default scRGB highlights must separate: mid={mid}, bright={bright}"
    );
    assert!(
        bright - mid > 0.01,
        "default scRGB highlight separation too small: mid={mid}, bright={bright}"
    );

    let peaked_scrgb = ext_linear_description(
        TransferFunction::ExtLinear.default_luminances(),
        Some(1000.0),
    );
    let peaked = Conversion::between(&peaked_scrgb, &hdr_display).expect("peaked scRGB");
    let mid_peaked = peaked.apply([5.0, 5.0, 5.0, 1.0])[0];
    let top_peaked = peaked.apply([12.5, 12.5, 12.5, 1.0])[0];
    assert!(
        mid_peaked < top_peaked && top_peaked <= 1.0 && top_peaked - mid_peaked > 0.01,
        "peaked scRGB highlights must separate: mid={mid_peaked}, top={top_peaked}"
    );

    let custom_volume = ext_linear_description(Luminances::new(0.0, 1000.0, 203.0), None);
    let custom = Conversion::between(&custom_volume, &hdr_display).expect("custom scRGB");
    let custom_white = custom.apply([0.203, 0.203, 0.203, 1.0])[0];
    let custom_white_nits = 0.013 + (427.0 - 0.013) * f64::from(custom_white).powf(2.2);
    assert!(
        (custom_white_nits - 203.0).abs() < 2.0,
        "custom volume white: {custom_white_nits}"
    );
    let custom_mid = custom.apply([0.6, 0.6, 0.6, 1.0])[0];
    let custom_top = custom.apply([1.0, 1.0, 1.0, 1.0])[0];
    assert!(
        custom_mid < custom_top && custom_top - custom_mid > 0.01,
        "custom volume highlights must separate: mid={custom_mid}, top={custom_top}"
    );

    let to_sdr = Conversion::between(&default_scrgb, &OUTPUT).expect("scRGB to SDR");
    let clipped = to_sdr.apply([4.0, 2.0, 0.4, 1.0]);
    let linear = [clipped[0], clipped[1], clipped[2]].map(|c| f64::from(c).powf(2.2));
    assert!(
        close(linear[0], 1.0) && close(linear[1], 0.5) && close(linear[2], 0.1),
        "SDR tone-mapping must preserve scRGB hue: {linear:?}"
    );
}

#[test]
fn ext_linear_shader_tone_maps_fp16_highlights() {
    let mut gpu = crate::gpu::testing::Gpu::any().expect("a GPU");
    let hdr_display = Description::hdr(0.013, 427.0, 203.0);
    let scrgb = ext_linear_description(
        TransferFunction::ExtLinear.default_luminances(),
        Some(1000.0),
    );
    let conversion = Conversion::between(&scrgb, &hdr_display).expect("scRGB to HDR");

    let mid_expected = conversion.apply([5.0, 5.0, 5.0, 1.0])[0];
    let top_expected = conversion.apply([12.5, 12.5, 12.5, 1.0])[0];
    let mid_pixel = draw_converted_fp16(&mut gpu, conversion, [5.0, 5.0, 5.0, 1.0])[0];
    let top_pixel = draw_converted_fp16(&mut gpu, conversion, [12.5, 12.5, 12.5, 1.0])[0];

    assert!(
        (mid_pixel[0] - mid_expected).abs() < 0.02,
        "shader mid highlight {mid_pixel:?} != cpu {mid_expected}"
    );
    assert!(
        (top_pixel[0] - top_expected).abs() < 0.02,
        "shader top highlight {top_pixel:?} != cpu {top_expected}"
    );
    assert!(
        top_pixel[0] - mid_pixel[0] > 0.01,
        "shader highlights hard-clipped: mid={mid_pixel:?}, top={top_pixel:?}"
    );
}

fn hlg_test_conversion(luminances: Luminances, to: &Description) -> Conversion {
    Conversion {
        transfer: (13.0, luminances.max as f32),
        source: [
            luminances.min as f32,
            luminances.max as f32,
            luminances.reference as f32,
        ],
        matrix: rgb_to_rgb(&NamedPrimaries::Bt2020.primaries(), &to.primaries)
            .as_mat3()
            .to_cols_array(),
        output: [
            to.luminances.min as f32,
            to.luminances.max as f32,
            to.luminances.reference as f32,
        ],
        output_luma: luma_weights(&to.primaries),
    }
}

#[test]
fn hlg_code_decodes_bt2100_reference_white_highlights_and_matches_gpu() {
    let mut gpu = crate::gpu::testing::Gpu::any().expect("a GPU");
    let hdr_display = Description::hdr(0.013, 427.0, 203.0);
    let default_hlg = Luminances::new(0.005, 1000.0, 203.0);
    let hdr_conv = hlg_test_conversion(default_hlg, &hdr_display);

    let black = hdr_conv.apply([0.0, 0.0, 0.0, 1.0]);
    assert!(black[0].is_finite() && black[0].abs() < 1e-4, "{black:?}");

    let low_peak = hlg_test_conversion(Luminances::new(0.005, 200.0, 80.0), &hdr_display);
    let low_black = low_peak.apply([0.0, 0.0, 0.0, 1.0]);
    assert!(
        low_black.iter().all(|c| c.is_finite()) && low_black[0].abs() < 1e-4,
        "low-peak HLG black produced non-finite value: {low_black:?}"
    );

    let ref_white = hdr_conv.apply([0.75, 0.75, 0.75, 1.0])[0];
    let ref_nits = 0.013 + (427.0 - 0.013) * f64::from(ref_white).powf(2.2);
    assert!(
        (ref_nits - 203.0).abs() < 2.0,
        "HLG 75% signal should map to 203 cd/m2, got {ref_nits}"
    );

    let mid = hdr_conv.apply([0.85, 0.85, 0.85, 1.0])[0];
    let top = hdr_conv.apply([1.0, 1.0, 1.0, 1.0])[0];
    assert!(
        mid < top && top <= 1.0 && top - mid > 0.01,
        "HLG highlights must separate: mid={mid}, top={top}"
    );

    let output_sdr = hlg_test_conversion(default_hlg, &OUTPUT);
    let sdr_white = output_sdr.apply([0.75, 0.75, 0.75, 1.0])[0];
    assert!(
        (sdr_white - 1.0).abs() < 0.02,
        "HLG 75% on SDR should reach white, got {sdr_white}"
    );

    for sample in [
        [0.0, 0.0, 0.0, 1.0],
        [0.75, 0.75, 0.75, 1.0],
        [0.9, 0.9, 0.9, 1.0],
        [1.0, 1.0, 1.0, 1.0],
        [1.5, -0.25, 0.75, 0.5],
    ] {
        let cpu = hdr_conv.apply(sample);
        let shader = draw_converted_fp16(&mut gpu, hdr_conv, sample)[0];
        assert!(
            cpu.iter().all(|c| c.is_finite()) && shader.iter().all(|c| c.is_finite()),
            "non-finite HLG output for {sample:?}: cpu={cpu:?}, shader={shader:?}"
        );
        for ch in 0..3 {
            assert!(
                (shader[ch] - cpu[ch]).abs() < 0.02,
                "HLG shader {shader:?} != cpu {cpu:?} for {sample:?}"
            );
        }
    }
}

#[test]
fn between_hlg_uses_default_and_custom_peaks() {
    let hdr_display = Description::hdr(0.013, 427.0, 203.0);
    let conv = Conversion::between_hlg(
        &NamedPrimaries::Bt2020.primaries(),
        &HLG_DEFAULT_LUMINANCES,
        Some(600.0),
        &hdr_display,
    );
    assert_eq!(conv.transfer, (13.0, 1000.0));
    assert_eq!(conv.source, [0.005, 600.0, 203.0]);
}
