use meridian_vulkan::{Region, Renderer};

use super::super::*;
use super::renderer;

fn wcag_contrast(fg: [f32; 3], bg_u8: [u8; 3]) -> f32 {
    let linear = |v: f32| {
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    let luma = |[r, g, b]: [f32; 3]| 0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b);
    let bg = bg_u8.map(|c| f32::from(c) / 255.0);
    let (l1, l2) = (luma(fg), luma(bg));
    let (hi, lo) = (l1.max(l2), l1.min(l2));
    (hi + 0.05) / (lo + 0.05)
}

fn sample_center(
    renderer: &mut Renderer,
    bg: [u8; 4],
    contrast: Contrast,
    clarity: f32,
    thickness: f32,
) -> [u8; 4] {
    const SIZE: u32 = 64;
    let sz = f64::from(SIZE);
    let behind = renderer
        .import_memory(
            &bg.repeat((SIZE * SIZE) as usize),
            u32::from_le_bytes(*b"AB24"),
            (SIZE, SIZE),
            SIZE as usize * 4,
            false,
        )
        .expect("backdrop uploads");
    let shown = crate::gpu::texture(
        renderer,
        "clarity_contrast",
        (SIZE.cast_signed(), SIZE.cast_signed()),
    )
    .expect("target");
    let params = glass::Params {
        thickness,
        ..pane_params(
            (sz, sz).into(),
            (0.0, 0.0),
            (sz, sz),
            ([0.0; 4], 0.0),
            contrast,
            clarity,
            1.0,
        )
    };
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
fn frosted_glass_keeps_wcag_aa_contrast_across_full_clarity_range() {
    let mut renderer = renderer();
    let white_ink = [1.0, 1.0, 1.0];
    let dark_ink = [0x12 as f32 / 255.0; 3];
    // Linear RGB values for black, mid-tones (sRGB 0.45 / 0.50 / 0.62), and white.
    let mid_45 = (0.45_f32.powf(2.2) * 255.0).round() as u8;
    let mid_50 = (0.50_f32.powf(2.2) * 255.0).round() as u8;
    let mid_62 = (0.62_f32.powf(2.2) * 255.0).round() as u8;

    for thickness in [0.0_f32, 1.0] {
        for (label, bg, contrast, ink) in [
            (
                "dark over white",
                [255, 255, 255, 255],
                Contrast::Dark,
                white_ink,
            ),
            (
                "dark over srgb 0.62",
                [mid_62, mid_62, mid_62, 255],
                Contrast::Dark,
                white_ink,
            ),
            (
                "dark over srgb 0.50",
                [mid_50, mid_50, mid_50, 255],
                Contrast::Dark,
                white_ink,
            ),
            (
                "dark over srgb 0.45",
                [mid_45, mid_45, mid_45, 255],
                Contrast::Dark,
                white_ink,
            ),
            (
                "light over black",
                [0, 0, 0, 255],
                Contrast::Light,
                dark_ink,
            ),
            (
                "light over srgb 0.45",
                [mid_45, mid_45, mid_45, 255],
                Contrast::Light,
                dark_ink,
            ),
            (
                "light over srgb 0.50",
                [mid_50, mid_50, mid_50, 255],
                Contrast::Light,
                dark_ink,
            ),
            (
                "light over srgb 0.62",
                [mid_62, mid_62, mid_62, 255],
                Contrast::Light,
                dark_ink,
            ),
        ] {
            for clarity in [0.0_f32, 0.25, 0.5, 0.75, 1.0] {
                let px = sample_center(&mut renderer, bg, contrast, clarity, thickness);
                let ratio = wcag_contrast(ink, [px[0], px[1], px[2]]);
                assert!(
                    ratio >= 4.5,
                    "{label} thickness={thickness} clarity={clarity}: WCAG contrast {ratio:.2} < 4.5 (px={px:?})"
                );
            }
        }
    }
}

#[test]
fn adaptive_glass_stays_neutral_crystal_over_white_black_and_fifty_fifty_splits() {
    use crate::glass::chain::Chain;

    const SIZE: u32 = 64;
    let mut renderer = renderer();
    for clarity in [0.0_f32, 0.25, 0.5, 1.0] {
        let white = sample_center(
            &mut renderer,
            [255, 255, 255, 255],
            Contrast::Adaptive,
            clarity,
            1.0,
        );
        let black = sample_center(
            &mut renderer,
            [0, 0, 0, 255],
            Contrast::Adaptive,
            clarity,
            1.0,
        );
        assert!(
            white[0] >= 252 && white[1] >= 252 && white[2] >= 252,
            "adaptive glass clarity={clarity} must keep pure white bright crystal: {white:?}"
        );
        assert!(
            black[0] <= 3 && black[1] <= 3 && black[2] <= 3,
            "adaptive glass clarity={clarity} must keep pure black deep obsidian: {black:?}"
        );
    }

    let mut bytes = Vec::with_capacity((SIZE * SIZE * 4) as usize);
    for _y in 0..SIZE {
        for x in 0..SIZE {
            let v = if x < SIZE / 2 { 0u8 } else { 255u8 };
            bytes.extend_from_slice(&[v, v, v, 255]);
        }
    }
    let split = renderer
        .import_memory(
            &bytes,
            u32::from_le_bytes(*b"AB24"),
            (SIZE, SIZE),
            SIZE as usize * 4,
            false,
        )
        .expect("split uploads");
    let whole = Rectangle::from_size((SIZE.cast_signed(), SIZE.cast_signed()).into());
    let shown = crate::gpu::texture(
        &mut renderer,
        "split_contrast",
        (SIZE.cast_signed(), SIZE.cast_signed()),
    )
    .expect("target");
    let sz = f64::from(SIZE);

    for clarity in [0.0_f32, 0.5, 1.0] {
        let (halvings, spread) = crate::glass::thinned(3, f64::from(clarity), 1.0);
        let mut chain =
            Chain::new(&mut renderer, whole.size, halvings, spread, halvings < 4).expect("chain");
        chain.blur(&mut renderer, &split, &[whole]).expect("blur");
        let params = pane_params(
            (sz, sz).into(),
            (0.0, 0.0),
            (sz, sz),
            ([0.0; 4], 0.0),
            Contrast::Adaptive,
            clarity,
            1.0,
        );
        crate::scene::pass(
            &mut renderer,
            &glass::SHADER,
            &params,
            Some(chain.blurred()),
            &shown,
        )
        .expect("draws");
        let row = renderer
            .read(
                &shown,
                Region {
                    x: 0,
                    y: SIZE / 2,
                    width: SIZE,
                    height: 1,
                },
            )
            .and_then(|r| r.rgba())
            .expect("reads");
        let dark_side = row[2 * 4 + 1];
        let mid = row[(SIZE / 2) as usize * 4 + 1];
        let bright_side = row[(SIZE - 3) as usize * 4 + 1];
        assert!(
            dark_side < 85 && bright_side > 210 && dark_side < mid && mid < bright_side,
            "50/50 split clarity={clarity} must transition smoothly from dark to bright without charcoal/milk crushing: dark={dark_side} mid={mid} bright={bright_side}"
        );
    }
}

#[test]
fn explicit_dark_and_light_bar_thickness_is_lighter_than_card() {
    let mut renderer = renderer();
    let bar_dark = sample_center(&mut renderer, [255; 4], Contrast::Dark, 0.5, 0.0);
    let card_dark = sample_center(&mut renderer, [255; 4], Contrast::Dark, 0.5, 1.0);
    assert!(
        bar_dark[1] > card_dark[1],
        "bar thickness must transmit more than dense card on dark glass: bar={bar_dark:?} card={card_dark:?}"
    );

    let bar_light = sample_center(&mut renderer, [0, 0, 0, 255], Contrast::Light, 0.5, 0.0);
    let card_light = sample_center(&mut renderer, [0, 0, 0, 255], Contrast::Light, 0.5, 1.0);
    assert!(
        bar_light[1] < card_light[1],
        "bar thickness must transmit more than dense card on light glass: bar={bar_light:?} card={card_light:?}"
    );
}

#[test]
fn derived_refraction_and_veil_scale_monotonically() {
    let samples: Vec<f32> = [0.0_f32, 0.25, 0.5, 0.75, 1.0]
        .into_iter()
        .map(derived_refraction)
        .collect();
    assert!((samples[0] - 0.15).abs() < 1e-6, "{samples:?}");
    assert!((samples[1] - 0.3625).abs() < 1e-6, "{samples:?}");
    assert!((samples[4] - 1.0).abs() < 1e-6, "{samples:?}");
    assert!(samples.windows(2).all(|w| w[1] > w[0]), "{samples:?}");
    assert_eq!(glass_thickness(2), 0.0);
    assert_eq!(glass_thickness(3), 1.0);
    assert_eq!(Contrast::Clear.veil(), None);
    assert_eq!(Contrast::Adaptive.veil(), None);
    assert_eq!(Contrast::AdaptiveDark.veil(), None);
    assert!(Contrast::Adaptive.is_adaptive());
    assert!(Contrast::AdaptiveDark.is_adaptive());
    assert!(!Contrast::Clear.is_adaptive());
    assert_eq!(Contrast::Dark.veil(), Some([0.0, 0.0, 0.0, 0.6]));
    assert_eq!(Contrast::Light.veil(), Some([0.6, 0.6, 0.6, 0.6]));
}

#[test]
fn adaptive_dark_glass_lifts_blacks_softly_and_keeps_white_legible_for_dark_ink() {
    let mut renderer = renderer();
    let dark_ink = [0x12 as f32 / 255.0; 3];
    let white_ink = [1.0, 1.0, 1.0];
    let dark_app = ((30.0_f32 / 255.0).powf(2.2) * 255.0).round() as u8;

    for (thickness, label) in [(0.0_f32, "bar"), (1.0, "card")] {
        for clarity in [0.0_f32, 0.25, 0.5, 1.0] {
            let black = sample_center(
                &mut renderer,
                [0, 0, 0, 255],
                Contrast::AdaptiveDark,
                clarity,
                thickness,
            );
            let white = sample_center(
                &mut renderer,
                [255, 255, 255, 255],
                Contrast::AdaptiveDark,
                clarity,
                thickness,
            );
            assert!(
                black[1] >= 3 && black[1] <= 26,
                "{label} clarity={clarity}: pure black must lift softly without turning gray: {black:?}"
            );
            assert!(
                white[1] >= 170 && white[1] <= 245,
                "{label} clarity={clarity}: pure white must settle into soft silver-crystal: {white:?}"
            );
            assert!(
                wcag_contrast(white_ink, [black[0], black[1], black[2]]) >= 15.0,
                "{label} clarity={clarity}: white ink over dark glass must stay high contrast: {black:?}"
            );
            assert!(
                wcag_contrast(dark_ink, [white[0], white[1], white[2]]) >= 7.5,
                "{label} clarity={clarity}: dark ink over bright adaptive dark glass must stay WCAG AAA: {white:?}"
            );
        }

        let app_bg = sample_center(
            &mut renderer,
            [dark_app, dark_app, dark_app, 255],
            Contrast::AdaptiveDark,
            0.25,
            thickness,
        );
        assert!(
            app_bg[1] > 32 && app_bg[1] < 50,
            "{label}: dark app ground #1e1e20 must lift softly above page instead of sinking black: {app_bg:?}"
        );
    }

    let bar_black = sample_center(
        &mut renderer,
        [0, 0, 0, 255],
        Contrast::AdaptiveDark,
        0.25,
        0.0,
    );
    let card_black = sample_center(
        &mut renderer,
        [0, 0, 0, 255],
        Contrast::AdaptiveDark,
        0.25,
        1.0,
    );
    let bar_white = sample_center(&mut renderer, [255; 4], Contrast::AdaptiveDark, 0.25, 0.0);
    let card_white = sample_center(&mut renderer, [255; 4], Contrast::AdaptiveDark, 0.25, 1.0);
    assert!(
        card_black[1] > bar_black[1] && card_white[1] < bar_white[1],
        "card thickness must soften contrast slightly more than bar: bar=({bar_black:?},{bar_white:?}) card=({card_black:?},{card_white:?})"
    );
}
