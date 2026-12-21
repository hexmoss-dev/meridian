//! Style, accent color, wallpaper, the shell's glass, window decorations and
//! animations. The rows read and write TOML settings through `meridian-config`;
//! the compositor, shell, and apps pick up changes live.

use meridian_locale::tr;
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet, VecDeque},
    path::PathBuf,
    rc::Rc,
};

use meridian_config::groups;
use meridian_themes::Wallpaper;
use meridian_toolkit::{
    Align, BoxShadow, DropData, DropPhase, Insets, Paint, Placed, Sender, Steps, View, Widget,
    WidgetAccess, WidgetInput, WidgetLayout, WidgetLook,
    canvas::Point,
    color_chooser, color_of, column, combo_row, empty, expander_row, hex, icon, label, list_row,
    overlay, paint, parse_hex, picture, row, section, sections, slider, spin_button,
    style::{Choices, Scheme, Style},
    toolbar_height,
};

use crate::{
    config,
    dark_choice::DarkChoice,
    rows::{clock, schedule_subtitle},
    wallpapers,
    window::{Message as Shown, Page, Toast, Ui},
};
use meridian_toolkit::files;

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
const SWATCH: f32 = 24.0;
const SWATCH_SPACING: f32 = 6.0;
const ACCENT_ENDS: f32 = 15.0;

const RIGHT_BUTTONS: [&str; 3] = ["close", "minimize,close", "minimize,maximize,close"];
const LEFT_BUTTONS: [&str; 3] = ["close", "close,minimize", "close,maximize,minimize"];

const SCHEDULE: &str = "dark-schedule";
const SPEED: &str = "animation-speed";
const DRAFT: &str = "background-color";

const DECODERS: usize = 3;

/// How wide the content of the page is before it is laid out; the least a
/// wallpaper's tile is, and how far apart tiles are; the style cards.
const CONTENT: f32 = 554.0;
const TILE_LEAST: f32 = 140.0;
const TILE_SPACING: f32 = 12.0;
const FEW_LINES: usize = 2;
const PINNED_HEIGHT: f32 = 52.0;
const CARD_SPACING: f32 = 18.0;
const WINDOW: (f32, f32) = (76.0, 52.0);
const WINDOW_HEADER: f32 = 10.0;
const OUTLINE: f32 = 3.0;
const OUTLINE_OFFSET: f32 = 2.0;

#[derive(Clone)]
pub enum Message {
    Width(f32),
    Style(bool),
    Accent(groups::Accent),
    WallpaperAccent,
    Listed(u64, Rc<[Wallpaper]>),
    Thumbnail(String, Option<PathBuf>),
    Wallpaper(Wallpaper),
    Add,
    Added(Rc<[PathBuf]>),
    Remove(String),
    /// The pictures set back as they were before the last removal.
    Undo,
    /// The picture removed, at this URI, put in the trash.
    Forget(String),
    /// The background trash operation for this URI finished.
    Forgotten(String),
    All(bool),
    Differs,
    Shown(bool),
    ChooseColor(Chosen),
    Color(u32),
    CloseColor,
    Buttons(Option<usize>, Option<bool>),
    PagePlaced(Placed),
    BackgroundPlaced(Placed),
    DropHover,
}

/// What a color chosen in the dialog goes to: the background, or the start
/// or end of the border gradient of the focused window or of the `others`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Chosen {
    Background,
    Border { others: bool, end: bool },
}

fn gradient(borders: &mut groups::WindowBorders, others: bool) -> &mut groups::BorderGradient {
    if others {
        &mut borders.others
    } else {
        &mut borders.focused
    }
}

struct Removed {
    uri: String,
    set: (String, String),
}

struct Appearance {
    sender: Sender<Shown>,
    width: f32,
    listed: Option<Rc<[Wallpaper]>>,
    listing: u64,
    thumbnails: HashMap<String, Option<PathBuf>>,
    wanted: Rc<RefCell<VecDeque<String>>>,
    decoding: Rc<RefCell<HashSet<String>>>,
    decoders: Rc<RefCell<usize>>,
    dark: DarkChoice,
    choosing_color: Option<Chosen>,
    removed: Option<Removed>,
    trashing: HashMap<String, Option<u64>>,
    all: bool,
    page_at: Option<Placed>,
    background_at: Option<Placed>,
}

pub fn page(sender: &Sender<Shown>) -> Box<dyn Page> {
    let page = Appearance {
        sender: sender.clone(),
        width: CONTENT,
        listed: None,
        listing: 0,
        thumbnails: HashMap::new(),
        wanted: Rc::default(),
        decoding: Rc::default(),
        decoders: Rc::default(),
        dark: DarkChoice::default(),
        choosing_color: None,
        removed: None,
        trashing: HashMap::new(),
        all: false,
        page_at: None,
        background_at: None,
    };
    page.list(1);
    Box::new(Appearance { listing: 1, ..page })
}

impl Appearance {
    fn list(&self, listing: u64) {
        let sender = self.sender.clone();
        meridian_loop::spawn(async move {
            if let Ok(listed) = meridian_loop::off_thread(|| {
                let mut listed = meridian_themes::added();
                listed.reverse();
                listed.extend(meridian_themes::installed());
                listed
            })
            .await
            {
                sender.send(Shown::Appearance(Message::Listed(listing, listed.into())));
            }
        });
    }

    fn set() -> (String, String) {
        let groups::Wallpaper {
            picture: light,
            dark_picture: dark,
            ..
        } = config::get();
        let dark = if dark.is_empty() { light.clone() } else { dark };
        (light, dark)
    }

    fn covered_by(wallpapers: &[Wallpaper]) -> bool {
        let (light, dark) = Self::set();
        wallpapers
            .iter()
            .any(|wallpaper| wallpaper.light == light && wallpaper.dark == dark)
            || (wallpapers.iter().any(|wallpaper| wallpaper.light == light)
                && wallpapers.iter().any(|wallpaper| wallpaper.dark == dark))
    }

    fn shown(&self) -> Vec<Wallpaper> {
        let removed = self.removed.as_ref().map(|removed| removed.uri.as_str());
        let mut shown: Vec<Wallpaper> = self
            .listed
            .iter()
            .flat_map(|listed| listed.iter())
            .filter(|wallpaper| {
                Some(wallpaper.light.as_str()) != removed
                    && !self.trashing.contains_key(&wallpaper.light)
            })
            .cloned()
            .collect();
        let (light, dark) = Self::set();
        if !light.is_empty() && !Self::covered_by(&shown) {
            shown.insert(
                0,
                Wallpaper {
                    dark,
                    ..Wallpaper::single(&light, false)
                },
            );
        }
        shown
    }

    fn differ(&self) -> bool {
        let (light, dark) = Self::set();
        let Some(listed) = &self.listed else {
            return false;
        };
        light != dark
            && !listed
                .iter()
                .any(|wallpaper| wallpaper.light == light && wallpaper.dark == dark)
    }

    fn set_picture(light: &str, dark: &str) {
        let (light, dark) = (light.to_owned(), dark.to_owned());
        config::change::<groups::Wallpaper>(move |wallpaper| wallpaper.show(&light, &dark));
    }

    fn merge(&self, dark_in_use: bool) {
        let (light, dark) = Self::set();
        let kept = if dark_in_use { dark } else { light };
        let wallpaper = self
            .listed
            .iter()
            .flat_map(|listed| listed.iter())
            .find(|wallpaper| {
                let half = if dark_in_use {
                    &wallpaper.dark
                } else {
                    &wallpaper.light
                };
                *half == kept
            });
        match wallpaper {
            Some(wallpaper) => Self::set_picture(&wallpaper.light, &wallpaper.dark),
            None => Self::set_picture(&kept, &kept),
        }
    }

    fn want_thumbnails(&mut self) {
        let (light, dark) = Self::set();
        let mut wanted: Vec<String> = vec![light, dark];
        for wallpaper in self.shown() {
            wanted.extend([wallpaper.light, wallpaper.dark]);
        }
        {
            let decoding = self.decoding.borrow();
            let mut queue = self.wanted.borrow_mut();
            queue.clear();
            for uri in wanted {
                if !uri.is_empty()
                    && !self.thumbnails.contains_key(&uri)
                    && !decoding.contains(&uri)
                    && !queue.contains(&uri)
                {
                    queue.push_back(uri);
                }
            }
        }
        while *self.decoders.borrow() < DECODERS && !self.wanted.borrow().is_empty() {
            *self.decoders.borrow_mut() += 1;
            let (wanted, decoding, decoders, sender) = (
                Rc::clone(&self.wanted),
                Rc::clone(&self.decoding),
                Rc::clone(&self.decoders),
                self.sender.clone(),
            );
            meridian_loop::spawn(async move {
                loop {
                    let Some(uri) = wanted.borrow_mut().pop_front() else {
                        break;
                    };
                    decoding.borrow_mut().insert(uri.clone());
                    let made = match wallpapers::thumbnail(&uri).await {
                        Ok(path) => Some(path),
                        Err(error) => {
                            tracing::warn!("cannot show the picture {uri}: {error}");
                            None
                        }
                    };
                    decoding.borrow_mut().remove(&uri);
                    sender.send(Shown::Appearance(Message::Thumbnail(uri, made)));
                }
                *decoders.borrow_mut() -= 1;
            });
        }
    }

    fn add(&self, paths: Vec<PathBuf>) {
        let sender = self.sender.clone();
        meridian_loop::spawn(async move {
            let copied = meridian_loop::off_thread(move || {
                let mime = meridian_desktop::mime::Database::load();
                paths
                    .iter()
                    .filter(|path| is_picture(path, &mime))
                    .map(|path| meridian_themes::add(path))
                    .collect::<Vec<_>>()
            })
            .await
            .unwrap_or_default();
            let mut first = None;
            for copy in copied {
                match copy {
                    Ok(copy) => {
                        first.get_or_insert(meridian_desktop::exec::uri_of_path(&copy));
                    }
                    Err(error) => tracing::warn!("cannot add a picture: {error}"),
                }
            }
            if let Some(first) = first {
                Self::set_picture(&first, &first);
            }
            sender.send(Shown::Appearance(Message::Added(Rc::from([]))));
        });
    }

    fn remove(&mut self, uri: &str) {
        self.forget();
        let wallpaper = config::get::<groups::Wallpaper>();
        let set = (wallpaper.picture, wallpaper.dark_picture);
        let (light, dark) = Self::set();
        match (light == uri, dark == uri) {
            (true, true) => {
                let system = config::store().defaulted::<groups::Wallpaper>();
                config::change::<groups::Wallpaper>(|wallpaper| {
                    wallpaper.picture = system.picture;
                    wallpaper.dark_picture = system.dark_picture;
                });
            }
            (true, false) => Self::set_picture(&dark, &dark),
            (false, true) => Self::set_picture(&light, &light),
            (false, false) => {}
        }
        self.removed = Some(Removed {
            uri: uri.to_owned(),
            set,
        });
        self.sender.send(Shown::ToastWith(Rc::new(Toast {
            text: tr!("picture-removed"),
            action: Some((tr!("undo"), Shown::Appearance(Message::Undo))),
            gone: Some(Shown::Appearance(Message::Forget(uri.to_owned()))),
        })));
    }

    fn forget(&mut self) {
        let Some(removed) = self.removed.take() else {
            return;
        };
        let uri = removed.uri;
        let Some(path) = meridian_desktop::exec::path_of_uri(&uri) else {
            tracing::warn!("a picture removed is not in the trash: {uri} is in no file");
            self.listing += 1;
            self.list(self.listing);
            return;
        };
        self.trashing.insert(uri.clone(), None);
        let sender = self.sender.clone();
        meridian_loop::spawn(async move {
            match meridian_loop::off_thread(move || meridian_files::trash::put(&path)).await {
                Ok(Ok(_)) => {}
                Ok(Err(error)) => {
                    tracing::warn!("a picture removed is not in the trash: {error}");
                }
                Err(_) => {
                    tracing::warn!("a picture removed is not in the trash: worker panicked");
                }
            }
            sender.send(Shown::Appearance(Message::Forgotten(uri)));
        });
    }

    fn undo(&mut self) {
        if let Some(Removed {
            set: (light, dark), ..
        }) = self.removed.take()
        {
            Self::set_picture(&light, &dark);
        }
    }

    fn tiles(&self) -> (usize, f32) {
        let columns = (((self.width + TILE_SPACING) / (TILE_LEAST + TILE_SPACING)).floor()
            as usize)
            .clamp(2, 8);
        let count = columns as f32;
        let tile = (self.width - TILE_SPACING * (count - 1.0)) / count;
        (columns, (tile * 10.0 / 16.0).floor())
    }

    fn thumbnail(&self, uri: &str) -> Option<View<Shown>> {
        let path = self.thumbnails.get(uri)?.as_ref()?;
        Some(picture(path.clone()))
    }

    fn thumb(&self, light: &str, dark: &str, fill: Option<[f32; 4]>) -> View<Shown> {
        let mut layers = vec![match fill {
            Some(fill) => empty().background(fill),
            None => empty().background(Paint::Foreground(0.1)),
        }];
        layers.extend(self.thumbnail(light));
        if light != dark
            && let Some(dark) = self.thumbnail(dark)
        {
            layers.push(row![empty(), overlay![dark].clip()].homogeneous().into());
        }
        overlay(layers).clip().into()
    }

    fn style_group(&self, ui: &Ui) -> View<Shown> {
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

    fn schedule_and_accent(ui: &Ui) -> View<Shown> {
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

    fn background_groups(&self) -> View<Shown> {
        let (light, dark) = Self::set();
        let differ = self.differ();
        let editing_dark = self.dark.editing_dark(differ);
        let (tiles, more) = self.wallpaper_grid(&light, &dark, editing_dark);
        let all: Option<View<_>> = more.then(|| {
            let text = if self.all {
                tr!("show-fewer")
            } else {
                tr!("show-all")
            };
            meridian_toolkit::button(text)
                .on_press(Shown::Appearance(Message::All(!self.all)))
                .align(Align::Center, Align::Center)
                .key("all")
                .into()
        });
        let pictures = section(tr!("background"));
        let pictures = match self.styles(differ) {
            Some(styles) => pictures.suffix(styles),
            None => pictures,
        };
        let pictures = pictures
            .contents(std::iter::once(tiles).chain(all))
            .on_placed(|placed| Shown::Appearance(Message::BackgroundPlaced(placed)))
            .key("background");
        column![pictures, self.wallpaper_placement_section(&light, differ)]
            .spacing(12.0)
            .key("background-section")
            .into()
    }

    fn wallpaper_grid(
        &self,
        light: &str,
        dark: &str,
        editing_dark: Option<bool>,
    ) -> (View<Shown>, bool) {
        let (columns, height) = self.tiles();
        let is_chosen = |wallpaper: &Wallpaper| match editing_dark {
            Some(false) => wallpaper.light == light,
            Some(true) => wallpaper.dark == dark,
            None => wallpaper.light == light && wallpaper.dark == dark,
        };
        let mut shown = self.shown();
        // The tile adding pictures takes one place of the first lines.
        let few = columns * FEW_LINES - 1;
        let more = shown.len() > few;
        if more && !self.all {
            // What is chosen keeps a place, the last of those shown.
            if let Some(chosen) = shown.iter().position(is_chosen).filter(|&at| at >= few) {
                shown.swap(few - 1, chosen);
            }
            shown.truncate(few);
        }
        let add = overlay![
            column![
                icon("list-add-symbolic", 16.0).align(Align::Center, Align::Center),
                label(tr!("add-picture"))
                    .centered()
                    .max_lines(2)
                    .align(Align::Fill, Align::Center)
                    .expand_width(),
            ]
            .spacing(6.0)
            .align(Align::Fill, Align::Center)
            .expand_width()
            .margin(Insets {
                top: 8.0,
                right: 10.0,
                bottom: 8.0,
                left: 10.0,
            })
        ]
        .min_size(0.0, height)
        .radius(12.0)
        .clip()
        .border(1.0, Paint::Foreground(0.2))
        .hover_background(Paint::Foreground(0.05))
        .on_press(Shown::Appearance(Message::Add))
        .key("add")
        .into();
        let tiles = std::iter::once(add).chain(shown.into_iter().map(|wallpaper| {
            let chosen = is_chosen(&wallpaper);
            self.wallpaper_tile(wallpaper, height, chosen)
        }));
        // Lines of as many tiles as fit, the last filled out with room, so
        // that each tile is as wide.
        let mut lines = Vec::new();
        let mut tiles = tiles.peekable();
        while tiles.peek().is_some() {
            let mut line: Vec<View<Shown>> = tiles.by_ref().take(columns).collect();
            line.resize_with(columns, empty);
            lines.push(row(line).homogeneous().spacing(TILE_SPACING));
        }
        let grid = column(lines)
            .spacing(TILE_SPACING)
            .radius(12.0)
            .drop_border(2.0, paint::ACCENT)
            .drop_background(paint::ACCENT_SOFT)
            .on_sized(|width, _| Shown::Appearance(Message::Width(width)))
            .on_drop(|carry| match carry.phase {
                DropPhase::Dropped(DropData::Files(uris)) => {
                    let paths: Vec<PathBuf> = uris
                        .iter()
                        .filter_map(|uri| meridian_desktop::exec::path_of_uri(uri))
                        .collect();
                    (!paths.is_empty()).then(|| Shown::Appearance(Message::Added(paths.into())))
                }
                DropPhase::Dropped(_) => None,
                _ => Some(Shown::Appearance(Message::DropHover)),
            })
            .key("wallpapers")
            .into();
        (grid, more)
    }

    fn wallpaper_tile(&self, wallpaper: Wallpaper, height: f32, chosen: bool) -> View<Shown> {
        let mut layers = vec![self.thumb(&wallpaper.light, &wallpaper.dark, None)];
        if wallpaper.added {
            let metrics = meridian_toolkit::density_metrics();
            layers.push(
                overlay![icon("user-trash-symbolic", 16.0).align(Align::Center, Align::Center)]
                    .min_size(metrics.regular_button, metrics.regular_button)
                    .radius(metrics.regular_button_radius)
                    .background([0.0, 0.0, 0.0, 0.65])
                    .foreground([1.0, 1.0, 1.0, 1.0])
                    .hover_background([0.0, 0.0, 0.0, 0.75])
                    .tooltip(tr!("remove-picture"))
                    .on_press(Shown::Appearance(Message::Remove(wallpaper.light.clone())))
                    .align(Align::End, Align::Start)
                    .margin(Insets {
                        top: 6.0,
                        right: 6.0,
                        ..Insets::default()
                    })
                    .key("remove")
                    .into(),
            );
        }
        let tile = overlay(layers)
            .min_size(0.0, height)
            .radius(12.0)
            .clip()
            .tooltip(wallpaper.name.clone())
            .on_press(Shown::Appearance(Message::Wallpaper(wallpaper.clone())));
        outlined(tile.into(), 12.0, OUTLINE_OFFSET, chosen).key((wallpaper.light, wallpaper.dark))
    }

    fn wallpaper_placement_section(&self, light: &str, differ: bool) -> View<Shown> {
        let wallpaper = config::get::<groups::Wallpaper>();
        let mut placements = vec![
            (groups::Placement::Zoomed, tr!("zoom")),
            (groups::Placement::Centered, tr!("centered")),
            (groups::Placement::Scaled, tr!("scaled")),
            (groups::Placement::Stretched, tr!("stretched")),
            (groups::Placement::Tiled, tr!("tiled")),
            (groups::Placement::Spanned, tr!("spanned")),
        ];
        // Hiding the picture is not offered, but shows while it is set.
        if wallpaper.placement == groups::Placement::None {
            placements.push((groups::Placement::None, tr!("none")));
        }
        let position = config::choices::<groups::Wallpaper, _>(
            |wallpaper| &mut wallpaper.placement,
            "picture-options",
            tr!("picture-position"),
            "",
            placements,
        );
        let position = position.enabled(!light.is_empty());
        let color = parse_hex(&wallpaper.color);
        let swatch = empty()
            .min_size(SWATCH, SWATCH)
            .radius(meridian_toolkit::style::control_radius(SWATCH))
            .background(color.map_or([0.0; 4], color_of))
            .border(1.0, Paint::Foreground(0.15))
            .align(Align::Center, Align::Center);
        let rows = vec![
            self.dark
                .row(differ, Shown::Appearance(Message::Differs))
                .key("differs"),
            position,
            list_row(tr!("color"))
                .in_form()
                .subtitle(tr!("around-a-picture-that-does-not"))
                .suffix(swatch)
                .on_press(Shown::Appearance(Message::ChooseColor(Chosen::Background)))
                .key("color")
                .into(),
        ];
        section("").rows(rows).key("placement").into()
    }

    fn styles(&self, differ: bool) -> Option<View<Shown>> {
        self.dark.styles(
            differ,
            [
                tr!("the-picture-of-the-light-style"),
                tr!("the-picture-of-the-dark-style"),
            ],
            |dark| Shown::Appearance(Message::Shown(dark)),
        )
    }

    /// The Background group's header kept under the toolbar while its own
    /// is scrolled under it and its tiles are still in sight, so that
    /// which style they change stays in sight too.
    fn pinned_header(&self, corner_scale: f32) -> Option<View<Shown>> {
        let (page, group) = (self.page_at?, self.background_at?);
        let top = page.y + toolbar_height(corner_scale);
        if group.y >= top || group.y + group.height <= top + PINNED_HEIGHT {
            return None;
        }
        let toggle = self.styles(self.differ())?;
        // The group's own header, so that it lies where the group's does.
        let header = overlay![
            View::from(section(tr!("background")).suffix(toggle)).align(Align::Fill, Align::Center)
        ]
        .margin(Insets {
            left: group.x - page.x,
            right: page.x + page.width - group.x - group.width,
            ..Insets::default()
        })
        .min_size(0.0, PINNED_HEIGHT - 1.0);
        Some(
            column![
                header,
                empty()
                    .min_size(0.0, 1.0)
                    .background(Paint::Foreground(0.1))
            ]
            .background(paint::WINDOW)
            .align(Align::Fill, Align::Start)
            .into(),
        )
    }

    fn corners_group(ui: &Ui) -> View<Shown> {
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

    fn layout_group() -> View<Shown> {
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

    fn shell_group(ui: &Ui) -> View<Shown> {
        let glass = config::get::<groups::Glass>();
        Self::shell_group_for(ui, &glass)
    }

    fn app_glass_rows(ui: &Ui, glass: &groups::Glass) -> Vec<View<Shown>> {
        let mut active_only = config::switch::<groups::Glass>(
            |glass| &mut glass.apps_active_only,
            "glass-apps-active-only",
            tr!("app-glass-active-window-only"),
            tr!("app-glass-renders-only-on-the-focused-window"),
        );
        if !glass.apps {
            active_only = active_only.enabled(false);
        }
        vec![
            config::switch::<groups::Glass>(
                |glass| &mut glass.apps,
                "glass-apps",
                tr!("app-glass"),
                tr!("floating-controls-and-overlays-in-apps-use-glass"),
            ),
            active_only,
            config::live_scale::<groups::Glass, _>(
                ui,
                |glass| &mut glass.apps_clarity,
                "glass-apps-clarity",
                tr!("app-clarity"),
                tr!("from-frosted-to-as-clear-as"),
                (0.0, 1.0),
            )
            .enabled(glass.apps),
            config::live_scale::<groups::Glass, _>(
                ui,
                |glass| &mut glass.apps_refraction,
                "glass-apps-refraction",
                tr!("app-refraction"),
                tr!("how-far-the-edges-of-glass"),
                (0.0, 1.0),
            )
            .enabled(glass.apps),
        ]
    }

    fn shell_glass_rows(ui: &Ui, glass: &groups::Glass) -> [View<Shown>; 5] {
        let refraction_active = glass.enabled
            && (glass.refraction > 0.0 || (glass.apps && glass.apps_refraction > 0.0));
        [
            config::live_scale::<groups::Glass, _>(
                ui,
                |glass| &mut glass.clarity,
                "glass-clarity",
                tr!("clarity"),
                tr!("from-frosted-to-as-clear-as"),
                (0.0, 1.0),
            )
            .enabled(glass.enabled),
            config::live_scale::<groups::Glass, _>(
                ui,
                |glass| &mut glass.refraction,
                "glass-refraction",
                tr!("refraction"),
                tr!("how-far-the-edges-of-glass"),
                (0.0, 1.0),
            )
            .enabled(glass.enabled),
            config::switch::<groups::Glass>(
                |glass| &mut glass.refraction_outward,
                "glass-refraction-outward",
                tr!("bend-outward"),
                tr!("the-edges-show-what-lies-just"),
            )
            .enabled(refraction_active),
            config::switch::<groups::Glass>(
                |glass| &mut glass.tint,
                "glass-tint",
                tr!("tint-with-accent"),
                tr!("glass-leans-slightly-to-the-accent"),
            )
            .enabled(glass.enabled),
            config::live_scale::<groups::Glass, _>(
                ui,
                |glass| &mut glass.tint_strength,
                "glass-tint-strength",
                tr!("tint-strength"),
                tr!("from-just-seen-to-slight"),
                (0.0, 1.0),
            )
            .enabled(glass.enabled && glass.tint),
        ]
    }

    fn shell_group_for(ui: &Ui, glass: &groups::Glass) -> View<Shown> {
        let mut rows = vec![config::switch::<groups::Glass>(
            |glass| &mut glass.enabled,
            "glass",
            tr!("glass"),
            tr!("what-is-behind-the-dock-the"),
        )];
        if glass.enabled {
            rows.extend(Self::app_glass_rows(ui, glass));
        }
        rows.extend(Self::shell_glass_rows(ui, glass));
        rows.push(config::switch::<groups::Appearance>(
            |appearance| &mut appearance.shell_dark,
            "shell-dark",
            tr!("always-dark"),
            tr!("the-dock-the-top-bar-and"),
        ));
        section(tr!("shell")).rows(rows).key("shell").into()
    }

    fn windows_group(ui: &Ui) -> View<Shown> {
        // The rows offer three sets of buttons on either side. A layout
        // written elsewhere shows as the set it comes closest to, and is
        // only rewritten when one of the rows is changed.
        let layout = config::get::<groups::Windows>().button_layout;
        let left = match (layout.find("close"), layout.find(':')) {
            (Some(close), Some(colon)) => close < colon,
            (Some(_), None) => true,
            (None, _) => false,
        };
        let buttons = if layout.contains("maximize") {
            2
        } else {
            usize::from(layout.contains("minimize"))
        };
        let locked = config::locked::<groups::Windows>("button-layout", |windows| {
            windows.button_layout = if windows.button_layout == "close:" {
                ":close".to_owned()
            } else {
                "close:".to_owned()
            };
        });
        let mut rows = vec![
            combo_row(
                tr!("titlebar-buttons"),
                &[
                    tr!("close-only"),
                    tr!("minimize-and-close"),
                    tr!("minimize-maximize-and-close"),
                ],
                buttons,
                move |at| Shown::Appearance(Message::Buttons(Some(at), Some(left))),
            )
            .subtitle(config::subtitle_of(locked, ""))
            .enabled(!locked)
            .key("button-set")
            .into(),
            combo_row(
                tr!("button-placement"),
                &[tr!("right"), tr!("left")],
                usize::from(left),
                move |at| Shown::Appearance(Message::Buttons(Some(buttons), Some(at == 1))),
            )
            .subtitle(config::subtitle_of(locked, ""))
            .enabled(!locked)
            .key("button-side")
            .into(),
            config::switch::<groups::Appearance>(
                |appearance| &mut appearance.colored_window_buttons,
                "colored-window-buttons",
                tr!("colored-window-buttons"),
                tr!("use-red-yellow-and-green-colors-for-window-buttons"),
            ),
        ];
        rows.push(Self::borders_row(ui));
        section(tr!("windows")).rows(rows).key("windows").into()
    }

    fn borders_row(ui: &Ui) -> View<Shown> {
        const BORDERS: &str = "window-borders";
        let borders = config::get::<groups::WindowBorders>();
        let expanded = ui.is_expanded(BORDERS);
        let enable = if borders.enabled {
            config::changing::<groups::WindowBorders>(|borders| borders.enabled = false)
        } else {
            Shown::Both(Rc::from([
                config::changing::<groups::WindowBorders>(|borders| borders.enabled = true),
                Shown::Expand(BORDERS.to_owned(), true),
            ]))
        };
        let colors = |others, title: String| {
            gradient_row(&borders, others, title).enabled(!borders.default_colors)
        };
        let (least, most) = groups::WindowBorders::WIDTH.into_inner();
        expander_row(
            tr!("window-borders"),
            [
                config::switch::<groups::WindowBorders>(
                    |borders| &mut borders.default_colors,
                    "window-border-default",
                    tr!("default-colors"),
                    String::new(),
                ),
                config::spin::<groups::WindowBorders>(
                    |borders| &mut borders.width,
                    "window-border-width",
                    tr!("width"),
                    tr!("in-pixels"),
                    Steps::new(f64::from(least), f64::from(most), 1.0),
                ),
                colors(false, tr!("focused-window")),
                colors(true, tr!("other-windows")),
            ],
        )
        .on_expand(expanded, Shown::Expand(BORDERS.to_owned(), !expanded))
        .enable_switch(borders.enabled, enable)
        .key(BORDERS)
        .into()
    }

    fn animation_speed_row(ui: &Ui, motion: &groups::Motion) -> View<Shown> {
        // On a scale of doublings: half the usual speed at one end, twice
        // it at the other, and the usual in the middle.
        let speed = ui.sliding(SPEED).unwrap_or(motion.speed);
        let doublings = speed.max(0.01).log2();
        let share = f64::midpoint(doublings, 1.0).clamp(0.0, 1.0) as f32;
        let speed_locked = config::locked::<groups::Motion>(SPEED, |motion| {
            motion.speed = if (motion.speed - 1.0).abs() < 0.01 {
                2.0
            } else {
                1.0
            };
        });
        list_row(tr!("animation-speed"))
            .in_form()
            .subtitle(config::subtitle_of(
                speed_locked,
                tr!("from-half-as-fast-to-twice"),
            ))
            .suffixes([slider(share, |share, held| {
                let speed = 2_f64.powf(f64::from(share) * 2.0 - 1.0);
                let speed = (speed * 100.0).round() / 100.0;
                if held {
                    Shown::Sliding(SPEED, Some(speed))
                } else {
                    Shown::Both(Rc::from([
                        Shown::Sliding(SPEED, None),
                        config::changing::<groups::Motion>(move |motion| {
                            motion.speed = speed;
                        }),
                    ]))
                }
            })])
            .key(SPEED)
            .enabled(motion.animations && !speed_locked)
            .into()
    }

    fn motion_group(ui: &Ui) -> View<Shown> {
        let motion = config::get::<groups::Motion>();
        let rows = [
            config::switch::<groups::Motion>(
                |motion| &mut motion.animations,
                "enable-animations",
                tr!("animations"),
                tr!("windows-open-close-and-change-size"),
            ),
            Self::animation_speed_row(ui, &motion),
            config::choices::<groups::Motion, _>(
                |motion| &mut motion.minimize_effect,
                "minimize-effect",
                tr!("minimize-effect"),
                "",
                vec![
                    (groups::MinimizeEffect::Scale, tr!("scale")),
                    (groups::MinimizeEffect::MagicLamp, tr!("magic-lamp")),
                ],
            )
            .enabled(motion.animations),
        ];
        section(tr!("animations")).rows(rows).key("motion").into()
    }
}

impl Page for Appearance {
    fn update(&mut self, _: &Ui, message: &Shown) {
        let message = match message {
            Shown::Appearance(message) => message,
            Shown::Refresh => {
                self.want_thumbnails();
                return;
            }
            Shown::Escape if self.choosing_color.is_some() => &Message::CloseColor,
            _ => return,
        };
        match message {
            &Message::Width(width) => {
                if width > 0.0 {
                    self.width = width;
                }
            }
            &Message::Style(dark) => {
                let style = if dark {
                    groups::Style::Dark
                } else {
                    groups::Style::Light
                };
                if config::get::<groups::Appearance>().style != style {
                    config::change::<groups::Appearance>(move |appearance| {
                        appearance.style = style;
                    });
                }
            }
            &Message::Accent(accent) => {
                config::change::<groups::Appearance>(move |appearance| {
                    appearance.accent = accent;
                    appearance.accent_from_wallpaper = false;
                });
            }
            Message::WallpaperAccent => {
                config::change::<groups::Appearance>(|appearance| {
                    appearance.accent_from_wallpaper = true;
                });
            }
            Message::Listed(listing, listed) => {
                if *listing == self.listing {
                    self.trashing
                        .retain(|_, done| done.is_none_or(|at| at > *listing));
                    self.listed = Some(Rc::clone(listed));
                    self.want_thumbnails();
                }
            }
            Message::Thumbnail(uri, path) => {
                self.thumbnails.insert(uri.clone(), path.clone());
            }
            Message::Wallpaper(wallpaper) => {
                let (light, dark) = Self::set();
                match self.dark.editing_dark(self.differ()) {
                    Some(false) => Self::set_picture(&wallpaper.light, &dark),
                    Some(true) => Self::set_picture(&light, &wallpaper.dark),
                    None => Self::set_picture(&wallpaper.light, &wallpaper.dark),
                }
            }
            Message::Add => {
                let sender = self.sender.clone();
                meridian_loop::spawn(async move {
                    let chosen = files::open(
                        files::Asked::new(tr!("add-pictures"))
                            .multiple(true)
                            .filter(tr!("pictures"), ["image/*"]),
                    )
                    .await;
                    match chosen {
                        Ok(paths) if !paths.is_empty() => {
                            sender.send(Shown::Appearance(Message::Added(paths.into())));
                        }
                        Ok(_) => {}
                        Err(error) => tracing::warn!("no pictures chosen: {error}"),
                    }
                });
            }
            Message::Added(paths) => {
                if paths.is_empty() {
                    self.listing += 1;
                    self.list(self.listing);
                } else {
                    self.add(paths.to_vec());
                }
            }
            Message::Remove(uri) => self.remove(uri),
            Message::Undo => self.undo(),
            Message::Forget(uri) => {
                if self
                    .removed
                    .as_ref()
                    .is_some_and(|removed| removed.uri == *uri)
                {
                    self.forget();
                }
            }
            Message::Forgotten(uri) => {
                self.listing += 1;
                self.trashing.insert(uri.clone(), Some(self.listing));
                self.list(self.listing);
            }
            &Message::All(all) => self.all = all,
            &Message::PagePlaced(placed) => self.page_at = Some(placed),
            &Message::BackgroundPlaced(placed) => self.background_at = Some(placed),
            Message::DropHover => {}
            Message::Differs => {
                if let Some(dark_in_use) = self.dark.flip(self.differ()) {
                    self.merge(dark_in_use);
                }
            }
            &Message::Shown(dark) => self.dark.show(dark),
            &Message::ChooseColor(chosen) => self.choosing_color = Some(chosen),
            &Message::Color(color) => match self.choosing_color.take() {
                // The compositor reads the color as #rrggbb and nothing else.
                Some(Chosen::Background) => {
                    let color = hex(color);
                    config::change::<groups::Wallpaper>(|wallpaper| wallpaper.color = color);
                }
                Some(Chosen::Border { others, end }) => {
                    config::change::<groups::WindowBorders>(move |borders| {
                        let gradient = gradient(borders, others);
                        *(if end {
                            &mut gradient.end
                        } else {
                            &mut gradient.start
                        }) = hex(color);
                    });
                }
                None => {}
            },
            Message::CloseColor => {
                if self.choosing_color.take().is_some() {
                    self.sender.send(Shown::Undraft(DRAFT.to_owned()));
                }
            }
            &Message::Buttons(set, left) => {
                let (Some(set), Some(left)) = (set, left) else {
                    return;
                };
                let Some(buttons) = RIGHT_BUTTONS.get(set) else {
                    return;
                };
                // The application menu is for apps that draw their own
                // titlebar.
                let layout = if left {
                    format!("{}:appmenu", LEFT_BUTTONS[set])
                } else {
                    format!("appmenu:{buttons}")
                };
                config::change::<groups::Windows>(|windows| windows.button_layout = layout);
            }
        }
    }

    fn view(&self, ui: &Ui) -> View<Shown> {
        let parts: Vec<View<_>> = vec![
            column![self.style_group(ui), Self::schedule_and_accent(ui)]
                .spacing(12.0)
                .key("style-section")
                .into(),
            Self::corners_group(ui),
            Self::layout_group(),
            self.background_groups(),
            Self::shell_group(ui),
            Self::windows_group(ui),
            Self::motion_group(ui),
        ];
        sections(parts).into()
    }

    fn pinned(&self, corner_scale: f32) -> Option<View<Shown>> {
        self.pinned_header(corner_scale)
    }

    fn on_placed(&self) -> Option<fn(Placed) -> Shown> {
        Some(|placed| Shown::Appearance(Message::PagePlaced(placed)))
    }

    fn showing(&mut self, shown: bool) {
        if !shown {
            self.forget();
        }
    }

    fn dialog(&self, ui: &Ui) -> Option<View<Shown>> {
        let current = match self.choosing_color? {
            Chosen::Background => parse_hex(&config::get::<groups::Wallpaper>().color),
            Chosen::Border { others, end } => {
                let mut borders = config::get::<groups::WindowBorders>();
                let gradient = gradient(&mut borders, others);
                parse_hex(if end { &gradient.end } else { &gradient.start })
            }
        };
        let text = ui
            .draft(DRAFT)
            .map_or_else(|| current.map(hex).unwrap_or_default(), str::to_owned);
        Some(color_chooser(
            tr!("choose-a-color"),
            current,
            &text,
            |text| Shown::Draft(DRAFT.to_owned(), text),
            |color| {
                Shown::Both(Rc::from([
                    Shown::Undraft(DRAFT.to_owned()),
                    Shown::Appearance(Message::Color(color)),
                ]))
            },
            Shown::Both(Rc::from([
                Shown::Undraft(DRAFT.to_owned()),
                Shown::Appearance(Message::CloseColor),
            ])),
        ))
    }
}

fn gradient_row(borders: &groups::WindowBorders, others: bool, title: String) -> View<Shown> {
    let mut borders = borders.clone();
    let groups::BorderGradient { start, end, angle } = gradient(&mut borders, others).clone();
    let swatch = |text: &str, end: bool| {
        empty()
            .min_size(SWATCH, SWATCH)
            .radius(meridian_toolkit::style::control_radius(SWATCH))
            .background(parse_hex(text).map_or([0.0; 4], color_of))
            .border(1.0, Paint::Foreground(0.15))
            .accessible_name(if end {
                tr!("end-color")
            } else {
                tr!("start-color")
            })
            .on_press(Shown::Appearance(Message::ChooseColor(Chosen::Border {
                others,
                end,
            })))
            .align(Align::Center, Align::Center)
            .key(("swatch", end))
    };
    let angle = row![
        spin_button(
            f64::from(angle),
            Steps::new(0.0, 359.0, 15.0).wrapping(),
            move |angle| {
                let angle = angle.round() as u32;
                config::changing::<groups::WindowBorders>(move |borders| {
                    gradient(borders, others).angle = angle;
                })
            },
        )
        .accessible_name(tr!("angle"))
        .align(Align::Center, Align::Center)
        .key("angle"),
        label("°")
            .opacity(meridian_toolkit::style::DIM)
            .align(Align::Center, Align::Center),
    ]
    .spacing(4.0)
    .align(Align::Center, Align::Center);
    list_row(title)
        .suffix(swatch(&start, false))
        .suffix(swatch(&end, true))
        .suffix(angle)
        .key(if others {
            "window-border-others"
        } else {
            "window-border-focused"
        })
        .into()
}

fn outlined(view: View<Shown>, radius: f32, offset: f32, chosen: bool) -> View<Shown> {
    let out = OUTLINE + offset;
    let ring = if chosen {
        empty().radius(radius + out).border(OUTLINE, paint::ACCENT)
    } else {
        empty()
    };
    overlay![ring, view.margin(Insets::all(out))]
        .margin(Insets::all(-out))
        .into()
}

fn preview_surface_tint(surfaces: &groups::Surfaces, sliding_strength: Option<f64>) -> f32 {
    if !surfaces.tint {
        return 0.0;
    }
    let strength = sliding_strength.unwrap_or(surfaces.tint_strength);
    meridian_accent::surface_tint(strength)
}

fn is_picture(path: &std::path::Path, mime: &meridian_desktop::mime::Database) -> bool {
    let name = path.file_name().map(|name| name.to_string_lossy());
    mime.guess(name.as_deref(), None).starts_with("image/")
}

#[cfg(test)]
mod tests {
    use meridian_toolkit::testing::AppDriver;

    use super::{Chosen, Message, Shown};
    use crate::window::Settings;

    #[test]
    fn color_chooser_cancel_and_escape_clear_hex_draft() {
        let mut app = AppDriver::new(|sender| Settings::new(sender, None));
        app.send(Shown::Show("appearance".to_owned()));

        app.send(Shown::Appearance(Message::ChooseColor(Chosen::Background)));
        let initial = app.value_of("#rrggbb").expect("hex entry");
        let draft = if initial == "#123456" {
            "#654321"
        } else {
            "#123456"
        };
        app.type_into("#rrggbb", draft);
        assert_eq!(app.value_of("#rrggbb").as_deref(), Some(draft));
        app.press("Close");

        app.send(Shown::Appearance(Message::ChooseColor(Chosen::Background)));
        assert_eq!(
            app.value_of("#rrggbb").as_deref(),
            Some(initial.as_str()),
            "closing the color chooser must clear the hex draft"
        );

        app.type_into("#rrggbb", draft);
        app.send(Shown::Escape);
        app.send(Shown::Appearance(Message::ChooseColor(Chosen::Background)));
        assert_eq!(
            app.value_of("#rrggbb").as_deref(),
            Some(initial.as_str()),
            "escaping the color chooser must clear the hex draft"
        );
    }

    #[test]
    fn trashing_wallpaper_stays_hidden_until_relisting_completes() {
        let mut app = AppDriver::new(|sender| Settings::new(sender, None));
        let mut appearance = super::Appearance {
            sender: app.sender(),
            width: super::CONTENT,
            listed: Some(std::rc::Rc::from([
                super::Wallpaper::single("file:///tmp/a.png", true),
                super::Wallpaper::single("file:///tmp/b.png", true),
            ])),
            listing: 1,
            thumbnails: std::collections::HashMap::new(),
            wanted: std::rc::Rc::default(),
            decoding: std::rc::Rc::default(),
            decoders: std::rc::Rc::default(),
            dark: super::DarkChoice::default(),
            choosing_color: None,
            removed: None,
            trashing: std::collections::HashMap::from([("file:///tmp/a.png".to_owned(), None)]),
            all: false,
            page_at: None,
            background_at: None,
        };
        let shown: Vec<String> = appearance
            .shown()
            .into_iter()
            .map(|wallpaper| wallpaper.light)
            .collect();
        assert!(!shown.iter().any(|uri| uri == "file:///tmp/a.png"));

        let ui = crate::window::Ui::default();
        super::Page::update(
            &mut appearance,
            &ui,
            &Shown::Appearance(Message::Forgotten("file:///tmp/a.png".to_owned())),
        );
        assert_eq!(appearance.listing, 2);
        assert_eq!(appearance.trashing.get("file:///tmp/a.png"), Some(&Some(2)));
        super::Page::update(
            &mut appearance,
            &ui,
            &Shown::Appearance(Message::Listed(
                2,
                std::rc::Rc::from([super::Wallpaper::single("file:///tmp/b.png", true)]),
            )),
        );
        assert!(appearance.trashing.is_empty());
        app.settle();
    }

    #[test]
    fn layout_section_renders_density_and_submenus_rows() {
        let mut app = AppDriver::new(|sender| Settings::new(sender, None));
        app.send(Shown::Show("appearance".to_owned()));
        assert!(app.shows("Shadows"));
        assert!(app.shows("Layout"));
        assert!(app.shows("Density"));
        assert!(app.shows("Submenus"));
        assert!(app.shows("Colored Window Buttons"));
        assert!(
            app.shows(
                "Use red, yellow, and green colors for close, minimize, and maximize buttons"
            )
        );
    }

    struct GlassHarness {
        glass: meridian_config::groups::Glass,
        ui: crate::window::Ui,
    }

    impl meridian_toolkit::App for GlassHarness {
        type Message = meridian_config::groups::Glass;

        fn update(&mut self, glass: meridian_config::groups::Glass) {
            self.glass = glass;
        }

        fn body(&self, _: &meridian_toolkit::Context) -> meridian_toolkit::Body<Self::Message> {
            use meridian_toolkit::{Body, Page, Widget};
            Body::page(Page::new(
                super::Appearance::shell_group_for(&self.ui, &self.glass)
                    .map(|_| meridian_config::groups::Glass::default()),
            ))
        }
    }

    fn focusable_names(app: &mut AppDriver<GlassHarness>) -> Vec<String> {
        let mut seen = Vec::new();
        for _ in 0..25 {
            app.shortcut("Tab");
            let Some(name) = app.focused() else {
                break;
            };
            if seen.contains(&name) {
                break;
            }
            seen.push(name);
        }
        seen
    }

    #[test]
    fn glass_section_gates_app_glass_and_hides_translucent_sidebars() {
        use meridian_config::groups;

        let mut app = AppDriver::new(|_| GlassHarness {
            glass: groups::Glass::default(),
            ui: crate::window::Ui::default(),
        });
        assert!(app.shows("Glass"));
        assert!(app.shows("App Glass"));
        assert!(app.shows("Active Window Only"));
        assert!(app.shows("App Clarity"));
        assert!(app.shows("App Refraction"));
        assert!(!app.shows("Translucent Sidebars"));

        app.send(groups::Glass {
            enabled: true,
            apps: true,
            ..groups::Glass::default()
        });
        assert!(app.shows("App Glass"));
        assert!(app.shows("Active Window Only"));
        assert!(app.shows("App Clarity"));
        assert!(app.shows("App Refraction"));
        assert!(!app.shows("Translucent Sidebars"));

        app.send(groups::Glass {
            enabled: false,
            apps: true,
            ..groups::Glass::default()
        });
        assert!(!app.shows("App Glass"));
        assert!(!app.shows("Active Window Only"));
        assert!(!app.shows("App Clarity"));
        assert!(!app.shows("App Refraction"));
        assert!(!app.shows("Translucent Sidebars"));
    }

    #[test]
    fn active_window_only_switch_disables_when_app_glass_is_off() {
        use meridian_config::groups;

        let mut app = AppDriver::new(|_| GlassHarness {
            glass: groups::Glass {
                enabled: true,
                apps: true,
                ..groups::Glass::default()
            },
            ui: crate::window::Ui::default(),
        });
        assert!(
            focusable_names(&mut app)
                .iter()
                .any(|name| name == "Active Window Only"),
            "Active Window Only must be enabled when App Glass is on"
        );

        app.send(groups::Glass {
            enabled: true,
            apps: false,
            ..groups::Glass::default()
        });
        assert!(
            !focusable_names(&mut app)
                .iter()
                .any(|name| name == "Active Window Only"),
            "Active Window Only must be disabled when App Glass is off"
        );
    }

    #[test]
    fn corner_size_slider_tracks_continuous_share_while_dragging_and_snaps_on_release() {
        use meridian_config::groups::Corners;
        use meridian_toolkit::{App, Body, Context, Page};

        struct CornersHarness {
            ui: crate::window::Ui,
            committed: Vec<f64>,
        }

        impl App for CornersHarness {
            type Message = Shown;

            fn update(&mut self, message: Shown) {
                if let Shown::LiveSlide {
                    key,
                    value,
                    held,
                    share,
                    ..
                } = message
                {
                    self.ui.set_sliding(key, held.then_some(value));
                    self.committed.push(share);
                }
            }

            fn body(&self, _: &Context) -> Body<Self::Message> {
                Body::page(Page::new(super::Appearance::corners_group(&self.ui)))
            }
        }

        let mut app = AppDriver::new(|_| CornersHarness {
            ui: crate::window::Ui::default(),
            committed: Vec::new(),
        });
        // Mid-drag between Default (0.5) and Large (0.75): continuous share
        // stays at 0.61 in UI state while detent resolves to Default (0.5).
        app.send(Shown::LiveSlide {
            key: "corner-size",
            share: 0.5,
            value: 0.61,
            held: true,
            commit: std::rc::Rc::new(|_| {}),
        });
        assert_eq!(app.with(|h| h.ui.sliding("corner-size")), Some(0.61));
        assert!(app.shows("Default"));

        // Crossing past 0.625 updates live subtitle to Large while keeping
        // continuous thumb position 0.68.
        app.send(Shown::LiveSlide {
            key: "corner-size",
            share: 0.75,
            value: 0.68,
            held: true,
            commit: std::rc::Rc::new(|_| {}),
        });
        assert_eq!(app.with(|h| h.ui.sliding("corner-size")), Some(0.68));
        assert!(app.shows("Large"));

        // Release clears sliding state so the slider snaps to the saved stop.
        app.send(Shown::LiveSlide {
            key: "corner-size",
            share: 0.75,
            value: 0.68,
            held: false,
            commit: std::rc::Rc::new(|_| {}),
        });
        assert_eq!(app.with(|h| h.ui.sliding("corner-size")), None);
        assert_eq!(Corners::ALL[3], Corners::Large);
    }

    #[test]
    fn bend_outward_stays_enabled_when_only_app_refraction_is_active() {
        use meridian_config::groups;

        let mut app = AppDriver::new(|_| GlassHarness {
            glass: groups::Glass {
                enabled: true,
                refraction: 0.0,
                apps: false,
                apps_refraction: 0.5,
                ..groups::Glass::default()
            },
            ui: crate::window::Ui::default(),
        });
        assert!(
            !focusable_names(&mut app)
                .iter()
                .any(|n| n == "Bend Outward")
        );

        app.send(groups::Glass {
            enabled: true,
            refraction: 0.0,
            apps: true,
            apps_refraction: 0.5,
            ..groups::Glass::default()
        });
        assert!(
            focusable_names(&mut app)
                .iter()
                .any(|n| n == "Bend Outward"),
            "Bend Outward must be enabled when App Glass refraction is active"
        );

        app.send(groups::Glass {
            enabled: true,
            refraction: 0.0,
            apps: true,
            apps_refraction: 0.0,
            ..groups::Glass::default()
        });
        assert!(
            !focusable_names(&mut app)
                .iter()
                .any(|n| n == "Bend Outward")
        );
    }

    #[test]
    fn default_glass_enables_app_controls_and_gates_tint_strength_until_opted_in() {
        use meridian_config::groups;

        let mut app = AppDriver::new(|_| GlassHarness {
            glass: groups::Glass::default(),
            ui: crate::window::Ui::default(),
        });
        let defaults = focusable_names(&mut app);
        assert!(defaults.iter().any(|n| n == "App Clarity"));
        assert!(defaults.iter().any(|n| n == "App Refraction"));
        assert!(
            !defaults.iter().any(|n| n == "Tint Strength"),
            "Tint Strength must be disabled by default while glass.tint is false"
        );

        app.send(groups::Glass {
            tint: true,
            ..groups::Glass::default()
        });
        assert!(
            focusable_names(&mut app)
                .iter()
                .any(|n| n == "Tint Strength"),
            "Tint Strength must enable when glass.tint is opted in"
        );
    }

    #[test]
    fn preview_surface_tint_tracks_toggle_and_live_slider_strength() {
        use meridian_config::groups::Surfaces;

        let untinted = Surfaces {
            tint: false,
            tint_strength: 0.8,
            ..Surfaces::default()
        };
        assert_eq!(super::preview_surface_tint(&untinted, None), 0.0);
        assert_eq!(super::preview_surface_tint(&untinted, Some(1.0)), 0.0);

        let tinted = Surfaces {
            tint: true,
            tint_strength: 0.5,
            ..Surfaces::default()
        };
        assert_eq!(
            super::preview_surface_tint(&tinted, None),
            meridian_accent::surface_tint(0.5)
        );
        assert_eq!(
            super::preview_surface_tint(&tinted, Some(0.9)),
            meridian_accent::surface_tint(0.9)
        );
    }

    #[test]
    fn admin_locked_custom_sliders_are_detected_by_config_cache() {
        use std::fs;

        use meridian_config::{
            Group, Store,
            groups::{Keyboard, Motion, Sound},
        };

        let dir = tempfile::tempdir().expect("tempdir");
        let store = Store::at(dir.path());
        let locked_dir = dir.path().join("system/locked");
        fs::create_dir_all(&locked_dir).expect("create locked dir");
        fs::write(
            locked_dir.join(format!("{}.toml", Motion::NAME)),
            "speed = 1.0\n",
        )
        .expect("lock motion.speed");
        fs::write(
            locked_dir.join(format!("{}.toml", Sound::NAME)),
            "alert-volume = 0.5\n",
        )
        .expect("lock sound.alert-volume");
        fs::write(
            locked_dir.join(format!("{}.toml", Keyboard::NAME)),
            "key-sound-volume = 0.5\nrepeat-delay = 500\nrepeat-interval = 30\n",
        )
        .expect("lock keyboard sliders");

        fs::write(
            locked_dir.join(format!("{}.toml", meridian_config::groups::Glass::NAME)),
            "apps-active-only = false\n",
        )
        .expect("lock glass.apps-active-only");

        assert!(store.is_locked::<meridian_config::groups::Glass>(|g| g.apps_active_only = true));
        assert!(store.is_locked::<Motion>(|m| m.speed = 2.0));
        assert!(store.is_locked::<Sound>(|s| s.alert_volume = 1.0));
        assert!(store.is_locked::<Keyboard>(|k| k.key_sound_volume = 1.0));
        assert!(store.is_locked::<Keyboard>(|k| k.repeat_delay = 100));
        assert!(store.is_locked::<Keyboard>(|k| k.repeat_interval = 100));
    }
}
