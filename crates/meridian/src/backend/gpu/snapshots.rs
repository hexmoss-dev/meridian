use anyhow::Context;
use gbm::BufferObjectFlags;
use meridian_kms::{Format, MOD_LINEAR, drm::buffer::DrmFourcc};
use meridian_renderer::glass::pane::Contrast;
use meridian_vulkan::{Pixels as _, Readback, Region, Row, Texture};
use wayland_server::protocol::{wl_buffer::WlBuffer, wl_surface::WlSurface};

use super::{Gpu, app_glass_suppressed, glass_surfaces, warn_gpu};
use crate::{
    control::Image,
    dmabuf::Dmabuf,
    geometry::{Buffer, Logical, Physical, Point, Rectangle, Scale, Size, Transform},
    outputs::Output,
    render::{
        OutputElement,
        rounded::{Radii, RoundedRect},
        snapshot::{self, BackdropPane, Resized, Snapshot},
    },
    renderer, scene,
    shell::output_area,
    state::Shell,
    window::{Window, WindowId},
    workspaces::WorkspaceId,
};

impl Gpu {
    /// A window drawn as it is, at the scale of the output it sits on.
    pub fn snapshot(&mut self, shell: &mut Shell, id: WindowId) -> Option<Snapshot> {
        let blocked = shell.modal_child(id).is_some();
        let scale = window_output(shell, id)
            .as_ref()
            .map_or_else(|| largest_scale(shell), Output::current_scale);
        let window = shell.windows.iter_mut().find(|window| window.id == id)?;
        Snapshot::take(
            &mut self.renderer,
            &self.assets,
            (&shell.desktop.look, &shell.typesetter),
            window,
            blocked,
            scale,
        )
        .inspect_err(|error| warn_gpu("could not take a snapshot of a window", error))
        .ok()
    }

    /// Content-only, square-cornered snapshot of `id` captured before a
    /// collapsing programmatic self-resize commits its smaller surface.
    pub fn resize_snapshot(
        &mut self,
        shell: &mut Shell,
        id: WindowId,
        min_content_size: Size<i32, Logical>,
    ) -> Option<Resized> {
        let blocked = shell.modal_child(id).is_some();
        let output = window_output(shell, id);
        let scale = output
            .as_ref()
            .map_or_else(|| largest_scale(shell), Output::current_scale);
        let (has_glass, has_behind, suppressed) =
            shell.window(id).map_or((false, false, false), |window| {
                let (canvas_glass, behind) = crate::canvas::glass_presence(window.wl_surface());
                let surface_glass = crate::glass::glass_of(window.wl_surface()).is_some();
                (
                    canvas_glass || surface_glass,
                    behind,
                    app_glass_suppressed(shell, window.wl_surface()),
                )
            });
        let glaze_glass = shell.desktop.glass && has_glass && !suppressed;
        let (glazed, canvases) = if glaze_glass {
            let (glazed, canvases) = glass_surfaces(shell, None);
            (glazed.into_owned(), canvases.into_owned())
        } else {
            (Vec::new(), Vec::new())
        };
        let optics = shell.desktop.app_optics;
        let backdrop = if glaze_glass
            && has_behind
            && let Some(output) = output.as_ref()
            && let Some(window) = shell.window(id)
        {
            let old_content = window.geometry().size;
            let area = Rectangle::new(
                window.content_origin(),
                Size::from((
                    old_content.w.max(min_content_size.w),
                    old_content.h.max(min_content_size.h),
                )),
            );
            let (elements, clear, _) = snapshot::desktop_backdrop_for_area(
                &mut self.renderer,
                &self.assets,
                shell,
                id,
                output,
                Some(area),
            );
            Some((elements, clear))
        } else {
            None
        };
        let window = shell.windows.iter_mut().find(|window| window.id == id)?;
        let surface = window.wl_surface().clone();
        Resized::take(
            &mut self.renderer,
            &self.assets,
            (&shell.desktop.look, &shell.typesetter),
            window,
            blocked,
            min_content_size,
            scale,
            |renderer, size, elements| {
                if glaze_glass {
                    glaze_resize_snapshot(
                        renderer,
                        size,
                        scale,
                        (&glazed, &canvases, optics),
                        backdrop,
                        elements,
                    );
                } else {
                    crate::render::glass::fallback_canvas_panes(
                        std::slice::from_ref(&surface),
                        &shell.desktop.look,
                        elements,
                    );
                }
            },
        )
        .inspect_err(|error| warn_gpu("could not take a resize snapshot of a window", error))
        .ok()
        .flatten()
    }

    /// As [`Gpu::snapshot`], glazing intra-window glass into the snapshot and
    /// punching out `behind_window` panes for live screen-space backdrop
    /// sampling during Magic Lamp animations (falling back to start-frame
    /// desktop baking when a pane cannot use live sampling).
    pub fn glazed_snapshot(&mut self, shell: &mut Shell, id: WindowId) -> Option<Snapshot> {
        if !shell.desktop.glass
            || shell
                .window(id)
                .is_some_and(|window| app_glass_suppressed(shell, window.wl_surface()))
        {
            return self.snapshot(shell, id);
        }
        let blocked = shell.modal_child(id).is_some();
        let output = window_output(shell, id);
        let scale = output
            .as_ref()
            .map_or_else(|| largest_scale(shell), Output::current_scale);
        let (glazed, canvases) = {
            let (glazed, canvases) = glass_surfaces(shell, None);
            (glazed.into_owned(), canvases.into_owned())
        };
        let optics = shell.desktop.app_optics;
        let window = shell.windows.iter_mut().find(|window| window.id == id)?;
        match Snapshot::for_lamp(
            &mut self.renderer,
            &self.assets,
            (&shell.desktop.look, &shell.typesetter),
            window,
            blocked,
            scale,
            (&glazed, &canvases, optics),
        ) {
            Ok(Some(snapshot)) => Some(snapshot),
            Ok(None) => self.glazed_snapshot_fallback(
                shell,
                id,
                output.as_ref(),
                (blocked, scale),
                (&glazed, &canvases, optics),
            ),
            Err(error) => {
                warn_gpu("could not take a snapshot of a window", &error);
                None
            }
        }
    }

    fn glazed_snapshot_fallback(
        &mut self,
        shell: &mut Shell,
        id: WindowId,
        output: Option<&Output>,
        (blocked, scale): (bool, f64),
        glass: (
            &[WlSurface],
            &[WlSurface],
            meridian_renderer::glass::pane::Optics,
        ),
    ) -> Option<Snapshot> {
        let (backdrop, clear, scale) = match output {
            Some(output) => {
                snapshot::desktop_backdrop(&mut self.renderer, &self.assets, shell, id, output)
            }
            None => (Vec::new(), [0.0; 4], scale),
        };
        let window = shell.windows.iter_mut().find(|window| window.id == id)?;
        let built = if output.is_some() {
            Snapshot::with_backdrop(
                &mut self.renderer,
                &self.assets,
                (&shell.desktop.look, &shell.typesetter),
                window,
                blocked,
                scale,
                glass,
                (backdrop, clear),
            )
        } else {
            Snapshot::alone(
                &mut self.renderer,
                &self.assets,
                (&shell.desktop.look, &shell.typesetter),
                window,
                blocked,
                scale,
                glass,
            )
        };
        built
            .inspect_err(|error| warn_gpu("could not take a snapshot of a window", error))
            .ok()
    }

    /// A picture of a surface and what is on it, the surface at `origin` in
    /// the layout.
    pub fn surface_snapshot(
        &mut self,
        shell: &Shell,
        surface: &WlSurface,
        origin: Point<i32, Logical>,
    ) -> Option<Snapshot> {
        let scale = largest_scale(shell);
        Snapshot::of_surface(&mut self.renderer, &self.assets, surface, origin, scale)
            .inspect_err(|error| warn_gpu("could not take a snapshot of a surface", error))
            .ok()
    }

    /// Starts an asynchronous downsample and readback of `snapshot`'s window
    /// frame (excluding shadow margins) at `size`, compositing any punched-out
    /// `behind_window` glass panes over `backdrop` without waiting on the GPU.
    pub fn start_picture_from_snapshot(
        &mut self,
        snapshot: &Snapshot,
        size: Size<i32, Logical>,
        backdrop: [f32; 4],
    ) -> Option<Readback> {
        let region = read_region(size)?;
        let texture =
            renderer::texture(&mut self.renderer, "window picture", (size.w, size.h)).ok()?;
        self.blit_snapshot_frame(snapshot, size, backdrop, &texture, false)?;
        self.renderer.read(&texture, region).ok()
    }

    /// Downsamples `snapshot`'s window frame directly into a client's dmabuf
    /// without repainting the window or reading pixels back to the CPU.
    pub fn draw_snapshot_picture_into(
        &mut self,
        snapshot: &Snapshot,
        size: Size<i32, Logical>,
        backdrop: [f32; 4],
        dmabuf: &Dmabuf,
    ) -> Option<()> {
        let target = self
            .target(dmabuf)
            .inspect_err(|error| warn_gpu("a picture's buffer cannot be drawn into", error))
            .ok()?;
        self.blit_snapshot_frame(snapshot, size, backdrop, &target, true)
    }

    /// Starts an asynchronous picture render and readback of `id` at `size`
    /// without waiting on the GPU.
    pub fn start_picture(
        &mut self,
        shell: &mut Shell,
        id: WindowId,
        size: Size<i32, Logical>,
    ) -> Option<Readback> {
        let region = read_region(size)?;
        let texture =
            renderer::texture(&mut self.renderer, "window picture", (size.w, size.h)).ok()?;
        self.draw_picture(shell, id, size, &texture, PictureSubmit::Batched)?;
        self.renderer.read(&texture, region).ok()
    }

    /// Reads an RGBA [`Image`] out of `readback`.
    pub fn finish_readback(readback: &Readback) -> Option<Image> {
        let (width, height) = readback.size();
        let pixels = readback.rgba().ok()?;
        Some(Image {
            width,
            height,
            pixels,
        })
    }

    fn blit_snapshot_frame(
        &mut self,
        snapshot: &Snapshot,
        size: Size<i32, Logical>,
        backdrop: [f32; 4],
        target: &Texture,
        submit: bool,
    ) -> Option<()> {
        let src = snapshot_frame_src(snapshot)?;
        let target_size: Size<i32, Physical> = (size.w, size.h).into();
        let mut elements = Vec::with_capacity(1 + snapshot.backdrop().panes.len());
        elements.push(scene::Element::new(
            scene::Id::new(),
            Rectangle::from_size(target_size),
            scene::Draw::Texture(scene::Sampled {
                image: snapshot.texture().clone(),
                src,
                transform: Transform::Normal,
                content: None,
            }),
        ));
        let frame = snapshot.pose().frame.size;
        let clip = snapshot.backdrop().clip;
        for pane in &snapshot.backdrop().panes {
            if let Some(backing) = pane_backdrop_element(pane, clip, frame, size, backdrop) {
                elements.push(backing);
            }
        }
        let drawn = if submit {
            scene::draw_into(
                &mut self.renderer,
                target,
                elements,
                target_size,
                Transform::Normal,
                [0.0; 4],
            )
            .map(|_| ())
        } else {
            scene::record_into(
                &mut self.renderer,
                target,
                elements,
                target_size,
                Transform::Normal,
                [0.0; 4],
            )
        };
        drawn
            .inspect_err(|error| warn_gpu("could not downsample a window snapshot", error))
            .ok()
    }

    /// A buffer `size` large for pictures of windows a client shows: one
    /// plane of argb8888, in rows as they come, which any GPU can read.
    pub fn picture_buffer(&mut self, size: Size<i32, Logical>) -> Option<Dmabuf> {
        let width = u32::try_from(size.w).ok()?;
        let height = u32::try_from(size.h).ok()?;
        Dmabuf::allocate(
            self.allocator.as_ref()?,
            (width, height),
            DrmFourcc::Argb8888 as u32,
            &[MOD_LINEAR],
            BufferObjectFlags::RENDERING,
        )
        .inspect_err(|error| tracing::warn!("no buffer for a picture of a window: {error}"))
        .ok()
    }

    /// A buffer `size` large in xrgb8888, in a layout this GPU both draws
    /// into and reads from, for a client on it to take in, and the image
    /// drawing into it.
    pub fn shared_target(
        &mut self,
        (width, height): (i32, i32),
    ) -> anyhow::Result<(Dmabuf, Texture)> {
        const XRGB8888: u32 = DrmFourcc::Xrgb8888 as u32;
        let allocator = self
            .allocator
            .as_ref()
            .context("nothing allocates on this GPU")?;
        let of = |formats: Vec<Format>| -> Vec<u64> {
            formats
                .into_iter()
                .filter(|format| format.fourcc == XRGB8888)
                .map(|format| format.modifier)
                .collect()
        };
        let drawn = of(renderer::dmabuf_formats(&self.renderer, true));
        let read = of(renderer::dmabuf_formats(&self.renderer, false));
        let modifiers: Vec<u64> = drawn
            .into_iter()
            .filter(|modifier| read.contains(modifier))
            .collect();
        let dmabuf = Dmabuf::allocate(
            allocator,
            (width.cast_unsigned(), height.cast_unsigned()),
            XRGB8888,
            &modifiers,
            BufferObjectFlags::RENDERING,
        )
        .context("allocating a shared image")?;
        let texture = renderer::import_dmabuf(&mut self.renderer, &dmabuf, true)
            .context("taking in a shared image")?;
        Ok((dmabuf, texture))
    }

    fn draw_picture(
        &mut self,
        shell: &mut Shell,
        id: WindowId,
        size: Size<i32, Logical>,
        target: &Texture,
        submit: PictureSubmit,
    ) -> Option<()> {
        let blocked = shell.modal_child(id).is_some();
        let window = shell.windows.iter_mut().find(|window| window.id == id)?;
        let drawn = match submit {
            PictureSubmit::Now => snapshot::picture(
                &mut self.renderer,
                &self.assets,
                (&shell.desktop.look, &shell.typesetter),
                window,
                blocked,
                size,
                target,
            ),
            PictureSubmit::Batched => snapshot::record_picture(
                &mut self.renderer,
                &self.assets,
                (&shell.desktop.look, &shell.typesetter),
                window,
                blocked,
                size,
                target,
            ),
        };
        drawn
            .inspect_err(|error| warn_gpu("could not draw a picture of a window", error))
            .ok()
    }

    /// Draws a window as it is, titlebar and all, into a client's buffer.
    pub fn draw_picture_into(
        &mut self,
        shell: &mut Shell,
        id: WindowId,
        size: Size<i32, Logical>,
        dmabuf: &Dmabuf,
    ) -> Option<()> {
        let target = self
            .target(dmabuf)
            .inspect_err(|error| warn_gpu("a picture's buffer cannot be drawn into", error))
            .ok()?;
        self.draw_picture(shell, id, size, &target, PictureSubmit::Now)
    }

    fn sized(
        &mut self,
        texture: &mut Option<Texture>,
        size: (i32, i32),
        what: &'static str,
    ) -> Option<Texture> {
        let wanted = (size.0.max(1).cast_unsigned(), size.1.max(1).cast_unsigned());
        if texture
            .as_ref()
            .is_none_or(|texture| texture.size() != wanted || !texture.on(self.renderer.device()))
        {
            *texture = renderer::texture(&mut self.renderer, what, size)
                .inspect_err(|error| warn_gpu("no texture for a picture", error))
                .ok();
        }
        texture.clone()
    }

    /// Draws a window as it is, titlebar and all, into `texture`, made
    /// anew when it is not `size` large. Whether it was drawn.
    pub fn draw_picture_texture(
        &mut self,
        shell: &mut Shell,
        id: WindowId,
        size: Size<i32, Logical>,
        texture: &mut Option<Texture>,
    ) -> bool {
        self.sized(texture, (size.w, size.h), "window picture")
            .is_some_and(|texture| {
                self.draw_picture(shell, id, size, &texture, PictureSubmit::Batched)
                    .is_some()
            })
    }

    /// Draws a workspace as an output shows it, its windows at rest, into
    /// `texture`, made anew when it is not `size` large. Whether it was
    /// drawn.
    pub fn draw_workspace_texture(
        &mut self,
        shell: &mut Shell,
        output: &Output,
        workspace: WorkspaceId,
        hidden: &[WindowId],
        size: Size<i32, Physical>,
        texture: &mut Option<Texture>,
    ) -> bool {
        let Some(texture) = self.sized(texture, (size.w, size.h), "workspace picture") else {
            return false;
        };
        snapshot::workspace(
            &mut self.renderer,
            &self.assets,
            shell,
            output,
            workspace,
            hidden,
            &texture,
        )
        .inspect_err(|error| warn_gpu("could not draw a workspace", error))
        .is_ok()
    }

    fn window_snapshot(&mut self, shell: &mut Shell, id: WindowId, scale: f64) -> Option<Snapshot> {
        let glaze = shell.desktop.glass
            && shell
                .window(id)
                .is_some_and(|window| !app_glass_suppressed(shell, window.wl_surface()));
        let snapshot = if glaze {
            let (glazed, canvases) = {
                let (glazed, canvases) = glass_surfaces(shell, None);
                (glazed.into_owned(), canvases.into_owned())
            };
            let optics = shell.desktop.app_optics;
            let window = shell.windows.iter_mut().find(|window| window.id == id)?;
            Snapshot::alone(
                &mut self.renderer,
                &self.assets,
                (&shell.desktop.look, &shell.typesetter),
                window,
                false,
                scale,
                (&glazed, &canvases, optics),
            )
        } else {
            let window = shell.windows.iter_mut().find(|window| window.id == id)?;
            Snapshot::take(
                &mut self.renderer,
                &self.assets,
                (&shell.desktop.look, &shell.typesetter),
                window,
                false,
                scale,
            )
        };
        snapshot
            .inspect_err(|error| warn_gpu("could not picture a window", error))
            .ok()
    }

    /// Starts rendering a window alone, with its shadow, on nothing, and
    /// submits an asynchronous readback of its premultiplied RGBA pixels.
    pub fn window_readback(
        &mut self,
        shell: &mut Shell,
        id: WindowId,
    ) -> Option<(Readback, Rectangle<i32, Physical>)> {
        let scale = largest_scale(shell);
        let snapshot = self.window_snapshot(shell, id, scale)?;
        let window = shell.windows.iter().find(|window| window.id == id)?;
        let frame = Rectangle::new(
            Point::<i32, Logical>::from((0, 0)) - snapshot.area().loc,
            window.frame().size,
        )
        .to_f64()
        .to_physical(scale)
        .to_i32_round();
        let texture = snapshot.texture().clone();
        let (width, height) = texture.size();
        let readback = self
            .renderer
            .read(
                &texture,
                Region {
                    x: 0,
                    y: 0,
                    width,
                    height,
                },
            )
            .inspect_err(|error| warn_gpu("could not read back a window", error))
            .ok()?;
        Some((readback, frame))
    }

    /// Converts premultiplied 8-bit RGBA pixels to straight RGBA in place.
    pub fn unpremultiply_rgba(mut pixels: Vec<u8>) -> Vec<u8> {
        for pixel in pixels.as_chunks_mut::<4>().0 {
            let alpha = u16::from(pixel[3]);
            if alpha == 0 || alpha == 255 {
                continue;
            }
            for channel in &mut pixel[..3] {
                let straight = (u16::from(*channel) * 255) / alpha;
                *channel = u8::try_from(straight).unwrap_or(u8::MAX);
            }
        }
        pixels
    }

    /// Converts premultiplied 8-bit RGBA pixels into a straight-RGBA [`Image`].
    pub fn unpremultiply_image((width, height): (u32, u32), pixels: Vec<u8>) -> Image {
        Image {
            width,
            height,
            pixels: Self::unpremultiply_rgba(pixels),
        }
    }

    /// The pixels of a client's shared memory buffer as packed RGBA bytes.
    pub fn buffer_image(buffer: &WlBuffer) -> Option<Image> {
        let shm = crate::shm::buffer_of(buffer)?;
        let size = shm.size();
        let width = u32::try_from(size.w).ok().filter(|&w| w > 0)?;
        let height = u32::try_from(size.h).ok().filter(|&h| h > 0)?;
        let pixels = read_shm_rgba(shm, width, height)?;
        Some(Image {
            width,
            height,
            pixels,
        })
    }

    /// What a window's client drew, without what Meridian draws around it,
    /// minimized or covered as it may be, with intra-window glass glazed when
    /// enabled on `shell`.
    pub fn window_elements(
        &mut self,
        shell: &Shell,
        window: &Window,
        size: Size<i32, Physical>,
        scale: f64,
    ) -> Vec<OutputElement> {
        let geometry = window.geometry();
        let scale_factor = Scale::from(scale);
        let origin =
            Point::<f64, Logical>::from((-f64::from(geometry.loc.x), -f64::from(geometry.loc.y)))
                .to_physical(scale_factor);
        let mut elements = scene::surface_elements(
            &mut self.renderer,
            window.wl_surface(),
            origin,
            scale_factor,
            1.0,
            crate::render::canvas::Painting {
                now: std::time::Instant::now(),
                target: &crate::render::target::Target::SDR,
                area: None,
                glyphs: &self.assets.glyphs,
                icons: &self.assets.theme_icons,
                raster: &self.assets.raster,
                shape: None,
                stretch: Scale::from(1.0),
                stretch_resolution: 1.0,
                display: false,
                defer_glass_corners: false,
            },
        );
        if shell.desktop.glass && !app_glass_suppressed(shell, window.wl_surface()) {
            let (glazed, canvases) = glass_surfaces(shell, None);
            crate::render::glass::frost_alone(
                &mut self.renderer,
                &crate::render::target::Target::SDR,
                size,
                scale,
                (&glazed, &canvases),
                shell.desktop.app_optics,
                &mut elements,
            );
        } else {
            crate::render::glass::fallback_canvas_panes(
                std::slice::from_ref(window.wl_surface()),
                &shell.desktop.look,
                &mut elements,
            );
        }
        elements
    }
}

fn glaze_resize_snapshot(
    renderer: &mut meridian_vulkan::Renderer,
    size: Size<i32, Physical>,
    scale: f64,
    (glazed, canvases, optics): (
        &[WlSurface],
        &[WlSurface],
        meridian_renderer::glass::pane::Optics,
    ),
    backdrop: Option<(Vec<OutputElement>, [f32; 4])>,
    elements: &mut Vec<OutputElement>,
) {
    if let Some((backdrop_elements, clear)) = backdrop {
        let window_len = elements.len();
        let backdrop_len = backdrop_elements.len();
        elements.extend(backdrop_elements);
        crate::render::glass::frost_with_backdrop(
            renderer,
            &crate::render::target::Target::SDR,
            size,
            scale,
            (glazed, canvases),
            optics,
            clear,
            window_len,
            elements,
        );
        elements.truncate(elements.len().saturating_sub(backdrop_len));
    } else {
        crate::render::glass::frost_alone(
            renderer,
            &crate::render::target::Target::SDR,
            size,
            scale,
            (glazed, canvases),
            optics,
            elements,
        );
    }
}

fn read_region(size: Size<i32, Logical>) -> Option<Region> {
    let width = u32::try_from(size.w).ok().filter(|&w| w > 0)?;
    let height = u32::try_from(size.h).ok().filter(|&h| h > 0)?;
    Some(Region {
        x: 0,
        y: 0,
        width,
        height,
    })
}

#[derive(Clone, Copy)]
enum PictureSubmit {
    Now,
    Batched,
}

// Bounds client-controlled wl_shm pixel copies before CPU allocation (covers
// up to a 4096x4096 RGBA8 buffer).
const MAX_BUFFER_IMAGE_BYTES: usize = 64 * 1024 * 1024;

fn read_shm_rgba(shm: &crate::shm::ShmBuffer, width: u32, height: u32) -> Option<Vec<u8>> {
    const AR24: u32 = u32::from_le_bytes(*b"AR24");
    const XR24: u32 = u32::from_le_bytes(*b"XR24");
    const AB24: u32 = u32::from_le_bytes(*b"AB24");
    const XB24: u32 = u32::from_le_bytes(*b"XB24");
    const AR30: u32 = u32::from_le_bytes(*b"AR30");
    const XR30: u32 = u32::from_le_bytes(*b"XR30");
    const AB30: u32 = u32::from_le_bytes(*b"AB30");
    const XB30: u32 = u32::from_le_bytes(*b"XB30");
    const AB4H: u32 = u32::from_le_bytes(*b"AB4H");
    const XB4H: u32 = u32::from_le_bytes(*b"XB4H");

    let fourcc = shm.fourcc();
    let bpp = match fourcc {
        AR24 | XR24 | AB24 | XB24 | AR30 | XR30 | AB30 | XB30 => 4,
        AB4H | XB4H => 8,
        _ => return None,
    };
    let mut raw = read_shm_packed(shm, width, height, bpp)?;
    match fourcc {
        AR24 => renderer::rgba_to_bgra_in_place(&mut raw, false),
        XR24 => renderer::rgba_to_bgra_in_place(&mut raw, true),
        AB24 => {}
        XB24 => {
            for pixel in raw.as_chunks_mut::<4>().0 {
                pixel[3] = u8::MAX;
            }
        }
        AR30 | XR30 | AB30 | XB30 => {
            let swap_rb = matches!(fourcc, AR30 | XR30);
            let opaque = matches!(fourcc, XR30 | XB30);
            convert_10bit_in_place(&mut raw, swap_rb, opaque);
        }
        AB4H | XB4H => return Some(convert_half_rgba(&raw, fourcc == XB4H)),
        _ => return None,
    }
    Some(raw)
}

fn read_shm_packed(
    shm: &crate::shm::ShmBuffer,
    width: u32,
    height: u32,
    bpp: usize,
) -> Option<Vec<u8>> {
    let row_bytes = usize::try_from(width).ok()?.checked_mul(bpp)?;
    let height = usize::try_from(height).ok()?;
    let stride = shm.stride();
    if stride < row_bytes {
        return None;
    }
    let total = row_bytes.checked_mul(height)?;
    if total > MAX_BUFFER_IMAGE_BYTES {
        return None;
    }
    let mut packed = vec![0_u8; total];
    let mut rows = Vec::with_capacity(height);
    for (line, bytes) in packed.chunks_exact_mut(row_bytes).enumerate() {
        rows.push(Row {
            offset: line.checked_mul(stride)?,
            bytes,
        });
    }
    shm.pixels()
        .read(&mut rows)
        .inspect_err(|error| tracing::debug!("an unreadable buffer: {error}"))
        .ok()?;
    Some(packed)
}

fn convert_10bit_in_place(pixels: &mut [u8], swap_rb: bool, opaque: bool) {
    let scale10 = |value: u32| ((value * 255 + 511) / 1023) as u8;
    for pixel in pixels.as_chunks_mut::<4>().0 {
        let word = u32::from_le_bytes(*pixel);
        let first = scale10(word & 0x3ff);
        let green = scale10((word >> 10) & 0x3ff);
        let third = scale10((word >> 20) & 0x3ff);
        let alpha = if opaque {
            u8::MAX
        } else {
            ((word >> 30) * 85) as u8
        };
        let (red, blue) = if swap_rb {
            (third, first)
        } else {
            (first, third)
        };
        *pixel = [red, green, blue, alpha];
    }
}

fn convert_half_rgba(raw: &[u8], opaque: bool) -> Vec<u8> {
    let mut rgba = Vec::with_capacity(raw.len() / 2);
    for texel in raw.as_chunks::<8>().0 {
        let channel = |at: usize| {
            let value =
                meridian_vulkan::half_to_f32(u16::from_le_bytes([texel[at], texel[at + 1]]));
            if value.is_nan() {
                0
            } else {
                (value.clamp(0.0, 1.0) * 255.0).round() as u8
            }
        };
        let alpha = if opaque { u8::MAX } else { channel(6) };
        rgba.extend_from_slice(&[channel(0), channel(2), channel(4), alpha]);
    }
    rgba
}

fn snapshot_frame_src(snapshot: &Snapshot) -> Option<Rectangle<f64, Buffer>> {
    let area = snapshot.area();
    let frame = snapshot.pose().frame.size;
    let (tex_w, tex_h) = snapshot.texture().size();
    if area.size.w <= 0
        || area.size.h <= 0
        || frame.w <= 0.0
        || frame.h <= 0.0
        || tex_w == 0
        || tex_h == 0
    {
        return None;
    }
    let (tex_w, tex_h) = (f64::from(tex_w), f64::from(tex_h));
    let scale_x = tex_w / f64::from(area.size.w);
    let scale_y = tex_h / f64::from(area.size.h);
    let x = (f64::from(-area.loc.x) * scale_x).clamp(0.0, tex_w);
    let y = (f64::from(-area.loc.y) * scale_y).clamp(0.0, tex_h);
    let w = (frame.w * scale_x).clamp(1.0, (tex_w - x).max(1.0));
    let h = (frame.h * scale_y).clamp(1.0, (tex_h - y).max(1.0));
    Some(Rectangle::new((x, y).into(), (w, h).into()))
}

fn pane_backdrop_color(base: [f32; 4], contrast: Contrast) -> [f32; 4] {
    let base = [base[0], base[1], base[2], 1.0];
    let Some(veil) = contrast.veil() else {
        return base;
    };
    let inv = 1.0 - veil[3];
    [
        (veil[0] + base[0] * inv).clamp(0.0, 1.0),
        (veil[1] + base[1] * inv).clamp(0.0, 1.0),
        (veil[2] + base[2] * inv).clamp(0.0, 1.0),
        1.0,
    ]
}

fn adopted_clip_radii(
    pane_radii: [f64; 4],
    rect: Rectangle<f64, Logical>,
    clip: Option<(Rectangle<f64, Logical>, [f64; 4])>,
) -> [f64; 4] {
    let mut corner_radii = pane_radii.map(|radius| radius.max(0.0));
    let Some((clip_rect, clip_radii)) = clip else {
        return corner_radii;
    };
    let at_left = rect.loc.x <= clip_rect.loc.x + 1.0;
    let at_top = rect.loc.y <= clip_rect.loc.y + 1.0;
    let at_right = rect.loc.x + rect.size.w >= clip_rect.loc.x + clip_rect.size.w - 1.0;
    let at_bottom = rect.loc.y + rect.size.h >= clip_rect.loc.y + clip_rect.size.h - 1.0;
    let edges = [
        at_left && at_top,
        at_right && at_top,
        at_right && at_bottom,
        at_left && at_bottom,
    ];
    for ((dst, &clip_radius), touching) in corner_radii.iter_mut().zip(&clip_radii).zip(edges) {
        if touching {
            *dst = dst.max(clip_radius.max(0.0));
        }
    }
    corner_radii
}

fn pane_backdrop_element(
    pane: &BackdropPane,
    clip: Option<(Rectangle<f64, Logical>, [f64; 4])>,
    frame: Size<f64, Logical>,
    size: Size<i32, Logical>,
    base: [f32; 4],
) -> Option<OutputElement> {
    if frame.w <= 0.0 || frame.h <= 0.0 || size.w <= 0 || size.h <= 0 {
        return None;
    }
    let rect = match clip {
        Some((clip_rect, _)) => pane.rect.intersection(clip_rect)?,
        None => pane.rect,
    };
    let corner_radii = adopted_clip_radii(pane.radii, rect, clip);
    let scale_x = f64::from(size.w) / frame.w;
    let scale_y = f64::from(size.h) / frame.h;
    let mapped = Rectangle::new(
        Point::from((rect.loc.x * scale_x, rect.loc.y * scale_y)),
        Size::from((rect.size.w * scale_x, rect.size.h * scale_y)),
    );
    let radius_scale = scale_x.min(scale_y);
    let radii = Radii {
        top_left: corner_radii[0] * radius_scale,
        top_right: corner_radii[1] * radius_scale,
        bottom_right: corner_radii[2] * radius_scale,
        bottom_left: corner_radii[3] * radius_scale,
    };
    let color = pane_backdrop_color(base, pane.contrast);
    Some(
        RoundedRect::new(scene::Id::new(), mapped, color, radii, pane.opacity)
            .element(Scale::from(1.0)),
    )
}

fn window_output(shell: &Shell, id: WindowId) -> Option<Output> {
    let window = shell.window(id)?;
    let center = crate::window::center(window.frame());
    shell
        .outputs
        .iter()
        .find(|output| output_area(output).to_f64().contains(center))
        .or_else(|| shell.outputs.first())
        .cloned()
}

fn largest_scale(shell: &Shell) -> f64 {
    shell
        .outputs
        .iter()
        .map(Output::current_scale)
        .fold(1.0, f64::max)
}

#[cfg(test)]
mod tests;
