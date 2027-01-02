//! The GPU every output is drawn with, and what it draws besides them:
//! pictures of windows and the pixels of client buffers.

mod capture;
mod recovery;
mod snapshots;

pub use capture::{BufferCopy, Capture, CaptureInto, CopyEnd, Drawn, Frames, Seen, captured_on};
pub(crate) use capture::{CursorPart, cursor_parts};
pub use recovery::{LossAction, Recovery};

use std::{
    borrow::Cow,
    collections::HashMap,
    fs::{File, OpenOptions},
    os::fd::BorrowedFd,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

use anyhow::{Context, anyhow};
use meridian_kms::{Format, drm::node::DrmNode};
use meridian_vulkan::{DmabufFormat, Renderer, Texture, VulkanError, vk};
use wayland_server::protocol::wl_surface::WlSurface;

use crate::{
    dmabuf::{Dmabuf, Feedback, WeakDmabuf},
    geometry::{Point, Scale},
    outputs::Output,
    picking::{Pick, pixel_under},
    render::{
        self, Assets, OutputElement, Painted,
        glass::{self, Panes, Pictured},
        loupe,
        target::Target,
    },
    renderer,
    shell::output_area,
    state::Shell,
    window::WindowId,
};
#[cfg(test)]
use recovery::{MAX_RECOVERIES, RECOVERY_BACKOFFS, RECOVERY_WINDOW};

/// How long an unused capture glass cache stays alive per output.
const CAPTURE_PANES_IDLE: Duration = Duration::from_secs(30);
/// Idle quiet period before draining deferred released dmabufs at once,
/// keeping 1-per-frame msm `put_pages` pacing intact during active frames.
const IDLE_DRAIN_AFTER: Duration = Duration::from_millis(50);

#[derive(Default)]
struct CapturePanes(HashMap<String, (Panes, Instant)>);

impl CapturePanes {
    fn remove(&mut self, name: &str) {
        self.0.remove(name);
    }

    fn clear(&mut self) {
        self.0.clear();
    }

    fn clear_backdrops(&mut self) {
        for (panes, _) in self.0.values_mut() {
            panes.clear_backdrops();
        }
    }

    fn cleanup_at(&mut self, now: Instant) {
        self.0
            .retain(|_, (_, used)| now.saturating_duration_since(*used) < CAPTURE_PANES_IDLE);
        for (panes, _) in self.0.values_mut() {
            panes.let_go_of_spare(now);
        }
    }

    fn kept_until(&self) -> Option<Instant> {
        let idle_due = self
            .0
            .values()
            .map(|(_, used)| *used + CAPTURE_PANES_IDLE)
            .min();
        let spare_due = self
            .0
            .values()
            .filter_map(|(panes, _)| panes.spare_until())
            .min();
        [idle_due, spare_due].into_iter().flatten().min()
    }

    fn take_or_default(&mut self, name: &str) -> Panes {
        self.0
            .remove(name)
            .map_or_else(Panes::default, |(panes, _)| panes)
    }

    fn put(&mut self, name: String, panes: Panes, now: Instant) {
        self.0.insert(name, (panes, now));
    }
}

pub struct Gpu {
    pub renderer: Renderer,
    node: Option<DrmNode>,
    allocator: Option<gbm::Device<File>>,
    pub assets: Assets,
    targets: HashMap<WeakDmabuf, Texture>,
    /// Bounded cache of native-format offscreen render targets for `wl_shm`
    /// captures and region readbacks, avoiding per-frame allocations.
    capture_targets: capture::CaptureTargets,
    /// Persistent SDR glass pane caches for HDR screencasts and color picking,
    /// keyed by output name so glass backdrops are not recreated every frame.
    sdr_capture_panes: CapturePanes,
    /// Persistent glass pane caches for privacy-blackout captures, keyed by
    /// output name so blacked-out screencasts reuse blur pyramids across frames.
    blackout_capture_panes: CapturePanes,
    last_frame: Option<Instant>,
    #[cfg(test)]
    _test_lock: crate::renderer::TestVulkanGuard,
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
            capture_targets: capture::CaptureTargets::default(),
            sdr_capture_panes: CapturePanes::default(),
            blackout_capture_panes: CapturePanes::default(),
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

    /// Drops cached client render targets, capture render targets, and
    /// capture glass panes held on the current GPU device.
    pub fn drop_caches(&mut self) {
        self.targets.clear();
        self.capture_targets.clear();
        self.sdr_capture_panes.clear();
        self.blackout_capture_panes.clear();
    }

    /// Drops all cached offscreen capture render targets immediately.
    pub(crate) fn clear_capture_targets(&mut self) {
        self.capture_targets.clear();
    }

    /// Evicts cached offscreen capture render targets of `size` after a resize.
    pub(crate) fn evict_capture_target(&mut self, size: (i32, i32)) {
        self.capture_targets.evict_size(size);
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

    /// Earliest deadline for expiring capture glass caches, Vulkan spares,
    /// or draining in-flight GPU runs and released dmabufs at idle.
    pub(crate) fn kept_until(&self, now: Instant) -> Option<Instant> {
        let idle_at = self
            .last_frame
            .map(|last| last + IDLE_DRAIN_AFTER)
            .filter(|&due| due > now);
        let gpu_idle = (self.renderer.running() || self.renderer.has_released())
            .then(|| idle_at.unwrap_or(now + IDLE_DRAIN_AFTER));
        let spares_due = self
            .renderer
            .spares_until()
            .map(|due| idle_at.map_or(due, |idle| due.max(idle)));
        [
            self.sdr_capture_panes.kept_until(),
            self.blackout_capture_panes.kept_until(),
            self.capture_targets.until(),
            gpu_idle,
            spares_due,
        ]
        .into_iter()
        .flatten()
        .min()
    }

    /// Removes cached capture glass panes for a disconnected output.
    pub(crate) fn forget_output(&mut self, name: &str) {
        self.sdr_capture_panes.remove(name);
        self.blackout_capture_panes.remove(name);
    }

    /// Lets go of what the GPU finished with, and of the clients' buffers
    /// that are gone.
    pub fn cleanup(&mut self) {
        self.cleanup_at(Instant::now());
    }

    /// Same as [`Self::cleanup`] evaluated at `now`.
    pub(crate) fn cleanup_at(&mut self, now: Instant) {
        self.targets.retain(|dmabuf, _| !dmabuf.is_gone());
        self.capture_targets.evict_idle(now);
        self.sdr_capture_panes.cleanup_at(now);
        self.blackout_capture_panes.cleanup_at(now);
        self.renderer.cleanup();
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
        (output, target): (&Output, &Target),
        shell: &mut Shell,
        now: Instant,
        (clear, elements): ([f32; 4], &[OutputElement]),
        panes: &mut Panes,
    ) {
        let canvases = active_gauge_canvases(shell, now);
        for (surface, light) in glass::gauge(
            &mut self.renderer,
            (output, target),
            &canvases,
            clear,
            panes,
            elements,
        ) {
            crate::canvas::tell_behind(&surface, light);
        }
        let rows = |canvas: &WlSurface, at| shell.tinting_rows(output, at, canvas);
        for (surface, tint) in glass::tint(
            &mut self.renderer,
            (output, target),
            &canvases,
            (clear, elements),
            panes,
            rows,
        ) {
            crate::canvas::tell_tint(&surface, tint);
        }
    }

    fn with_sdr_capture_panes<R>(
        &mut self,
        output: &Output,
        now: Instant,
        draw: impl FnOnce(&mut Self, &mut Panes) -> R,
    ) -> R {
        let name = output.name();
        let mut panes = self.sdr_capture_panes.take_or_default(&name);
        let built = draw(self, &mut panes);
        self.sdr_capture_panes.put(name, panes, now);
        built
    }

    fn with_blackout_capture_panes<R>(
        &mut self,
        output: &Output,
        now: Instant,
        draw: impl FnOnce(&mut Self, &mut Panes) -> R,
    ) -> R {
        let name = output.name();
        let mut panes = self.blackout_capture_panes.take_or_default(&name);
        let built = draw(self, &mut panes);
        self.blackout_capture_panes.put(name, panes, now);
        built
    }

    pub(crate) fn clear_capture_glass_backdrops(&mut self) {
        self.sdr_capture_panes.clear_backdrops();
        self.blackout_capture_panes.clear_backdrops();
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
            self.measure_for_canvases(
                (output, target),
                shell,
                now,
                (clear, &painted.elements),
                panes,
            );
        }
        if !shell.desktop.glass {
            panes.clear_backdrops();
            glass::fallback_canvas_panes(
                &shell.canvases,
                &shell.desktop.look,
                &mut painted.elements,
            );
            let delta = glass::finish_canvas_corners(
                &mut self.renderer,
                &shell.canvases,
                &mut painted.elements,
            );
            painted.wallpaper = painted.wallpaper.saturating_add_signed(delta);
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
                id: panel.id,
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
        let (glazed, canvases) = glass_surfaces(shell, Some(now));
        let before = painted.elements.len();
        if shell.desktop.glass_apps_active_only {
            let suppressed: Vec<_> = shell
                .canvases
                .iter()
                .filter(|surface| !canvases.contains(surface))
                .cloned()
                .collect();
            glass::fallback_canvas_panes(&suppressed, &shell.desktop.look, &mut painted.elements);
            glass::finish_canvas_corners(&mut self.renderer, &suppressed, &mut painted.elements);
        }
        glass::frost(
            &mut self.renderer,
            glass::FrostScene {
                output,
                target,
                glazed: &glazed,
                canvases: &canvases,
                pictured: &pictured,
                clear,
                optics: glass::GlassOptics {
                    shell: shell.desktop.shell_optics,
                    app: shell.desktop.app_optics,
                },
                loupe_view,
            },
            panes,
            &mut painted.elements,
        );
        glass::finish_canvas_corners(&mut self.renderer, &shell.canvases, &mut painted.elements);
        let delta = painted.elements.len().cast_signed() - before.cast_signed();
        painted.wallpaper = painted.wallpaper.saturating_add_signed(delta);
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
}

fn surface_root(surface: &WlSurface) -> WlSurface {
    let mut root = surface.clone();
    for _ in 0..64 {
        let Some(parent) = crate::xdg::popup_of(&root).and_then(|popup| popup.parent()) else {
            break;
        };
        root = parent;
    }
    root
}

fn surface_lamp_warped(shell: &Shell, surface: &WlSurface, now: Instant) -> bool {
    let root = surface_root(surface);
    shell
        .window_by_surface(&root)
        .is_some_and(|window| window.lamp_warping(now))
}

pub(crate) fn active_gauge_canvases(shell: &Shell, now: Instant) -> Cow<'_, [WlSurface]> {
    let overview_open = shell.overview.is_some();
    if shell
        .overview
        .as_ref()
        .is_some_and(|overview| overview.animating(now))
    {
        return Cow::Owned(Vec::new());
    }
    let any_warped = shell.windows.iter().any(|window| window.lamp_warping(now));
    if !overview_open && !any_warped {
        return Cow::Borrowed(&shell.canvases);
    }
    Cow::Owned(
        shell
            .canvases
            .iter()
            .filter(|surface| {
                if overview_open && shell.window_by_surface(&surface_root(surface)).is_some() {
                    return false;
                }
                !any_warped || !surface_lamp_warped(shell, surface, now)
            })
            .cloned()
            .collect(),
    )
}

pub(crate) fn glass_surfaces(
    shell: &Shell,
    warped_at: Option<Instant>,
) -> (Cow<'_, [WlSurface]>, Cow<'_, [WlSurface]>) {
    let any_warped =
        warped_at.is_some_and(|now| shell.windows.iter().any(|window| window.lamp_warping(now)));
    if !shell.desktop.glass_apps_active_only && !any_warped {
        return (Cow::Borrowed(&shell.glazed), Cow::Borrowed(&shell.canvases));
    }
    let keep = |surfaces: &[WlSurface]| {
        Cow::Owned(
            surfaces
                .iter()
                .filter(|surface| {
                    !app_glass_suppressed(shell, surface)
                        && !warped_at.is_some_and(|now| surface_lamp_warped(shell, surface, now))
                })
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
    let root = surface_root(surface);
    shell
        .window_by_surface(&root)
        .is_some_and(|window| !window.activated)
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

#[cfg(test)]
mod tests;
