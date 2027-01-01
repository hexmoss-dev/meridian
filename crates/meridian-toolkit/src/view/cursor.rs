use std::{cell::RefCell, fmt, rc::Rc, sync::Arc};

/// Maximum width or height in pixels accepted by [`CursorBitmap`].
///
/// Caps per-cursor `wl_shm` uploads to 256 x 256 x 4 = 256 KiB and matches the
/// desktop cursor size limit so untrusted remote-desktop cursor frames cannot
/// allocate unbounded shared memory.
pub const MAX_CURSOR_BITMAP_SIZE: u32 = 256;

struct CursorBitmapInner {
    width: u32,
    height: u32,
    hotspot: (i32, i32),
    scale: u32,
    argb8888: Box<[u8]>,
}

/// Custom RGBA bitmap cursor image with hotspot coordinates for
/// [`Cursor::Bitmap`].
///
/// Input pixels are straight (unpremultiplied) RGBA8 rows (`width * height * 4`
/// bytes) and are converted once on construction into premultiplied Wayland
/// `wl_shm::Format::Argb8888` pixels in native byte order.
///
/// Cloning shares the backing pixel buffer via [`Arc`]. Equality short-circuits
/// on pointer identity before comparing dimensions, hotspot, scale, and pixels
/// so unchanged cursor bitmaps avoid redundant `wl_shm` uploads.
#[derive(Clone)]
pub struct CursorBitmap(Arc<CursorBitmapInner>);

impl fmt::Debug for CursorBitmap {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CursorBitmap")
            .field("width", &self.0.width)
            .field("height", &self.0.height)
            .field("hotspot", &self.0.hotspot)
            .field("scale", &self.0.scale)
            .field("bytes", &self.0.argb8888.len())
            .finish()
    }
}

impl PartialEq for CursorBitmap {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
            || (self.0.width == other.0.width
                && self.0.height == other.0.height
                && self.0.hotspot == other.0.hotspot
                && self.0.scale == other.0.scale
                && self.0.argb8888 == other.0.argb8888)
    }
}

impl Eq for CursorBitmap {}

impl CursorBitmap {
    /// Builds a custom cursor bitmap from tightly packed straight RGBA8 rows
    /// (`width * height * 4` bytes) and buffer-pixel `hotspot` coordinates.
    ///
    /// Returns `None` when either dimension is `0`, exceeds
    /// [`MAX_CURSOR_BITMAP_SIZE`], or `rgba.len()` does not equal
    /// `width * height * 4`. Hotspot coordinates are clamped to
    /// `0..=width` and `0..=height`.
    #[must_use]
    pub fn new(width: u32, height: u32, hotspot: (i32, i32), rgba: &[u8]) -> Option<Self> {
        if width == 0
            || height == 0
            || width > MAX_CURSOR_BITMAP_SIZE
            || height > MAX_CURSOR_BITMAP_SIZE
        {
            return None;
        }
        let expected_len = usize::try_from(width)
            .ok()?
            .checked_mul(usize::try_from(height).ok()?)?
            .checked_mul(4)?;
        if rgba.len() != expected_len {
            return None;
        }
        let pixels = crate::image::Pixels::from_straight_rgba(width, height, rgba).ok()?;
        let max_x = i32::try_from(width).ok()?;
        let max_y = i32::try_from(height).ok()?;
        Some(Self(Arc::new(CursorBitmapInner {
            width,
            height,
            hotspot: (hotspot.0.clamp(0, max_x), hotspot.1.clamp(0, max_y)),
            scale: 1,
            argb8888: pixels.bytes.into_boxed_slice(),
        })))
    }

    /// Sets the integer Wayland buffer scale (`wl_surface::set_buffer_scale`)
    /// for high-DPI custom cursor bitmaps.
    ///
    /// Returns `None` when `scale == 0` or either buffer dimension is not an
    /// exact multiple of `scale`. Buffer-pixel hotspot coordinates are divided
    /// by `scale` when presented to `wl_pointer::set_cursor`.
    #[must_use]
    pub fn with_scale(self, scale: u32) -> Option<Self> {
        if scale == 0 || !self.0.width.is_multiple_of(scale) || !self.0.height.is_multiple_of(scale)
        {
            return None;
        }
        if scale == self.0.scale {
            return Some(self);
        }
        Some(Self(Arc::new(CursorBitmapInner {
            width: self.0.width,
            height: self.0.height,
            hotspot: self.0.hotspot,
            scale,
            argb8888: self.0.argb8888.clone(),
        })))
    }

    /// Cursor bitmap width in buffer pixels.
    #[must_use]
    pub fn width(&self) -> u32 {
        self.0.width
    }

    /// Cursor bitmap height in buffer pixels.
    #[must_use]
    pub fn height(&self) -> u32 {
        self.0.height
    }

    /// Cursor hotspot `(x, y)` in buffer pixels.
    #[must_use]
    pub fn hotspot(&self) -> (i32, i32) {
        self.0.hotspot
    }

    /// Integer buffer scale factor applied on the Wayland cursor surface.
    #[must_use]
    pub fn scale(&self) -> u32 {
        self.0.scale
    }

    /// Premultiplied Wayland `wl_shm::Format::Argb8888` pixel bytes in native
    /// byte order (`width * height * 4` bytes).
    #[must_use]
    pub fn argb8888(&self) -> &[u8] {
        &self.0.argb8888
    }

    pub(crate) fn logical_hotspot(&self) -> (i32, i32) {
        let scale = i32::try_from(self.0.scale.max(1)).unwrap_or(1);
        (self.0.hotspot.0 / scale, self.0.hotspot.1 / scale)
    }
}

/// What the pointer looks like: the arrow, a hand over what opens, a
/// caret over text, a cross to choose a point, arrows to move or to resize
/// by an edge or a corner, a hand to grab and holding, hidden, or a custom
/// RGBA bitmap.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum Cursor {
    #[default]
    Default,
    Pointer,
    Text,
    Crosshair,
    Move,
    Grab,
    Grabbing,
    NotAllowed,
    NorthResize,
    NorthEastResize,
    EastResize,
    SouthEastResize,
    SouthResize,
    SouthWestResize,
    WestResize,
    NorthWestResize,
    /// Across, to widen or narrow a column.
    ColumnResize,
    /// Down, to heighten or shorten a row.
    RowResize,
    /// All-direction scroll cursor.
    AllScroll,
    /// None: the pointer hidden while it rests over what is watched.
    Hidden,
    /// Custom RGBA cursor bitmap rendered on a Wayland cursor surface.
    Bitmap(CursorBitmap),
}

impl Cursor {
    /// Builds a [`Cursor::Bitmap`] from tightly packed straight RGBA8 rows
    /// (`width * height * 4` bytes) and buffer-pixel `hotspot` coordinates.
    ///
    /// Returns `None` when dimensions are zero, exceed
    /// [`MAX_CURSOR_BITMAP_SIZE`], or `rgba.len()` does not match
    /// `width * height * 4`.
    #[must_use]
    pub fn bitmap(width: u32, height: u32, hotspot: (i32, i32), rgba: &[u8]) -> Option<Self> {
        CursorBitmap::new(width, height, hotspot, rgba).map(Self::Bitmap)
    }
}

#[derive(Default)]
struct CursorHandleInner {
    cursor: RefCell<Cursor>,
    on_change: RefCell<Option<Rc<dyn Fn()>>>,
}

/// Handle to update a hovered widget's pointer cursor without rebuilding views.
#[derive(Clone, Default)]
pub struct CursorHandle(Rc<CursorHandleInner>);

impl fmt::Debug for CursorHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CursorHandle")
            .field("cursor", &self.get())
            .finish()
    }
}

impl CursorHandle {
    /// Creates a dynamic cursor handle initialized to `cursor`.
    pub fn new(cursor: Cursor) -> Self {
        Self(Rc::new(CursorHandleInner {
            cursor: RefCell::new(cursor),
            on_change: RefCell::new(None),
        }))
    }

    /// Returns the currently active [`Cursor`].
    pub fn get(&self) -> Cursor {
        self.0.cursor.borrow().clone()
    }

    /// Updates the active [`Cursor`] and notifies the compositor when changed.
    pub fn set(&self, cursor: Cursor) {
        let changed = {
            let mut current = self.0.cursor.borrow_mut();
            if *current == cursor {
                false
            } else {
                *current = cursor;
                true
            }
        };
        if changed && let Some(notify) = self.0.on_change.borrow().clone() {
            notify();
        }
    }

    pub(crate) fn bind(&self, notify: Rc<dyn Fn()>) {
        *self.0.on_change.borrow_mut() = Some(notify);
    }
}

#[cfg(test)]
mod tests;
