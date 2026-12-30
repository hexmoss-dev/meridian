use super::super::*;
use super::{composite_over, dark, near, untinted};

#[test]
fn glass_is_tinted_with_the_accent_as_far_as_chosen() {
    let untinted_light = Style::new(untinted(Scheme::Light));
    let plain_card = untinted_light.glass(Tier::Card);
    assert!(near(
        plain_card.fill,
        alpha(untinted_light.sidebar.background, 0.77)
    ));
    assert_eq!(plain_card.frost, 3);
    assert!(plain_card.dark_content);
    assert_eq!(plain_card.depth, Some(shadow(4.0, 16.0, black(0.2))));
    let plain_bar = untinted_light.glass(Tier::Bar);
    assert!(near(plain_bar.fill, rgb(0xf2f4f8, 0.08 - 0.05 * 0.25)));
    assert_eq!(plain_bar.frost, 2);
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
    // Source-over wash of the accent at 1.25x glass_tint over clear dark physical glass.
    let wash = 0.125_f32;
    let accent = rgb(0xff0000, wash);
    assert!(near(tinted.fill, accent));
    assert_eq!(tinted.frost, 2);
    assert!(!tinted.dark_content);
    let app_bar = Style::new(Choices {
        app: true,
        glass_apps: true,
        ..Choices::default()
    })
    .app_glass_surface(Tier::Bar);
    assert_eq!(app_bar.frost, 3);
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
    assert!((luminance(darkened) - 0.40_f32.powf(2.2)).abs() < 1e-4);
    // Its hue kept: red and green in the same proportion.
    assert!((darkened[0] / darkened[1] - yellow[0] / yellow[1]).abs() < 1e-3);
    assert!((luminance(within_glass(navy, true)) - 0.60_f32.powf(2.2)).abs() < 1e-4);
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
    // primary text >= 4.5:1 and Glass::dimmed_foreground() >= 3.5:1 over
    // neutral frosted mist.
    assert_eq!(Glass::DIM_OPACITY, 0.72);
    for (clarity, dark_sh, light_sh, min_dim) in [
        (0.0_f32, 0.280_f32, 0.800_f32, 4.0_f32),
        (0.25, 0.300, 0.700, 3.5),
        (0.5, 0.320, f32::from(GLASS_DARK_INK_THRESHOLD) / 255.0, 3.5),
        (1.0, 0.340, f32::from(GLASS_DARK_INK_THRESHOLD) / 255.0, 3.5),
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
        let make = |clarity| {
            Style::new(Choices {
                scheme,
                glass_clarity: clarity,
                glass_tint: 0.0,
                ..Choices::default()
            })
        };
        let (frosted, balanced, crystal) = (make(0.0), make(0.5), make(1.0));
        let (bar_f, bar_b, bar_c) = (
            frosted.glass(Tier::Bar),
            balanced.glass(Tier::Bar),
            crystal.glass(Tier::Bar),
        );
        if scheme == Scheme::Light {
            assert!(
                bar_c.fill[3] < bar_b.fill[3] && bar_b.fill[3] < bar_f.fill[3],
                "Light Bar sheen should taper smoothly with clarity"
            );
        } else {
            assert_eq!(bar_f.fill, [0.0; 4]);
            assert_eq!(bar_b.fill, [0.0; 4]);
            assert_eq!(bar_c.fill, [0.0; 4]);
        }
        let (card_f, card_b, card_c) = (
            frosted.glass(Tier::Card),
            balanced.glass(Tier::Card),
            crystal.glass(Tier::Card),
        );
        assert!(
            card_c.fill[3] < card_b.fill[3]
                && card_b.fill[3] < card_f.fill[3]
                && (0.65..=0.72).contains(&card_c.fill[3]),
            "{scheme:?}: frosted card alpha {} should taper smoothly below {}",
            card_c.fill[3],
            card_b.fill[3]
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
fn the_shell_kept_dark_applies_with_and_without_glass() {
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
    assert_eq!(glass_kept.for_shell().scheme, Scheme::Dark);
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
    assert_eq!(defaults.glass_apps_clarity, 0.25);
    assert_eq!(defaults.glass_tint, 0.0);
    assert_eq!(defaults.surface_tint, meridian_accent::surface_tint(0.25));
    assert!(defaults.colored_window_buttons);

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
fn app_glass_surface_uses_neutral_fill_and_delegates_dialog_backdrop() {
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
    assert_eq!(dark_bar.fill, [0.0; 4]);
    assert!(near(dark_bar.foreground, rgb(0xf5f6f9, 0.94)));
    assert!(!dark_bar.dark_content);
    let flipped_light = dark_untinted.for_glass_polarity(true);
    let light_bar = flipped_light.app_glass_surface(Tier::Bar);
    assert_eq!(light_bar.fill, dark_bar.fill);
    assert!(near(light_bar.foreground, rgb(0x18191c, 0.88)));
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
            [0.280_f32, 0.300, 0.320],
            [1.0; 4],
        ),
        (
            Scheme::Light,
            0.51..=0.69,
            [0.800, 0.700, light_threshold],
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
    assert!(base.glass(Tier::Card).fill[3] > swapped.glass(Tier::Card).fill[3]);
    assert!(
        base.app_glass_surface(Tier::Card).fill[3] < swapped.app_glass_surface(Tier::Card).fill[3]
    );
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
        assert!(near(glass.foreground, rgb(0xf5f6f9, 0.94)));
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
    assert_eq!(GLASS_LIGHT_INK_THRESHOLD, 138);
    assert_eq!(GLASS_DARK_INK_THRESHOLD, 166);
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

    assert_eq!(SWITCH_SETTLE, Duration::from_millis(150));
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
        polarity.update_at(&dark_glass, 150, t0),
        PolarityChange::Unchanged
    );
    assert_eq!(polarity.measured(), Some(false));

    // Crossing 166 after a same-polarity seed flips smoothly (snap: false).
    let t1 = t0 + Duration::from_millis(20);
    assert_eq!(
        polarity.update_at(&dark_glass, 166, t1),
        PolarityChange::Changed { snap: false }
    );
    assert!(polarity.dark_ink(&dark_glass));

    // Mid-band readings hold dark ink without flicker.
    assert_eq!(
        polarity.update_at(&dark_glass, 139, t1 + Duration::from_millis(30)),
        PolarityChange::Unchanged
    );
    assert_eq!(
        polarity.update_at(&dark_glass, 165, t1 + Duration::from_millis(50)),
        PolarityChange::Unchanged
    );

    // Brief excursion past 138 within SWITCH_SETTLE defers via next_wake and
    // cancels cleanly if the backdrop returns before SWITCH_SETTLE elapses.
    assert_eq!(
        polarity.update_at(&dark_glass, 138, t1 + Duration::from_millis(60)),
        PolarityChange::Unchanged
    );
    assert!(polarity.dark_ink(&dark_glass));
    assert_eq!(polarity.next_wake(), Some(t1 + SWITCH_SETTLE));
    assert_eq!(
        polarity.update_at(&dark_glass, 200, t1 + Duration::from_millis(90)),
        PolarityChange::Unchanged
    );
    assert_eq!(polarity.next_wake(), None);

    // Sustained excursion past 138 commits smoothly once SWITCH_SETTLE elapses.
    assert_eq!(
        polarity.update_at(&dark_glass, 138, t1 + Duration::from_millis(100)),
        PolarityChange::Unchanged
    );
    assert_eq!(
        polarity.tick_at(
            &dark_glass,
            t1 + SWITCH_SETTLE.saturating_sub(Duration::from_millis(1)),
        ),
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
fn initial_opposite_reading_does_not_arm_settle_cooldown() {
    use std::time::{Duration, Instant};

    let dark_glass = Style::new(Choices {
        scheme: Scheme::Dark,
        glass: true,
        ..Choices::default()
    });
    let t0 = Instant::now();
    let mut polarity = BackdropPolarity::new();
    assert_eq!(
        polarity.update_at(&dark_glass, 240, t0),
        PolarityChange::Changed { snap: true }
    );
    assert!(polarity.dark_ink(&dark_glass));

    // A live reversal right after the initial reading commits immediately.
    let t1 = t0 + Duration::from_millis(20);
    assert_eq!(
        polarity.update_at(&dark_glass, 10, t1),
        PolarityChange::Changed { snap: false }
    );
    assert!(!polarity.dark_ink(&dark_glass));
    assert_eq!(polarity.next_wake(), None);

    // A second live reversal within SWITCH_SETTLE is deferred.
    assert_eq!(
        polarity.update_at(&dark_glass, 240, t1 + Duration::from_millis(20)),
        PolarityChange::Unchanged
    );
    assert_eq!(polarity.next_wake(), Some(t1 + SWITCH_SETTLE));
}

#[test]
fn backdrop_polarity_reseeds_midband_on_scheme_switch_while_keeping_extremes() {
    use std::time::{Duration, Instant};

    let light_glass = Style::new(Choices {
        scheme: Scheme::Light,
        glass: true,
        ..Choices::default()
    });
    let dark_glass = Style::new(Choices {
        scheme: Scheme::Dark,
        glass: true,
        ..Choices::default()
    });
    let t0 = Instant::now();

    // Mid-tone backdrop (146/255 inside 139..=165) starts dark ink in Light
    // scheme, then switches to light ink on Dark scheme even without a fresh
    // compositor reading.
    let mut mid = BackdropPolarity::new();
    mid.mark_revealed();
    assert_eq!(
        mid.update_at(&light_glass, 146, t0),
        PolarityChange::Unchanged
    );
    assert!(mid.dark_ink(&light_glass));
    assert_eq!(
        mid.tick_at(&dark_glass, t0 + Duration::from_millis(16)),
        PolarityChange::Changed { snap: false }
    );
    assert!(!mid.dark_ink(&dark_glass));
    assert!(!mid.style_for(&dark_glass).glass_dark_ink());
    // Switching back to Light re-seeds to dark ink via follow_scheme.
    assert_eq!(
        mid.follow_scheme(&light_glass),
        PolarityChange::Changed { snap: false }
    );
    assert!(mid.dark_ink(&light_glass));
    assert_eq!(mid.follow_scheme(&light_glass), PolarityChange::Unchanged);

    // Decisive bright backdrop (>= 166) stays dark ink when switching Light -> Dark.
    let mut bright = BackdropPolarity::new();
    bright.mark_revealed();
    assert_eq!(
        bright.update_at(&light_glass, 240, t0),
        PolarityChange::Unchanged
    );
    assert_eq!(
        bright.tick_at(&dark_glass, t0 + Duration::from_millis(16)),
        PolarityChange::Unchanged
    );
    assert!(bright.dark_ink(&dark_glass));

    // Decisive dark backdrop (<= 138) stays light ink when switching Dark -> Light.
    let mut dark = BackdropPolarity::new();
    dark.mark_revealed();
    assert_eq!(
        dark.update_at(&dark_glass, 10, t0),
        PolarityChange::Unchanged
    );
    assert_eq!(
        dark.tick_at(&light_glass, t0 + Duration::from_millis(16)),
        PolarityChange::Unchanged
    );
    assert!(!dark.dark_ink(&light_glass));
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

    let light_bar = flipped_light.glass(Tier::Bar);
    let dark_bar = flipped_dark.glass(Tier::Bar);
    assert!(light_bar.dark_content);
    assert!(!dark_bar.dark_content);
    assert!(near(light_bar.foreground, rgb(0x18191c, 0.88)));
    assert!(near(dark_bar.foreground, rgb(0xf5f6f9, 0.94)));
    assert!(near(
        light_bar.dimmed_foreground(),
        alpha(rgb(0x18191c, 0.88), Glass::DIM_OPACITY)
    ));
    assert!(near(
        dark_bar.dimmed_foreground(),
        alpha(rgb(0xf5f6f9, 0.94), Glass::DIM_OPACITY)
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
    assert_eq!(light_bar.fill, dark_bar.fill);
    assert_eq!(light_bar.fill, [0.0; 4]);

    // Frosted Card and Menu tiers remain anchored to self.scheme across flips.
    for tier in [Tier::Card, Tier::Menu] {
        let flipped_frosted = flipped_light.glass(tier);
        let base_frosted = base_dark.glass(tier);
        assert!(!flipped_frosted.dark_content);
        assert!(near(flipped_frosted.foreground, rgb(0xf5f6f9, 0.94)));
        assert_eq!(flipped_frosted.fill, base_frosted.fill);
    }

    // Untinted Dark Bar stays clear across clarity while shader contrast adapts.
    let crystal = Style::new(Choices {
        scheme: Scheme::Dark,
        glass: true,
        glass_clarity: 1.0,
        glass_tint: 0.0,
        ..Choices::default()
    })
    .for_glass_polarity(true);
    assert_eq!(crystal.glass(Tier::Bar).fill, [0.0; 4]);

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
    assert!(tinted_light.glass(Tier::Bar).fill[3] > flipped_light.glass(Tier::Bar).fill[3]);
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
    assert_eq!(app_light_ink.glass_accent(), light_reference.glass_accent());
    assert_eq!(
        app_light_ink.glass_destructive(),
        light_reference.glass_destructive()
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
                    let ink = style.glass(Tier::Bar).foreground;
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
fn glass_tint_applies_visible_accent_wash_across_tiers_and_clarity() {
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
                assert!(
                    card_delta > prev_card + 0.01,
                    "{scheme:?} cl={clarity} strength={strength}: shell tint wash too weak ({card_delta} <= {prev_card})"
                );
                assert!(
                    app_delta > prev_app + 0.01,
                    "{scheme:?} cl={clarity} strength={strength}: app tint wash too weak ({app_delta} <= {prev_app})"
                );
                prev_card = card_delta;
                prev_app = app_delta;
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
}

#[test]
fn adaptive_glass_fills_match_resolved_polarity_independent_of_app_scheme() {
    for clarity in [0.0_f32, 0.25, 0.5, 1.0] {
        for glass_tint in [
            0.0,
            meridian_accent::glass_tint(0.25),
            meridian_accent::glass_tint(1.0),
        ] {
            let light_shell = Style::new(Choices {
                scheme: Scheme::Light,
                accent: 0x2f6fed,
                glass: true,
                glass_clarity: clarity,
                glass_apps_clarity: clarity,
                glass_tint,
                ..Choices::default()
            });
            let dark_shell = Style::new(Choices {
                scheme: Scheme::Dark,
                accent: 0x2f6fed,
                glass: true,
                glass_clarity: clarity,
                glass_apps_clarity: clarity,
                glass_tint,
                ..Choices::default()
            });
            let light_app = Style::new(Choices {
                scheme: Scheme::Light,
                accent: 0x2f6fed,
                app: true,
                glass: true,
                glass_apps: true,
                glass_clarity: clarity,
                glass_apps_clarity: clarity,
                glass_tint,
                ..Choices::default()
            });
            let dark_app = Style::new(Choices {
                scheme: Scheme::Dark,
                accent: 0x2f6fed,
                app: true,
                glass: true,
                glass_apps: true,
                glass_clarity: clarity,
                glass_apps_clarity: clarity,
                glass_tint,
                ..Choices::default()
            });

            for dark_ink in [true, false] {
                let s_from_light = light_shell.for_glass_polarity(dark_ink).glass(Tier::Bar);
                let s_from_dark = dark_shell.for_glass_polarity(dark_ink).glass(Tier::Bar);
                let a_from_light = light_app
                    .for_glass_polarity(dark_ink)
                    .app_glass_surface(Tier::Bar);
                let a_from_dark = dark_app
                    .for_glass_polarity(dark_ink)
                    .app_glass_surface(Tier::Bar);
                assert_eq!(s_from_light.fill, light_shell.glass(Tier::Bar).fill);
                assert_eq!(s_from_dark.fill, dark_shell.glass(Tier::Bar).fill);
                assert_eq!(s_from_light.fill, a_from_light.fill);
                assert_eq!(s_from_dark.fill, a_from_dark.fill);
                assert!(s_from_light.fill[3] > s_from_dark.fill[3]);
                assert_eq!(s_from_light.foreground, s_from_dark.foreground);
                assert_eq!(s_from_light.dark_content, dark_ink);
            }

            // Frosted Card and Menu tiers stay scheme-anchored across flips.
            for tier in [Tier::Card, Tier::Menu] {
                for dark_ink in [true, false] {
                    assert!(
                        light_shell
                            .for_glass_polarity(dark_ink)
                            .glass(tier)
                            .dark_content
                    );
                    assert!(
                        !dark_shell
                            .for_glass_polarity(dark_ink)
                            .glass(tier)
                            .dark_content
                    );
                    assert_eq!(
                        light_shell.for_glass_polarity(dark_ink).glass(tier).fill,
                        light_app
                            .for_glass_polarity(dark_ink)
                            .app_glass_surface(tier)
                            .fill
                    );
                }
            }
        }
    }
}

#[test]
fn crystal_control_matches_frosted_frost_and_keeps_distinct_light_mode_separation() {
    for scheme in [Scheme::Light, Scheme::Dark] {
        let style = Style::new(Choices {
            scheme,
            glass: true,
            ..Choices::default()
        });
        let card = style.glass(Tier::Card);
        let menu = style.glass(Tier::Menu);
        let control = style.crystal_control();
        assert_eq!(control.frost, card.frost);
        assert_eq!(control.frost, menu.frost);
        assert_eq!(control.dark_content, scheme == Scheme::Light);
        assert_eq!(control.foreground, card.foreground);
        assert!(control.fill_top[3] > control.fill_bottom[3]);
        assert!(control.rim[3] >= 0.10);
        assert!(control.depth.blur > 0.0 && control.depth.color[3] > 0.0);
    }
}

#[test]
fn for_glass_polarity_fast_path_and_cached_signals_match_direct_values() {
    for app in [false, true] {
        for scheme in [Scheme::Light, Scheme::Dark] {
            let base = Style::new(Choices {
                scheme,
                glass: true,
                app,
                glass_apps: true,
                accent: 0x0f8b8d,
                ..Choices::default()
            });
            let default_dark_ink = scheme == Scheme::Light;
            assert_eq!(base.for_glass_polarity(default_dark_ink), base);

            let flipped = base.for_glass_polarity(!default_dark_ink);
            assert_eq!(flipped.for_glass_polarity(!default_dark_ink), flipped);
            assert_eq!(flipped.for_glass_polarity(default_dark_ink), base);

            let target_scheme = if default_dark_ink {
                Scheme::Dark
            } else {
                Scheme::Light
            };
            assert_eq!(
                flipped.glass_accent(),
                crate::glass_accent_signal(0x0f8b8d, target_scheme)
            );
            let (dest, succ, warn) = crate::glass_status_signals(target_scheme);
            assert_eq!(flipped.glass_destructive(), dest);
            assert_eq!(flipped.glass_success(), succ);
            assert_eq!(flipped.glass_warning(), warn);

            let expected_accent_bg = alpha(rgb(0x0f8b8d, 1.0), 0.75);
            let expected_dest_bg = alpha(rgb(crate::status_danger_rgb(scheme), 1.0), 0.75);
            for tier in [Tier::Card, Tier::Menu] {
                let shell_glass = flipped.glass(tier);
                assert_eq!(shell_glass.accent, expected_accent_bg);
                assert_eq!(shell_glass.destructive, expected_dest_bg);
                let app_glass = flipped.app_glass_surface(tier);
                assert_eq!(app_glass.accent, expected_accent_bg);
                assert_eq!(app_glass.destructive, expected_dest_bg);
            }
        }
    }
}
