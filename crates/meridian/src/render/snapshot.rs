//! A window or a menu as it last showed, drawn into a texture, for what
//! plays as it changes or once it is gone.

mod resized;

use std::time::Instant;

use foldhash::HashMap;
use meridian_renderer::glass::pane::{Contrast, Optics};
use meridian_vulkan::{Renderer, Texture, VulkanError};
use wayland_server::{Resource, protocol::wl_surface::WlSurface};

pub use self::resized::Resized;
use super::{Assets, OutputElement, Painter, Place, edges, shadow::Shadows, target::Target, whole};
use crate::{
    animation::Pose,
    canvas::with_canvas,
    compositor::with_states,
    geometry::{Logical, Physical, Point, Rectangle, Scale, Size, Transform},
    outputs::Output,
    renderer,
    scene::{self, Draw, Element, Id},
    settings::Look,
    shell::output_area,
    state::Shell,
    typeset::Typesetter,
    window::{Window, WindowId},
    workspaces::WorkspaceId,
};

const CLEAR: [f32; 4] = [0.0; 4];
// Real app windows carry at most two docked sidebars (navigation and info).
pub(crate) const MAX_LAMP_BACKDROPS: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct BackdropPane {
    pub(crate) rect: Rectangle<f64, Logical>,
    pub(crate) radii: [f64; 4],
    pub(crate) opacity: f32,
    pub(crate) contrast: Contrast,
    pub(crate) frost: u32,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct LampBackdrop {
    pub(crate) panes: Vec<BackdropPane>,
    pub(crate) clip: Option<(Rectangle<f64, Logical>, [f64; 4])>,
}

#[derive(Debug)]
pub struct Snapshot {
    id: Id,
    texture: Texture,
    pose: Pose,
    area: Rectangle<i32, Logical>,
    backdrop: LampBackdrop,
}

impl Snapshot {
    /// Draws the window as it is, at the output scale given.
    ///
    /// # Errors
    /// When the renderer cannot make or draw into the texture.
    pub fn take(
        renderer: &mut Renderer,
        assets: &Assets,
        look: (&Look, &Typesetter),
        window: &mut Window,
        blocked: bool,
        scale: f64,
    ) -> Result<Self, VulkanError> {
        let surface = window.wl_surface().clone();
        Self::glazed(
            renderer,
            assets,
            look,
            window,
            blocked,
            scale,
            |_, _, elements| {
                super::glass::fallback_canvas_panes(
                    std::slice::from_ref(&surface),
                    look.0,
                    elements,
                );
            },
        )
    }

    /// As [`Snapshot::take`], its glass showing what the window draws under
    /// it among `glass`'s surfaces with glass and canvases, blurred as clear
    /// as `glass` says.
    ///
    /// # Errors
    /// When the renderer cannot make or draw into the texture.
    pub fn alone(
        renderer: &mut Renderer,
        assets: &Assets,
        look: (&Look, &Typesetter),
        window: &mut Window,
        blocked: bool,
        scale: f64,
        glass: (&[WlSurface], &[WlSurface], Optics),
    ) -> Result<Self, VulkanError> {
        let (glazed, canvases, optics) = glass;
        Self::glazed(
            renderer,
            assets,
            look,
            window,
            blocked,
            scale,
            |renderer, size, elements| {
                super::glass::frost_alone(
                    renderer,
                    &Target::SDR,
                    size,
                    scale,
                    (glazed, canvases),
                    optics,
                    elements,
                );
            },
        )
    }

    /// As [`Snapshot::alone`], using `backdrop` (real desktop elements behind
    /// the window shifted into snapshot-local coordinates) to glaze
    /// `behind_window` panes while keeping pixels outside the window frame
    /// transparent.
    ///
    /// # Errors
    /// When the renderer cannot make or draw into the texture.
    #[expect(
        clippy::too_many_arguments,
        reason = "the renderer, assets, look, window, backdrop, and glass parameters"
    )]
    pub fn with_backdrop(
        renderer: &mut Renderer,
        assets: &Assets,
        look: (&Look, &Typesetter),
        window: &mut Window,
        blocked: bool,
        scale: f64,
        glass: (&[WlSurface], &[WlSurface], Optics),
        backdrop: (Vec<OutputElement>, [f32; 4]),
    ) -> Result<Self, VulkanError> {
        let (glazed, canvases, optics) = glass;
        let (backdrop_elements, clear) = backdrop;
        Self::glazed(
            renderer,
            assets,
            look,
            window,
            blocked,
            scale,
            |renderer, size, elements| {
                let window_len = elements.len();
                let backdrop_len = backdrop_elements.len();
                elements.extend(backdrop_elements);
                super::glass::frost_with_backdrop(
                    renderer,
                    &Target::SDR,
                    size,
                    scale,
                    (glazed, canvases),
                    optics,
                    clear,
                    window_len,
                    elements,
                );
                elements.truncate(elements.len().saturating_sub(backdrop_len));
            },
        )
    }

    /// Draws a window for Magic Lamp minimize/unminimize: glazes intra-window
    /// glass panes into the snapshot while punching out full-opacity
    /// `behind_window` panes so `lamp_backdrop` can sample the live
    /// screen-space blurred backdrop every frame.
    ///
    /// Returns `Ok(None)` when a `behind_window` pane cannot use live sampling
    /// (more than `MAX_LAMP_BACKDROPS` panes, partial opacity, fade, or clear
    /// lens), letting the caller fall back to [`Snapshot::with_backdrop`].
    ///
    /// # Errors
    /// When the renderer cannot make or draw into the texture.
    pub fn for_lamp(
        renderer: &mut Renderer,
        assets: &Assets,
        look: (&Look, &Typesetter),
        window: &mut Window,
        blocked: bool,
        scale: f64,
        glass: (&[WlSurface], &[WlSurface], Optics),
    ) -> Result<Option<Self>, VulkanError> {
        let (glazed, canvases, optics) = glass;
        let PaintedWindow {
            pose,
            frame,
            area,
            size,
            place,
            elements,
        } = paint_window_snapshot(renderer, assets, look, window, blocked, scale);
        let frame_origin_px = place.physical(frame.loc.to_f64());
        let (mut elements, backdrop) = match collect_lamp_backdrops(
            &elements,
            canvases,
            frame_origin_px,
            scale,
            look.0.simple_corners,
        ) {
            LampBackdropPlan::Fallback => return Ok(None),
            LampBackdropPlan::None => (elements, LampBackdrop::default()),
            LampBackdropPlan::Live(collected) => {
                let clip = collected.iter().find_map(|item| item.clip);
                let panes = collected.iter().map(|item| item.pane).collect();
                let punched = punch_out_backdrops(elements, &collected);
                (punched, LampBackdrop { panes, clip })
            }
        };
        super::glass::frost_alone(
            renderer,
            &Target::SDR,
            size,
            scale,
            (glazed, canvases),
            optics,
            &mut elements,
        );
        super::glass::finish_canvas_corners(
            renderer,
            std::slice::from_ref(window.wl_surface()),
            &mut elements,
        );
        Ok(Some(Self {
            id: Id::new(),
            texture: draw(renderer, size, elements)?,
            pose,
            area: Rectangle::new(area.loc - frame.loc, area.size),
            backdrop,
        }))
    }

    fn glazed(
        renderer: &mut Renderer,
        assets: &Assets,
        look: (&Look, &Typesetter),
        window: &mut Window,
        blocked: bool,
        scale: f64,
        glaze: impl FnOnce(&mut Renderer, Size<i32, Physical>, &mut Vec<OutputElement>),
    ) -> Result<Self, VulkanError> {
        let PaintedWindow {
            pose,
            frame,
            area,
            size,
            mut elements,
            ..
        } = paint_window_snapshot(renderer, assets, look, window, blocked, scale);
        glaze(renderer, size, &mut elements);
        super::glass::finish_canvas_corners(
            renderer,
            std::slice::from_ref(window.wl_surface()),
            &mut elements,
        );
        Ok(Self {
            id: Id::new(),
            texture: draw(renderer, size, elements)?,
            pose,
            area: Rectangle::new(area.loc - frame.loc, area.size),
            backdrop: LampBackdrop::default(),
        })
    }

    /// Draws a surface with what is on it, the surface at `origin` in the
    /// layout, at the output scale given.
    ///
    /// # Errors
    /// When the renderer cannot make or draw into the texture.
    pub fn of_surface(
        renderer: &mut Renderer,
        assets: &super::Assets,
        surface: &WlSurface,
        origin: Point<i32, Logical>,
        scale: f64,
    ) -> Result<Self, VulkanError> {
        let area = scene::bbox(surface, origin);
        let size: Size<i32, Physical> = area.size.to_f64().to_physical(scale).to_i32_ceil();
        let elements = scene::surface_elements(
            renderer,
            surface,
            (origin - area.loc).to_f64().to_physical(scale),
            Scale::from(scale),
            1.0,
            super::canvas::Painting {
                now: std::time::Instant::now(),
                target: &super::target::Target::SDR,
                area: None,
                glyphs: &assets.glyphs,
                icons: &assets.theme_icons,
                raster: &assets.raster,
                shape: None,
                stretch: Scale::from(1.0),
                stretch_resolution: 1.0,
                display: false,
                defer_glass_corners: false,
            },
        );
        Ok(Self {
            id: Id::new(),
            texture: draw(renderer, size, elements)?,
            pose: Pose::at(area, false),
            area: Rectangle::from_size(area.size),
            backdrop: LampBackdrop::default(),
        })
    }

    #[cfg(test)]
    pub(crate) fn for_test(
        texture: Texture,
        pose: Pose,
        area: Rectangle<i32, Logical>,
        backdrop: LampBackdrop,
    ) -> Self {
        Self {
            id: Id::new(),
            texture,
            pose,
            area,
            backdrop,
        }
    }

    /// How the window showed when it was taken.
    pub fn pose(&self) -> Pose {
        self.pose
    }

    /// The element it is drawn as.
    pub fn id(&self) -> Id {
        self.id
    }

    pub(crate) fn area(&self) -> Rectangle<i32, Logical> {
        self.area
    }

    pub(crate) fn texture(&self) -> &Texture {
        &self.texture
    }

    pub(crate) fn backdrop(&self) -> &LampBackdrop {
        &self.backdrop
    }

    pub(super) fn element(&self, place: Place, pose: Pose) -> OutputElement {
        let scale = if self.pose.frame.size.w > 0.0 {
            pose.frame.size.w / self.pose.frame.size.w
        } else {
            1.0
        };
        let area = self.area.to_f64().upscale(scale);
        let shown = Rectangle::new(pose.frame.loc + area.loc, area.size);
        let mut element = Element::new(
            self.id,
            edges(place.physical_rect(shown)),
            Draw::Texture(whole(&self.texture)),
        );
        element.alpha = pose.alpha;
        element
    }
}

/// A window as it showed before it was reshaped, stretched to the frame
/// the window shows in on its way, fading out over it.
#[derive(Debug)]
pub struct Reshaped(Snapshot);

impl Reshaped {
    pub fn new(snapshot: Snapshot) -> Self {
        Self(snapshot)
    }

    pub(super) fn element(&self, place: Place, pose: Pose, share: f32) -> OutputElement {
        let Self(snapshot) = self;
        let from = snapshot.pose.frame.size;
        let stretch = |to: f64, from: f64| if from > 0.0 { to / from } else { 1.0 };
        let (wide, high) = (
            stretch(pose.frame.size.w, from.w),
            stretch(pose.frame.size.h, from.h),
        );
        let area = snapshot.area.to_f64();
        let shown = Rectangle::new(
            pose.frame.loc + Point::from((area.loc.x * wide, area.loc.y * high)),
            Size::from((area.size.w * wide, area.size.h * high)),
        );
        let mut element = Element::new(
            snapshot.id,
            edges(place.physical_rect(shown)),
            Draw::Texture(whole(&snapshot.texture)),
        );
        element.alpha = pose.alpha * share;
        element
    }
}

struct PaintedWindow {
    pose: Pose,
    frame: Rectangle<i32, Logical>,
    area: Rectangle<i32, Logical>,
    size: Size<i32, Physical>,
    place: Place,
    elements: Vec<OutputElement>,
}

fn paint_window_snapshot(
    renderer: &mut Renderer,
    assets: &Assets,
    look: (&Look, &Typesetter),
    window: &mut Window,
    blocked: bool,
    scale: f64,
) -> PaintedWindow {
    let pose = window.rest_pose();
    let frame = window.frame();
    let area = drawn_area(window);
    let size: Size<i32, Physical> = area.size.to_f64().to_physical(scale).to_i32_ceil();
    let place = Place {
        origin: area.loc,
        scale: Scale::from(scale),
        area: Some(Rectangle::from_size(size)),
    };
    let mut painter = Painter::new(renderer, assets, look, &Target::SDR, place, Instant::now());
    painter.defer_glass_corners = true;
    painter.window(window, pose, f32::from(u8::from(blocked)));
    PaintedWindow {
        pose,
        frame,
        area,
        size,
        place,
        elements: painter.finished(),
    }
}

fn draw(
    renderer: &mut Renderer,
    size: Size<i32, Physical>,
    elements: Vec<OutputElement>,
) -> Result<Texture, VulkanError> {
    let texture = renderer::texture(renderer, "snapshot", (size.w, size.h))?;
    scene::draw_into(renderer, &texture, elements, size, Transform::Normal, CLEAR)?;
    Ok(texture)
}

fn picture_elements(
    renderer: &mut Renderer,
    assets: &Assets,
    look: (&Look, &Typesetter),
    window: &mut Window,
    blocked: bool,
    size: Size<i32, Logical>,
) -> Vec<OutputElement> {
    let frame = window.frame();
    let pose = Pose {
        frame: Rectangle::new(frame.loc.to_f64(), size.to_f64()),
        ..window.rest_pose()
    };
    let place = Place {
        origin: frame.loc,
        scale: Scale::from(1.0),
        area: None,
    };
    let mut painter = Painter::new(renderer, assets, look, &Target::SDR, place, Instant::now());
    painter.window(window, pose, f32::from(u8::from(blocked)));
    painter.finished()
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
    let elements = picture_elements(renderer, assets, look, window, blocked, size);
    let size: Size<i32, Physical> = (size.w, size.h).into();
    scene::draw_into(renderer, target, elements, size, Transform::Normal, CLEAR)?;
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
    let elements = picture_elements(renderer, assets, look, window, blocked, size);
    let size: Size<i32, Physical> = (size.w, size.h).into();
    scene::record_into(renderer, target, elements, size, Transform::Normal, CLEAR)?;
    Ok(())
}

fn workspace_elements(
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

fn paint_windows_behind(
    painter: &mut Painter<'_>,
    windows: &mut [Window],
    blocked: &[bool],
    workspaces: &crate::workspaces::Workspaces,
    skip: (WindowId, WorkspaceId),
    clip: (Rectangle<i32, Logical>, Rectangle<i32, Logical>),
) {
    let (id, workspace) = skip;
    let (area, output_rect) = clip;
    for (window, &is_blocked) in windows.iter_mut().zip(blocked).rev() {
        if window.id != id
            && workspaces.holds(window, workspace)
            && window.shown()
            && window.frame().overlaps(area)
            && window.frame().overlaps(output_rect)
        {
            let pose = window.rest_pose();
            painter.window(window, pose, f32::from(u8::from(is_blocked)));
        }
    }
}

/// Desktop elements behind `id` on `output`, shifted into snapshot-local
/// physical coordinates for `drawn_area(window)` at `output`'s scale.
pub fn desktop_backdrop(
    renderer: &mut Renderer,
    assets: &Assets,
    shell: &mut Shell,
    id: WindowId,
    output: &Output,
) -> (Vec<OutputElement>, [f32; 4], f64) {
    desktop_backdrop_for_area(renderer, assets, shell, id, output, None)
}

/// Desktop elements behind `id` on `output`, shifted into snapshot-local
/// physical coordinates for `override_area` (or `drawn_area(window)` when
/// `None`) at `output`'s scale.
pub fn desktop_backdrop_for_area(
    renderer: &mut Renderer,
    assets: &Assets,
    shell: &mut Shell,
    id: WindowId,
    output: &Output,
    override_area: Option<Rectangle<i32, Logical>>,
) -> (Vec<OutputElement>, [f32; 4], f64) {
    let scale = output.current_scale();
    let clear = Target::SDR.color(shell.desktop.look.wallpaper.primary);
    let Some(win_pos) = shell.windows.iter().position(|window| window.id == id) else {
        return (Vec::new(), clear, scale);
    };
    let (workspace, area, unminimizing) = {
        let window = &shell.windows[win_pos];
        (
            window.workspace,
            override_area.unwrap_or_else(|| drawn_area(window)),
            window.minimized,
        )
    };
    let output_rect = output_area(output);
    let bounds = shell
        .outputs
        .iter()
        .map(output_area)
        .reduce(Rectangle::merge)
        .unwrap_or_default();
    let limit = if unminimizing {
        shell.windows.len()
    } else {
        win_pos
    };
    let blocked: Vec<bool> = shell.windows[..limit]
        .iter()
        .map(|window| shell.modal_child(window.id).is_some())
        .collect();
    let look = (&shell.desktop.look, &shell.typesetter);
    let mut painter = Painter::new(
        renderer,
        assets,
        look,
        &Target::SDR,
        Place::of(output),
        Instant::now(),
    );
    paint_windows_behind(
        &mut painter,
        &mut shell.windows[..limit],
        &blocked,
        &shell.workspaces,
        (id, workspace),
        (area, output_rect),
    );
    painter.layers(output, &crate::layers::BELOW, shell);
    painter.wallpaper(output, shell, bounds);
    let shift = Point::default()
        - (area.loc - output_rect.loc)
            .to_f64()
            .to_physical(scale)
            .to_i32_round();
    let elements = painter
        .finished()
        .into_iter()
        .map(|element| element.moved(shift))
        .collect();
    (elements, clear, scale)
}

fn drawn_area(window: &Window) -> Rectangle<i32, Logical> {
    let frame = window.frame();
    let geometry = window.geometry();
    let mut surfaces = window.bbox();
    surfaces.loc += window.content_origin() - geometry.loc;
    let framed = if window.gets_shadow() {
        let margin = Shadows::margin();
        Rectangle::new(
            frame.loc - Point::from((margin, margin)),
            frame.size + Size::from((2 * margin, 2 * margin)),
        )
    } else {
        frame
    };
    framed.merge(surfaces)
}

struct CollectedPane {
    marker: usize,
    content_floor: usize,
    hole: Rectangle<i32, Physical>,
    inner_holes: Vec<Rectangle<i32, Physical>>,
    pane: BackdropPane,
    clip: Option<(Rectangle<f64, Logical>, [f64; 4])>,
}

enum LampBackdropPlan {
    None,
    Live(Vec<CollectedPane>),
    Fallback,
}

fn frame_relative_logical(
    rect: Rectangle<f64, Physical>,
    frame_origin_px: Point<f64, Physical>,
    scale: f64,
) -> Rectangle<f64, Logical> {
    Rectangle::new(
        Point::from((
            (rect.loc.x - frame_origin_px.x) / scale,
            (rect.loc.y - frame_origin_px.y) / scale,
        )),
        Size::from((rect.size.w / scale, rect.size.h / scale)),
    )
}

fn straight_interior_rects(
    rect: Rectangle<f64, Physical>,
    radii: [f64; 4],
    simple_corners: bool,
) -> Vec<Rectangle<i32, Physical>> {
    let left = rect.loc.x;
    let top = rect.loc.y;
    let right = rect.loc.x + rect.size.w;
    let bottom = rect.loc.y + rect.size.h;
    let half = rect.size.w.min(rect.size.h) / 2.0;
    let span_of = |radius: f64| {
        let r = radius.clamp(0.0, half);
        if r <= 0.0 {
            0.0
        } else if simple_corners || r >= half - 0.01 {
            r.ceil()
        } else {
            (r * f64::from(meridian_style::CONTINUOUS)).min(half).ceil()
        }
    };
    let top_span = span_of(radii[0].max(radii[1]));
    let bottom_span = span_of(radii[2].max(radii[3]));
    let left_span = span_of(radii[0].max(radii[3]));
    let right_span = span_of(radii[1].max(radii[2]));
    let box_i32 = |x0: f64, y0: f64, x1: f64, y1: f64| {
        let (x0, y0, x1, y1) = (
            x0.round() as i32,
            y0.round() as i32,
            x1.round() as i32,
            y1.round() as i32,
        );
        (x1 > x0 && y1 > y0).then(|| Rectangle::new((x0, y0).into(), (x1 - x0, y1 - y0).into()))
    };
    [
        box_i32(left, top + top_span, right, bottom - bottom_span),
        box_i32(left + left_span, top, right - right_span, bottom),
    ]
    .into_iter()
    .flatten()
    .collect()
}

enum CollectedStatus {
    Skip,
    Pane(Box<CollectedPane>),
    Fallback,
}

fn build_collected_pane(
    pane: &crate::render::canvas::GlassPane,
    (marker, content_floor): (usize, usize),
    element: &OutputElement,
    (frame_origin_px, scale, simple_corners): (Point<f64, Physical>, f64, bool),
) -> CollectedStatus {
    let opacity = pane.placed.opacity * element.alpha;
    if opacity <= 0.0 || pane.placed.rect.size.w <= 0.0 || pane.placed.rect.size.h <= 0.0 {
        return CollectedStatus::Skip;
    }
    if pane.frost == 0 || opacity < 0.999 || pane.placed.fade > 0.0 {
        return CollectedStatus::Fallback;
    }
    let Some(clipped) = element
        .clip
        .map_or(Some(pane.placed.rect), |clip| {
            pane.placed.rect.intersection(clip.to_f64())
        })
        .filter(|rect| rect.size.w > 0.0 && rect.size.h > 0.0)
    else {
        return CollectedStatus::Skip;
    };
    let hole = edges(clipped);
    let inner_holes = match pane.clip {
        Some((win_rect, win_radii)) => straight_interior_rects(win_rect, win_radii, simple_corners)
            .into_iter()
            .filter_map(|strip| strip.intersection(hole))
            .collect(),
        None => vec![hole],
    };
    let clip = pane.clip.map(|(clip_rect, clip_radii)| {
        (
            frame_relative_logical(clip_rect, frame_origin_px, scale),
            clip_radii.map(|radius| radius / scale),
        )
    });
    CollectedStatus::Pane(Box::new(CollectedPane {
        marker,
        content_floor,
        hole,
        inner_holes,
        pane: BackdropPane {
            rect: frame_relative_logical(clipped, frame_origin_px, scale),
            radii: pane.placed.radii.map(|radius| radius / scale),
            opacity,
            contrast: pane.contrast,
            frost: pane.frost,
        },
        clip,
    }))
}

fn collect_surface_backdrops(
    surface: &WlSurface,
    elements: &[OutputElement],
    index_by_id: &HashMap<Id, usize>,
    ctx: (Point<f64, Physical>, f64, bool),
    collected: &mut Vec<CollectedPane>,
) -> bool {
    with_states(surface, |states| {
        with_canvas(states, |canvas| {
            let content_floor = index_by_id
                .get(&canvas.model.content_floor)
                .or_else(|| index_by_id.get(&canvas.model.floor))
                .copied()
                .unwrap_or(elements.len());
            for pane in canvas.model.glass.iter().filter(|pane| pane.behind_window) {
                let Some(&marker) = index_by_id.get(&pane.id) else {
                    continue;
                };
                match build_collected_pane(pane, (marker, content_floor), &elements[marker], ctx) {
                    CollectedStatus::Pane(built) => {
                        collected.push(*built);
                        if collected.len() > MAX_LAMP_BACKDROPS {
                            return false;
                        }
                    }
                    CollectedStatus::Fallback => return false,
                    CollectedStatus::Skip => {}
                }
            }
            true
        })
        .unwrap_or(true)
    })
}

fn collect_lamp_backdrops(
    elements: &[OutputElement],
    canvases: &[WlSurface],
    frame_origin_px: Point<f64, Physical>,
    scale: f64,
    simple_corners: bool,
) -> LampBackdropPlan {
    let mut index_by_id =
        HashMap::with_capacity_and_hasher(elements.len(), foldhash::fast::RandomState::default());
    for (index, element) in elements.iter().enumerate() {
        index_by_id.entry(element.id).or_insert(index);
    }
    let mut collected = Vec::new();
    for surface in canvases.iter().filter(|surface| surface.is_alive()) {
        if !collect_surface_backdrops(
            surface,
            elements,
            &index_by_id,
            (frame_origin_px, scale, simple_corners),
            &mut collected,
        ) {
            return LampBackdropPlan::Fallback;
        }
    }
    if collected.is_empty() {
        LampBackdropPlan::None
    } else {
        LampBackdropPlan::Live(collected)
    }
}

fn punch_out_backdrops(
    elements: Vec<OutputElement>,
    panes: &[CollectedPane],
) -> Vec<OutputElement> {
    let mut out = Vec::with_capacity(elements.len());
    let mut holes = Vec::new();
    for (index, element) in elements.into_iter().enumerate() {
        let Some(area) = element.area() else {
            out.push(element);
            continue;
        };
        holes.clear();
        for pane in panes {
            if index <= pane.marker {
                continue;
            }
            if index < pane.content_floor {
                if pane.hole.overlaps(area) {
                    holes.push(pane.hole);
                }
            } else {
                holes.extend(
                    pane.inner_holes
                        .iter()
                        .copied()
                        .filter(|hole| hole.overlaps(area)),
                );
            }
        }
        if holes.is_empty() {
            out.push(element);
            continue;
        }
        for piece in Rectangle::subtract_rects_many([area], holes.iter().copied()) {
            let mut clipped = element.clone().clipped(piece);
            clipped.opaque = clipped
                .opaque
                .into_iter()
                .filter_map(|opaque| opaque.intersection(piece))
                .collect();
            out.push(clipped);
        }
    }
    out
}

#[cfg(test)]
mod tests;
