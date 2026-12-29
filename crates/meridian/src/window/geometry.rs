use super::{CORNER_RADIUS, Window};
use crate::{
    geometry::{Logical, Point, Rectangle, Size},
    scene,
    settings::WindowBorder,
    tiling::Fit,
    titlebar,
    xdg::{self, Toplevel},
};

const SMALLEST: i32 = 32;

/// The middle of a box.
pub fn center(rect: Rectangle<i32, Logical>) -> Point<f64, Logical> {
    let rect = rect.to_f64();
    rect.loc + Point::from((rect.size.w / 2.0, rect.size.h / 2.0))
}

impl Window {
    /// Unscaled corner radius from the canvas or the default frame radius.
    pub fn base_corner_radius(&self) -> i32 {
        crate::compositor::with_states(self.wl_surface(), crate::canvas::round)
            .unwrap_or(CORNER_RADIUS)
    }

    /// How round its frame's corners are, at rest: as its canvas says, or
    /// as clients drawing their own frames round theirs, scaled by the
    /// corner size.
    pub fn corner_radius(&self) -> i32 {
        (f64::from(self.base_corner_radius()) * f64::from(self.corner_scale)).round() as i32
    }

    /// Whether `point` of the layout is on the window as it shows at rest:
    /// within its frame, and inside the corners Meridian rounds.
    pub fn holds(&self, point: Point<f64, Logical>) -> bool {
        let frame = self.frame().to_f64();
        if !frame.contains(point) {
            return false;
        }
        if self.square() || !self.gets_shadow() {
            return true;
        }
        // As the shader does, a corner takes no more than half the shorter
        // side.
        let radius = f64::from(self.corner_radius()).min(frame.size.w.min(frame.size.h) / 2.0);
        let middle = |at: f64, start: f64, length: f64| {
            if at < start + radius {
                Some(start + radius)
            } else if at > start + length - radius {
                Some(start + length - radius)
            } else {
                None
            }
        };
        let (Some(x), Some(y)) = (
            middle(point.x, frame.loc.x, frame.size.w),
            middle(point.y, frame.loc.y, frame.size.h),
        ) else {
            return true;
        };
        (point.x - x).hypot(point.y - y) <= radius
    }

    /// How wide its part of `border` is: none unless a custom outer border is
    /// active on a round window with Meridian's shadow.
    pub fn border_width(&self, border: Option<WindowBorder>) -> i32 {
        border
            .filter(|border| border.is_custom() && self.gets_shadow() && !self.square())
            .map_or(0, |border| border.width)
    }

    /// Its frame with its border around it.
    pub fn bordered_frame(&self, border: Option<WindowBorder>) -> Rectangle<i32, Logical> {
        let width = self.border_width(border);
        let frame = self.frame();
        Rectangle::new(
            frame.loc - Point::from((width, width)),
            frame.size + Size::from((2 * width, 2 * width)),
        )
    }

    /// Square, without a shadow: fullscreen or covering an output, or
    /// fitted to one without room around it.
    pub fn square(&self) -> bool {
        self.fullscreen() || self.covering.is_some() || (self.fit != Fit::Floating && !self.gapped)
    }

    pub fn titlebar_height(&self) -> i32 {
        if self.fullscreen() {
            0
        } else {
            self.framed_titlebar_height()
        }
    }

    /// The titlebar's height out of fullscreen.
    pub fn framed_titlebar_height(&self) -> i32 {
        if self.decorated && !self.titlebar_off {
            titlebar::HEIGHT
        } else {
            0
        }
    }

    /// Takes in a commit to its surfaces.
    pub fn surfaces_committed(&mut self) {
        self.bbox = scene::bbox(&self.root, Point::default());
        self.geometry = xdg::geometry_of(&self.root)
            .and_then(|geometry| geometry.intersection(self.bbox))
            .unwrap_or(self.bbox);
    }

    /// What its surfaces cover, from the root surface's origin: for an X11
    /// window, its buffer, or the size it was last given before it has one.
    pub fn bbox(&self) -> Rectangle<i32, Logical> {
        match self.x11() {
            Some(x11) => Rectangle::from_size(
                scene::view(&self.root).map_or_else(|| x11.last_configure().size, |view| view.dst),
            ),
            None => self.bbox,
        }
    }

    /// The window's geometry its client set, within what its surfaces
    /// cover, or all they cover when it set none; an X11 window's is its
    /// buffer less the frame its client draws around it.
    pub fn geometry(&self) -> Rectangle<i32, Logical> {
        if let Some(x11) = self.x11() {
            return self.bbox() - x11.frame_extents();
        }
        self.geometry
    }

    /// The window without what the client draws outside its geometry, and the
    /// titlebar above it when there is one, in the layout.
    pub fn frame(&self) -> Rectangle<i32, Logical> {
        let size = self.geometry().size;
        Rectangle::new(
            self.location,
            (size.w, size.h + self.titlebar_height()).into(),
        )
    }

    /// Where the client's window geometry starts, in the layout.
    pub fn content_origin(&self) -> Point<i32, Logical> {
        self.location + Point::from((0, self.titlebar_height()))
    }

    fn size_limits(&self) -> (Size<i32, Logical>, Size<i32, Logical>) {
        if let Some(x11) = self.x11() {
            return (
                x11.min_size().unwrap_or_default(),
                x11.max_size().unwrap_or_default(),
            );
        }
        self.toplevel()
            .map(Toplevel::size_limits)
            .unwrap_or_default()
    }

    /// Whether both axes are locked to identical positive minimum and maximum limits.
    pub fn is_fixed_size(&self) -> bool {
        let (min, max) = self.size_limits();
        min.w > 0 && max.w > 0 && min.w == max.w && min.h > 0 && max.h > 0 && min.h == max.h
    }

    /// Whether the window can be resized interactively along at least one axis.
    pub fn can_resize(&self) -> bool {
        !self.is_fixed_size()
    }

    fn fits_frame(&self, area: Size<i32, Logical>) -> bool {
        let (min, max) = self.size_limits();
        let content_h = (area.h - self.framed_titlebar_height()).max(1);
        min.w <= area.w
            && min.h <= content_h
            && (max.w == 0 || max.w >= area.w)
            && (max.h == 0 || max.h >= content_h)
    }

    /// Whether the window's size limits allow maximizing into `work_area`
    /// (logical frame dimensions, titlebar included).
    pub fn can_maximize(&self, work_area: Option<Size<i32, Logical>>) -> bool {
        if self.is_fixed_size() {
            return false;
        }
        work_area.is_none_or(|area| self.fits_frame(area))
    }

    /// Whether the window's size limits allow tiling into `tile_area`
    /// (logical frame dimensions, titlebar included).
    pub fn can_tile(&self, tile_area: Size<i32, Logical>) -> bool {
        if self.is_fixed_size() {
            return false;
        }
        self.fits_frame(tile_area)
    }

    /// A size for the client's surface within what it allows, so that one
    /// of a fixed size keeps it.
    pub fn within_limits(&self, size: Size<i32, Logical>) -> Size<i32, Logical> {
        let (min, max) = self.size_limits();
        let clamp = |value: i32, min: i32, max: i32| {
            let value = value.max(min);
            if max > 0 { value.min(max) } else { value }
        };
        (clamp(size.w, min.w, max.w), clamp(size.h, min.h, max.h)).into()
    }

    /// The smallest and largest frame, titlebar included, that
    /// [`Window::bounded_size`] leaves it.
    pub fn frame_bounds(&self, narrowest: i32) -> (Size<i32, Logical>, Size<i32, Logical>) {
        let titlebar = Size::from((0, self.titlebar_height()));
        let largest = i32::MAX / 2;
        (
            self.bounded_size((1, 1).into(), narrowest) + titlebar,
            self.bounded_size((largest, largest).into(), narrowest) + titlebar,
        )
    }

    /// A size for the client's surface, held within what it asked for and
    /// what keeps the window usable.
    pub fn bounded_size(&self, size: Size<i32, Logical>, narrowest: i32) -> Size<i32, Logical> {
        let (min, max) = self.size_limits();
        let clamp = |value: i32, min: i32, max: i32, floor: i32| {
            let value = value.max(min).max(floor);
            if max > 0 { value.min(max) } else { value }
        };
        let floor = if self.titlebar_height() > 0 {
            narrowest.max(SMALLEST)
        } else {
            SMALLEST
        };
        (
            clamp(size.w, min.w, max.w, floor),
            clamp(size.h, min.h, max.h, SMALLEST),
        )
            .into()
    }
}
