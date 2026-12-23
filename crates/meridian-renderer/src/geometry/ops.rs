use std::{
    fmt,
    marker::PhantomData,
    ops::{Add, AddAssign, Div, Mul, Sub, SubAssign},
};

use super::{Coordinate, FrameExtents, Point, Rectangle, Scale, Size};

impl<N: Coordinate, Kind> Sub<FrameExtents<N, Kind>> for Rectangle<N, Kind> {
    type Output = Self;

    fn sub(self, frame: FrameExtents<N, Kind>) -> Self {
        let w = self
            .size
            .w
            .saturating_sub(frame.left)
            .saturating_sub(frame.right);
        let h = self
            .size
            .h
            .saturating_sub(frame.top)
            .saturating_sub(frame.bottom);
        let loc = Point::new(
            self.loc.x.saturating_add(frame.left),
            self.loc.y.saturating_add(frame.top),
        );
        Self::new(loc, Size::new(w.max(N::ZERO), h.max(N::ZERO)))
    }
}

impl<N: Coordinate, Kind> From<(N, N)> for Point<N, Kind> {
    fn from((x, y): (N, N)) -> Self {
        Self::new(x, y)
    }
}

impl<N, Kind> From<Point<N, Kind>> for (N, N) {
    fn from(point: Point<N, Kind>) -> Self {
        (point.x, point.y)
    }
}

impl<N: Coordinate, Kind> From<(N, N)> for Size<N, Kind> {
    fn from((w, h): (N, N)) -> Self {
        Self::new(w, h)
    }
}

impl<N, Kind> From<Size<N, Kind>> for (N, N) {
    fn from(size: Size<N, Kind>) -> Self {
        (size.w, size.h)
    }
}

impl<N: Coordinate, Kind> Add for Point<N, Kind> {
    type Output = Self;

    fn add(self, other: Self) -> Self {
        Self::new(
            self.x.saturating_add(other.x),
            self.y.saturating_add(other.y),
        )
    }
}

impl<N: Coordinate, Kind> Sub for Point<N, Kind> {
    type Output = Self;

    fn sub(self, other: Self) -> Self {
        Self::new(
            self.x.saturating_sub(other.x),
            self.y.saturating_sub(other.y),
        )
    }
}

impl<N: Coordinate, Kind> AddAssign for Point<N, Kind> {
    fn add_assign(&mut self, other: Self) {
        *self = *self + other;
    }
}

impl<N: Coordinate, Kind> SubAssign for Point<N, Kind> {
    fn sub_assign(&mut self, other: Self) {
        *self = *self - other;
    }
}

impl<N: Coordinate, Kind> Add<Size<N, Kind>> for Point<N, Kind> {
    type Output = Self;

    fn add(self, size: Size<N, Kind>) -> Self {
        self + size.to_point()
    }
}

impl<N: Coordinate, Kind> Sub<Size<N, Kind>> for Point<N, Kind> {
    type Output = Self;

    fn sub(self, size: Size<N, Kind>) -> Self {
        self - size.to_point()
    }
}

impl<N: Coordinate, Kind> Add for Size<N, Kind> {
    type Output = Self;

    fn add(self, other: Self) -> Self {
        Self::new(
            self.w.saturating_add(other.w),
            self.h.saturating_add(other.h),
        )
    }
}

impl<N: Coordinate, Kind> Sub for Size<N, Kind> {
    type Output = Self;

    fn sub(self, other: Self) -> Self {
        Self::new(
            self.w.saturating_sub(other.w).max(N::ZERO),
            self.h.saturating_sub(other.h).max(N::ZERO),
        )
    }
}

impl<N: Coordinate, Kind> AddAssign for Size<N, Kind> {
    fn add_assign(&mut self, other: Self) {
        *self = *self + other;
    }
}

impl<N: Coordinate, Kind> SubAssign for Size<N, Kind> {
    fn sub_assign(&mut self, other: Self) {
        *self = *self - other;
    }
}

impl<N: Coordinate + Mul<Output = N>, Kind> Mul<N> for Size<N, Kind> {
    type Output = Self;

    fn mul(self, factor: N) -> Self {
        Self::new(self.w * factor, self.h * factor)
    }
}

impl<N: Coordinate + Div<Output = N>, Kind> Div<N> for Size<N, Kind> {
    type Output = Self;

    fn div(self, divisor: N) -> Self {
        Self::new(self.w / divisor, self.h / divisor)
    }
}

impl<N: Coordinate + Div<Output = N>, Kind, Other> Div<Size<N, Other>> for Size<N, Kind> {
    type Output = Scale<N>;

    fn div(self, other: Size<N, Other>) -> Scale<N> {
        Scale {
            x: self.w / other.w,
            y: self.h / other.h,
        }
    }
}

impl<N: Copy, Kind> Clone for Point<N, Kind> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<N: Copy, Kind> Copy for Point<N, Kind> {}

impl<N: Copy, Kind> Clone for Size<N, Kind> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<N: Copy, Kind> Copy for Size<N, Kind> {}

impl<N: Copy, Kind> Clone for Rectangle<N, Kind> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<N: Copy, Kind> Copy for Rectangle<N, Kind> {}

impl<N: Copy, Kind> Clone for FrameExtents<N, Kind> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<N: Copy, Kind> Copy for FrameExtents<N, Kind> {}

impl<N: PartialEq, Kind> PartialEq for Point<N, Kind> {
    fn eq(&self, other: &Self) -> bool {
        self.x == other.x && self.y == other.y
    }
}

impl<N: Eq, Kind> Eq for Point<N, Kind> {}

impl<N: PartialEq, Kind> PartialEq for Size<N, Kind> {
    fn eq(&self, other: &Self) -> bool {
        self.w == other.w && self.h == other.h
    }
}

impl<N: Eq, Kind> Eq for Size<N, Kind> {}

impl<N: PartialEq, Kind> PartialEq for Rectangle<N, Kind> {
    fn eq(&self, other: &Self) -> bool {
        self.loc == other.loc && self.size == other.size
    }
}

impl<N: Eq, Kind> Eq for Rectangle<N, Kind> {}

impl<N: PartialEq, Kind> PartialEq for FrameExtents<N, Kind> {
    fn eq(&self, other: &Self) -> bool {
        (&self.left, &self.right, &self.top, &self.bottom)
            == (&other.left, &other.right, &other.top, &other.bottom)
    }
}

impl<N: Default, Kind> Default for Point<N, Kind> {
    fn default() -> Self {
        Self::new(N::default(), N::default())
    }
}

impl<N: Default, Kind> Default for Size<N, Kind> {
    fn default() -> Self {
        Self {
            w: N::default(),
            h: N::default(),
            kind: PhantomData,
        }
    }
}

impl<N: Default, Kind> Default for Rectangle<N, Kind> {
    fn default() -> Self {
        Self {
            loc: Point::default(),
            size: Size::default(),
        }
    }
}

impl<N: Default, Kind> Default for FrameExtents<N, Kind> {
    fn default() -> Self {
        Self::new(N::default(), N::default(), N::default(), N::default())
    }
}

fn space<Kind>() -> &'static str {
    let name = std::any::type_name::<Kind>();
    name.rsplit("::").next().unwrap_or(name)
}

impl<N: fmt::Debug, Kind> fmt::Debug for Point<N, Kind> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "Point<{}>({:?}, {:?})",
            space::<Kind>(),
            self.x,
            self.y
        )
    }
}

impl<N: fmt::Debug, Kind> fmt::Debug for Size<N, Kind> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "Size<{}>({:?}x{:?})",
            space::<Kind>(),
            self.w,
            self.h
        )
    }
}

impl<N: fmt::Debug, Kind> fmt::Debug for Rectangle<N, Kind> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "Rectangle<{}>({:?}, {:?} {:?}x{:?})",
            space::<Kind>(),
            self.loc.x,
            self.loc.y,
            self.size.w,
            self.size.h
        )
    }
}

impl<N: fmt::Debug, Kind> fmt::Debug for FrameExtents<N, Kind> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("FrameExtents")
            .field("left", &self.left)
            .field("right", &self.right)
            .field("top", &self.top)
            .field("bottom", &self.bottom)
            .finish()
    }
}
