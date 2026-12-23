use super::{Coordinate, Point, Rectangle, Size};

/// How content is turned to be shown: a turn counterclockwise, after a
/// flip around the vertical axis for the flipped ones, as `wl_output` has it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Transform {
    #[default]
    Normal,
    _90,
    _180,
    _270,
    Flipped,
    Flipped90,
    Flipped180,
    Flipped270,
}

impl Transform {
    pub const ALL: [Self; 8] = [
        Self::Normal,
        Self::_90,
        Self::_180,
        Self::_270,
        Self::Flipped,
        Self::Flipped90,
        Self::Flipped180,
        Self::Flipped270,
    ];

    pub fn flipped(self) -> bool {
        matches!(
            self,
            Self::Flipped | Self::Flipped90 | Self::Flipped180 | Self::Flipped270
        )
    }

    pub fn degrees(self) -> u32 {
        match self {
            Self::Normal | Self::Flipped => 0,
            Self::_90 | Self::Flipped90 => 90,
            Self::_180 | Self::Flipped180 => 180,
            Self::_270 | Self::Flipped270 => 270,
        }
    }

    fn of(flipped: bool, degrees: u32) -> Self {
        Self::ALL[usize::from(flipped) * 4 + (degrees % 360 / 90) as usize]
    }

    /// The transform that undoes it: a flip is its own undoing, and a turn
    /// is undone by the opposite one.
    #[must_use]
    pub fn invert(self) -> Self {
        if self.flipped() {
            self
        } else {
            Self::of(false, 360 - self.degrees())
        }
    }

    fn sideways(self) -> bool {
        self.degrees() % 180 == 90
    }

    pub fn transform_size<N: Coordinate, Kind>(self, size: Size<N, Kind>) -> Size<N, Kind> {
        if self.sideways() {
            Size::new(size.h, size.w)
        } else {
            size
        }
    }

    /// `point` in content of `area`, in that content transformed.
    pub fn transform_point_in<N: Coordinate, Kind>(
        self,
        point: Point<N, Kind>,
        area: &Size<N, Kind>,
    ) -> Point<N, Kind> {
        let (x, y) = (point.x, point.y);
        let (from_right, from_bottom) = (area.w - x, area.h - y);
        let (x, y) = match self {
            Self::Normal => (x, y),
            Self::_90 => (from_bottom, x),
            Self::_180 => (from_right, from_bottom),
            Self::_270 => (y, from_right),
            Self::Flipped => (from_right, y),
            Self::Flipped90 => (y, x),
            Self::Flipped180 => (x, from_bottom),
            Self::Flipped270 => (from_bottom, from_right),
        };
        Point::new(x, y)
    }

    /// `rect` in content of `area`, in that content transformed.
    pub fn transform_rect_in<N: Coordinate, Kind>(
        self,
        rect: Rectangle<N, Kind>,
        area: &Size<N, Kind>,
    ) -> Rectangle<N, Kind> {
        let corners = [rect.loc, rect.loc + rect.size].map(|at| self.transform_point_in(at, area));
        let top_left = Point::new(
            corners[0].x.min(corners[1].x),
            corners[0].y.min(corners[1].y),
        );
        Rectangle::new(top_left, self.transform_size(rect.size))
    }

    /// Its number in `wl_output`'s transform enum, which buffer transforms
    /// use too.
    pub const fn wire(self) -> u32 {
        match self {
            Self::Normal => 0,
            Self::_90 => 1,
            Self::_180 => 2,
            Self::_270 => 3,
            Self::Flipped => 4,
            Self::Flipped90 => 5,
            Self::Flipped180 => 6,
            Self::Flipped270 => 7,
        }
    }

    /// The transform numbered `wire` in `wl_output`'s enum, normal for a
    /// number it does not have.
    pub const fn of_wire(wire: u32) -> Self {
        match wire {
            1 => Self::_90,
            2 => Self::_180,
            3 => Self::_270,
            4 => Self::Flipped,
            5 => Self::Flipped90,
            6 => Self::Flipped180,
            7 => Self::Flipped270,
            _ => Self::Normal,
        }
    }
}
