use super::*;
use crate::{compositor::RectangleKind, settings::Look};

#[test]
fn a_blur_region_of_many_rectangles_is_capped_within_the_surface() {
    let mut ops: Vec<(RectangleKind, Rectangle<i32, Logical>)> = (0..1024)
        .map(|at| {
            let x = (at % 32) * 2;
            let y = (at / 32) * 2;
            (
                RectangleKind::Add,
                Rectangle::new((x, y).into(), (1, 1).into()),
            )
        })
        .collect();
    ops.push((
        RectangleKind::Add,
        Rectangle::new((-20, 0).into(), (20, 20).into()),
    ));
    ops.push((
        RectangleKind::Subtract,
        Rectangle::new((0, 0).into(), (10, 10).into()),
    ));
    let region = RegionAttributes::from_ops(ops);
    let surface = Rectangle::from_size((400, 300).into());
    let shapes = blurred(&region, surface.size);
    assert_ne!(shapes, []);
    assert!(
        shapes.len() <= MAX_BLUR_SHAPES,
        "{} blur shapes",
        shapes.len()
    );
    assert!(
        shapes
            .iter()
            .all(|shape| surface.contains_rect(shape.rect) && region.contains(shape.rect.loc))
    );
}

#[test]
fn the_accent_is_laid_over_glass_s_tint_but_not_its_rims() {
    let mut look = Look {
        dark: true,
        accent: 0x1f9e7a,
        glass_tint: 0.0,
        ..Look::default()
    };
    let plain = CardGlass::for_look(&look);
    let untinted = CardGlass::for_look(&Look {
        dark: true,
        glass_tint: 0.0,
        ..Look::default()
    });
    assert_eq!(
        plain.tint.map(f32::to_bits),
        untinted.tint.map(f32::to_bits)
    );
    look.glass_tint = meridian_accent::glass_tint(1.0);
    let tinted = CardGlass::for_look(&look);
    for (plain, tinted) in [(plain.tint, tinted.tint), (plain.backdrop, tinted.backdrop)] {
        assert!(tinted[3] > plain[3]);
        assert!(tinted[1] > tinted[0] && tinted[1] > plain[1]);
    }
    assert_eq!(
        plain.inset_rim.map(f32::to_bits),
        tinted.inset_rim.map(f32::to_bits)
    );
    assert_eq!(
        plain.plain_rim.map(f32::to_bits),
        tinted.plain_rim.map(f32::to_bits)
    );
    assert_eq!(
        plain.plain.map(f32::to_bits),
        tinted.plain.map(f32::to_bits)
    );
}

#[test]
fn card_glass_cache_reuses_hits_and_invalidates_per_look_field() {
    let mut look = Look::default();
    let light = CardGlass::for_look(&look);
    assert_eq!(light, CardGlass::of(false));
    assert_eq!(CardGlass::for_look(&look), light);

    look.dark = true;
    let dark = CardGlass::for_look(&look);
    assert_eq!(dark, CardGlass::of(true));
    assert_ne!(dark, light);
    assert_eq!(dark.tint, [0.0; 4]);
    assert_eq!(dark.bar_tint, [0.0; 4]);
    assert!(light.tint[3] > 0.0);
    assert!(light.bar_tint[3] > 0.0);
    assert_eq!(CardGlass::for_look(&look), dark);

    look.glass_tint = meridian_accent::glass_tint(1.0);
    let glass_tinted = CardGlass::for_look(&look);
    assert_ne!(
        glass_tinted.tint.map(f32::to_bits),
        dark.tint.map(f32::to_bits)
    );
    assert_eq!(CardGlass::for_look(&look), glass_tinted);

    look.accent = 0x1f9e7a;
    let reaccented = CardGlass::for_look(&look);
    assert_ne!(
        reaccented.tint.map(f32::to_bits),
        glass_tinted.tint.map(f32::to_bits)
    );
    assert_eq!(CardGlass::for_look(&look), reaccented);

    look.surface_tint = meridian_accent::surface_tint(1.0);
    let surface_tinted = CardGlass::for_look(&look);
    assert_ne!(
        surface_tinted.plain.map(f32::to_bits),
        reaccented.plain.map(f32::to_bits)
    );
    assert_eq!(CardGlass::for_look(&look), surface_tinted);

    look.dark = false;
    look.glass_tint = 0.0;
    look.glass_clarity = 0.0;
    let frosted = CardGlass::for_look(&look);
    look.glass_clarity = 1.0;
    let clear = CardGlass::for_look(&look);
    assert!(frosted.tint[3] > clear.tint[3] && clear.tint[3] > 0.0);
    let expected_clear = premultiplied(
        Style::new(Choices {
            scheme: Scheme::Light,
            accent: look.accent,
            glass_tint: look.glass_tint,
            glass_clarity: 1.0,
            surface_tint: look.surface_tint,
            ..Choices::default()
        })
        .glass(Tier::Bar)
        .fill,
    );
    assert_eq!(
        clear.tint.map(f32::to_bits),
        expected_clear.map(f32::to_bits)
    );
}

#[test]
fn card_glass_uses_dark_style_when_shell_dark_is_set_in_light_mode() {
    use crate::{settings::Desktop, state::Shell};

    let light = Look {
        dark: false,
        shell_dark: false,
        ..Look::default()
    };
    let light_shell_dark = Shell::new(Desktop {
        glass: false,
        look: Look {
            dark: false,
            shell_dark: true,
            ..Look::default()
        },
        ..Desktop::default()
    });
    let light_shell_dark_glass = Shell::new(Desktop {
        glass: true,
        look: Look {
            dark: false,
            shell_dark: true,
            ..Look::default()
        },
        ..Desktop::default()
    });
    let dark = Look {
        dark: true,
        shell_dark: false,
        ..Look::default()
    };

    assert_eq!(CardGlass::for_look(&light), CardGlass::of(false));
    assert_eq!(
        CardGlass::for_look(&light_shell_dark.desktop.look),
        CardGlass::of(true)
    );
    assert_eq!(
        CardGlass::for_look(&light_shell_dark_glass.desktop.look),
        CardGlass::of(true)
    );
    assert_eq!(CardGlass::for_look(&dark), CardGlass::of(true));
}
