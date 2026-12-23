use std::rc::Rc;

use meridian_config::groups;
use meridian_locale::tr;
use meridian_toolkit::{
    Align, BoxShadow, Insets, Paint, View, Widget, WidgetAccess, WidgetInput, WidgetLayout,
    WidgetLook,
    canvas::Point,
    color_of, column, empty, expander_row, icon, label, list_row, overlay, paint, parse_hex, row,
    section, slider,
    style::{Choices, Scheme, Style},
};

use super::{Appearance, Message, SWATCH, wallpaper::outlined};
use crate::{
    config,
    rows::{clock, schedule_subtitle},
    window::{Message as Shown, Ui},
};

const ACCENTS: [(groups::Accent, &str, u32); 8] = [
    (
        groups::Accent::Teal,
        meridian_locale::tr_noop!("teal"),
        0x0f8b8d,
    ),
    (
        groups::Accent::Blue,
        meridian_locale::tr_noop!("blue"),
        0x2f6fed,
    ),
    (
        groups::Accent::Violet,
        meridian_locale::tr_noop!("violet"),
        0x7856d8,
    ),
    (
        groups::Accent::Pink,
        meridian_locale::tr_noop!("pink"),
        0xd6406b,
    ),
    (
        groups::Accent::Orange,
        meridian_locale::tr_noop!("orange"),
        0xe0552b,
    ),
    (
        groups::Accent::Amber,
        meridian_locale::tr_noop!("amber"),
        0xc27c0e,
    ),
    (
        groups::Accent::Green,
        meridian_locale::tr_noop!("green"),
        0x4a8f3c,
    ),
    (
        groups::Accent::Slate,
        meridian_locale::tr_noop!("slate"),
        0x5f6b7a,
    ),
];
const SWATCH_SPACING: f32 = 6.0;
const ACCENT_ENDS: f32 = 15.0;
const SCHEDULE: &str = "dark-schedule";
const CARD_SPACING: f32 = 18.0;
const WINDOW: (f32, f32) = (76.0, 52.0);
const WINDOW_HEADER: f32 = 10.0;

impl Appearance {
    pub(super) fn style_group(&self, ui: &Ui) -> View<Shown> {
        let appearance = config::get::<groups::Appearance>();
        let surfaces = config::get::<groups::Surfaces>();
        let surface_tint = preview_surface_tint(&surfaces, ui.sliding("surface-tint-strength"));
        let dark_in_use = appearance.style == groups::Style::Dark;
        let (light, dark) = Self::set();
        let fill = parse_hex(&config::get::<groups::Wallpaper>().color).map(color_of);
        let card_height = ((self.width - CARD_SPACING) / 2.0 * 10.0 / 16.0).floor();
        let taken = config::get::<groups::WallpaperAccent>();
        let card = |is_dark: bool, uri: &str, title: String| {
            let accent = meridian_accent::resolve(
                appearance.accent_from_wallpaper,
                appearance.accent.name(),
                (&taken.light, &taken.dark),
                is_dark,
            );
            let style = Style::new(Choices {
                scheme: if is_dark { Scheme::Dark } else { Scheme::Light },
                accent,
                surface_tint,
                ..Choices::default()
            });
            let window = column![
                empty()
                    .min_size(0.0, WINDOW_HEADER)
                    .background(style.sidebar.background)
                    .key(("style-preview-header", is_dark)),
                empty()
                    .min_size(0.0, WINDOW.1 - WINDOW_HEADER)
                    .background(style.dialog.background)
                    .key(("style-preview-body", is_dark)),
            ]
            .min_size(WINDOW.0, 0.0)
            .radius(6.0)
            .clip()
            .box_shadow(BoxShadow {
                offset: Point { x: 0.0, y: 1.0 },
                blur: 4.0,
                spread: 0.0,
                color: [0.0, 0.0, 0.0, 0.35],
                inset: false,
            })
            .align(Align::Center, Align::Center);
            let preview = overlay![self.thumb(uri, uri, fill), window]
                .min_size(0.0, card_height)
                .radius(10.0)
                .clip();
            let preview = outlined(preview.into(), 10.0, 0.0, is_dark == dark_in_use);
            column![preview, label(title).align(Align::Center, Align::Center)]
                .spacing(8.0)
                .on_press(Shown::Appearance(Message::Style(is_dark)))
                .expand_width()
                .key(("style", is_dark))
        };
        let cards = row![
            card(false, &light, tr!("light")),
            card(true, &dark, tr!("dark")),
        ]
        .homogeneous()
        .spacing(CARD_SPACING);
        section(tr!("style")).content(cards).key("style").into()
    }

    pub(super) fn schedule_and_accent(ui: &Ui) -> View<Shown> {
        let appearance = config::get::<groups::Appearance>();
        let surfaces = config::get::<groups::Surfaces>();
        let scheduled = appearance.dark_style_scheduled;
        let subtitle = schedule_subtitle(
            scheduled,
            appearance.dark_style_from,
            appearance.dark_style_until,
        );
        let expanded = ui.is_expanded(SCHEDULE);
        let schedule = config::changing::<groups::Appearance>(move |appearance| {
            appearance.dark_style_scheduled = !scheduled;
        });
        let enable = if scheduled {
            schedule
        } else {
            Shown::Both(Rc::from([
                schedule,
                Shown::Expand(SCHEDULE.to_owned(), true),
            ]))
        };
        let from = clock(appearance.dark_style_from, |minutes| {
            config::changing::<groups::Appearance>(move |appearance| {
                appearance.dark_style_from = minutes;
            })
        });
        let until = clock(appearance.dark_style_until, |minutes| {
            config::changing::<groups::Appearance>(move |appearance| {
                appearance.dark_style_until = minutes;
            })
        });
        let rows = [
            expander_row(
                tr!("dark-style-on-a-schedule"),
                [
                    list_row(tr!("from")).suffix(from),
                    list_row(tr!("until")).suffix(until),
                ],
            )
            .on_expand(expanded, Shown::Expand(SCHEDULE.to_owned(), !expanded))
            .subtitle(subtitle)
            .enable_switch(scheduled, enable)
            .key(SCHEDULE)
            .into(),
            Self::accent_row(&appearance),
            config::switch::<groups::Surfaces>(
                |surfaces| &mut surfaces.tint,
                "surface-tint",
                tr!("tint-surfaces"),
                tr!("windows-sidebars-cards-and-menus-lean"),
            ),
            config::live_scale::<groups::Surfaces, _>(
                ui,
                |surfaces| &mut surfaces.tint_strength,
                "surface-tint-strength",
                tr!("surface-tint-strength"),
                tr!("from-just-seen-to-slight"),
                (0.0, 1.0),
            )
            .enabled(surfaces.tint),
            config::switch::<groups::Surfaces>(
                |surfaces| &mut surfaces.shadows,
                "surface-shadows",
                tr!("surface-shadows"),
                tr!("cards-sidebars-bars-and-menus-cast-a-soft-shadow"),
            ),
        ];
        section("").rows(rows).key("schedule").into()
    }

    fn accent_row(appearance: &groups::Appearance) -> View<Shown> {
        let from_wallpaper = appearance.accent_from_wallpaper;
        let tick = |on: bool, foreground: Paint| {
            icon("object-select-symbolic", 16.0)
                .foreground(foreground)
                .opacity(if on { 1.0 } else { 0.0 })
                .align(Align::Center, Align::Center)
        };
        let white = Paint::Color([1.0, 1.0, 1.0, 1.0]);
        let mut swatches: Vec<View<Shown>> = ACCENTS
            .iter()
            .map(|&(accent, title, color)| {
                overlay![tick(!from_wallpaper && appearance.accent == accent, white)]
                    .min_size(SWATCH, SWATCH)
                    .radius(meridian_toolkit::style::control_radius(SWATCH))
                    .background(color_of(color))
                    .tooltip(tr!(title))
                    .on_press(Shown::Appearance(Message::Accent(accent)))
                    .key(accent.name())
                    .into()
            })
            .collect();
        {
            let taken = config::get::<groups::WallpaperAccent>();
            let colors =
                meridian_accent::parse(&taken.light).zip(meridian_accent::parse(&taken.dark));
            let inside = match colors {
                Some((light, dark)) => row![
                    empty().background(color_of(light)),
                    empty().background(color_of(dark))
                ]
                .homogeneous()
                .into(),
                None => empty().background(Paint::Foreground(0.1)),
            };
            let foreground = colors.map_or(paint::ON_WINDOW, |(light, _)| {
                Paint::Color(meridian_accent::foreground_rgba(light))
            });
            let marked = if from_wallpaper {
                tick(true, foreground)
            } else {
                icon("preferences-desktop-wallpaper-symbolic", 16.0)
                    .foreground(foreground)
                    .align(Align::Center, Align::Center)
            };
            swatches.push(
                overlay![inside, marked]
                    .min_size(SWATCH, SWATCH)
                    .radius(meridian_toolkit::style::control_radius(SWATCH))
                    .border(1.0, Paint::Foreground(0.15))
                    .clip()
                    .tooltip(tr!("from-wallpaper"))
                    .on_press(Shown::Appearance(Message::WallpaperAccent))
                    .key("wallpaper")
                    .into(),
            );
        }
        column![
            label(tr!("accent-color")).align(Align::Start, Align::Center),
            row(swatches)
                .spacing(SWATCH_SPACING)
                .align(Align::Start, Align::Center),
        ]
        .spacing(12.0)
        .margin(Insets {
            top: ACCENT_ENDS,
            right: 14.0,
            bottom: ACCENT_ENDS,
            left: 14.0,
        })
        .key("accent")
        .into()
    }

    pub(super) fn corners_group(ui: &Ui) -> View<Shown> {
        const SIZE: &str = "corner-size";
        let corners = config::get::<groups::Appearance>().corners;
        let steps = groups::Corners::ALL;
        let last = steps.len() - 1;
        let saved_at = steps.iter().position(|&step| step == corners).unwrap_or(0);
        let share = ui
            .sliding(SIZE)
            .map_or(saved_at as f32 / last as f32, |held| {
                (held as f32).clamp(0.0, 1.0)
            });
        let at = ((share * last as f32).round() as usize).min(last);
        let shown = steps[at];
        let name = match shown {
            groups::Corners::None => tr!("none"),
            groups::Corners::Small => tr!("small"),
            groups::Corners::Default => tr!("default"),
            groups::Corners::Large => tr!("large"),
            groups::Corners::Largest => tr!("largest"),
        };
        let other = steps[usize::from(saved_at == 0)];
        let locked =
            config::locked::<groups::Appearance>(SIZE, |appearance| appearance.corners = other);
        let commit: Rc<dyn Fn(f64)> = Rc::new(move |value| {
            let step = steps[((value.clamp(0.0, 1.0) * last as f64).round() as usize).min(last)];
            config::change::<groups::Appearance>(move |appearance| appearance.corners = step);
        });
        let rows = [
            list_row(tr!("corner-size"))
                .in_form()
                .subtitle(config::subtitle_of(locked, name))
                .suffixes([slider(share, move |share, held| {
                    let continuous = f64::from(share.clamp(0.0, 1.0));
                    let step_index = ((continuous * last as f64).round() as usize).min(last);
                    Shown::LiveSlide {
                        key: SIZE,
                        share: step_index as f64 / last as f64,
                        value: continuous,
                        held,
                        commit: Rc::clone(&commit),
                    }
                })])
                .key(SIZE)
                .enabled(!locked)
                .into(),
            config::switch::<groups::Appearance>(
                |appearance| &mut appearance.simple_corners,
                "simple-corners",
                tr!("simple-corners"),
                tr!("corners-are-circular-arcs"),
            ),
        ];
        section(tr!("corners")).rows(rows).key("corners").into()
    }

    pub(super) fn layout_group() -> View<Shown> {
        let rows = [
            config::choices::<groups::Appearance, _>(
                |appearance| &mut appearance.density,
                "density",
                tr!("density"),
                "",
                vec![
                    (groups::Density::Compact, tr!("compact")),
                    (groups::Density::Default, tr!("default")),
                    (groups::Density::Comfortable, tr!("comfortable")),
                ],
            ),
            config::choices::<groups::Appearance, _>(
                |appearance| &mut appearance.submenus,
                "submenus",
                tr!("submenus"),
                "",
                vec![
                    (groups::Submenus::Cascading, tr!("cascading")),
                    (groups::Submenus::Inline, tr!("slide-in")),
                ],
            ),
        ];
        section(tr!("layout")).rows(rows).key("layout").into()
    }
}

pub(super) fn preview_surface_tint(
    surfaces: &groups::Surfaces,
    sliding_strength: Option<f64>,
) -> f32 {
    if !surfaces.tint {
        return 0.0;
    }
    let strength = sliding_strength.unwrap_or(surfaces.tint_strength);
    meridian_accent::surface_tint(strength)
}
