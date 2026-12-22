use super::super::*;
use super::{close, draw_converted_fp16, ext_linear_description, read_fp16_4x4, white_stays_white};

#[test]
fn a_surface_in_the_outputs_own_space_is_left_alone() {
    assert_eq!(Conversion::between(&OUTPUT, &OUTPUT), None);
}

#[test]
fn named_primaries_are_valid_and_degenerate_primaries_are_rejected() {
    for named in NamedPrimaries::ALL {
        assert!(named.primaries().is_valid(), "{named:?}");
    }
    assert!(
        !Primaries {
            red: (0.64, 0.0),
            ..SRGB
        }
        .is_valid()
    );
    assert!(
        !Primaries {
            red: (0.2, 0.2),
            green: (0.3, 0.3),
            blue: (0.4, 0.4),
            white: D65,
        }
        .is_valid()
    );
    assert!(
        !Primaries {
            white: (0.9, 0.05),
            ..SRGB
        }
        .is_valid()
    );
    assert!(
        !Primaries {
            red: (f64::NAN, 0.33),
            ..SRGB
        }
        .is_valid()
    );
}

#[test]
fn bt2020_green_is_out_of_srgb_and_white_stays_white() {
    let matrix = rgb_to_rgb(&NamedPrimaries::Bt2020.primaries(), &SRGB);
    let green = matrix * DVec3::Y;
    assert!(
        close(green.x, -0.5876) && close(green.y, 1.1329),
        "{green:?}"
    );
    assert!(white_stays_white(matrix));
}

#[test]
fn a_different_white_is_adapted_to() {
    let matrix = rgb_to_rgb(&NamedPrimaries::DciP3.primaries(), &SRGB);
    assert!(white_stays_white(matrix));
}

#[test]
fn matrices_reach_the_shader_column_by_column() {
    let from = Description {
        primaries: NamedPrimaries::Bt2020.primaries(),
        ..OUTPUT
    };
    let conversion = Conversion::between(&from, &OUTPUT).unwrap();
    let matrix = rgb_to_rgb(&from.primaries, &SRGB);
    assert!(close(f64::from(conversion.matrix[1]), matrix.x_axis.y));
    assert!(close(f64::from(conversion.matrix[3]), matrix.y_axis.x));
}

#[test]
fn colr_sector_center_produces_finite_color() {
    use drm_fourcc::DrmFourcc;
    use meridian_vulkan::Standard;

    use crate::gpu::programs::colr_fill;

    let mut gpu = crate::gpu::testing::Gpu::any().expect("a GPU");
    let clips = crate::gpu::texture(&mut gpu.renderer, "sector-clips", (4, 4)).expect("clips");
    let target = crate::gpu::texture_of(
        &mut gpu.renderer,
        "sector-target",
        DrmFourcc::Abgr16161616f,
        (4, 4),
    )
    .expect("FP16 target");

    let mut colors = [[0.0; 4]; 32];
    colors[0] = [1.0, 0.0, 0.0, 1.0];
    colors[1] = [0.0, 0.0, 1.0, 1.0];
    let mut offsets = [[0.0; 4]; 8];
    offsets[0] = [0.0, 1.0, 0.0, 0.0];
    let params = colr_fill::Params {
        area: [4.0, 4.0],
        origin: [0.0, 0.0],
        clipped: [4.0, 4.0],
        clip_count: 0.0,
        kind: 3.0,
        extend: 0.0,
        across: [1.0, 0.0, 0.0, 0.0],
        down: [0.0, 1.0, 0.0, 0.0],
        geometry: [2.5, 2.5, 0.0, 360.0],
        stop_count: 2.0,
        offsets,
        colors,
        ..colr_fill::Params::default()
    };
    let standard = Standard {
        matrix: [[0.5, 0.0], [0.0, 0.5], [-1.0, -1.0]],
        tex_matrix: [[0.25, 0.0], [0.0, 0.25], [0.0, 0.0]],
        alpha: 1.0,
        ..Standard::default()
    };
    let mut draw = gpu.renderer.frame(&target, (4, 4)).expect("draw frame");
    draw.effect(
        &colr_fill::SHADER,
        &params,
        Some(&clips),
        standard,
        &[[0.0, 0.0, 4.0, 4.0]],
        false,
    )
    .expect("colr_fill draw");
    draw.finish().expect("draw finish");

    let pixels = read_fp16_4x4(&mut gpu.renderer, &target);
    let center = pixels[2 * 4 + 2];
    assert!(
        center.iter().all(|channel| channel.is_finite()),
        "non-finite sector center pixel: {center:?}"
    );
    assert!(
        (center[0] - 1.0).abs() < 0.02 && (center[3] - 1.0).abs() < 0.02,
        "unexpected sector center pixel: {center:?}"
    );
}

fn linear_rgb(encoded: [f32; 4]) -> DVec3 {
    DVec3::new(
        f64::from(encoded[0]).powf(2.2),
        f64::from(encoded[1]).powf(2.2),
        f64::from(encoded[2]).powf(2.2),
    )
}

fn srgb_luma(linear: DVec3) -> f64 {
    linear.dot(DVec3::new(0.2126, 0.7152, 0.0722))
}

#[test]
fn out_of_gamut_colors_preserve_hue_and_luminance_while_in_gamut_sdr_stays_exact() {
    let mut gpu = crate::gpu::testing::Gpu::any().expect("a GPU");
    let srgb_piecewise = Description {
        transfer: TransferFunction::Srgb,
        ..OUTPUT
    };
    let sdr_conv = Conversion::between(&srgb_piecewise, &OUTPUT).expect("sRGB to OUTPUT");
    for sample in [
        [0.0, 0.0, 0.0, 1.0],
        [0.25, 0.5, 0.75, 1.0],
        [1.0, 0.0, 0.0, 1.0],
        [0.0, 1.0, 0.0, 1.0],
    ] {
        let applied = sdr_conv.apply(sample);
        let linear = linear_rgb(applied);
        for (ch, s) in [linear.x, linear.y, linear.z].into_iter().zip(sample) {
            let expected = meridian_accent::srgb_to_linear(f64::from(s));
            assert!(
                (ch - expected).abs() < 1e-4,
                "in-gamut SDR {sample:?} drifted: got {linear:?}"
            );
        }
    }

    let bt2020 = Description {
        primaries: NamedPrimaries::Bt2020.primaries(),
        named: Some(NamedPrimaries::Bt2020),
        ..OUTPUT
    };
    let p3 = Description {
        primaries: NamedPrimaries::DisplayP3.primaries(),
        named: Some(NamedPrimaries::DisplayP3),
        ..OUTPUT
    };
    let bt2020_to_sdr = Conversion::between(&bt2020, &OUTPUT).expect("BT.2020 to SDR");
    let p3_to_sdr = Conversion::between(&p3, &OUTPUT).expect("Display P3 to SDR");

    let bt2020_green = linear_rgb(bt2020_to_sdr.apply([0.0, 1.0, 0.0, 1.0]));
    assert!(
        (srgb_luma(bt2020_green) - 0.6780).abs() < 0.01 && bt2020_green.z > 0.2,
        "BT.2020 green hard-clipped instead of hue-preserving gamut map: {bt2020_green:?}"
    );

    let bt2020_red = linear_rgb(bt2020_to_sdr.apply([1.0, 0.0, 0.0, 1.0]));
    let raw_red = rgb_to_rgb(&bt2020.primaries, &SRGB) * DVec3::X;
    let expected_ratio = (raw_red.x - raw_red.y) / (raw_red.z - raw_red.y);
    let mapped_ratio = (bt2020_red.x - bt2020_red.y) / (bt2020_red.z - bt2020_red.y);
    assert!(
        (srgb_luma(bt2020_red) - 0.2627).abs() < 0.01
            && (mapped_ratio - expected_ratio).abs() < 0.5,
        "BT.2020 red shifted luminance or hue: {bt2020_red:?}, ratio {mapped_ratio} vs {expected_ratio}"
    );

    let p3_green = linear_rgb(p3_to_sdr.apply([0.0, 1.0, 0.0, 1.0]));
    let raw_p3_green = rgb_to_rgb(&p3.primaries, &SRGB) * DVec3::Y;
    assert!(
        (srgb_luma(p3_green) - srgb_luma(raw_p3_green)).abs() < 0.01 && p3_green.z > 0.08,
        "Display P3 green hard-clipped: {p3_green:?}"
    );

    let bt2020_blue = linear_rgb(bt2020_to_sdr.apply([0.0, 0.0, 1.0, 1.0]));
    assert!(
        (srgb_luma(bt2020_blue) - 0.0593).abs() < 0.01,
        "BT.2020 blue shifted luminance: {bt2020_blue:?}"
    );

    for (conv, sample) in [
        (bt2020_to_sdr, [0.0, 1.0, 0.0, 1.0]),
        (bt2020_to_sdr, [1.0, 0.0, 0.0, 1.0]),
        (p3_to_sdr, [0.0, 1.0, 0.0, 1.0]),
    ] {
        let cpu = conv.apply(sample);
        let shader = draw_converted_fp16(&mut gpu, conv, sample)[0];
        for ch in 0..3 {
            assert!(
                (shader[ch] - cpu[ch]).abs() < 0.015,
                "shader {shader:?} != cpu {cpu:?} for {sample:?}"
            );
        }
    }
}

#[test]
fn power_transfer_mirrors_negative_values_and_ext_linear_preserves_wide_gamut() {
    let mut gpu = crate::gpu::testing::Gpu::any().expect("a GPU");
    let hdr_display = Description::hdr(0.0, 1000.0, 203.0);
    let power_src = Description {
        transfer: TransferFunction::Power(2.2),
        ..OUTPUT
    };
    let power_conv = Conversion::between(&power_src, &hdr_display).expect("Power to HDR");
    let clamped_zero = power_conv.apply([0.0, 1.0, 0.0, 1.0]);
    let mirrored_neg = power_conv.apply([-0.5, 1.0, 0.0, 1.0]);
    assert!(
        mirrored_neg[0] + 0.05 < clamped_zero[0],
        "Power must mirror negative values instead of clamping: neg={mirrored_neg:?}, zero={clamped_zero:?}"
    );
    let shader_neg = draw_converted_fp16(&mut gpu, power_conv, [-0.5, 1.0, 0.0, 1.0])[0];
    for ch in 0..3 {
        assert!(
            (shader_neg[ch] - mirrored_neg[ch]).abs() < 0.015,
            "Power shader {shader_neg:?} != cpu {mirrored_neg:?}"
        );
    }

    let scrgb = ext_linear_description(TransferFunction::ExtLinear.default_luminances(), None);
    let scrgb_conv = Conversion::between(&scrgb, &hdr_display).expect("scRGB to HDR");
    let green = rgb_to_rgb(&NamedPrimaries::Bt2020.primaries(), &SRGB) * DVec3::Y;
    let bt2020_green_in_srgb = [green.x as f32, green.y as f32, green.z as f32, 1.0];
    let mapped = scrgb_conv.apply(bt2020_green_in_srgb);
    let expected_g = (203.0_f64 / 1000.0).powf(1.0 / 2.2) as f32;
    assert!(
        mapped[0] < 0.02 && mapped[2] < 0.02 && (mapped[1] - expected_g).abs() < 0.02,
        "scRGB wide-gamut green clipped before matrix: {mapped:?}"
    );
}

#[test]
fn output_luma_follows_output_primaries_regardless_of_peak() {
    let mut gpu = crate::gpu::testing::Gpu::any().expect("a GPU");
    let scrgb = ext_linear_description(TransferFunction::ExtLinear.default_luminances(), None);
    let low_peak_bt2020 = Description::hdr(0.0, 80.0, 80.0);
    let high_peak_srgb = Description {
        luminances: Luminances::new(0.2, 200.0, 80.0),
        ..OUTPUT
    };
    let p3_sdr = Description {
        primaries: NamedPrimaries::DisplayP3.primaries(),
        named: Some(NamedPrimaries::DisplayP3),
        ..OUTPUT
    };

    let bt2020_conv = Conversion::between(&scrgb, &low_peak_bt2020).expect("scRGB to BT.2020");
    let srgb_conv = Conversion::between(&scrgb, &high_peak_srgb).expect("scRGB to bright sRGB");
    let p3_conv = Conversion::between(&scrgb, &p3_sdr).expect("scRGB to P3");
    assert!(
        close(f64::from(bt2020_conv.output_luma[0]), 0.2627)
            && close(f64::from(bt2020_conv.output_luma[1]), 0.6780),
        "low-peak BT.2020 must use BT.2020 luma: {:?}",
        bt2020_conv.output_luma
    );
    assert!(
        close(f64::from(srgb_conv.output_luma[0]), 0.2126)
            && close(f64::from(srgb_conv.output_luma[1]), 0.7152),
        "high-peak sRGB must use sRGB luma: {:?}",
        srgb_conv.output_luma
    );
    assert!(
        close(f64::from(p3_conv.output_luma[0]), 0.2290)
            && close(f64::from(p3_conv.output_luma[1]), 0.6917),
        "Display P3 must use P3 luma: {:?}",
        p3_conv.output_luma
    );

    let sample = [1.0, -0.15, 0.0, 1.0];
    let raw =
        DMat3::from_cols_array(&bt2020_conv.matrix.map(f64::from)) * DVec3::new(1.0, -0.15, 0.0);
    let mapped = bt2020_conv.apply(sample);
    let mapped_luma = linear_rgb(mapped).dot(BT2020_LUMA);
    assert!(
        (mapped_luma - raw.dot(BT2020_LUMA)).abs() < 0.005,
        "low-peak BT.2020 gamut map shifted luminance: {mapped_luma} vs {}",
        raw.dot(BT2020_LUMA)
    );
    let shader = draw_converted_fp16(&mut gpu, bt2020_conv, sample)[0];
    for ch in 0..3 {
        assert!(
            (shader[ch] - mapped[ch]).abs() < 0.015,
            "shader {shader:?} != cpu {mapped:?}"
        );
    }
}

fn read_8bit_reds(gpu: &mut crate::gpu::testing::Gpu, tex: &meridian_vulkan::Texture) -> Vec<u8> {
    use crate::geometry::{Rectangle, Size};
    let (w, h) = tex.size();
    crate::gpu::testing::read(
        &mut gpu.renderer,
        tex,
        Rectangle::from_size(Size::from((w.cast_signed(), h.cast_signed()))),
    )
    .expect("8-bit readback")
    .pixels
    .as_chunks::<4>()
    .0
    .iter()
    .map(|px| px[0])
    .collect()
}

fn dither_standard_16x16() -> meridian_vulkan::Standard {
    meridian_vulkan::Standard {
        matrix: [[1.0 / 8.0, 0.0], [0.0, 1.0 / 8.0], [-1.0, -1.0]],
        tex_matrix: [[1.0 / 16.0, 0.0], [0.0, 1.0 / 16.0], [0.0, 0.0]],
        alpha: 1.0,
        ..meridian_vulkan::Standard::default()
    }
}

#[test]
fn converted_texture_dithers_on_8bit_target() {
    use drm_fourcc::DrmFourcc;
    use glam::Mat3;

    use crate::gpu::programs::rounded_texture_converted;

    let mut gpu = crate::gpu::testing::Gpu::any().expect("a GPU");
    let source = crate::gpu::texture_of(
        &mut gpu.renderer,
        "dither-src",
        DrmFourcc::Abgr16161616f,
        (16, 16),
    )
    .expect("FP16 source");
    let target = crate::gpu::texture_of(
        &mut gpu.renderer,
        "dither-dst",
        DrmFourcc::Abgr8888,
        (16, 16),
    )
    .expect("8-bit target");
    let standard = dither_standard_16x16();
    let rects = [[0.0, 0.0, 16.0, 16.0]];

    let mut fill = gpu.renderer.frame(&source, (16, 16)).expect("fill");
    fill.solid(standard.matrix, &rects, [0.5, 0.5, 0.5, 1.0], false);
    fill.finish().expect("fill finish");

    let srgb_src = Description {
        transfer: TransferFunction::Srgb,
        ..OUTPUT
    };
    let conv = Conversion::between(&srgb_src, &OUTPUT).expect("sRGB to OUTPUT");
    let params = rounded_texture_converted::Params {
        to_shape: Mat3::IDENTITY.to_cols_array_2d(),
        shape_size: [-1.0, -1.0],
        radii: [0.0; 4],
        fade: [0.0; 4],
        tf: conv.transfer.0,
        tf_power: conv.transfer.1,
        source_lum: conv.source,
        output_lum: conv.output,
        output_luma: conv.output_luma,
        to_output: conv.to_output(),
    };
    let mut draw = gpu.renderer.frame(&target, (16, 16)).expect("conv draw");
    draw.effect(
        &rounded_texture_converted::SHADER,
        &params,
        Some(&source),
        standard,
        &rects,
        false,
    )
    .expect("conv effect");
    draw.finish().expect("conv finish");

    let reds = read_8bit_reds(&mut gpu, &target);
    assert_eq!(
        (*reds.iter().min().unwrap(), *reds.iter().max().unwrap()),
        (126, 127),
        "converted 8-bit draw must dither across adjacent codes: {reds:?}"
    );
}

#[test]
fn gradient_rounded_rect_dithers_while_solid_stays_uniform() {
    use drm_fourcc::DrmFourcc;

    use crate::gpu::programs::rounded_rect;

    let mut gpu = crate::gpu::testing::Gpu::any().expect("a GPU");
    let target = crate::gpu::texture_of(
        &mut gpu.renderer,
        "rect-dither-dst",
        DrmFourcc::Abgr8888,
        (16, 16),
    )
    .expect("8-bit target");
    let standard = dither_standard_16x16();
    let rects = [[0.0, 0.0, 16.0, 16.0]];

    let grad_params = rounded_rect::Params {
        color: [100.45 / 255.0, 100.45 / 255.0, 100.45 / 255.0, 1.0],
        bottom: [100.55 / 255.0, 100.55 / 255.0, 100.55 / 255.0, 1.0],
        direction: [0.0, 1.0],
        shape_size: [16.0, 16.0],
        ..rounded_rect::Params::default()
    };
    let mut draw = gpu.renderer.frame(&target, (16, 16)).expect("grad draw");
    draw.effect(
        &rounded_rect::SHADER,
        &grad_params,
        None,
        standard,
        &rects,
        false,
    )
    .expect("grad effect");
    draw.finish().expect("grad finish");
    let mid_row = &read_8bit_reds(&mut gpu, &target)[8 * 16..9 * 16];
    assert_eq!(
        (
            *mid_row.iter().min().unwrap(),
            *mid_row.iter().max().unwrap()
        ),
        (100, 101),
        "gradient rounded_rect must dither along a constant-Y row: {mid_row:?}"
    );

    let solid_params = rounded_rect::Params {
        bottom: grad_params.color,
        ..grad_params
    };
    let mut draw = gpu.renderer.frame(&target, (16, 16)).expect("solid draw");
    draw.effect(
        &rounded_rect::SHADER,
        &solid_params,
        None,
        standard,
        &rects,
        false,
    )
    .expect("solid effect");
    draw.finish().expect("solid finish");
    let solid_reds = read_8bit_reds(&mut gpu, &target);
    assert_eq!(
        solid_reds.iter().min(),
        solid_reds.iter().max(),
        "flat rounded_rect must stay uniform without dither noise: {solid_reds:?}"
    );
}
