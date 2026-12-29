//! Smooth spring transitions for floating client-initiated programmatic
//! self-resizes (`Kind::Resize`), keeping anchored content 1:1 unstretched and
//! preserving a pre-commit content snapshot for collapsing regions.

use std::time::Instant;

use wayland_server::protocol::wl_surface::WlSurface;

use crate::{
    animation::{Kind, Motion, Pose},
    compositor::{
        BufferAssignment, Role, SurfaceAttributes, SurfaceData, TraversalAction,
        with_surface_tree_downward,
    },
    geometry::{Logical, Point, Rectangle, Size},
    render::snapshot::{Reshaped, Resized},
    state::State,
    window::{Window, WindowId},
};

// Skips sub-pixel rounding jitter while animating every intentional
// programmatic panel expand or collapse.
const MIN_RESIZE_DELTA: i32 = 4;

enum ResizeSnapshot {
    Content(Resized),
    Reshape(Reshaped),
}

/// Pre-commit snapshot and visual motion state captured immediately before
/// `scene::committed` replaces the previous surface content on a floating
/// self-resizing window.
pub(crate) struct PendingSelfResize {
    id: WindowId,
    now: Instant,
    old_content: Size<i32, Logical>,
    old_pose: Pose,
    old_rate: Option<[f64; 4]>,
    snapshot: Option<ResizeSnapshot>,
}

impl State {
    /// Captures the pre-commit pose, velocity, and (when shrinking or flipping
    /// aspect ratio) previous-frame snapshot for an eligible floating
    /// programmatic self-resize before `scene::committed` mutates the surface.
    pub(crate) fn prepare_self_resize(
        &mut self,
        root: &WlSurface,
        client_scale: f64,
    ) -> Option<PendingSelfResize> {
        let animations = self.shell.desktop.animations;
        if !animations.enabled || animations.reduced {
            return None;
        }
        let now = Instant::now();
        let (id, old_content, old_pose, old_rate, predicted, cur_content) = {
            let window = self
                .shell
                .windows
                .iter()
                .find(|window| window.wl_surface() == root)?;
            if !self.can_animate_self_resize(window) {
                return None;
            }
            let predicted = incoming_content_size(window, client_scale)?;
            if window.asked_size() == Some(predicted) {
                return None;
            }
            let old_content = window.geometry().size;
            if !significant_resize(old_content, predicted) {
                return None;
            }
            let old_pose = window.pose(now);
            let old_rate = window
                .motion
                .map(|motion| motion.rate(now, window.target_pose()));
            let cur_content = Size::from((
                (old_pose.frame.size.w.ceil() as i32).max(1),
                ((old_pose.frame.size.h - f64::from(window.titlebar_height())).ceil() as i32)
                    .max(1),
            ));
            (
                window.id,
                old_content,
                old_pose,
                old_rate,
                predicted,
                cur_content,
            )
        };
        let grows_w = predicted.w > cur_content.w;
        let shrinks_w = predicted.w < cur_content.w;
        let grows_h = predicted.h > cur_content.h;
        let shrinks_h = predicted.h < cur_content.h;
        let opposite_axes = (grows_w && shrinks_h) || (shrinks_w && grows_h);
        let needs_shrink_snapshot =
            shrinks_w || shrinks_h || predicted.w < old_content.w || predicted.h < old_content.h;
        let snapshot = if opposite_axes {
            self.backend
                .gpu_mut()
                .snapshot(&mut self.shell, id)
                .map(Reshaped::new)
                .map(ResizeSnapshot::Reshape)
        } else if needs_shrink_snapshot {
            self.backend
                .gpu_mut()
                .resize_snapshot(&mut self.shell, id, cur_content)
                .map(ResizeSnapshot::Content)
        } else {
            None
        };
        Some(PendingSelfResize {
            id,
            now,
            old_content,
            old_pose,
            old_rate,
            snapshot,
        })
    }

    /// Starts the critically damped spring transition once `surfaces_committed`
    /// and `keep_opened` have settled the window's final geometry and origin.
    pub(crate) fn finish_self_resize(&mut self, pending: PendingSelfResize) {
        let animations = self.shell.desktop.animations;
        if !animations.enabled || animations.reduced {
            return;
        }
        let Some(window) = self.shell.window(pending.id) else {
            return;
        };
        if !self.can_animate_self_resize(window) {
            return;
        }
        let new_content = window.geometry().size;
        if !significant_resize(pending.old_content, new_content) {
            return;
        }
        let target = window.target_pose();
        if target.frame == pending.old_pose.frame {
            return;
        }
        let kind = if matches!(pending.snapshot, Some(ResizeSnapshot::Reshape(_))) {
            Kind::Reshape
        } else {
            Kind::Resize
        };
        let mut motion = Motion::new_styled(
            kind,
            pending.old_pose,
            None,
            animations.effective_style(),
            pending.now,
            animations.speed,
        )
        .calmed(animations.reduced);
        if let Some(rate) = pending.old_rate {
            motion = motion.carrying(rate, pending.now);
        }
        if let Some(window) = self.shell.window_mut(pending.id) {
            window.motion = Some(motion);
            window.reshape_from = None;
            window.pending_reshape = None;
            match pending.snapshot {
                Some(ResizeSnapshot::Content(resized)) if kind == Kind::Resize => {
                    window.resized = Some(resized);
                    window.reshaped = None;
                }
                Some(ResizeSnapshot::Reshape(reshaped)) if kind == Kind::Reshape => {
                    window.reshaped = Some(reshaped);
                    window.resized = None;
                }
                _ => {
                    window.resized = None;
                    window.reshaped = None;
                }
            }
        }
    }

    fn can_animate_self_resize(&self, window: &Window) -> bool {
        window.mapped
            && window.configured()
            && window.drawn()
            && self.shell.workspaces.shows(window)
            && !window.fitted()
            && !window.resizing()
            && !window.resize_configure
            && window.resize_anchor.is_none()
            && window.pending_reshape.is_none()
            && window.reshape_from.is_none()
            && window.until_drawn.is_none()
            && window.held.is_none()
            && window.lamp.is_none()
            && window
                .motion
                .is_none_or(|motion| motion.is_resize() || motion.kind == Kind::Reshape)
    }
}

fn significant_resize(old: Size<i32, Logical>, new: Size<i32, Logical>) -> bool {
    old.w > 0
        && old.h > 0
        && new.w > 0
        && new.h > 0
        && ((new.w - old.w).abs() >= MIN_RESIZE_DELTA || (new.h - old.h).abs() >= MIN_RESIZE_DELTA)
}

fn incoming_content_size(window: &Window, client_scale: f64) -> Option<Size<i32, Logical>> {
    if window.x11().is_some() {
        return None;
    }
    let root = window.wl_surface();
    let mut root_mapped = false;
    let mut bbox = Rectangle::default();
    with_surface_tree_downward(
        root,
        &Point::default(),
        |surface, states, parent| match incoming_surface_size(states, client_scale) {
            Some(size) => {
                let offset = if states.role == Some(Role::Subsurface) {
                    states.location
                } else {
                    Point::default()
                };
                if surface == root {
                    root_mapped = true;
                }
                let at = *parent + offset;
                bbox = bbox.merge(Rectangle::new(at, size));
                TraversalAction::DoChildren(at)
            }
            None => TraversalAction::SkipChildren,
        },
        |_, _, _| {},
        |_, _, _| true,
    );
    if !root_mapped {
        return None;
    }
    let geometry = crate::xdg::geometry_of(root)
        .and_then(|geometry| geometry.intersection(bbox))
        .unwrap_or(bbox);
    Some(geometry.size)
}

fn incoming_surface_size(states: &SurfaceData, client_scale: f64) -> Option<Size<i32, Logical>> {
    match crate::canvas::incoming_size(states) {
        crate::canvas::IncomingSize::Shown(size) => {
            return Some(scaled_logical(states, size, client_scale));
        }
        crate::canvas::IncomingSize::Hidden => return None,
        crate::canvas::IncomingSize::NoCanvas => {}
    }
    let attached = {
        let mut attributes = states.cached_state.get::<SurfaceAttributes>();
        let attrs = attributes.current();
        match &attrs.buffer {
            Some(BufferAssignment::Removed) => return None,
            Some(BufferAssignment::NewBuffer(buffer)) => Some(
                crate::buffers::dimensions(buffer)?
                    .to_logical(attrs.buffer_scale.max(1), attrs.buffer_transform),
            ),
            None => None,
        }
    };
    match attached {
        Some(buffer_size) => Some(scaled_logical(states, buffer_size, client_scale)),
        None => crate::scene::view_of(states).map(|view| {
            crate::viewporter::viewport_of(states)
                .size()
                .unwrap_or(view.dst)
        }),
    }
}

fn scaled_logical(
    states: &crate::compositor::SurfaceData,
    size: Size<i32, Logical>,
    client_scale: f64,
) -> Size<i32, Logical> {
    crate::viewporter::viewport_of(states)
        .size()
        .unwrap_or_else(|| {
            Size::<f64, Logical>::from((
                f64::from(size.w) / client_scale,
                f64::from(size.h) / client_scale,
            ))
            .to_i32_round()
        })
}

#[cfg(test)]
mod tests;
