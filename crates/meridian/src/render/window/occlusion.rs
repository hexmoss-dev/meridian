use wayland_server::protocol::wl_surface::WlSurface;

use super::Framing;
use crate::{
    compositor::{Role, SurfaceData, TraversalAction, with_states, with_surface_tree_downward},
    geometry::{Logical, Physical, Point, Rectangle, Size},
    render::{OutputElement, Place},
    scene::Draw,
    window::Window,
};

// Pads behind_window glass panes by Kawase blur reach in logical pixels so
// lower windows inside a translucent sidebar's blur reach stay live.
const BEHIND_WINDOW_BLUR_MARGIN: f64 = 48.0;
// Sub-pixel tolerance in logical pixels for frame containment and corner checks.
const COVER_EPS: f64 = 0.5;

fn within_corners_pair(
    shape: Rectangle<f64, Physical>,
    radius: f64,
    simple_corners: bool,
) -> [Option<Rectangle<i32, Physical>>; 2] {
    let (left, top) = (shape.loc.x.ceil() + 1.0, shape.loc.y.ceil() + 1.0);
    let right = (shape.loc.x + shape.size.w).floor() - 1.0;
    let bottom = (shape.loc.y + shape.size.h).floor() - 1.0;
    let shorter = shape.size.w.min(shape.size.h) / 2.0;
    let radius = radius.clamp(0.0, shorter);
    let span = if simple_corners || radius >= shorter - 0.01 {
        radius
    } else {
        (radius * f64::from(meridian_style::CONTINUOUS)).min(shorter)
    };
    let round = span.ceil();
    let rect = |left: f64, top: f64, right: f64, bottom: f64| {
        (right > left && bottom > top).then(|| {
            Rectangle::new(
                (left as i32, top as i32).into(),
                ((right - left) as i32, (bottom - top) as i32).into(),
            )
        })
    };
    [
        rect(left + round, top, right - round, bottom),
        rect(left, top + round, right, bottom - round),
    ]
}

pub(in crate::render) fn within_corners(
    shape: Rectangle<f64, Physical>,
    radius: f64,
    simple_corners: bool,
) -> Vec<Rectangle<i32, Physical>> {
    within_corners_pair(shape, radius, simple_corners)
        .into_iter()
        .flatten()
        .collect()
}

#[cfg(test)]
pub(in crate::render) fn window_covers_interior(
    content: Rectangle<f64, Physical>,
    radius: f64,
    simple_corners: bool,
    elements: &[OutputElement],
) -> bool {
    window_covers_interior_with_glass(content, radius, simple_corners, elements, &[])
}

pub(in crate::render) fn window_covers_interior_with_glass(
    content: Rectangle<f64, Physical>,
    radius: f64,
    simple_corners: bool,
    elements: &[OutputElement],
    extra_opaque: &[Rectangle<i32, Physical>],
) -> bool {
    let uncut = within_corners_pair(content, radius, simple_corners);
    if uncut[0].is_none() && uncut[1].is_none() {
        return false;
    }
    let opaque = elements
        .iter()
        .filter(|element| element.alpha >= 1.0 && element.hole.is_none())
        .flat_map(|element| {
            element.area().into_iter().flat_map(move |area| {
                element
                    .opaque
                    .iter()
                    .filter_map(move |&rect| rect.intersection(area))
            })
        })
        .chain(extra_opaque.iter().copied());
    Rectangle::subtract_rects_many(uncut.into_iter().flatten(), opaque).is_empty()
}

pub(super) struct CanvasGlassCover {
    pub(super) intra_opaque: Vec<Rectangle<i32, Physical>>,
    pub(super) behind_holes: Vec<Rectangle<f64, Logical>>,
}

fn non_transparent_backing_rects(
    element: &OutputElement,
) -> impl Iterator<Item = Rectangle<i32, Physical>> + '_ {
    let valid = element.alpha > 1e-4 && element.hole.is_none();
    let area = valid.then(|| element.area()).flatten();
    let opaque = area.into_iter().flat_map(move |area| {
        element
            .opaque
            .iter()
            .filter_map(move |&rect| rect.intersection(area))
    });
    let full_fill = area.filter(|_| {
        matches!(element.draw, Draw::Solid([_, _, _, a]) if a * element.alpha > 1e-4)
            || meridian_renderer::rounded::uniform_rounded_fill(&element.draw)
                .is_some_and(|(color, is_square)| is_square && color[3] * element.alpha > 1e-4)
    });
    opaque.chain(full_fill)
}

pub(in crate::render) fn intra_backing_covers(
    rect: Rectangle<i32, Physical>,
    behind: &[OutputElement],
) -> bool {
    let rects = behind.iter().flat_map(non_transparent_backing_rects);
    Rectangle::subtract_rects_many([rect], rects).is_empty()
}

fn push_behind_window_hole(
    rect: Rectangle<f64, Physical>,
    place: Place,
    behind_holes: &mut Vec<Rectangle<f64, Logical>>,
) {
    let logical = physical_to_logical(rect, place);
    behind_holes.push(Rectangle::new(
        Point::from((
            logical.loc.x - BEHIND_WINDOW_BLUR_MARGIN,
            logical.loc.y - BEHIND_WINDOW_BLUR_MARGIN,
        )),
        Size::from((
            logical.size.w + 2.0 * BEHIND_WINDOW_BLUR_MARGIN,
            logical.size.h + 2.0 * BEHIND_WINDOW_BLUR_MARGIN,
        )),
    ));
}

fn collect_pane_cover(
    pane: &crate::render::canvas::GlassPane,
    place: Place,
    (simple_corners, glazing): (bool, bool),
    elements: &[OutputElement],
    cover: &mut CanvasGlassCover,
) {
    if pane.behind_window {
        push_behind_window_hole(pane.placed.rect, place, &mut cover.behind_holes);
        return;
    }
    if !glazing || pane.placed.opacity < 1.0 {
        return;
    }
    let Some(pane_idx) = elements.iter().position(|el| el.id == pane.id) else {
        return;
    };
    let behind = &elements[pane_idx + 1..];
    let radius = pane.placed.radii.into_iter().fold(0.0_f64, f64::max);
    let clip = pane.clip.map(|(rect, _)| rect.to_i32_round());
    for rect in within_corners_pair(pane.placed.rect, radius, simple_corners)
        .into_iter()
        .flatten()
    {
        let Some(kept) = clip.map_or(Some(rect), |cut| rect.intersection(cut)) else {
            continue;
        };
        if intra_backing_covers(kept, behind) {
            cover.intra_opaque.push(kept);
        }
    }
}

pub(super) fn canvas_glass_cover(
    surface: &WlSurface,
    place: Place,
    flags: (bool, bool),
    elements: &[OutputElement],
) -> CanvasGlassCover {
    let mut cover = CanvasGlassCover {
        intra_opaque: Vec::new(),
        behind_holes: Vec::new(),
    };
    with_states(surface, |states| {
        crate::canvas::with_canvas(states, |canvas| {
            for pane in &canvas.model.glass {
                collect_pane_cover(pane, place, flags, elements, &mut cover);
            }
        });
    });
    cover
}

fn physical_to_logical(rect: Rectangle<f64, Physical>, place: Place) -> Rectangle<f64, Logical> {
    let sx = place.scale.x.max(1e-6);
    let sy = place.scale.y.max(1e-6);
    Rectangle::new(
        Point::from((
            f64::from(place.origin.x) + rect.loc.x / sx,
            f64::from(place.origin.y) + rect.loc.y / sy,
        )),
        Size::from((rect.size.w / sx, rect.size.h / sy)),
    )
}

pub(in crate::render) fn subtract_behind_window_holes(
    frame: Rectangle<f64, Logical>,
    holes: &[Rectangle<f64, Logical>],
) -> Vec<Rectangle<f64, Logical>> {
    let Some(base) = inset_integer_rect(frame) else {
        return Vec::new();
    };
    let hole_rects = holes.iter().filter_map(|&hole| outset_integer_rect(hole));
    Rectangle::subtract_rects_many([base], hole_rects)
        .into_iter()
        .map(Rectangle::to_f64)
        .collect()
}

fn inset_integer_rect(rect: Rectangle<f64, Logical>) -> Option<Rectangle<i32, Logical>> {
    let left = rect.loc.x.ceil() as i32;
    let top = rect.loc.y.ceil() as i32;
    let right = (rect.loc.x + rect.size.w).floor() as i32;
    let bottom = (rect.loc.y + rect.size.h).floor() as i32;
    (right > left && bottom > top)
        .then(|| Rectangle::new((left, top).into(), (right - left, bottom - top).into()))
}

fn outset_integer_rect(rect: Rectangle<f64, Logical>) -> Option<Rectangle<i32, Logical>> {
    let left = rect.loc.x.floor() as i32;
    let top = rect.loc.y.floor() as i32;
    let right = (rect.loc.x + rect.size.w).ceil() as i32;
    let bottom = (rect.loc.y + rect.size.h).ceil() as i32;
    (right > left && bottom > top)
        .then(|| Rectangle::new((left, top).into(), (right - left, bottom - top).into()))
}

pub(in crate::render) fn inscribe_rotated_rect(
    rect: Rectangle<f64, Logical>,
    radians: f64,
    pivot: Point<f64, Logical>,
) -> Option<Rectangle<f64, Logical>> {
    let (sin, cos) = radians.sin_cos();
    let (c, s) = (cos.abs(), sin.abs());
    let denom = c * c - s * s;
    if denom <= 0.1 || rect.size.w <= 4.0 || rect.size.h <= 4.0 {
        return None;
    }
    let width = (rect.size.w * c - rect.size.h * s) / denom - 2.0;
    let height = (rect.size.h * c - rect.size.w * s) / denom - 2.0;
    if width <= 4.0 || height <= 4.0 {
        return None;
    }
    let cx = rect.loc.x + rect.size.w * 0.5;
    let cy = rect.loc.y + rect.size.h * 0.5;
    let (dx, dy) = (cx - pivot.x, cy - pivot.y);
    let rcx = pivot.x + dx * cos - dy * sin;
    let rcy = pivot.y + dx * sin + dy * cos;
    Some(Rectangle::new(
        Point::from((rcx - width * 0.5, rcy - height * 0.5)),
        Size::from((width, height)),
    ))
}

fn subsurface_extends(
    states: &SurfaceData,
    at: Point<i32, Logical>,
    content_size: Size<i32, Logical>,
) -> bool {
    let Some(size) = crate::scene::view_of(states).map(|view| view.dst) else {
        return false;
    };
    size.w > 0
        && size.h > 0
        && (at.x < 0
            || at.y < 0
            || at.x + size.w > content_size.w
            || at.y + size.h > content_size.h)
}

pub(in crate::render) fn has_extending_subsurface(
    root: &WlSurface,
    surface_offset: Point<i32, Logical>,
    content_size: Size<i32, Logical>,
) -> bool {
    if crate::canvas::is_canvas_only(root) {
        return false;
    }
    let mut extends = false;
    with_surface_tree_downward(
        root,
        &surface_offset,
        |surface, states, parent| {
            if extends {
                return TraversalAction::SkipChildren;
            }
            let is_sub = surface != root && states.role == Some(Role::Subsurface);
            let at = if is_sub {
                *parent + states.location
            } else {
                *parent
            };
            if is_sub && subsurface_extends(states, at, content_size) {
                extends = true;
                return TraversalAction::SkipChildren;
            }
            TraversalAction::DoChildren(at)
        },
        |_, _, _| {},
        |_, _, _| true,
    );
    extends
}

pub(super) fn cover_region(
    window: &Window,
    framing: &Framing,
    in_place: bool,
) -> Option<(Rectangle<f64, Logical>, Rectangle<f64, Logical>)> {
    let Some(asked) = window.asked_content().filter(|_| in_place) else {
        return Some((framing.pose.frame, framing.content));
    };
    let content = framing.content.intersection(asked.to_f64())?;
    // Include the SSD titlebar only when it sits flush over the clipped
    // content; top-edge shrinks clip a gap below the old titlebar position.
    let titlebar_flush =
        framing.titlebar > 0.0 && (content.loc.y - framing.content.loc.y).abs() <= 0.5;
    let frame = if titlebar_flush {
        Rectangle::new(
            Point::from((content.loc.x, framing.pose.frame.loc.y)),
            Size::from((content.size.w, content.size.h + framing.titlebar)),
        )
    } else {
        content
    };
    Some((frame, content))
}

fn single_frame_covers(
    lower: Rectangle<f64, Logical>,
    lower_radius: f64,
    upper: Rectangle<f64, Logical>,
    upper_radius: f64,
) -> bool {
    let l_right = lower.loc.x + lower.size.w;
    let l_bottom = lower.loc.y + lower.size.h;
    let u_right = upper.loc.x + upper.size.w;
    let u_bottom = upper.loc.y + upper.size.h;
    if upper.loc.x > lower.loc.x + COVER_EPS
        || upper.loc.y > lower.loc.y + COVER_EPS
        || u_right < l_right - COVER_EPS
        || u_bottom < l_bottom - COVER_EPS
    {
        return false;
    }
    if upper_radius <= lower_radius + COVER_EPS {
        return true;
    }
    let near_left = lower.loc.x < upper.loc.x + upper_radius - COVER_EPS;
    let near_right = l_right > u_right - upper_radius + COVER_EPS;
    let near_top = lower.loc.y < upper.loc.y + upper_radius - COVER_EPS;
    let near_bottom = l_bottom > u_bottom - upper_radius + COVER_EPS;
    !((near_top || near_bottom) && (near_left || near_right))
}

fn cover_opaque_rects(
    upper: Rectangle<f64, Logical>,
    upper_radius: f64,
) -> [Option<Rectangle<i32, Logical>>; 2] {
    let left = upper.loc.x.ceil();
    let top = upper.loc.y.ceil();
    let right = (upper.loc.x + upper.size.w).floor();
    let bottom = (upper.loc.y + upper.size.h).floor();
    let box_i32 = |x0: f64, y0: f64, x1: f64, y1: f64| {
        (x1 > x0 && y1 > y0).then(|| {
            Rectangle::new(
                (x0 as i32, y0 as i32).into(),
                ((x1 - x0) as i32, (y1 - y0) as i32).into(),
            )
        })
    };
    if upper_radius <= COVER_EPS {
        return [box_i32(left, top, right, bottom), None];
    }
    let shorter = upper.size.w.min(upper.size.h) / 2.0;
    let round = (upper_radius.clamp(0.0, shorter) * f64::from(meridian_style::CONTINUOUS))
        .min(shorter)
        .ceil();
    [
        box_i32(left + round, top, right - round, bottom),
        box_i32(left, top + round, right, bottom - round),
    ]
}

pub(in crate::render) fn frame_covered_by(
    lower: Rectangle<f64, Logical>,
    lower_radius: f64,
    covers: &[(Rectangle<f64, Logical>, f64)],
) -> bool {
    if covers
        .iter()
        .any(|&(upper, upper_radius)| single_frame_covers(lower, lower_radius, upper, upper_radius))
    {
        return true;
    }
    if covers.len() < 2 {
        return false;
    }
    let left = lower.loc.x.floor() as i32;
    let top = lower.loc.y.floor() as i32;
    let right = (lower.loc.x + lower.size.w).ceil() as i32;
    let bottom = (lower.loc.y + lower.size.h).ceil() as i32;
    if right <= left || bottom <= top {
        return true;
    }
    let target = Rectangle::new((left, top).into(), (right - left, bottom - top).into());
    let opaque = covers
        .iter()
        .flat_map(|&(upper, upper_radius)| cover_opaque_rects(upper, upper_radius))
        .flatten();
    Rectangle::subtract_rects_many([target], opaque).is_empty()
}
