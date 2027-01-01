//! Background Xcursor theme lookup, bounded file reads, and parsing.

use std::{
    collections::HashMap, fs::File, io::Read as _, os::unix::fs::OpenOptionsExt as _, path::Path,
    sync::mpsc, thread, time::Duration,
};

use calloop::channel;
use cursor_icon::CursorIcon;
use tracing::warn;

use crate::xwayland::wm::Asked;

// Covers multi-size animated Xcursor files while keeping disk reads bounded
// against oversized or non-regular files.
pub(super) const MAX_CURSOR_FILE_BYTES: u64 = 8 * 1024 * 1024;
// Caps cached cursor theme indexes in memory across repeated theme switches.
const MAX_CACHED_THEMES: usize = 16;

#[derive(Debug, Clone)]
pub(super) enum LoadRequest {
    Shape {
        generation: u64,
        theme: String,
        size: u32,
        scale: i32,
        icon: CursorIcon,
    },
    X11Default {
        generation: u64,
        theme: String,
        size: u32,
        scale: f64,
    },
}

#[derive(Debug)]
pub(super) struct RawFrame {
    pub(super) pixels_rgba: Vec<u8>,
    pub(super) width: i32,
    pub(super) height: i32,
    pub(super) logical_size: (f64, f64),
    pub(super) hotspot: (f64, f64),
    pub(super) delay: Duration,
}

#[derive(Debug)]
pub(super) enum LoadedCursor {
    Shape {
        generation: u64,
        icon: CursorIcon,
        frames: Option<Vec<RawFrame>>,
    },
    X11Default {
        generation: u64,
        cursor: Option<Asked>,
    },
}

#[derive(Debug)]
pub(super) struct CursorLoader {
    requests: mpsc::Sender<LoadRequest>,
}

impl CursorLoader {
    pub(super) fn start() -> std::io::Result<(Self, channel::Channel<LoadedCursor>)> {
        let (requests_tx, requests_rx) = mpsc::channel::<LoadRequest>();
        let (loaded_tx, loaded_rx) = channel::channel::<LoadedCursor>();
        thread::Builder::new()
            .name("cursor".to_owned())
            .spawn(move || run_worker(&requests_rx, &loaded_tx))?;
        Ok((
            Self {
                requests: requests_tx,
            },
            loaded_rx,
        ))
    }

    #[cfg(test)]
    pub(super) fn from_sender(requests: mpsc::Sender<LoadRequest>) -> Self {
        Self { requests }
    }

    pub(super) fn request(&self, request: LoadRequest) {
        if let Err(error) = self.requests.send(request) {
            warn!("cursor loader stopped accepting requests: {error}");
        }
    }
}

fn run_worker(requests: &mpsc::Receiver<LoadRequest>, loaded: &channel::Sender<LoadedCursor>) {
    let mut themes: HashMap<String, xcursor::CursorTheme> = HashMap::new();
    while let Ok(request) = requests.recv() {
        let response = fulfill_request(&mut themes, request);
        if loaded.send(response).is_err() {
            break;
        }
    }
}

fn fulfill_request(
    themes: &mut HashMap<String, xcursor::CursorTheme>,
    request: LoadRequest,
) -> LoadedCursor {
    match request {
        LoadRequest::Shape {
            generation,
            theme,
            size,
            scale,
            icon,
        } => {
            let loaded_theme = cached_theme(themes, theme);
            let pixels = size.saturating_mul(scale.unsigned_abs());
            let frames = load_icon_images(loaded_theme, icon)
                .map(|images| raw_frames(images, size, pixels))
                .filter(|frames| !frames.is_empty());
            LoadedCursor::Shape {
                generation,
                icon,
                frames,
            }
        }
        LoadRequest::X11Default {
            generation,
            theme,
            size,
            scale,
        } => {
            let loaded_theme = cached_theme(themes, theme);
            let cursor = load_x11_default(loaded_theme, size, scale);
            LoadedCursor::X11Default { generation, cursor }
        }
    }
}

fn cached_theme(
    themes: &mut HashMap<String, xcursor::CursorTheme>,
    name: String,
) -> &xcursor::CursorTheme {
    if !themes.contains_key(&name) && themes.len() >= MAX_CACHED_THEMES {
        themes.clear();
    }
    themes
        .entry(name)
        .or_insert_with_key(|theme_name| xcursor::CursorTheme::load(theme_name))
}

fn load_icon_images(
    theme: &xcursor::CursorTheme,
    icon: CursorIcon,
) -> Option<Vec<xcursor::parser::Image>> {
    std::iter::once(icon.name())
        .chain(icon.alt_names().iter().copied())
        .find_map(|name| theme.load_icon(name))
        .and_then(|path| read_cursor_file(&path))
        .and_then(|content| xcursor::parser::parse_xcursor(&content))
        .filter(|images| !images.is_empty())
}

pub(super) fn read_cursor_file(path: &Path) -> Option<Vec<u8>> {
    // O_NONBLOCK prevents opening a FIFO under ~/.icons from blocking the
    // cursor loader thread.
    let file = File::options()
        .read(true)
        .custom_flags(rustix::fs::OFlags::NONBLOCK.bits().cast_signed())
        .open(path)
        .ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.len() > MAX_CURSOR_FILE_BYTES {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(MAX_CURSOR_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() as u64 <= MAX_CURSOR_FILE_BYTES).then_some(bytes)
}

pub(super) fn raw_frames(
    images: Vec<xcursor::parser::Image>,
    target_size: u32,
    pixels: u32,
) -> Vec<RawFrame> {
    let nearest = images
        .iter()
        .map(|image| image.size)
        .min_by_key(|&size| size.abs_diff(pixels))
        .unwrap_or(pixels);
    let effective_scale = f64::from(nearest.max(1)) / f64::from(target_size.max(1));
    images
        .into_iter()
        .filter(|image| image.size == nearest)
        .map(|image| RawFrame {
            pixels_rgba: image.pixels_rgba,
            width: image.width.cast_signed(),
            height: image.height.cast_signed(),
            logical_size: (
                f64::from(image.width) / effective_scale,
                f64::from(image.height) / effective_scale,
            ),
            hotspot: (
                f64::from(image.xhot) / effective_scale,
                f64::from(image.yhot) / effective_scale,
            ),
            delay: Duration::from_millis(u64::from(image.delay)),
        })
        .collect()
}

fn load_x11_default(theme: &xcursor::CursorTheme, size: u32, scale: f64) -> Option<Asked> {
    let pixels = if scale.is_finite() && scale > 0.0 {
        (f64::from(size) * scale).round() as u32
    } else {
        size
    };
    let image = load_icon_images(theme, CursorIcon::Default)?
        .into_iter()
        .min_by_key(|image| image.size.abs_diff(pixels))?;
    Some(Asked::Cursor {
        width: u16::try_from(image.width).ok()?,
        height: u16::try_from(image.height).ok()?,
        hotspot: (
            u16::try_from(image.xhot).ok()?,
            u16::try_from(image.yhot).ok()?,
        ),
        // Premultiplied ARGB in this machine's order, as the server takes
        // a cursor's pixels.
        pixels: image.pixels_argb,
    })
}
