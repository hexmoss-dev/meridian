//! The pointer's image: a surface a client sets, a shape it names from the
//! cursor theme, or the theme's own arrow.

use std::{
    collections::{HashMap, HashSet},
    time::{Duration, Instant},
};

mod loader;
mod startup;

use self::loader::{CursorLoader, LoadRequest, LoadedCursor, RawFrame};
pub(crate) use self::startup::{LaunchEvent, LaunchId, StartupLaunches};
#[cfg(test)]
pub(crate) use self::startup::{STARTUP_GRACE, STARTUP_TIMEOUT};

use calloop::{LoopHandle, channel};
pub use cursor_icon::CursorIcon;
use meridian_kms::drm::buffer::DrmFourcc;
use resvg::tiny_skia::{Color, FillRule, Paint, PathBuilder, Pixmap, Stroke, Transform};
use tracing::warn;
use wayland_server::protocol::wl_surface::WlSurface;

use crate::{
    geometry::{Logical, Point, Size},
    scene::Pixels,
    state::State,
    xwayland::wm::Asked,
};

/// How large the cursor is when nothing says otherwise.
const SIZE: u32 = 24;
// Covers HiDPI cursor themes up to 256 logical pixels without overflowing
// scaled pixel dimensions.
const MAX_CURSOR_SIZE: u32 = 256;
// Caps integer output scale multiplier for cursor lookup arithmetic.
const MAX_CURSOR_SCALE: i32 = 64;

/// What a client has the pointer show over its surfaces.
#[derive(Debug, Clone, PartialEq)]
pub enum CursorImage {
    Hidden,
    Named(CursorIcon),
    Surface(WlSurface),
}

#[derive(Debug)]
pub struct Cursor {
    pub status: CursorImage,
    held: Option<CursorIcon>,
    startup: bool,
    reduced_motion: bool,
    theme_name: String,
    size: u32,
    scale: i32,
    generation: u64,
    x11_generation: u64,
    x11_requested: Option<(String, u32, u64)>,
    shapes: HashMap<CursorIcon, Option<Shape>>,
    pending: HashSet<CursorIcon>,
    fallback_default: Option<Shape>,
    loader: Option<CursorLoader>,
    started: Instant,
    away: bool,
    resting: bool,
    used: Instant,
}

#[derive(Debug)]
struct Shape {
    frames: Vec<Frame>,
}

#[derive(Debug)]
pub struct Frame {
    pub buffer: Pixels,
    /// Logical size the cursor draws at.
    pub size: Size<f64, Logical>,
    /// Where in the image the pointer is.
    pub hotspot: Point<f64, Logical>,
    delay: Duration,
}

fn theme_name(name: &str) -> String {
    Some(name)
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
        .or_else(|| std::env::var("XCURSOR_THEME").ok())
        .unwrap_or_else(|| "default".to_owned())
}

fn theme_size(size: u32) -> u32 {
    Some(size)
        .filter(|&size| size > 0)
        .or_else(|| {
            std::env::var("XCURSOR_SIZE")
                .ok()
                .and_then(|size| size.parse().ok())
                .filter(|&size| size > 0)
        })
        .unwrap_or(SIZE)
        .min(MAX_CURSOR_SIZE)
}

impl Default for Cursor {
    fn default() -> Self {
        let name = theme_name("");
        let size = theme_size(0);
        let mut cursor = Self {
            status: CursorImage::Named(CursorIcon::Default),
            held: None,
            startup: false,
            reduced_motion: false,
            theme_name: name,
            size,
            scale: 1,
            generation: 0,
            x11_generation: 0,
            x11_requested: None,
            shapes: HashMap::new(),
            pending: HashSet::new(),
            fallback_default: Some(Shape {
                frames: vec![arrow(size, size, 1)],
            }),
            loader: None,
            started: Instant::now(),
            away: false,
            resting: false,
            used: Instant::now(),
        };
        cursor.load(CursorIcon::Default);
        cursor
    }
}

impl Cursor {
    pub(crate) fn attach(&mut self, handle: &LoopHandle<'static, State>) -> anyhow::Result<()> {
        let (loader, replies) = CursorLoader::start()
            .map_err(|error| anyhow::anyhow!("starting cursor loader: {error}"))?;
        handle
            .insert_source(replies, |event, (), state: &mut State| {
                if let channel::Event::Msg(reply) = event {
                    state.handle_loaded_cursor(reply);
                }
            })
            .map_err(|error| anyhow::anyhow!("listening for cursors: {}", error.error))?;
        self.attach_loader(loader);
        Ok(())
    }

    fn attach_loader(&mut self, loader: CursorLoader) {
        self.loader = Some(loader);
        if !self.shapes.contains_key(&CursorIcon::Default) {
            self.pending.insert(CursorIcon::Default);
        }
        if self.pending.contains(&CursorIcon::Default) {
            self.send_shape_request(CursorIcon::Default);
        }
        for &icon in &self.pending {
            if icon != CursorIcon::Default {
                self.send_shape_request(icon);
            }
        }
    }

    /// Shows what a client asked for, loading a shape it names.
    pub fn set(&mut self, status: CursorImage) {
        self.ensure_loaded(&status);
        self.status = status;
    }

    /// Loads any named cursor theme shape referenced by `status`.
    pub fn ensure_loaded(&mut self, status: &CursorImage) {
        if let CursorImage::Named(icon) = *status {
            self.load(icon);
        }
    }

    /// Shows a shape of Meridian's own over the client's, or the client's
    /// again.
    pub fn hold(&mut self, icon: Option<CursorIcon>) {
        if let Some(icon) = icon {
            self.load(icon);
        }
        self.held = icon;
    }

    /// Enables or clears the lower-priority app-startup [`CursorIcon::Progress`]
    /// overlay; returns whether the state changed.
    pub fn set_startup(&mut self, active: bool) -> bool {
        if self.startup == active {
            return false;
        }
        if active {
            self.load(CursorIcon::Progress);
            self.started = Instant::now();
        }
        self.startup = active;
        true
    }

    /// Freezes multi-frame cursor playback on the first static frame when
    /// reduced motion or disabled animations are active.
    pub fn set_reduced_motion(&mut self, reduced: bool) {
        self.reduced_motion = reduced;
    }

    /// What is shown now.
    pub fn shown(&self) -> CursorImage {
        if self.away || self.resting {
            return CursorImage::Hidden;
        }
        if let Some(icon) = self.held {
            return CursorImage::Named(icon);
        }
        if self.startup && !matches!(self.status, CursorImage::Hidden) {
            return CursorImage::Named(CursorIcon::Progress);
        }
        self.status.clone()
    }

    pub fn set_away(&mut self, away: bool) {
        self.away = away;
    }

    /// Hides the cursor until a pointing device is used; whether it showed.
    pub fn rest(&mut self) -> bool {
        !std::mem::replace(&mut self.resting, true)
    }

    /// A pointing device used at `now`: the cursor shows again. Whether it
    /// was resting.
    pub fn used(&mut self, now: Instant) -> bool {
        self.used = now;
        std::mem::replace(&mut self.resting, false)
    }

    /// When the pointer lying still for `after` hides the cursor; none
    /// while it is resting already.
    pub fn rests_at(&self, after: Duration) -> Option<Instant> {
        (!self.resting).then(|| self.used + after)
    }

    /// Whether what is shown plays frames in turn.
    pub fn animated(&self) -> bool {
        if self.reduced_motion {
            return false;
        }
        let CursorImage::Named(icon) = self.shown() else {
            return false;
        };
        self.shape_for(icon)
            .is_some_and(|shape| shape.frames.len() > 1)
    }

    /// Loads the shapes again when the outputs' largest scale changes.
    pub fn set_scale(&mut self, scale: f64) {
        let scale = if scale.is_finite() {
            (scale.ceil() as i32).clamp(1, MAX_CURSOR_SCALE)
        } else {
            1
        };
        if scale != self.scale {
            self.scale = scale;
            self.reload();
        }
    }

    /// The theme's name and size.
    pub fn theme(&self) -> (&str, u32) {
        (&self.theme_name, self.size)
    }

    /// Takes the shapes from another theme, or at another size; an empty
    /// name and 0 are the environment's.
    pub fn set_theme(&mut self, name: &str, size: u32) {
        let (name, size) = (theme_name(name), theme_size(size));
        if name != self.theme_name || size != self.size {
            self.theme_name = name;
            self.size = size;
            self.x11_generation = self.x11_generation.wrapping_add(1);
            self.reload();
        }
    }

    /// Drops cached GPU textures for every loaded cursor shape so they upload
    /// again on a recreated device.
    pub fn drop_gpu_caches(&self) {
        for shape in self
            .shapes
            .values()
            .flatten()
            .chain(self.fallback_default.iter())
        {
            for frame in &shape.frames {
                frame.buffer.drop_texture();
            }
        }
    }

    pub(crate) fn request_x11_default(&mut self, scale: f64) {
        self.x11_generation = self.x11_generation.wrapping_add(1);
        self.x11_requested = Some((self.theme_name.clone(), self.size, scale.to_bits()));
        let Some(loader) = &self.loader else {
            return;
        };
        loader.request(LoadRequest::X11Default {
            generation: self.x11_generation,
            theme: self.theme_name.clone(),
            size: self.size,
            scale,
        });
    }

    pub(crate) fn request_x11_default_if_changed(&mut self, scale: f64) {
        let requested = (self.theme_name.as_str(), self.size, scale.to_bits());
        let unchanged = self
            .x11_requested
            .as_ref()
            .is_some_and(|(theme, size, bits)| (theme.as_str(), *size, *bits) == requested);
        if !unchanged {
            self.request_x11_default(scale);
        }
    }

    pub(crate) fn invalidate_x11(&mut self) {
        self.x11_generation = self.x11_generation.wrapping_add(1);
        self.x11_requested = None;
    }

    fn take_x11_default(&self, generation: u64, cursor: Option<Asked>) -> Option<Asked> {
        (generation == self.x11_generation)
            .then_some(cursor)
            .flatten()
    }

    fn reload(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        if let Some(Some(default_shape)) = self.shapes.remove(&CursorIcon::Default) {
            self.fallback_default = Some(default_shape);
        }
        let mut icons: Vec<CursorIcon> = self.shapes.keys().copied().collect();
        icons.extend(self.pending.drain());
        self.shapes.clear();
        self.load(CursorIcon::Default);
        for icon in icons {
            self.load(icon);
        }
    }

    fn shape_for(&self, icon: CursorIcon) -> Option<&Shape> {
        self.shapes
            .get(&icon)
            .and_then(Option::as_ref)
            .or_else(|| {
                self.shapes
                    .get(&CursorIcon::Default)
                    .and_then(Option::as_ref)
            })
            .or(self.fallback_default.as_ref())
    }

    /// The frame of a named shape to show at `now`, or of the default one
    /// when the theme has no such shape.
    pub fn frame(&self, icon: CursorIcon, now: Instant) -> Option<&Frame> {
        let elapsed = now.saturating_duration_since(self.started);
        let shape = self.shape_for(icon)?;
        let length: Duration = shape.frames.iter().map(|frame| frame.delay).sum();
        if self.reduced_motion || length.is_zero() {
            return shape.frames.first();
        }
        let mut into = Duration::from_nanos(
            u64::try_from(elapsed.as_nanos() % length.as_nanos()).unwrap_or_default(),
        );
        shape.frames.iter().find(|frame| {
            if into < frame.delay {
                return true;
            }
            into -= frame.delay;
            false
        })
    }

    fn load(&mut self, icon: CursorIcon) {
        if self.shapes.contains_key(&icon) || !self.pending.insert(icon) {
            return;
        }
        self.send_shape_request(icon);
    }

    fn send_shape_request(&self, icon: CursorIcon) {
        let Some(loader) = &self.loader else {
            return;
        };
        loader.request(LoadRequest::Shape {
            generation: self.generation,
            theme: self.theme_name.clone(),
            size: self.size,
            scale: self.scale,
            icon,
        });
    }

    fn apply_shape(
        &mut self,
        generation: u64,
        icon: CursorIcon,
        raw_frames: Option<Vec<RawFrame>>,
    ) -> bool {
        if generation != self.generation {
            return false;
        }
        self.pending.remove(&icon);
        let shape = match raw_frames {
            Some(raw) if !raw.is_empty() => Some(Shape {
                frames: frames_from_raw(raw, self.scale),
            }),
            _ if icon == CursorIcon::Default => {
                warn!("the cursor theme has no arrow; drawing one");
                let pixels = self.size.saturating_mul(self.scale.unsigned_abs());
                Some(Shape {
                    frames: vec![arrow(self.size, pixels, self.scale)],
                })
            }
            _ => None,
        };
        if icon == CursorIcon::Default && shape.is_some() {
            self.fallback_default = None;
        }
        self.shapes.insert(icon, shape);
        true
    }
}

impl State {
    fn handle_loaded_cursor(&mut self, loaded: LoadedCursor) {
        match loaded {
            LoadedCursor::Shape {
                generation,
                icon,
                frames,
            } => {
                if self.shell.cursor.apply_shape(generation, icon, frames) {
                    self.queue_frame();
                }
            }
            LoadedCursor::X11Default { generation, cursor } => {
                if let Some(asked) = self.shell.cursor.take_x11_default(generation, cursor) {
                    self.apply_x11_cursor(asked);
                }
            }
        }
    }
}

fn frames_from_raw(raw: Vec<RawFrame>, scale: i32) -> Vec<Frame> {
    raw.into_iter()
        .map(|frame| Frame {
            // In the order of the file whatever the field's name: words
            // of alpha, red, green and blue, the low byte first.
            buffer: Pixels::new(
                frame.pixels_rgba,
                DrmFourcc::Argb8888 as u32,
                (frame.width, frame.height),
                scale,
            ),
            size: Size::from(frame.logical_size),
            hotspot: Point::from(frame.hotspot),
            delay: frame.delay,
        })
        .collect()
}

fn arrow(target_size: u32, pixels: u32, scale: i32) -> Frame {
    let side = pixels.clamp(1, 256);
    let pixmap = drawn_arrow(side);
    let target = f64::from(target_size.max(1));
    let side = side.cast_signed();
    Frame {
        // tiny-skia's premultiplied RGBA, byte by byte.
        buffer: Pixels::new(
            pixmap.take(),
            DrmFourcc::Abgr8888 as u32,
            (side, side),
            scale,
        ),
        size: Size::from((target, target)),
        hotspot: Point::from((target / 24.0, target / 24.0)),
        delay: Duration::ZERO,
    }
}

fn drawn_arrow(side: u32) -> Pixmap {
    let unit = side as f32 / 24.0;
    let mut pixmap = Pixmap::new(side, side).expect("a side of 1 to 256 pixels");
    let mut outline = PathBuilder::new();
    outline.move_to(unit, unit);
    for (x, y) in [
        (1.0, 18.0),
        (5.5, 14.0),
        (8.5, 21.0),
        (11.5, 19.5),
        (8.5, 13.0),
        (14.0, 13.0),
    ] {
        outline.line_to(x * unit, y * unit);
    }
    outline.close();
    let outline = outline.finish().expect("the arrow's outline");
    let mut paint = Paint {
        anti_alias: true,
        ..Paint::default()
    };
    paint.set_color(Color::WHITE);
    pixmap.fill_path(
        &outline,
        &paint,
        FillRule::Winding,
        Transform::identity(),
        None,
    );
    paint.set_color(Color::BLACK);
    let stroke = Stroke {
        width: 1.5 * unit,
        ..Stroke::default()
    };
    pixmap.stroke_path(&outline, &paint, &stroke, Transform::identity(), None);
    pixmap
}

#[cfg(test)]
mod tests;
