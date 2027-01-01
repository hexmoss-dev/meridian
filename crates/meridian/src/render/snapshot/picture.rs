//! Window and workspace thumbnails drawn at native source density so
//! `scene::draw_into` and `scene::record_into` progressively halve them.

use std::time::Instant;

use meridian_vulkan::{Renderer, Texture, VulkanError};
use wayland_server::Resource as _;

use super::CLEAR;
use crate::{
    animation::Pose,
    canvas::with_canvas,
    compositor::{SurfaceAttributes, SurfaceData, TraversalAction, with_surface_tree_downward},
    geometry::{Logical, Physical, Rectangle, Scale, Size, Transform},
    outputs::Output,
    render::{Assets, OutputElement, Painter, Place, target::Target},
    scene,
    settings::Look,
    shell::output_area,
    state::Shell,
    typeset::Typesetter,
    window::{Window, WindowId},
    workspaces::WorkspaceId,
};

// Caps thumbnail supersampling against adversarial client viewports.
const MAX_PICTURE_SCALE: f64 = 4.0;

fn canvas_picture_scale(states: &SurfaceData, geometry: Size<i32, Logical>) -> Option<f64> {
    with_canvas(states, |canvas| {
        if !canvas.model.stretched
            && let Some(rect) = canvas.model.window
            && geometry.w > 0
            && geometry.h > 0
        {
            return (rect.size.w / f64::from(geometry.w)).max(rect.size.h / f64::from(geometry.h));
        }
        let resources = canvas.resources.get().borrow();
        canvas
            .model
            .tree
            .nodes()
            .filter_map(|(_, node)| match &node.data {
                meridian_canvas::NodeData::Image(image)
                    if resources.is_slot(image.image)
                        && image.rect.width > 0.0
                        && image.rect.height > 0.0 =>
                {
                    let (w, h) = resources.image(image.image)?.texture.size();
                    let sx = f64::from(w) / f64::from(image.rect.width);
                    let sy = f64::from(h) / f64::from(image.rect.height);
                    Some(sx.max(sy))
                }
                _ => None,
            })
            .fold(1.0_f64, f64::max)
    })
}

fn surface_buffer_scale(states: &SurfaceData) -> f64 {
    let mut attrs = states.cached_state.get::<SurfaceAttributes>();
    let buffer_scale = f64::from(attrs.current().buffer_scale.max(1));
    scene::view_of(states)
        .filter(|view| view.dst.w > 0 && view.dst.h > 0)
        .map_or(buffer_scale, |view| {
            let sx = view.src.size.w * buffer_scale / f64::from(view.dst.w);
            let sy = view.src.size.h * buffer_scale / f64::from(view.dst.h);
            sx.max(sy)
        })
}

fn window_picture_scale(window: &Window) -> f64 {
    if !window.wl_surface().is_alive() {
        return 1.0;
    }
    let geometry = window.geometry().size;
    let mut scale = 1.0_f64;
    with_surface_tree_downward(
        window.wl_surface(),
        &(),
        |_, _, ()| TraversalAction::DoChildren(()),
        |_, states, ()| {
            let candidate = canvas_picture_scale(states, geometry)
                .unwrap_or_else(|| surface_buffer_scale(states));
            if candidate.is_finite() {
                scale = scale.max(candidate);
            }
        },
        |_, _, ()| true,
    );
    scale.clamp(1.0, MAX_PICTURE_SCALE)
}

fn picture_elements(
    renderer: &mut Renderer,
    assets: &Assets,
    look: (&Look, &Typesetter),
    window: &mut Window,
    blocked: bool,
    size: Size<i32, Logical>,
    target: (u32, u32),
) -> (Vec<OutputElement>, Size<i32, Physical>) {
    let frame = window.frame();
    let paint_scale = window_picture_scale(window);
    let native = frame.size.to_f64().to_physical(paint_scale).to_i32_round();
    let downsample = frame.size.w > 0
        && frame.size.h > 0
        && (native.w.max(0).cast_unsigned() > target.0.saturating_mul(2)
            || native.h.max(0).cast_unsigned() > target.1.saturating_mul(2));
    let (pose, scale, drawn) = if downsample {
        (window.rest_pose(), Scale::from(paint_scale), native)
    } else {
        let frame = Rectangle::new(frame.loc.to_f64(), size.to_f64());
        let pose = Pose {
            frame,
            ..window.rest_pose()
        };
        (pose, Scale::from(1.0), (size.w, size.h).into())
    };
    let place = Place {
        origin: frame.loc,
        scale,
        area: None,
    };
    let mut painter = Painter::new(renderer, assets, look, &Target::SDR, place, Instant::now());
    painter.window(window, pose, f32::from(u8::from(blocked)));
    (painter.finished(), drawn)
}

/// The window drawn whole, titlebar and all, scaled to fill `size`, with
/// nothing around it, into `target`.
///
/// # Errors
/// When the renderer cannot draw into the target.
pub fn picture(
    renderer: &mut Renderer,
    assets: &Assets,
    look: (&Look, &Typesetter),
    window: &mut Window,
    blocked: bool,
    size: Size<i32, Logical>,
    target: &Texture,
) -> Result<(), VulkanError> {
    let (elements, drawn) =
        picture_elements(renderer, assets, look, window, blocked, size, target.size());
    scene::draw_into(renderer, target, elements, drawn, Transform::Normal, CLEAR)?;
    Ok(())
}

/// Records the window picture into the renderer's open run so internal
/// thumbnails batch with the frame.
///
/// # Errors
/// When the renderer cannot record into the target.
pub fn record_picture(
    renderer: &mut Renderer,
    assets: &Assets,
    look: (&Look, &Typesetter),
    window: &mut Window,
    blocked: bool,
    size: Size<i32, Logical>,
    target: &Texture,
) -> Result<(), VulkanError> {
    let (elements, drawn) =
        picture_elements(renderer, assets, look, window, blocked, size, target.size());
    scene::record_into(renderer, target, elements, drawn, Transform::Normal, CLEAR)?;
    Ok(())
}

pub(super) fn workspace_elements(
    renderer: &mut Renderer,
    assets: &Assets,
    shell: &mut Shell,
    output: &Output,
    workspace: WorkspaceId,
    hidden: &[WindowId],
) -> (Vec<OutputElement>, Size<i32, Physical>) {
    let area = output_area(output);
    let place = Place::of(output);
    let output_size = place.output_size(output);
    let blocked: Vec<bool> = shell
        .windows
        .iter()
        .map(|window| shell.modal_child(window.id).is_some())
        .collect();
    let bounds = shell
        .outputs
        .iter()
        .map(output_area)
        .reduce(Rectangle::merge)
        .unwrap_or_default();
    let look = (&shell.desktop.look, &shell.typesetter);
    let mut painter = Painter::new(renderer, assets, look, &Target::SDR, place, Instant::now());
    for (window, blocked) in shell.windows.iter_mut().zip(blocked).rev() {
        if shell.workspaces.holds(window, workspace)
            && window.shown()
            && window.frame().overlaps(area)
            && !hidden.contains(&window.id)
        {
            let pose = window.rest_pose();
            painter.window(window, pose, f32::from(u8::from(blocked)));
        }
    }
    painter.wallpaper(output, shell, bounds);
    (painter.finished(), output_size)
}

/// The windows of a workspace as they are at rest on an output, but those
/// `hidden`, over its wallpaper, scaled to fill `target`.
///
/// # Errors
/// When the renderer cannot draw into the target.
pub fn workspace(
    renderer: &mut Renderer,
    assets: &Assets,
    shell: &mut Shell,
    output: &Output,
    workspace: WorkspaceId,
    hidden: &[WindowId],
    target: &Texture,
) -> Result<(), VulkanError> {
    let (elements, drawn_size) =
        workspace_elements(renderer, assets, shell, output, workspace, hidden);
    scene::record_into(
        renderer,
        target,
        elements,
        drawn_size,
        Transform::Normal,
        CLEAR,
    )?;
    Ok(())
}
