use super::super::*;
use super::{placed, renderer};
use meridian_vulkan::{Region, Renderer};

fn sample_clear_lens(
    renderer: &mut Renderer,
    ground: [u8; 4],
    stripe: [u8; 4],
    contrast: Contrast,
    shader: &'static meridian_vulkan::Shader,
) -> ([u8; 4], [u8; 4], [u8; 4], [u8; 4]) {
    const WIDTH: u32 = 96;
    const HEIGHT: u32 = 48;
    let mut bytes = Vec::with_capacity((WIDTH * HEIGHT * 4) as usize);
    for y in 0..HEIGHT {
        let color = if (HEIGHT / 2 - 4..HEIGHT / 2 + 4).contains(&y) {
            stripe
        } else {
            ground
        };
        for _ in 0..WIDTH {
            bytes.extend_from_slice(&color);
        }
    }
    let behind = renderer
        .import_memory(
            &bytes,
            u32::from_le_bytes(*b"AB24"),
            (WIDTH, HEIGHT),
            WIDTH as usize * 4,
            false,
        )
        .expect("lens backdrop uploads");
    let shown = crate::gpu::texture(
        renderer,
        "clear_lens",
        (WIDTH.cast_signed(), HEIGHT.cast_signed()),
    )
    .expect("target");
    let size = (f64::from(WIDTH), f64::from(HEIGHT));
    let shape = Placed {
        rect: Rectangle::new((0.0, 0.0).into(), size.into()),
        radii: [f64::from(HEIGHT) * 0.5; 4],
        opacity: 1.0,
        fade: 0.0,
        scale: 1.0,
        at_edge: [false; 4],
    };
    let (bezel, bend) = shape.bevel(0.5);
    let params = glass::Params {
        bezel: bezel as f32,
        bend: bend as f32,
        scale: 1.0,
        rimmed: 1.0,
        lens: 1.0,
        refraction: 0.5,
        ..pane_params(
            size.into(),
            (0.0, 0.0),
            size,
            (shape.radii, 0.0),
            contrast,
            0.0,
            1.0,
        )
    };
    crate::scene::pass(renderer, shader, &params, Some(&behind), &shown).expect("lens draws");
    let mut at = |x: u32, y: u32| -> [u8; 4] {
        let px = renderer
            .read(
                &shown,
                Region {
                    x,
                    y,
                    width: 1,
                    height: 1,
                },
            )
            .and_then(|r| r.rgba())
            .expect("reads");
        [px[0], px[1], px[2], px[3]]
    };
    (
        at(WIDTH / 2, HEIGHT / 2),
        at(WIDTH / 2, 0),
        at(WIDTH / 2, 1),
        at(WIDTH / 2, 14),
    )
}

#[test]
fn clear_optical_lens_preserves_sharp_content_and_draws_rim_in_light_and_dark() {
    let mut renderer = renderer();
    let light_ground = [242u8, 244, 248, 255];
    let dark_ground = [28u8, 30, 36, 255];
    let accent_stripe = [20u8, 122, 216, 255];

    let (light_center, light_outer_top, _, light_ground_inside) = sample_clear_lens(
        &mut renderer,
        light_ground,
        accent_stripe,
        Contrast::Light,
        &glass::SHADER,
    );
    for ch in 0..3 {
        assert!(
            light_center[ch].abs_diff(accent_stripe[ch]) <= 2,
            "light clear lens clouded interior stripe: got {light_center:?}, expected {accent_stripe:?}"
        );
    }
    assert!(
        light_outer_top[1] < light_ground_inside[1],
        "light clear lens outer edge should separate against bright ground: outer={light_outer_top:?}, ground={light_ground_inside:?}"
    );
    let (light_inside_center, _, _, _) = sample_clear_lens(
        &mut renderer,
        light_ground,
        accent_stripe,
        Contrast::Light,
        &glass_inside::SHADER,
    );
    assert_eq!(light_inside_center, accent_stripe);

    let (dark_center, dark_top, dark_rim_inner, dark_ground_inside) = sample_clear_lens(
        &mut renderer,
        dark_ground,
        accent_stripe,
        Contrast::Dark,
        &glass::SHADER,
    );
    for ch in 0..3 {
        assert!(
            dark_center[ch].abs_diff(accent_stripe[ch]) <= 2,
            "dark clear lens darkened interior stripe: got {dark_center:?}, expected {accent_stripe:?}"
        );
    }
    assert!(
        dark_top[1].max(dark_rim_inner[1]) > dark_ground_inside[1] + 15,
        "dark clear lens top rim should catch specular light: top={dark_top:?}, inner={dark_rim_inner:?}, ground={dark_ground_inside:?}"
    );
    let (dark_inside_center, _, _, _) = sample_clear_lens(
        &mut renderer,
        dark_ground,
        accent_stripe,
        Contrast::Dark,
        &glass_inside::SHADER,
    );
    assert_eq!(dark_inside_center, accent_stripe);
}

#[test]
fn clear_optical_lens_refracts_and_disperses_along_the_curved_bevel() {
    const RAMP: u32 = 128;
    let mut renderer = renderer();
    let ramp_bytes: Vec<u8> = (0..RAMP)
        .flat_map(|_| {
            (0..RAMP).flat_map(|x| {
                let v = (x * 2).min(255) as u8;
                [v, v, v, 255]
            })
        })
        .collect();
    let ramp = renderer
        .import_memory(
            &ramp_bytes,
            u32::from_le_bytes(*b"AB24"),
            (RAMP, RAMP),
            RAMP as usize * 4,
            false,
        )
        .expect("ramp uploads");
    let shown = crate::gpu::texture(
        &mut renderer,
        "lens_ramp",
        (RAMP.cast_signed(), RAMP.cast_signed()),
    )
    .expect("target");
    let size = f64::from(RAMP);
    let (bezel, bend) = placed(size, 0.0, 1.0).bevel(0.8);
    let params = glass::Params {
        bezel: bezel as f32,
        bend: bend as f32,
        rimmed: 0.0,
        lens: 1.0,
        ..pane_params(
            (size, size).into(),
            (0.0, 0.0),
            (size, size),
            ([32.0; 4], 0.0),
            Contrast::Clear,
            0.0,
            1.0,
        )
    };
    crate::scene::pass(&mut renderer, &glass::SHADER, &params, Some(&ramp), &shown)
        .expect("lens ramp draws");
    let row = renderer
        .read(
            &shown,
            Region {
                x: 0,
                y: RAMP / 2,
                width: 68,
                height: 1,
            },
        )
        .and_then(|r| r.rgba())
        .expect("reads");
    let px = |x: usize| &row[x * 4..x * 4 + 4];
    assert!(
        px(1)[1] > px(15)[1],
        "clear lens bevel should refract interior brightness to lip: x1={:?}, x15={:?}",
        px(1),
        px(15)
    );
    assert_eq!(px(1)[0], px(1)[2]);
    assert_eq!(px(30)[0], px(30)[2]);
    let corner = renderer
        .read(
            &shown,
            Region {
                x: 11,
                y: 11,
                width: 1,
                height: 1,
            },
        )
        .and_then(|r| r.rgba())
        .expect("reads corner");
    assert!(
        corner[2] > corner[0],
        "clear lens curved corner should show subtle normal dispersion (blue > red): corner={corner:?}"
    );
    assert!(
        px(30)[1] > 62,
        "clear lens interior should magnify toward center: x30={:?}",
        px(30)
    );
    assert!(
        px(64)[1].abs_diff(128) <= 2,
        "clear lens center stays anchored: x64={:?}",
        px(64)
    );
}

#[test]
fn clear_lens_uses_unified_linear_glint_without_hardcoded_black_stroke() {
    const WIDTH: u32 = 64;
    const HEIGHT: u32 = 32;
    let mut renderer = renderer();
    let behind = renderer
        .import_memory(
            &[80u8, 80, 80, 255].repeat((WIDTH * HEIGHT) as usize),
            u32::from_le_bytes(*b"AB24"),
            (WIDTH, HEIGHT),
            WIDTH as usize * 4,
            false,
        )
        .expect("backdrop uploads");
    let shown = crate::gpu::texture(
        &mut renderer,
        "lens_rim",
        (WIDTH.cast_signed(), HEIGHT.cast_signed()),
    )
    .expect("target");
    let size = (f64::from(WIDTH), f64::from(HEIGHT));
    let shape = Placed {
        rect: Rectangle::new((0.0, 0.0).into(), size.into()),
        radii: [f64::from(HEIGHT) * 0.5; 4],
        opacity: 1.0,
        fade: 0.0,
        scale: 1.0,
        at_edge: [false; 4],
    };
    let (bezel, bend) = shape.bevel(0.5);
    let params = glass::Params {
        bezel: bezel as f32,
        bend: bend as f32,
        scale: 1.0,
        rimmed: 1.0,
        lens: 1.0,
        refraction: 0.5,
        ..pane_params(
            size.into(),
            (0.0, 0.0),
            size,
            (shape.radii, 0.0),
            Contrast::Clear,
            0.5,
            1.0,
        )
    };
    crate::scene::pass(
        &mut renderer,
        &glass::SHADER,
        &params,
        Some(&behind),
        &shown,
    )
    .expect("lens draws");
    let col = renderer
        .read(
            &shown,
            Region {
                x: WIDTH / 2,
                y: 0,
                width: 1,
                height: HEIGHT,
            },
        )
        .and_then(|r| r.rgba())
        .expect("reads");
    let luma = |y: usize| col[y * 4 + 1];
    let outer = luma(0);
    let mid = luma(HEIGHT as usize / 2);
    assert!(
        outer > mid + 15,
        "clear lens outer edge should catch smooth linear glint without a hardcoded black stroke: outer={outer}, mid={mid}"
    );
}

#[test]
fn hdr_lens_rim_preserves_headroom_without_seam_at_band_edge() {
    const WIDTH: u32 = 128;
    const HEIGHT: u32 = 64;
    let mut renderer = renderer();
    // Linear 0.64 (~2.56x above SDR white 0.25) gamma-2.2 encoded as 0.64^(1/2.2) ~= 0.8165 -> f16 0x3a88.
    let encoded_hdr: u16 = 0x3a88;
    let hdr_texel: Vec<u8> = [encoded_hdr, encoded_hdr, encoded_hdr, 0x3c00]
        .iter()
        .flat_map(|h| h.to_le_bytes())
        .collect();
    let behind = renderer
        .import_memory(
            &hdr_texel.repeat((WIDTH * HEIGHT) as usize),
            u32::from_le_bytes(*b"AB4H"),
            (WIDTH, HEIGHT),
            WIDTH as usize * 8,
            false,
        )
        .expect("hdr lens backdrop uploads");
    let shown = crate::gpu::texture_of(
        &mut renderer,
        "hdr_lens_rim",
        drm_fourcc::DrmFourcc::Abgr16161616f,
        (WIDTH.cast_signed(), HEIGHT.cast_signed()),
    )
    .expect("fp16 target");
    let size = (f64::from(WIDTH), f64::from(HEIGHT));
    let shape = Placed {
        rect: Rectangle::new((0.0, 0.0).into(), size.into()),
        radii: [f64::from(HEIGHT) * 0.5; 4],
        opacity: 1.0,
        fade: 0.0,
        scale: 1.0,
        at_edge: [false; 4],
    };
    let (bezel, bend) = shape.bevel(0.5);
    let params = glass::Params {
        bezel: bezel as f32,
        bend: bend as f32,
        scale: 1.0,
        rimmed: 1.0,
        lens: 1.0,
        refraction: 0.5,
        ..pane_params_in(
            size.into(),
            (0.0, 0.0),
            size,
            (shape.radii, 0.0),
            Contrast::Clear,
            0.5,
            0.25,
            true,
        )
    };
    crate::scene::pass(
        &mut renderer,
        &glass::SHADER,
        &params,
        Some(&behind),
        &shown,
    )
    .expect("hdr lens draws");
    let col = renderer
        .read_halves(
            &shown,
            Region {
                x: WIDTH / 2,
                y: 0,
                width: 1,
                height: HEIGHT,
            },
        )
        .and_then(|r| r.halves())
        .expect("reads fp16 lens column");
    let rim_edge = (f64::from(HEIGHT) * 0.18).min(bezel).max(5.0).floor() as usize;
    let inside_rim = col[rim_edge.saturating_sub(1)][1];
    let outside_rim = col[rim_edge + 1][1];
    let center = col[HEIGHT as usize / 2][1];
    assert!(
        center > 0.78,
        "HDR center must retain above-SDR-white brightness, got {center}"
    );
    assert!(
        inside_rim >= outside_rim - 0.03 && (inside_rim - outside_rim).abs() < 0.06,
        "HDR lens rim must meet interior smoothly without darkening cliff at y={rim_edge}: inside={inside_rim}, outside={outside_rim}, center={center}"
    );
}
