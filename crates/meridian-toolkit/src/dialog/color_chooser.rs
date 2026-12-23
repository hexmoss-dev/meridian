use meridian_motion::Spring;

use super::dialog;
use crate::access::Role;
use crate::button::button;
use crate::i18n::tr;
use crate::paint;
use crate::view::{
    Align, Insets, Keysym, Paint, View, Widget, WidgetAccess, WidgetInput, WidgetLayout,
    WidgetLook, WidgetMotion, empty, entry, grid, icon, overlay,
};

pub(super) const PALETTE: [[u32; 5]; 9] = [
    [0x99c1f1, 0x62a0ea, 0x3584e4, 0x1c71d8, 0x1a5fb4],
    [0x8ff0a4, 0x57e389, 0x33d17a, 0x2ec27e, 0x26a269],
    [0xf9f06b, 0xf8e45c, 0xf6d32d, 0xf5c211, 0xe5a50a],
    [0xffbe6f, 0xffa348, 0xff7800, 0xe66100, 0xc64600],
    [0xf66151, 0xed333b, 0xe01b24, 0xc01c28, 0xa51d2d],
    [0xdc8add, 0xc061cb, 0x9141ac, 0x813d9c, 0x613583],
    [0xcdab8f, 0xb5835a, 0x986a44, 0x865e3c, 0x63452c],
    [0xffffff, 0xf6f5f4, 0xdeddda, 0xc0bfbc, 0x9a9996],
    [0x77767b, 0x5e5c64, 0x3d3846, 0x241f31, 0x000000],
];
pub(super) const SWATCH: f32 = 36.0;
const SWATCH_SPACING: f32 = 6.0;

/// `color` as `#rrggbb`.
pub fn hex(color: u32) -> String {
    format!("#{:06x}", color & 0x00ff_ffff)
}

/// A color written `#rrggbb`, `rrggbb`, `#rgb`, or `rgb`.
pub fn parse_hex(text: &str) -> Option<u32> {
    let trimmed = text.trim();
    let digits = trimmed.strip_prefix('#').unwrap_or(trimmed);
    if !digits.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    match digits.len() {
        6 => u32::from_str_radix(digits, 16).ok(),
        3 => {
            let short = u32::from_str_radix(digits, 16).ok()?;
            let red = (short >> 8) & 0xf;
            let green = (short >> 4) & 0xf;
            let blue = short & 0xf;
            Some(((red * 0x11) << 16) | ((green * 0x11) << 8) | (blue * 0x11))
        }
        _ => None,
    }
}

/// `color`, `0xrrggbb`, as 0..1 RGBA.
pub fn color_of(color: u32) -> [f32; 4] {
    let [_, red, green, blue] = color.to_be_bytes();
    let channel = |value: u8| f32::from(value) / 255.0;
    [channel(red), channel(green), channel(blue), 1.0]
}

/// A dialog titled `title` offering the palette's colors and one typed,
/// `text` as typed so far; the one `chosen` ticked. A color pressed, or
/// one typed and entered, tells `picked`.
#[track_caller]
pub fn color_chooser<M: Clone + 'static>(
    title: impl Into<String>,
    chosen: Option<u32>,
    text: &str,
    edited: impl Fn(String) -> M + 'static,
    picked: impl Fn(u32) -> M,
    close: M,
) -> View<M> {
    let swatches = PALETTE.iter().enumerate().flat_map(|(column, shades)| {
        let picked = &picked;
        shades.iter().enumerate().map(move |(at, &color)| {
            let tick = (chosen == Some(color)).then(|| {
                let light = meridian_style::contrast_ratio([1.0; 4], color_of(color)) < 3.0;
                icon("object-select-symbolic", 16.0)
                    .foreground(if light {
                        [0.0, 0.0, 0.0, 0.8]
                    } else {
                        [1.0, 1.0, 1.0, 1.0]
                    })
                    .fade_transition(Spring::QUICK)
                    .align(Align::Center, Align::Center)
            });
            overlay(tick)
                .min_size(0.0, SWATCH)
                .radius(meridian_style::control_radius(SWATCH))
                .background(color_of(color))
                .border(1.0, Paint::Foreground(0.15))
                .press_scale()
                .tooltip(hex(color))
                .on_press(picked(color))
                .role(Role::RadioButton)
                .toggled(chosen == Some(color))
                .cell(column, at, 1, 1)
                .key(color)
        })
    });
    let metrics = crate::density::density_metrics();
    let typed = parse_hex(text);
    let invalid = !text.trim().is_empty() && typed.is_none();
    let mut field = crate::overlay![
        entry(text)
            .placeholder("#rrggbb")
            .on_input(edited)
            .align(Align::Fill, Align::Center)
            .margin(Insets::x(crate::rows::SPIN_BUTTON_TEXT))
    ]
    .min_size(0.0, metrics.regular_button)
    .radius(metrics.regular_button_radius)
    .clip()
    .background(Paint::Foreground(0.1))
    .focus_within()
    .expand_width()
    .key("field");
    if invalid {
        field = field.border(1.0, paint::DESTRUCTIVE);
    }
    let preview = empty()
        .min_size(metrics.regular_button, metrics.regular_button)
        .radius(metrics.regular_button_radius)
        .background(typed.map_or([0.0; 4], color_of))
        .border(1.0, Paint::Foreground(0.15))
        .color_transition(Spring::QUICK)
        .key("preview");
    let entered = typed.map(&picked);
    let apply = match entered.clone() {
        Some(msg) => button(tr!("apply")).suggested().on_press(msg),
        None => button(tr!("apply"))
            .suggested()
            .enabled(false)
            .role(Role::Button),
    }
    .key("apply");
    let custom = crate::row![preview, field, apply]
        .spacing(6.0)
        .on_key(move |keystroke| {
            (keystroke.pressed && matches!(keystroke.keysym, Keysym::Return | Keysym::KP_Enter))
                .then(|| entered.clone())
                .flatten()
        });
    let content = crate::column![
        grid(swatches)
            .spacing(SWATCH_SPACING)
            .grid_homogeneous(true, false)
            .align(Align::Fill, Align::Start)
            .key("palette"),
        custom.key("custom"),
    ]
    .spacing(18.0)
    .margin(Insets {
        top: 6.0,
        right: 18.0,
        bottom: 18.0,
        left: 18.0,
    });
    let columns = PALETTE.len() as f32;
    let width = columns * SWATCH + (columns - 1.0) * SWATCH_SPACING + 2.0 * 18.0;
    dialog(title, close, content).width(width).into()
}
