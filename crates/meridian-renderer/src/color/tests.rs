mod gamut;
mod hdr;

use super::*;

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-3
}

fn white_stays_white(matrix: DMat3) -> bool {
    (matrix * DVec3::ONE)
        .to_array()
        .iter()
        .all(|&channel| close(channel, 1.0))
}

fn read_fp16_4x4(
    renderer: &mut meridian_vulkan::Renderer,
    texture: &meridian_vulkan::Texture,
) -> Vec<[f32; 4]> {
    renderer
        .read_halves(
            texture,
            meridian_vulkan::Region {
                x: 0,
                y: 0,
                width: 4,
                height: 4,
            },
        )
        .expect("readback")
        .halves()
        .expect("half floats")
}

fn draw_converted_fp16(
    gpu: &mut crate::gpu::testing::Gpu,
    conversion: Conversion,
    color: [f32; 4],
) -> Vec<[f32; 4]> {
    use drm_fourcc::DrmFourcc;
    use glam::Mat3;
    use meridian_vulkan::Standard;

    use crate::gpu::programs::rounded_texture_converted;

    let source_tex = crate::gpu::texture_of(
        &mut gpu.renderer,
        "converted-source",
        DrmFourcc::Abgr16161616f,
        (4, 4),
    )
    .expect("FP16 source texture");
    let target_tex = crate::gpu::texture_of(
        &mut gpu.renderer,
        "converted-target",
        DrmFourcc::Abgr16161616f,
        (4, 4),
    )
    .expect("FP16 target texture");

    let to_clip = [[0.5, 0.0], [0.0, 0.5], [-1.0, -1.0]];
    let rects = [[0.0, 0.0, 4.0, 4.0]];
    let mut fill = gpu.renderer.frame(&source_tex, (4, 4)).expect("fill frame");
    fill.solid(to_clip, &rects, color, false);
    fill.finish().expect("fill finish");

    let params = rounded_texture_converted::Params {
        to_shape: Mat3::IDENTITY.to_cols_array_2d(),
        shape_size: [-1.0, -1.0],
        radii: [0.0; 4],
        fade: [0.0; 4],
        tf: conversion.transfer.0,
        tf_power: conversion.transfer.1,
        source_lum: conversion.source,
        output_lum: conversion.output,
        output_luma: conversion.output_luma,
        to_output: conversion.to_output(),
    };
    let standard = Standard {
        matrix: to_clip,
        tex_matrix: [[0.25, 0.0], [0.0, 0.25], [0.0, 0.0]],
        alpha: 1.0,
        ..Standard::default()
    };
    let mut draw = gpu.renderer.frame(&target_tex, (4, 4)).expect("draw frame");
    draw.effect(
        &rounded_texture_converted::SHADER,
        &params,
        Some(&source_tex),
        standard,
        &rects,
        false,
    )
    .expect("converted draw");
    draw.finish().expect("draw finish");

    read_fp16_4x4(&mut gpu.renderer, &target_tex)
}

fn ext_linear_description(luminances: Luminances, peak: Option<f64>) -> Description {
    Description {
        transfer: TransferFunction::ExtLinear,
        primaries: SRGB,
        named: Some(NamedPrimaries::Srgb),
        luminances,
        peak,
    }
}
