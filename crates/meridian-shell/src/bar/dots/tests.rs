use meridian_toolkit::{
    Context, Paint, Widget, WidgetLayout, WidgetLook, empty,
    style::{Choices, Scheme, Style},
    surface::{Component, Surface, WindowOptions, window},
    testing::Driver,
};

use super::accent_for;
use crate::edge::{Look, Shade};

fn resolve_color(paint: Paint, choices: Choices) -> [f32; 4] {
    struct Swatch(Choices, Paint);

    impl Component for Swatch {
        type Message = ();

        fn choices(&self, _session: Choices) -> Choices {
            self.0
        }

        fn update(&mut self, (): ()) {}

        fn view(&self, _: &Context) -> Vec<Surface<()>> {
            let chip = empty().min_size(24.0, 24.0).background(self.1).key("chip");
            vec![window("swatch", WindowOptions::default(), chip)]
        }
    }

    let driver = Driver::with_size(64.0, 64.0, move |_| Swatch(choices, paint));
    driver
        .drawn_background_of_key("chip")
        .expect("resolved swatch fill")
        .color
}

#[test]
fn plateless_bar_dots_adapt_accent_to_backdrop_shade_instead_of_scheme() {
    let light_choices = Choices {
        scheme: Scheme::Light,
        glass: true,
        ..Choices::default()
    };
    let dark_choices = Choices {
        scheme: Scheme::Dark,
        glass: true,
        ..Choices::default()
    };
    let light_scheme = Style::new(light_choices);
    let dark_scheme = Style::new(dark_choices);

    // Transparent bar over dark wallpaper in Light scheme must resolve to light
    // dark-backdrop glass accent, not scheme-locked dark ink accent.
    let on_dark = resolve_color(
        accent_for(Look::Transparent, Shade::Dark, false),
        light_choices,
    );
    assert_eq!(
        on_dark,
        light_scheme.for_glass_polarity(false).glass_accent().color
    );
    assert_ne!(
        on_dark,
        light_scheme.glass_accent().color,
        "plateless bar over dark backdrop must not stay scheme-locked to Light scheme"
    );

    // Transparent bar over light wallpaper in Dark scheme must resolve to dark
    // light-backdrop glass accent.
    let on_light = resolve_color(
        accent_for(Look::Transparent, Shade::Light, false),
        dark_choices,
    );
    assert_eq!(
        on_light,
        dark_scheme.for_glass_polarity(true).glass_accent().color
    );

    // Untinted AppColor behaves like Transparent; tinted AppColor and Solid
    // bars inherit Foreground(1.0) so dots never clash with arbitrary fills.
    assert_eq!(
        resolve_color(
            accent_for(Look::AppColor, Shade::Dark, false),
            light_choices
        ),
        on_dark
    );
    assert_eq!(
        accent_for(Look::AppColor, Shade::Dark, true),
        Paint::Foreground(1.0)
    );
    assert_eq!(
        accent_for(Look::Solid([0.1, 0.2, 0.8, 1.0]), Shade::Dark, false),
        Paint::Foreground(1.0)
    );

    // Glass and Scheme bars keep semantic ACCENT_TEXT.
    assert_eq!(
        resolve_color(accent_for(Look::Floating, Shade::Dark, false), dark_choices),
        dark_scheme.glass_accent().color
    );
}
