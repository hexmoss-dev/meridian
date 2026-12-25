//! Shared image-space annotation engine for crop rectangles, vector marks,
//! undo/redo history, live declarative overlays, and pixel-buffer rasterization.
//!
//! Coordinates are expressed in the caller's image or canvas pixel space so
//! both full-resolution image editors and display-space screenshot overlays
//! share one implementation of all seven brushes, palette colors, sizes,
//! geometry, and compositing.

mod document;
mod raster;
#[cfg(test)]
mod tests;
mod view;

use meridian_canvas::Color;

pub use self::{
    document::Document,
    raster::{RasterError, crop_pixels, rasterize_marks},
    view::{Beneath, brush_icon, crop_icon, placed},
};

/// Named annotation color entry shared across markup bars.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PaletteColor {
    /// Stable lowercase English color name (`"red"`, `"yellow"`, `"green"`, `"blue"`, `"black"`).
    pub name: &'static str,
    /// Straight RGBA color channels in `0.0..=1.0`.
    pub color: Color,
}

/// The five shared annotation palette colors.
pub const COLORS: [PaletteColor; 5] = [
    PaletteColor {
        name: "red",
        color: rgb(0xe6, 0x2d, 0x42),
    },
    PaletteColor {
        name: "yellow",
        color: rgb(0xf5, 0xc2, 0x11),
    },
    PaletteColor {
        name: "green",
        color: rgb(0x3a, 0x94, 0x4a),
    },
    PaletteColor {
        name: "blue",
        color: rgb(0x35, 0x84, 0xe4),
    },
    PaletteColor {
        name: "black",
        color: rgb(0x1c, 0x1c, 0x20),
    },
];

/// Alpha opacity used for highlighter strokes.
pub const HIGHLIGHTER_ALPHA: f32 = 0.4;
/// Arrowhead wing length expressed as a multiple of stroke width.
pub const ARROW_HEAD: f32 = 4.5;
/// Default pixelation block size for [`Brush::Redact`] at scale `1.0`.
pub const REDACT_BLOCK: u8 = 5;
/// Logical side length of [`brush_icon`] and [`crop_icon`] widgets.
pub const ICON_SIZE: f32 = 16.0;

const fn rgb(red: u8, green: u8, blue: u8) -> Color {
    [
        red as f32 / 255.0,
        green as f32 / 255.0,
        blue as f32 / 255.0,
        1.0,
    ]
}

/// Annotation brush kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Brush {
    Pen,
    Highlighter,
    Arrow,
    Box,
    Text,
    Redact,
    Step,
}

impl Brush {
    /// All seven annotation brushes in standard toolbar order.
    pub const ALL: [Self; 7] = [
        Self::Pen,
        Self::Highlighter,
        Self::Arrow,
        Self::Box,
        Self::Text,
        Self::Redact,
        Self::Step,
    ];
}

/// Stroke width, font size, and step badge scale preset.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Size {
    Small,
    Medium,
    Large,
}

impl Size {
    /// All three size presets from smallest to largest.
    pub const ALL: [Self; 3] = [Self::Small, Self::Medium, Self::Large];

    /// Stroke width for pen, arrow, and box marks at scale `1.0`.
    pub const fn stroke(self) -> f32 {
        match self {
            Self::Small => 2.0,
            Self::Medium => 4.0,
            Self::Large => 8.0,
        }
    }

    /// Stroke width for highlighter marks at scale `1.0`.
    pub const fn highlighter(self) -> f32 {
        match self {
            Self::Small => 12.0,
            Self::Medium => 18.0,
            Self::Large => 28.0,
        }
    }

    /// Font pixel size for text marks at scale `1.0`.
    pub const fn text(self) -> f32 {
        match self {
            Self::Small => 16.0,
            Self::Medium => 22.0,
            Self::Large => 32.0,
        }
    }

    /// Badge circle radius for numbered steps at scale `1.0`.
    pub const fn step(self) -> f32 {
        match self {
            Self::Small => 11.0,
            Self::Medium => 14.0,
            Self::Large => 19.0,
        }
    }

    /// Diameter of the preview dot representing this size on a toolbar.
    pub const fn dot(self) -> f32 {
        match self {
            Self::Small => 4.0,
            Self::Medium => 7.0,
            Self::Large => 10.0,
        }
    }
}

/// Image-space crop rectangle in pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CropRect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl CropRect {
    /// Creates a rectangle with origin `(x, y)` and dimensions `(width, height)`.
    pub const fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    /// Creates a full-image rectangle covering `width` by `height` pixels.
    pub fn full(width: u32, height: u32) -> Self {
        Self::new(0.0, 0.0, width as f32, height as f32)
    }

    /// Creates a normalized rectangle spanning two corners.
    pub fn between(from: (f32, f32), to: (f32, f32)) -> Self {
        Self::new(
            from.0.min(to.0),
            from.1.min(to.1),
            (to.0 - from.0).abs(),
            (to.1 - from.1).abs(),
        )
    }

    /// Whether `point` lies inside this rectangle.
    pub fn contains(self, (px, py): (f32, f32)) -> bool {
        px >= self.x && py >= self.y && px <= self.x + self.width && py <= self.y + self.height
    }

    /// Clamps this rectangle into `(0..bounds.0, 0..bounds.1)` with at least a
    /// `1 × 1` extent, returning `None` for empty bounds or non-finite values.
    pub fn clamped(self, (bounds_w, bounds_h): (u32, u32)) -> Option<Self> {
        if bounds_w == 0 || bounds_h == 0 {
            return None;
        }
        if !(self.x.is_finite()
            && self.y.is_finite()
            && self.width.is_finite()
            && self.height.is_finite())
        {
            return None;
        }
        let max_w = bounds_w as f32;
        let max_h = bounds_h as f32;
        let x0 = self.x.clamp(0.0, (max_w - 1.0).max(0.0));
        let y0 = self.y.clamp(0.0, (max_h - 1.0).max(0.0));
        let width = self.width.clamp(1.0, (max_w - x0).max(1.0));
        let height = self.height.clamp(1.0, (max_h - y0).max(1.0));
        Some(Self::new(x0, y0, width, height))
    }

    /// Converts this rectangle into clamped integer pixel bounds
    /// `(x, y, width, height)` guaranteed to fit inside `bounds`.
    pub fn to_pixel_bounds(self, (bounds_w, bounds_h): (u32, u32)) -> Option<(u32, u32, u32, u32)> {
        let clamped = self.clamped((bounds_w, bounds_h))?;
        let left = (clamped.x.round() as u32).min(bounds_w.saturating_sub(1));
        let top = (clamped.y.round() as u32).min(bounds_h.saturating_sub(1));
        let right =
            ((clamped.x + clamped.width).round() as u32).clamp(left.saturating_add(1), bounds_w);
        let bottom =
            ((clamped.y + clamped.height).round() as u32).clamp(top.saturating_add(1), bounds_h);
        Some((left, top, right - left, bottom - top))
    }

    /// Whether this rectangle covers the entire `bounds` image.
    pub fn covers_whole(self, bounds: (u32, u32)) -> bool {
        self.to_pixel_bounds(bounds) == Some((0, 0, bounds.0, bounds.1))
    }

    /// Eight corner and edge resize handles `(direction, position)`.
    pub fn handle_points(self) -> [((i8, i8), (f32, f32)); 8] {
        let (left, top) = (self.x, self.y);
        let (right, bottom) = (self.x + self.width, self.y + self.height);
        let (center_x, center_y) = (left + self.width * 0.5, top + self.height * 0.5);
        [
            ((-1, -1), (left, top)),
            ((0, -1), (center_x, top)),
            ((1, -1), (right, top)),
            ((1, 0), (right, center_y)),
            ((1, 1), (right, bottom)),
            ((0, 1), (center_x, bottom)),
            ((-1, 1), (left, bottom)),
            ((-1, 0), (left, center_y)),
        ]
    }

    /// Returns the direction of the first handle within `reach` of `point`.
    pub fn handle_at(self, point: (f32, f32), reach: f32) -> Option<(i8, i8)> {
        self.handle_points()
            .into_iter()
            .find(|(_, (hx, hy))| (point.0 - hx).hypot(point.1 - hy) <= reach)
            .map(|(handle, _)| handle)
    }

    /// Translates this rectangle by `delta`, clamped inside `(0..bounds.0, 0..bounds.1)`.
    #[must_use]
    pub fn moved(self, (dx, dy): (f32, f32), (bounds_w, bounds_h): (f32, f32)) -> Self {
        Self::new(
            (self.x + dx).clamp(0.0, (bounds_w - self.width).max(0.0)),
            (self.y + dy).clamp(0.0, (bounds_h - self.height).max(0.0)),
            self.width,
            self.height,
        )
    }

    /// Resizes this rectangle from `handle` by `delta`, clamped to `bounds` and
    /// at least `min_side` pixels per axis.
    #[must_use]
    pub fn resized(
        self,
        (sideways, vertical): (i8, i8),
        (dx, dy): (f32, f32),
        (bounds_w, bounds_h): (f32, f32),
        min_side: f32,
    ) -> Self {
        let min_w = min_side.min(bounds_w).max(1.0);
        let min_h = min_side.min(bounds_h).max(1.0);
        let (mut left, mut top) = (self.x, self.y);
        let (mut right, mut bottom) = (self.x + self.width, self.y + self.height);
        match sideways {
            -1 => left = (left + dx).clamp(0.0, bounds_w),
            1 => right = (right + dx).clamp(0.0, bounds_w),
            _ => {}
        }
        match vertical {
            -1 => top = (top + dy).clamp(0.0, bounds_h),
            1 => bottom = (bottom + dy).clamp(0.0, bounds_h),
            _ => {}
        }
        let next = Self::between((left, top), (right, bottom));
        let width = next.width.max(min_w);
        let height = next.height.max(min_h);
        Self::new(
            next.x.min((bounds_w - width).max(0.0)),
            next.y.min((bounds_h - height).max(0.0)),
            width,
            height,
        )
    }
}

/// An individual annotation mark stored in image or canvas coordinates.
#[derive(Debug, Clone, PartialEq)]
pub enum Mark {
    Line {
        points: Vec<(f32, f32)>,
        color: Color,
        width: f32,
    },
    Arrow {
        from: (f32, f32),
        to: (f32, f32),
        color: Color,
        width: f32,
    },
    Box {
        from: (f32, f32),
        to: (f32, f32),
        color: Color,
        width: f32,
    },
    Text {
        at: (f32, f32),
        text: String,
        color: Color,
        size: f32,
    },
    /// Pixelates the underlying region into blocks of `block` image pixels.
    Redact {
        from: (f32, f32),
        to: (f32, f32),
        block: u8,
    },
    Step {
        at: (f32, f32),
        number: usize,
        color: Color,
        radius: f32,
    },
}

impl Mark {
    /// Starts a draggable mark for `brush` at `at` with scale `1.0`.
    /// Returns `None` for [`Brush::Text`] and [`Brush::Step`], which are placed
    /// in a single step.
    pub fn begin(brush: Brush, at: (f32, f32), color: Color, size: Size) -> Option<Self> {
        Self::begin_scaled(brush, at, color, size, 1.0)
    }

    /// Starts a draggable mark for `brush` at `at`, scaling stroke width and
    /// redaction block size by `scale` (`>= 0.25`).
    pub fn begin_scaled(
        brush: Brush,
        at: (f32, f32),
        color: Color,
        size: Size,
        scale: f32,
    ) -> Option<Self> {
        let factor = sanitize_scale(scale);
        Some(match brush {
            Brush::Pen => Self::Line {
                points: vec![at],
                color,
                width: size.stroke() * factor,
            },
            Brush::Highlighter => Self::Line {
                points: vec![at],
                color: [color[0], color[1], color[2], HIGHLIGHTER_ALPHA],
                width: size.highlighter() * factor,
            },
            Brush::Arrow => Self::Arrow {
                from: at,
                to: at,
                color,
                width: size.stroke() * factor,
            },
            Brush::Box => Self::Box {
                from: at,
                to: at,
                color,
                width: size.stroke() * factor,
            },
            Brush::Redact => Self::Redact {
                from: at,
                to: at,
                block: (f32::from(REDACT_BLOCK) * factor)
                    .round()
                    .clamp(f32::from(REDACT_BLOCK), 255.0) as u8,
            },
            Brush::Text | Brush::Step => return None,
        })
    }

    /// Extends a draggable mark to `to`.
    pub fn extend(&mut self, to: (f32, f32)) {
        match self {
            Self::Line { points, .. } => points.push(to),
            Self::Arrow { to: end, .. }
            | Self::Box { to: end, .. }
            | Self::Redact { to: end, .. } => {
                *end = to;
            }
            Self::Text { .. } | Self::Step { .. } => {}
        }
    }

    /// Creates a text annotation at `at` with scale `1.0`.
    pub fn text(at: (f32, f32), text: &str, color: Color, size: Size) -> Self {
        Self::text_scaled(at, text, color, size, 1.0)
    }

    /// Creates a text annotation at `at` with font size scaled by `scale`.
    pub fn text_scaled(at: (f32, f32), text: &str, color: Color, size: Size, scale: f32) -> Self {
        Self::Text {
            at,
            text: text.to_owned(),
            color,
            size: size.text() * sanitize_scale(scale),
        }
    }

    /// Creates a numbered step badge at `at` with scale `1.0`.
    pub fn step(at: (f32, f32), number: usize, color: Color, size: Size) -> Self {
        Self::step_scaled(at, number, color, size, 1.0)
    }

    /// Creates a numbered step badge at `at` with badge radius scaled by `scale`.
    pub fn step_scaled(
        at: (f32, f32),
        number: usize,
        color: Color,
        size: Size,
        scale: f32,
    ) -> Self {
        Self::Step {
            at,
            number,
            color,
            radius: size.step() * sanitize_scale(scale),
        }
    }

    /// Whether this mark is a numbered [`Mark::Step`].
    pub const fn is_step(&self) -> bool {
        matches!(self, Self::Step { .. })
    }
}

/// High-contrast foreground color (dark charcoal or white) legible over `color`.
pub fn contrast_ink(color: Color) -> Color {
    let luminance = 0.2126 * color[0] + 0.7152 * color[1] + 0.0722 * color[2];
    if luminance > 0.6 {
        [0.11, 0.11, 0.11, 1.0]
    } else {
        [1.0; 4]
    }
}

pub(crate) fn between(from: (f32, f32), to: (f32, f32)) -> [f32; 4] {
    [
        from.0.min(to.0),
        from.1.min(to.1),
        (to.0 - from.0).abs(),
        (to.1 - from.1).abs(),
    ]
}

pub(crate) fn arrow_segments_points(
    from: (f32, f32),
    to: (f32, f32),
    width: f32,
) -> [((f32, f32), (f32, f32)); 3] {
    let (dx, dy) = (to.0 - from.0, to.1 - from.1);
    let length = dx.hypot(dy).max(1.0);
    let (ux, uy) = (dx / length, dy / length);
    let wing = |side: f32| {
        (
            to.0 - ARROW_HEAD * width * (ux - side * uy * 0.6),
            to.1 - ARROW_HEAD * width * (uy + side * ux * 0.6),
        )
    };
    [(from, to), (to, wing(-1.0)), (to, wing(1.0))]
}

fn sanitize_scale(scale: f32) -> f32 {
    if scale.is_finite() && scale > 0.0 {
        scale.clamp(0.25, 32.0)
    } else {
        1.0
    }
}
