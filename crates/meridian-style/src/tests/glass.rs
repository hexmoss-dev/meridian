use super::super::*;
use super::{composite_over, dark, near, untinted};

#[test]
fn glass_is_tinted_with_the_accent_as_far_as_chosen() {
    let plain = Style::new(untinted(Scheme::Light)).glass(Tier::Card);
    assert!(near(plain.fill, rgb(0xf9fafc, 0.045)));
    assert!(plain.dark_content);
    assert_eq!(plain.depth, Some(shadow(4.0, 16.0, black(0.2))));
    let default_card = Style::new(Choices::default()).glass(Tier::Card);
    assert_eq!(default_card.depth, None);
    let tinted = Style::new(Choices {
        scheme: Scheme::Dark,
        accent: 0xff0000,
        glass_tint: 0.5,
        glass_clarity: 0.0,
        ..Choices::default()
    })
    .glass(Tier::Bar);
    // Half of #0c0d10 at 0.08 and half of red, premultiplied, the red
    // darkened as far as dark glass darkens what is behind it.
    let alpha = 0.54;
    let base = rgb(0x0c0d10, 1.0);
    let dim = |ch: f32| ch * 0.08 * 0.5;
    let red = (0.44_f32.powf(2.2) / 0.2126).powf(1.0 / 2.2);
    assert!(near(
        tinted.fill,
        [
            (dim(base[0]) + 0.5 * red) / alpha,
            dim(base[1]) / alpha,
            dim(base[2]) / alpha,
            alpha,
        ]
    ));
    assert_eq!(tinted.frost, 3);
    assert!(!tinted.dark_content);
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
    // Worst-case shader outputs over #ffffff / #000000 at 0% (frosted)
    // and 50% (balanced default) keep primary text >= 4.5:1 and
    // Glass::dimmed_foreground() >= 4.5:1 at 0% / >= 3.5:1 at 50%.
    assert_eq!(Glass::DIM_OPACITY, 0.72);
    for (clarity, dark_sh, light_sh, min_dim) in [
        (0.0_f32, 0.320_f32, 0.800_f32, 4.5_f32),
        (0.5, 0.450, 0.5125, 3.5),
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
                && (0.005..=0.02).contains(&crystal.fill[3]),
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
fn the_shell_kept_dark_is_dark_in_either_style() {
    let kept = Choices {
        shell_dark: true,
        ..Choices::default()
    };
    assert_eq!(kept.for_shell().scheme, Scheme::Dark);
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
    assert_eq!(defaults.glass_apps_clarity, 0.25);
    assert_eq!(defaults.glass_apps_refraction, 0.5);
    assert_eq!(defaults.glass_tint, 0.0);
    assert_eq!(defaults.surface_tint, meridian_accent::surface_tint(0.5));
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
fn app_glass_surface_lifts_dark_controls_above_page_ground() {
    let dark_untinted = Style::new(Choices {
        scheme: Scheme::Dark,
        app: true,
        glass_apps: true,
        glass_tint: 0.0,
        surface_tint: 0.0,
        ..Choices::default()
    });
    let page = dark_untinted.dialog.background;
    let shell_on_page = composite_over(dark_untinted.glass(Tier::Bar).fill, page);
    let app_on_page = composite_over(dark_untinted.app_glass_surface(Tier::Bar).fill, page);
    assert!(
        app_on_page[0] > shell_on_page[0] + 0.04
            && app_on_page[1] > shell_on_page[1] + 0.04
            && app_on_page[2] > shell_on_page[2] + 0.04,
        "dark app glass {app_on_page:?} must lift visibly above shell glass {shell_on_page:?}"
    );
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
            assert!((pill.fill[2] - pill.fill[0]) * 255.0 <= 7.5);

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
    let cases = [
        (
            Scheme::Dark,
            0.53_f32..=0.71_f32,
            [0.320_f32, 0.385, 0.450],
            [1.0; 4],
        ),
        (
            Scheme::Light,
            0.51..=0.69,
            [0.800, 0.660, 0.520],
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
fn backdrop_polarity_tracks_theme_hysteresis_and_opaque_bypass() {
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
    let opaque_dark = Style::new(Choices {
        scheme: Scheme::Dark,
        glass: false,
        ..Choices::default()
    });
    let app_light = Style::new(Choices {
        scheme: Scheme::Light,
        glass: true,
        app: true,
        ..Choices::default()
    });

    let mut polarity = BackdropPolarity::new();
    assert_eq!(polarity.measured(), None);
    assert!(!polarity.dark_ink(&dark_glass));
    assert!(polarity.dark_ink(&light_glass));

    // Mid-band initial reading keeps Dark theme polarity without flash.
    assert!(!polarity.update(&dark_glass, 140));
    assert_eq!(polarity.measured(), Some(false));
    assert!(!polarity.dark_ink(&dark_glass));

    // Crossing 158 flips to dark ink, and mid-band readings hold it.
    assert!(polarity.update(&dark_glass, 158));
    assert!(polarity.dark_ink(&dark_glass));
    assert!(!polarity.update(&dark_glass, 123));
    assert!(polarity.dark_ink(&dark_glass));
    assert!(!polarity.update(&dark_glass, 157));
    assert!(polarity.dark_ink(&dark_glass));

    // Crossing 122 flips back to white ink.
    assert!(polarity.update(&dark_glass, 122));
    assert!(!polarity.dark_ink(&dark_glass));

    // Opaque mode and in-app styles bypass dynamic polarity completely.
    assert!(!polarity.update(&opaque_dark, 255));
    assert_eq!(polarity.measured(), None);
    assert!(!polarity.dark_ink(&opaque_dark));
    assert_eq!(polarity.style_for(&opaque_dark), opaque_dark);
    assert!(!polarity.update(&app_light, 0));
    assert!(polarity.dark_ink(&app_light));
    assert_eq!(polarity.style_for(&app_light), app_light);
}

#[test]
fn for_glass_polarity_adapts_shell_tokens_and_preserves_tint_and_opaque_fallback() {
    let base_dark = Style::new(Choices {
        scheme: Scheme::Dark,
        glass: true,
        glass_clarity: 0.5,
        glass_tint: 0.0,
        ..Choices::default()
    });
    let flipped_light = base_dark.for_glass_polarity(true);
    let flipped_dark = flipped_light.for_glass_polarity(false);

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
    assert!((light_card.fill[3] - 0.045).abs() < 1e-6);
    assert!((dark_card.fill[3] - 0.045).abs() < 1e-6);

    // Crystal clarity tapers shell neutral fill to 0.01.
    let crystal = Style::new(Choices {
        scheme: Scheme::Dark,
        glass: true,
        glass_clarity: 1.0,
        glass_tint: 0.0,
        ..Choices::default()
    })
    .for_glass_polarity(true);
    assert!((crystal.glass(Tier::Bar).fill[3] - 0.01).abs() < 1e-6);

    // Opt-in accent glass tint is preserved across polarity flips.
    let tinted = Style::new(Choices {
        scheme: Scheme::Dark,
        accent: 0x3584e4,
        glass: true,
        glass_tint: 0.4,
        ..Choices::default()
    });
    let tinted_light = tinted.for_glass_polarity(true);
    assert!(tinted_light.glass(Tier::Card).fill[3] > 0.35);
    assert_eq!(tinted_light.accent.background, tinted.accent.background);

    // Opaque shell and in-app styles are never altered by for_glass_polarity.
    let opaque = Style::new(Choices {
        scheme: Scheme::Dark,
        glass: false,
        ..Choices::default()
    });
    assert_eq!(opaque.for_glass_polarity(true), opaque);
    let app = Style::new(Choices {
        scheme: Scheme::Dark,
        glass: true,
        app: true,
        ..Choices::default()
    });
    assert_eq!(app.for_glass_polarity(true), app);
}
