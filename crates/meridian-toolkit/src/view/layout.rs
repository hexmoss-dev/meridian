use std::rc::Rc;

use meridian_motion::Spring;

#[cfg(doc)]
use super::row;
use super::{BarEnds, Key, Look, Styling, View};
#[cfg(doc)]
use crate::image::FrameSink;

/// Across or down.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Axis {
    Across,
    Down,
}

impl Axis {
    pub(crate) fn other(self) -> Self {
        match self {
            Self::Across => Self::Down,
            Self::Down => Self::Across,
        }
    }
}

/// Where a view goes in the room it is given, along one axis.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Align {
    /// All of it.
    #[default]
    Fill,
    Start,
    Center,
    End,
    /// Aligned on its first text baseline with sibling views in a horizontal
    /// [`row`]. On the horizontal axis or in containers without baseline
    /// alignment, falls back to [`Align::Start`].
    Baseline,
    /// This share of the way from the start to the end, from 0 to 1: a
    /// slider's knob.
    Fraction(f32),
}

/// Room around a view, in logical pixels.
///
/// Pass a bare number to `margin(12)` or `padding(12)` for uniform sides, or
/// build asymmetric insets with [`Insets::xy`] and side setters:
///
/// ```
/// use meridian_toolkit::prelude::*;
///
/// let padded: View<()> = label("Hello").margin(12).into();
/// let wide = Insets::xy(16, 8);
/// let top_only = Insets::default().top(12);
/// assert_eq!((wide.left, top_only.top), (16.0, 12.0));
/// drop(padded);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Insets {
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    pub left: f32,
}

impl Insets {
    /// The same room on every side.
    pub fn all(each: impl Into<Length>) -> Self {
        let each = each.into().0;
        Self {
            top: each,
            right: each,
            bottom: each,
            left: each,
        }
    }

    /// Room on each side, clockwise from the top.
    pub fn new(
        top: impl Into<Length>,
        right: impl Into<Length>,
        bottom: impl Into<Length>,
        left: impl Into<Length>,
    ) -> Self {
        Self {
            top: top.into().0,
            right: right.into().0,
            bottom: bottom.into().0,
            left: left.into().0,
        }
    }

    /// Room on the left and the right.
    pub fn x(each: impl Into<Length>) -> Self {
        let each = each.into().0;
        Self {
            right: each,
            left: each,
            ..Self::default()
        }
    }

    /// Room above and below.
    pub fn y(each: impl Into<Length>) -> Self {
        let each = each.into().0;
        Self {
            top: each,
            bottom: each,
            ..Self::default()
        }
    }

    /// `x` on the left and right, `y` above and below.
    pub fn xy(x: impl Into<Length>, y: impl Into<Length>) -> Self {
        let (x, y) = (x.into().0, y.into().0);
        Self {
            top: y,
            right: x,
            bottom: y,
            left: x,
        }
    }

    /// It with `top` above.
    #[must_use]
    pub fn top(self, top: impl Into<Length>) -> Self {
        Self {
            top: top.into().0,
            ..self
        }
    }

    /// It with `right` on the right.
    #[must_use]
    pub fn right(self, right: impl Into<Length>) -> Self {
        Self {
            right: right.into().0,
            ..self
        }
    }

    /// It with `bottom` below.
    #[must_use]
    pub fn bottom(self, bottom: impl Into<Length>) -> Self {
        Self {
            bottom: bottom.into().0,
            ..self
        }
    }

    /// It with `left` on the left.
    #[must_use]
    pub fn left(self, left: impl Into<Length>) -> Self {
        Self {
            left: left.into().0,
            ..self
        }
    }

    pub(crate) fn along(&self, axis: Axis) -> f32 {
        match axis {
            Axis::Across => self.left + self.right,
            Axis::Down => self.top + self.bottom,
        }
    }
}

macro_rules! insets_from {
    ($($number:ty),*) => {$(
        impl From<$number> for Insets {
            fn from(each: $number) -> Self {
                Self::all(each)
            }
        }
    )*};
}

insets_from!(Length, f32, f64, i32, u32);

/// A length in logical pixels, given as a whole number or a fraction:
/// `spacing(12)` and `spacing(12.5)` both take one.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd, Default)]
pub struct Length(pub f32);

impl From<f32> for Length {
    fn from(pixels: f32) -> Self {
        Self(pixels)
    }
}

impl From<f64> for Length {
    fn from(pixels: f64) -> Self {
        Self(pixels as f32)
    }
}

impl From<i32> for Length {
    fn from(pixels: i32) -> Self {
        Self(pixels as f32)
    }
}

impl From<u32> for Length {
    fn from(pixels: u32) -> Self {
        Self(pixels as f32)
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct Layout {
    pub(crate) margin: Insets,
    pub(crate) padding: Insets,
    pub(crate) align: [Align; 2],
    pub(crate) expand: [Option<bool>; 2],
    pub(crate) least: [f32; 2],
    pub(crate) shrink_limit: Option<f32>,
    pub(crate) most: [Option<f32>; 2],
    pub(crate) fixed_width: bool,
    pub(crate) cut: Option<f32>,
    pub(crate) share: Option<f32>,
    /// The most it takes across, its margins aside, and the width from
    /// which it eases toward that, centered in what it is given unless
    /// aligned to its start.
    pub(crate) clamp: Option<(f32, f32)>,
    pub(crate) cell: Cell,
    /// It keeps a corner at a point of the room it is given, in place of
    /// being aligned in it.
    pub(crate) corner: Option<Corner>,
    pub(crate) gives_way: Option<u32>,
    pub(crate) for_left_out: bool,
    pub(crate) collapses: bool,
    pub(crate) leaves_out: bool,
    pub(crate) is_switcher: bool,
    pub(crate) aspect_fit: Option<(f32, f32)>,
}

pub(crate) struct Alternate {
    pub(crate) when: When,
    pub(crate) layout: Layout,
    pub(crate) look: Look,
    pub(crate) styling: Vec<Styling>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum When {
    Below(f32),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Corner {
    pub(crate) at: (f32, f32),
    pub(crate) edge: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Cell {
    pub(crate) at: [usize; 2],
    pub(crate) span: [usize; 2],
}

impl Default for Cell {
    fn default() -> Self {
        Self {
            at: [0; 2],
            span: [1; 2],
        }
    }
}

/// Viewport, content length, and offset of a scroll view along its axis.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
#[non_exhaustive]
pub struct ScrollBounds {
    pub offset: f32,
    pub viewport: f32,
    pub content: f32,
    pub max_offset: f32,
    pub at_end: bool,
}

impl ScrollBounds {
    #[must_use]
    pub fn new(offset: f32, viewport: f32, content: f32) -> Self {
        let max_offset = (content - viewport).max(0.0);
        Self {
            offset,
            viewport,
            content,
            max_offset,
            at_end: offset >= max_offset - 0.5,
        }
    }

    #[must_use]
    pub fn offset(mut self, offset: f32) -> Self {
        self.offset = offset;
        self
    }

    #[must_use]
    pub fn viewport(mut self, viewport: f32) -> Self {
        self.viewport = viewport;
        self
    }

    #[must_use]
    pub fn content(mut self, content: f32) -> Self {
        self.content = content;
        self
    }

    #[must_use]
    pub fn max_offset(mut self, max_offset: f32) -> Self {
        self.max_offset = max_offset;
        self
    }

    #[must_use]
    pub fn at_end(mut self, at_end: bool) -> Self {
        self.at_end = at_end;
        self
    }
}

/// How a [`FrameSink`] maps its buffer onto the widget bounds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum FrameFit {
    #[default]
    Cover,
    /// Aspect-fits the whole frame centered inside the widget bounds without cropping.
    Contain,
    /// Maps 1:1 in physical device pixels without stretching.
    Exact,
}

pub(crate) struct Boxed<M> {
    pub(crate) axis: Axis,
    pub(crate) spacing: f32,
    pub(crate) homogeneous: bool,
    pub(crate) children: Vec<View<M>>,
}

pub(crate) struct Grid<M> {
    pub(crate) spacing: [f32; 2],
    pub(crate) homogeneous: [bool; 2],
    pub(crate) children: Vec<View<M>>,
}

pub(crate) struct Columns<M> {
    pub(crate) count: usize,
    pub(crate) spacing: [f32; 2],
    pub(crate) children: Vec<View<M>>,
}

pub(crate) struct Stack<M> {
    pub(crate) shown: Key,
    pub(crate) narrow: Option<f32>,
    pub(crate) fits: bool,
    pub(crate) owned: bool,
    pub(crate) size_to_active: bool,
    pub(crate) crossfade: Option<Spring>,
    pub(crate) slide: Option<(Spring, Axis)>,
    pub(crate) children: Vec<View<M>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ScrollTo {
    Start(usize),
    Sight(usize, usize),
}

pub(crate) struct LazyGrid<M> {
    pub(crate) columns: usize,
    pub(crate) fit: Option<(usize, usize)>,
    pub(crate) kept_width: bool,
    pub(crate) scroll_to: Option<(Key, ScrollTo)>,
    pub(crate) count: usize,
    pub(crate) cell: [f32; 2],
    pub(crate) spacing: [f32; 2],
    pub(crate) build: Rc<dyn Fn(usize) -> View<M>>,
    pub(crate) raised: Option<usize>,
}

pub(crate) struct LazyList<M> {
    pub(crate) count: usize,
    pub(crate) estimated: f32,
    pub(crate) spacing: f32,
    pub(crate) scroll_to: Option<(Key, ScrollTo)>,
    pub(crate) build: Rc<dyn Fn(usize) -> View<M>>,
}

pub(crate) struct Wrap<M> {
    pub(crate) spacing: [f32; 2],
    pub(crate) item_width: Option<(f32, f32)>,
    pub(crate) children: Vec<View<M>>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum FormPart {
    Form { most: f32 },
    Row,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ScrollOffsetTarget {
    pub(crate) generation: Key,
    pub(crate) offset: f32,
    pub(crate) animate: bool,
}

pub(crate) struct Scroll<M> {
    pub(crate) axis: Axis,
    pub(crate) content: Box<View<M>>,
    pub(crate) pinned: Option<Box<View<M>>>,
    pub(crate) grows: Option<f32>,
    pub(crate) paged: Option<usize>,
    pub(crate) bar_ends: BarEnds,
    pub(crate) covered: f32,
    pub(crate) covered_bottom: f32,
    pub(crate) glass_header: bool,
    pub(crate) full_bleed_top: bool,
    pub(crate) clip_top: bool,
    pub(crate) scroll_to: Option<ScrollOffsetTarget>,
    pub(crate) preserve_anchor: bool,
    pub(crate) hide_scrollbar: bool,
    pub(crate) cross_bleed: (f32, f32),
    pub(crate) edge_fade: f32,
}
