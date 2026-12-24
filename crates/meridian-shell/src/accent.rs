//! The accents taken from the wallpaper while the accent follows it, kept
//! in the wallpaper accent's state file for the session's parts to read.

use std::{
    cell::{Cell, RefCell},
    path::Path,
    rc::Rc,
};

use meridian_config::groups::{Appearance, Wallpaper, WallpaperAccent};
use meridian_picture::{LoadError, Picture};

use crate::config;

/// What a picture is shrunk to before its colors are counted.
const SAMPLE: usize = 64;

pub struct Accent {
    from_wallpaper: Cell<bool>,
    pictures: RefCell<(String, String)>,
    following: RefCell<Vec<config::Following>>,
    /// Counts the pictures asked for, so that an answer about older ones is
    /// dropped.
    asked: Cell<u64>,
}

impl Accent {
    pub fn follow() -> Rc<Self> {
        let accent = Rc::new(Self {
            from_wallpaper: Cell::new(config::get::<Appearance>().accent_from_wallpaper),
            pictures: RefCell::new(pictures(&config::get())),
            following: RefCell::default(),
            asked: Cell::new(0),
        });
        let weak = Rc::downgrade(&accent);
        let appearance = config::follow(move |appearance: Appearance| {
            let Some(accent) = weak.upgrade() else {
                return;
            };
            if accent
                .from_wallpaper
                .replace(appearance.accent_from_wallpaper)
                != appearance.accent_from_wallpaper
            {
                accent.take_from_wallpaper();
            }
        });
        let weak = Rc::downgrade(&accent);
        let wallpaper = config::follow(move |wallpaper: Wallpaper| {
            let Some(accent) = weak.upgrade() else {
                return;
            };
            let shown = pictures(&wallpaper);
            if *accent.pictures.borrow() != shown {
                accent.pictures.replace(shown);
                accent.take_from_wallpaper();
            }
        });
        accent.following.replace(vec![appearance, wallpaper]);
        accent.take_from_wallpaper();
        accent
    }

    fn take_from_wallpaper(self: &Rc<Self>) {
        let asked = self.asked.get() + 1;
        self.asked.set(asked);
        if !self.from_wallpaper.get() {
            return;
        }
        let (light, dark) = self.pictures.borrow().clone();
        let weak = Rc::downgrade(self);
        meridian_loop::spawn(async move {
            let Some(update) = take_update(&light, &dark, load_picture).await else {
                return;
            };
            let Some(accent) = weak.upgrade() else {
                return;
            };
            if accent.asked.get() == asked {
                let mut current = config::get::<WallpaperAccent>();
                if update.apply(&mut current) {
                    config::change(move |kept: &mut WallpaperAccent| {
                        update.apply(kept);
                    });
                }
            }
        });
    }
}

fn pictures(wallpaper: &Wallpaper) -> (String, String) {
    let light = wallpaper.picture.clone();
    let dark = Some(wallpaper.dark_picture.clone())
        .filter(|dark| !dark.is_empty())
        .unwrap_or_else(|| light.clone());
    (light, dark)
}

fn accent_of(pixels: &[[u8; 3]], width: usize, dark: bool) -> String {
    meridian_accent::from_pixels(pixels, width, dark).map_or_else(String::new, meridian_accent::hex)
}

struct Frame {
    bytes: Vec<u8>,
    width: usize,
    height: usize,
    stride: usize,
}

enum LoadedFrame {
    Empty,
    Failed,
    Picture(Frame),
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct AccentUpdate {
    light: Option<String>,
    dark: Option<String>,
}

impl AccentUpdate {
    fn apply(&self, kept: &mut WallpaperAccent) -> bool {
        let mut changed = false;
        if let Some(light) = &self.light
            && kept.light != *light
        {
            kept.light.clone_from(light);
            changed = true;
        }
        if let Some(dark) = &self.dark
            && kept.dark != *dark
        {
            kept.dark.clone_from(dark);
            changed = true;
        }
        changed
    }
}

async fn load_picture(path: &Path) -> Result<Picture, LoadError> {
    meridian_picture::load(path, None).await
}

async fn take_update<F>(light: &str, dark: &str, load: F) -> Option<AccentUpdate>
where
    F: AsyncFn(&Path) -> Result<Picture, LoadError>,
{
    let same_uri = dark == light;
    let light_frame = frame_of(light, &load).await;
    let dark_frame = if same_uri {
        LoadedFrame::Empty
    } else {
        frame_of(dark, &load).await
    };
    let has_picture = matches!(light_frame, LoadedFrame::Picture(_))
        || (!same_uri && matches!(dark_frame, LoadedFrame::Picture(_)));
    if has_picture {
        meridian_loop::off_thread(move || resolve_update(same_uri, light_frame, dark_frame))
            .await
            .ok()
    } else {
        Some(resolve_update(same_uri, light_frame, dark_frame))
    }
}

fn resolve_update(same_uri: bool, light: LoadedFrame, dark: LoadedFrame) -> AccentUpdate {
    if same_uri {
        return match light {
            LoadedFrame::Empty => AccentUpdate {
                light: Some(String::new()),
                dark: Some(String::new()),
            },
            LoadedFrame::Failed => AccentUpdate {
                light: None,
                dark: None,
            },
            LoadedFrame::Picture(frame) => {
                let (pixels, width) = shrunk(&frame);
                AccentUpdate {
                    light: Some(accent_of(&pixels, width, false)),
                    dark: Some(accent_of(&pixels, width, true)),
                }
            }
        };
    }
    AccentUpdate {
        light: frame_accent(light, false),
        dark: frame_accent(dark, true),
    }
}

fn frame_accent(loaded: LoadedFrame, dark: bool) -> Option<String> {
    match loaded {
        LoadedFrame::Empty => Some(String::new()),
        LoadedFrame::Failed => None,
        LoadedFrame::Picture(frame) => {
            let (pixels, width) = shrunk(&frame);
            Some(accent_of(&pixels, width, dark))
        }
    }
}

async fn frame_of<F>(uri: &str, load: &F) -> LoadedFrame
where
    F: AsyncFn(&Path) -> Result<Picture, LoadError>,
{
    if uri.is_empty() {
        return LoadedFrame::Empty;
    }
    let Some(path) = meridian_desktop::exec::path_of_uri(uri) else {
        tracing::warn!("cannot read wallpaper accent from {uri}: invalid file URI");
        return LoadedFrame::Failed;
    };
    match load(&path).await {
        Ok(picture) => LoadedFrame::Picture(Frame {
            width: picture.width as usize,
            height: picture.height as usize,
            stride: picture.width as usize * 4,
            bytes: picture.pixels,
        }),
        Err(error) => {
            tracing::warn!("cannot read wallpaper accent from {uri}: {error}");
            LoadedFrame::Failed
        }
    }
}

fn shrunk(frame: &Frame) -> (Vec<[u8; 3]>, usize) {
    let longest = frame.width.max(frame.height).max(1);
    let fit = |side: usize| (side * SAMPLE).div_ceil(longest).clamp(1, SAMPLE);
    let (width, height) = (fit(frame.width), fit(frame.height));
    let mut sums = vec![([0_u32; 3], 0_u32); width * height];
    for (y, row) in frame
        .bytes
        .chunks(frame.stride)
        .take(frame.height)
        .enumerate()
    {
        let down = y * height / frame.height;
        for (x, pixel) in row.as_chunks::<4>().0.iter().take(frame.width).enumerate() {
            let (sum, count) = &mut sums[down * width + x * width / frame.width];
            for (channel, &value) in sum.iter_mut().zip(&pixel[..3]) {
                *channel += u32::from(value);
            }
            *count += 1;
        }
    }
    let pixels = sums
        .into_iter()
        .map(|(sum, count)| {
            sum.map(|channel| u8::try_from(channel / count.max(1)).unwrap_or(u8::MAX))
        })
        .collect();
    (pixels, width)
}

#[cfg(test)]
mod tests;
