//! Style, accent color, wallpaper, the shell's glass, window decorations and
//! animations. The rows read and write TOML settings through `meridian-config`;
//! the compositor, shell, and apps pick up changes live.

mod shell;
mod style;
mod wallpaper;

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet, VecDeque},
    path::PathBuf,
    rc::Rc,
};

use meridian_config::groups;
use meridian_locale::tr;
use meridian_themes::Wallpaper;
use meridian_toolkit::{
    Placed, Sender, View, Widget, color_chooser, column, files, hex, parse_hex, sections,
};

#[cfg(test)]
use self::style::preview_surface_tint;
use self::{
    shell::{LEFT_BUTTONS, RIGHT_BUTTONS, gradient},
    wallpaper::{CONTENT, Removed},
};
use crate::{
    config,
    dark_choice::DarkChoice,
    rows::subpage_row,
    window::{Message as Shown, Page, Preload, SubpageView, Ui},
};

const SUBPAGE_GLASS: &str = "glass";
const SUBPAGE_CORNERS: &str = "corners";
const SUBPAGE_WINDOW_CONTROLS: &str = "window-controls";
const SUBPAGE_WINDOW_BORDERS: &str = "window-borders";
const SUBPAGE_ANIMATIONS: &str = "animations";

const SWATCH: f32 = 24.0;
const DRAFT: &str = "background-color";

#[derive(Clone)]
pub enum Message {
    Width(f32),
    Style(bool),
    Accent(groups::Accent),
    WallpaperAccent,
    Listed {
        listing: u64,
        listed: Rc<[Wallpaper]>,
        thumbnails: Rc<[(String, PathBuf)]>,
    },
    Thumbnails(Rc<[(String, Option<PathBuf>)]>),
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

pub fn page(sender: &Sender<Shown>, preload: &Preload) -> Box<dyn Page> {
    let mut thumbnails = preload.active_thumbnails();
    let listed = if let Some((listed, cached)) = preload.wallpapers() {
        for (uri, path) in cached.iter() {
            thumbnails.insert(uri.clone(), Some(path.clone()));
        }
        Some(listed)
    } else {
        None
    };
    let mut page = Appearance {
        sender: sender.clone(),
        width: CONTENT,
        listed,
        listing: 1,
        thumbnails,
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
    if page.listed.is_some() {
        page.want_thumbnails();
    } else {
        page.want_active_thumbnails();
        if !preload.local_fs_pending() {
            page.list(1);
        }
    }
    Box::new(page)
}

pub(crate) use self::wallpaper::{list_with_cached_thumbnails, warm_active_thumbnails};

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
            Message::Listed {
                listing,
                listed,
                thumbnails,
            } => {
                if *listing == self.listing {
                    self.trashing
                        .retain(|_, done| done.is_none_or(|at| at > *listing));
                    for (uri, path) in thumbnails.iter() {
                        self.thumbnails.insert(uri.clone(), Some(path.clone()));
                    }
                    self.listed = Some(Rc::clone(listed));
                    self.want_thumbnails();
                }
            }
            Message::Thumbnails(batch) => {
                for (uri, path) in batch.iter() {
                    self.thumbnails.insert(uri.clone(), path.clone());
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
            Self::layout_group(),
            self.background_groups(),
            Self::subpages_group(),
        ];
        sections(parts).into()
    }

    fn subpage(&self, ui: &Ui, id: &str) -> Option<SubpageView> {
        match id {
            SUBPAGE_GLASS => Some(SubpageView::new(
                tr!("glass"),
                sections([Self::shell_group(ui)]),
            )),
            SUBPAGE_CORNERS => Some(SubpageView::new(
                tr!("corners"),
                sections([Self::corners_group(ui)]),
            )),
            SUBPAGE_WINDOW_CONTROLS => Some(SubpageView::new(
                tr!("window-controls"),
                sections([Self::window_controls_group()]),
            )),
            SUBPAGE_WINDOW_BORDERS => Some(SubpageView::new(
                tr!("window-borders"),
                sections([Self::borders_group()]),
            )),
            SUBPAGE_ANIMATIONS => Some(SubpageView::new(
                tr!("animations"),
                sections([Self::motion_group(ui)]),
            )),
            _ => None,
        }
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

#[cfg(test)]
mod tests;
