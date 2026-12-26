use std::{
    cell::Cell,
    fs,
    path::{Path, PathBuf},
    rc::Rc,
};

use super::{Banner, Notification, Notifications};

/// The longest side a notification's picture is kept at. It is shown no
/// more than 32 pixels across, and this keeps it sharp at any display's
/// scale; larger images are scaled down before encoding.
const KEPT_PICTURE_SIDE: u32 = 256;
/// Caps incoming D-Bus `image-data` dimensions before downscaling so a
/// sender cannot force multi-gigapixel iteration on the worker thread.
const MAX_PICTURE_SIDE: u32 = 4096;
/// Caps incoming D-Bus `image-data` pixel buffers and encoded PNGs (2048x2048
/// RGBA = 16 MiB) before downscaling or storing them.
const MAX_PICTURE_BYTES: usize = 16 * 1024 * 1024;
/// Caps concurrent off-thread notification image decode or staging jobs.
const MAX_INFLIGHT_IMAGES: usize = 8;

struct ImageSlot(Rc<Cell<usize>>);

impl ImageSlot {
    fn acquire(inflight: &Rc<Cell<usize>>) -> Option<Self> {
        let active = inflight.get();
        if active >= MAX_INFLIGHT_IMAGES {
            return None;
        }
        inflight.set(active + 1);
        Some(Self(Rc::clone(inflight)))
    }
}

impl Drop for ImageSlot {
    fn drop(&mut self) {
        self.0.set(self.0.get().saturating_sub(1));
    }
}

pub(super) type Image = (i32, i32, i32, bool, i32, i32, Vec<u8>);

fn picture_dir() -> PathBuf {
    meridian_dirs::runtime_dir()
        .unwrap_or_else(meridian_dirs::cache_home)
        .join("meridian")
        .join("notifications")
}

pub(super) fn write_picture_in(dir: &Path, id: u32, time: i64, png: &[u8]) -> Option<PathBuf> {
    let path = dir.join(format!("{id}-{time}.png"));
    match meridian_files::write_whole(&path, png, meridian_files::WriteOptions::PRIVATE) {
        Ok(()) => Some(path),
        Err(error) => {
            tracing::warn!("cannot write {}: {error}", path.display());
            None
        }
    }
}

fn write_picture(id: u32, time: i64, png: &[u8]) -> Option<PathBuf> {
    write_picture_in(&picture_dir(), id, time, png)
}

fn safe_image_extension(path: &Path) -> &'static str {
    let Some(ext) = path.extension().and_then(|ext| ext.to_str()) else {
        return "img";
    };
    match ext.to_ascii_lowercase().as_str() {
        "png" => "png",
        "jpg" | "jpeg" => "jpg",
        "webp" => "webp",
        "svg" => "svg",
        "gif" => "gif",
        "bmp" => "bmp",
        "ico" => "ico",
        "avif" => "avif",
        "jxl" => "jxl",
        _ => "img",
    }
}

/// Safely opens and reads a sandboxed sender's icon file beneath its shared
/// folders off the UI main loop and stages a private copy in the runtime
/// directory so the UI never opens the untrusted path directly.
pub(super) fn stage_shared_icon(app: &str, path: &Path, id: u32, time: i64) -> Option<PathBuf> {
    let bytes = match meridian_mpris::cover::read_shared_file(app, path) {
        Ok(bytes) => bytes,
        Err(error) => {
            tracing::debug!(
                "dropped notification icon path from sandboxed sender {app}: {} ({error})",
                path.display()
            );
            return None;
        }
    };
    let ext = safe_image_extension(path);
    let staged = picture_dir().join(format!("{id}-{time}-icon.{ext}"));
    if let Err(error) =
        meridian_files::write_whole(&staged, &bytes, meridian_files::WriteOptions::PRIVATE)
    {
        tracing::warn!("cannot write {}: {error}", staged.display());
        return None;
    }
    Some(staged)
}

pub(super) fn forget_picture(notification: &Notification) {
    if let Some(path) = notification.picture.clone() {
        meridian_loop::spawn_off_thread(move || {
            let _ = fs::remove_file(path);
        });
    }
}

pub(super) fn png_of(
    (width, height, stride, alpha, bits, given, pixels): Image,
) -> Option<Vec<u8>> {
    if pixels.len() > MAX_PICTURE_BYTES {
        return None;
    }
    let (width, height, stride) = (
        u32::try_from(width)
            .ok()
            .filter(|&width| width > 0 && width <= MAX_PICTURE_SIDE)?,
        u32::try_from(height)
            .ok()
            .filter(|&height| height > 0 && height <= MAX_PICTURE_SIDE)?,
        usize::try_from(stride).ok()?,
    );
    let channels: u8 = if alpha { 4 } else { 3 };
    let rows = usize::try_from(height).ok()?;
    let row = usize::try_from(width)
        .ok()?
        .checked_mul(usize::from(channels))?;
    let needed = stride.checked_mul(rows - 1)?.checked_add(row)?;
    if bits != 8
        || given != i32::from(channels)
        || stride < row
        || needed > MAX_PICTURE_BYTES
        || pixels.len() < needed
    {
        return None;
    }
    let factor = width.max(height).div_ceil(KEPT_PICTURE_SIDE).max(1);
    let (width, height, packed) = meridian_picture::shrunk_to(
        width,
        height,
        stride,
        usize::from(channels),
        &pixels,
        width.div_ceil(factor),
        height.div_ceil(factor),
    );
    let mut png = Vec::new();
    let mut encoder = png::Encoder::new(&mut png, width, height);
    encoder.set_color(if alpha {
        png::ColorType::Rgba
    } else {
        png::ColorType::Rgb
    });
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().ok()?;
    writer.write_image_data(&packed).ok()?;
    writer.finish().ok()?;
    if png.len() > MAX_PICTURE_BYTES {
        return None;
    }
    Some(png)
}

impl Notifications {
    pub(super) fn encode_image_data(
        self: &Rc<Self>,
        id: u32,
        time: i64,
        image: Image,
        shared_icon: Option<(String, PathBuf)>,
    ) {
        let Some(slot) = ImageSlot::acquire(&self.inflight_images) else {
            tracing::debug!(
                "dropped notification image: {MAX_INFLIGHT_IMAGES} jobs already in flight"
            );
            return;
        };
        let weak = Rc::downgrade(self);
        meridian_loop::spawn(async move {
            let _slot = slot;
            let Ok((png, staged)) = meridian_loop::off_thread(move || {
                if let Some(png) = png_of(image) {
                    let staged = write_picture(id, time, &png);
                    return (Some(png), staged);
                }
                let fallback =
                    shared_icon.and_then(|(app, path)| stage_shared_icon(&app, &path, id, time));
                (None, fallback)
            })
            .await
            else {
                return;
            };
            if png.is_none() && staged.is_none() {
                return;
            }
            let attached = weak.upgrade().is_some_and(|notifications| {
                notifications.attach_encoded_image(id, time, png, staged.clone())
            });
            if !attached && let Some(staged) = staged {
                let _ = meridian_loop::off_thread(move || fs::remove_file(&staged)).await;
            }
        });
    }

    fn attach_encoded_image(
        self: &Rc<Self>,
        id: u32,
        time: i64,
        png: Option<Vec<u8>>,
        staged: Option<PathBuf>,
    ) -> bool {
        let has_png = png.is_some();
        let attached = {
            let mut list = self.notifications_mut();
            list.iter_mut()
                .find(|n| n.id == id && n.time == time && n.picture.is_none())
                .map(|n| {
                    if let Some(png) = png {
                        n.png = Some(png);
                    }
                    if let Some(staged) = staged {
                        n.picture = Some(staged);
                    }
                })
                .is_some()
        };
        if attached {
            if has_png {
                self.keep();
            }
            self.tell(Banner::Updated(id));
            self.changed();
        }
        attached
    }

    pub(super) fn stage_png(self: &Rc<Self>, id: u32, time: i64, png: Vec<u8>) {
        self.attach_picture(id, time, None, move || write_picture(id, time, &png));
    }

    pub(super) fn load_shared_icon(
        self: &Rc<Self>,
        id: u32,
        time: i64,
        app: String,
        path: PathBuf,
    ) {
        let Some(slot) = ImageSlot::acquire(&self.inflight_images) else {
            tracing::debug!(
                "dropped notification icon: {MAX_INFLIGHT_IMAGES} jobs already in flight"
            );
            return;
        };
        self.attach_picture(id, time, Some(slot), move || {
            stage_shared_icon(&app, &path, id, time)
        });
    }

    fn attach_picture(
        self: &Rc<Self>,
        id: u32,
        time: i64,
        slot: Option<ImageSlot>,
        write: impl FnOnce() -> Option<PathBuf> + Send + 'static,
    ) {
        let weak = Rc::downgrade(self);
        meridian_loop::spawn(async move {
            let _slot = slot;
            let Some(staged) = meridian_loop::off_thread(write).await.ok().flatten() else {
                return;
            };
            let Some(notifications) = weak.upgrade() else {
                let _ = meridian_loop::off_thread(move || fs::remove_file(&staged)).await;
                return;
            };
            let attached = {
                let mut list = notifications.notifications_mut();
                list.iter_mut()
                    .find(|n| n.id == id && n.time == time && n.picture.is_none())
                    .map(|n| {
                        n.picture = Some(staged.clone());
                    })
                    .is_some()
            };
            if attached {
                notifications.tell(Banner::Updated(id));
                notifications.changed();
            } else {
                let _ = meridian_loop::off_thread(move || fs::remove_file(&staged)).await;
            }
        });
    }
}

#[cfg(test)]
mod tests;
