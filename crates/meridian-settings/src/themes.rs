//! The page that picks the themes of GTK 3 apps, icons and the pointer.

use meridian_locale::tr;
use std::rc::Rc;

use meridian_config::groups::Themes as Kept;
use meridian_themes::{Theme, cursor_themes, folders, gtk_themes, icon_themes};
use meridian_toolkit::{
    Align, Image, Insets, Paint, Sender, Spring, View, Widget, WidgetAccess, WidgetInput,
    WidgetLayout, WidgetLook, WidgetMotion, column, image, label, lazy_grid, overlay, paint, row,
    section, sections, spinner,
};

use crate::{
    config, cursors,
    dark_choice::DarkChoice,
    window::{Message as Shown, Page, Ui},
};

const CURSOR_SIZES: [u32; 5] = [24, 32, 48, 64, 96];
/// How large a cursor shows in its theme's tile, in logical pixels, and
/// how far apart; how large a tile is at least.
const PREVIEW_SIZE: f32 = 32.0;
const PREVIEW_SPACING: f32 = 12.0;
const TILE: (f32, f32) = (144.0, 87.0);
const TILE_SPACING: f32 = 12.0;

/// What is found away from the main loop: icon and GTK 3 themes, and
/// cursor themes with their pictures.
pub struct Found {
    icons: Vec<Theme>,
    gtk: Vec<Theme>,
    cursors: Vec<(Theme, Vec<cursors::Picture>)>,
}

#[derive(Clone)]
pub enum Message {
    Found(Rc<Found>),
    Cursor(String),
    Differs,
    Shown(bool),
}

struct Tile {
    theme: Theme,
    pictures: Vec<Image>,
}

struct Themes {
    found: Option<Rc<Found>>,
    tiles: Rc<[Tile]>,
    dark: DarkChoice,
}

/// A row each for the themes of icons and GTK 3 apps, and the cursor themes
/// as previews to pick from, the dark style's its own if it differs; all
/// listed away from the main loop.
pub fn page(sender: &Sender<Shown>) -> Box<dyn Page> {
    let told = sender.clone();
    meridian_loop::spawn(async move {
        if let Ok(found) = meridian_loop::off_thread(|| {
            let icons = folders("icons");
            let cursors = cursor_themes(&icons)
                .into_iter()
                .map(|theme| {
                    let size = (PREVIEW_SIZE * 2.0) as u32;
                    let pictures = cursors::folder(&icons, &theme.id)
                        .map(|folder| cursors::pictures(&folder, size))
                        .unwrap_or_default();
                    (theme, pictures)
                })
                .collect();
            Found {
                icons: icon_themes(&icons),
                gtk: gtk_themes(&folders("themes")),
                cursors,
            }
        })
        .await
        {
            told.send(Shown::Themes(Message::Found(Rc::new(found))));
        }
    });
    Box::new(Themes {
        found: None,
        tiles: Rc::from([]),
        dark: DarkChoice::default(),
    })
}

impl Themes {
    fn kept() -> (String, String) {
        let themes = config::get::<Kept>();
        (themes.cursor.clone(), themes.cursor_of(true).to_owned())
    }

    fn set_themes(light: String, dark: String) {
        let dark = if dark == light { String::new() } else { dark };
        config::change::<Kept>(|themes| {
            themes.cursor = light;
            themes.dark_cursor = dark;
        });
    }
}

impl Page for Themes {
    fn update(&mut self, ui: &Ui, message: &Shown) {
        let Shown::Themes(message) = message else {
            return;
        };
        let (light, dark) = Self::kept();
        match message {
            Message::Found(found) => {
                self.tiles = found
                    .cursors
                    .iter()
                    .map(|(theme, pictures)| Tile {
                        theme: theme.clone(),
                        pictures: pictures
                            .iter()
                            .filter_map(|picture| {
                                let stride = picture.width.checked_mul(4)?;
                                ui.display()?.image_from_pixels(
                                    picture.width,
                                    picture.height,
                                    stride,
                                    &picture.pixels,
                                )
                            })
                            .collect(),
                    })
                    .collect();
                self.found = Some(Rc::clone(found));
            }
            Message::Cursor(id) => match self.dark.editing_dark(light != dark) {
                Some(false) => Self::set_themes(id.clone(), dark),
                Some(true) => Self::set_themes(light, id.clone()),
                None => Self::set_themes(id.clone(), id.clone()),
            },
            Message::Differs => {
                if let Some(dark_in_use) = self.dark.flip(light != dark) {
                    let kept = if dark_in_use { dark } else { light };
                    Self::set_themes(kept.clone(), kept);
                }
            }
            Message::Shown(dark) => self.dark.show(*dark),
        }
    }

    fn view(&self, _: &Ui) -> View<Shown> {
        let kept = config::get::<Kept>();
        let (light, dark) = Self::kept();
        let differ = light != dark;
        let chosen = if self.dark.editing_dark(differ) == Some(true) {
            dark
        } else {
            light
        };
        sections(vec![
            self.themes_section(&kept),
            self.cursor_section(differ, chosen),
            self.cursor_size_section(&kept, differ),
        ])
        .into()
    }
}

impl Themes {
    fn themes_section(&self, kept: &Kept) -> View<Shown> {
        let found = self.found.as_deref();
        let row_of = |field: fn(&mut Kept) -> &mut String,
                      key: &'static str,
                      title: String,
                      subtitle: String,
                      themes: Option<&Vec<Theme>>| {
            let set = field(&mut kept.clone()).clone();
            let mut listed: Vec<(String, String)> = (themes.into_iter().flatten())
                .map(|theme| (theme.id.clone(), theme.name.clone()))
                .collect();
            // A theme set elsewhere and not found shows as it is named.
            if !listed.iter().any(|(id, _)| *id == set) {
                listed.push((set.clone(), set));
            }
            let row = config::choices::<Kept, _>(field, key, title, subtitle, listed);
            if found.is_some() {
                row
            } else {
                row.enabled(false)
            }
        };
        section("")
            .rows([
                row_of(
                    |themes| &mut themes.icons,
                    "icon-theme",
                    tr!("icons"),
                    String::new(),
                    found.map(|found| &found.icons),
                ),
                row_of(
                    |themes| &mut themes.gtk,
                    "gtk-theme",
                    tr!("gtk-3-apps"),
                    tr!("newer-apps-keep-their-own-look"),
                    found.map(|found| &found.gtk),
                ),
            ])
            .key("themes")
            .into()
    }

    fn cursor_section(&self, differ: bool, chosen: String) -> View<Shown> {
        let cursor = section(tr!("cursor"));
        let cursor = match self.dark.styles(
            differ,
            [
                tr!("the-cursor-of-the-light-style"),
                tr!("the-cursor-of-the-dark-style"),
            ],
            |dark| Shown::Themes(Message::Shown(dark)),
        ) {
            Some(styles) => cursor.suffix(styles),
            None => cursor,
        };
        if self.found.is_none() {
            // Reserve two cursor rows so the Cursor Size section below stays still while bitmaps load.
            let loading = overlay![spinner().align(Align::Center, Align::Center)]
                .min_size(0.0, TILE.1 * 2.0 + TILE_SPACING)
                .key("cursors-loading");
            return cursor.content(loading).key("cursor").into();
        }
        let tiles = Rc::clone(&self.tiles);
        let preview_fill = Paint::Foreground(0.06);
        let grid = lazy_grid(1, tiles.len(), TILE, move |at| -> View<Shown> {
            let tile = &tiles[at];
            let pictures = row(tile
                .pictures
                .iter()
                .map(|picture| image(picture).min_size(PREVIEW_SIZE, PREVIEW_SIZE)))
            .spacing(PREVIEW_SPACING)
            .align(Align::Center, Align::Center);
            let preview = overlay![pictures]
                .min_size(0.0, PREVIEW_SIZE * 2.0)
                .radius(8.0)
                .background(preview_fill);
            let tile_view = column![
                preview,
                label(tile.theme.name.clone())
                    .ellipsize()
                    .align(Align::Center, Align::Center),
            ]
            .spacing(6.0)
            .radius(8.0)
            .tooltip(tile.theme.name.clone())
            .on_press(Shown::Themes(Message::Cursor(tile.theme.id.clone())))
            .key(tile.theme.id.clone());
            if tile.theme.id == chosen {
                overlay![tile_view]
                    .radius(10.0)
                    .border(3.0, paint::ACCENT)
                    .margin(Insets::all(-5.0))
                    .into()
            } else {
                tile_view.into()
            }
        })
        .fit_columns(2, 8)
        .spacing(TILE_SPACING)
        .arrow_navigation();
        cursor
            .content(grid.fade_transition(Spring::QUICK).key("cursors"))
            .key("cursor")
            .into()
    }

    fn cursor_size_section(&self, kept: &Kept, differ: bool) -> View<Shown> {
        let mut sizes: Vec<(u32, String)> = CURSOR_SIZES
            .into_iter()
            .zip([
                tr!("default"),
                tr!("medium"),
                tr!("large"),
                tr!("larger"),
                tr!("largest"),
            ])
            .collect();
        // A size set elsewhere shows as it is.
        if !CURSOR_SIZES.contains(&kept.cursor_size) {
            let size = kept.cursor_size;
            let named = tr!("size-pixel", size = size);
            sizes.push((size, named));
        }
        let size_rows = [
            self.dark
                .row(differ, Shown::Themes(Message::Differs))
                .key("differs"),
            config::choices::<Kept, _>(
                |themes| &mut themes.cursor_size,
                "cursor-size",
                tr!("cursor-size"),
                "",
                sizes,
            ),
        ];
        section("").rows(size_rows).key("size").into()
    }
}

#[cfg(test)]
mod tests {
    use meridian_toolkit::{App, Body, Context, Page as ToolkitPage, testing::AppDriver};

    use super::*;

    struct ThemesHarness {
        page: Themes,
        ui: Ui,
    }

    impl App for ThemesHarness {
        type Message = Shown;

        fn update(&mut self, message: Self::Message) {
            self.page.update(&self.ui, &message);
        }

        fn body(&self, _cx: &Context) -> Body<Self::Message> {
            Body::page(ToolkitPage::new(self.page.view(&self.ui)))
        }
    }

    #[test]
    fn themes_reserves_cursor_section_height_before_found_arrives() {
        let mut app = AppDriver::with_size(800.0, 900.0, |_| ThemesHarness {
            page: Themes {
                found: None,
                tiles: Rc::from([]),
                dark: DarkChoice::default(),
            },
            ui: Ui::default(),
        });
        assert!(app.shows("Cursor"));
        assert!(app.shows("Cursor Size"));

        app.send(Shown::Themes(Message::Found(Rc::new(Found {
            icons: Vec::new(),
            gtk: Vec::new(),
            cursors: vec![(
                Theme {
                    id: "default".to_owned(),
                    name: "Default Cursor".to_owned(),
                },
                Vec::new(),
            )],
        }))));
        assert!(app.shows("Default Cursor"));
    }
}
