//! Canvases the toolkit draws itself, where the compositor offers no canvas
//! global: an app sandboxed on Meridian, or any app on another compositor.
//! Each surface's tree is kept as the compositor keeps it and drawn by
//! meridian-renderer into buffers of the surface's own, with one GPU
//! device, glyph atlas and set of icons for the connection.

mod buffers;
mod effects;
mod own_canvas;
mod presented;

#[cfg(test)]
use std::num::NonZeroU32;
use std::{
    cell::{Cell, RefCell},
    collections::HashSet,
    io,
    os::fd::OwnedFd,
    rc::{Rc, Weak},
    sync::{
        Arc, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use drm_fourcc::DrmFourcc;
use meridian_canvas::FontId;
#[cfg(test)]
use meridian_canvas::{Edit, Group, NodeData, NodeId, Rect, Rectangle as Filled};
use meridian_renderer::{
    canvas::model::{Image, Pace, Resources},
    face::Face,
    geometry::{Buffer, Rectangle},
    gpu,
    icon::Icons,
    raster::Rasterizer,
    scene,
    text::{Glyphs, Hinting},
};
#[cfg(test)]
use meridian_renderer::{
    canvas::{self, Painting, Spot, model::Model},
    geometry::{Point, Scale, Size, Transform},
    target::Target,
};
use meridian_text::FontData;
use meridian_vulkan::{Encoding, Matrix, Plane, Region, Renderer, Texture, VulkanError, vk};
use wayland_client::{
    Connection, Dispatch, Proxy, QueueHandle,
    protocol::{wl_compositor::WlCompositor, wl_shm::WlShm, wl_surface::WlSurface},
};
use wayland_protocols::ext::background_effect::v1::client::{
    ext_background_effect_manager_v1::{self, ExtBackgroundEffectManagerV1},
    ext_background_effect_surface_v1::ExtBackgroundEffectSurfaceV1,
};
use wayland_protocols::wp::{
    fractional_scale::v1::client::{
        wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1,
        wp_fractional_scale_v1::{self, WpFractionalScaleV1},
    },
    linux_dmabuf::zv1::client::zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1,
    linux_drm_syncobj::v1::client::wp_linux_drm_syncobj_manager_v1::WpLinuxDrmSyncobjManagerV1,
    presentation_time::client::wp_presentation::WpPresentation,
    viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter},
};

pub(crate) use self::own_canvas::OwnCanvas;
use self::{
    effects::FrostState,
    own_canvas::{Bounds, CanvasBuffer, Memory, framed},
};
use crate::{
    display::Heard,
    image::Dmabuf,
    surface::{Seen, Shared as Told},
    syncobj,
};

const CLEAR: [f32; 4] = [0.0; 4];

const MAX_BUFFERS: usize = 3;
// Keeps one 4 MiB shared GPU block warm while canvases live so glyphs, icons,
// and small internal textures avoid main-thread `vkAllocateMemory` stalls.
const OWN_WARM_HEAP_BYTES: u64 = 4 << 20;
/// Caps how long an `OwnDrawing` canvas waits for first-frame icons before
/// attaching its initial buffer so slow storage never stalls window mapping.
const FIRST_FRAME_ICON_HOLD: Duration = Duration::from_millis(150);
/// Short idle tick while `OwnDrawing` waits for in-flight GPU work or queued
/// `Released` dmabufs to complete after active rendering stops.
const IDLE_CLEANUP_POLL: Duration = Duration::from_millis(50);

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Look {
    pub(crate) hinting: Hinting,
    pub(crate) icon_theme: String,
    pub(crate) accent: u32,
    pub(crate) pace: Pace,
    pub(crate) glass: [f32; 4],
    pub(crate) clarity: f32,
    pub(crate) corner_scale: f32,
    pub(crate) simple_corners: bool,
    pub(crate) dark: bool,
}

impl Look {
    pub(crate) fn of(
        rendering: &meridian_style::Rendering,
        glass: [f32; 4],
        choices: &meridian_style::Choices,
    ) -> Self {
        let icon_theme = if rendering.icon_theme.is_empty() {
            Self::default().icon_theme
        } else {
            rendering.icon_theme.clone()
        };
        let clarity = if choices.app && choices.glass_apps {
            choices.glass_apps_clarity
        } else {
            choices.glass_clarity
        };
        Self {
            hinting: Hinting::parse(&rendering.hinting),
            icon_theme,
            accent: choices.accent,
            pace: Pace {
                // Animations off are there at once.
                speed: if rendering.animations {
                    rendering.speed
                } else {
                    f64::INFINITY
                },
                reduced: rendering.reduced_motion,
                style: rendering.motion_style,
            },
            glass: [glass[0], glass[1], glass[2], 1.0],
            clarity,
            corner_scale: choices.corner_scale,
            simple_corners: choices.simple_corners,
            dark: choices.scheme == meridian_style::Scheme::Dark,
        }
    }
}

impl Default for Look {
    fn default() -> Self {
        let defaults = meridian_style::Choices::default();
        Self {
            hinting: Hinting::default(),
            icon_theme: String::from("hicolor"),
            accent: defaults.accent,
            pace: Pace::default(),
            glass: [1.0; 4],
            clarity: defaults.glass_clarity,
            corner_scale: defaults.corner_scale,
            simple_corners: defaults.simple_corners,
            dark: defaults.scheme == meridian_style::Scheme::Dark,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Frame {
    pub(crate) room: u32,
    pub(crate) radius: f32,
    pub(crate) active: bool,
    pub(crate) dark: bool,
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum DrawError {
    #[error(transparent)]
    Gpu(#[from] VulkanError),
    #[error("no memory to draw into: {0}")]
    Memory(#[from] io::Error),
    #[error("the compositor has no wl_shm")]
    NoShm,
    #[error("{0}x{1} at {2}/120 is too large")]
    TooLarge(u32, u32, u32),
}

pub(crate) struct Bound {
    pub(crate) compositor: WlCompositor,
    pub(crate) shm: Option<WlShm>,
    pub(crate) dmabuf: Option<ZwpLinuxDmabufV1>,
    pub(crate) fractional: Option<WpFractionalScaleManagerV1>,
    pub(crate) viewporter: Option<WpViewporter>,
    pub(crate) effects: Option<(ExtBackgroundEffectManagerV1, Arc<AtomicBool>)>,
    pub(crate) syncobj: Option<WpLinuxDrmSyncobjManagerV1>,
    pub(crate) presentation: Option<(WpPresentation, presented::Clock)>,
}

pub(crate) struct OwnDrawing {
    renderer: RefCell<Renderer>,
    resources: RefCell<Resources>,
    glyphs: Glyphs,
    icons: Icons,
    raster: RefCell<Rasterizer>,
    look: RefCell<Look>,
    look_initialized: Cell<bool>,
    corner_motion: Cell<meridian_motion::Animated>,
    bound: Bound,
    shareable: RefCell<Vec<u64>>,
    sampled_dmabuf_formats: Arc<HashSet<(u32, u64)>>,
    /// Explicit sync of the dmabufs, where the compositor and the kernel
    /// have it; their fences otherwise.
    explicit: RefCell<Option<syncobj::Explicit>>,
    handle: QueueHandle<Heard>,
    canvases: RefCell<Vec<Weak<OwnCanvas>>>,
    icon_wake: RefCell<Option<async_channel::Sender<()>>>,
    idle_self: RefCell<Weak<Self>>,
    idle_timer: RefCell<Option<meridian_loop::Source>>,
    idle_at: Cell<Option<Instant>>,
}

fn clip_damage_regions(
    damage: &[crate::image::DamageRect],
    (width, height): (u32, u32),
) -> Vec<Region> {
    let max_x = i64::from(width);
    let max_y = i64::from(height);
    damage
        .iter()
        .filter_map(|rect| {
            if rect.width <= 0 || rect.height <= 0 {
                return None;
            }
            let x0 = i64::from(rect.x).clamp(0, max_x);
            let y0 = i64::from(rect.y).clamp(0, max_y);
            let x1 = (i64::from(rect.x) + i64::from(rect.width)).clamp(0, max_x);
            let y1 = (i64::from(rect.y) + i64::from(rect.height)).clamp(0, max_y);
            let w = u32::try_from(x1 - x0).ok()?;
            let h = u32::try_from(y1 - y0).ok()?;
            (w > 0 && h > 0).then(|| Region {
                x: u32::try_from(x0).unwrap_or(0),
                y: u32::try_from(y0).unwrap_or(0),
                width: w,
                height: h,
            })
        })
        .collect()
}

impl OwnDrawing {
    /// Opens the GPU of DRM node `node`, the one the compositor draws
    /// with, or the software device without it, drawing canvases into
    /// dmabufs in those of the modifiers `offered` the GPU draws into.
    ///
    /// # Errors
    /// When there is no Vulkan device the renderer can draw with.
    pub(crate) fn open(
        node: Option<u64>,
        bound: Bound,
        offered: &[u64],
        handle: QueueHandle<Heard>,
    ) -> Result<Self, VulkanError> {
        let mut renderer = gpu::open(node, false)?;
        let trace = tracing::enabled!(tracing::Level::TRACE);
        renderer.time_gpu(trace);
        renderer.time_passes(trace);
        let _ = renderer.warm_shared_block(OWN_WARM_HEAP_BYTES);
        let drawn: Vec<u64> = renderer
            .dmabuf_formats(vk::ImageUsageFlags::COLOR_ATTACHMENT)
            .into_iter()
            .filter(|format| format.fourcc == DrmFourcc::Argb8888 as u32)
            .map(|format| format.modifier)
            .collect();
        let sampled_dmabuf_formats: Arc<HashSet<(u32, u64)>> = Arc::new(
            renderer
                .dmabuf_formats(vk::ImageUsageFlags::SAMPLED)
                .into_iter()
                .map(|format| (format.fourcc, format.modifier))
                .collect(),
        );
        let shareable = if bound.dmabuf.is_some() {
            offered
                .iter()
                .copied()
                .filter(|modifier| drawn.contains(modifier))
                .collect()
        } else {
            Vec::new()
        };
        let explicit = bound
            .syncobj
            .clone()
            .zip(renderer.device().render_node)
            .filter(|_| !shareable.is_empty())
            .and_then(|(manager, node)| {
                syncobj::Explicit::new(manager, node, &handle)
                    .inspect_err(|error| {
                        tracing::warn!("dmabufs are synced by their fences: {error}");
                    })
                    .ok()
            });
        Ok(Self {
            renderer: RefCell::new(renderer),
            resources: RefCell::default(),
            glyphs: Glyphs::default(),
            icons: Icons::default(),
            raster: RefCell::default(),
            look: RefCell::default(),
            look_initialized: Cell::new(false),
            corner_motion: Cell::new(meridian_motion::Animated::at(f64::from(
                Look::default().corner_scale,
            ))),
            bound,
            shareable: RefCell::new(shareable),
            sampled_dmabuf_formats,
            explicit: RefCell::new(explicit),
            handle,
            canvases: RefCell::default(),
            icon_wake: RefCell::default(),
            idle_self: RefCell::default(),
            idle_timer: RefCell::default(),
            idle_at: Cell::new(None),
        })
    }

    pub(crate) fn enable_idle_cleanup(self: &Rc<Self>) {
        self.idle_self.replace(Rc::downgrade(self));
        self.arm_idle_cleanup(Instant::now());
    }

    pub(crate) fn blurs_behind_window(&self) -> bool {
        self.bound
            .effects
            .as_ref()
            .is_some_and(|(_, blurs)| blurs.load(Ordering::Relaxed))
    }

    pub(crate) fn idle_cleanup_at(&self, now: Instant) -> Option<Instant> {
        let (poll, spares) = {
            let renderer = self.renderer.borrow();
            let poll =
                (renderer.running() || renderer.has_released()).then_some(now + IDLE_CLEANUP_POLL);
            (poll, renderer.spares_until())
        };
        let canvas_due = self
            .canvases
            .borrow()
            .iter()
            .filter_map(Weak::upgrade)
            .flat_map(|canvas| {
                [
                    canvas.model.borrow().pictures_until(),
                    canvas.framing.borrow().model.pictures_until(),
                    canvas.frosted.borrow().spare_until(),
                    canvas.idle_oversized_drop_at(),
                    canvas
                        .has_stale_oversized_buffer()
                        .then_some(now + IDLE_CLEANUP_POLL),
                ]
            })
            .flatten()
            .min();
        [poll, spares, canvas_due].into_iter().flatten().min()
    }

    pub(crate) fn run_idle_cleanup(&self, now: Instant) -> Option<Instant> {
        let canvases: Vec<_> = {
            let mut list = self.canvases.borrow_mut();
            list.retain(|canvas| canvas.strong_count() > 0);
            list.iter().filter_map(Weak::upgrade).collect()
        };
        for canvas in &canvases {
            canvas.model.borrow_mut().let_go_of_pictures(now);
            canvas.framing.borrow_mut().model.let_go_of_pictures(now);
            canvas.frosted.borrow_mut().let_go_of_spare(now);
            canvas.drop_idle_oversized_buffers(now);
        }
        {
            let mut renderer = self.renderer.borrow_mut();
            if canvases.is_empty() {
                let _ = renderer.warm_shared_block(0);
            }
            renderer.flush_idle();
            renderer.let_go_of_spares(now);
        }
        self.idle_cleanup_at(now)
    }

    pub(crate) fn arm_idle_cleanup(&self, now: Instant) {
        if self.idle_self.borrow().strong_count() == 0 {
            return;
        }
        self.arm_idle_cleanup_at(now, self.idle_cleanup_at(now));
    }

    fn arm_idle_cleanup_at(&self, now: Instant, target: Option<Instant>) {
        let Some(owner) = self.idle_self.borrow().upgrade() else {
            return;
        };
        let Some(target) = target else {
            self.idle_at.set(None);
            self.idle_timer.replace(None);
            return;
        };
        if self.idle_at.get().is_some_and(|armed| armed <= target) {
            return;
        }
        let wait = target.saturating_duration_since(now);
        let wait = Duration::from_millis(
            u64::try_from(wait.as_micros().div_ceil(1000)).unwrap_or(u64::MAX),
        );
        let weak = Rc::downgrade(&owner);
        let source = meridian_loop::after(wait, move || {
            let Some(drawing) = weak.upgrade() else {
                return;
            };
            drawing.idle_at.set(None);
            drawing.idle_timer.replace(None);
            let now = Instant::now();
            let next = drawing.run_idle_cleanup(now);
            drawing.arm_idle_cleanup_at(now, next);
        });
        self.idle_at.set(Some(target));
        self.idle_timer.replace(Some(source));
    }

    pub(crate) fn wake_on_icons(&self, wake: impl Fn() + 'static) {
        let (sender, receiver) = async_channel::bounded(1);
        self.icon_wake.replace(Some(sender.clone()));
        self.icons.wake_with(Arc::new(move || {
            // One wake on its way covers every icon drawn before it is taken.
            let _ = sender.try_send(());
        }));
        meridian_loop::spawn(async move {
            while receiver.recv().await.is_ok() {
                wake();
            }
        });
    }

    pub(crate) fn take_up_icons(&self) -> bool {
        let before = self.icons.changes();
        {
            let mut renderer = self.renderer.borrow_mut();
            self.icons
                .take_up(&mut renderer, &mut self.raster.borrow_mut());
        }
        let now = Instant::now();
        self.arm_idle_cleanup(now);
        let expired = self.has_expired_first_frame_hold(now);
        if self.icons.changes() != before || expired {
            self.all_due();
            return true;
        }
        false
    }

    fn has_expired_first_frame_hold(&self, now: Instant) -> bool {
        self.canvases
            .borrow()
            .iter()
            .filter_map(Weak::upgrade)
            .any(|canvas| canvas.first_frame_hold_expired(now))
    }

    pub(crate) fn set_look(&self, look: Look) -> bool {
        let initialized = self.look_initialized.replace(true);
        let prev = self.look.borrow().clone();
        if prev == look {
            return false;
        }
        let same_corners = prev.simple_corners == look.simple_corners;
        let dark_changed = prev.dark != look.dark;
        let pace = look.pace;
        let now = Instant::now();
        if prev.corner_scale.to_bits() != look.corner_scale.to_bits() {
            let spatial = if pace.reduced {
                f64::INFINITY
            } else {
                pace.speed
            };
            let next = if initialized && spatial.is_finite() {
                let spring = meridian_motion::Spring::QUICK
                    .for_style(pace.style)
                    .critically_damped()
                    .at_speed(spatial);
                self.corner_motion
                    .get()
                    .toward(f64::from(look.corner_scale), spring, now)
            } else {
                meridian_motion::Animated::at(f64::from(look.corner_scale))
            };
            self.corner_motion.set(next);
        }
        let dark = look.dark;
        self.look.replace(look);
        for canvas in self.canvases.borrow().iter().filter_map(Weak::upgrade) {
            canvas.model.borrow_mut().set_pace(pace, now);
            if !same_corners {
                canvas.drawn.set(None);
            }
            if dark_changed && let Some(mut frame) = canvas.frame.get() {
                frame.dark = dark;
                canvas.frame.set(Some(frame));
            }
            canvas.due.set(true);
        }
        true
    }

    pub(crate) fn animated_corner_scale(&self, now: Instant) -> f32 {
        (self.corner_motion.get().value(now) as f32).max(0.0)
    }

    pub(crate) fn corner_animating(&self, now: Instant) -> bool {
        !self.corner_motion.get().done(now)
    }

    pub(crate) fn all_due(&self) {
        for canvas in self.canvases.borrow().iter().filter_map(Weak::upgrade) {
            canvas.due.set(true);
        }
    }

    pub(crate) fn mark_due(&self, surface: Option<&wayland_client::backend::ObjectId>) {
        if let Some(id) = surface {
            let mut matched = false;
            for canvas in self.canvases.borrow().iter().filter_map(Weak::upgrade) {
                if canvas.surface.id() == *id {
                    canvas.due.set(true);
                    matched = true;
                }
            }
            if matched {
                return;
            }
        }
        self.all_due();
    }

    pub(crate) fn font(&self, id: FontId, font: &FontData, coords: &[i16]) -> bool {
        let face = Face::of(font, coords).map(Arc::new);
        if face.is_none() {
            tracing::warn!("font data has no face {}", font.index);
        }
        let read = face.is_some();
        let mut resources = self.resources.borrow_mut();
        match face {
            Some(face) => resources.set_font(id.0, face),
            None => resources.unreadable_font(id.0),
        }
        read
    }

    pub(crate) fn image(
        &self,
        id: u32,
        (width, height): (u32, u32),
        stride: u32,
        pixels: &[u8],
    ) -> Result<(), VulkanError> {
        let texture = self.renderer.borrow_mut().import_memory(
            pixels,
            DrmFourcc::Argb8888 as u32,
            (width, height),
            stride as usize,
            false,
        )?;
        self.resources.borrow_mut().set_image(
            id,
            Image {
                texture,
                held: None,
                content: None,
            },
        );
        self.arm_idle_cleanup(Instant::now());
        Ok(())
    }

    pub(crate) fn image_of_dmabuf(&self, id: u32, dmabuf: Dmabuf<'_>) -> Result<(), VulkanError> {
        let texture = self.import_dmabuf_texture(dmabuf)?;
        self.resources.borrow_mut().set_image(
            id,
            Image {
                texture,
                held: None,
                content: None,
            },
        );
        self.arm_idle_cleanup(Instant::now());
        Ok(())
    }

    pub(crate) fn let_go_of_image(&self, id: u32) {
        self.resources.borrow_mut().remove_image(id);
        self.arm_idle_cleanup(Instant::now());
    }

    pub(crate) fn device(&self) -> Arc<meridian_vulkan::Device> {
        Arc::clone(self.renderer.borrow().device())
    }

    #[cfg(any(test, feature = "video"))]
    pub(crate) fn render_node(&self) -> Option<u64> {
        self.renderer.borrow().device().render_node
    }

    pub(crate) fn sampled_dmabuf_formats(&self) -> Arc<HashSet<(u32, u64)>> {
        Arc::clone(&self.sampled_dmabuf_formats)
    }

    pub(crate) fn supports_sampled_dmabuf(&self, fourcc: u32, modifier: u64) -> bool {
        self.sampled_dmabuf_formats.contains(&(fourcc, modifier))
    }

    pub(crate) fn wait_on_canvas(
        &self,
        surface: Option<&wayland_client::backend::ObjectId>,
        sync_file: OwnedFd,
    ) {
        let canvases: Vec<_> = self
            .canvases
            .borrow()
            .iter()
            .filter_map(Weak::upgrade)
            .collect();
        if let Some(id) = surface {
            if let Some(canvas) = canvases.iter().find(|c| c.surface.id() == *id) {
                canvas.pending_waits.borrow_mut().push(sync_file);
            }
        } else if canvases.len() == 1 {
            canvases[0].pending_waits.borrow_mut().push(sync_file);
        }
    }

    pub(crate) fn create_image_slot(&self, id: u32) {
        self.resources.borrow_mut().create_image_slot(id);
    }

    pub(crate) fn import_dmabuf_texture(&self, dmabuf: Dmabuf<'_>) -> Result<Texture, VulkanError> {
        let planes: Vec<Plane<'_>> = dmabuf
            .planes
            .iter()
            .map(|plane| Plane {
                fd: plane.fd,
                offset: plane.offset,
                stride: plane.stride,
            })
            .collect();
        let matrix = match dmabuf.encoding.matrix {
            crate::image::YuvMatrix::Bt709 => Matrix::Bt709,
            crate::image::YuvMatrix::Bt601 => Matrix::Bt601,
            crate::image::YuvMatrix::Bt2020 => Matrix::Bt2020,
        };
        let encoding = Encoding {
            matrix,
            full_range: dmabuf.encoding.full_range,
        };
        self.renderer.borrow_mut().import_dmabuf(
            &meridian_vulkan::Dmabuf {
                width: dmabuf.width,
                height: dmabuf.height,
                fourcc: dmabuf.fourcc,
                modifier: dmabuf.modifier,
                planes: &planes,
                encoding,
            },
            false,
            false,
        )
    }

    /// # Safety
    /// Whenever the returned `Texture` is used in GPU operations, `image` and
    /// `view` must be valid Vulkan handles created on this drawing context's
    /// device matching `format` and `size`, `image` must be in `layout` when
    /// sampled, and `owner` must keep both handles and their backing memory
    /// alive until all GPU work referencing the `Texture` completes.
    #[expect(
        clippy::too_many_arguments,
        reason = "external Vulkan image import takes raw handles and metadata"
    )]
    #[expect(unsafe_code, reason = "forwards caller-validated raw Vulkan handles")]
    pub(crate) unsafe fn import_external_image(
        &self,
        image: vk::Image,
        view: vk::ImageView,
        format: meridian_vulkan::Format,
        size: (u32, u32),
        layout: vk::ImageLayout,
        y_inverted: bool,
        owner: Arc<dyn std::any::Any + Send + Sync>,
    ) -> Texture {
        // SAFETY: caller upholds `Renderer::import_external_image`'s contract.
        unsafe {
            self.renderer
                .borrow()
                .import_external_image(image, view, format, size, layout, y_inverted, owner)
        }
    }

    pub(crate) fn update_slot_texture(
        &self,
        slot: u32,
        texture: Texture,
        held: Option<scene::Held>,
        damage: Vec<Rectangle<i32, Buffer>>,
    ) {
        self.resources
            .borrow_mut()
            .update_slot_texture(slot, texture, held, damage);
        self.arm_idle_cleanup(Instant::now());
    }

    pub(crate) fn upload_slot_pixels(
        &self,
        slot: u32,
        (width, height): (u32, u32),
        stride: u32,
        pixels: &[u8],
        damage: &[crate::image::DamageRect],
    ) -> Result<(), VulkanError> {
        let existing = self
            .resources
            .borrow()
            .image(meridian_canvas::ImageId(slot))
            .filter(|img| img.texture.size() == (width, height) && !img.texture.is_shared())
            .map(|img| img.texture.clone());
        if let Some(texture) = existing
            && !damage.is_empty()
        {
            let regions = clip_damage_regions(damage, (width, height));
            if regions.is_empty() {
                return Ok(());
            }
            self.renderer
                .borrow_mut()
                .upload(&texture, pixels, stride as usize, &regions)?;
            let buf_damage = regions
                .iter()
                .filter_map(|r| {
                    let x = i32::try_from(r.x).ok()?;
                    let y = i32::try_from(r.y).ok()?;
                    let w = i32::try_from(r.width).ok()?;
                    let h = i32::try_from(r.height).ok()?;
                    Some(Rectangle::<i32, Buffer>::new((x, y).into(), (w, h).into()))
                })
                .collect();
            self.resources
                .borrow_mut()
                .update_slot_texture(slot, texture, None, buf_damage);
            self.arm_idle_cleanup(Instant::now());
            return Ok(());
        }
        let texture = self.renderer.borrow_mut().import_memory(
            pixels,
            DrmFourcc::Argb8888 as u32,
            (width, height),
            stride as usize,
            false,
        )?;
        self.resources
            .borrow_mut()
            .update_slot_texture(slot, texture, None, Vec::new());
        self.arm_idle_cleanup(Instant::now());
        Ok(())
    }

    pub(crate) fn canvas(
        self: &Rc<Self>,
        surface: &WlSurface,
        told: Told,
        shown: bool,
    ) -> Rc<OwnCanvas> {
        let viewport = shown
            .then_some(self.bound.viewporter.as_ref())
            .flatten()
            .map(|viewporter| viewporter.get_viewport(surface, &self.handle, ()));
        let fractional = viewport
            .as_ref()
            .and_then(|_| self.bound.fractional.as_ref())
            .map(|fractional| {
                fractional.get_fractional_scale(surface, &self.handle, Arc::clone(&told))
            });
        let canvas = Rc::new(OwnCanvas {
            drawing: Rc::clone(self),
            surface: surface.clone(),
            fractional,
            viewport,
            viewport_dest: Cell::new(None),
            viewport_source: Cell::new(None),
            buffer_scale: Cell::new(1),
            told,
            shown,
            model: RefCell::default(),
            tracker: RefCell::default(),
            target: RefCell::default(),
            drawn: Cell::new(None),
            resizing: Cell::new(false),
            oversized_since: Cell::new(None),
            history: RefCell::default(),
            buffers: RefCell::default(),
            framed: Seen::new(),
            due: Cell::new(false),
            presented: Arc::default(),
            aiming: Cell::new(None),
            attached: Cell::new(false),
            frame: Cell::new(None),
            framing: RefCell::default(),
            rim_id: scene::Id::new(),
            effect: RefCell::default(),
            blurred: RefCell::default(),
            synced: RefCell::default(),
            bases: RefCell::default(),
            frosted: RefCell::new(FrostState::default()),
            pending_waits: RefCell::default(),
            first_frame_hold: Cell::new(None),
            hold_timer: RefCell::default(),
        });
        let mut canvases = self.canvases.borrow_mut();
        canvases.retain(|canvas| canvas.strong_count() > 0);
        canvases.push(Rc::downgrade(&canvas));
        canvas
    }

    /// Draws again each canvas that is due and was shown since it was last
    /// drawn, or is animating: whether animations came to rest, which its
    /// surface's view hears of.
    pub(crate) fn redraw(&self, now: Instant) -> bool {
        let canvases: Vec<_> = self
            .canvases
            .borrow()
            .iter()
            .filter_map(Weak::upgrade)
            .collect();
        let mut settled = false;
        for canvas in canvases {
            settled |= canvas.redraw(now);
        }
        settled
    }

    pub(crate) fn rests_at(&self) -> Option<Instant> {
        self.canvases
            .borrow()
            .iter()
            .filter_map(Weak::upgrade)
            .filter(|canvas| canvas.shown)
            .flat_map(|canvas| {
                let suspended_settle = canvas
                    .told()
                    .suspended()
                    .then(|| canvas.model.borrow().settles_at())
                    .flatten();
                [suspended_settle, canvas.shrink_redraw_at()]
            })
            .flatten()
            .min()
    }

    fn prepare(&self, renderer: &mut Renderer) {
        renderer.cleanup();
        if tracing::enabled!(tracing::Level::TRACE) {
            trace_gpu_time(renderer);
        }
        let look = self.look.borrow();
        renderer.simple_corners = look.simple_corners;
        self.glyphs.prepare(look.hinting);
        self.icons.set_accent(look.accent);
        self.icons.prepare(&look.icon_theme);
        self.icons.take_up(renderer, &mut self.raster.borrow_mut());
    }
}

/// What the GPU took over the draws that ended since the last, and over
/// each of their passes.
fn trace_gpu_time(renderer: &mut Renderer) {
    let took = renderer.take_gpu_time().filter(|took| !took.is_zero());
    let passes = renderer.take_gpu_passes();
    let Some(took) = took else {
        return;
    };
    let passes = passes
        .iter()
        .map(|(pass, took)| {
            format!(
                "{}:{}x{}:{:.2}",
                pass.what,
                pass.size.0,
                pass.size.1,
                took.as_secs_f64() * 1000.0
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    tracing::trace!(took_ms = took.as_secs_f64() * 1000.0, passes, "gpu");
}

impl Dispatch<WpFractionalScaleV1, Told> for Heard {
    fn event(
        _: &mut Self,
        _: &WpFractionalScaleV1,
        event: wp_fractional_scale_v1::Event,
        told: &Told,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wp_fractional_scale_v1::Event::PreferredScale { scale } = event {
            told.lock()
                .unwrap_or_else(PoisonError::into_inner)
                .fractional_scale = Some(scale);
        }
    }
}

wayland_client::delegate_noop!(Heard: ignore WpFractionalScaleManagerV1);
wayland_client::delegate_noop!(Heard: ignore WpViewporter);
wayland_client::delegate_noop!(Heard: ignore WpViewport);

impl Dispatch<ExtBackgroundEffectManagerV1, Arc<AtomicBool>> for Heard {
    fn event(
        heard: &mut Self,
        _: &ExtBackgroundEffectManagerV1,
        event: ext_background_effect_manager_v1::Event,
        blurs: &Arc<AtomicBool>,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let ext_background_effect_manager_v1::Event::Capabilities { flags } = event {
            let blur = flags.into_result().is_ok_and(|flags| {
                flags.contains(ext_background_effect_manager_v1::Capability::Blur)
            });
            blurs.store(blur, Ordering::Relaxed);
            heard.changed = true;
        }
    }
}

wayland_client::delegate_noop!(Heard: ignore ExtBackgroundEffectSurfaceV1);

#[cfg(test)]
mod tests;
