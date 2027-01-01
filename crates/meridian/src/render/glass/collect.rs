use foldhash::HashMap;
use wayland_protocols::xdg::shell::server::xdg_toplevel::State as XdgState;
use wayland_server::{Resource, protocol::wl_surface::WlSurface};

use super::{DeferredCanvas, Pictured};
use crate::{
    canvas::{Canvas, with_canvas},
    compositor::with_states,
    geometry::{Logical, Physical, Point, Rectangle, Size},
    glass::{Glass, glass_of},
    render::OutputElement,
    scene::{self, Id},
};
use meridian_renderer::{canvas::GlassPane, glass::pane::Placed};

pub(super) struct Found {
    pub(super) index: usize,
    pub(super) behind: usize,
    pub(super) skip_below: usize,
    pub(super) behind_end: Option<usize>,
    pub(super) behind_window: bool,
    pub(super) glass: Glass,
    pub(super) placed: Vec<Placed>,
    pub(super) room: Option<Rectangle<i32, Physical>>,
    pub(super) min_backdrop: Option<Size<i32, Physical>>,
    pub(super) within: Option<Rectangle<i32, Physical>>,
    pub(super) clip: Option<(Rectangle<f64, Physical>, [f64; 4])>,
    pub(super) app: bool,
    pub(super) content_stamp: Option<u64>,
    pub(super) surface_alpha: f32,
    pub(super) stretched: bool,
    pub(super) resizing: bool,
}

pub(super) fn fill_element_index_map(elements: &[OutputElement], map: &mut HashMap<Id, usize>) {
    map.clear();
    map.reserve(elements.len());
    for (index, element) in elements.iter().enumerate() {
        map.entry(element.id).or_insert(index);
    }
}

pub(super) fn collect_deferred_canvases(canvases: &[WlSurface]) -> Vec<DeferredCanvas> {
    canvases
        .iter()
        .filter(|surface| surface.is_alive())
        .filter_map(|surface| {
            let (ceiling, content_floor, floor, area) =
                crate::canvas::pending_corners_info(surface)?;
            Some(DeferredCanvas {
                surface: surface.clone(),
                ceiling,
                content_floor,
                floor,
                area,
            })
        })
        .collect()
}

pub(super) fn at_edge(
    rect: Rectangle<f64, Physical>,
    whole: Rectangle<i32, Physical>,
) -> [bool; 4] {
    let whole = whole.to_f64();
    // Within the pixel the edge is blended in.
    let near = 0.5;
    [
        rect.loc.y <= whole.loc.y + near,
        rect.loc.x + rect.size.w >= whole.loc.x + whole.size.w - near,
        rect.loc.y + rect.size.h >= whole.loc.y + whole.size.h - near,
        rect.loc.x <= whole.loc.x + near,
    ]
}

pub(super) fn collect_surfaces(
    (glazed, canvases): (&[WlSurface], &[WlSurface]),
    pictured: &[Pictured<'_>],
    elements: &[OutputElement],
    index_by_id: &HashMap<Id, usize>,
    include_behind_window: bool,
) -> Vec<Found> {
    glazed
        .iter()
        .filter(|surface| surface.is_alive())
        .filter_map(|surface| find(surface, elements, index_by_id))
        .chain(
            pictured
                .iter()
                .filter_map(|pictured| find_pictured(pictured, elements, index_by_id)),
        )
        .chain(
            canvases
                .iter()
                .filter(|surface| surface.is_alive())
                .flat_map(|surface| {
                    find_in_canvas(surface, elements, index_by_id, include_behind_window)
                }),
        )
        .collect()
}

fn find(
    surface: &WlSurface,
    elements: &[OutputElement],
    index_by_id: &HashMap<Id, usize>,
) -> Option<Found> {
    let glass = glass_of(surface)?;
    let id = scene::surface_id(surface);
    let index = *index_by_id.get(&id)?;
    let view = scene::view(surface)?;
    let resizing = root_toplevel(surface).is_some_and(|toplevel| {
        toplevel.with_asked(|state| state.states.contains(XdgState::Resizing))
    });
    place(
        index,
        &elements[index],
        glass,
        Point::default(),
        view.dst.to_f64(),
    )
    .map(|found| Found { resizing, ..found })
}

fn root_toplevel(surface: &WlSurface) -> Option<crate::xdg::Toplevel> {
    let mut current = Some(surface.clone());
    for _ in 0..64 {
        if let Some(toplevel) = current.as_ref().and_then(crate::xdg::toplevel_of) {
            return Some(toplevel);
        }
        let Some(popup) = current.as_ref().and_then(crate::xdg::popup_of) else {
            break;
        };
        current = popup.parent();
    }
    None
}

fn found_canvas_pane(
    canvas: &Canvas,
    pane: &GlassPane,
    elements: &[OutputElement],
    index_by_id: &HashMap<Id, usize>,
    (include_behind_window, app, resizing): (bool, bool, bool),
) -> Option<Found> {
    if pane.behind_window && !include_behind_window {
        return None;
    }
    let at = |id: Id| index_by_id.get(&id).copied();
    let index = at(pane.id)?;
    let window = canvas.model.window.map(Rectangle::to_i32_round);
    let within = if pane.behind_window {
        match (window, elements[index].clip) {
            (Some(window), Some(cut)) => window.intersection(cut),
            (window, cut) => window.or(cut),
        }
    } else {
        window.or(elements[index].clip)
    };
    let floor = at(canvas.model.floor);
    let content_floor = at(canvas.model.content_floor).or(floor);
    let skip_below = if pane.behind_window {
        0
    } else {
        pane.skip_below
    };
    let behind = if pane.behind_window {
        floor.map_or(index + 1, |floor| floor + 1)
    } else {
        (index + 1 + skip_below).min(elements.len())
    };
    let behind_end = (!pane.behind_window && canvas.model.window.is_some())
        .then_some(content_floor)
        .flatten()
        .filter(|&end| end > behind);
    Some(Found {
        index,
        behind,
        skip_below,
        behind_end,
        behind_window: pane.behind_window,
        glass: Glass {
            shapes: Vec::new(),
            contrast: pane.contrast,
            frost: pane.frost,
            bends: pane.placed.at_edge != [true; 4],
        },
        placed: vec![Placed {
            opacity: pane.placed.opacity * elements[index].alpha,
            ..pane.placed
        }],
        room: behind_end.is_none().then_some(pane.room).flatten(),
        min_backdrop: None,
        within,
        clip: (!canvas.model.has_pending_corners())
            .then_some(pane.clip)
            .flatten(),
        app,
        content_stamp: canvas.model.content_stamp,
        surface_alpha: canvas.model.surface_alpha,
        stretched: canvas.model.stretched,
        resizing,
    })
}

fn find_in_canvas(
    surface: &WlSurface,
    elements: &[OutputElement],
    index_by_id: &HashMap<Id, usize>,
    include_behind_window: bool,
) -> Vec<Found> {
    let has_window = with_states(surface, |states| {
        with_canvas(states, |canvas| canvas.model.window.is_some()).unwrap_or(false)
    });
    let toplevel = root_toplevel(surface);
    let app = has_window || toplevel.is_some();
    let resizing =
        toplevel.is_some_and(|t| t.with_asked(|state| state.states.contains(XdgState::Resizing)));
    with_states(surface, |states| {
        with_canvas(states, |canvas| {
            canvas
                .model
                .glass
                .iter()
                .filter_map(|pane| {
                    found_canvas_pane(
                        canvas,
                        pane,
                        elements,
                        index_by_id,
                        (include_behind_window, app, resizing),
                    )
                })
                .collect()
        })
        .unwrap_or_default()
    })
}

fn find_pictured(
    pictured: &Pictured<'_>,
    elements: &[OutputElement],
    index_by_id: &HashMap<Id, usize>,
) -> Option<Found> {
    let index = *index_by_id.get(&pictured.id)?;
    place(
        index,
        &elements[index],
        pictured.glass.clone(),
        pictured.surface,
        pictured.size,
    )
    .map(|found| Found {
        room: pictured.room,
        min_backdrop: pictured.min_backdrop,
        ..found
    })
}

pub(super) fn place(
    index: usize,
    element: &OutputElement,
    glass: Glass,
    surface: Point<i32, Logical>,
    size: Size<f64, Logical>,
) -> Option<Found> {
    if size.w <= 0.0 || size.h <= 0.0 || element.alpha <= 0.0 {
        return None;
    }
    let geometry = element.geometry.to_f64();
    let stretch = (geometry.size.w / size.w, geometry.size.h / size.h);
    let alpha = element.alpha;
    let placed = glass
        .shapes
        .iter()
        .map(|shape| {
            let rect = shape.rect.to_f64();
            let (x, y) = (
                f64::from(surface.x) + rect.loc.x,
                f64::from(surface.y) + rect.loc.y,
            );
            Placed {
                rect: Rectangle::new(
                    (
                        geometry.loc.x + x * stretch.0,
                        geometry.loc.y + y * stretch.1,
                    )
                        .into(),
                    (rect.size.w * stretch.0, rect.size.h * stretch.1).into(),
                ),
                radii: shape
                    .radii
                    .map(|radius| f64::from(radius) * stretch.0.min(stretch.1)),
                opacity: shape.opacity * alpha,
                fade: 0.0,
                scale: stretch.0.min(stretch.1),
                at_edge: [false; 4],
            }
        })
        .collect();
    Some(Found {
        index,
        behind: index + 1,
        skip_below: 0,
        behind_end: None,
        behind_window: false,
        glass,
        placed,
        room: None,
        within: None,
        clip: None,
        app: false,
        content_stamp: None,
        surface_alpha: 1.0,
        stretched: false,
        resizing: false,
        min_backdrop: None,
    })
}
