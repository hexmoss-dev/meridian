use std::{path::PathBuf, rc::Rc};

use meridian_config::groups;
use meridian_locale::tr;
use meridian_themes::Wallpaper;
use meridian_toolkit::{
    Align, DropData, DropPhase, Insets, Paint, Spring, View, Widget, WidgetAccess, WidgetInput,
    WidgetLayout, WidgetLook, WidgetMotion, color_of, column, empty, icon, label, list_row,
    overlay, paint, parse_hex, picture, row, section, toolbar_height,
};

use super::{Appearance, Chosen, Message, SWATCH};
use crate::{
    config, wallpapers,
    window::{Message as Shown, Toast},
};

const DECODERS: usize = 3;

/// How wide the content of the page is before it is laid out; the least a
/// wallpaper's tile is, and how far apart tiles are; the style cards.
pub(super) const CONTENT: f32 = 554.0;
const TILE_LEAST: f32 = 140.0;
const TILE_SPACING: f32 = 12.0;
const FEW_LINES: usize = 2;
const PINNED_HEIGHT: f32 = 52.0;
const OUTLINE: f32 = 3.0;
const OUTLINE_OFFSET: f32 = 2.0;

pub(super) struct Removed {
    pub(super) uri: String,
    set: (String, String),
}

pub(crate) fn list_with_cached_thumbnails(
    active: (String, String),
) -> (Vec<Wallpaper>, Vec<(String, PathBuf)>) {
    let mut listed = meridian_themes::added();
    listed.reverse();
    listed.extend(meridian_themes::installed());
    let mut uris = Vec::with_capacity(listed.len() * 2 + 2);
    uris.push(active.0);
    uris.push(active.1);
    for wallpaper in &listed {
        uris.push(wallpaper.light.clone());
        uris.push(wallpaper.dark.clone());
    }
    let thumbnails = wallpapers::cached_thumbnails_sync(&uris);
    (listed, thumbnails)
}

pub(crate) async fn warm_active_thumbnails(
    active: (String, String),
) -> Vec<(String, Option<PathBuf>)> {
    let mut uris = Vec::new();
    for uri in [active.0, active.1] {
        if !uri.is_empty() && !uris.contains(&uri) {
            uris.push(uri);
        }
    }
    futures_util::future::join_all(uris.into_iter().map(|uri| async move {
        let made = match wallpapers::thumbnail(&uri).await {
            Ok(path) => Some(path),
            Err(error) => {
                tracing::warn!("cannot show the picture {uri}: {error}");
                None
            }
        };
        (uri, made)
    }))
    .await
}

impl Appearance {
    pub(super) fn list(&self, listing: u64) {
        let sender = self.sender.clone();
        let active = Self::set();
        meridian_loop::spawn(async move {
            if let Ok((listed, thumbnails)) =
                meridian_loop::off_thread(move || list_with_cached_thumbnails(active)).await
            {
                sender.send(Shown::Appearance(Message::Listed {
                    listing,
                    listed: listed.into(),
                    thumbnails: thumbnails.into(),
                }));
            }
        });
    }

    pub(super) fn want_active_thumbnails(&mut self) {
        let (light, dark) = Self::set();
        self.enqueue_thumbnails(vec![light, dark]);
    }

    pub(super) fn set() -> (String, String) {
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

    pub(super) fn shown(&self) -> Vec<Wallpaper> {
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

    pub(super) fn differ(&self) -> bool {
        let (light, dark) = Self::set();
        let Some(listed) = &self.listed else {
            return false;
        };
        light != dark
            && !listed
                .iter()
                .any(|wallpaper| wallpaper.light == light && wallpaper.dark == dark)
    }

    pub(super) fn set_picture(light: &str, dark: &str) {
        let (light, dark) = (light.to_owned(), dark.to_owned());
        config::change::<groups::Wallpaper>(move |wallpaper| wallpaper.show(&light, &dark));
    }

    pub(super) fn merge(&self, dark_in_use: bool) {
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

    pub(super) fn want_thumbnails(&mut self) {
        let (light, dark) = Self::set();
        let mut wanted: Vec<String> = vec![light, dark];
        for wallpaper in self.shown() {
            wanted.extend([wallpaper.light, wallpaper.dark]);
        }
        self.enqueue_thumbnails(wanted);
    }

    fn enqueue_thumbnails(&mut self, wanted: Vec<String>) {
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

    pub(super) fn add(&self, paths: Vec<PathBuf>) {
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
            let (first, first_error) = finish_added(copied);
            if let Some(first) = first {
                Self::set_picture(&first, &first);
            }
            if let Some(error) = first_error {
                sender.send(Shown::Toast(tr!(
                    "the-picture-cannot-be-read-error",
                    error = &error
                )));
            }
            sender.send(Shown::Appearance(Message::Added(Rc::from([]))));
        });
    }

    pub(super) fn remove(&mut self, uri: &str) {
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

    pub(super) fn forget(&mut self) {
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

    pub(super) fn undo(&mut self) {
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
        Some(picture(path.clone()).fade_transition(Spring::QUICK))
    }

    pub(super) fn thumb(&self, light: &str, dark: &str, fill: Option<[f32; 4]>) -> View<Shown> {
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

    pub(super) fn background_groups(&self) -> View<Shown> {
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
        let mut grid = column(lines)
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
            });
        if self.listed.is_none() {
            // Reserve the default two-row grid height while wallpaper listing finishes.
            let reserved = height * FEW_LINES as f32 + TILE_SPACING * (FEW_LINES - 1) as f32;
            grid = grid.min_size(0.0, reserved);
        }
        let grid = grid.key("wallpapers").into();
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
    pub(super) fn pinned_header(&self, corner_scale: f32) -> Option<View<Shown>> {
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
}

pub(super) fn outlined(view: View<Shown>, radius: f32, offset: f32, chosen: bool) -> View<Shown> {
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

fn is_picture(path: &std::path::Path, mime: &meridian_desktop::mime::Database) -> bool {
    let name = path.file_name().map(|name| name.to_string_lossy());
    mime.guess(name.as_deref(), None).starts_with("image/")
}

pub(super) fn finish_added<E: std::fmt::Display>(
    copied: Vec<Result<PathBuf, E>>,
) -> (Option<String>, Option<String>) {
    let mut first = None;
    let mut first_error = None;
    for copy in copied {
        match copy {
            Ok(copy) => {
                first.get_or_insert(meridian_desktop::exec::uri_of_path(&copy));
            }
            Err(error) => {
                tracing::warn!("cannot add a picture: {error}");
                first_error.get_or_insert_with(|| error.to_string());
            }
        }
    }
    (first, first_error)
}
