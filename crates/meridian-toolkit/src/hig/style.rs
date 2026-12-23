use super::{Cited, cast, hex, millis, px, share};
use meridian_motion::{SHAKE, SPRING_LOADING, Spring};
use meridian_style::{
    AVATARS, Color, DIM, DISABLED, LINE, Style, Tier, WINDOW_RADIUS, WindowShadow,
};
use meridian_text::Font;

pub(super) fn collect(
    cited: &mut Cited,
    light: &Style,
    dark: &Style,
    accents: &[(&str, u32)],
    max_surface_tint: f32,
) {
    colour(cited, light, dark, accents, max_surface_tint);
    glass(cited, light, dark);
    type_and_motion(cited);
}

fn colour(
    cited: &mut Cited,
    light: &Style,
    dark: &Style,
    presets: &[(&str, u32)],
    max_surface_tint: f32,
) {
    let accents: Vec<Vec<String>> = presets
        .iter()
        .map(|&(preset_name, color)| {
            let mut name = preset_name.to_owned();
            name[..1].make_ascii_uppercase();
            vec![name, hex(rgb(color))]
        })
        .collect();
    cited.table("accents", &["Accent", "Colour"], &accents);
    cited.value(
        "accent-default",
        "The accent a session starts with",
        hex(light.accent.background),
    );
    let form = |name: &str, light: Color, dark: Color| vec![name.to_owned(), hex(light), hex(dark)];
    cited.table(
        "accent-forms",
        &["Form", "Light", "Dark"],
        &[
            form("Fill", light.accent.background, dark.accent.background),
            form("Button", light.accent.button, dark.accent.button),
            form("Soft", light.accent.soft, dark.accent.soft),
            form("Standing alone", light.accent.color, dark.accent.color),
        ],
    );
    signals_and_surfaces(cited, light, dark, max_surface_tint);
    shades(cited, light, dark);
}

fn signals_and_surfaces(cited: &mut Cited, light: &Style, dark: &Style, max_surface_tint: f32) {
    let signals = [
        ("Destructive", light.destructive, dark.destructive),
        ("Success", light.success, dark.success),
        ("Warning", light.warning, dark.warning),
        ("Error", light.error, dark.error),
    ];
    let signals: Vec<Vec<String>> = signals
        .into_iter()
        .map(|(name, light, dark)| {
            vec![
                name.to_owned(),
                hex(light.background),
                hex(light.color),
                hex(dark.background),
                hex(dark.color),
            ]
        })
        .collect();
    cited.table(
        "signals",
        &[
            "Colour",
            "Light fill",
            "Light, standing alone",
            "Dark fill",
            "Dark, standing alone",
        ],
        &signals,
    );
    let surface = |name: &str, light: (Color, Color), dark: (Color, Color)| {
        vec![
            name.to_owned(),
            format!("{}, text {}", hex(light.0), hex(light.1)),
            format!("{}, text {}", hex(dark.0), hex(dark.1)),
        ]
    };
    cited.value(
        "surface-tint",
        "How much of the accent tinted surfaces take at most",
        share(max_surface_tint),
    );
    cited.table(
        "surfaces",
        &["Surface", "Light", "Dark"],
        &[
            surface(
                "Window's ground",
                (light.dialog.background, light.dialog.foreground),
                (dark.dialog.background, dark.dialog.foreground),
            ),
            surface(
                "Sidebar",
                (light.sidebar.background, light.sidebar.foreground),
                (dark.sidebar.background, dark.sidebar.foreground),
            ),
            surface(
                "Raised",
                (light.card.background, light.card.foreground),
                (dark.card.background, dark.card.foreground),
            ),
            surface(
                "Overlay",
                (light.overlay.background, light.overlay.foreground),
                (dark.overlay.background, dark.overlay.foreground),
            ),
            vec![
                "Segmented control's thumb".to_owned(),
                hex(light.thumb),
                hex(dark.thumb),
            ],
        ],
    );
}

fn shades(cited: &mut Cited, light: &Style, dark: &Style) {
    cited.value("dim", "How much of its color secondary text is", share(DIM));
    cited.value(
        "line",
        "How much of the text's color a hairline is",
        share(LINE),
    );
    cited.value(
        "disabled",
        "How much of its color what cannot be used is",
        share(DISABLED),
    );
    let (page, dark_page, glass, row) = (
        light.controls(false),
        dark.controls(false),
        light.controls(true),
        light.list_row(),
    );
    let shades = [
        ("At rest", page.fill, dark_page.fill, glass.fill, row.fill),
        (
            "Under the pointer",
            page.hover,
            dark_page.hover,
            glass.hover,
            row.hover,
        ),
        (
            "Pressed",
            page.pressed,
            dark_page.pressed,
            glass.pressed,
            row.pressed,
        ),
    ];
    let shades: Vec<Vec<String>> = shades
        .into_iter()
        .map(|(state, page, dark_page, glass, row)| {
            vec![
                state.to_owned(),
                share(page),
                share(dark_page),
                share(glass),
                share(row),
            ]
        })
        .collect();
    cited.table(
        "control-shades",
        &[
            "State",
            "Control on a page, light",
            "Control on a page, dark",
            "Control on glass",
            "Row of a card list",
        ],
        &shades,
    );
    let (_, width) = light.focus_ring();
    cited.value("focus-ring-width", "The focus ring's width", px(width));
    cited.value(
        "item-hover",
        "How much of the accent's soft tint an item of many is under the pointer",
        share(crate::controls::WASH_HOVER),
    );
    cited.value(
        "item-chosen-hover",
        "How much of the accent's soft tint a chosen item of many is under the pointer",
        share(crate::controls::WASH_CHOSEN_HOVER),
    );
    cited.value(
        "selection-accent",
        "How much of the accent selected text is drawn over",
        share(light.selection()[3]),
    );
    cited.value(
        "avatar-colours",
        "How many colors avatars without a picture are painted in",
        AVATARS.len().to_string(),
    );
}

fn glass(cited: &mut Cited, light: &Style, dark: &Style) {
    let tiers = [
        ("Bar, dock, pill", Tier::Bar),
        ("Card", Tier::Card),
        ("Menu, tooltip", Tier::Menu),
        ("Dialog", Tier::Dialog),
        ("All of the screen", Tier::Backdrop),
    ];
    let rows: Vec<Vec<String>> = tiers
        .iter()
        .map(|&(name, tier)| {
            let (light, dark) = (light.glass(tier), dark.glass(tier));
            vec![
                name.to_owned(),
                light.frost.to_string(),
                hex(light.fill),
                hex(dark.fill),
            ]
        })
        .collect();
    cited.table(
        "glass-tiers",
        &["Tier", "Frost", "Light fill", "Dark fill"],
        &rows,
    );
    cited.value(
        "glass-chosen",
        "How much of the accent a chosen control set into glass is",
        share(light.glass(Tier::Card).accent[3]),
    );
    let shadows = &light.shadows;
    let rows = [
        ("Bar, pill, menu", shadows.bar),
        ("Card", shadows.card),
        ("Dialog", shadows.dialog),
    ];
    let rows: Vec<Vec<String>> = rows
        .into_iter()
        .map(|(name, shadow)| [vec![name.to_owned()], cast(shadow)].concat())
        .collect();
    cited.table("shadows", &["Casts", "Down", "Blur", "Black"], &rows);
    cited.value(
        "window-radius",
        "How round a window's corners are",
        px(WINDOW_RADIUS),
    );
    let layers = |name: &str, shadow: WindowShadow| -> Vec<Vec<String>> {
        shadow
            .layers
            .iter()
            .map(|layer| {
                vec![
                    name.to_owned(),
                    px(layer.spread),
                    px(layer.deviation),
                    share(layer.alpha),
                ]
            })
            .collect()
    };
    cited.table(
        "window-shadow",
        &["Window", "Grown by", "Blurred by", "Black"],
        &[
            layers("With the focus", WindowShadow::ACTIVE),
            layers("Without it", WindowShadow::INACTIVE),
        ]
        .concat(),
    );
    let (on_light, on_dark) = (light.tile_on(), dark.tile_on());
    cited.value(
        "tile-on-light",
        "How much of the accent a tile that is on is, light",
        share(on_light.fill[3] / light.accent.color[3]),
    );
    cited.value(
        "tile-on-dark",
        "How much of the accent a tile that is on is, dark",
        share(on_dark.fill[3] / dark.accent.color[3]),
    );
    let (lit, _) = light.lit();
    cited.value(
        "lit",
        "How much of the accent what is lit on glass is",
        share(lit.fill[3] / light.accent.color[3]),
    );
}

fn type_and_motion(cited: &mut Cited) {
    let fonts = [
        ("Body text", Font::BODY),
        (
            "Headings, a section's title, a page's on the toolbar",
            Font::HEADING,
        ),
        ("A card's, an alert's or an empty page's title", Font::TITLE),
        ("Captions, a row's subtitle", Font::SMALL),
    ];
    let fonts: Vec<Vec<String>> = fonts
        .into_iter()
        .map(|(use_, font)| {
            // A description leaves the regular weight unwritten.
            let written = font.to_string();
            let written = if written.starts_with(|c: char| c.is_ascii_digit()) {
                format!("Regular {written}")
            } else {
                written
            };
            vec![use_.to_owned(), written]
        })
        .collect();
    cited.table("fonts", &["Text", "Weight and size"], &fonts);
    let springs = [
        (
            "Quick",
            Spring::QUICK,
            "Hovering, pressing, a small thing changing",
        ),
        ("Swift", Spring::SWIFT, "Menus, popovers and what leaves"),
        ("Smooth", Spring::SMOOTH, "Windows, cards, pages"),
        ("Slow", Spring::SLOW, "What takes the whole screen"),
    ];
    let springs: Vec<Vec<String>> = springs
        .into_iter()
        .map(|(name, spring, use_)| {
            vec![
                name.to_owned(),
                millis(spring),
                format!("{} ms", spring.settled_millis()),
                use_.to_owned(),
            ]
        })
        .collect();
    cited.table(
        "springs",
        &["Spring", "Response", "Settled", "For"],
        &springs,
    );
    cited.value(
        "shake",
        "How long a shake lasts, as a wrong password shakes its field",
        format!("{} ms", SHAKE.as_millis()),
    );
    cited.value(
        "spring-loading",
        "How long what is dragged rests over a place before it opens",
        format!("{} ms", SPRING_LOADING.as_millis()),
    );
}

fn rgb(color: u32) -> Color {
    let channel = |shift: u32| ((color >> shift) & 0xff) as f32 / 255.0;
    [channel(16), channel(8), channel(0), 1.0]
}
