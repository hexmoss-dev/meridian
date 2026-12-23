use wayland_server::protocol::wl_surface::WlSurface;

use crate::{
    compositor::{client_scale_of, from_client_rect},
    geometry::{Logical, Point, Rectangle, Size},
    scene,
    window::Window,
    xdg::{Popup, popups_of},
};

pub(crate) fn resolve_popup_rect(
    origin: Point<i32, Logical>,
    offset: Point<i32, Logical>,
    window_geometry: Rectangle<i32, Logical>,
    view: Option<(Point<i32, Logical>, Size<i32, Logical>)>,
    committed_client_geometry: Option<Rectangle<i32, Logical>>,
    client_scale: f64,
) -> Option<Rectangle<i32, Logical>> {
    if window_geometry.size.w > 0 && window_geometry.size.h > 0 {
        return Some(Rectangle::new(
            origin + offset + window_geometry.loc,
            window_geometry.size,
        ));
    }
    if let Some((view_offset, dst)) = view
        && dst.w > 0
        && dst.h > 0
    {
        return Some(Rectangle::new(origin + offset + view_offset, dst));
    }
    let configured = from_client_rect(committed_client_geometry?, client_scale);
    (configured.size.w > 0 && configured.size.h > 0)
        .then_some(Rectangle::new(origin + offset, configured.size))
}

pub(crate) fn popup_bounds(
    popup: &Popup,
    origin: Point<i32, Logical>,
    offset: Point<i32, Logical>,
) -> Option<Rectangle<i32, Logical>> {
    if popup.dismissed() || !scene::is_mapped(popup.wl_surface()) {
        return None;
    }
    resolve_popup_rect(
        origin,
        offset,
        popup.window_geometry(),
        scene::view(popup.wl_surface()).map(|view| (view.offset, view.dst)),
        popup.committed().map(|state| state.geometry),
        client_scale_of(popup.wl_surface()),
    )
}

/// A surface and where its origin is in the layout.
pub type SurfaceHit = (WlSurface, Point<f64, Logical>);

/// Whether a point in the layout falls on one of the window's popups.
pub fn popup_under(window: &Window, point: Point<f64, Logical>) -> Option<SurfaceHit> {
    let geometry = window.geometry();
    let origin = (window.content_origin() - geometry.loc).to_f64();
    let within = point - origin;
    tree_under(window.wl_surface(), within, geometry.loc, false)
        .map(|(surface, location)| (surface, origin + location.to_f64()))
}

/// Whether a point in the layout falls on one of the window's surfaces, and
/// where in it.
pub fn surface_under(window: &Window, point: Point<f64, Logical>) -> Option<SurfaceHit> {
    if let Some(hit) = popup_under(window, point) {
        return Some(hit);
    }
    let geometry = window.geometry();
    let origin = (window.content_origin() - geometry.loc).to_f64();
    let within = point - origin;
    if window.decorated
        && !Rectangle::new(geometry.loc, geometry.size)
            .to_f64()
            .contains(within)
    {
        return None;
    }
    // What its rounding cuts away is not the client's, but its popups may
    // reach over it.
    let rounded_away = window.frame().to_f64().contains(point) && !window.holds(point);
    if rounded_away {
        return None;
    }
    scene::under(window.wl_surface(), within, Point::default())
        .map(|(surface, location)| (surface, origin + location.to_f64()))
}

/// The topmost surface holding `point` of the popups of `root`, which they
/// are placed from `popups_from` in, then, with `own`, of its own tree; and
/// where that surface's origin is, all from the origin of `root`.
pub fn tree_under(
    root: &WlSurface,
    point: Point<f64, Logical>,
    popups_from: Point<i32, Logical>,
    own: bool,
) -> Option<(WlSurface, Point<i32, Logical>)> {
    popups_of(root)
        .into_iter()
        .find_map(|(popup, location)| {
            scene::under(popup.wl_surface(), point, popups_from + location)
        })
        .or_else(|| {
            own.then(|| scene::under(root, point, Point::default()))
                .flatten()
        })
}
