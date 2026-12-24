use super::super::*;
use super::{composite_over, dark, near, untinted};

#[test]
fn glass_is_tinted_with_the_accent_as_far_as_chosen() {
    let plain = Style::new(untinted(Scheme::Light)).glass(Tier::Card);
    assert!(near(plain.fill, rgb(0xf2f4f8, 0.0675)));
    assert!(plain.dark_content);
    assert_eq!(plain.depth, Some(shadow(4.0, 16.0, black(0.2))));
    let default_card = Style::new(Choices::default()).glass(Tier::Card);
    assert_eq!(default_card.depth, None);
    let tinted = Style::new(Choices {
        scheme: Scheme::Dark,
        accent: 0xff0000,
        glass_tint: 0.10,
        glass_clarity: 0.0,
        ..Choices::default()
    })
    .glass(Tier::Bar);
    // Source-over wash of raw accent at 1.25x glass_tint over #f2f4f8 @ 0.08.
    let base_alpha = 0.08_f32;
    let wash = 0.125_f32;
    let out_alpha = wash + base_alpha * (1.0 - wash);
    let base = rgb(0xf2f4f8, 1.0);
    let base_weight = base_alpha * (1.0 - wash);
    assert!(near(
        tinted.fill,
        [
            (wash + base[0] * base_weight) / out_alpha,
            (base[1] * base_weight) / out_alpha,
            (base[2] * base_weight) / out_alpha,
            out_alpha,
        ]
    ));
    assert_eq!(tinted.frost, 2);
    assert!(!tinted.dark_content);
    let app_bar = Style::new(Choices {
        app: true,
        glass_apps: true,
        ..Choices::default()
    })
    .app_glass_surface(Tier::Bar);
    assert_eq!(app_bar.frost, 2);
}

#[test]
fn an_accent_over_glass_is_kept_as_light_or_dark_as_the_glass_keeps_what_is_behind() {
    let luminance = |[red, green, blue, _]: Color| {
        0.2126 * red.powf(2.2) + 0.7152 * green.powf(2.2) + 0.0722 * blue.powf(2.2)
    };
    let yellow = rgb(0xffd60a, 1.0);
    let pale_yellow = rgb(0xfff080, 1.0);
    let navy = rgb(0x1a2a6c, 1.0);
    let darkened = within_glass(yellow, false);
    assert!((luminance(darkened) - 0.44_f32.powf(2.2)).abs() < 1e-4);
    // Its hue kept: red and green in the same proportion.
    assert!((darkened[0] / darkened[1] - yellow[0] / yellow[1]).abs() < 1e-3);
    assert!((luminance(within_glass(navy, true)) - 0.80_f32.powf(2.2)).abs() < 1e-4);
    // What already reads as the glass would have it is left as it is.
    assert_eq!(within_glass(navy, false), navy);
    assert_eq!(within_glass(pale_yellow, true), pale_yellow);
}

#[test]
fn cross_polarity_glass_keeps_primary_text_readable_across_clarity_range() {
    let over = |fg: Color, a: f32, bg: Color| -> Color {
        [
            fg[0] * a + bg[0] * (1.0 - a),
            fg[1] * a + bg[1] * (1.0 - a),
            fg[2] * a + bg[2] * (1.0 - a),
            1.0,
        ]
    };
    // Representative adaptive dark/bright backdrops across clarity 0..=1 keep
    // primary text >= 4.5:1 and Glass::dimmed_foreground() >= 3.5:1 (>= 4.0:1 at 0%).
    assert_eq!(Glass::DIM_OPACITY, 0.72);
    for (clarity, dark_sh, light_sh, min_dim) in [
        (0.0_f32, 0.320_f32, 0.800_f32, 4.0_f32),
        (0.25, 0.385, 0.660, 3.5),
        (0.5, 0.385, f32::from(GLASS_DARK_INK_THRESHOLD) / 255.0, 3.5),
        (1.0, 0.385, f32::from(GLASS_DARK_INK_THRESHOLD) / 255.0, 3.5),
    ] {
        for glass_tint in [0.0, meridian_accent::glass_tint(0.5)] {
            for (scheme, shade) in [(Scheme::Dark, dark_sh), (Scheme::Light, light_sh)] {
                let glass = Style::new(Choices {
                    scheme,
                    glass_clarity: clarity,
                    glass_tint,
                    ..Choices::default()
                })
                .glass(Tier::Card);
                let bg = over(glass.fill, glass.fill[3], [shade, shade, shade, 1.0]);
                let dim = composite_over(glass.dimmed_foreground(), bg);
                assert!(
                    contrast_ratio(glass.foreground, bg) >= 4.5,
                    "{scheme:?} cl={clarity} tint={glass_tint}: primary contrast {}",
                    contrast_ratio(glass.foreground, bg)
                );
                assert!(
                    contrast_ratio(dim, bg) >= min_dim,
                    "{scheme:?} cl={clarity} tint={glass_tint}: glass dimmed contrast {}",
                    contrast_ratio(dim, bg)
                );
            }
        }
    }
}

#[test]
fn crystal_clarity_tapers_shell_glass_fill_alpha_smoothly() {
    for scheme in [Scheme::Light, Scheme::Dark] {
        let frosted = Style::new(Choices {
            scheme,
            glass_clarity: 0.0,
            glass_tint: 0.0,
            ..Choices::default()
        })
        .glass(Tier::Card);
        let balanced = Style::new(Choices {
            scheme,
            glass_clarity: 0.5,
            glass_tint: 0.0,
            ..Choices::default()
        })
        .glass(Tier::Card);
        let crystal = Style::new(Choices {
            scheme,
            glass_clarity: 1.0,
            glass_tint: 0.0,
            ..Choices::default()
        })
        .glass(Tier::Card);
        assert!(
            crystal.fill[3] < balanced.fill[3]
                && balanced.fill[3] < frosted.fill[3]
                && (0.025..=0.045).contains(&crystal.fill[3]),
            "{scheme:?}: crystal fill alpha {} should taper smoothly below {}",
            crystal.fill[3],
            balanced.fill[3]
        );
    }
}

#[test]
fn controls_set_into_glass_let_it_show() {
    let style = Style::new(Choices::default());
    assert_eq!(style.controls(true).fill, 0.04);
    assert_eq!(style.controls(false).pressed, 0.18);
    assert_eq!(dark().controls(false).fill, 0.09);
}

#[test]
fn the_shell_kept_dark_applies_only_when_glass_is_off() {
    let opaque_kept = Choices {
        glass: false,
        shell_dark: true,
        ..Choices::default()
    };
    assert_eq!(opaque_kept.for_shell().scheme, Scheme::Dark);
    let glass_kept = Choices {
        glass: true,
        shell_dark: true,
        ..Choices::default()
    };
    assert_eq!(glass_kept.for_shell().scheme, Scheme::Light);
    assert_eq!(Choices::default().for_shell().scheme, Scheme::Light);
    let dark = Choices {
        scheme: Scheme::Dark,
        ..Choices::default()
    };
    assert_eq!(dark.for_shell().scheme, Scheme::Dark);
}

#[test]
fn app_glass_gates_on_master_glass_and_exposes_lens_tokens() {
    let defaults = Choices::default();
    assert!(defaults.glass_apps);
    assert!(!defaults.glass_apps_active_only);
    assert_eq!(defaults.glass_clarity, 0.25);
    assert_eq!(defaults.glass_refraction, 0.25);
    assert_eq!(defaults.glass_apps_clarity, 0.25);
    assert_eq!(defaults.glass_apps_refraction, 0.25);
    assert_eq!(defaults.glass_tint, 0.0);
    assert_eq!(defaults.surface_tint, meridian_accent::surface_tint(0.25));
    assert!(!defaults.colored_window_buttons);

    let app_default = Style::new(Choices {
        app: true,
        ..Choices::default()
    });
    assert!(!app_default.glass);
    assert!(app_default.app_glass());
    assert!(!app_default.glass_apps_active_only);

    let app_active_only = Style::new(Choices {
        app: true,
        glass_apps_active_only: true,
        ..Choices::default()
    });
    assert!(app_active_only.app_glass());
    assert!(app_active_only.glass_apps_active_only);

    let app_glass_off = Style::new(Choices {
        app: true,
        glass_apps: false,
        ..Choices::default()
    });
    assert!(!app_glass_off.glass);
    assert!(!app_glass_off.app_glass());

    let master_off = Style::new(Choices {
        app: true,
        glass: false,
        glass_apps: true,
        ..Choices::default()
    });
    assert!(!master_off.glass);
    assert!(!master_off.app_glass());

    let light_lens = app_default.lens();
    assert_eq!(light_lens.frost, 0);
    assert!(light_lens.dark_content);
    assert!(light_lens.fill[3] > 0.0 && light_lens.fill[3] <= 0.1);
    assert!(light_lens.depth.blur > 0.0);

    let dark_lens = dark().lens();
    assert_eq!(dark_lens.frost, 0);
    assert!(!dark_lens.dark_content);
    assert!(dark_lens.fill[3] > 0.0 && dark_lens.fill[3] <= 0.1);
    assert!(dark_lens.depth.color[3] > light_lens.depth.color[3]);
}

#[test]
fn shell_style_never_enables_app_glass_even_when_glass_apps_on() {
    assert!(Choices::default().glass_apps);
    let shell = Style::new(Choices {
        app: false,
        glass: true,
        glass_apps: true,
        ..Choices::default()
    });
    assert!(shell.glass);
    assert!(!shell.app_glass());
}

#[test]
fn app_glass_surface_uses_unified_whisper_fill_and_delegates_dialog_backdrop() {
    let dark_untinted = Style::new(Choices {
        scheme: Scheme::Dark,
        app: true,
        glass_apps: true,
        glass_apps_clarity: 0.25,
        glass_tint: 0.0,
        surface_tint: 0.0,
        ..Choices::default()
    });
    let dark_bar = dark_untinted.app_glass_surface(Tier::Bar);
    assert!(near(dark_bar.fill, rgb(0xf2f4f8, 0.0675)));
    assert_eq!(dark_bar.foreground, WHITE);
    assert!(!dark_bar.dark_content);
    let flipped_light = dark_untinted.for_glass_polarity(true);
    let light_bar = flipped_light.app_glass_surface(Tier::Bar);
    assert_eq!(light_bar.fill, dark_bar.fill);
    assert!(near(light_bar.foreground, rgb(0x121212, 1.0)));
    assert!(light_bar.dark_content);
    assert_eq!(
        dark_untinted.app_glass_surface(Tier::Dialog),
        dark_untinted.glass(Tier::Dialog)
    );
    assert_eq!(
        dark_untinted.app_glass_surface(Tier::Backdrop),
        dark_untinted.glass(Tier::Backdrop)
    );
}

#[test]
fn app_glass_surface_is_neutral_when_untinted_and_header_matches_ground() {
    for scheme in [Scheme::Light, Scheme::Dark] {
        for preset in meridian_accent::NAMED {
            let style = Style::new(Choices {
                scheme,
                accent: preset.color,
                app: true,
                ..Choices::default()
            });
            let pill = style.app_glass_surface(Tier::Bar);
            assert!(pill.fill[2] >= pill.fill[1] && pill.fill[1] >= pill.fill[0]);
            assert!((pill.fill[2] - pill.fill[0]) * 255.0 <= 8.5);

            let header = style.app_header_glass();
            assert_eq!(header.fill[0], style.dialog.background[0]);
            assert_eq!(header.fill[1], style.dialog.background[1]);
            assert_eq!(header.fill[2], style.dialog.background[2]);

            let sidebar = style.app_sidebar_glass();
            assert!((sidebar.fill[3] - 0.84).abs() < 1e-6);
            assert_eq!(sidebar.fill[0], style.sidebar.background[0]);
            assert_eq!(sidebar.fill[1], style.sidebar.background[1]);
            assert_eq!(sidebar.fill[2], style.sidebar.background[2]);
        }
    }
}

#[test]
fn app_glass_surface_and_header_keep_aa_contrast_across_clarity_and_tint() {
    let light_threshold = f32::from(GLASS_DARK_INK_THRESHOLD) / 255.0;
    let cases = [
        (
            Scheme::Dark,
            0.53_f32..=0.71_f32,
            [0.320_f32, 0.385, 0.385],
            [1.0; 4],
        ),
        (
            Scheme::Light,
            0.51..=0.69,
            [0.800, 0.660, light_threshold],
            [0.0, 0.0, 0.0, 1.0],
        ),
    ];
    for (scheme, header_alpha, shader_worst, raw_worst) in cases {
        for (clarity, worst) in [0.0_f32, 0.25, 0.5].into_iter().zip(shader_worst) {
            let backdrop = [worst, worst, worst, 1.0];
            for glass_tint in [
                0.0,
                meridian_accent::glass_tint(0.5),
                meridian_accent::glass_tint(1.0),
            ] {
                let style = Style::new(Choices {
                    scheme,
                    app: true,
                    glass_apps: true,
                    glass_apps_clarity: clarity,
                    glass_tint,
                    ..Choices::default()
                });
                let surface = style.app_glass_surface(Tier::Menu);
                let surface_bg = composite_over(surface.fill, backdrop);
                assert!(
                    contrast_ratio(surface.foreground, surface_bg) >= 4.5,
                    "{scheme:?} app surface cl={clarity} tint={glass_tint}: contrast {}",
                    contrast_ratio(surface.foreground, surface_bg)
                );

                let header = style.app_header_glass();
                assert_eq!(header.frost, 3);
                assert_eq!(header.depth, None);
                assert!(header_alpha.contains(&header.fill[3]));
                let header_bg = composite_over(header.fill, raw_worst);
                assert!(
                    contrast_ratio(header.foreground, header_bg) >= 4.5,
                    "{scheme:?} header cl={clarity}: contrast {}",
                    contrast_ratio(header.foreground, header_bg)
                );
            }
        }
    }
}

#[test]
fn app_sidebar_glass_keeps_aa_contrast_over_extreme_backdrops() {
    let assert_contrast = |scheme: Scheme, clarity: f32, surface_tint: f32| {
        let style = Style::new(Choices {
            scheme,
            app: true,
            glass_apps: true,
            glass_apps_clarity: clarity,
            surface_tint,
            ..Choices::default()
        });
        let sidebar = style.app_sidebar_glass();
        assert_eq!(sidebar.frost, 4);
        assert_eq!(sidebar.dark_content, scheme == Scheme::Light);
        assert_eq!(sidebar.depth, None);
        assert_eq!(sidebar.accent, alpha(style.accent.background, 0.75));
        assert_eq!(
            sidebar.destructive,
            alpha(style.destructive.background, 0.75)
        );
        assert!((0.78..=0.86).contains(&sidebar.fill[3]));
        assert!((sidebar.fill[3] - (0.86 - 0.08 * clarity)).abs() < 1e-6);
        for backdrop in [WHITE, [0.0, 0.0, 0.0, 1.0]] {
            let composited = composite_over(sidebar.fill, backdrop);
            assert!(
                contrast_ratio(sidebar.foreground, composited) >= 4.5,
                "{scheme:?} cl={clarity} tint={surface_tint} over {backdrop:?}: contrast {}",
                contrast_ratio(sidebar.foreground, composited)
            );
        }
        sidebar.fill[3]
    };
    let tints = [
        0.0,
        meridian_accent::surface_tint(0.5),
        meridian_accent::surface_tint(1.0),
    ];
    for scheme in [Scheme::Dark, Scheme::Light] {
        let mut prev_alpha = 1.0_f32;
        for clarity in [0.0_f32, 0.5, 1.0] {
            let alpha_at = tints.map(|tint| assert_contrast(scheme, clarity, tint))[0];
            assert!(alpha_at < prev_alpha);
            prev_alpha = alpha_at;
        }
    }
}

#[test]
fn shell_and_app_clarity_scale_independently() {
    let base = Style::new(Choices {
        app: true,
        glass_apps: true,
        glass_clarity: 0.0,
        glass_apps_clarity: 1.0,
        glass_tint: 0.0,
        ..Choices::default()
    });
    let swapped = Style::new(Choices {
        app: true,
        glass_apps: true,
        glass_clarity: 1.0,
        glass_apps_clarity: 0.0,
        glass_tint: 0.0,
        ..Choices::default()
    });
    assert!(base.glass(Tier::Bar).fill[3] > swapped.glass(Tier::Bar).fill[3]);
    assert!(
        base.app_glass_surface(Tier::Bar).fill[3] < swapped.app_glass_surface(Tier::Bar).fill[3]
    );
    assert!(base.app_header_glass().fill[3] < swapped.app_header_glass().fill[3]);
    assert!(base.app_sidebar_glass().fill[3] < swapped.app_sidebar_glass().fill[3]);
    assert!(base.app_glass_suggested().fill[3] < swapped.app_glass_suggested().fill[3]);
}

#[test]
fn app_glass_toned_keeps_aa_contrast_for_all_accents_and_destructive() {
    let check = |glass: Glass, clarity: f32, ceiling: f32, label: &str| {
        assert_eq!(glass.frost, 3);
        assert!(!glass.dark_content);
        assert_eq!(glass.foreground, WHITE);
        assert!((glass.fill[3] - (0.84 - 0.04 * clarity)).abs() < 1e-6);
        for backdrop in [[0.0, 0.0, 0.0, 1.0], [ceiling, ceiling, ceiling, 1.0]] {
            let composited = composite_over(glass.fill, backdrop);
            assert!(
                contrast_ratio(glass.foreground, composited) >= 4.5,
                "{label} cl={clarity} over {backdrop:?}: contrast {}",
                contrast_ratio(glass.foreground, composited)
            );
        }
    };
    for scheme in [Scheme::Dark, Scheme::Light] {
        for (clarity, ceiling) in [(0.0_f32, 0.320_f32), (0.5, 0.450), (1.0, 0.780)] {
            for named in meridian_accent::NAMED {
                let style = Style::new(Choices {
                    scheme,
                    accent: named.color,
                    app: true,
                    glass_apps: true,
                    glass_apps_clarity: clarity,
                    shadows: true,
                    ..Choices::default()
                });
                let suggested = style.app_glass_suggested();
                assert_eq!(suggested.depth, Some(style.shadows.bar));
                check(suggested, clarity, ceiling, named.name);
                check(
                    style.app_glass_destructive(),
                    clarity,
                    ceiling,
                    "destructive",
                );
            }
        }
    }
}

#[test]
fn glass_polarity_hysteresis_holds_midband_and_flips_at_thresholds() {
    assert_eq!(GLASS_LIGHT_INK_THRESHOLD, 122);
    assert_eq!(GLASS_DARK_INK_THRESHOLD, 158);
    // Initial readings seed the hysteresis band from the active theme polarity.
    for light in (GLASS_LIGHT_INK_THRESHOLD + 1)..GLASS_DARK_INK_THRESHOLD {
        assert!(!glass_polarity(None, light, false));
        assert!(glass_polarity(None, light, true));
    }
    // Threshold boundaries flip regardless of previous or theme default.
    assert!(glass_polarity(None, GLASS_DARK_INK_THRESHOLD, false));
    assert!(glass_polarity(Some(false), GLASS_DARK_INK_THRESHOLD, false));
    assert!(glass_polarity(Some(false), 255, false));
    assert!(!glass_polarity(None, GLASS_LIGHT_INK_THRESHOLD, true));
    assert!(!glass_polarity(Some(true), GLASS_LIGHT_INK_THRESHOLD, true));
    assert!(!glass_polarity(Some(true), 0, true));
    // Hysteresis band holds the prior polarity without flicker.
    for light in (GLASS_LIGHT_INK_THRESHOLD + 1)..GLASS_DARK_INK_THRESHOLD {
        assert!(glass_polarity(Some(true), light, false));
        assert!(!glass_polarity(Some(false), light, true));
    }
}

#[test]
fn backdrop_polarity_enforces_hysteresis_and_settle_cooldown() {
    use std::time::{Duration, Instant};

    let dark_glass = Style::new(Choices {
        scheme: Scheme::Dark,
        glass: true,
        ..Choices::default()
    });
    let light_glass = Style::new(Choices {
        scheme: Scheme::Light,
        glass: true,
        ..Choices::default()
    });

    let t0 = Instant::now();
    let mut polarity = BackdropPolarity::new();
    assert_eq!(polarity.measured(), None);
    assert_eq!(polarity.next_wake(), None);
    assert!(!polarity.dark_ink(&dark_glass));
    assert!(polarity.dark_ink(&light_glass));

    // Mid-band initial reading keeps Dark theme polarity without flash.
    assert_eq!(
        polarity.update_at(&dark_glass, 140, t0),
        PolarityChange::Unchanged
    );
    assert_eq!(polarity.measured(), Some(false));

    // Crossing 158 after a same-polarity seed flips smoothly (snap: false).
    let t1 = t0 + Duration::from_millis(50);
    assert_eq!(
        polarity.update_at(&dark_glass, 158, t1),
        PolarityChange::Changed { snap: false }
    );
    assert!(polarity.dark_ink(&dark_glass));

    // Mid-band readings hold dark ink without flicker.
    assert_eq!(
        polarity.update_at(&dark_glass, 123, t1 + Duration::from_millis(100)),
        PolarityChange::Unchanged
    );
    assert_eq!(
        polarity.update_at(&dark_glass, 157, t1 + Duration::from_millis(200)),
        PolarityChange::Unchanged
    );

    // Brief excursion past 122 within SWITCH_SETTLE defers via next_wake and
    // cancels cleanly if the backdrop returns before 500 ms.
    assert_eq!(
        polarity.update_at(&dark_glass, 122, t1 + Duration::from_millis(200)),
        PolarityChange::Unchanged
    );
    assert!(polarity.dark_ink(&dark_glass));
    assert_eq!(polarity.next_wake(), Some(t1 + SWITCH_SETTLE));
    assert_eq!(
        polarity.update_at(&dark_glass, 200, t1 + Duration::from_millis(300)),
        PolarityChange::Unchanged
    );
    assert_eq!(polarity.next_wake(), None);

    // Sustained excursion past 122 commits smoothly once SWITCH_SETTLE elapses.
    assert_eq!(
        polarity.update_at(&dark_glass, 122, t1 + Duration::from_millis(350)),
        PolarityChange::Unchanged
    );
    assert_eq!(
        polarity.tick_at(&dark_glass, t1 + Duration::from_millis(499)),
        PolarityChange::Unchanged
    );
    assert_eq!(
        polarity.tick_at(&dark_glass, t1 + SWITCH_SETTLE),
        PolarityChange::Changed { snap: false }
    );
    assert!(!polarity.dark_ink(&dark_glass));
    assert_eq!(polarity.next_wake(), None);
}

#[test]
fn backdrop_polarity_snaps_on_first_open_supports_app_glass_and_bypasses_opaque() {
    use std::time::Instant;

    let dark_glass = Style::new(Choices {
        scheme: Scheme::Dark,
        glass: true,
        ..Choices::default()
    });
    let opaque_dark = Style::new(Choices {
        scheme: Scheme::Dark,
        glass: false,
        ..Choices::default()
    });
    let app_light = Style::new(Choices {
        scheme: Scheme::Light,
        glass: true,
        app: true,
        glass_apps: true,
        ..Choices::default()
    });
    let app_opaque = Style::new(Choices {
        scheme: Scheme::Light,
        glass: true,
        app: true,
        glass_apps: false,
        ..Choices::default()
    });

    let t0 = Instant::now();
    let mut fresh = BackdropPolarity::new();
    assert_eq!(
        fresh.update_at(&dark_glass, 255, t0),
        PolarityChange::Changed { snap: true }
    );
    assert!(fresh.dark_ink(&dark_glass));

    let mut app_pol = BackdropPolarity::new();
    assert_eq!(
        app_pol.update_at(&app_light, 0, t0),
        PolarityChange::Changed { snap: true }
    );
    assert!(!app_pol.dark_ink(&app_light));
    let app_adapted = app_pol.style_for(&app_light);
    assert_eq!(app_adapted.scheme, Scheme::Light);
    assert!(!app_adapted.glass_dark_ink());

    assert_eq!(
        fresh.update_at(&opaque_dark, 255, t0),
        PolarityChange::Unchanged
    );
    assert_eq!(fresh.measured(), None);
    assert_eq!(fresh.style_for(&opaque_dark), opaque_dark);
    assert_eq!(
        app_pol.update_at(&app_opaque, 0, t0),
        PolarityChange::Unchanged
    );
    assert_eq!(app_pol.measured(), None);
    assert_eq!(app_pol.style_for(&app_opaque), app_opaque);
}

#[test]
fn for_glass_polarity_adapts_glass_tokens_without_mutating_scheme_or_neutral_fill() {
    let base_dark = Style::new(Choices {
        scheme: Scheme::Dark,
        glass: true,
        glass_clarity: 0.5,
        glass_tint: 0.0,
        ..Choices::default()
    });
    let flipped_light = base_dark.for_glass_polarity(true);
    let flipped_dark = flipped_light.for_glass_polarity(false);

    // Scheme and opaque window/card/sidebar tokens stay untouched.
    assert_eq!(flipped_light.scheme, Scheme::Dark);
    assert_eq!(flipped_light.card, base_dark.card);
    assert_eq!(flipped_light.dialog, base_dark.dialog);
    assert_eq!(flipped_light.sidebar, base_dark.sidebar);
    assert_eq!(flipped_dark, base_dark);

    let light_card = flipped_light.glass(Tier::Card);
    let dark_card = flipped_dark.glass(Tier::Card);
    assert!(light_card.dark_content);
    assert!(!dark_card.dark_content);
    assert!(near(light_card.foreground, rgb(0x121212, 1.0)));
    assert_eq!(dark_card.foreground, WHITE);
    assert!(near(
        light_card.dimmed_foreground(),
        alpha(rgb(0x121212, 1.0), Glass::DIM_OPACITY)
    ));
    assert!(near(
        dark_card.dimmed_foreground(),
        alpha(WHITE, Glass::DIM_OPACITY)
    ));
    assert!(near(flipped_light.inset().rim, black(0.10)));
    assert!(near(flipped_dark.inset().rim, white(0.14)));
    assert!(near(flipped_light.tile_on().rim, black(0.10)));
    assert!(near(flipped_dark.tile_on().rim, white(0.30)));
    assert_eq!(flipped_light.lit().1, WHITE);
    assert_eq!(flipped_dark.lit().1, rgb(0x18191b, 1.0));
    assert!(flipped_light.lens().dark_content);
    assert!(!flipped_dark.lens().dark_content);
    assert_eq!(flipped_light.lens().fill, flipped_dark.lens().fill);
    assert_eq!(light_card.fill, dark_card.fill);
    assert_eq!(light_card.fill, flipped_dark.neutral_glass_fill());
    assert!(near(light_card.fill, rgb(0xf2f4f8, 0.055)));

    // Neutral fill stays bit-identical across backdrop polarity flips.
    assert_eq!(
        flipped_light.neutral_glass_fill(),
        flipped_dark.neutral_glass_fill()
    );

    // Crystal clarity tapers shell neutral fill cleanly.
    let crystal = Style::new(Choices {
        scheme: Scheme::Dark,
        glass: true,
        glass_clarity: 1.0,
        glass_tint: 0.0,
        ..Choices::default()
    })
    .for_glass_polarity(true);
    assert!((crystal.glass(Tier::Bar).fill[3] - 0.03).abs() < 1e-6);

    // Opt-in accent glass tint adds a visible wash across polarity flips.
    let tinted = Style::new(Choices {
        scheme: Scheme::Dark,
        accent: 0x3584e4,
        glass: true,
        glass_clarity: 0.5,
        glass_tint: meridian_accent::glass_tint(1.0),
        ..Choices::default()
    });
    let tinted_light = tinted.for_glass_polarity(true);
    assert!(tinted_light.glass(Tier::Card).fill[3] > flipped_light.glass(Tier::Card).fill[3]);
    assert_ne!(
        tinted_light.glass(Tier::Card).fill[..3],
        flipped_light.glass(Tier::Card).fill[..3]
    );
    assert_eq!(tinted_light.accent.background, tinted.accent.background);
}

#[test]
fn for_glass_polarity_updates_shell_and_app_signals_and_ignores_opaque() {
    let base_dark = Style::new(Choices {
        scheme: Scheme::Dark,
        glass: true,
        glass_clarity: 0.5,
        glass_tint: 0.0,
        ..Choices::default()
    });
    let flipped_light = base_dark.for_glass_polarity(true);
    let light_reference = Style::new(Choices {
        scheme: Scheme::Light,
        glass: true,
        glass_clarity: 0.5,
        glass_tint: 0.0,
        ..Choices::default()
    });
    assert_eq!(flipped_light.accent, light_reference.accent);
    assert_eq!(flipped_light.destructive, light_reference.destructive);
    assert_eq!(flipped_light.success, light_reference.success);
    assert_eq!(flipped_light.warning, light_reference.warning);
    assert_eq!(flipped_light.error, light_reference.error);

    // App glass adapts floating controls while keeping scheme-matched page
    // signals, sidebar, header, and toned actions intact.
    let app = Style::new(Choices {
        scheme: Scheme::Dark,
        glass: true,
        app: true,
        glass_apps: true,
        ..Choices::default()
    });
    let app_light_ink = app.for_glass_polarity(true);
    assert_eq!(app_light_ink.scheme, Scheme::Dark);
    assert!(app_light_ink.glass_dark_ink());
    assert_eq!(app_light_ink.accent, app.accent);
    assert_eq!(app_light_ink.destructive, app.destructive);
    assert_eq!(app_light_ink.error, app.error);
    assert_eq!(app_light_ink.glass_accent(), light_reference.accent);
    assert_eq!(
        app_light_ink.glass_destructive(),
        light_reference.destructive
    );
    assert_eq!(app_light_ink.lit(), light_reference.lit());
    assert_eq!(app_light_ink.tile_on(), light_reference.tile_on());
    assert!(app_light_ink.app_glass_surface(Tier::Bar).dark_content);
    assert!(!app_light_ink.app_sidebar_glass().dark_content);
    assert!(!app_light_ink.app_header_glass().dark_content);
    assert!(!app_light_ink.app_glass_suggested().dark_content);

    // Opaque shell and app-glass-off styles are never altered by for_glass_polarity.
    let opaque = Style::new(Choices {
        scheme: Scheme::Dark,
        glass: false,
        ..Choices::default()
    });
    assert_eq!(opaque.for_glass_polarity(true), opaque);
    let app_off = Style::new(Choices {
        scheme: Scheme::Dark,
        glass: true,
        app: true,
        glass_apps: false,
        ..Choices::default()
    });
    assert_eq!(app_off.for_glass_polarity(true), app_off);
}

#[test]
fn lit_tile_on_and_glass_signals_keep_aa_contrast_across_cross_scheme_flips() {
    let dark_bg = [0.0, 0.0, 0.0, 1.0];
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
                for dark_ink in [true, false] {
                    let style = base.for_glass_polarity(dark_ink);
                    let backdrop = if dark_ink { WHITE } else { dark_bg };
                    let (lit, on) = style.lit();
                    let lit_bg = composite_over(lit.fill, backdrop);
                    assert!(
                        contrast_ratio(on, lit_bg) >= 4.5,
                        "app={app} {scheme:?} {} dark_ink={dark_ink}: lit contrast {}",
                        preset.name,
                        contrast_ratio(on, lit_bg)
                    );
                    let tile = style.tile_on();
                    let tile_bg = composite_over(tile.fill, backdrop);
                    let ink = style.glass(Tier::Card).foreground;
                    assert!(
                        contrast_ratio(ink, tile_bg) >= 4.5,
                        "app={app} {scheme:?} {} dark_ink={dark_ink}: tile_on contrast {}",
                        preset.name,
                        contrast_ratio(ink, tile_bg)
                    );
                    if !app {
                        for (name, color) in [
                            ("accent", style.accent.color),
                            ("destructive", style.destructive.color),
                            ("error", style.error.color),
                            ("success", style.success.color),
                            ("warning", style.warning.color),
                        ] {
                            assert!(
                                contrast_ratio(color, backdrop) >= 4.5,
                                "{scheme:?} {} dark_ink={dark_ink} {name}: signal contrast {}",
                                preset.name,
                                contrast_ratio(color, backdrop)
                            );
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn glass_tint_applies_visible_accent_wash_and_neutral_dock_fill_invariance() {
    let premul_delta = |a: [f32; 4], b: [f32; 4]| {
        let dr = a[0] * a[3] - b[0] * b[3];
        let dg = a[1] * a[3] - b[1] * b[3];
        let db = a[2] * a[3] - b[2] * b[3];
        (dr * dr + dg * dg + db * db).sqrt()
    };
    for scheme in [Scheme::Light, Scheme::Dark] {
        for clarity in [0.0_f32, 0.5, 1.0] {
            let untinted = Style::new(Choices {
                scheme,
                accent: 0x2f6fed,
                glass: true,
                glass_clarity: clarity,
                glass_apps_clarity: clarity,
                glass_tint: 0.0,
                ..Choices::default()
            });
            let mut prev_card = 0.0_f32;
            let mut prev_app = 0.0_f32;
            let mut prev_dock = 0.0_f32;
            for strength in [0.0, 0.5, 1.0] {
                let tinted = Style::new(Choices {
                    scheme,
                    accent: 0x2f6fed,
                    glass: true,
                    glass_clarity: clarity,
                    glass_apps_clarity: clarity,
                    glass_tint: meridian_accent::glass_tint(strength),
                    ..Choices::default()
                });
                let card_delta = premul_delta(
                    tinted.glass(Tier::Card).fill,
                    untinted.glass(Tier::Card).fill,
                );
                let app_delta = premul_delta(
                    tinted.app_glass_surface(Tier::Bar).fill,
                    untinted.app_glass_surface(Tier::Bar).fill,
                );
                let dock_delta =
                    premul_delta(tinted.neutral_glass_fill(), untinted.neutral_glass_fill());
                assert!(
                    card_delta > prev_card + 0.01,
                    "{scheme:?} cl={clarity} strength={strength}: shell tint wash too weak ({card_delta} <= {prev_card})"
                );
                assert!(
                    app_delta > prev_app + 0.01,
                    "{scheme:?} cl={clarity} strength={strength}: app tint wash too weak ({app_delta} <= {prev_app})"
                );
                assert!(
                    dock_delta > prev_dock + 0.01,
                    "{scheme:?} cl={clarity} strength={strength}: dock tint wash too weak ({dock_delta} <= {prev_dock})"
                );
                prev_card = card_delta;
                prev_app = app_delta;
                prev_dock = dock_delta;
                // Neutral dock fill stays identical across polarity flips even when tinted.
                let flipped = tinted.for_glass_polarity(!tinted.glass_dark_ink());
                assert_eq!(tinted.neutral_glass_fill(), flipped.neutral_glass_fill());
            }
        }
        // Clarity still tapers tinted glass alpha smoothly from frosted to clear.
        let frosted = Style::new(Choices {
            scheme,
            accent: 0x2f6fed,
            glass: true,
            glass_clarity: 0.0,
            glass_tint: meridian_accent::glass_tint(0.5),
            ..Choices::default()
        });
        let clear = Style::new(Choices {
            scheme,
            accent: 0x2f6fed,
            glass: true,
            glass_clarity: 1.0,
            glass_tint: meridian_accent::glass_tint(0.5),
            ..Choices::default()
        });
        assert!(clear.glass(Tier::Card).fill[3] < frosted.glass(Tier::Card).fill[3]);
    }
    let light_tinted = Style::new(Choices {
        scheme: Scheme::Light,
        accent: 0x2f6fed,
        glass: true,
        glass_tint: meridian_accent::glass_tint(1.0),
        ..Choices::default()
    });
    let dark_tinted = Style::new(Choices {
        scheme: Scheme::Dark,
        accent: 0x2f6fed,
        glass: true,
        glass_tint: meridian_accent::glass_tint(1.0),
        ..Choices::default()
    });
    assert_eq!(
        light_tinted.neutral_glass_fill(),
        dark_tinted.neutral_glass_fill()
    );
}

#[test]
fn adaptive_glass_fills_are_polarity_invariant_across_tiers_clarity_and_tint() {
    let adaptive_tiers = [Tier::Bar, Tier::Card, Tier::Menu];
    for scheme in [Scheme::Light, Scheme::Dark] {
        for clarity in [0.0_f32, 0.25, 0.5, 1.0] {
            for glass_tint in [
                0.0,
                meridian_accent::glass_tint(0.25),
                meridian_accent::glass_tint(1.0),
            ] {
                let shell = Style::new(Choices {
                    scheme,
                    accent: 0x2f6fed,
                    glass: true,
                    glass_clarity: clarity,
                    glass_apps_clarity: clarity,
                    glass_tint,
                    ..Choices::default()
                });
                let app = Style::new(Choices {
                    scheme,
                    accent: 0x2f6fed,
                    app: true,
                    glass: true,
                    glass_apps: true,
                    glass_clarity: clarity,
                    glass_apps_clarity: clarity,
                    glass_tint,
                    ..Choices::default()
                });
                let shell_dark_ink = shell.for_glass_polarity(true);
                let shell_white_ink = shell.for_glass_polarity(false);
                let app_dark_ink = app.for_glass_polarity(true);
                let app_white_ink = app.for_glass_polarity(false);

                for tier in adaptive_tiers {
                    let s_dark = shell_dark_ink.glass(tier);
                    let s_white = shell_white_ink.glass(tier);
                    assert_eq!(s_dark.fill, s_white.fill);
                    assert_eq!(s_dark.fill, shell.neutral_glass_fill());
                    assert_eq!(s_dark.foreground, rgb(0x121212, 1.0));
                    assert_eq!(s_white.foreground, WHITE);
                    assert!(s_dark.dark_content);
                    assert!(!s_white.dark_content);

                    let a_dark = app_dark_ink.app_glass_surface(tier);
                    let a_white = app_white_ink.app_glass_surface(tier);
                    assert_eq!(a_dark.fill, a_white.fill);
                    assert_eq!(a_dark.fill, s_dark.fill);
                    assert_eq!(a_dark.foreground, rgb(0x121212, 1.0));
                    assert_eq!(a_white.foreground, WHITE);
                    assert!(a_dark.dark_content);
                    assert!(!a_white.dark_content);
                }
            }
        }
    }
}
