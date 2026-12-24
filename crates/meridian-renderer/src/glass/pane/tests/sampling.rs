use super::super::*;
use super::renderer;
use meridian_vulkan::{Region, Renderer};

fn through_dark_glass(renderer: &mut Renderer, light: u16) -> [u8; 4] {
    const SIZE: u32 = 8;
    let texel: Vec<u8> = [light, light, light, 0x3c00]
        .iter()
        .flat_map(|half| half.to_le_bytes())
        .collect();
    let bytes = texel.repeat((SIZE * SIZE) as usize);
    let behind = renderer
        .import_memory(
            &bytes,
            u32::from_le_bytes(*b"AB4H"),
            (SIZE, SIZE),
            SIZE as usize * 8,
            false,
        )
        .expect("the light uploads");
    let shown = crate::gpu::texture(renderer, "glass", (8, 8)).expect("a target");
    let size = f64::from(SIZE);
    let params = pane_params(
        (size, size).into(),
        (0.0, 0.0),
        (size, size),
        ([0.0; 4], 0.0),
        Contrast::Dark,
        0.0,
        0.25,
    );
    crate::scene::pass(renderer, &glass::SHADER, &params, Some(&behind), &shown)
        .expect("the glass draws");
    let region = Region {
        x: 4,
        y: 4,
        width: 1,
        height: 1,
    };
    let pixel = renderer
        .read(&shown, region)
        .and_then(|readback| readback.rgba())
        .expect("the glass reads back");
    [pixel[0], pixel[1], pixel[2], pixel[3]]
}

#[test]
fn dark_glass_over_black_keeps_a_smoky_charcoal_floor() {
    const SIZE: u32 = 16;
    let mut renderer = renderer();
    let bytes = [0u8, 0, 0, 255].repeat((SIZE * SIZE) as usize);
    let behind = renderer
        .import_memory(
            &bytes,
            u32::from_le_bytes(*b"AB24"),
            (SIZE, SIZE),
            SIZE as usize * 4,
            false,
        )
        .expect("black uploads");
    let size = f64::from(SIZE);
    let mut sample = |clarity: f32| -> u8 {
        let shown = crate::gpu::texture(&mut renderer, "dark_floor", (16, 16)).expect("target");
        let params = pane_params(
            (size, size).into(),
            (0.0, 0.0),
            (size, size),
            ([0.0; 4], 0.0),
            Contrast::Dark,
            clarity,
            1.0,
        );
        crate::scene::pass(
            &mut renderer,
            &glass::SHADER,
            &params,
            Some(&behind),
            &shown,
        )
        .expect("draws");
        renderer
            .read(
                &shown,
                Region {
                    x: SIZE / 2,
                    y: SIZE / 2,
                    width: 1,
                    height: 1,
                },
            )
            .and_then(|r| r.rgba())
            .expect("reads")[0]
    };
    let frosted = sample(0.0);
    let clear = sample(1.0);
    assert!(
        (4..=18).contains(&frosted),
        "frosted dark glass over black should stay deep obsidian: got {frosted}"
    );
    assert!(
        clear <= 8 && clear < frosted,
        "clear dark glass over black should stay deeper than frosted: got {clear} vs {frosted}"
    );
}

fn sample_glass(
    renderer: &mut Renderer,
    rgba: [u8; 4],
    contrast: Contrast,
    clarity: f32,
) -> [u8; 4] {
    const SIZE: u32 = 16;
    let size = f64::from(SIZE);
    let bytes = rgba.repeat((SIZE * SIZE) as usize);
    let behind = renderer
        .import_memory(
            &bytes,
            u32::from_le_bytes(*b"AB24"),
            (SIZE, SIZE),
            SIZE as usize * 4,
            false,
        )
        .expect("backdrop uploads");
    let shown = crate::gpu::texture(renderer, "glass_sample", (16, 16)).expect("target");
    let params = pane_params(
        (size, size).into(),
        (0.0, 0.0),
        (size, size),
        ([0.0; 4], 0.0),
        contrast,
        clarity,
        1.0,
    );
    crate::scene::pass(renderer, &glass::SHADER, &params, Some(&behind), &shown).expect("draws");
    let px = renderer
        .read(
            &shown,
            Region {
                x: SIZE / 2,
                y: SIZE / 2,
                width: 1,
                height: 1,
            },
        )
        .and_then(|r| r.rgba())
        .expect("reads");
    [px[0], px[1], px[2], px[3]]
}

#[test]
fn opposite_polarity_backdrops_stay_clean_smoked_and_pearly_frosted() {
    let mut renderer = renderer();
    // Pure white under dark glass stays smoked & WCAG AA at 0%-50% clarity
    // and opens smoothly toward clear crystal at 75%-100%.
    let white_dark_frosted = sample_glass(&mut renderer, [255, 255, 255, 255], Contrast::Dark, 0.0);
    let white_dark_default = sample_glass(&mut renderer, [255, 255, 255, 255], Contrast::Dark, 0.5);
    let white_dark_three_quarter =
        sample_glass(&mut renderer, [255, 255, 255, 255], Contrast::Dark, 0.75);
    let white_dark_clear = sample_glass(&mut renderer, [255, 255, 255, 255], Contrast::Dark, 1.0);
    assert!(
        white_dark_frosted[0] <= 86
            && (108..=118).contains(&white_dark_default[0])
            && (186..=204).contains(&white_dark_clear[0])
            && white_dark_frosted[0] < white_dark_default[0]
            && white_dark_default[0] < white_dark_three_quarter[0]
            && white_dark_three_quarter[0] < white_dark_clear[0],
        "white under dark glass should scale smoothly from frosted to crystal: {white_dark_frosted:?} {white_dark_default:?} {white_dark_three_quarter:?} {white_dark_clear:?}"
    );
    // Warm cream under frosted dark glass stays clean without muddying or
    // exceeding readable contrast.
    let warm_dark = sample_glass(&mut renderer, [252, 236, 196, 255], Contrast::Dark, 0.0);
    assert!(
        warm_dark[0] <= 104 && warm_dark[0].abs_diff(warm_dark[2]) <= 40,
        "warm cream under dark glass should stay clean smoked: {warm_dark:?}"
    );
    // Black under light glass lifts into luminous pearl frost at 0%-50%
    // clarity and opens cleanly toward translucent crystal at 75%-100%.
    let black_light_frosted = sample_glass(&mut renderer, [0, 0, 0, 255], Contrast::Light, 0.0);
    let black_light_default = sample_glass(&mut renderer, [0, 0, 0, 255], Contrast::Light, 0.5);
    let black_light_three_quarter =
        sample_glass(&mut renderer, [0, 0, 0, 255], Contrast::Light, 0.75);
    let black_light_clear = sample_glass(&mut renderer, [0, 0, 0, 255], Contrast::Light, 1.0);
    assert!(
        (196..=214).contains(&black_light_frosted[0]),
        "frosted light glass over black should read luminous frost: {black_light_frosted:?}"
    );
    assert!(
        (126..=142).contains(&black_light_default[0])
            && black_light_default[0] < black_light_frosted[0],
        "balanced light glass over black should read airy translucent: {black_light_default:?} vs {black_light_frosted:?}"
    );
    assert!(
        (56..=72).contains(&black_light_clear[0])
            && black_light_clear[0] < black_light_three_quarter[0]
            && black_light_three_quarter[0] < black_light_default[0],
        "clear light glass over black should open monotonically into crystal: {black_light_clear:?} < {black_light_three_quarter:?} < {black_light_default:?}"
    );
    // Vivid purple (sRGB #6c28c8 -> linear [38, 4, 150]) and sky blue
    // (sRGB #4fa3f7 -> linear [19, 95, 238]) preserve rich chroma through
    // dark glass and glow brightly through crystal dark glass at 100%.
    let purple_dark = sample_glass(&mut renderer, [38, 4, 150, 255], Contrast::Dark, 0.5);
    assert!(
        purple_dark[2] > purple_dark[1].saturating_add(130)
            && purple_dark[0] > purple_dark[1].saturating_add(60),
        "vivid purple under dark glass must stay vibrant violet: {purple_dark:?}"
    );
    let sky_dark = sample_glass(&mut renderer, [19, 95, 238, 255], Contrast::Dark, 1.0);
    assert!(
        sky_dark[2] > 220 && sky_dark[1] > 140 && sky_dark[2] > sky_dark[0].saturating_add(140),
        "clear dark glass over blue sky must glow luminous azure: {sky_dark:?}"
    );
}

#[test]
fn light_glass_stays_monotonic_across_backdrop_luminances() {
    let mut renderer = renderer();
    let levels = [0.0f32, 0.15, 0.30, 0.42, 0.50, 0.65, 0.80, 1.0];
    let cases = [(0.0f32, 196u8, 232u8), (0.5, 128, 218), (1.0, 56, 210)];
    for (clarity, min_floor, max_bright) in cases {
        let samples: Vec<(f32, [u8; 4])> = levels
            .iter()
            .map(|&el| {
                let v = (el.powf(2.2) * 255.0).round() as u8;
                (
                    el,
                    sample_glass(&mut renderer, [v, v, v, 255], Contrast::Light, clarity),
                )
            })
            .collect();
        let black_floor = samples[0].1;
        assert!(
            black_floor[1] >= min_floor,
            "clarity {clarity}: black floor {black_floor:?} below {min_floor}"
        );
        let bright_sample = samples[6].1;
        assert!(
            bright_sample[1] <= max_bright,
            "clarity {clarity}: bright backdrop el=0.80 over-veiled: {bright_sample:?} > {max_bright}"
        );
        for pair in samples.windows(2) {
            let (el_a, px_a) = pair[0];
            let (el_b, px_b) = pair[1];
            for ch in 0..3 {
                assert!(
                    px_b[ch] >= px_a[ch],
                    "clarity {clarity}: channel {ch} dropped from el={el_a} ({px_a:?}) to el={el_b} ({px_b:?})"
                );
            }
        }
    }
}

#[test]
fn dark_glass_shows_what_is_brighter_than_white_as_white() {
    let mut renderer = renderer();
    // SDR white, and a highlight sixteen times as bright, in halves.
    let white = through_dark_glass(&mut renderer, 0x3400);
    let highlight = through_dark_glass(&mut renderer, 0x4400);
    assert!(
        white
            .iter()
            .zip(highlight)
            .all(|(white, highlight)| white.abs_diff(highlight) <= 2),
        "a highlight shows as {highlight:?}, white as {white:?}"
    );
}

fn expected_light_glass(linear: [f32; 3], clarity: f32, white: f32) -> [u8; 3] {
    expected_light_glass_with_luma(linear, clarity, white, [0.2126, 0.7152, 0.0722])
}

fn sample_half_glass(
    renderer: &mut Renderer,
    shader: &'static meridian_vulkan::Shader,
    halves: [u16; 4],
    clarity: f32,
    white: f32,
) -> [u8; 4] {
    const SIZE: u32 = 16;
    let texel: Vec<u8> = halves.iter().flat_map(|h| h.to_le_bytes()).collect();
    let behind = renderer
        .import_memory(
            &texel.repeat((SIZE * SIZE) as usize),
            u32::from_le_bytes(*b"AB4H"),
            (SIZE, SIZE),
            SIZE as usize * 8,
            false,
        )
        .expect("half backdrop uploads");
    let shown = crate::gpu::texture(renderer, "light_parity", (16, 16)).expect("target");
    let size = f64::from(SIZE);
    let params = pane_params(
        (size, size).into(),
        (0.0, 0.0),
        (size, size),
        ([0.0; 4], 0.0),
        Contrast::Light,
        clarity,
        white,
    );
    crate::scene::pass(renderer, shader, &params, Some(&behind), &shown).expect("draws");
    let px = renderer
        .read(
            &shown,
            Region {
                x: SIZE / 2,
                y: SIZE / 2,
                width: 1,
                height: 1,
            },
        )
        .and_then(|r| r.rgba())
        .expect("reads");
    [px[0], px[1], px[2], px[3]]
}

#[test]
fn light_glass_direct_encoding_matches_reference_in_sdr_and_hdr() {
    let mut renderer = renderer();
    let cases: [([u16; 3], [f32; 3], f32, f32); 5] = [
        ([0x0000, 0x0000, 0x0000], [0.0, 0.0, 0.0], 0.0, 1.0),
        ([0x2800, 0x2c00, 0x3400], [0.03125, 0.0625, 0.25], 0.5, 1.0),
        ([0x3400, 0x3800, 0x3000], [0.25, 0.5, 0.125], 0.5, 1.0),
        ([0x3c00, 0x3c00, 0x3c00], [1.0, 1.0, 1.0], 1.0, 1.0),
        ([0x2c00, 0x3000, 0x3400], [0.0625, 0.125, 0.25], 0.5, 0.25),
    ];
    for (halves, linear, clarity, white) in cases {
        let expected = expected_light_glass(linear, clarity, white);
        for shader in [&glass::SHADER, &glass_inside::SHADER] {
            let got = sample_half_glass(
                &mut renderer,
                shader,
                [halves[0], halves[1], halves[2], 0x3c00],
                clarity,
                white,
            );
            for ch in 0..3 {
                assert!(
                    got[ch].abs_diff(expected[ch]) <= 1,
                    "{} clarity={clarity} white={white} ch={ch}: got {got:?}, expected {expected:?}",
                    shader.name
                );
            }
        }
    }
}

#[test]
fn transparent_corners_outside_shape_exit_to_zero() {
    const SIZE: u32 = 64;
    let mut renderer = renderer();
    let behind = renderer
        .import_memory(
            &[200u8, 120, 40, 255].repeat((SIZE * SIZE) as usize),
            u32::from_le_bytes(*b"AB24"),
            (SIZE, SIZE),
            SIZE as usize * 4,
            false,
        )
        .expect("backdrop uploads");
    let shown = crate::gpu::texture(&mut renderer, "corner_exit", (64, 64)).expect("target");
    let size = f64::from(SIZE);
    let params = glass::Params {
        bezel: 12.0,
        bend: 10.0,
        rimmed: 1.0,
        ..pane_params(
            (size, size).into(),
            (0.0, 0.0),
            (size, size - 8.0),
            ([24.0; 4], 8.0),
            Contrast::Light,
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
    .expect("draws");
    for (x, y) in [(0, 0), (SIZE - 1, 0), (SIZE / 2, SIZE - 2)] {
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
        assert_eq!(px, vec![0, 0, 0, 0], "pixel ({x}, {y}) should exit to zero");
    }
}

fn expected_light_glass_with_luma(
    linear: [f32; 3],
    clarity: f32,
    white: f32,
    luma: [f32; 3],
) -> [u8; 3] {
    let enc = linear.map(|c| (c / white).clamp(0.0, 1.0).powf(1.0 / 2.2));
    let el = luma[0] * enc[0] + luma[1] * enc[1] + luma[2] * enc[2];
    let c = clarity.clamp(0.0, 1.0);
    let u = ((c - 0.5) * 2.0).clamp(0.0, 1.0);
    let hi_c = u * u * (3.0 - 2.0 * u);
    let bright_curve_t = c * (0.28 + 0.72 * c);
    let floor_l = 0.80 + (0.225 - 0.80) * c;
    let bright_veil = 0.06 + (0.01 - 0.06) * bright_curve_t + (0.005 - 0.01) * hi_c;
    let floor_curve = floor_l + 0.10 * el;
    let bright_curve = el + (1.0 - el) * bright_veil;
    let h = (0.10 - (floor_curve - bright_curve).abs()).max(0.0) / 0.10;
    let target_l = (floor_curve.max(bright_curve) + 0.25 * 0.10 * h * h).min(1.0);
    let veil = if el < 0.9999 {
        ((target_l - el) / (1.0 - el)).clamp(bright_veil, 1.0)
    } else {
        bright_veil
    };
    let lift = ((veil - bright_veil) / (floor_l - bright_veil).max(1e-4)).clamp(0.0, 1.0);
    let pearl_raw = [0.992_f32, 0.996, 1.0];
    let pearl_luma = luma[0] * pearl_raw[0] + luma[1] * pearl_raw[1] + luma[2] * pearl_raw[2];
    let pearl_tint = pearl_raw.map(|ch| ch / pearl_luma);
    let base = pearl_tint.map(|t| target_l + ((target_l * t).min(1.0) - target_l) * veil);
    let bright_sat = (1.16 + (1.08 - 1.16) * c) * (1.0 - bright_veil);
    let dark_chroma = 1.14 + (1.24 - 1.14) * c;
    let mut chroma_gain = bright_sat + (dark_chroma - bright_sat) * lift;
    let least = enc[0].min(enc[1]).min(enc[2]);
    if least < el {
        chroma_gain = chroma_gain.min(((el - 0.5 * least) / (el - least)).max(1.0));
    }
    let raw = [0, 1, 2].map(|ch| base[ch] + chroma_gain * (enc[ch] - el));
    let excess = (raw[0].max(raw[1]).max(raw[2]) - 1.0).max(0.0);
    let pull_cap = 0.08 * (1.0 - c);
    let pullback = (0.30 * excess).min(pull_cap);
    let white_enc = white.max(1e-6).powf(1.0 / 2.2);
    [0, 1, 2].map(|ch| {
        let mixed = (raw[ch] - pullback).clamp(0.0, 1.0);
        (mixed * white_enc * 255.0).round() as u8
    })
}

#[test]
fn bt2020_glass_uses_bt2020_luma_weights_while_sdr_keeps_rec709() {
    const BT2020: [f32; 3] = [0.2627, 0.6780, 0.0593];
    const REC709: [f32; 3] = [0.2126, 0.7152, 0.0722];
    let mut renderer = renderer();
    let cases: [([u16; 3], [f32; 3], f32, f32); 2] = [
        ([0x3400, 0x0000, 0x0000], [0.25, 0.0, 0.0], 0.5, 0.25),
        ([0x3c00, 0x0000, 0x0000], [1.0, 0.0, 0.0], 0.5, 1.0),
    ];
    for (halves, linear, clarity, white) in cases {
        let expected_709 = expected_light_glass_with_luma(linear, clarity, white, REC709);
        let expected_2020 = expected_light_glass_with_luma(linear, clarity, white, BT2020);
        assert_ne!(
            expected_709, expected_2020,
            "test color must distinguish BT.2020 from Rec. 709"
        );
        for shader in [&glass::SHADER, &glass_inside::SHADER] {
            let got_709 = sample_half_glass(
                &mut renderer,
                shader,
                [halves[0], halves[1], halves[2], 0x3c00],
                clarity,
                white,
            );
            let got_2020 = sample_half_glass(
                &mut renderer,
                shader,
                [halves[0], halves[1], halves[2], 0x3c00],
                clarity,
                -white,
            );
            for ch in 0..3 {
                assert!(
                    got_709[ch].abs_diff(expected_709[ch]) <= 1,
                    "{} Rec. 709 white={white} ch={ch}: got {got_709:?}, expected {expected_709:?}",
                    shader.name
                );
                assert!(
                    got_2020[ch].abs_diff(expected_2020[ch]) <= 1,
                    "{} BT.2020 white={white} ch={ch}: got {got_2020:?}, expected {expected_2020:?}",
                    shader.name
                );
            }
        }
    }
}

fn wcag_contrast(a: [u8; 3], b: [u8; 3]) -> f32 {
    meridian_accent::contrast_ratio(
        a.map(|ch| f32::from(ch) / 255.0),
        b.map(|ch| f32::from(ch) / 255.0),
    )
}

#[test]
fn cross_polarity_frosted_and_default_keep_wcag_aa_while_crystal_opens() {
    let mut renderer = renderer();
    let dark_ink = [0x10u8, 0x12, 0x16];
    let light_ink = [0xffu8, 0xff, 0xff];

    // Strictly >= 4.5:1 WCAG AA at 0% (frosted) and 50% (midpoint).
    for clarity in [0.0_f32, 0.5] {
        let teal_light = sample_glass(&mut renderer, [1, 24, 30, 255], Contrast::Light, clarity);
        let teal_cr = wcag_contrast(dark_ink, [teal_light[0], teal_light[1], teal_light[2]]);
        assert!(
            teal_cr >= 4.5,
            "light glass over #0d5661 at clarity={clarity} unreadable: {teal_light:?} ({teal_cr:.2}:1)"
        );
        assert!(
            teal_light[2] > teal_light[0].saturating_add(40),
            "light glass over #0d5661 at clarity={clarity} lost teal chroma: {teal_light:?}"
        );

        let black_light = sample_glass(&mut renderer, [0, 0, 0, 255], Contrast::Light, clarity);
        let black_cr = wcag_contrast(dark_ink, [black_light[0], black_light[1], black_light[2]]);
        assert!(
            black_cr >= 4.5,
            "light glass over #000000 at clarity={clarity} unreadable: {black_light:?} ({black_cr:.2}:1)"
        );

        let white_dark = sample_glass(&mut renderer, [255, 255, 255, 255], Contrast::Dark, clarity);
        let white_cr = wcag_contrast(light_ink, [white_dark[0], white_dark[1], white_dark[2]]);
        assert!(
            white_cr >= 4.5,
            "dark glass over #ffffff at clarity={clarity} unreadable: {white_dark:?} ({white_cr:.2}:1)"
        );
    }

    // Above 50%, clarity opens monotonically toward crystal transmission.
    let teal_50 = sample_glass(&mut renderer, [1, 24, 30, 255], Contrast::Light, 0.5);
    let teal_100 = sample_glass(&mut renderer, [1, 24, 30, 255], Contrast::Light, 1.0);
    assert!(
        teal_100[2] < teal_50[2].saturating_sub(45) && teal_100[2] > teal_100[0].saturating_add(45),
        "light glass at 100% clarity should transmit rich crystal teal: c50={teal_50:?}, c100={teal_100:?}"
    );
    let white_50 = sample_glass(&mut renderer, [255, 255, 255, 255], Contrast::Dark, 0.5);
    let white_100 = sample_glass(&mut renderer, [255, 255, 255, 255], Contrast::Dark, 1.0);
    assert!(
        white_100[1] > white_50[1].saturating_add(65),
        "dark glass at 100% clarity should open cleanly above 50%: c50={white_50:?}, c100={white_100:?}"
    );
}

#[test]
fn adaptive_glass_transmits_black_white_and_vibrant_color_without_clamping() {
    const SIZE: u32 = 32;
    let mut renderer = renderer();
    for clarity in [0.0_f32, 0.5, 1.0] {
        let black = sample_glass(&mut renderer, [0, 0, 0, 255], Contrast::Adaptive, clarity);
        let white = sample_glass(
            &mut renderer,
            [255, 255, 255, 255],
            Contrast::Adaptive,
            clarity,
        );
        assert!(
            black[0] <= 2 && black[1] <= 2 && black[2] <= 2,
            "adaptive glass at clarity={clarity} must not milky-lift black: {black:?}"
        );
        assert!(
            white[0] >= 253 && white[1] >= 253 && white[2] >= 253,
            "adaptive glass at clarity={clarity} must not ceiling-clamp white: {white:?}"
        );
    }
    let muted_blue = [40u8, 80, 140, 255];
    let plain = sample_glass(&mut renderer, muted_blue, Contrast::None, 0.5);
    let out = sample_glass(&mut renderer, muted_blue, Contrast::Adaptive, 0.5);
    let plain_chroma = i32::from(plain[2]) - i32::from(plain[0]);
    let out_chroma = i32::from(out[2]) - i32::from(out[0]);
    assert!(
        out_chroma > plain_chroma && out[1].abs_diff(plain[1]) <= 2 && out[0] > 0 && out[2] < 255,
        "adaptive glass should boost vibrancy over Contrast::None without shifting luma or clipping: plain={plain:?} out={out:?}"
    );

    // Interior fast-path (`glass_inside`) must match `glass` seamlessly at depth >= bezel.
    let bytes = muted_blue.repeat((SIZE * SIZE) as usize);
    let behind = renderer
        .import_memory(
            &bytes,
            u32::from_le_bytes(*b"AB24"),
            (SIZE, SIZE),
            SIZE as usize * 4,
            false,
        )
        .expect("color uploads");
    let size = f64::from(SIZE);
    let params = pane_params(
        (size, size).into(),
        (0.0, 0.0),
        (size, size),
        ([0.0; 4], 0.0),
        Contrast::Adaptive,
        0.5,
        1.0,
    );
    let sample_shader =
        |renderer: &mut Renderer, shader: &'static meridian_vulkan::Shader| -> [u8; 4] {
            let target = crate::gpu::texture(renderer, "adaptive_match", (32, 32)).expect("target");
            crate::scene::pass(renderer, shader, &params, Some(&behind), &target).expect("draws");
            let px = renderer
                .read(
                    &target,
                    Region {
                        x: SIZE / 2,
                        y: SIZE / 2,
                        width: 1,
                        height: 1,
                    },
                )
                .and_then(|r| r.rgba())
                .expect("reads");
            [px[0], px[1], px[2], px[3]]
        };
    let outer = sample_shader(&mut renderer, &glass::SHADER);
    let inside = sample_shader(&mut renderer, &glass_inside::SHADER);
    assert_eq!(
        outer, inside,
        "adaptive glass and glass_inside must match seamlessly"
    );
}
