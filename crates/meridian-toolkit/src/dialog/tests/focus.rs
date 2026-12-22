use meridian_style::{Choices, Style};

use super::{center_of, click_surface, keyed, laid_out_root};
use crate::view::View;

#[test]
fn lightbox_chrome_pills_absorb_presses_while_exposed_scrim_dismisses() {
    use meridian_style::Tier;

    use crate::{
        Align, Insets, Widget, WidgetInput, WidgetLayout, WidgetLook, capsule, icon_button,
        input::Fingers,
        pill,
        view::{WidgetMaterial, empty, label},
    };

    #[derive(Debug, Clone, PartialEq, Eq)]
    enum Event {
        CloseScrim,
        CloseButton,
        Play,
    }

    let style = Style::new(Choices::default());
    let top = crate::row![
        crate::overlay![
            pill(label("photo.jpg"), Insets::xy(12.0, 0.0))
                .align(Align::Start, Align::Center)
                .key("title-pill")
        ]
        .expand_width(),
        capsule([icon_button("window-close-symbolic", "Close")
            .small()
            .flat()
            .on_press(Event::CloseButton)
            .key("close-btn")])
        .key("close-pill"),
    ]
    .spacing(8.0)
    .align(Align::Fill, Align::Center)
    .margin(Insets::xy(12.0, 10.0));

    let bottom = crate::overlay![
        crate::row![
            icon_button("media-playback-start-symbolic", "Play")
                .flat()
                .on_press(Event::Play)
                .key("play-btn"),
            label("0:04").key("duration"),
        ]
        .spacing(10.0)
        .align(Align::Fill, Align::Center)
        .margin(Insets::xy(12.0, 6.0))
    ]
    .part(Tier::Menu)
    .radius(14.0)
    .clamp(280.0, 280.0)
    .align(Align::Fill, Align::End)
    .margin(Insets::xy(16.0, 16.0))
    .key("controls-pill");

    let view: View<Event> = super::super::lightbox(
        empty()
            .min_size(120.0, 80.0)
            .align(Align::Center, Align::Center),
        Event::CloseScrim,
    )
    .top(top)
    .bottom(bottom)
    .into();
    let mut root = crate::draw::drawn(view.styled_in(&style), 600.0, 400.0);
    let mut fingers = Fingers::default();

    let title_pt = center_of(&root, "title-pill");
    let duration_pt = center_of(&root, "duration");
    let play_pt = center_of(&root, "play-btn");
    let close_pt = center_of(&root, "close-btn");
    assert_eq!(click_surface(&mut fingers, &mut root, title_pt), []);
    assert_eq!(click_surface(&mut fingers, &mut root, duration_pt), []);
    assert_eq!(
        click_surface(&mut fingers, &mut root, play_pt),
        [Event::Play]
    );
    assert_eq!(
        click_surface(&mut fingers, &mut root, close_pt),
        [Event::CloseButton]
    );
    assert_eq!(
        click_surface(&mut fingers, &mut root, (300.0, title_pt.1)),
        [Event::CloseScrim]
    );
    assert_eq!(
        click_surface(&mut fingers, &mut root, (20.0, duration_pt.1)),
        [Event::CloseScrim]
    );
}

#[test]
fn color_chooser_scales_swatches_within_narrow_bottom_sheet_without_clipping() {
    for (width, corner_scale) in [(360.0, 1.0), (320.0, 1.0), (360.0, 2.0), (600.0, 1.0)] {
        let style = Style::new(Choices {
            corner_scale,
            ..Choices::default()
        });
        let view: View<()> =
            super::super::color_chooser("Color", None, "#3584e4", |_| (), |_| (), ());
        let root = laid_out_root(view, &style, width, 600.0);
        let sheet = &root.children[1];
        let palette = keyed(&root, crate::view::Key::of("palette")).expect("palette grid");
        if width < 456.0 {
            let inset = crate::app_window::window_inset(corner_scale);
            assert!(
                (sheet.place.width - (width - 2.0 * inset)).abs() < 0.5,
                "width={width}: expected bottom sheet width {}, got {}",
                width - 2.0 * inset,
                sheet.place.width
            );
        }
        assert!(
            palette.place.width <= sheet.place.width + 0.5,
            "width={width} scale={corner_scale}: palette ({}) must fit inside sheet ({})",
            palette.place.width,
            sheet.place.width
        );
        assert_eq!(palette.children.len(), 45);
        for swatch in &palette.children {
            assert!(
                swatch.place.x >= -0.5
                    && swatch.place.x + swatch.place.width <= palette.place.width + 0.5,
                "width={width} scale={corner_scale}: swatch {:?} clips outside palette width {}",
                swatch.place,
                palette.place.width
            );
            assert!(
                swatch.place.width >= 16.0,
                "swatch width too small: {:?}",
                swatch.place
            );
            if width >= 600.0 {
                assert!(
                    (swatch.place.width - super::super::SWATCH).abs() < 0.5
                        && (swatch.place.height - super::super::SWATCH).abs() < 0.5,
                    "wide color_chooser must keep {}x{} swatches, got {:?}",
                    super::super::SWATCH,
                    super::super::SWATCH,
                    swatch.place
                );
            }
        }
    }
}

#[test]
fn color_chooser_tick_uses_wcag_luminance_for_bright_and_dark_swatches() {
    use crate::view::Key;

    let style = Style::new(Choices::default());
    let tick_color = |hex: u32| -> [f32; 4] {
        let chooser = super::super::color_chooser("Color", Some(hex), "", |_| (), |_| (), ());
        let root = crate::draw::drawn_in_style(chooser, &style, 600.0, 600.0);
        let swatch = keyed(&root, Key::of(hex)).expect("selected swatch");
        let tick = swatch
            .children
            .first()
            .expect("selected swatch has tick icon");
        match tick.look.foreground {
            Some(crate::view::Paint::Color(color)) => color,
            other => panic!("expected explicit Paint::Color tick foreground, got {other:?}"),
        }
    };

    for bright in [0xf6d32d, 0xf5c211, 0xe5a50a, 0x57e389, 0x33d17a, 0xffa348] {
        assert_eq!(
            tick_color(bright),
            [0.0, 0.0, 0.0, 0.8],
            "bright swatch #{bright:06x} must use dark checkmark ink"
        );
    }
    for dark in [0x1c71d8, 0xc01c28, 0x241f31] {
        assert_eq!(
            tick_color(dark),
            [1.0, 1.0, 1.0, 1.0],
            "dark swatch #{dark:06x} must use white checkmark ink"
        );
    }
    for color in super::super::PALETTE.into_iter().flatten() {
        assert_eq!(
            tick_color(color),
            meridian_accent::foreground_rgba(color),
            "palette swatch #{color:06x} must match meridian_accent::foreground_rgba"
        );
    }
}

#[test]
fn parse_hex_accepts_short_and_long_formats_and_rejects_malformed() {
    assert_eq!(super::super::parse_hex("#1c71d8"), Some(0x1c71d8));
    assert_eq!(super::super::parse_hex("1c71d8"), Some(0x1c71d8));
    assert_eq!(super::super::parse_hex(" #F0A "), Some(0xff00aa));
    assert_eq!(super::super::parse_hex("369"), Some(0x336699));
    assert_eq!(super::super::parse_hex("#000"), Some(0x000000));
    assert_eq!(super::super::parse_hex("#fff"), Some(0xffffff));

    for bad in [
        "", "   ", "#", "##fff", "+12", "+12345", "#12", "#1234", "#gggggg",
    ] {
        assert_eq!(super::super::parse_hex(bad), None, "must reject {bad:?}");
    }
}

#[test]
fn color_chooser_custom_hex_apply_button_and_invalid_border() {
    use crate::view::Key;

    let style = Style::new(Choices::default());
    let build = |text: &str| {
        let chooser = super::super::color_chooser("Color", None, text, |_| 0_u32, |c| c, 0_u32);
        crate::draw::drawn_in_style(chooser, &style, 500.0, 500.0)
    };

    // Empty input: disabled Apply without double-dimming, no destructive border.
    let empty_root = build("");
    let empty_field = keyed(&empty_root, Key::of("field")).expect("hex field");
    let empty_apply = keyed(&empty_root, Key::of("apply")).expect("apply button");
    assert!(empty_field.look.border.is_none());
    assert!(empty_apply.handlers.insensitive());
    assert_eq!(empty_apply.look.opacity, 1.0);

    // Invalid non-empty input: destructive border on field, Apply stays disabled.
    for invalid in ["#zzz", "#1234", "##fff"] {
        let root = build(invalid);
        let field = keyed(&root, Key::of("field")).expect("hex field");
        let apply = keyed(&root, Key::of("apply")).expect("apply button");
        assert_eq!(
            field.look.border,
            Some((1.0, crate::view::Paint::Color(style.destructive.background))),
            "invalid hex {invalid:?} must show destructive border"
        );
        assert!(apply.handlers.insensitive());
        assert_eq!(apply.look.opacity, 1.0);
    }

    // Valid 3-digit and 6-digit hex: no error border, enabled Apply emits parsed color.
    for (input, expected) in [("#f0a", 0xff00aa_u32), ("1c71d8", 0x1c71d8_u32)] {
        let root = build(input);
        let field = keyed(&root, Key::of("field")).expect("hex field");
        let apply = keyed(&root, Key::of("apply")).expect("apply button");
        assert!(field.look.border.is_none());
        assert!(!apply.handlers.insensitive());
        let press = apply
            .handlers
            .get()
            .and_then(|h| h.press.as_ref())
            .expect("enabled apply button has press handler");
        assert_eq!(*press, expected);
    }
}
