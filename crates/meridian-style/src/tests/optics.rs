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
                    let ink = style.glass(Tier::Card).foreground;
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
fn glass_tier_fill_is_neutral_seamless_and_scales_with_clarity_and_tier() {
    for clarity in [0.0_f32, 0.25, 0.5, 1.0] {
        let dark = Style::new(Choices {
            scheme: Scheme::Dark,
            glass: true,
            glass_clarity: clarity,
            glass_tint: 0.0,
            ..Choices::default()
        });
        let light = dark.for_glass_polarity(true);

        for tier in [Tier::Bar, Tier::Card, Tier::Menu] {
            let dark_tier = dark.glass(tier);
            let light_tier = light.glass(tier);
            assert_eq!(
                dark_tier.fill, light_tier.fill,
                "clarity={clarity} {tier:?}: adaptive glass fill must stay neutral across polarity flips"
            );
            assert!(
                dark_tier.fill[0] > 0.90 && dark_tier.fill[1] > 0.90 && dark_tier.fill[2] > 0.90,
                "clarity={clarity} {tier:?}: neutral frost mist RGB must stay bright neutral #f2f4f8, got {:?}",
                dark_tier.fill
            );
            assert!(
                dark_tier.fill[3] <= 0.11 + 1e-6 && dark_tier.fill[3] >= 0.03 - 1e-6,
                "clarity={clarity} {tier:?}: neutral mist alpha must stay light (0.03..=0.11), got {:?}",
                dark_tier.fill
            );
            let over_white = composite_over(dark_tier.fill, WHITE);
            let over_black = composite_over(dark_tier.fill, [0.0, 0.0, 0.0, 1.0]);
            assert!(
                over_white[1] > 0.98,
                "clarity={clarity} {tier:?}: adaptive glass over pure white must stay bright crystal: {over_white:?}"
            );
            assert!(
                over_black[1] < 0.12,
                "clarity={clarity} {tier:?}: adaptive glass over pure black must stay deep dark crystal: {over_black:?}"
            );
        }

        let bar = dark.glass(Tier::Bar);
        let card = dark.glass(Tier::Card);
        let menu = dark.glass(Tier::Menu);
        if clarity < 1.0 {
            assert!(
                card.fill[3] > bar.fill[3] && menu.fill[3] > bar.fill[3],
                "clarity={clarity}: Card/Menu neutral mist must be slightly richer than Bar ({:?} vs {:?})",
                card.fill,
                bar.fill
            );
        } else {
            assert!((bar.fill[3] - 0.03).abs() < 1e-6);
            assert!((card.fill[3] - 0.03).abs() < 1e-6);
        }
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
