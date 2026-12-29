//! The wallpaper's picture, decoded off the compositor's thread, since
//! large ones take a while, and kept scaled to the displays to show at
//! once the next time.

mod copy;

use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError},
    thread,
    time::Instant,
};

use anyhow::Context as _;
use calloop::channel::Sender;
use meridian_kms::drm::buffer::DrmFourcc;
use meridian_vulkan::{Region, Staged, Stager};
use tracing::warn;

use crate::{
    animation::{Animated, Spring},
    geometry::{Logical, Physical, Rectangle, Size},
    settings::{Animations, Placement, Wallpaper},
};

/// A decoded picture, RGBA premultiplied as the GPU draws pictures, row
/// after row.
#[derive(Debug)]
pub struct Picture {
    pub(crate) width: i32,
    pub(crate) height: i32,
    pixels: Mutex<Vec<u8>>,
    staged: Mutex<Option<Staged>>,
}

impl Picture {
    pub(crate) fn new(width: i32, height: i32, pixels: Vec<u8>) -> Self {
        Self {
            width,
            height,
            pixels: Mutex::new(pixels),
            staged: Mutex::new(None),
        }
    }

    pub(crate) fn has_pixels(&self) -> bool {
        !self
            .pixels
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_empty()
    }

    pub(crate) fn release_pixels(&self) {
        *self.pixels.lock().unwrap_or_else(PoisonError::into_inner) = Vec::new();
    }

    pub(crate) fn with_pixels<R>(&self, f: impl FnOnce(&[u8]) -> R) -> R {
        let pixels = self.pixels.lock().unwrap_or_else(PoisonError::into_inner);
        f(&pixels)
    }

    pub(crate) fn size(&self) -> (u32, u32) {
        (
            self.width.max(0).cast_unsigned(),
            self.height.max(0).cast_unsigned(),
        )
    }

    pub(crate) fn staged(&self) -> Option<Staged> {
        self.staged
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
    }

    fn stage(&mut self, reads: &Stager) {
        let (width, height) = self.size();
        let whole = Region {
            x: 0,
            y: 0,
            width,
            height,
        };
        let pixels = self
            .pixels
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner);
        let staged = reads.stage(
            &mut pixels.as_slice(),
            DrmFourcc::Abgr8888 as u32,
            (width, height),
            width as usize * 4,
            &[whole],
        );
        match staged {
            Ok(read) => {
                *self
                    .staged
                    .get_mut()
                    .unwrap_or_else(PoisonError::into_inner) = Some(read);
            }
            Err(error) => warn!("the wallpaper is not staged: {error}"),
        }
    }

    fn load(copies: Option<&Path>, uri: &str, cover: Option<(u32, u32)>) -> anyhow::Result<Self> {
        let path = meridian_desktop::exec::path_of_uri(uri).context("not a file")?;
        let Some(copies) = copies else {
            return Self::decoded(&path, cover);
        };
        // Taken before it is decoded: a file changed meanwhile leaves a copy
        // that names the file as it was, and is made anew.
        let source = copy::Source::of(&path)?;
        if let Some(picture) = copy::read(copies, &source, cover) {
            return Ok(picture);
        }
        let _making = copy::Making::start(&source);
        if let Some(picture) = copy::read(copies, &source, cover) {
            return Ok(picture);
        }
        let picture = Self::decoded(&path, cover)?;
        if let Err(error) = copy::write(copies, &source, cover, &picture) {
            warn!("the wallpaper {uri} is not kept scaled: {error}");
        }
        Ok(picture)
    }

    fn make_ready(copies: &Path, uri: &str, cover: Option<(u32, u32)>) -> anyhow::Result<()> {
        let path = meridian_desktop::exec::path_of_uri(uri).context("not a file")?;
        let source = copy::Source::of(&path)?;
        if copy::kept(copies, &source, cover) {
            return Ok(());
        }
        let _making = copy::Making::start(&source);
        if copy::kept(copies, &source, cover) {
            return Ok(());
        }
        let picture = Self::decoded(&path, cover)?;
        copy::write(copies, &source, cover, &picture)?;
        Ok(())
    }

    fn decoded(path: &Path, cover: Option<(u32, u32)>) -> anyhow::Result<Self> {
        let mut picture = match cover {
            Some(cover) => async_io::block_on(meridian_picture::load_covering(path, cover)),
            None => async_io::block_on(meridian_picture::load(path, None)),
        }?;
        picture.premultiply();
        Ok(Self::new(
            i32::try_from(picture.width)?,
            i32::try_from(picture.height)?,
            picture.pixels,
        ))
    }
}

/// What the wallpaper's pictures are read for.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Asked {
    /// The URI of the picture to show, handed back decoded.
    pub shown: Option<String>,
    /// The other style's, made ready to show next.
    pub ready: Option<String>,
    /// What a picture is scaled down to cover, keeping its shape; none to
    /// keep it whole.
    pub cover: Option<(u32, u32)>,
}

/// A display's size in pixels, and the area of the layout it shows.
pub type Display = (Size<i32, Physical>, Rectangle<i32, Logical>);

/// The size a wallpaper's picture laid as `placement` is scaled down to
/// cover, for every display, each `size` large showing `area` of a layout
/// spanning `bounds`, to show as sharp as it can; none for one shown at its
/// own size.
pub fn cover(
    placement: Placement,
    displays: &[Display],
    bounds: Rectangle<i32, Logical>,
) -> Option<(u32, u32)> {
    let side = |length: f64| u32::try_from(length.ceil() as i64).unwrap_or(0);
    let mut covered = (0, 0);
    for &(size, area) in displays {
        let (width, height) = if placement == Placement::Spanned {
            let scale = (
                f64::from(size.w) / f64::from(area.size.w.max(1)),
                f64::from(size.h) / f64::from(area.size.h.max(1)),
            );
            (
                side(f64::from(bounds.size.w) * scale.0),
                side(f64::from(bounds.size.h) * scale.1),
            )
        } else {
            (side(f64::from(size.w)), side(f64::from(size.h)))
        };
        covered = (covered.0.max(width), covered.1.max(height));
    }
    let scaled = matches!(
        placement,
        Placement::Zoomed | Placement::Scaled | Placement::Stretched | Placement::Spanned
    );
    (scaled && covered.0 > 0 && covered.1 > 0).then_some(covered)
}

/// The wallpaper as drawn: the settings it is drawn from and the picture
/// they show, which change together once that picture is decoded.
#[derive(Debug, Clone, Default)]
pub struct Shown {
    pub look: Wallpaper,
    /// The URI of the picture, none for no picture.
    pub uri: Option<String>,
    /// None as well when the picture at `uri` cannot be shown.
    pub picture: Option<Arc<Picture>>,
}

impl Shown {
    /// Whether it is drawn as `other` is, whatever pictures the settings
    /// name for the style not in use.
    pub fn draws_as(&self, other: &Self) -> bool {
        let same_picture = match (&self.picture, &other.picture) {
            (Some(one), Some(other)) => Arc::ptr_eq(one, other),
            (one, other) => one.is_none() && other.is_none(),
        };
        same_picture && self.look.draws_as(&other.look)
    }
}

/// The wallpaper as it was, fading away over the one replacing it.
#[derive(Debug, Clone, Copy)]
pub struct Fade {
    left: Animated,
}

impl Fade {
    /// A fade starting at `now`; none when animations are off.
    pub fn new(now: Instant, animations: Animations) -> Option<Self> {
        animations.enabled.then(|| Self {
            left: Animated::at(1.0).toward(0.0, animations.spring_calm(Spring::SLOW), now),
        })
    }

    /// How much of the wallpaper as it was shows at `now`; none once it is
    /// gone.
    pub fn alpha(&self, now: Instant) -> Option<f32> {
        (!self.left.done(now)).then(|| self.left.value(now).clamp(0.0, 1.0) as f32)
    }
}

/// Decodes the picture `asked` shows on a thread of its own and hands it
/// back with its URI, none when it cannot be shown; then makes the other
/// ready, and deletes the copies of pictures neither is.
pub fn load(
    asked: Asked,
    copies: Option<PathBuf>,
    reads: Stager,
    loaded: Sender<(String, Option<Arc<Picture>>)>,
) {
    let spawned = thread::Builder::new()
        .name("wallpaper".to_owned())
        .spawn(move || {
            if let Err(error) = rustix::process::setpriority_process(None, 10) {
                warn!("the wallpaper thread keeps its priority: {error}");
            }
            let Asked {
                shown,
                ready,
                cover,
            } = asked;
            let kept: Vec<PathBuf> = [&shown, &ready]
                .into_iter()
                .flatten()
                .filter_map(|uri| meridian_desktop::exec::path_of_uri(uri))
                .collect();
            if let Some(uri) = shown {
                let picture = Picture::load(copies.as_deref(), &uri, cover)
                    .inspect_err(|error| warn!("cannot show the wallpaper {uri}: {error:#}"))
                    .ok()
                    .map(|mut picture| {
                        picture.stage(&reads);
                        Arc::new(picture)
                    });
                let _ = loaded.send((uri, picture));
            }
            let Some(copies) = copies else {
                return;
            };
            if let Some(uri) = ready
                && let Err(error) = Picture::make_ready(&copies, &uri, cover)
            {
                warn!("cannot make the wallpaper {uri} ready: {error:#}");
            }
            copy::prune(&copies, &kept);
        });
    if let Err(error) = spawned {
        warn!("cannot load the wallpaper: {error}");
    }
}

#[cfg(test)]
mod tests;
