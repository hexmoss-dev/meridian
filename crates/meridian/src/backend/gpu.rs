//! The GPU every output is drawn with, and what it draws besides them:
//! pictures of windows and the pixels of client buffers.

use std::{
    borrow::Cow,
    cell::{Cell, RefCell},
    collections::{HashMap, VecDeque},
    fs::{File, OpenOptions},
    os::fd::BorrowedFd,
    rc::Rc,
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
    time::{Duration, Instant},
};

use anyhow::{Context, anyhow};
use gbm::BufferObjectFlags;
use meridian_kms::drm::node::DrmNode;
use meridian_kms::{Format, MOD_LINEAR, drm::buffer::DrmFourcc};
use meridian_vulkan::{DmabufFormat, Ended, Renderer, Texture, VulkanError, vk};
use wayland_server::protocol::{wl_buffer::WlBuffer, wl_surface::WlSurface};

use crate::{
    capture::write_into,
    control::Image,
    dmabuf::{Dmabuf, Feedback, WeakDmabuf, dmabuf_of},
    geometry::{Logical, Physical, Point, Rectangle, Scale, Size, Transform},
    outputs::Output,
    picking::{Pick, pixel_under},
    render::{
        self, Assets, OutputElement, Painted,
        glass::{self, Panes, Pictured},
        loupe,
        snapshot::{self, Snapshot},
        target::Target,
    },
    renderer,
    scene::{self, Tracker},
    shell::output_area,
    state::Shell,
    window::{Window, WindowId},
    workspaces::WorkspaceId,
};

/// How long an unused HDR output's SDR capture glass cache stays alive.
const SDR_CAPTURE_PANES_IDLE: Duration = Duration::from_secs(30);
/// Idle quiet period before draining deferred released dmabufs at once,
/// keeping 1-per-frame msm `put_pages` pacing intact during active frames.
const IDLE_DRAIN_AFTER: Duration = Duration::from_millis(50);

pub struct Gpu {
    pub renderer: Renderer,
    node: Option<DrmNode>,
    allocator: Option<gbm::Device<File>>,
    pub assets: Assets,
    targets: HashMap<WeakDmabuf, Texture>,
    /// Persistent SDR glass pane caches for HDR screencasts and color picking,
    /// keyed by output name so glass backdrops are not recreated every frame.
    sdr_capture_panes: HashMap<String, (Panes, Instant)>,
    last_frame: Option<Instant>,
    #[cfg(test)]
    _test_lock: crate::renderer::TestVulkanGuard,
}

/// A picture of an output waiting for its next frame.
pub struct Capture {
    /// Whether the cursor is drawn into it.
    pub cursor: bool,
    /// Read back for Meridian's own use, as the display shows it: upright
    /// however the output is turned, and with nothing black that captures
    /// for clients show black.
    pub as_shown: bool,
    pub into: CaptureInto,
}

pub enum CaptureInto {
    /// This region of the output, in its pixels as the capture has them
    /// turned, read back into memory and handed to `done`, or why there is
    /// none.
    Memory {
        region: Rectangle<i32, Physical>,
        done: Box<dyn FnOnce(Result<Image, &'static str>)>,
    },
    /// The whole output, drawn into a client's buffer.
    Buffer(BufferCopy),
    /// The whole output upright, drawn into a texture of its own handed to
    /// `done`, or why there is none.
    Texture(Box<dyn FnOnce(Result<Texture, &'static str>)>),
}

impl Capture {
    /// Tells whoever waits for the picture why there is none.
    pub fn fail(self, why: &'static str) {
        match self.into {
            CaptureInto::Memory { done, .. } => done(Err(why)),
            CaptureInto::Buffer(copy) => (copy.done)(Err(why)),
            CaptureInto::Texture(done) => done(Err(why)),
        }
    }
}

/// A client's buffer drawn into on the GPU, and what the client was handed
/// before, to tell what changed since.
pub struct BufferCopy {
    pub buffer: WlBuffer,
    pub seen: Rc<Seen>,
    pub done: CopyDone,
}

/// Texture-free fingerprint of a cursor element so outputs and window captures
/// detect cursor position or image changes without holding GPU textures.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CursorPart {
    id: scene::Id,
    geometry: Rectangle<i32, Physical>,
    content: Option<u64>,
    alpha: u32,
    clip: Option<Rectangle<i32, Physical>>,
}

pub(crate) fn cursor_parts(elements: &[OutputElement]) -> Vec<CursorPart> {
    elements
        .iter()
        .map(|element| CursorPart {
            id: element.id,
            geometry: element.geometry,
            content: element.content_count(),
            alpha: element.alpha.to_bits(),
            clip: element.clip,
        })
        .collect()
}

/// What a client capturing something was handed so far, and how its
/// buffers show it: what is drawn `size` large in its pixels, turned by
/// `transform` into the buffer.
#[derive(Debug)]
pub struct Seen {
    pub tracker: RefCell<Tracker<Texture>>,
    pub size: Size<i32, Physical>,
    pub transform: Transform,
    /// The output's frame it was last handed, by number.
    pub frame: Cell<Option<u64>>,
    /// The output's cursor serial when this capture last drew with the cursor.
    pub cursor_serial: Cell<Option<u64>>,
}

impl Seen {
    pub fn new(size: Size<i32, Physical>, transform: Transform) -> Self {
        Self {
            tracker: RefCell::new(Tracker::default()),
            size,
            transform,
            frame: Cell::new(None),
            cursor_serial: Cell::new(None),
        }
    }
}

/// The frames a capture can fall behind by and still be told only what
/// changed since.
const KEPT_FRAMES: usize = 8;

/// What an output showed frame after frame, so that captures are handed
/// the frame it drew without redrawing it.
#[derive(Debug, Default)]
pub struct Frames {
    newest: Option<u64>,
    drawn: Option<DrawnFrame>,
    changes: VecDeque<(u64, Changed)>,
    view: Option<[u64; 3]>,
    cursor: Vec<CursorPart>,
    cursor_serial: u64,
}

type Changed = Option<Vec<Rectangle<i32, Physical>>>;

#[derive(Debug)]
struct DrawnFrame {
    number: u64,
    image: Texture,
    shown: Instant,
    cursor: Option<bool>,
    cursor_serial: u64,
    transform: Transform,
}

impl Frames {
    /// A number no frame of any output had.
    pub fn number() -> u64 {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        NEXT.fetch_add(1, Ordering::Relaxed)
    }

    /// The output's current cursor serial, bumped whenever cursor position
    /// or image changes.
    pub fn cursor_serial(&self) -> u64 {
        self.cursor_serial
    }

    /// Records the cursor elements painted for this frame; returns `true` when
    /// the cursor position, image, or visibility changed.
    pub fn note_cursor(&mut self, painted: &Painted) -> bool {
        static NEXT_CURSOR: AtomicU64 = AtomicU64::new(1);
        let start = painted.cursor.start.min(painted.elements.len());
        let end = painted.cursor.end.min(painted.elements.len());
        let parts = cursor_parts(&painted.elements[start..end]);
        if self.cursor == parts {
            return false;
        }
        self.cursor = parts;
        self.cursor_serial = NEXT_CURSOR.fetch_add(1, Ordering::Relaxed);
        true
    }

    /// Takes in a frame drawn whole into `image`, to be shown at `shown`,
    /// turned by `transform`, that changed `changed` of the output, or all
    /// of it.
    pub fn drawn(
        &mut self,
        image: &Texture,
        shown: Instant,
        changed: Option<&[Rectangle<i32, Physical>]>,
        cursor: Option<bool>,
        transform: Transform,
    ) {
        let number = self.shown(changed);
        let cursor_serial = self.cursor_serial;
        self.drawn = image.drawable_from().then(|| DrawnFrame {
            number,
            image: image.clone(),
            shown,
            cursor,
            cursor_serial,
            transform,
        });
    }

    /// Takes in a frame not drawn whole into one of the output's images,
    /// as a client's buffer shown as it is, changing `changed` or all of
    /// the output; the number it was given.
    pub fn shown(&mut self, changed: Option<&[Rectangle<i32, Physical>]>) -> u64 {
        let number = Self::number();
        self.newest = Some(number);
        self.drawn = None;
        self.changes
            .push_front((number, changed.map(<[_]>::to_vec)));
        self.changes.truncate(KEPT_FRAMES);
        number
    }

    /// The number of the frame it shows.
    pub fn newest(&self) -> Option<u64> {
        self.newest
    }

    pub fn set_view(&mut self, view: Option<scene::View>) {
        self.view = view.map(scene::View::bits);
    }

    pub fn matches_view(&self, view: Option<scene::View>) -> bool {
        self.view == view.map(scene::View::bits)
    }

    /// Forgets every frame, as for an image that failed to draw.
    pub fn forget(&mut self) {
        *self = Self::default();
    }

    fn changed_since(&self, since: u64) -> Changed {
        let at = self
            .changes
            .iter()
            .position(|(number, _)| *number == since)?;
        self.changes
            .iter()
            .take(at)
            .try_fold(Vec::new(), |mut all, (_, changed)| {
                all.extend_from_slice(changed.as_deref()?);
                Some(all)
            })
    }
}

/// Hears what was drawn, or nothing when nothing changed and the buffer was
/// left alone.
pub type CopyDone = Box<dyn FnOnce(Result<Option<Drawn>, &'static str>)>;

/// What changed since the last copy, in the capture's physical pixels;
/// the run that draws it, none when it is drawn already; and when what it
/// shows is shown.
pub struct Drawn {
    pub damage: Vec<Rectangle<i32, Physical>>,
    pub end: Option<Ended>,
    pub shown: Instant,
}

impl Gpu {
    /// Draws through Vulkan on the GPU with `node`, in software without
    /// one or without Vulkan for it, checked by the validation layers when
    /// `MERIDIAN_VULKAN_VALIDATION` is set.
    pub fn vulkan(node: Option<DrmNode>) -> anyhow::Result<Self> {
        #[cfg(test)]
        let test_lock = renderer::test_lock();
        let validate = std::env::var_os("MERIDIAN_VULKAN_VALIDATION").is_some();
        let renderer = renderer::open(node.map(|node| node.dev_id()), validate)
            .context("starting the Vulkan renderer")?;
        let node = node.filter(|_| renderer.device().dmabufs);
        let allocator = node.and_then(|node| {
            allocator_on(node)
                .inspect_err(|error| {
                    tracing::warn!("cannot allocate buffers for clients: {error:#}");
                })
                .ok()
        });
        Ok(Self {
            renderer,
            node,
            allocator,
            assets: Assets::default(),
            targets: HashMap::new(),
            sdr_capture_panes: HashMap::new(),
            last_frame: None,
            #[cfg(test)]
            _test_lock: test_lock,
        })
    }

    /// Draws on the first GPU that has a render node, in software where
    /// there is none.
    pub fn any() -> anyhow::Result<Self> {
        let node = first_render_node();
        if let Some(node) = node {
            tracing::info!(node = ?node.dev_path(), "drawing on the GPU through Vulkan");
        } else {
            tracing::info!("no GPU with a render node: drawing in software");
        }
        Self::vulkan(node)
    }

    /// The render node clients allocate on, none in software.
    pub fn node(&self) -> Option<DrmNode> {
        self.node
    }

    /// Which renderer it is, and on what GPU.
    pub fn describe(&self) -> String {
        format!("Vulkan\n{}", self.renderer.device().name())
    }

    /// The formats clients can hand buffers over in, and the GPU to
    /// allocate them on.
    pub fn dmabuf_feedback(&self) -> Option<Feedback> {
        Feedback::sampled(self.node?.dev_id(), &self.dmabuf_formats())
            .inspect_err(|error| tracing::warn!("no dmabuf feedback: {error}"))
            .ok()
    }

    /// As `dmabuf_feedback`, the formats of `plane` a display shows as they
    /// are put first, on the device `display` driving it.
    pub fn scanout_feedback(&self, display: libc::dev_t, plane: &[(u32, u64)]) -> Option<Feedback> {
        Feedback::scanned_out(self.node?.dev_id(), &self.dmabuf_formats(), display, plane)
            .inspect_err(|error| tracing::warn!("no scanout feedback: {error}"))
            .ok()
    }

    /// The formats and modifiers of the buffers on the GPU it reads.
    pub fn dmabuf_formats(&self) -> Vec<DmabufFormat> {
        self.renderer.dmabuf_formats(vk::ImageUsageFlags::SAMPLED)
    }

    /// The formats the GPU draws into.
    pub fn render_formats(&self) -> Vec<Format> {
        renderer::dmabuf_formats(&self.renderer, true)
    }

    /// Imports a client's buffer once for validation and reuse, or returns
    /// `None` when the GPU refuses it.
    pub fn import_dmabuf(&mut self, dmabuf: &Dmabuf) -> Option<Texture> {
        renderer::import_dmabuf(&mut self.renderer, dmabuf, false).ok()
    }

    /// A client's buffer taken in to draw into, kept while it lives.
    ///
    /// # Errors
    /// When the GPU does not draw into it.
    pub fn target(&mut self, dmabuf: &Dmabuf) -> Result<Texture, VulkanError> {
        drop(dmabuf.take_imported());
        let weak = dmabuf.weak();
        if let Some(texture) = self.targets.get(&weak)
            && texture.on(self.renderer.device())
        {
            return Ok(texture.clone());
        }
        let texture = renderer::import_dmabuf(&mut self.renderer, dmabuf, true)?;
        self.targets.retain(|dmabuf, _| !dmabuf.is_gone());
        self.targets.insert(weak, texture.clone());
        Ok(texture)
    }

    /// Drops cached client render targets and SDR capture glass panes held on
    /// the current GPU device.
    pub fn drop_caches(&mut self) {
        self.targets.clear();
        self.sdr_capture_panes.clear();
    }

    /// Records when the compositor last rendered a frame so idle cleanup waits
    /// until active frame pacing has settled.
    pub(crate) fn note_frame(&mut self, now: Instant) {
        self.last_frame = Some(now);
    }

    /// Whether enough idle time has elapsed since the last rendered frame to
    /// drain all deferred released dmabufs without hitching active frames.
    pub(crate) fn idle_for_drain(&self, now: Instant) -> bool {
        self.last_frame
            .is_none_or(|last| now.saturating_duration_since(last) >= IDLE_DRAIN_AFTER)
    }

    /// Earliest deadline for expiring SDR capture glass caches, Vulkan spares,
    /// or draining in-flight GPU runs and released dmabufs at idle.
    pub(crate) fn kept_until(&self, now: Instant) -> Option<Instant> {
        let sdr_due = self
            .sdr_capture_panes
            .values()
            .map(|(_, used)| *used + SDR_CAPTURE_PANES_IDLE)
            .min();
        let sdr_spare = self
            .sdr_capture_panes
            .values()
            .filter_map(|(panes, _)| panes.spare_until())
            .min();
        let gpu_idle = (self.renderer.running() || self.renderer.has_released()).then(|| {
            self.last_frame
                .map(|last| last + IDLE_DRAIN_AFTER)
                .filter(|&due| due > now)
                .unwrap_or(now + IDLE_DRAIN_AFTER)
        });
        [sdr_due, sdr_spare, gpu_idle, self.renderer.spares_until()]
            .into_iter()
            .flatten()
            .min()
    }

    /// Removes cached SDR capture glass panes for a disconnected output.
    pub(crate) fn forget_output(&mut self, name: &str) {
        self.sdr_capture_panes.remove(name);
    }

    /// Lets go of what the GPU finished with, and of the clients' buffers
    /// that are gone.
    pub fn cleanup(&mut self) {
        self.cleanup_at(Instant::now());
    }

    /// Same as [`Self::cleanup`] evaluated at `now`.
    pub(crate) fn cleanup_at(&mut self, now: Instant) {
        self.targets.retain(|dmabuf, _| !dmabuf.is_gone());
        self.sdr_capture_panes
            .retain(|_, (_, used)| now.saturating_duration_since(*used) < SDR_CAPTURE_PANES_IDLE);
        for (panes, _) in self.sdr_capture_panes.values_mut() {
            panes.let_go_of_spare(now);
        }
        self.renderer.cleanup();
    }

    /// A window drawn as it is, at the largest scale it can be shown at.
    pub fn snapshot(&mut self, shell: &mut Shell, id: WindowId) -> Option<Snapshot> {
        let blocked = shell.modal_child(id).is_some();
        let scale = largest_scale(shell);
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

    /// As [`Gpu::snapshot`], its glass showing real blurred desktop behind
    /// `behind_window` panes and internal content behind intra-window panes,
    /// for a picture shown bent where no live glass can run under it.
    pub fn glazed_snapshot(&mut self, shell: &mut Shell, id: WindowId) -> Option<Snapshot> {
        if !shell.desktop.glass {
            return self.snapshot(shell, id);
        }
        let blocked = shell.modal_child(id).is_some();
        let output = window_output(shell, id);
        let (backdrop, clear, scale) = match output {
            Some(ref output) => {
                snapshot::desktop_backdrop(&mut self.renderer, &self.assets, shell, id, output)
            }
            None => (Vec::new(), [0.0; 4], largest_scale(shell)),
        };
        let (glazed, canvases) = {
            let (glazed, canvases) = glass_surfaces(shell);
            (glazed.into_owned(), canvases.into_owned())
        };
        let optics = shell.desktop.app_optics;
        let window = shell.windows.iter_mut().find(|window| window.id == id)?;
        let built = if output.is_some() {
            Snapshot::with_backdrop(
                &mut self.renderer,
                &self.assets,
                (&shell.desktop.look, &shell.typesetter),
                window,
                blocked,
                scale,
                (&glazed, &canvases, optics),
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
                (&glazed, &canvases, optics),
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

    /// A picture of a window as it is, titlebar and all, this size.
    pub fn picture(
        &mut self,
        shell: &mut Shell,
        id: WindowId,
        size: Size<i32, Logical>,
    ) -> Option<Image> {
        let texture =
            renderer::texture(&mut self.renderer, "window picture", (size.w, size.h)).ok()?;
        self.draw_picture(shell, id, size, &texture)?;
        renderer::read(
            &mut self.renderer,
            &texture,
            Rectangle::from_size((size.w, size.h).into()),
        )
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

    /// Draws a window as it is, titlebar and all, `size` large into
    /// `target`. The GPU may still be drawing when this returns; a client
    /// reading the buffer waits for it.
    pub fn draw_picture(
        &mut self,
        shell: &mut Shell,
        id: WindowId,
        size: Size<i32, Logical>,
        target: &Texture,
    ) -> Option<()> {
        let blocked = shell.modal_child(id).is_some();
        let window = shell.windows.iter_mut().find(|window| window.id == id)?;
        snapshot::picture(
            &mut self.renderer,
            &self.assets,
            (&shell.desktop.look, &shell.typesetter),
            window,
            blocked,
            size,
            target,
        )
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
        self.draw_picture(shell, id, size, &target)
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
            .is_some_and(|texture| self.draw_picture(shell, id, size, &texture).is_some())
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

    /// A window drawn alone, with its shadow, on nothing: its pixels, not
    /// premultiplied.
    pub fn window_image(
        &mut self,
        shell: &mut Shell,
        id: WindowId,
    ) -> Option<(Image, Rectangle<i32, Physical>)> {
        let scale = largest_scale(shell);
        let window = shell.windows.iter_mut().find(|window| window.id == id)?;
        let snapshot = Snapshot::alone(
            &mut self.renderer,
            &self.assets,
            (&shell.desktop.look, &shell.typesetter),
            window,
            false,
            scale,
            (&shell.glazed, &shell.canvases, shell.desktop.app_optics),
        )
        .inspect_err(|error| warn_gpu("could not picture a window", error))
        .ok()?;
        let frame = Rectangle::new(
            Point::<i32, Logical>::from((0, 0)) - snapshot.area().loc,
            window.frame().size,
        )
        .to_f64()
        .to_physical(scale)
        .to_i32_round();
        let texture = snapshot.texture().clone();
        let (width, height) = texture.size();
        let mut image = renderer::read(
            &mut self.renderer,
            &texture,
            Rectangle::from_size((width.cast_signed(), height.cast_signed()).into()),
        )
        .ok()?;
        for pixel in image.pixels.as_chunks_mut::<4>().0 {
            let alpha = u16::from(pixel[3]);
            for channel in &mut pixel[..3] {
                if let Some(straight) = (u16::from(*channel) * 255).checked_div(alpha) {
                    *channel = u8::try_from(straight).unwrap_or(u8::MAX);
                }
            }
        }
        Some((image, frame))
    }

    /// The pixels of a client's shared memory buffer.
    pub fn buffer_image(&mut self, buffer: &WlBuffer) -> Option<Image> {
        let shm = crate::shm::buffer_of(buffer)?;
        let size = shm.size();
        let texture = self
            .renderer
            .import_pixels(
                &mut shm.pixels(),
                shm.fourcc(),
                (size.w.unsigned_abs(), size.h.unsigned_abs()),
                shm.stride(),
                false,
            )
            .inspect_err(|error| tracing::debug!("an unreadable buffer: {error}"))
            .ok()?;
        let (width, height) = texture.size();
        renderer::read(
            &mut self.renderer,
            &texture,
            Rectangle::from_size((width.cast_signed(), height.cast_signed()).into()),
        )
        .ok()
    }

    /// What a window's client drew, without what Meridian draws around it,
    /// minimized or covered as it may be: all of it, or only what shows
    /// within `area` of it.
    pub fn window_elements(
        &mut self,
        window: &Window,
        scale: f64,
        area: Option<Rectangle<i32, Physical>>,
    ) -> Vec<OutputElement> {
        let geometry = window.geometry();
        let scale = Scale::from(scale);
        let origin =
            Point::<f64, Logical>::from((-f64::from(geometry.loc.x), -f64::from(geometry.loc.y)))
                .to_physical(scale);
        scene::surface_elements(
            &mut self.renderer,
            window.wl_surface(),
            origin,
            scale,
            1.0,
            crate::render::canvas::Painting {
                now: std::time::Instant::now(),
                target: &crate::render::target::Target::SDR,
                area,
                glyphs: &self.assets.glyphs,
                icons: &self.assets.theme_icons,
                raster: &self.assets.raster,
                shape: None,
                stretch: Scale::from(1.0),
                display: false,
            },
        )
    }

    /// Draws `elements` over `clear` into a client's buffer, when anything
    /// changed since `seen` last saw them: a GPU buffer is drawn into
    /// directly, shared memory is drawn and read back.
    pub fn copy(
        &mut self,
        buffer: &WlBuffer,
        seen: &Seen,
        elements: Vec<OutputElement>,
        clear: [f32; 4],
    ) -> Result<Option<Drawn>, &'static str> {
        self.copy_view(buffer, seen, elements, clear, None)
    }

    pub fn copy_view(
        &mut self,
        buffer: &WlBuffer,
        seen: &Seen,
        elements: Vec<OutputElement>,
        clear: [f32; 4],
        view: Option<scene::View>,
    ) -> Result<Option<Drawn>, &'static str> {
        let damage = seen
            .tracker
            .borrow_mut()
            .frame_view(elements.clone(), seen.size, 1, clear, view)
            .damage;
        if damage.is_empty() {
            return Ok(None);
        }
        let end = self.draw_whole(buffer, seen, elements, clear, view)?;
        Ok(Some(Drawn {
            damage,
            end,
            shown: Instant::now(),
        }))
    }

    fn draw_whole(
        &mut self,
        buffer: &WlBuffer,
        seen: &Seen,
        elements: Vec<OutputElement>,
        clear: [f32; 4],
        view: Option<scene::View>,
    ) -> Result<Option<Ended>, &'static str> {
        if let Some(dmabuf) = dmabuf_of(buffer) {
            let target = self
                .target(&dmabuf.clone())
                .map_err(|_| "the buffer cannot be drawn into")?;
            let end = scene::draw_into_view(
                &mut self.renderer,
                &target,
                elements,
                seen.size,
                seen.transform,
                clear,
                view,
            )
            .map_err(|_| "the frame could not be drawn")?;
            return Ok(Some(end));
        }
        let buffer_size = seen.transform.transform_size(seen.size);
        let texture = renderer::texture(
            &mut self.renderer,
            "frame for a client buffer",
            (buffer_size.w, buffer_size.h),
        )
        .map_err(|_| "no memory to draw the frame in")?;
        scene::draw_into_view(
            &mut self.renderer,
            &texture,
            elements,
            seen.size,
            seen.transform,
            clear,
            view,
        )
        .map_err(|_| "the frame could not be drawn")?;
        let image = renderer::read(
            &mut self.renderer,
            &texture,
            Rectangle::from_size(buffer_size),
        )
        .map_err(|_| "the frame could not be read back")?;
        if !write_into(buffer, &image) {
            return Err("the buffer is too small for the frame");
        }
        Ok(None)
    }

    /// Hands the pictures of an output waiting in `captures` the frame it
    /// drew last, copied, where that frame shows what they ask for: not
    /// for Meridian's own use, in `target`'s colors, with the cursor
    /// only if they want it, and nothing `blacked` out. Those handed that
    /// frame already hear there is nothing new. Leaves those that have to
    /// be drawn.
    pub fn hand_out_drawn(
        &mut self,
        captures: &mut Vec<Capture>,
        frames: &Frames,
        target: &Target,
        blacked: bool,
    ) {
        let Some(newest) = frames.newest else {
            return;
        };
        let mut left = Vec::new();
        for capture in captures.drain(..) {
            let (cursor, as_shown) = (capture.cursor, capture.as_shown);
            let copy = match capture.into {
                CaptureInto::Buffer(copy) => copy,
                into => {
                    left.push(Capture {
                        cursor,
                        as_shown,
                        into,
                    });
                    continue;
                }
            };
            let cursor_covered =
                !cursor || copy.seen.cursor_serial.get() == Some(frames.cursor_serial);
            if copy.seen.frame.get() == Some(newest) && cursor_covered {
                (copy.done)(Ok(None));
                continue;
            }
            let drawn = frames.drawn.as_ref().filter(|drawn| {
                drawn.number == newest
                    && !as_shown
                    && !blacked
                    && *target == Target::SDR
                    && drawn.cursor.is_none_or(|drawn| drawn == cursor)
                    && (!cursor || drawn.cursor_serial == frames.cursor_serial)
                    && drawn.transform == copy.seen.transform
                    && image_size(&drawn.image, drawn.transform) == copy.seen.size
            });
            let Some(drawn) = drawn else {
                left.push(Capture {
                    cursor,
                    as_shown,
                    into: CaptureInto::Buffer(copy),
                });
                continue;
            };
            let whole = Rectangle::from_size(copy.seen.size);
            let damage = copy
                .seen
                .frame
                .get()
                .and_then(|since| frames.changed_since(since))
                .unwrap_or_else(|| vec![whole]);
            let mut element = OutputElement::new(
                scene::Id::new(),
                whole,
                scene::Draw::Texture(scene::Sampled {
                    transform: drawn.transform,
                    ..render::whole(&drawn.image)
                }),
            );
            element.opaque = vec![whole];
            // Told what changed by the frames, its elements are not
            // compared with the next it is drawn from.
            *copy.seen.tracker.borrow_mut() = Tracker::default();
            copy.seen.frame.set(Some(drawn.number));
            if cursor {
                copy.seen.cursor_serial.set(Some(drawn.cursor_serial));
            }
            let end = self.draw_whole(&copy.buffer, &copy.seen, vec![element], [0.0; 4], None);
            (copy.done)(end.map(|end| {
                Some(Drawn {
                    damage,
                    end,
                    shown: drawn.shown,
                })
            }));
        }
        *captures = left;
    }

    /// What an output shows at `now` drawn in `target`, glass panes
    /// frosted, the cursor only when asked for.
    pub fn output_elements(
        &mut self,
        output: &Output,
        target: &Target,
        shell: &mut Shell,
        now: Instant,
        cursor: bool,
        panes: &mut Panes,
    ) -> Painted {
        self.elements_of(output, target, shell, now, (cursor, true), None, panes)
    }

    /// As [`Self::output_elements`], skipping canvas luminance and tint gauges
    /// for one-shot captures whose `Panes` are immediately discarded.
    pub fn output_elements_unmeasured(
        &mut self,
        output: &Output,
        target: &Target,
        shell: &mut Shell,
        now: Instant,
        cursor: bool,
        panes: &mut Panes,
    ) -> Painted {
        self.elements_of(output, target, shell, now, (cursor, false), None, panes)
    }

    /// The cursor alone as an output shows it at `now`.
    pub fn cursor_elements(
        &mut self,
        output: &Output,
        target: &Target,
        shell: &Shell,
        now: Instant,
    ) -> Painted {
        render::cursor_elements(&mut self.renderer, &self.assets, output, target, shell, now)
    }

    fn measure_for_canvases(
        &mut self,
        output: &Output,
        shell: &mut Shell,
        (clear, elements): ([f32; 4], &[OutputElement]),
        panes: &mut Panes,
    ) {
        for (surface, light) in glass::gauge(
            &mut self.renderer,
            output,
            &shell.canvases,
            clear,
            panes,
            elements,
        ) {
            crate::canvas::tell_behind(&surface, light);
        }
        let rows = |canvas: &WlSurface, at| shell.tinting_rows(output, at, canvas);
        for (surface, tint) in glass::tint(
            &mut self.renderer,
            output,
            &shell.canvases,
            (clear, elements),
            panes,
            rows,
        ) {
            crate::canvas::tell_tint(&surface, tint);
        }
        shell.gauge_due = [shell.gauge_due, panes.gauge_due()]
            .into_iter()
            .flatten()
            .min();
    }

    fn with_sdr_capture_panes<R>(
        &mut self,
        output: &Output,
        now: Instant,
        draw: impl FnOnce(&mut Self, &mut Panes) -> R,
    ) -> R {
        let name = output.name();
        let mut panes = self
            .sdr_capture_panes
            .remove(&name)
            .map_or_else(Panes::default, |(panes, _)| panes);
        let built = draw(self, &mut panes);
        self.sdr_capture_panes.insert(name, (panes, now));
        built
    }

    pub(crate) fn clear_capture_glass_backdrops(&mut self) {
        for (panes, _) in self.sdr_capture_panes.values_mut() {
            panes.clear_backdrops();
        }
    }

    fn base_elements(
        &mut self,
        (output, target): (&Output, &Target),
        shell: &mut Shell,
        now: Instant,
        (cursor, measure): (bool, bool),
        blackout: Option<&[WindowId]>,
        panes: &mut Panes,
    ) -> Painted {
        let mut painted = render::output_elements(
            &mut self.renderer,
            &self.assets,
            output,
            target,
            shell,
            now,
            cursor,
            blackout,
        );
        let clear = target.color(shell.desktop.look.wallpaper.primary);
        if measure {
            self.measure_for_canvases(output, shell, (clear, &painted.elements), panes);
        }
        if !shell.desktop.glass {
            panes.clear_backdrops();
            return painted;
        }
        let drawn_panels = glass::panels(shell, output, now);
        let pictured: Vec<Pictured<'_>> = shell
            .leaving
            .iter()
            .filter_map(|leaving| {
                let (glass, surface) = leaving.glass.as_ref()?;
                Some(Pictured {
                    id: leaving.snapshot.id(),
                    glass,
                    surface: *surface,
                    size: leaving.snapshot.pose().frame.size,
                    room: None,
                    min_backdrop: None,
                })
            })
            .chain(drawn_panels.iter().map(|panel| Pictured {
                id: *panel.id,
                glass: &panel.glass,
                surface: Point::default(),
                size: panel.size,
                room: panel.room,
                min_backdrop: panel.min_backdrop,
            }))
            .collect();
        let loupe_view = shell
            .text_loupe_view(output, now)
            .is_none()
            .then(|| shell.loupe_view(output, now))
            .flatten();
        let (glazed, canvases) = glass_surfaces(shell);
        let before = painted.elements.len();
        glass::frost(
            &mut self.renderer,
            (output, target),
            (&glazed, &canvases),
            &pictured,
            clear,
            glass::GlassOptics {
                shell: shell.desktop.shell_optics,
                app: shell.desktop.app_optics,
            },
            loupe_view,
            panes,
            &mut painted.elements,
        );
        painted.wallpaper += painted.elements.len() - before;
        painted
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "the output, what it shows and what it is drawn in"
    )]
    fn elements_of(
        &mut self,
        output: &Output,
        target: &Target,
        shell: &mut Shell,
        now: Instant,
        (cursor, measure): (bool, bool),
        blackout: Option<&[WindowId]>,
        panes: &mut Panes,
    ) -> Painted {
        let mut painted = self.base_elements(
            (output, target),
            shell,
            now,
            (cursor, measure),
            blackout,
            panes,
        );
        let size = output.current_transform().transform_size(
            output
                .current_mode()
                .map(|mode| mode.size)
                .unwrap_or_default(),
        );
        let scale = Scale::from(output.current_scale());
        if matches!(shell.pick, Some((Pick::Color, _)))
            && output_area(output).to_f64().contains(shell.pointer)
        {
            let loupe_source = if *target == Target::SDR {
                painted.without_cursor()
            } else {
                self.with_sdr_capture_panes(output, now, |gpu, sdr_panes| {
                    gpu.base_elements(
                        (output, &Target::SDR),
                        shell,
                        now,
                        (false, false),
                        blackout,
                        sdr_panes,
                    )
                    .elements
                })
            };
            if let Some(loupe) = loupe::elements(
                &mut self.renderer,
                &self.assets,
                &loupe_source,
                pixel_under(output, shell.pointer),
                (output_area(output).loc, size, scale),
                target,
                &shell.color_loupe,
                (&shell.desktop.look, shell.desktop.glass),
            ) {
                // Under the cursor, over all else.
                let at = painted.cursor.end;
                painted.wallpaper += loupe.len();
                painted.elements.splice(at..at, loupe);
            }
        }
        if let Some(view) = shell.text_loupe_view(output, now)
            && let Some(loupe) = loupe::text_elements(
                &mut self.renderer,
                &self.assets,
                &painted.without_cursor(),
                view,
                &shell.text_loupe.card,
                (output_area(output).loc, scale),
                target,
                &shell.desktop.look,
                shell
                    .desktop
                    .app_glass()
                    .then_some(shell.desktop.app_optics),
            )
        {
            // Under the cursor, over all else.
            let at = painted.cursor.end;
            painted.wallpaper += loupe.len();
            painted.elements.splice(at..at, loupe);
        }
        painted
    }

    /// An output as `elements` draw it, from scratch, into a texture of its
    /// mode's physical size in upright orientation: to be drawn over it as an
    /// element.
    pub fn output_texture(
        &mut self,
        output: &Output,
        target: &Target,
        clear: [f32; 4],
        elements: Vec<OutputElement>,
    ) -> Option<Texture> {
        let scale = output.current_scale();
        let size = output.current_mode().map_or_else(
            || {
                output_area(output)
                    .size
                    .to_f64()
                    .to_physical(scale)
                    .to_i32_round()
            },
            |mode| output.current_transform().transform_size(mode.size),
        );
        // HDR in eight bits would band.
        let fourcc = if *target == Target::SDR {
            DrmFourcc::Abgr8888
        } else {
            DrmFourcc::Abgr16161616f
        };
        let texture = renderer::texture_of(
            &mut self.renderer,
            "output picture",
            fourcc,
            (size.w, size.h),
        )
        .inspect_err(|error| warn_gpu("no texture for a picture of an output", error))
        .ok()?;
        scene::draw_into(
            &mut self.renderer,
            &texture,
            elements,
            size,
            Transform::Normal,
            clear,
        )
        .inspect_err(|error| warn_gpu("could not picture an output", error))
        .ok()?;
        Some(texture)
    }

    /// An output as `elements` draw it, from scratch, into memory, and the
    /// `region` of it read back, `upright` as it shows, or else in the
    /// output's own orientation.
    pub fn output_image(
        &mut self,
        output: &Output,
        clear: [f32; 4],
        elements: Vec<OutputElement>,
        region: Rectangle<i32, Physical>,
        upright: bool,
        view: Option<scene::View>,
    ) -> Option<Image> {
        let texture = self.output_picture(output, clear, elements, upright, view)?;
        renderer::read(&mut self.renderer, &texture, region).ok()
    }

    fn output_picture(
        &mut self,
        output: &Output,
        clear: [f32; 4],
        elements: Vec<OutputElement>,
        upright: bool,
        view: Option<scene::View>,
    ) -> Option<Texture> {
        let transform = output.current_transform();
        let shown = transform.transform_size(output.current_mode()?.size);
        let (size, transform) = if upright {
            (shown, Transform::Normal)
        } else {
            (output.current_mode()?.size, transform)
        };
        let texture =
            renderer::texture(&mut self.renderer, "output picture", (size.w, size.h)).ok()?;
        scene::draw_into_view(
            &mut self.renderer,
            &texture,
            elements,
            shown,
            transform,
            clear,
            view,
        )
        .ok()?;
        Some(texture)
    }

    /// Hands each picture of `output` waiting for a frame what `painted`
    /// shows, or the same without the cursor, as the output's frame
    /// `frame`. Pictures are SDR: of an output drawn in another `target`,
    /// they are drawn again.
    #[expect(
        clippy::too_many_arguments,
        reason = "the output, what it shows and how, and the frame it is"
    )]
    pub fn hand_out(
        &mut self,
        captures: &mut Vec<Capture>,
        output: &Output,
        target: &Target,
        shell: &mut Shell,
        now: Instant,
        painted: &Painted,
        frame: Option<u64>,
    ) {
        self.hand_out_with_cursor_serial(
            captures, output, target, shell, now, painted, frame, None,
        );
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "the output, what it shows and how, and the frame history"
    )]
    pub fn hand_out_for_frames(
        &mut self,
        captures: &mut Vec<Capture>,
        output: &Output,
        target: &Target,
        shell: &mut Shell,
        now: Instant,
        painted: &Painted,
        frames: &Frames,
    ) {
        self.hand_out_with_cursor_serial(
            captures,
            output,
            target,
            shell,
            now,
            painted,
            frames.newest(),
            Some(frames.cursor_serial()),
        );
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "the output, what it shows and how, and the frame and cursor serials"
    )]
    fn hand_out_with_cursor_serial(
        &mut self,
        captures: &mut Vec<Capture>,
        output: &Output,
        target: &Target,
        shell: &mut Shell,
        now: Instant,
        painted: &Painted,
        frame: Option<u64>,
        cursor_serial: Option<u64>,
    ) {
        if captures.is_empty() {
            return;
        }
        let primary = shell.desktop.look.wallpaper.primary;
        let clear = [primary[0], primary[1], primary[2], 1.0];
        let kept_out = shell.blacks_out(output).then(|| shell.kept_out());
        // With the cursor and without; frosted afresh, so that no glass
        // shows a window blurred that the capture shows black.
        let mut blacked: [Option<Painted>; 2] = [None, None];
        let mut in_sdr: [Option<Painted>; 2] = [None, None];
        let sdr = &Target::SDR;
        if target == sdr {
            self.sdr_capture_panes.remove(&output.name());
        }
        for capture in captures.drain(..) {
            let shown = if let Some(kept_out) = kept_out.as_ref().filter(|_| !capture.as_shown) {
                blacked[usize::from(capture.cursor)].get_or_insert_with(|| {
                    let panes = &mut Panes::default();
                    let cursor = capture.cursor;
                    self.elements_of(
                        output,
                        sdr,
                        shell,
                        now,
                        (cursor, true),
                        Some(kept_out),
                        panes,
                    )
                })
            } else if target != sdr {
                in_sdr[usize::from(capture.cursor)].get_or_insert_with(|| {
                    self.with_sdr_capture_panes(output, now, |gpu, panes| {
                        gpu.output_elements(output, sdr, shell, now, capture.cursor, panes)
                    })
                })
            } else {
                painted
            };
            let elements = if capture.cursor {
                shown.elements.clone()
            } else {
                shown.without_cursor()
            };
            let view = shell.loupe_view(output, now);
            match capture.into {
                CaptureInto::Memory { region, done } => done(
                    self.output_image(output, clear, elements, region, capture.as_shown, view)
                        .ok_or("the frame could not be read back"),
                ),
                CaptureInto::Texture(done) => done(
                    self.output_picture(output, clear, elements, true, view)
                        .ok_or("the output could not be pictured"),
                ),
                CaptureInto::Buffer(copy) => {
                    copy.seen.frame.set(frame);
                    if capture.cursor {
                        copy.seen.cursor_serial.set(cursor_serial);
                    }
                    // Drawn as the output shows it at `now`.
                    let drawn = self
                        .copy_view(&copy.buffer, &copy.seen, elements, clear, view)
                        .map(|drawn| {
                            drawn.map(|drawn| Drawn {
                                shown: now,
                                ..drawn
                            })
                        });
                    (copy.done)(drawn);
                }
            }
        }
    }
}

/// Whether pictures are taken of `output` frame after frame, as
/// `captured` lists, and with the cursor.
pub fn captured_on(captured: &[(Output, bool)], output: &Output) -> Option<bool> {
    captured
        .iter()
        .filter(|(captured, _)| captured == output)
        .map(|&(_, cursor)| cursor)
        .reduce(|any, cursor| any || cursor)
}

fn image_size(image: &Texture, transform: Transform) -> Size<i32, Physical> {
    let (width, height) = image.size();
    transform.transform_size(Size::from((width.cast_signed(), height.cast_signed())))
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

fn glass_surfaces(shell: &Shell) -> (Cow<'_, [WlSurface]>, Cow<'_, [WlSurface]>) {
    if !shell.desktop.glass_apps_active_only {
        return (Cow::Borrowed(&shell.glazed), Cow::Borrowed(&shell.canvases));
    }
    let keep = |surfaces: &[WlSurface]| {
        Cow::Owned(
            surfaces
                .iter()
                .filter(|surface| !app_glass_suppressed(shell, surface))
                .cloned()
                .collect(),
        )
    };
    (keep(&shell.glazed), keep(&shell.canvases))
}

fn app_glass_suppressed(shell: &Shell, surface: &WlSurface) -> bool {
    if !shell.desktop.glass_apps_active_only {
        return false;
    }
    let mut root = surface.clone();
    for _ in 0..64 {
        let Some(parent) = crate::xdg::popup_of(&root).and_then(|popup| popup.parent()) else {
            break;
        };
        root = parent;
    }
    shell
        .window_by_surface(&root)
        .is_some_and(|window| !window.activated)
}

fn largest_scale(shell: &Shell) -> f64 {
    shell
        .outputs
        .iter()
        .map(Output::current_scale)
        .fold(1.0, f64::max)
}

fn allocator_on(node: DrmNode) -> anyhow::Result<gbm::Device<File>> {
    let path = node
        .dev_path()
        .ok_or_else(|| anyhow!("the render node has no path"))?;
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .open(&path)
        .with_context(|| format!("opening {}", path.display()))?;
    gbm::Device::new(file).with_context(|| format!("allocating on {}", path.display()))
}

#[cfg(test)]
pub(crate) fn test_node() -> Option<std::path::PathBuf> {
    let node = first_render_node().and_then(|node| node.dev_path());
    assert!(
        node.is_some() || std::env::var_os("MERIDIAN_TESTS_WITHOUT_GPU").is_some(),
        "no render node; MERIDIAN_TESTS_WITHOUT_GPU=1 runs the tests in software"
    );
    node
}

fn first_render_node() -> Option<DrmNode> {
    let mut paths: Vec<_> = std::fs::read_dir("/dev/dri")
        .ok()?
        .filter_map(|entry| Some(entry.ok()?.path()))
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("renderD"))
        })
        .collect();
    paths.sort();
    paths.iter().find_map(|path| DrmNode::from_path(path).ok())
}

pub(super) fn want_signalled_by(sync_file: BorrowedFd<'_>, by: Instant) {
    static UNSUPPORTED: AtomicBool = AtomicBool::new(false);
    if UNSUPPORTED.load(Ordering::Relaxed) {
        return;
    }
    if let Err(error) = meridian_vulkan::set_deadline(sync_file, by) {
        if error.raw_os_error() == Some(libc::ENOTTY) {
            UNSUPPORTED.store(true, Ordering::Relaxed);
            tracing::info!("fences take no deadlines here: {error}");
        } else {
            tracing::warn!("a frame's fence took no deadline: {error}");
        }
    }
}

fn warn_gpu(what: &str, error: &VulkanError) {
    if !error.is_device_lost() {
        tracing::warn!("{what}: {error}");
    }
}

/// Maximum device-loss recoveries inside `RECOVERY_WINDOW` before falling back
/// to software or stopping.
pub const MAX_RECOVERIES: usize = 5;
/// Sliding window for counting consecutive device losses.
const RECOVERY_WINDOW: Duration = Duration::from_mins(1);
/// Backoff before each consecutive recovery attempt inside the window.
const RECOVERY_BACKOFFS: [Duration; MAX_RECOVERIES] = [
    Duration::ZERO,
    Duration::from_millis(100),
    Duration::from_millis(250),
    Duration::from_millis(500),
    Duration::from_secs(1),
];

/// What the compositor should do when the Vulkan logical device is lost.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LossAction {
    WaitUntil(Instant),
    RecoverNow { attempt: usize, software_only: bool },
    FallbackSoftware,
    Stop,
}

/// Tracks recent GPU device-loss recoveries to apply backoff and cap retries.
#[derive(Debug, Default)]
pub struct Recovery {
    attempts: VecDeque<Instant>,
    retry_at: Option<Instant>,
    software_only: bool,
    logged: bool,
}

impl Recovery {
    /// Deadline of a pending backoff wait, if any.
    pub fn retry_at(&self) -> Option<Instant> {
        self.retry_at
    }

    /// Returns true once per loss incident so warnings do not spam at refresh rate.
    pub fn take_log_once(&mut self) -> bool {
        !std::mem::replace(&mut self.logged, true)
    }

    /// Clears the pending wait after a recovery succeeds.
    pub fn on_recovered(&mut self) {
        self.retry_at = None;
        self.logged = false;
    }

    /// Schedules the next backoff after a failed recovery attempt.
    pub fn on_failure(&mut self, now: Instant) {
        self.prune(now);
        let delay = self.attempts.len().min(RECOVERY_BACKOFFS.len() - 1);
        self.retry_at = Some(now + RECOVERY_BACKOFFS[delay]);
        self.logged = false;
    }

    /// Decides whether to wait, recreate the GPU renderer, fall back to
    /// software, or stop when the logical device is lost at `now`.
    pub fn on_loss(&mut self, now: Instant, already_software: bool) -> LossAction {
        if already_software {
            self.software_only = true;
        }
        let was_waiting = if let Some(at) = self.retry_at {
            if now < at {
                return LossAction::WaitUntil(at);
            }
            self.retry_at = None;
            true
        } else {
            false
        };
        self.prune(now);
        if self.attempts.len() >= MAX_RECOVERIES {
            if !self.software_only {
                self.software_only = true;
                self.attempts.clear();
                self.logged = false;
                return LossAction::FallbackSoftware;
            }
            return LossAction::Stop;
        }
        let delay = RECOVERY_BACKOFFS[self.attempts.len()];
        if !was_waiting && !delay.is_zero() {
            let at = now + delay;
            self.retry_at = Some(at);
            return LossAction::WaitUntil(at);
        }
        self.attempts.push_back(now);
        self.logged = false;
        LossAction::RecoverNow {
            attempt: self.attempts.len(),
            software_only: self.software_only,
        }
    }

    fn prune(&mut self, now: Instant) {
        while self
            .attempts
            .front()
            .is_some_and(|&at| now.saturating_duration_since(at) >= RECOVERY_WINDOW)
        {
            self.attempts.pop_front();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recovery_applies_backoff_then_falls_back_to_software_then_stops() {
        let mut recovery = Recovery::default();
        let t0 = Instant::now();

        assert_eq!(
            recovery.on_loss(t0, false),
            LossAction::RecoverNow {
                attempt: 1,
                software_only: false
            }
        );
        recovery.on_recovered();

        let mut now = t0 + Duration::from_secs(1);
        for (attempt, delay) in (2..=MAX_RECOVERIES).zip(&RECOVERY_BACKOFFS[1..]) {
            let expected_wait = now + *delay;
            assert_eq!(
                recovery.on_loss(now, false),
                LossAction::WaitUntil(expected_wait)
            );
            assert_eq!(
                recovery.on_loss(now + Duration::from_millis(1), false),
                LossAction::WaitUntil(expected_wait)
            );
            now = expected_wait;
            assert_eq!(
                recovery.on_loss(now, false),
                LossAction::RecoverNow {
                    attempt,
                    software_only: false
                }
            );
            recovery.on_recovered();
            now += Duration::from_millis(10);
        }

        assert_eq!(recovery.on_loss(now, false), LossAction::FallbackSoftware);
        recovery.on_recovered();

        now += Duration::from_millis(10);
        assert_eq!(
            recovery.on_loss(now, true),
            LossAction::RecoverNow {
                attempt: 1,
                software_only: true
            }
        );
        for (attempt, delay) in (2..=MAX_RECOVERIES).zip(&RECOVERY_BACKOFFS[1..]) {
            let wait = now + *delay;
            assert_eq!(recovery.on_loss(now, true), LossAction::WaitUntil(wait));
            now = wait;
            assert_eq!(
                recovery.on_loss(now, true),
                LossAction::RecoverNow {
                    attempt,
                    software_only: true
                }
            );
        }
        assert_eq!(recovery.on_loss(now, true), LossAction::Stop);
    }

    #[test]
    fn recovery_window_expires_old_losses() {
        let mut recovery = Recovery::default();
        let t0 = Instant::now();
        assert_eq!(
            recovery.on_loss(t0, false),
            LossAction::RecoverNow {
                attempt: 1,
                software_only: false
            }
        );
        recovery.on_recovered();

        let later = t0 + RECOVERY_WINDOW + Duration::from_secs(1);
        assert_eq!(
            recovery.on_loss(later, false),
            LossAction::RecoverNow {
                attempt: 1,
                software_only: false
            }
        );
    }

    #[test]
    fn failed_recovery_schedules_backoff_before_retry() {
        let mut recovery = Recovery::default();
        let t0 = Instant::now();
        assert_eq!(
            recovery.on_loss(t0, false),
            LossAction::RecoverNow {
                attempt: 1,
                software_only: false
            }
        );
        recovery.on_failure(t0);
        assert_eq!(recovery.retry_at(), Some(t0 + RECOVERY_BACKOFFS[1]));
        assert_eq!(
            recovery.on_loss(t0 + Duration::from_millis(10), false),
            LossAction::WaitUntil(t0 + RECOVERY_BACKOFFS[1])
        );
        assert_eq!(
            recovery.on_loss(t0 + RECOVERY_BACKOFFS[1], false),
            LossAction::RecoverNow {
                attempt: 2,
                software_only: false
            }
        );
    }

    fn test_output() -> Output {
        use crate::outputs::{Mode, PhysicalProperties, Subpixel};

        let output = Output::new(
            "HDR-TEST-1".to_owned(),
            PhysicalProperties {
                size: (0, 0).into(),
                subpixel: Subpixel::Unknown,
                make: String::new(),
                model: String::new(),
                serial_number: String::new(),
            },
        );
        let mode = Mode {
            size: (640, 480).into(),
            refresh: 60_000,
        };
        output.change_current_state(Some(mode), Some(Transform::Normal), None, None);
        output
    }

    fn test_shell_with_glass(now: Instant) -> Shell {
        use crate::{performance::Session, settings::Desktop};

        let mut desktop = Desktop {
            glass: true,
            ..Desktop::default()
        };
        // Full-res Gaussian clarity allocates a dynamic per-pane SDR capture backdrop.
        desktop.shell_optics.clarity = 1.0;
        desktop.look.wallpaper.primary = [1.0, 1.0, 1.0, 1.0];
        let mut shell = Shell::new(desktop);
        shell.performance.shown = true;
        shell
            .performance
            .write(&shell.typesetter, now, true, || Session {
                renderer: "test".to_owned(),
                up: Duration::ZERO,
                windows: 0,
                clients: 0,
            });
        shell
    }

    fn glass_backdrop_count(gpu: &Gpu) -> usize {
        gpu.renderer
            .gpu_memory()
            .0
            .iter()
            .find(|holding| holding.what == "glass backdrop")
            .map_or(0, |holding| holding.textures)
    }

    #[test]
    fn hdr_capture_reuses_sdr_panes_across_frames_and_clears_on_drop_caches() {
        use std::sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        };

        use crate::color::Description;

        let mut gpu = Gpu::vulkan(None).expect("software Vulkan GPU");
        let output = test_output();
        let now = Instant::now();
        let mut shell = test_shell_with_glass(now);
        let hdr = Target::of(Description::hdr(0.013, 1000.0, 203.0));
        let empty = Painted::default();
        let completed = Arc::new(AtomicUsize::new(0));

        for frame in 1..=2 {
            let done_count = Arc::clone(&completed);
            let mut captures = vec![Capture {
                cursor: false,
                as_shown: true,
                into: CaptureInto::Memory {
                    region: Rectangle::new((0, 0).into(), (4, 4).into()),
                    done: Box::new(move |image| {
                        assert!(image.is_ok(), "HDR capture frame {frame} failed");
                        done_count.fetch_add(1, Ordering::Relaxed);
                    }),
                },
            }];
            gpu.hand_out(
                &mut captures,
                &output,
                &hdr,
                &mut shell,
                now,
                &empty,
                Some(frame),
            );
            gpu.cleanup();
            assert_eq!(
                glass_backdrop_count(&gpu),
                1,
                "HDR capture frame {frame} should retain a single persistent SDR glass backdrop"
            );
        }
        assert_eq!(completed.load(Ordering::Relaxed), 2);

        gpu.drop_caches();
        gpu.cleanup();
        assert_eq!(
            glass_backdrop_count(&gpu),
            0,
            "drop_caches must release cached SDR capture panes"
        );
    }

    #[test]
    fn hdr_color_picker_loupe_samples_sdr_and_converts_to_target() {
        use crate::{color::Description, control::Reply, settings::Desktop};

        let mut gpu = Gpu::vulkan(None).expect("software Vulkan GPU");
        let output = test_output();
        let now = Instant::now();
        let mut desktop = Desktop::default();
        desktop.look.wallpaper.primary = [1.0, 0.0, 0.0, 1.0];
        let mut shell = Shell::new(desktop);
        shell.pointer = (100.0, 100.0).into();
        shell.pick = Some((Pick::Color, Some(Reply::new(|_| {}))));

        let hdr = Target::of(Description::hdr(0.013, 1000.0, 203.0));
        let mut panes = Panes::default();
        let painted = gpu.elements_of(
            &output,
            &hdr,
            &mut shell,
            now,
            (false, true),
            None,
            &mut panes,
        );
        let clear = hdr.color(shell.desktop.look.wallpaper.primary);
        let picture = gpu
            .output_texture(&output, &hdr, clear, painted.elements)
            .expect("HDR output texture");

        let read_pixel = |renderer: &mut Renderer, x: u32, y: u32| -> [f32; 4] {
            renderer
                .read_halves(
                    &picture,
                    meridian_vulkan::Region {
                        x,
                        y,
                        width: 1,
                        height: 1,
                    },
                )
                .expect("readback")
                .halves()
                .expect("halves")[0]
        };
        // The color-picker loupe sits at (124, 124) size 132x132: (126, 190) is
        // the white rim, (154, 154) is the middle of magnified cell (2, 2).
        let rim = read_pixel(&mut gpu.renderer, 126, 190);
        let expected_rim = hdr.color([0.95, 0.95, 0.95, 1.0]);
        for ch in 0..3 {
            assert!(
                (rim[ch] - expected_rim[ch]).abs() < 0.03,
                "HDR loupe rim should match SDR white in HDR target, got {rim:?} vs {expected_rim:?}"
            );
        }
        let sample = read_pixel(&mut gpu.renderer, 154, 154);
        let expected_sample = hdr.color([1.0, 0.0, 0.0, 1.0]);
        for ch in 0..3 {
            assert!(
                (sample[ch] - expected_sample[ch]).abs() < 0.03,
                "HDR loupe cell should match SDR-mapped red in HDR target, got {sample:?} vs {expected_sample:?}"
            );
        }
    }

    #[test]
    fn output_texture_matches_rotated_fractional_mode_without_edge_line() {
        use crate::{
            outputs::{Mode, PhysicalProperties, Subpixel},
            settings::Desktop,
        };

        let mut gpu = Gpu::vulkan(None).expect("software Vulkan GPU");
        let output = Output::new(
            "DSI-1".to_owned(),
            PhysicalProperties {
                size: (0, 0).into(),
                subpixel: Subpixel::Unknown,
                make: String::new(),
                model: String::new(),
                serial_number: String::new(),
            },
        );
        let mode = Mode {
            size: (1800, 2880).into(),
            refresh: 120_000,
        };
        output.add_mode(mode);
        output.set_preferred(mode);
        output.change_current_state(Some(mode), Some(Transform::_270), Some(1.75), None);

        let now = Instant::now();
        let mut desktop = Desktop::default();
        desktop.look.wallpaper.primary = [0.0, 0.0, 1.0, 1.0];
        let mut shell = Shell::new(desktop);
        let mut panes = Panes::default();
        let painted =
            gpu.output_elements(&output, &Target::SDR, &mut shell, now, false, &mut panes);
        let picture = gpu
            .output_texture(
                &output,
                &Target::SDR,
                [1.0, 0.0, 1.0, 1.0],
                painted.elements,
            )
            .expect("fractional output texture");
        assert_eq!(picture.size(), (2880, 1800));
        let right = gpu
            .renderer
            .read(
                &picture,
                meridian_vulkan::Region {
                    x: 2879,
                    y: 900,
                    width: 1,
                    height: 1,
                },
            )
            .and_then(|rb| rb.rgba())
            .expect("read right edge");
        assert!(
            right[0] < 10 && right[2] > 240,
            "right edge must stay blue wallpaper without clear-color bleed, got {right:?}"
        );
    }

    struct TestWaylandDisplay;

    impl wayland_server::Dispatch<WlBuffer, ()> for TestWaylandDisplay {
        fn request(
            _: &mut Self,
            _: &wayland_server::Client,
            _: &WlBuffer,
            _: wayland_server::protocol::wl_buffer::Request,
            (): &(),
            _: &wayland_server::DisplayHandle,
            _: &mut wayland_server::DataInit<'_, Self>,
        ) {
        }
    }

    fn test_wl_buffer() -> (
        wayland_server::Display<TestWaylandDisplay>,
        std::os::unix::net::UnixStream,
        WlBuffer,
    ) {
        use std::{os::unix::net::UnixStream, sync::Arc};

        let display = wayland_server::Display::<TestWaylandDisplay>::new().expect("display");
        let mut dh = display.handle();
        let (server_end, client_end) = UnixStream::pair().expect("socket pair");
        let client = dh
            .insert_client(server_end, Arc::new(crate::state::ClientState::default()))
            .expect("insert client");
        let buffer = client
            .create_resource::<WlBuffer, (), TestWaylandDisplay>(&dh, 1, ())
            .expect("wl_buffer");
        (display, client_end, buffer)
    }

    fn run_hand_out_drawn(
        gpu: &mut Gpu,
        frames: &Frames,
        buffer: &WlBuffer,
        seen: &Rc<Seen>,
    ) -> (usize, Option<bool>) {
        let outcome = Rc::new(Cell::new(None));
        let slot = Rc::clone(&outcome);
        let mut captures = vec![Capture {
            cursor: true,
            as_shown: false,
            into: CaptureInto::Buffer(BufferCopy {
                buffer: buffer.clone(),
                seen: Rc::clone(seen),
                done: Box::new(move |res| slot.set(Some(res.expect("capture").is_some()))),
            }),
        }];
        gpu.hand_out_drawn(&mut captures, frames, &Target::SDR, false);
        (captures.len(), outcome.get())
    }

    #[test]
    fn idle_hardware_cursor_plane_capture_short_circuits_until_cursor_moves() {
        use crate::{
            cursor::{CursorIcon, CursorImage},
            settings::Desktop,
        };

        let (_display, _client_end, buffer) = test_wl_buffer();
        let mut gpu = Gpu::vulkan(None).expect("software Vulkan GPU");
        let output = test_output();
        let now = Instant::now();
        let mut shell = Shell::new(Desktop::default());
        shell.cursor.set(CursorImage::Named(CursorIcon::Default));
        shell.pointer = (20.0, 20.0).into();
        let mut panes = Panes::default();
        let mut frames = Frames::default();

        let painted_first =
            gpu.output_elements(&output, &Target::SDR, &mut shell, now, true, &mut panes);
        assert!(frames.note_cursor(&painted_first));
        let serial_first = frames.cursor_serial();

        let primary_tex =
            renderer::texture(&mut gpu.renderer, "primary", (640, 480)).expect("primary texture");
        frames.drawn(&primary_tex, now, None, Some(false), Transform::Normal);
        let newest = frames.newest().expect("frame number");

        // Fresh capture must not reuse a cursorless primary texture.
        let fresh_seen = Rc::new(Seen::new((640, 480).into(), Transform::Normal));
        assert_eq!(
            run_hand_out_drawn(&mut gpu, &frames, &buffer, &fresh_seen),
            (1, None)
        );

        // Matching frame and cursor serial short-circuits with Ok(None).
        let seen = Rc::new(Seen::new((640, 480).into(), Transform::Normal));
        seen.frame.set(Some(newest));
        seen.cursor_serial.set(Some(serial_first));
        assert_eq!(
            run_hand_out_drawn(&mut gpu, &frames, &buffer, &seen),
            (0, Some(false))
        );

        // Advancing cursor_serial on the hardware plane wakes the capture.
        shell.pointer = (120.0, 90.0).into();
        let painted_moved =
            gpu.output_elements(&output, &Target::SDR, &mut shell, now, true, &mut panes);
        assert!(frames.note_cursor(&painted_moved));
        let serial_moved = frames.cursor_serial();
        assert_ne!(serial_moved, serial_first);
        assert_eq!(
            run_hand_out_drawn(&mut gpu, &frames, &buffer, &seen),
            (1, None)
        );

        // Direct scanout (`frames.drawn == None`) short-circuits while idle and wakes on move.
        let direct_frame = frames.shown(None);
        seen.frame.set(Some(direct_frame));
        seen.cursor_serial.set(Some(serial_moved));
        assert_eq!(
            run_hand_out_drawn(&mut gpu, &frames, &buffer, &seen),
            (0, Some(false))
        );

        shell.pointer = (220.0, 140.0).into();
        let painted_again =
            gpu.output_elements(&output, &Target::SDR, &mut shell, now, true, &mut panes);
        assert!(frames.note_cursor(&painted_again));
        assert_eq!(
            run_hand_out_drawn(&mut gpu, &frames, &buffer, &seen),
            (1, None)
        );
    }
}
