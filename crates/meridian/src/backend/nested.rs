//! Outputs that are windows of another compositor, the host: drawn on the
//! GPU into buffers the host is handed, or in software and copied into
//! memory shared with it, with the input it sends them.

use std::{fs::OpenOptions, io, time::Instant};

use anyhow::{Context, anyhow};
use calloop::{Interest, LoopHandle, Mode as Trigger, PostAction, generic::Generic};
use meridian_kms::{Format, drm::buffer::DrmFourcc};
use meridian_vulkan::Texture;
use tracing::{info, warn};
use wayland_client::{
    Connection, EventQueue, backend::WaylandError, globals::registry_queue_init,
    protocol::wl_surface::WlSurface,
};
use wayland_protocols::xdg::{
    decoration::zv1::client::zxdg_toplevel_decoration_v1::{self, ZxdgToplevelDecorationV1},
    shell::client::{xdg_surface::XdgSurface, xdg_toplevel::XdgToplevel},
};

use self::{
    buffers::{Allocation, Buffers, Picture, Shared, checked_shm_layout},
    host::{Host, Said},
};
use super::{
    Backend,
    gpu::{Capture, Gpu},
};
use crate::{
    geometry::{Logical, Physical, Point, Rectangle, Size, Transform},
    keyboard::KeyOrigin,
    outputs::{Change, Mode, Output, PhysicalProperties, Setting, Subpixel},
    render::{OutputElement, glass::Panes, target::Target},
    scene::{self, Tracker},
    seat::keyboard::Keycode,
    shell::output_area,
    state::{Shell, State},
};

mod buffers;
mod host;

const DEFAULT_SIZE: (i32, i32) = (1280, 720);
const REFRESH_MILLIHERTZ: i32 = 60_000;

const COLOR_FORMATS: [DrmFourcc; 2] = [DrmFourcc::Argb8888, DrmFourcc::Xrgb8888];

pub struct Nested {
    pub gpu: Gpu,
    connection: Connection,
    queue: EventQueue<Host>,
    host: Host,
    allocation: Allocation,
    screens: Vec<Screen>,
    made: u32,
}

struct Screen {
    id: u32,
    output: Output,
    surface: WlSurface,
    xdg_surface: XdgSurface,
    toplevel: XdgToplevel,
    decoration: Option<ZxdgToplevelDecorationV1>,
    buffers: Buffers,
    damage: Tracker<Texture>,
    /// The host has said how the window is to be, so it may be drawn.
    configured: bool,
    queued: bool,
    shown_lock: Option<u64>,
    captures: Vec<Capture>,
    panes: Panes,
}

impl Nested {
    /// Has every window drawn again in full.
    pub fn forget_contents(&mut self) {
        for screen in &mut self.screens {
            screen.damage.reset();
        }
    }

    /// Drops every GPU texture and cached backdrop held across nested windows.
    pub fn drop_gpu_caches(&mut self) {
        for screen in &mut self.screens {
            screen.buffers.drop_gpu_caches();
            screen.damage.reset();
            screen.panes.clear();
            for capture in screen.captures.drain(..) {
                capture.fail("the GPU reset");
            }
        }
        self.gpu.drop_caches();
    }

    /// Recreates the Vulkan renderer and buffer allocator after a device loss.
    pub fn recover_gpu(&mut self, software_only: bool) -> anyhow::Result<()> {
        self.drop_gpu_caches();
        let gpu = if software_only {
            Gpu::vulkan(None)?
        } else {
            Gpu::any()?
        };
        let allocation = match gpu.node() {
            Some(node) if self.host.dmabuf.is_some() => shared_on(node, &gpu, &self.host)?,
            _ => Allocation::Memory,
        };
        self.gpu = gpu;
        self.allocation = allocation;
        Ok(())
    }

    /// What each display keeps of the glass on it.
    pub fn panes(&self) -> impl Iterator<Item = &crate::render::glass::Panes> {
        self.screens.iter().map(|screen| &screen.panes)
    }

    pub fn panes_mut(&mut self) -> impl Iterator<Item = &mut crate::render::glass::Panes> {
        self.screens.iter_mut().map(|screen| &mut screen.panes)
    }

    pub fn outputs(&self) -> impl Iterator<Item = &Output> {
        self.screens.iter().map(|screen| &screen.output)
    }

    /// Connects to the host compositor and draws with the first GPU, the
    /// host's events handled on `handle`.
    pub fn new(handle: &LoopHandle<'static, State>) -> anyhow::Result<Self> {
        let connection = Connection::connect_to_env().context("connecting to the host")?;
        let (globals, mut queue) =
            registry_queue_init::<Host>(&connection).context("listing the host's globals")?;
        let mut host = Host::bind(&globals, &queue.handle())?;
        queue
            .roundtrip(&mut host)
            .context("asking the host which buffers it takes")?;

        let gpu = Gpu::any()?;
        let allocation = match gpu.node() {
            Some(node) if host.dmabuf.is_some() => shared_on(node, &gpu, &host)?,
            _ => {
                info!("drawing in software, copied into windows of the host");
                Allocation::Memory
            }
        };

        let fd = connection
            .backend()
            .poll_fd()
            .try_clone_to_owned()
            .context("watching the host")?;
        handle
            .insert_source(
                Generic::new(fd, Interest::READ, Trigger::Level),
                |_, _, state: &mut State| {
                    state.nested_heard();
                    Ok(PostAction::Continue)
                },
            )
            .map_err(|error| anyhow!("watching the host: {}", error.error))?;

        Ok(Self {
            gpu,
            connection,
            queue,
            host,
            allocation,
            screens: Vec::new(),
            made: 0,
        })
    }

    /// Opens a window on the host of the given size, or a default one, as
    /// an output named `name` or numbered.
    pub fn add_output(&mut self, size: Option<Size<i32, Physical>>, name: Option<&str>) -> Output {
        self.made += 1;
        let id = self.made;
        let size = size.unwrap_or_else(|| DEFAULT_SIZE.into());
        let name = name.map_or_else(|| format!("WL-{id}"), str::to_owned);
        let output = Output::new(
            name.clone(),
            PhysicalProperties {
                size: (0, 0).into(),
                subpixel: Subpixel::Unknown,
                make: String::new(),
                model: String::new(),
                serial_number: String::new(),
            },
        );
        let mode = Mode {
            size,
            refresh: REFRESH_MILLIHERTZ,
        };
        output.add_mode(mode);
        output.change_current_state(Some(mode), Some(Transform::Normal), None, None);
        output.set_preferred(mode);

        let host = &self.host;
        let surface = host.compositor.create_surface(&host.queue, id);
        let xdg_surface = host.wm_base.get_xdg_surface(&surface, &host.queue, id);
        let toplevel = xdg_surface.get_toplevel(&host.queue, id);
        toplevel.set_app_id("meridian".to_owned());
        toplevel.set_title(name);
        let decoration = host.decorations.as_ref().map(|decorations| {
            let decoration = decorations.get_toplevel_decoration(&toplevel, &host.queue, ());
            decoration.set_mode(zxdg_toplevel_decoration_v1::Mode::ServerSide);
            decoration
        });
        surface.commit();
        self.flush();

        self.screens.push(Screen {
            id,
            damage: Tracker::default(),
            output: output.clone(),
            surface,
            xdg_surface,
            toplevel,
            decoration,
            buffers: Buffers::new((size.w.unsigned_abs(), size.h.unsigned_abs())),
            configured: false,
            queued: false,
            shown_lock: None,
            captures: Vec::new(),
            panes: Panes::default(),
        });
        output
    }

    /// Closes the window showing an output.
    pub fn remove_output(&mut self, output: &Output) {
        self.screens.retain(|screen| screen.output != *output);
        self.flush();
    }

    /// Validates that `output` exists and can accept `mode` without mutating state.
    pub fn check_mode(&self, output: &Output, mode: Mode) -> anyhow::Result<()> {
        if !self.screens.iter().any(|screen| screen.output == *output) {
            return Err(anyhow!("{} is gone", output.name()));
        }
        if matches!(self.allocation, Allocation::Memory) {
            let size = (mode.size.w.unsigned_abs(), mode.size.h.unsigned_abs());
            checked_shm_layout(size)?;
        }
        Ok(())
    }

    /// Draws an output at any size: its window takes the size of what is
    /// drawn into it.
    pub fn set_mode(&mut self, output: &Output, mode: Mode) -> anyhow::Result<()> {
        self.check_mode(output, mode)?;
        let screen = self
            .screens
            .iter_mut()
            .find(|screen| screen.output == *output)
            .ok_or_else(|| anyhow!("{} is gone", output.name()))?;
        output.add_mode(mode);
        screen
            .buffers
            .resize((mode.size.w.unsigned_abs(), mode.size.h.unsigned_abs()));
        Ok(())
    }

    /// Whether a frame waits for the host to show an output's window.
    pub fn awaits_frame_on(&self, output: &Output) -> bool {
        self.screens
            .iter()
            .any(|screen| screen.output == *output && screen.queued)
    }

    pub fn lock_presented(&self, output: &Output, lock_id: u64) -> bool {
        self.screens
            .iter()
            .find(|screen| screen.output == *output)
            .is_none_or(|screen| !screen.configured || screen.shown_lock == Some(lock_id))
    }

    pub fn capture(&mut self, output: &Output, capture: Capture) {
        match self
            .screens
            .iter_mut()
            .find(|screen| screen.output == *output)
        {
            Some(screen) => screen.captures.push(capture),
            None => capture.fail("the output is gone"),
        }
    }

    /// Hands every window that shows what it did and has shown its last
    /// frame a new one, and hands out the pictures waiting for a frame.
    /// The outputs whose picture changed.
    pub fn render(&mut self, shell: &mut Shell, now: Instant) -> Vec<Output> {
        let mut changed = Vec::new();
        for screen in &mut self.screens {
            if !shell.outputs.contains(&screen.output) || shell.unlit.contains(&screen.output) {
                for capture in screen.captures.drain(..) {
                    capture.fail("the output is turned off");
                }
                continue;
            }
            let painted = self.gpu.output_elements(
                &screen.output,
                &Target::SDR,
                shell,
                now,
                true,
                &mut screen.panes,
            );
            let clear = shell.desktop.look.wallpaper.primary;
            let view = shell.loupe_view(&screen.output, now);
            let lock_id = shell.opaque_lock_on(&screen.output, now);
            if screen.configured && !screen.queued {
                if lock_id.is_some_and(|id| screen.shown_lock != Some(id)) {
                    screen.damage.reset();
                }
                if screen.draw(
                    &mut self.gpu,
                    &self.host,
                    &self.allocation,
                    painted.elements.clone(),
                    clear,
                    view,
                ) {
                    if let Some(id) = lock_id {
                        screen.shown_lock = Some(id);
                    }
                    changed.push(screen.output.clone());
                }
            }
            self.gpu.hand_out(
                &mut screen.captures,
                &screen.output,
                &Target::SDR,
                shell,
                now,
                &painted,
                None,
            );
        }
        self.flush();
        changed
    }

    fn listen(&mut self) -> Result<Vec<Said>, WaylandError> {
        if let Some(guard) = self.queue.prepare_read() {
            match guard.read() {
                Ok(_) => {}
                Err(WaylandError::Io(error)) if error.kind() == io::ErrorKind::WouldBlock => {}
                Err(error) => return Err(error),
            }
        }
        self.queue
            .dispatch_pending(&mut self.host)
            .map_err(|error| WaylandError::Io(io::Error::other(error)))?;
        self.flush();
        Ok(std::mem::take(&mut self.host.said))
    }

    fn flush(&self) {
        match self.connection.flush() {
            Ok(()) => {}
            Err(WaylandError::Io(error)) if error.kind() == io::ErrorKind::WouldBlock => {}
            Err(error) => warn!("the host is not listening: {error}"),
        }
    }

    fn screen(&mut self, window: u32) -> Option<&mut Screen> {
        self.screens.iter_mut().find(|screen| screen.id == window)
    }
}

impl Screen {
    fn draw(
        &mut self,
        gpu: &mut Gpu,
        host: &Host,
        allocation: &Allocation,
        elements: Vec<OutputElement>,
        clear: [f32; 4],
        view: Option<scene::View>,
    ) -> bool {
        let (index, age) = match self
            .buffers
            .acquire(gpu, allocation, |picture| host.buffer(picture))
        {
            Ok(Some(acquired)) => acquired,
            Ok(None) => return false,
            Err(error) => {
                if !gpu.renderer.device_lost() {
                    warn!("no buffer to draw {} into: {error}", self.output.name());
                }
                return false;
            }
        };
        let target = match &self.buffers.slot(index).picture {
            Picture::Dmabuf(dmabuf) => match gpu.target(dmabuf) {
                Ok(target) => target,
                Err(error) => {
                    if !error.is_device_lost() {
                        warn!("{} cannot be drawn into: {error}", self.output.name());
                    }
                    return false;
                }
            },
            Picture::Memory(shared) => shared.texture.clone(),
        };
        let transform = self.output.current_transform();
        let (width, height) = target.size();
        let raw_size = Size::from((width.cast_signed(), height.cast_signed()));
        let size = transform.transform_size(raw_size);
        self.damage.set_transform(transform);
        let drawn = self.damage.frame_view(elements, size, age, clear, view);
        if drawn.is_empty() {
            return false;
        }
        let buffer_damage = damage_in_buffer(&drawn.damage, raw_size, transform);
        // The host waits for the run to end through the buffer's own fence.
        let rendered = gpu
            .renderer
            .frame(&target, (width, height))
            .and_then(|mut frame| {
                scene::draw_view(&mut frame, &drawn, size, transform, clear, view)?;
                frame.finish()
            });
        let copied = match (&rendered, &mut self.buffers.slot_mut(index).picture) {
            (Ok(_), Picture::Memory(shared)) => copy_out(gpu, shared, &buffer_damage),
            _ => Ok(()),
        };
        if let Err(error) = rendered {
            if !error.is_device_lost() {
                warn!("{} could not be drawn: {error}", self.output.name());
            }
            self.damage.reset();
            return false;
        }
        if let Err(error) = copied {
            if !gpu.renderer.device_lost() {
                warn!("{} could not be handed over: {error}", self.output.name());
            }
            self.damage.reset();
            return false;
        }
        let slot = self.buffers.slot(index);
        self.surface.attach(Some(&slot.buffer), 0, 0);
        for rect in buffer_damage {
            self.surface
                .damage_buffer(rect.loc.x, rect.loc.y, rect.size.w, rect.size.h);
        }
        self.surface.frame(&host.queue, self.id);
        self.surface.commit();
        self.buffers.committed(index);
        self.queued = true;
        true
    }
}

fn shared_on(
    node: meridian_kms::drm::node::DrmNode,
    gpu: &Gpu,
    host: &Host,
) -> anyhow::Result<Allocation> {
    let path = node
        .dev_path()
        .ok_or_else(|| anyhow!("the GPU's render node has no path"))?;
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .open(&path)
        .with_context(|| format!("opening {}", path.display()))?;
    let device = gbm::Device::new(file).context("allocating on the GPU")?;
    let rendered = gpu.render_formats();
    let (format, modifiers) = COLOR_FORMATS
        .into_iter()
        .find_map(|code| {
            let fourcc = code as u32;
            let modifiers: Vec<u64> = host
                .formats
                .iter()
                .filter(|&&(format, _)| format == fourcc)
                .map(|&(_, modifier)| modifier)
                .filter(|&modifier| rendered.contains(&Format { fourcc, modifier }))
                .collect();
            (!modifiers.is_empty()).then_some((code, modifiers))
        })
        .ok_or_else(|| anyhow!("the host takes no buffers the GPU draws"))?;
    info!(gpu = %path.display(), ?format, "drawing into windows of the host");
    Ok(Allocation::Gpu {
        device,
        fourcc: format as u32,
        modifiers,
    })
}

fn damage_in_buffer(
    damage: &[Rectangle<i32, Physical>],
    raw_size: Size<i32, Physical>,
    transform: Transform,
) -> Vec<Rectangle<i32, Physical>> {
    let shown = transform.transform_size(raw_size);
    let whole = Rectangle::from_size(raw_size);
    let inverse = transform.invert();
    damage
        .iter()
        .filter_map(|&rect| {
            whole
                .intersection(inverse.transform_rect_in(rect, &shown))
                .filter(|rect| !rect.is_empty())
        })
        .collect()
}

fn copy_out(
    gpu: &mut Gpu,
    shared: &mut Shared,
    buffer_damage: &[Rectangle<i32, Physical>],
) -> io::Result<()> {
    let Some(bounds) = buffer_damage.iter().copied().reduce(Rectangle::merge) else {
        return Ok(());
    };
    let mut image = crate::renderer::read(&mut gpu.renderer, &shared.texture, bounds)
        .map_err(io::Error::other)?;
    crate::renderer::rgba_to_bgra_in_place(&mut image.pixels, false);
    let (x, y) = (
        bounds.loc.x.max(0).cast_unsigned() as usize,
        bounds.loc.y.max(0).cast_unsigned() as usize,
    );
    shared.write_region((x, y), image.width as usize, &image.pixels);
    Ok(())
}

impl Drop for Screen {
    fn drop(&mut self) {
        if let Some(decoration) = &self.decoration {
            decoration.destroy();
        }
        self.toplevel.destroy();
        self.xdg_surface.destroy();
        self.surface.destroy();
    }
}

impl State {
    fn nested(&mut self) -> Option<&mut Nested> {
        match &mut self.backend {
            Backend::Nested(nested) => Some(nested),
            Backend::Headless(_) | Backend::Tty(_) => None,
        }
    }

    fn nested_heard(&mut self) {
        let Some(nested) = self.nested() else {
            return;
        };
        let said = match nested.listen() {
            Ok(said) => said,
            Err(error) => {
                warn!("the host is gone: {error}");
                self.stop();
                return;
            }
        };
        for event in said {
            self.nested_said(event);
        }
    }

    fn nested_said(&mut self, event: Said) {
        match event {
            Said::Configured { window, size } => self.nested_configured(window, size),
            Said::Closed(window) => self.nested_closed(window),
            Said::Shown(window) => {
                if let Some(screen) = self.nested().and_then(|nested| nested.screen(window)) {
                    screen.queued = false;
                }
            }
            Said::Released(buffer) => {
                if let Some(nested) = self.nested() {
                    for screen in &mut nested.screens {
                        screen.buffers.released(&buffer);
                    }
                }
            }
            Said::PointerDevice(true) => self.add_pointer(),
            Said::PointerDevice(false) => self.remove_pointer(),
            Said::Touchscreen(true) => self.add_touchscreen(),
            Said::Touchscreen(false) => self.remove_touchscreen(),
            Said::Pointer { window, at, time } => {
                if let Some(at) = self.nested_at(window, at) {
                    self.pointer_device_used();
                    self.pointer_moved(at, time);
                }
            }
            Said::Button {
                button,
                state,
                time,
            } => {
                self.pointer_device_used();
                self.pointer_button(button, state, time);
            }
            Said::Scroll(frame) => {
                self.pointer_device_used();
                self.pointer_scrolled(frame);
            }
            Said::Key { key, state, time } => {
                self.key(Keycode::new(key + 8), state, time, KeyOrigin::Local);
            }
            Said::TouchDown {
                window,
                finger,
                at,
                time,
            } => {
                if let Some(at) = self.nested_at(window, at) {
                    self.touch_down(finger, at, time);
                }
            }
            Said::TouchMotion {
                window,
                finger,
                at,
                time,
            } => {
                if let Some(at) = self.nested_at(window, at) {
                    self.touch_moved(finger, at, time);
                }
            }
            Said::TouchUp { finger, time } => self.touch_up(finger, time),
            Said::TouchShape {
                finger,
                major,
                minor,
            } => self.touch_shape_of(finger, major, minor),
            Said::TouchOrientation {
                finger,
                orientation,
            } => self.touch_orientation_of(finger, orientation),
            Said::TouchCancel(fingers) => self.touch_cancelled_many(&fingers),
            Said::TouchFrame => self.touch_frame(),
        }
    }

    fn nested_configured(&mut self, window: u32, size: Option<Size<i32, Physical>>) {
        let Some(screen) = self.nested().and_then(|nested| nested.screen(window)) else {
            return;
        };
        screen.configured = true;
        let output = screen.output.clone();
        let Some(size) =
            size.filter(|&size| output.current_mode().map(|mode| mode.size) != Some(size))
        else {
            return;
        };
        let change = Change {
            mode: Some(Mode {
                size,
                refresh: REFRESH_MILLIHERTZ,
            }),
            ..Change::default()
        };
        if let Err(error) =
            self.configure_outputs(vec![(output.clone(), Setting::Enabled(change))], false)
        {
            warn!("{} does not follow its window: {error}", output.name());
        }
    }

    fn nested_closed(&mut self, window: u32) {
        let Some(nested) = self.nested() else {
            return;
        };
        let Some(output) = nested
            .screens
            .iter()
            .find(|screen| screen.id == window)
            .map(|screen| screen.output.clone())
        else {
            return;
        };
        nested.remove_output(&output);
        let empty = nested.screens.is_empty();
        self.output_unplugged(&output);
        if empty {
            info!("the last window closed");
            self.stop();
        }
    }

    fn nested_at(&mut self, window: u32, at: Point<f64, Physical>) -> Option<Point<f64, Logical>> {
        let output = self.nested()?.screen(window)?.output.clone();
        let size = output.current_mode()?.size.to_f64();
        let area = output_area(&output).to_f64();
        Some(area.loc + Point::from((at.x * area.size.w / size.w, at.y * area.size.h / size.h)))
    }
}

#[cfg(test)]
mod tests;
