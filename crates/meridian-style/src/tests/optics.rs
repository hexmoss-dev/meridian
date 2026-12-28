use super::super::*;
use super::composite_over;

#[test]
fn glass_semantic_signals_meet_aa_across_protected_glass_window() {
    let worst_dark = [0.386, 0.386, 0.386, 1.0];
    let worst_light = [0.682, 0.682, 0.682, 1.0];
    for app in [false, true] {
        for scheme in [Scheme::Light, Scheme::Dark] {
            for preset in meridian_accent::NAMED {
                let base = Style::new(Choices {
                    scheme,
                    accent: preset.color,
                    glass: true,
                    app,
                    glass_apps: true,
                    ..Choices::default()
                });
                for (dark_ink, worst_bg, extreme_bg) in [
                    (false, worst_dark, [0.0, 0.0, 0.0, 1.0]),
                    (true, worst_light, WHITE),
                ] {
                    let style = base.for_glass_polarity(dark_ink);
                    for (name, signal) in [
                        ("accent", style.glass_accent()),
                        ("destructive", style.glass_destructive()),
                        ("success", style.glass_success()),
                        ("warning", style.glass_warning()),
                    ] {
                        let ratio = contrast_ratio(signal.color, worst_bg);
                        assert!(
                            ratio >= 4.5,
                            "app={app} {scheme:?} {} dark_ink={dark_ink} {name}: contrast {ratio:.2} < 4.5 over {worst_bg:?}",
                            preset.name
                        );
                    }
                    let ink = style.glass(Tier::Bar).foreground;
                    let tile = style.tile_on();
                    for fill in [tile.fill, tile.hover, tile.pressed] {
                        for bg in [worst_bg, extreme_bg] {
                            let ratio = contrast_ratio(ink, composite_over(fill, bg));
                            assert!(
                                ratio >= 4.5,
                                "app={app} {scheme:?} {} dark_ink={dark_ink}: tile_on contrast {ratio:.2} < 4.5",
                                preset.name
                            );
                        }
                    }
                    let (lit, on) = style.lit();
                    for fill in [lit.fill, lit.hover, lit.pressed] {
                        for bg in [worst_bg, extreme_bg] {
                            let ratio = contrast_ratio(on, composite_over(fill, bg));
                            assert!(
                                ratio >= 4.5,
                                "app={app} {scheme:?} {} dark_ink={dark_ink}: lit contrast {ratio:.2} < 4.5",
                                preset.name
                            );
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn glass_tier_fill_is_scheme_tinted_seamless_and_scales_with_clarity_and_tier() {
    for clarity in [0.0_f32, 0.25, 0.5, 1.0] {
        let dark = Style::new(Choices {
            scheme: Scheme::Dark,
            glass: true,
            glass_clarity: clarity,
            glass_tint: 0.0,
            ..Choices::default()
        });
        let light_scheme = Style::new(Choices {
            scheme: Scheme::Light,
            glass: true,
            glass_clarity: clarity,
            glass_tint: 0.0,
            ..Choices::default()
        });
        let light_bar = light_scheme.glass(Tier::Bar);
        let expected_bar = rgb(0xf2f4f8, 0.08 - 0.05 * clarity);
        assert!(
            light_bar
                .fill
                .iter()
                .zip(expected_bar)
                .all(|(a, b)| (a - b).abs() < 1e-6),
            "clarity={clarity} Light Bar fill {:?} != {expected_bar:?}",
            light_bar.fill
        );
        assert_eq!(
            light_bar.fill,
            light_scheme.for_glass_polarity(false).glass(Tier::Bar).fill,
            "clarity={clarity} Light Bar: fill must stay identical across polarity flips"
        );

        for style in [&dark, &light_scheme] {
            for tier in [Tier::Card, Tier::Menu] {
                let frosted = style.glass(tier);
                assert!((0.66..=0.84).contains(&frosted.fill[3]));
                for extreme in [[0.0, 0.0, 0.0, 1.0], WHITE] {
                    let ratio =
                        contrast_ratio(frosted.foreground, composite_over(frosted.fill, extreme));
                    assert!(
                        ratio >= 5.5,
                        "clarity={clarity} {:?} {tier:?} over {extreme:?}: frosted contrast {ratio:.2} < 5.5",
                        style.scheme
                    );
                }
            }
        }
    }
}

#[test]
fn dark_physical_glass_relies_on_shader_contrast_with_zero_black_fill() {
    for clarity in [0.0_f32, 0.25, 0.5, 1.0] {
        let dark = Style::new(Choices {
            scheme: Scheme::Dark,
            glass: true,
            glass_clarity: clarity,
            glass_tint: 0.0,
            ..Choices::default()
        });
        let flipped = dark.for_glass_polarity(true);
        let dark_bar = dark.glass(Tier::Bar);
        let flipped_bar = flipped.glass(Tier::Bar);

        assert_eq!(dark_bar.fill, [0.0; 4]);
        assert_eq!(flipped_bar.fill, [0.0; 4]);
        assert_eq!(dark_bar.foreground, rgb(0xf5f6f9, 0.94));
        assert_eq!(flipped_bar.foreground, rgb(0x18191c, 0.88));
    }
}

#[test]
fn backdrop_polarity_thresholds_align_with_apca_crossover() {
    assert_eq!(GLASS_LIGHT_INK_THRESHOLD, 138);
    assert_eq!(GLASS_DARK_INK_THRESHOLD, 166);
    assert!(!glass_polarity(Some(true), 138, true));
    assert!(glass_polarity(Some(true), 139, false));
    assert!(!glass_polarity(Some(false), 165, true));
    assert!(glass_polarity(Some(false), 166, false));
}

#[test]
fn backdrop_polarity_crossfades_first_reading_after_mark_revealed() {
    use std::time::Instant;

    let dark_glass = Style::new(Choices {
        scheme: Scheme::Dark,
        glass: true,
        ..Choices::default()
    });
    let t0 = Instant::now();
    let mut revealed = BackdropPolarity::new();
    revealed.mark_revealed();
    assert_eq!(
        revealed.update_at(&dark_glass, 255, t0),
        PolarityChange::Changed { snap: false }
    );
    revealed.reset();
    assert_eq!(
        revealed.update_at(&dark_glass, 255, t0),
        PolarityChange::Changed { snap: true }
    );
}
