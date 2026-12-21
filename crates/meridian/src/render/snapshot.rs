//! A window or a menu as it last showed, drawn into a texture, for what
//! plays as it changes or once it is gone.

use std::time::Instant;

use meridian_renderer::glass::pane::Optics;
use meridian_vulkan::{Renderer, Texture, VulkanError};
use wayland_server::protocol::wl_surface::WlSurface;

use super::{Assets, OutputElement, Painter, Place, edges, shadow::Shadows, target::Target, whole};
use crate::{
    animation::Pose,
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

#[derive(Debug)]
pub struct Snapshot {
    id: Id,
    texture: Texture,
    pose: Pose,
    area: Rectangle<i32, Logical>,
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
        Self::glazed(renderer, assets, look, window, blocked, scale, |_, _, _| {})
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

    fn glazed(
        renderer: &mut Renderer,
        assets: &Assets,
        look: (&Look, &Typesetter),
        window: &mut Window,
        blocked: bool,
        scale: f64,
        glaze: impl FnOnce(&mut Renderer, Size<i32, Physical>, &mut Vec<OutputElement>),
    ) -> Result<Self, VulkanError> {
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
        painter.window(window, pose, f32::from(u8::from(blocked)));
        let mut elements = painter.finished();
        glaze(renderer, size, &mut elements);
        Ok(Self {
            id: Id::new(),
            texture: draw(renderer, size, elements)?,
            pose,
            area: Rectangle::new(area.loc - frame.loc, area.size),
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
                display: false,
            },
        );
        Ok(Self {
            id: Id::new(),
            texture: draw(renderer, size, elements)?,
            pose: Pose::at(area, false),
            area: Rectangle::from_size(area.size),
        })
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

fn draw(
    renderer: &mut Renderer,
    size: Size<i32, Physical>,
    elements: Vec<OutputElement>,
) -> Result<Texture, VulkanError> {
    let texture = renderer::texture(renderer, "snapshot", (size.w, size.h))?;
    scene::draw_into(renderer, &texture, elements, size, Transform::Normal, CLEAR)?;
    Ok(texture)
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
    let elements = painter.finished();
    let size: Size<i32, Physical> = (size.w, size.h).into();
    scene::draw_into(renderer, target, elements, size, Transform::Normal, CLEAR)?;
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
    let scale = output.current_scale();
    let clear = Target::SDR.color(shell.desktop.look.wallpaper.primary);
    let Some(win_pos) = shell.windows.iter().position(|window| window.id == id) else {
        return (Vec::new(), clear, scale);
    };
    let (workspace, area, unminimizing) = {
        let window = &shell.windows[win_pos];
        (window.workspace, drawn_area(window), window.minimized)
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        outputs::{Mode, PhysicalProperties, Subpixel},
        settings::{Shading, Wallpaper},
        workspaces::SCRATCHPAD,
    };

    #[test]
    fn workspace_thumbnail_scales_whole_wallpaper_to_target_size() {
        let mut renderer = renderer::open_test_software();
        let output = Output::new(
            "TEST-THUMB".to_owned(),
            PhysicalProperties {
                size: (0, 0).into(),
                subpixel: Subpixel::Unknown,
                make: String::new(),
                model: String::new(),
                serial_number: String::new(),
            },
        );
        let mode = Mode {
            size: (800, 400).into(),
            refresh: 60_000,
        };
        output.add_mode(mode);
        output.set_preferred(mode);
        output.change_current_state(Some(mode), Some(Transform::Normal), Some(1.0), None);

        let mut shell = Shell::default();
        shell.outputs.push(output.clone());
        shell.wallpaper.look = Wallpaper {
            primary: [0.0, 0.0, 0.0, 1.0],
            secondary: [1.0, 0.0, 0.0, 1.0],
            shading: Shading::Vertical,
            ..Wallpaper::default()
        };

        let thumb_size: Size<i32, Physical> = (80, 40).into();
        let target = renderer::texture(&mut renderer, "thumbnail", (80, 40)).expect("target");
        let assets = Assets::default();
        workspace(
            &mut renderer,
            &assets,
            &mut shell,
            &output,
            SCRATCHPAD,
            &[],
            &target,
        )
        .expect("record workspace thumbnail");
        renderer.flush().expect("flush thumbnail");

        let image = renderer::read(&mut renderer, &target, Rectangle::from_size(thumb_size))
            .expect("read thumbnail pixels");
        let pixel = |x: usize, y: usize| {
            let at = (y * 80 + x) * 4;
            &image.pixels[at..at + 4]
        };
        let top = pixel(40, 2);
        let bottom = pixel(40, 38);
        assert!(
            top[0] < 40,
            "top of vertical black->red thumbnail should stay dark, got {top:?}"
        );
        assert!(
            bottom[0] > 200,
            "bottom of vertical black->red thumbnail should show red bottom of wallpaper, got {bottom:?}"
        );
    }

    #[test]
    fn workspace_thumbnail_paints_at_native_output_scale_and_downscales_on_rotated_output() {
        let mut renderer = renderer::open_test_software();
        let output = Output::new(
            "TEST-ROTATED-THUMB".to_owned(),
            PhysicalProperties {
                size: (0, 0).into(),
                subpixel: Subpixel::Unknown,
                make: String::new(),
                model: String::new(),
                serial_number: String::new(),
            },
        );
        // Portrait hardware panel rotated 270° to upright 1600x800 physical @ 2.0x.
        let mode = Mode {
            size: (800, 1600).into(),
            refresh: 60_000,
        };
        output.add_mode(mode);
        output.set_preferred(mode);
        output.change_current_state(Some(mode), Some(Transform::_270), Some(2.0), None);

        let mut shell = Shell::default();
        shell.outputs.push(output.clone());
        shell.wallpaper.look = Wallpaper {
            primary: [0.0, 0.0, 0.0, 1.0],
            secondary: [0.0, 0.0, 1.0, 1.0],
            shading: Shading::Vertical,
            ..Wallpaper::default()
        };

        let thumb_size: Size<i32, Physical> = (160, 80).into();
        let assets = Assets::default();
        let (elements, drawn_size) =
            workspace_elements(&mut renderer, &assets, &mut shell, &output, SCRATCHPAD, &[]);
        assert_eq!(
            drawn_size,
            Size::from((1600, 800)),
            "workspace thumbnail must paint in upright native output coordinates to reuse window caches"
        );
        assert_eq!(
            elements[0].geometry,
            Rectangle::from_size(Size::from((1600, 800)))
        );

        let target = renderer::texture(&mut renderer, "rot-thumb", (160, 80)).expect("target");
        workspace(
            &mut renderer,
            &assets,
            &mut shell,
            &output,
            SCRATCHPAD,
            &[],
            &target,
        )
        .expect("record rotated workspace thumbnail");
        renderer.flush().expect("flush rotated thumbnail");

        let image = renderer::read(&mut renderer, &target, Rectangle::from_size(thumb_size))
            .expect("read rotated thumbnail pixels");
        let pixel = |x: usize, y: usize| {
            let at = (y * 160 + x) * 4;
            &image.pixels[at..at + 4]
        };
        assert!(
            pixel(80, 2)[2] < 40,
            "top should stay dark: {:?}",
            pixel(80, 2)
        );
        assert!(
            pixel(80, 77)[2] > 200,
            "bottom should show blue bottom of wallpaper: {:?}",
            pixel(80, 77)
        );
    }
}
