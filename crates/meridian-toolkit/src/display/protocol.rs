use std::{
    fs::File,
    os::unix::fs::FileExt,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

use rustix::event::{PollFd, PollFlags};
#[cfg(feature = "own-drawing")]
use wayland_client::protocol::wl_shm::WlShm;
use wayland_client::{
    Connection, Dispatch, DispatchError, EventQueue, Proxy, QueueHandle,
    backend::WaylandError,
    globals::{GlobalList, GlobalListContents},
    protocol::{
        wl_callback::{self, WlCallback},
        wl_compositor::WlCompositor,
        wl_output::WlOutput,
        wl_registry::{self, WlRegistry},
        wl_seat::WlSeat,
    },
};
use wayland_protocols::wp::linux_dmabuf::zv1::client::zwp_linux_dmabuf_v1::{
    self, ZwpLinuxDmabufV1,
};
use wayland_protocols::{
    wp::cursor_shape::v1::client::{
        wp_cursor_shape_device_v1::WpCursorShapeDeviceV1,
        wp_cursor_shape_manager_v1::WpCursorShapeManagerV1,
    },
    wp::input_timestamps::zv1::client::zwp_input_timestamps_manager_v1::ZwpInputTimestampsManagerV1,
    wp::keyboard_shortcuts_inhibit::zv1::client::zwp_keyboard_shortcuts_inhibit_manager_v1::ZwpKeyboardShortcutsInhibitManagerV1,
    wp::linux_dmabuf::zv1::client::zwp_linux_dmabuf_feedback_v1::{self, ZwpLinuxDmabufFeedbackV1},
    wp::pointer_constraints::zv1::client::zwp_pointer_constraints_v1::ZwpPointerConstraintsV1,
    wp::pointer_gestures::zv1::client::zwp_pointer_gestures_v1::ZwpPointerGesturesV1,
    wp::relative_pointer::zv1::client::zwp_relative_pointer_manager_v1::ZwpRelativePointerManagerV1,
    wp::text_input::zv3::client::zwp_text_input_manager_v3::ZwpTextInputManagerV3,
    xdg::{
        activation::v1::client::xdg_activation_v1::XdgActivationV1,
        dialog::v1::client::xdg_wm_dialog_v1::XdgWmDialogV1,
        foreign::zv2::client::{
            zxdg_exporter_v2::ZxdgExporterV2, zxdg_importer_v2::ZxdgImporterV2,
        },
        shell::client::xdg_wm_base::{self, XdgWmBase},
        system_bell::v1::client::xdg_system_bell_v1::XdgSystemBellV1,
        toplevel_drag::v1::client::{
            xdg_toplevel_drag_manager_v1::XdgToplevelDragManagerV1,
            xdg_toplevel_drag_v1::XdgToplevelDragV1,
        },
        toplevel_tag::v1::client::xdg_toplevel_tag_manager_v1::XdgToplevelTagManagerV1,
    },
};
use wayland_protocols_wlr::layer_shell::v1::client::zwlr_layer_shell_v1::ZwlrLayerShellV1;

#[cfg(feature = "own-drawing")]
use super::Error;
use super::{DmabufTranche, Heard};
#[cfg(feature = "own-drawing")]
use crate::{
    drawing::{self, OwnDrawing},
    error::ArcError,
};
use crate::{
    protocol::{
        app_menu::meridian_app_menu_manager_v1::MeridianAppMenuManagerV1,
        meridian_canvas_font_v1::{self, MeridianCanvasFontV1},
        meridian_canvas_manager_v1::MeridianCanvasManagerV1,
        meridian_canvas_timeline_v1::MeridianCanvasTimelineV1,
    },
    seat,
};

pub(super) fn bind_heard(globals: &GlobalList, handle: &QueueHandle<Heard>) -> Heard {
    let mut heard = Heard::with_globals(globals, handle);
    globals.contents().with_list(|listed| {
        for global in listed {
            if global.interface == WlSeat::interface().name {
                heard.bind_seat(globals.registry(), global.name, global.version, handle);
            } else if global.interface == WlOutput::interface().name {
                heard
                    .outputs
                    .bind(globals.registry(), global.name, global.version, handle);
            }
        }
    });
    heard
}

#[cfg(feature = "own-drawing")]
pub(super) fn own_drawing(
    globals: &GlobalList,
    compositor: &WlCompositor,
    queue: &mut EventQueue<Heard>,
    heard: &mut Heard,
    dmabuf: Option<&ZwpLinuxDmabufV1>,
    shm: Option<&WlShm>,
) -> Result<OwnDrawing, Error> {
    let handle = queue.handle();
    let feedback = dmabuf
        .filter(|dmabuf| dmabuf.version() >= 4)
        .map(|dmabuf| dmabuf.get_default_feedback(&handle, ()));
    let bound = drawing::Bound {
        compositor: compositor.clone(),
        shm: shm.cloned(),
        dmabuf: dmabuf.cloned(),
        fractional: globals.bind(&handle, 1..=1, ()).ok(),
        viewporter: globals.bind(&handle, 1..=1, ()).ok(),
        effects: {
            let blurs = Arc::new(AtomicBool::new(false));
            globals
                .bind(&handle, 1..=1, Arc::clone(&blurs))
                .ok()
                .map(|manager| (manager, blurs))
        },
        syncobj: globals.bind(&handle, 1..=1, ()).ok(),
        presentation: {
            let clock = Arc::default();
            globals
                .bind(&handle, 1..=2, Arc::clone(&clock))
                .ok()
                .map(|presentation| (presentation, clock))
        },
    };
    // The device and what blurs, as the compositor tells them.
    queue
        .roundtrip(heard)
        .map_err(|error| Error::Unanswered(ArcError::new(error)))?;
    if let Some(feedback) = feedback {
        feedback.destroy();
    }
    let offered: Vec<u64> = heard
        .offered
        .iter()
        .filter(|(fourcc, _)| *fourcc == drm_fourcc::DrmFourcc::Argb8888 as u32)
        .map(|&(_, modifier)| modifier)
        .collect();
    OwnDrawing::open(heard.main_device, bound, &offered, handle)
        .map_err(|error| Error::Drawing(ArcError::new(error)))
}

// Upper bound on compositor-supplied dmabuf format table size (16 MiB, 1M
// 16-byte entries) so a malformed size event cannot cause unbounded allocation.
const MAX_DMABUF_FORMAT_TABLE_BYTES: usize = 16 * 1024 * 1024;

fn read_dmabuf_format_table(fd: std::os::fd::OwnedFd, size: u32) -> Vec<(u32, u64)> {
    let Some(len) = usize::try_from(size)
        .ok()
        .filter(|&len| len <= MAX_DMABUF_FORMAT_TABLE_BYTES)
    else {
        tracing::warn!(
            "ignoring dmabuf format table of {size} bytes exceeding {MAX_DMABUF_FORMAT_TABLE_BYTES}"
        );
        return Vec::new();
    };
    let mut table = vec![0; len];
    match File::from(fd).read_exact_at(&mut table, 0) {
        Ok(()) => table
            .as_chunks::<16>()
            .0
            .iter()
            .map(|entry| {
                let (format, modifier) = entry.split_at(8);
                (
                    u32::from_ne_bytes([format[0], format[1], format[2], format[3]]),
                    u64::from_ne_bytes(modifier.try_into().unwrap_or_default()),
                )
            })
            .collect(),
        Err(error) => {
            tracing::warn!("cannot read the dmabuf format table: {error}");
            Vec::new()
        }
    }
}

impl Heard {
    pub(crate) fn record_dmabuf_format(&mut self, fourcc: u32, modifier: u64) {
        if self.offered_set.insert((fourcc, modifier)) {
            self.offered.push((fourcc, modifier));
        }
    }

    fn with_globals(globals: &GlobalList, handle: &QueueHandle<Self>) -> Self {
        let mut heard = Self::default();
        heard.outputs.manager = globals.bind(handle, 3..=3, ()).ok();
        heard.text_inputs = globals.bind(handle, 1..=2, ()).ok();
        heard.clipboard.manager = globals.bind(handle, 3..=3, ()).ok();
        heard.clipboard.primary_manager = globals.bind(handle, 1..=1, ()).ok();
        heard.session_lock = globals.bind(handle, 1..=1, ()).ok();
        heard.cursor_shapes = globals.bind(handle, 1..=1, ()).ok();
        heard.input_timestamps = globals.bind(handle, 1..=1, ()).ok();
        heard.pointer_constraints = globals.bind(handle, 1..=1, ()).ok();
        heard.pointer_gestures = globals.bind(handle, 1..=1, ()).ok();
        heard.relative_pointer = globals.bind(handle, 1..=1, ()).ok();
        heard.activation = globals.bind(handle, 1..=1, ()).ok();
        heard.system_bell = globals.bind(handle, 1..=1, ()).ok();
        heard.importer = globals.bind(handle, 1..=1, ()).ok();
        heard.exporter = globals.bind(handle, 1..=1, ()).ok();
        heard.dialogs = globals.bind(handle, 1..=1, ()).ok();
        heard.toplevel_drags = globals.bind(handle, 1..=1, ()).ok();
        heard.toplevel_tags = globals.bind(handle, 1..=1, ()).ok();
        heard.shortcuts_inhibit = globals.bind(handle, 1..=1, ()).ok();
        heard.haptics = globals.bind(handle, 1..=1, ()).ok();
        heard.app_menus = globals.bind(handle, 1..=1, ()).ok();
        heard
    }

    fn bind_seat(
        &mut self,
        registry: &WlRegistry,
        name: u32,
        version: u32,
        handle: &QueueHandle<Self>,
    ) {
        if version < *seat::VERSIONS.start() {
            return;
        }
        let seat = registry.bind::<WlSeat, _, _>(
            name,
            version.min(*seat::VERSIONS.end()),
            handle,
            Mutex::new(seat::Devices::for_global(name)),
        );
        if let Some(manager) = &self.text_inputs {
            seat::add_text_input(&seat, manager, handle);
        }
        self.clipboard.add_seat(&seat, handle);
        self.seats.push(seat);
    }

    fn remove_seat(&mut self, name: u32) {
        let Some(index) = self
            .seats
            .iter()
            .position(|seat| seat::global_name(seat) == Some(name))
        else {
            return;
        };
        let seat = self.seats.remove(index);
        self.clipboard.remove_seat(&seat.id());
        seat::release_seat(self, &seat);
        self.changed = true;
    }
}

/// Dispatches `queue` into `state` until `done`, waiting for the compositor
/// while there is nothing to dispatch.
///
/// Another thread reading the same connection can move events into the
/// queue between a look at it and a wait on the socket, and the wait would
/// then outlast them, for good while the compositor has nothing more to
/// say. So the queue is looked at again once a read is prepared: until
/// this read is done or let go of, no other completes.
pub(crate) fn dispatch_until<S>(
    connection: &Connection,
    queue: &mut EventQueue<S>,
    state: &mut S,
    done: impl Fn(&S) -> bool,
) -> Result<(), DispatchError> {
    loop {
        queue.dispatch_pending(state)?;
        if done(state) {
            return Ok(());
        }
        let need_flush = match connection.flush() {
            Ok(()) => false,
            Err(WaylandError::Io(error)) if error.kind() == std::io::ErrorKind::WouldBlock => true,
            Err(error) => return Err(error.into()),
        };
        let Some(guard) = connection.prepare_read() else {
            continue;
        };
        if queue.dispatch_pending(state)? > 0 || done(state) {
            continue;
        }
        let fd = guard.connection_fd();
        let events = if need_flush {
            PollFlags::IN | PollFlags::OUT
        } else {
            PollFlags::IN
        };
        let mut fds = [PollFd::new(&fd, events)];
        match rustix::event::poll(&mut fds, None) {
            Ok(_) | Err(rustix::io::Errno::INTR) => {}
            Err(error) => return Err(WaylandError::Io(error.into()).into()),
        }
        if fds[0]
            .revents()
            .intersects(PollFlags::IN | PollFlags::HUP | PollFlags::ERR)
        {
            match guard.read() {
                Ok(_) => {}
                Err(WaylandError::Io(error)) if error.kind() == std::io::ErrorKind::WouldBlock => {}
                Err(error) => {
                    queue.dispatch_pending(state)?;
                    if done(state) {
                        return Ok(());
                    }
                    return Err(error.into());
                }
            }
        } else {
            drop(guard);
        }
    }
}

impl Dispatch<WlCallback, Arc<AtomicBool>> for Heard {
    fn event(
        _: &mut Self,
        _: &WlCallback,
        event: wl_callback::Event,
        answered: &Arc<AtomicBool>,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_callback::Event::Done { .. } = event {
            answered.store(true, Ordering::Relaxed);
        }
    }
}

impl Dispatch<WlCallback, (Arc<crate::surface::Seen>, u64)> for Heard {
    fn event(
        heard: &mut Self,
        _: &WlCallback,
        event: wl_callback::Event,
        (seen, generation): &(Arc<crate::surface::Seen>, u64),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_callback::Event::Done { .. } = event
            && seen.told_shown(*generation)
        {
            heard.changed = true;
        }
    }
}

impl Dispatch<WlRegistry, GlobalListContents> for Heard {
    fn event(
        heard: &mut Self,
        registry: &WlRegistry,
        event: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        handle: &QueueHandle<Self>,
    ) {
        match event {
            wl_registry::Event::Global {
                name,
                interface,
                version,
            } => {
                if interface == WlSeat::interface().name {
                    heard.bind_seat(registry, name, version, handle);
                } else if interface == WlOutput::interface().name {
                    heard.outputs.bind(registry, name, version, handle);
                }
            }
            wl_registry::Event::GlobalRemove { name } => {
                heard.outputs_changed |= heard.outputs.remove(name);
                heard.remove_seat(name);
            }
            _ => {}
        }
    }
}

impl Dispatch<ZwpLinuxDmabufFeedbackV1, ()> for Heard {
    fn event(
        heard: &mut Self,
        _: &ZwpLinuxDmabufFeedbackV1,
        event: zwp_linux_dmabuf_feedback_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            zwp_linux_dmabuf_feedback_v1::Event::MainDevice { device } => {
                heard.main_device = device.try_into().ok().map(u64::from_ne_bytes);
            }
            zwp_linux_dmabuf_feedback_v1::Event::FormatTable { fd, size } => {
                // Each entry: the format, four bytes of padding, the modifier.
                heard.format_table = read_dmabuf_format_table(fd, size);
            }
            zwp_linux_dmabuf_feedback_v1::Event::TrancheTargetDevice { device } => {
                heard.tranche_target = device.try_into().ok().map(u64::from_ne_bytes);
            }
            zwp_linux_dmabuf_feedback_v1::Event::TrancheFlags {
                flags: wayland_client::WEnum::Value(flags),
            } => {
                heard.tranche_scanout =
                    flags.contains(zwp_linux_dmabuf_feedback_v1::TrancheFlags::Scanout);
            }
            zwp_linux_dmabuf_feedback_v1::Event::TrancheFormats { indices } => {
                for index in indices.as_chunks::<2>().0 {
                    let index = usize::from(u16::from_ne_bytes([index[0], index[1]]));
                    if let Some(&format) = heard.format_table.get(index) {
                        heard.record_dmabuf_format(format.0, format.1);
                        if !heard.tranche_formats.contains(&format) {
                            heard.tranche_formats.push(format);
                        }
                    }
                }
            }
            zwp_linux_dmabuf_feedback_v1::Event::TrancheDone => {
                let target_device = heard
                    .tranche_target
                    .take()
                    .or(heard.main_device)
                    .unwrap_or(0);
                let formats = std::mem::take(&mut heard.tranche_formats);
                let scanout = std::mem::take(&mut heard.tranche_scanout);
                heard.tranches.push(DmabufTranche {
                    target_device,
                    formats,
                    scanout,
                });
            }
            _ => {}
        }
    }
}

impl Dispatch<ZwpLinuxDmabufV1, ()> for Heard {
    fn event(
        heard: &mut Self,
        _: &ZwpLinuxDmabufV1,
        event: zwp_linux_dmabuf_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zwp_linux_dmabuf_v1::Event::Modifier {
            format,
            modifier_hi,
            modifier_lo,
        } = event
        {
            let modifier = (u64::from(modifier_hi) << 32) | u64::from(modifier_lo);
            heard.record_dmabuf_format(format, modifier);
        }
    }
}

impl Dispatch<MeridianCanvasFontV1, PathBuf> for Heard {
    fn event(
        _: &mut Self,
        _: &MeridianCanvasFontV1,
        event: meridian_canvas_font_v1::Event,
        path: &PathBuf,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let meridian_canvas_font_v1::Event::Failed { reason } = event else {
            return;
        };
        tracing::warn!("the compositor cannot read {}: {reason}", path.display());
    }
}

wayland_client::delegate_noop!(Heard: ignore MeridianCanvasManagerV1);
wayland_client::delegate_noop!(Heard: ignore WlCompositor);
wayland_client::delegate_noop!(Heard: ignore ZwlrLayerShellV1);
wayland_client::delegate_noop!(Heard: ignore MeridianCanvasTimelineV1);
wayland_client::delegate_noop!(Heard: ignore ZwpTextInputManagerV3);
wayland_client::delegate_noop!(Heard: ignore WpCursorShapeManagerV1);
wayland_client::delegate_noop!(Heard: ignore ZwpPointerGesturesV1);
wayland_client::delegate_noop!(Heard: ignore ZwpInputTimestampsManagerV1);
wayland_client::delegate_noop!(Heard: ignore WpCursorShapeDeviceV1);
wayland_client::delegate_noop!(Heard: ignore XdgActivationV1);
wayland_client::delegate_noop!(Heard: ignore XdgSystemBellV1);
wayland_client::delegate_noop!(Heard: ignore ZxdgImporterV2);
wayland_client::delegate_noop!(Heard: ignore ZxdgExporterV2);
wayland_client::delegate_noop!(Heard: ignore XdgWmDialogV1);
wayland_client::delegate_noop!(Heard: ignore XdgToplevelDragManagerV1);
wayland_client::delegate_noop!(Heard: ignore XdgToplevelDragV1);
wayland_client::delegate_noop!(Heard: ignore XdgToplevelTagManagerV1);
wayland_client::delegate_noop!(Heard: ignore ZwpKeyboardShortcutsInhibitManagerV1);
wayland_client::delegate_noop!(Heard: ignore ZwpPointerConstraintsV1);
wayland_client::delegate_noop!(Heard: ignore ZwpRelativePointerManagerV1);
wayland_client::delegate_noop!(Heard: ignore MeridianAppMenuManagerV1);

impl Dispatch<XdgWmBase, ()> for Heard {
    fn event(
        _: &mut Self,
        wm_base: &XdgWmBase,
        event: xdg_wm_base::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_wm_base::Event::Ping { serial } = event {
            wm_base.pong(serial);
        }
    }
}

pub(super) const CANVAS_MIN_VERSION: u32 = meridian_canvas::WIRE_PROTOCOL_VERSION;
pub(super) const CANVAS_MAX_VERSION: u32 = 20;

pub(super) fn negotiated_canvas_version(advertised: u32) -> Option<u32> {
    (advertised >= CANVAS_MIN_VERSION).then(|| advertised.min(CANVAS_MAX_VERSION))
}

pub(super) fn bind_canvas_manager(
    globals: &GlobalList,
    handle: &QueueHandle<Heard>,
) -> Option<MeridianCanvasManagerV1> {
    let advertised = globals.contents().with_list(|list| {
        list.iter()
            .find(|global| global.interface == "meridian_canvas_manager_v1")
            .map(|global| global.version)
    })?;
    let Some(version) = negotiated_canvas_version(advertised) else {
        tracing::warn!(
            "compositor meridian_canvas_manager_v1 v{advertised} is older than required wire v{CANVAS_MIN_VERSION}; falling back to own drawing"
        );
        return None;
    };
    globals.bind(handle, version..=version, ()).ok()
}
