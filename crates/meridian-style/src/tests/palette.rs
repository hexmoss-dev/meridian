use super::super::*;
use super::{composite_over, dark, hex, near_hex, untinted};

#[test]
fn surfaces_are_neutral_when_untinted_and_tinted_perceptually_at_default() {
    let assert_cool_graphite = |color: Color, max_cool: f32| {
        let spread = (color[2] - color[0]) * 255.0;
        assert!(
            color[2] >= color[1] && color[1] >= color[0] && spread <= max_cool + 0.05,
            "expected cool-neutral graphite (spread <= {max_cool}), got {:06x} ({color:?})",
            hex(color)
        );
    };
    let light = Style::new(untinted(Scheme::Light));
    for (color, wanted) in [
        (light.dialog.background, 0xf6f7f8),
        (light.sidebar.background, 0xedeef0),
        (light.card.background, 0xffffff),
        (light.overlay.background, 0xffffff),
        (light.dialog.foreground, 0x151618),
    ] {
        assert!(
            near_hex(color, wanted),
            "{:06x} for {wanted:06x}",
            hex(color)
        );
        assert_cool_graphite(color, 4.0);
    }
    let dark = dark();
    for (color, wanted) in [
        (dark.dialog.background, 0x17181a),
        (dark.sidebar.background, 0x1e1f21),
        (dark.card.background, 0x262729),
        (dark.overlay.background, 0x2f3032),
        (dark.thumb, 0x3b3c3e),
        (dark.dialog.foreground, 0xf3f4f5),
    ] {
        assert!(
            near_hex(color, wanted),
            "{:06x} for {wanted:06x}",
            hex(color)
        );
        assert_cool_graphite(color, 4.0);
    }
    // Untinted grounds are accent-independent across warm and cool accents.
    let warm_untinted = Style::new(Choices {
        accent: 0xff7800,
        ..untinted(Scheme::Dark)
    });
    assert_eq!(warm_untinted.dialog.background, dark.dialog.background);
    assert_eq!(warm_untinted.sidebar.background, dark.sidebar.background);
    assert_eq!(warm_untinted.card.background, dark.card.background);
    assert_eq!(light.overlay.rim, alpha(light.overlay.foreground, LINE));

    let dark_teal = Style::new(Choices {
        scheme: Scheme::Dark,
        ..Choices::default()
    });
    for (color, wanted) in [
        (dark_teal.dialog.background, 0x131d1e),
        (dark_teal.sidebar.background, 0x192424),
        (dark_teal.card.background, 0x212c2d),
        (dark_teal.overlay.background, 0x2a3536),
        (dark_teal.thumb, 0x354142),
        (dark_teal.dialog.foreground, 0xf1f5f5),
    ] {
        assert!(
            near_hex(color, wanted),
            "{:06x} for {wanted:06x}",
            hex(color)
        );
    }
}

#[test]
fn the_accent_comes_as_a_fill_a_button_a_soft_tint_and_an_ink() {
    let light = Style::new(Choices::default());
    assert_eq!(light.accent.background, rgb(0x0f8b8d, 1.0));
    assert_eq!(light.accent.foreground, WHITE);
    assert!(near_hex(light.accent.button, 0x008486));
    assert_eq!(light.accent.soft, rgb(0x0f8b8d, 0.14));
    assert!(near_hex(light.accent.color, 0x006567));
    let dark = dark();
    assert!(near_hex(dark.accent.color, 0x7be1e3));
    assert_eq!(dark.accent.soft, rgb(0x0f8b8d, 0.24));
    assert_eq!(dark.destructive.background, rgb(0xd73431, 1.0));
    let red = meridian_accent::lightness(hex(dark.destructive.color));
    assert!((red - 0.78).abs() < 0.01, "{red}");
    assert_eq!(light.warning.foreground, black(0.8));
    assert_eq!(dark.readings, Readings::DARK);
}

#[test]
fn plain_surfaces_are_tinted_perceptually_with_constant_tier_lightness() {
    let oklab_l = |color: Color| {
        meridian_accent::srgb_to_oklab([
            f64::from(color[0]),
            f64::from(color[1]),
            f64::from(color[2]),
        ])[0] as f32
    };
    let plain = Style::new(Choices {
        accent: 0xff0000,
        surface_tint: 0.0,
        ..Choices::default()
    });
    assert_eq!(plain.card.background, WHITE);
    let tinted = Style::new(Choices {
        surface_tint: meridian_accent::surface_tint(1.0),
        accent: 0xff0000,
        ..Choices::default()
    });
    assert_ne!(tinted.card.background, plain.card.background);
    assert_ne!(tinted.list.background, plain.list.background);
    assert_ne!(plain.list.background, WHITE);
    assert_ne!(tinted.dialog.background, plain.dialog.background);
    assert!(oklab_l(tinted.card.background) >= 0.995);
    assert!(oklab_l(tinted.card.background) > oklab_l(tinted.dialog.background) + 0.018);
    assert_eq!(tinted.glass(Tier::Bar).fill, plain.glass(Tier::Bar).fill);

    // Perceptual chroma scales cleanly across 0%, 50%, and 100% strength,
    // tier lightness stays ordered, and ink stays WCAG AAA >= 7:1 across
    // every opaque surface tier and accent.
    let oklab_c = |color: Color| {
        let [_, a, b] = meridian_accent::srgb_to_oklab([
            f64::from(color[0]),
            f64::from(color[1]),
            f64::from(color[2]),
        ]);
        a.hypot(b) as f32
    };
    for scheme in [Scheme::Light, Scheme::Dark] {
        for preset in meridian_accent::NAMED {
            let make = |surface_tint| {
                Style::new(Choices {
                    scheme,
                    accent: preset.color,
                    surface_tint,
                    ..Choices::default()
                })
            };
            let [s0, s50, s100] = [
                make(0.0),
                make(meridian_accent::surface_tint(0.5)),
                make(meridian_accent::surface_tint(1.0)),
            ];
            let (c0, c50, c100) = (
                oklab_c(s0.dialog.background),
                oklab_c(s50.dialog.background),
                oklab_c(s100.dialog.background),
            );
            assert!(
                c100 > c50 && c50 > c0,
                "{scheme:?} {}: chroma must increase 0% < 50% < 100% ({c0}, {c50}, {c100})",
                preset.name
            );
            if preset.name != "slate" {
                let min_c100 = if scheme == Scheme::Dark { 0.018 } else { 0.012 };
                assert!(
                    c100 >= min_c100,
                    "{scheme:?} {}: 100% ground chroma {c100} below {min_c100}",
                    preset.name
                );
            }
            for style in [&s0, &s50, &s100] {
                if scheme == Scheme::Dark {
                    assert!(oklab_l(style.dialog.background) < oklab_l(style.sidebar.background));
                    assert!(oklab_l(style.sidebar.background) < oklab_l(style.card.background));
                    assert!(oklab_l(style.card.background) < oklab_l(style.overlay.background));
                    assert!(oklab_l(style.overlay.background) < oklab_l(style.thumb));
                } else {
                    assert!(oklab_l(style.sidebar.background) < oklab_l(style.list.background));
                    assert!(oklab_l(style.list.background) < oklab_l(style.dialog.background));
                    assert!(oklab_l(style.dialog.background) < oklab_l(style.card.background));
                    assert!(oklab_l(style.card.background) >= 0.994);
                }
                for surface in [
                    style.dialog.background,
                    style.sidebar.background,
                    style.card.background,
                    style.overlay.background,
                ] {
                    assert!(
                        contrast_ratio(style.dialog.foreground, surface) >= 7.0,
                        "{scheme:?} {}: AAA contrast {}",
                        preset.name,
                        contrast_ratio(style.dialog.foreground, surface)
                    );
                }
            }
        }
    }
}

#[test]
fn thumb_is_tinted_with_surface_tint_in_light_and_dark_schemes() {
    let light_plain = Style::new(Choices {
        accent: 0xff0000,
        surface_tint: 0.0,
        ..Choices::default()
    });
    let light_tinted = Style::new(Choices {
        surface_tint: meridian_accent::surface_tint(1.0),
        accent: 0xff0000,
        ..Choices::default()
    });
    assert_eq!(light_plain.thumb, WHITE);
    assert_ne!(
        light_tinted.thumb, light_plain.thumb,
        "light thumb must follow surface_tint"
    );
    assert!(light_tinted.thumb[0] >= light_tinted.thumb[1]);

    let dark_plain = Style::new(Choices {
        scheme: Scheme::Dark,
        accent: 0xff0000,
        surface_tint: 0.0,
        ..Choices::default()
    });
    let dark_tinted = Style::new(Choices {
        scheme: Scheme::Dark,
        surface_tint: meridian_accent::surface_tint(1.0),
        accent: 0xff0000,
        ..Choices::default()
    });
    assert_ne!(
        dark_tinted.thumb, dark_plain.thumb,
        "dark thumb must follow surface_tint"
    );
    assert!(dark_tinted.thumb[0] > dark_plain.thumb[0]);
}

#[test]
fn density_metrics_scale_proportionally_and_match_capsule_invariants() {
    const CAPSULE_ROOM: f32 = 3.0;
    let compact = Density::Compact.metrics();
    let default = Density::Default.metrics();
    let comfortable = Density::Comfortable.metrics();

    for metrics in [compact, default, comfortable] {
        assert_eq!(
            metrics.capsule_height,
            metrics.small_button + 2.0 * CAPSULE_ROOM
        );
        assert_eq!(metrics.capsule_height, metrics.regular_button);
        assert_eq!(metrics.capsule_radius, metrics.regular_button_radius);
    }
    assert_eq!(
        (
            compact.regular_button,
            default.regular_button,
            comfortable.regular_button
        ),
        (30.0, 34.0, 38.0)
    );
    assert_eq!(
        (
            compact.small_button,
            default.small_button,
            comfortable.small_button
        ),
        (24.0, 28.0, 32.0)
    );
    assert_eq!(
        (
            compact.large_button,
            default.large_button,
            comfortable.large_button
        ),
        (40.0, 44.0, 48.0)
    );
    assert_eq!(
        (
            compact.row_height,
            default.row_height,
            comfortable.row_height
        ),
        (38.0, 44.0, 50.0)
    );
    assert_eq!(
        (
            compact.sidebar_row,
            default.sidebar_row,
            comfortable.sidebar_row
        ),
        (36.0, 40.0, 44.0)
    );
    assert_eq!(
        (compact.table_row, default.table_row, comfortable.table_row),
        (30.0, 36.0, 42.0)
    );
    assert_eq!(
        (compact.menu_item, default.menu_item, comfortable.menu_item),
        (28.0, 32.0, 36.0)
    );
    assert_eq!(
        (
            compact.switch_width,
            compact.switch_height,
            default.switch_width,
            default.switch_height,
            comfortable.switch_width,
            comfortable.switch_height,
        ),
        (36.0, 22.0, 40.0, 24.0, 44.0, 26.0)
    );
    assert_eq!(
        (
            compact.slider_height,
            default.slider_height,
            comfortable.slider_height
        ),
        (28.0, 32.0, 36.0)
    );
}

#[test]
fn untinted_tokens_are_cool_graphite_and_opaque_app_floating_elevates_above_cards() {
    let assert_cool_neutral = |name: &str, color: Color, max_spread: f32| {
        let spread = (color[2] - color[0]) * 255.0;
        assert!(
            color[2] >= color[1] && color[1] >= color[0] && spread <= max_spread + 0.05,
            "{name} is not cool-neutral graphite: {:06x} ({color:?})",
            hex(color)
        );
    };
    assert_cool_neutral("LOGIN_BACKDROP", LOGIN_BACKDROP, 5.0);
    for scheme in [Scheme::Light, Scheme::Dark] {
        let style = Style::new(untinted(scheme));
        assert_cool_neutral("backdrop", style.backdrop.background, 5.0);
        assert_cool_neutral("knob", style.knob(), 5.0);
        assert_cool_neutral("lit.on", style.lit().1, 5.0);
        for tier in [
            Tier::Bar,
            Tier::Card,
            Tier::Menu,
            Tier::Dialog,
            Tier::Backdrop,
        ] {
            let glass = style.glass(tier);
            assert_cool_neutral("glass.fill", glass.fill, 8.0);
            assert_cool_neutral("glass.foreground", glass.foreground, 5.0);
        }
        assert_cool_neutral(
            "app_header_glass.fg",
            style.app_header_glass().foreground,
            5.0,
        );
        assert_cool_neutral(
            "app_sidebar_glass.fg",
            style.app_sidebar_glass().foreground,
            5.0,
        );

        let app_opaque = Style::new(Choices {
            app: true,
            glass: false,
            ..untinted(scheme)
        });
        assert_eq!(app_opaque.floating, app_opaque.overlay);
        if scheme == Scheme::Dark {
            assert!(app_opaque.floating.background[0] > app_opaque.card.background[0]);
        }
    }
}

#[test]
fn colored_window_buttons_tokens_keep_legible_contrast_and_darkening_rims() {
    assert!(Choices::default().colored_window_buttons);
    assert!(Style::new(Choices::default()).colored_window_buttons);
    assert!(
        !Style::new(Choices {
            colored_window_buttons: false,
            ..Choices::default()
        })
        .colored_window_buttons
    );

    let luminance = |c: Color| {
        let linear = |v: f32| {
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(c[0]) + 0.7152 * linear(c[1]) + 0.0722 * linear(c[2])
    };

    for (name, tokens) in [
        ("close", window_buttons::CLOSE),
        ("minimize", window_buttons::MINIMIZE),
        ("maximize", window_buttons::MAXIMIZE),
    ] {
        let rest_ink = composite_over(tokens.ink_rest, tokens.fill);
        let hover_ink = composite_over(tokens.ink_hover, tokens.fill);
        let press_ink = composite_over(tokens.ink_hover, tokens.pressed);
        let rim_over_fill = composite_over(tokens.rim, tokens.fill);
        let rim_over_pressed = composite_over(tokens.rim, tokens.pressed);

        assert!(
            tokens.ink_rest[3] >= 0.45 && tokens.ink_rest[3] <= 0.55,
            "{name}: rest ink alpha {}",
            tokens.ink_rest[3]
        );
        assert!(
            tokens.ink_hover[3] >= 0.85 && tokens.ink_hover[3] <= 0.92,
            "{name}: hover ink alpha {}",
            tokens.ink_hover[3]
        );
        assert!(
            contrast_ratio(rest_ink, tokens.fill) >= 2.0,
            "{name}: rest glyph contrast {}",
            contrast_ratio(rest_ink, tokens.fill)
        );
        assert!(
            contrast_ratio(hover_ink, tokens.fill) >= 4.5,
            "{name}: hover glyph contrast {}",
            contrast_ratio(hover_ink, tokens.fill)
        );
        assert!(
            contrast_ratio(press_ink, tokens.pressed) >= 3.0,
            "{name}: pressed glyph contrast {}",
            contrast_ratio(press_ink, tokens.pressed)
        );
        assert!(
            luminance(tokens.pressed) < luminance(tokens.fill),
            "{name}: pressed fill must deepen"
        );
        assert!(
            luminance(rim_over_fill) < luminance(tokens.fill),
            "{name}: rim must darken fill edge"
        );
        assert!(
            luminance(rim_over_pressed) < luminance(tokens.pressed),
            "{name}: rim must darken pressed edge"
        );
    }
}

#[test]
fn window_shadow_outline_and_inner_rim_tokens_keep_focus_hierarchy_and_surface_balance() {
    const {
        assert!(WindowShadow::ACTIVE.outline > WindowShadow::INACTIVE.outline);
        assert!(WindowShadow::ACTIVE_DARK.outline > WindowShadow::INACTIVE_DARK.outline);
        assert!(WindowShadow::ACTIVE_DARK.outline > WindowShadow::ACTIVE.outline);
        assert!(WindowShadow::INACTIVE_DARK.outline > WindowShadow::INACTIVE.outline);
        assert!(WindowRim::ACTIVE.top >= WindowRim::ACTIVE.bottom);
        assert!(WindowRim::ACTIVE.bottom > WindowRim::INACTIVE.top);
        assert!(WindowRim::INACTIVE.top >= WindowRim::INACTIVE.bottom);
        assert!(WindowRim::ACTIVE_DARK.top >= WindowRim::ACTIVE_DARK.bottom);
        assert!(WindowRim::ACTIVE_DARK.bottom > WindowRim::INACTIVE_DARK.top);
        assert!(WindowRim::INACTIVE_DARK.top >= WindowRim::INACTIVE_DARK.bottom);
        assert!(WindowShadow::ACTIVE_DARK.outline >= 0.90);
        assert!(WindowShadow::INACTIVE_DARK.outline >= 0.60);
        assert!(WindowRim::INACTIVE_DARK.bottom > 0.0);
    }
    assert_eq!(WindowShadow::of(true, false), WindowShadow::ACTIVE);
    assert_eq!(WindowShadow::of(false, false), WindowShadow::INACTIVE);
    assert_eq!(WindowShadow::of(true, true), WindowShadow::ACTIVE_DARK);
    assert_eq!(WindowShadow::of(false, true), WindowShadow::INACTIVE_DARK);
    assert_eq!(WindowRim::of(true, false), WindowRim::ACTIVE);
    assert_eq!(WindowRim::of(false, false), WindowRim::INACTIVE);
    assert_eq!(WindowRim::of(true, true), WindowRim::ACTIVE_DARK);
    assert_eq!(WindowRim::of(false, true), WindowRim::INACTIVE_DARK);

    let dark_ground = dark().dialog.background;
    let active_dark_mid = f32::midpoint(WindowRim::ACTIVE_DARK.top, WindowRim::ACTIVE_DARK.bottom);
    let inactive_dark_mid = f32::midpoint(
        WindowRim::INACTIVE_DARK.top,
        WindowRim::INACTIVE_DARK.bottom,
    );
    let dark_active = composite_over(white(active_dark_mid), dark_ground);
    let dark_active_bottom = composite_over(white(WindowRim::ACTIVE_DARK.bottom), dark_ground);
    let dark_inactive = composite_over(white(inactive_dark_mid), dark_ground);
    let dark_inactive_bottom = composite_over(white(WindowRim::INACTIVE_DARK.bottom), dark_ground);
    let light_active_mid = f32::midpoint(WindowRim::ACTIVE.top, WindowRim::ACTIVE.bottom);
    let light_active = composite_over(white(light_active_mid), WHITE);

    assert!(
        dark_active[0] > dark_inactive[0] && dark_inactive[0] > dark_ground[0],
        "unfocused inner rim must soften while staying visible over dark ground"
    );
    assert!(
        contrast_ratio(dark_active, dark_ground) >= 3.0
            && contrast_ratio(dark_active_bottom, dark_ground) >= 2.5,
        "focused dark inner rim must stay legible along sides ({:.2}) and bottom ({:.2})",
        contrast_ratio(dark_active, dark_ground),
        contrast_ratio(dark_active_bottom, dark_ground),
    );
    assert!(
        contrast_ratio(dark_inactive_bottom, dark_ground) >= 1.65,
        "unfocused dark inner rim bottom must remain legible ({:.2})",
        contrast_ratio(dark_inactive_bottom, dark_ground),
    );
    assert_eq!(
        light_active, WHITE,
        "white inner rim over white window must vanish naturally"
    );

    let light_style = Style::new(Choices::default());
    let dark_style = dark();
    assert_eq!(light_style.floating_rim(), SurfaceRim::floating(false));
    assert_eq!(dark_style.floating_rim(), SurfaceRim::floating(true));
    assert_eq!(
        light_style.floating_rim().outer_color(),
        black(WindowShadow::ACTIVE.outline)
    );
    assert_eq!(
        dark_style.floating_rim().outer_color(),
        black(WindowShadow::ACTIVE_DARK.outline)
    );
    assert_eq!(
        dark_style.floating_rim().inner_top(),
        white(WindowRim::ACTIVE_DARK.top)
    );
    assert_eq!(
        dark_style.floating_rim().inner_bottom(),
        white(WindowRim::ACTIVE_DARK.bottom)
    );
}
