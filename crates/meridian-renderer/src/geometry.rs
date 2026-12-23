//! Points, sizes and rectangles, each in the coordinate space it belongs
//! to, and the scales and transforms that take them from one to another.
//!
//! Integer arithmetic saturates on overflow, and a size never
//! goes below zero.

mod ops;
mod transform;

use std::{
    fmt,
    marker::PhantomData,
    ops::{Add, Mul, Sub},
};

pub use self::transform::Transform;

/// The compositor's space, the one windows are laid out in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Logical;

/// A display's pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Physical;

/// A client buffer's pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Buffer;

/// Pixels of no space in particular, as of an image.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Raw;

mod sealed {
    pub trait Sealed {}
    impl Sealed for i32 {}
    impl Sealed for f64 {}
}

/// What coordinates are counted in: whole pixels, or fractions of them.
pub trait Coordinate:
    sealed::Sealed + Copy + Default + PartialOrd + fmt::Debug + Add<Output = Self> + Sub<Output = Self>
{
    const ZERO: Self;

    fn to_f64(self) -> f64;
    #[must_use]
    fn saturating_add(self, other: Self) -> Self;
    #[must_use]
    fn saturating_sub(self, other: Self) -> Self;
    #[must_use]
    fn upscale(self, scale: Self) -> Self;
    #[must_use]
    fn downscale(self, scale: Self) -> Self;

    #[must_use]
    fn min(self, other: Self) -> Self {
        if other < self { other } else { self }
    }

    #[must_use]
    fn max(self, other: Self) -> Self {
        if other > self { other } else { self }
    }

    fn non_negative(self) -> bool {
        self >= Self::ZERO
    }
}

impl Coordinate for i32 {
    const ZERO: Self = 0;

    fn to_f64(self) -> f64 {
        f64::from(self)
    }

    fn saturating_add(self, other: Self) -> Self {
        i32::saturating_add(self, other)
    }

    fn saturating_sub(self, other: Self) -> Self {
        i32::saturating_sub(self, other)
    }

    fn upscale(self, scale: Self) -> Self {
        self.saturating_mul(scale)
    }

    fn downscale(self, scale: Self) -> Self {
        self / scale
    }
}

impl Coordinate for f64 {
    const ZERO: Self = 0.0;

    fn to_f64(self) -> f64 {
        self
    }

    fn saturating_add(self, other: Self) -> Self {
        self + other
    }

    fn saturating_sub(self, other: Self) -> Self {
        self - other
    }

    fn upscale(self, scale: Self) -> Self {
        self * scale
    }

    fn downscale(self, scale: Self) -> Self {
        self / scale
    }
}

fn whole(value: f64) -> i32 {
    value as i32
}

/// How much bigger one space is than another, across and down.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Scale<N: Coordinate> {
    pub x: N,
    pub y: N,
}

impl<N: Coordinate> Scale<N> {
    pub fn to_f64(self) -> Scale<f64> {
        Scale {
            x: self.x.to_f64(),
            y: self.y.to_f64(),
        }
    }
}

impl<N: Coordinate> From<N> for Scale<N> {
    fn from(scale: N) -> Self {
        Self { x: scale, y: scale }
    }
}

impl<N: Coordinate> From<(N, N)> for Scale<N> {
    fn from((x, y): (N, N)) -> Self {
        Self { x, y }
    }
}

impl<N: Coordinate, T: Into<Scale<N>>> Mul<T> for Scale<N> {
    type Output = Self;

    fn mul(self, other: T) -> Self {
        let other = other.into();
        Self {
            x: self.x.upscale(other.x),
            y: self.y.upscale(other.y),
        }
    }
}

pub struct Point<N, Kind> {
    pub x: N,
    pub y: N,
    kind: PhantomData<Kind>,
}

pub struct Size<N, Kind> {
    pub w: N,
    pub h: N,
    kind: PhantomData<Kind>,
}

pub struct Rectangle<N, Kind> {
    pub loc: Point<N, Kind>,
    pub size: Size<N, Kind>,
}

/// What a client draws around its window's content, as its shadows.
pub struct FrameExtents<N, Kind> {
    pub left: N,
    pub right: N,
    pub top: N,
    pub bottom: N,
    kind: PhantomData<Kind>,
}

impl<N, Kind> Point<N, Kind> {
    pub const fn new(x: N, y: N) -> Self {
        Self {
            x,
            y,
            kind: PhantomData,
        }
    }
}

impl<N: Coordinate, Kind> Point<N, Kind> {
    /// The size from the origin to it, which is in its positive quarter.
    pub fn to_size(self) -> Size<N, Kind> {
        Size::new(self.x, self.y)
    }

    pub fn to_f64(self) -> Point<f64, Kind> {
        Point::new(self.x.to_f64(), self.y.to_f64())
    }

    #[must_use]
    pub fn upscale(self, scale: impl Into<Scale<N>>) -> Self {
        let scale = scale.into();
        Self::new(self.x.upscale(scale.x), self.y.upscale(scale.y))
    }

    #[must_use]
    pub fn downscale(self, scale: impl Into<Scale<N>>) -> Self {
        let scale = scale.into();
        Self::new(self.x.downscale(scale.x), self.y.downscale(scale.y))
    }
}

impl<Kind> Point<f64, Kind> {
    pub fn to_i32_round(self) -> Point<i32, Kind> {
        Point::new(whole(self.x.round()), whole(self.y.round()))
    }

    pub fn to_i32_floor(self) -> Point<i32, Kind> {
        Point::new(whole(self.x.floor()), whole(self.y.floor()))
    }

    pub fn to_i32_ceil(self) -> Point<i32, Kind> {
        Point::new(whole(self.x.ceil()), whole(self.y.ceil()))
    }
}

impl<N: Coordinate> Point<N, Logical> {
    pub fn to_physical(self, scale: impl Into<Scale<N>>) -> Point<N, Physical> {
        let scale = scale.into();
        Point::new(self.x.upscale(scale.x), self.y.upscale(scale.y))
    }

    pub fn to_physical_precise_round<S: Coordinate>(
        self,
        scale: impl Into<Scale<S>>,
    ) -> Point<i32, Physical> {
        self.to_f64()
            .to_physical(scale.into().to_f64())
            .to_i32_round()
    }

    /// In a buffer shown on a surface of `area` with `transform`.
    pub fn to_buffer(
        self,
        scale: impl Into<Scale<N>>,
        transform: Transform,
        area: &Size<N, Logical>,
    ) -> Point<N, Buffer> {
        let point = transform.transform_point_in(self, area);
        let scale = scale.into();
        Point::new(point.x.upscale(scale.x), point.y.upscale(scale.y))
    }
}

impl<N: Coordinate> Point<N, Physical> {
    pub fn to_logical(self, scale: impl Into<Scale<N>>) -> Point<N, Logical> {
        let scale = scale.into();
        Point::new(self.x.downscale(scale.x), self.y.downscale(scale.y))
    }
}

impl<N: Coordinate> Point<N, Buffer> {
    /// On a surface of the buffer's `area` shown with `transform`.
    pub fn to_logical(
        self,
        scale: impl Into<Scale<N>>,
        transform: Transform,
        area: &Size<N, Buffer>,
    ) -> Point<N, Logical> {
        let point = transform.invert().transform_point_in(self, area);
        let scale = scale.into();
        Point::new(point.x.downscale(scale.x), point.y.downscale(scale.y))
    }
}

impl<N: Coordinate, Kind> Size<N, Kind> {
    pub fn new(w: N, h: N) -> Self {
        debug_assert!(
            w.non_negative() && h.non_negative(),
            "a negative size: {w:?}x{h:?}"
        );
        Self {
            w,
            h,
            kind: PhantomData,
        }
    }

    pub fn to_point(self) -> Point<N, Kind> {
        Point::new(self.w, self.h)
    }

    pub fn to_f64(self) -> Size<f64, Kind> {
        Size::new(self.w.to_f64(), self.h.to_f64())
    }

    #[must_use]
    pub fn upscale(self, scale: impl Into<Scale<N>>) -> Self {
        let scale = scale.into();
        Self::new(self.w.upscale(scale.x), self.h.upscale(scale.y))
    }

    #[must_use]
    pub fn downscale(self, scale: impl Into<Scale<N>>) -> Self {
        let scale = scale.into();
        Self::new(self.w.downscale(scale.x), self.h.downscale(scale.y))
    }

    #[must_use]
    pub fn clamp(self, min: impl Into<Self>, max: impl Into<Self>) -> Self {
        let (min, max) = (min.into(), max.into());
        Self::new(self.w.max(min.w).min(max.w), self.h.max(min.h).min(max.h))
    }

    /// Whether it covers nothing, either way.
    pub fn is_empty(&self) -> bool {
        self.w == N::ZERO || self.h == N::ZERO
    }
}

impl<Kind> Size<f64, Kind> {
    pub fn to_i32_round(self) -> Size<i32, Kind> {
        Size::new(whole(self.w.round()), whole(self.h.round()))
    }

    pub fn to_i32_floor(self) -> Size<i32, Kind> {
        Size::new(whole(self.w.floor()), whole(self.h.floor()))
    }

    pub fn to_i32_ceil(self) -> Size<i32, Kind> {
        Size::new(whole(self.w.ceil()), whole(self.h.ceil()))
    }
}

impl<N: Coordinate> Size<N, Logical> {
    pub fn to_physical(self, scale: impl Into<Scale<N>>) -> Size<N, Physical> {
        let scale = scale.into();
        Size::new(self.w.upscale(scale.x), self.h.upscale(scale.y))
    }

    pub fn to_physical_precise_round<S: Coordinate>(
        self,
        scale: impl Into<Scale<S>>,
    ) -> Size<i32, Physical> {
        self.to_f64()
            .to_physical(scale.into().to_f64())
            .to_i32_round()
    }

    /// The size of a buffer shown at it with `transform`.
    pub fn to_buffer(self, scale: impl Into<Scale<N>>, transform: Transform) -> Size<N, Buffer> {
        let scale = scale.into();
        transform.transform_size(Size::new(self.w.upscale(scale.x), self.h.upscale(scale.y)))
    }
}

impl<N: Coordinate> Size<N, Physical> {
    pub fn to_logical(self, scale: impl Into<Scale<N>>) -> Size<N, Logical> {
        let scale = scale.into();
        Size::new(self.w.downscale(scale.x), self.h.downscale(scale.y))
    }
}

impl<N: Coordinate> Size<N, Buffer> {
    /// The size a buffer of it shows at with `transform`.
    pub fn to_logical(self, scale: impl Into<Scale<N>>, transform: Transform) -> Size<N, Logical> {
        let scale = scale.into();
        transform.invert().transform_size(Size::new(
            self.w.downscale(scale.x),
            self.h.downscale(scale.y),
        ))
    }
}

impl<N: Coordinate, Kind> Rectangle<N, Kind> {
    pub fn new(loc: Point<N, Kind>, size: Size<N, Kind>) -> Self {
        Self { loc, size }
    }

    pub fn from_size(size: Size<N, Kind>) -> Self {
        Self::new(Point::new(N::ZERO, N::ZERO), size)
    }

    pub fn zero() -> Self {
        Self::from_size(Size::new(N::ZERO, N::ZERO))
    }

    /// From its top left corner to its bottom right one.
    pub fn from_extremities(
        top_left: impl Into<Point<N, Kind>>,
        bottom_right: impl Into<Point<N, Kind>>,
    ) -> Self {
        let top_left = top_left.into();
        Self::new(top_left, (bottom_right.into() - top_left).to_size())
    }

    fn end(self) -> Point<N, Kind> {
        self.loc + self.size
    }

    pub fn to_f64(self) -> Rectangle<f64, Kind> {
        Rectangle::new(self.loc.to_f64(), self.size.to_f64())
    }

    #[must_use]
    pub fn upscale(self, scale: impl Into<Scale<N>>) -> Self {
        let scale = scale.into();
        Self::new(self.loc.upscale(scale), self.size.upscale(scale))
    }

    #[must_use]
    pub fn downscale(self, scale: impl Into<Scale<N>>) -> Self {
        let scale = scale.into();
        Self::new(self.loc.downscale(scale), self.size.downscale(scale))
    }

    pub fn is_empty(&self) -> bool {
        self.size.is_empty()
    }

    /// Whether `point` is in it; its bottom and right edges are not.
    pub fn contains(self, point: impl Into<Point<N, Kind>>) -> bool {
        let (point, end) = (point.into(), self.end());
        point.x >= self.loc.x && point.x < end.x && point.y >= self.loc.y && point.y < end.y
    }

    pub fn contains_rect(self, rect: impl Into<Self>) -> bool {
        let rect = rect.into();
        let (end, inner) = (self.end(), rect.end());
        rect.loc.x >= self.loc.x && rect.loc.y >= self.loc.y && inner.x <= end.x && inner.y <= end.y
    }

    /// Whether they share some area; edges touching are not enough.
    pub fn overlaps(self, other: impl Into<Self>) -> bool {
        let other = other.into();
        let (end, other_end) = (self.end(), other.end());
        self.loc.x < other_end.x
            && other.loc.x < end.x
            && self.loc.y < other_end.y
            && other.loc.y < end.y
    }

    pub fn intersection(self, other: impl Into<Self>) -> Option<Self> {
        let other = other.into();
        if !self.overlaps(other) {
            return None;
        }
        let (end, other_end) = (self.end(), other.end());
        Some(Self::from_extremities(
            (self.loc.x.max(other.loc.x), self.loc.y.max(other.loc.y)),
            (end.x.min(other_end.x), end.y.min(other_end.y)),
        ))
    }

    /// The smallest rectangle covering both.
    #[must_use]
    pub fn merge(self, other: Self) -> Self {
        let (end, other_end) = (self.end(), other.end());
        Self::from_extremities(
            (self.loc.x.min(other.loc.x), self.loc.y.min(other.loc.y)),
            (end.x.max(other_end.x), end.y.max(other_end.y)),
        )
    }

    /// Removes every area covered by `others` from `left`, reusing `next`
    /// only when an item in `others` actually overlaps `left`.
    pub(crate) fn subtract_rects_into(
        left: &mut Vec<Self>,
        next: &mut Vec<Self>,
        others: impl IntoIterator<Item = Self>,
    ) {
        for other in others {
            if left.is_empty() {
                break;
            }
            if other.is_empty() || !left.iter().any(|rect| rect.overlaps(other)) {
                continue;
            }
            next.clear();
            next.reserve(left.len());
            for &rect in left.iter() {
                match rect.intersection(other) {
                    None => next.push(rect),
                    Some(cut) => next.extend(rect.around(cut)),
                }
            }
            std::mem::swap(left, next);
        }
    }

    /// What of `rects` none of `others` covers, as rectangles that do not
    /// overlap one another unless `rects` did.
    pub fn subtract_rects_many(
        rects: impl IntoIterator<Item = Self>,
        others: impl IntoIterator<Item = Self>,
    ) -> Vec<Self> {
        let mut left: Vec<Self> = rects.into_iter().collect();
        let mut next = Vec::new();
        Self::subtract_rects_into(&mut left, &mut next, others);
        left
    }

    fn around(self, cut: Self) -> impl Iterator<Item = Self> {
        let (end, cut_end) = (self.end(), cut.end());
        [
            Self::from_extremities(self.loc, (end.x, cut.loc.y)),
            Self::from_extremities((self.loc.x, cut.loc.y), (cut.loc.x, cut_end.y)),
            Self::from_extremities((cut_end.x, cut.loc.y), (end.x, cut_end.y)),
            Self::from_extremities((self.loc.x, cut_end.y), end),
        ]
        .into_iter()
        .filter(|piece| !piece.is_empty())
    }
}

impl<Kind> Rectangle<f64, Kind> {
    /// Its corner and size each rounded.
    pub fn to_i32_round(self) -> Rectangle<i32, Kind> {
        Rectangle::new(self.loc.to_i32_round(), self.size.to_i32_round())
    }

    /// The whole pixels that cover all of it.
    pub fn to_i32_up(self) -> Rectangle<i32, Kind> {
        Rectangle::from_extremities(self.loc.to_i32_floor(), self.end().to_i32_ceil())
    }
}

impl<N: Coordinate> Rectangle<N, Logical> {
    pub fn to_physical(self, scale: impl Into<Scale<N>>) -> Rectangle<N, Physical> {
        let scale = scale.into();
        Rectangle::new(self.loc.to_physical(scale), self.size.to_physical(scale))
    }

    pub fn to_physical_precise_round<S: Coordinate>(
        self,
        scale: impl Into<Scale<S>>,
    ) -> Rectangle<i32, Physical> {
        self.to_f64()
            .to_physical(scale.into().to_f64())
            .to_i32_round()
    }

    /// Where in a buffer shown on a surface of `area` with `transform`.
    pub fn to_buffer(
        self,
        scale: impl Into<Scale<N>>,
        transform: Transform,
        area: &Size<N, Logical>,
    ) -> Rectangle<N, Buffer> {
        let rect = transform.transform_rect_in(self, area);
        let scale = scale.into();
        Rectangle::new(
            Point::new(rect.loc.x.upscale(scale.x), rect.loc.y.upscale(scale.y)),
            Size::new(rect.size.w.upscale(scale.x), rect.size.h.upscale(scale.y)),
        )
    }
}

impl<N: Coordinate> Rectangle<N, Physical> {
    pub fn to_logical(self, scale: impl Into<Scale<N>>) -> Rectangle<N, Logical> {
        let scale = scale.into();
        Rectangle::new(self.loc.to_logical(scale), self.size.to_logical(scale))
    }
}

impl<N: Coordinate> Rectangle<N, Buffer> {
    /// Where on a surface of the buffer's `area` shown with `transform`.
    pub fn to_logical(
        self,
        scale: impl Into<Scale<N>>,
        transform: Transform,
        area: &Size<N, Buffer>,
    ) -> Rectangle<N, Logical> {
        let rect = transform.invert().transform_rect_in(self, area);
        let scale = scale.into();
        Rectangle::new(
            Point::new(rect.loc.x.downscale(scale.x), rect.loc.y.downscale(scale.y)),
            Size::new(
                rect.size.w.downscale(scale.x),
                rect.size.h.downscale(scale.y),
            ),
        )
    }
}

impl<N, Kind> FrameExtents<N, Kind> {
    pub const fn new(left: N, right: N, top: N, bottom: N) -> Self {
        Self {
            left,
            right,
            top,
            bottom,
            kind: PhantomData,
        }
    }
}

#[cfg(test)]
mod tests;
