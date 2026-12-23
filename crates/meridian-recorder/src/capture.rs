//! What is recorded, copied out of the compositor over
//! ext-image-copy-capture a frame at a time. The compositor answers a frame
//! only once the source has changed, so a still screen costs nothing.

use std::{collections::VecDeque, fs::File, io, os::fd::AsFd, time::Duration};

use meridian_media::gpu::Planes;
use rustix::event::{PollFd, PollFlags, Timespec};
use wayland_client::{
    Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum,
    backend::WaylandError,
    delegate_noop,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{
        wl_buffer::WlBuffer,
        wl_output::{self, Transform, WlOutput},
        wl_registry::{self, WlRegistry},
        wl_shm::{self, WlShm},
        wl_shm_pool::WlShmPool,
    },
};
use wayland_protocols::{
    ext::{
        foreign_toplevel_list::v1::client::{
            ext_foreign_toplevel_handle_v1::{self, ExtForeignToplevelHandleV1},
            ext_foreign_toplevel_list_v1::{self, ExtForeignToplevelListV1},
        },
        image_capture_source::v1::client::{
            ext_foreign_toplevel_image_capture_source_manager_v1::ExtForeignToplevelImageCaptureSourceManagerV1,
            ext_image_capture_source_v1::ExtImageCaptureSourceV1,
            ext_output_image_capture_source_manager_v1::ExtOutputImageCaptureSourceManagerV1,
        },
        image_copy_capture::v1::client::{
            ext_image_copy_capture_frame_v1::{self, ExtImageCopyCaptureFrameV1, FailureReason},
            ext_image_copy_capture_manager_v1::{ExtImageCopyCaptureManagerV1, Options},
            ext_image_copy_capture_session_v1::{self, ExtImageCopyCaptureSessionV1},
        },
    },
    wp::linux_dmabuf::zv1::client::{
        zwp_linux_buffer_params_v1::{self, ZwpLinuxBufferParamsV1},
        zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1,
    },
};

#[derive(Debug, thiserror::Error)]
pub enum CaptureError {
    #[error("cannot reach the compositor: {0}")]
    Connect(String),
    #[error("the compositor lacks {0}")]
    Missing(&'static str),
    #[error("there is no display named {0}")]
    NoDisplay(String),
    #[error("there is no window {0}")]
    NoWindow(String),
    #[error("lost the compositor")]
    Lost,
    #[error("the compositor offers no buffer this can record from")]
    NoBuffer,
}

/// What to record.
#[derive(Debug, Clone)]
pub enum Source {
    /// A display, by its connector name.
    Output(String),
    /// A window, by its ext-foreign-toplevel-list identifier.
    Window(String),
}

/// The buffers the compositor copies the source into, as it last said.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Constraints {
    pub width: u32,
    pub height: u32,
    pub shm: Vec<wl_shm::Format>,
    /// The GPU dmabufs are made on, by its device number.
    pub device: Option<u64>,
    /// Formats by their fourcc, with the modifiers of each.
    pub dmabuf: Vec<(u32, Vec<u64>)>,
}

/// What happened while waiting.
#[derive(Debug)]
pub enum CaptureEvent {
    /// The frame is in its buffer, turned this way, as shown at this time
    /// of the monotonic clock.
    Ready(Transform, Option<Duration>),
    /// The frame was not copied, to be asked again.
    Failed,
    /// The buffers must be made anew.
    Constraints(Constraints),
    /// The source is gone: the display unplugged, the window closed.
    Stopped,
    /// Termination requested via `SIGTERM` or `SIGINT`.
    Signal,
    /// Standard input can be read, or is closed.
    Input,
    /// Nothing before the time was up.
    Nothing,
}

enum QueuedEvent {
    Frame { serial: u64, event: FrameOutcome },
    Constraints(Constraints),
    Stopped,
}

enum FrameOutcome {
    Ready(Transform, Option<Duration>),
    Failed,
}

pub struct Capture {
    connection: Connection,
    queue: EventQueue<State>,
    state: State,
    shm: WlShm,
    dmabuf: Option<ZwpLinuxDmabufV1>,
    session: ExtImageCopyCaptureSessionV1,
    frame: Option<(u64, ExtImageCopyCaptureFrameV1)>,
    next_serial: u64,
}

#[derive(Default)]
struct State {
    outputs: Vec<(WlOutput, String)>,
    toplevels: Vec<(ExtForeignToplevelHandleV1, String)>,
    listed: bool,
    pending: Constraints,
    heard: VecDeque<QueuedEvent>,
    frame_meta: Option<(u64, Option<Transform>, Option<Duration>)>,
}

impl State {
    fn set_frame_transform(&mut self, serial: u64, transform: Transform) {
        match &mut self.frame_meta {
            Some((current, stored, _)) if *current == serial => *stored = Some(transform),
            meta => *meta = Some((serial, Some(transform), None)),
        }
    }

    fn set_frame_shown(&mut self, serial: u64, shown: Duration) {
        match &mut self.frame_meta {
            Some((current, _, stored)) if *current == serial => *stored = Some(shown),
            meta => *meta = Some((serial, None, Some(shown))),
        }
    }

    fn take_frame_meta(&mut self, serial: u64) -> (Transform, Option<Duration>) {
        match self.frame_meta.take() {
            Some((current, transform, shown)) if current == serial => {
                (transform.unwrap_or(Transform::Normal), shown)
            }
            other => {
                self.frame_meta = other;
                (Transform::Normal, None)
            }
        }
    }

    fn push_frame_ready(&mut self, serial: u64, transform: Transform, shown: Option<Duration>) {
        self.heard.push_back(QueuedEvent::Frame {
            serial,
            event: FrameOutcome::Ready(transform, shown),
        });
    }

    fn push_frame_failed(&mut self, serial: u64, stopped: bool) {
        if stopped {
            self.heard.push_back(QueuedEvent::Stopped);
        } else {
            self.heard.push_back(QueuedEvent::Frame {
                serial,
                event: FrameOutcome::Failed,
            });
        }
    }

    fn pop_heard(&mut self, active_serial: &mut Option<u64>) -> Option<CaptureEvent> {
        while let Some(queued) = self.heard.pop_front() {
            match queued {
                QueuedEvent::Constraints(constraints) => {
                    *active_serial = None;
                    return Some(CaptureEvent::Constraints(constraints));
                }
                QueuedEvent::Stopped => return Some(CaptureEvent::Stopped),
                QueuedEvent::Frame { serial, event } => {
                    if *active_serial != Some(serial) {
                        continue;
                    }
                    *active_serial = None;
                    return Some(match event {
                        FrameOutcome::Ready(transform, shown) => {
                            CaptureEvent::Ready(transform, shown)
                        }
                        FrameOutcome::Failed => CaptureEvent::Failed,
                    });
                }
            }
        }
        None
    }
}

impl Capture {
    /// Opens a capture session on `source`, the pointer drawn in.
    ///
    /// # Errors
    /// When there is no compositor, it cannot capture or has no such
    /// source.
    pub fn open(source: &Source) -> Result<Option<(Self, Constraints)>, CaptureError> {
        let connection = Connection::connect_to_env()
            .map_err(|error| CaptureError::Connect(error.to_string()))?;
        let (globals, mut queue) = registry_queue_init::<State>(&connection)
            .map_err(|error| CaptureError::Connect(error.to_string()))?;
        let handle = queue.handle();
        let mut state = State::default();
        for global in globals.contents().clone_list() {
            if global.interface == WlOutput::interface().name {
                let output =
                    globals
                        .registry()
                        .bind(global.name, global.version.min(4), &handle, ());
                state.outputs.push((output, String::new()));
            }
        }
        let shm: WlShm = globals
            .bind(&handle, 1..=1, ())
            .map_err(|_| CaptureError::Missing("wl_shm"))?;
        // Past version 3 it would list its formats in a table this does not
        // read.
        let dmabuf = globals.bind(&handle, 3..=4, ()).ok();
        let copy: ExtImageCopyCaptureManagerV1 = globals
            .bind(&handle, 1..=1, ())
            .map_err(|_| CaptureError::Missing("ext_image_copy_capture_manager_v1"))?;

        let capture_source: ExtImageCaptureSourceV1 = match source {
            Source::Output(name) => {
                let sources: ExtOutputImageCaptureSourceManagerV1 =
                    globals.bind(&handle, 1..=1, ()).map_err(|_| {
                        CaptureError::Missing("ext_output_image_capture_source_manager_v1")
                    })?;
                queue
                    .roundtrip(&mut state)
                    .map_err(|_| CaptureError::Lost)?;
                let output = state
                    .outputs
                    .iter()
                    .find(|(_, named)| named == name)
                    .map(|(output, _)| output.clone())
                    .ok_or_else(|| CaptureError::NoDisplay(name.clone()))?;
                sources.create_source(&output, &handle, ())
            }
            Source::Window(identifier) => {
                let sources: ExtForeignToplevelImageCaptureSourceManagerV1 =
                    globals.bind(&handle, 1..=1, ()).map_err(|_| {
                        CaptureError::Missing(
                            "ext_foreign_toplevel_image_capture_source_manager_v1",
                        )
                    })?;
                let _list: ExtForeignToplevelListV1 = globals
                    .bind(&handle, 1..=1, ())
                    .map_err(|_| CaptureError::Missing("ext_foreign_toplevel_list_v1"))?;
                queue
                    .roundtrip(&mut state)
                    .map_err(|_| CaptureError::Lost)?;
                queue
                    .roundtrip(&mut state)
                    .map_err(|_| CaptureError::Lost)?;
                let toplevel = state
                    .toplevels
                    .iter()
                    .find(|(_, named)| named == identifier)
                    .map(|(toplevel, _)| toplevel.clone())
                    .ok_or_else(|| CaptureError::NoWindow(identifier.clone()))?;
                sources.create_source(&toplevel, &handle, ())
            }
        };
        let session = copy.create_session(&capture_source, Options::PaintCursors, &handle, ());
        let mut capture = Self {
            connection,
            queue,
            state,
            shm,
            dmabuf,
            session,
            frame: None,
            next_serial: 0,
        };
        loop {
            match capture.wait(None)? {
                CaptureEvent::Constraints(constraints) => return Ok(Some((capture, constraints))),
                CaptureEvent::Signal => return Ok(None),
                CaptureEvent::Input if crate::record::told_to_stop() => return Ok(None),
                CaptureEvent::Stopped => return Err(CaptureError::NoBuffer),
                _ => {}
            }
        }
    }

    /// A buffer the compositor copies into on the GPU.
    pub fn gpu_buffer(&self, planes: &Planes) -> Option<WlBuffer> {
        let dmabuf = self.dmabuf.as_ref()?;
        let width = i32::try_from(planes.width)
            .ok()
            .filter(|&width| width > 0)?;
        let height = i32::try_from(planes.height)
            .ok()
            .filter(|&height| height > 0)?;
        let handle = self.queue.handle();
        let params = dmabuf.create_params(&handle, ());
        for (index, (fd, offset, stride)) in (0..).zip(&planes.planes) {
            params.add(
                fd.as_fd(),
                index,
                *offset,
                *stride,
                (planes.modifier >> 32) as u32,
                planes.modifier as u32,
            );
        }
        let buffer = params.create_immed(
            width,
            height,
            planes.fourcc,
            zwp_linux_buffer_params_v1::Flags::empty(),
            &handle,
            (),
        );
        params.destroy();
        Some(buffer)
    }

    /// A buffer in `file`, which the compositor copies into from the CPU.
    pub fn shared_buffer(
        &self,
        file: &File,
        width: u32,
        height: u32,
        format: wl_shm::Format,
    ) -> Option<WlBuffer> {
        let (width, height, stride, size) = shared_buffer_layout(width, height)?;
        let handle = self.queue.handle();
        let pool = self.shm.create_pool(file.as_fd(), size, &handle, ());
        let buffer = pool.create_buffer(0, width, height, stride, format, &handle, ());
        pool.destroy();
        Some(buffer)
    }

    /// Asks for the next frame into `buffer`, which comes once the source
    /// changes.
    pub fn capture(&mut self, buffer: &WlBuffer) {
        if let Some((_, frame)) = self.frame.take() {
            frame.destroy();
        }
        self.next_serial = self.next_serial.wrapping_add(1);
        let serial = self.next_serial;
        let frame = self.session.create_frame(&self.queue.handle(), serial);
        frame.attach_buffer(buffer);
        frame.damage_buffer(0, 0, i32::MAX, i32::MAX);
        frame.capture();
        // Sent now, not at the next wait, which comes after the frame
        // before is encoded: the compositor copies at its next refresh.
        let _ = self.connection.flush();
        self.frame = Some((serial, frame));
    }

    /// The next thing heard, waiting at most `timeout`, or for ever.
    ///
    /// # Errors
    /// When the compositor is gone.
    pub fn wait(&mut self, timeout: Option<Duration>) -> Result<CaptureEvent, CaptureError> {
        loop {
            if crate::signal::requested() {
                return Ok(CaptureEvent::Signal);
            }
            // Before frames already heard, which keep coming while the
            // source changes faster than they are encoded.
            if input_waiting() {
                return Ok(CaptureEvent::Input);
            }
            let mut active = self.frame.as_ref().map(|(serial, _)| *serial);
            if let Some(heard) = self.state.pop_heard(&mut active) {
                if active.is_none()
                    && let Some((_, frame)) = self.frame.take()
                {
                    frame.destroy();
                }
                return Ok(heard);
            }
            self.connection.flush().map_err(|_| CaptureError::Lost)?;
            let Some(guard) = self.queue.prepare_read() else {
                self.queue
                    .dispatch_pending(&mut self.state)
                    .map_err(|_| CaptureError::Lost)?;
                continue;
            };
            let timeout = timeout.map(|timeout| Timespec {
                tv_sec: i64::try_from(timeout.as_secs()).unwrap_or(i64::MAX),
                tv_nsec: i64::from(timeout.subsec_nanos()),
            });
            let (wayland, input, signaled) = {
                let connection = guard.connection_fd();
                let stdin = rustix::stdio::stdin();
                let wake = crate::signal::wake_fd();
                if let Some(wake) = wake.as_ref() {
                    let mut fds = [
                        PollFd::new(&connection, PollFlags::IN),
                        PollFd::new(&stdin, PollFlags::IN),
                        PollFd::new(wake, PollFlags::IN),
                    ];
                    poll_capture_fds(&mut fds, timeout.as_ref())?
                } else {
                    let mut fds = [
                        PollFd::new(&connection, PollFlags::IN),
                        PollFd::new(&stdin, PollFlags::IN),
                    ];
                    poll_capture_fds(&mut fds, timeout.as_ref())?
                }
            };
            if signaled || crate::signal::requested() {
                drop(guard);
                return Ok(CaptureEvent::Signal);
            }
            if wayland {
                match guard.read() {
                    Ok(_) => {}
                    Err(WaylandError::Io(error)) if error.kind() == io::ErrorKind::WouldBlock => {}
                    Err(_) => return Err(CaptureError::Lost),
                }
                self.queue
                    .dispatch_pending(&mut self.state)
                    .map_err(|_| CaptureError::Lost)?;
            } else {
                drop(guard);
            }
            if !self.state.heard.is_empty() {
                continue;
            }
            if input {
                return Ok(CaptureEvent::Input);
            }
            if !wayland {
                return Ok(CaptureEvent::Nothing);
            }
        }
    }
}

pub(crate) fn shared_buffer_layout(width: u32, height: u32) -> Option<(i32, i32, i32, i32)> {
    if width == 0 || height == 0 {
        return None;
    }
    let width = i32::try_from(width).ok()?;
    let height = i32::try_from(height).ok()?;
    let stride = width.checked_mul(4)?;
    let size = stride.checked_mul(height)?;
    Some((width, height, stride, size))
}

fn poll_capture_fds(
    fds: &mut [PollFd<'_>],
    timeout: Option<&Timespec>,
) -> Result<(bool, bool, bool), CaptureError> {
    match rustix::event::poll(fds, timeout) {
        Ok(_) | Err(rustix::io::Errno::INTR) => {}
        Err(_) => return Err(CaptureError::Lost),
    }
    Ok((
        !fds[0].revents().is_empty(),
        !fds[1].revents().is_empty(),
        fds.get(2).is_some_and(|fd| !fd.revents().is_empty()),
    ))
}

fn input_waiting() -> bool {
    let stdin = rustix::stdio::stdin();
    let mut fds = [PollFd::new(&stdin, PollFlags::IN)];
    rustix::event::poll(&mut fds, Some(&Timespec::default())).is_ok_and(|ready| ready > 0)
}

impl Drop for Capture {
    fn drop(&mut self) {
        if let Some((_, frame)) = self.frame.take() {
            frame.destroy();
        }
        self.session.destroy();
        let _ = self.connection.flush();
    }
}

impl Dispatch<WlRegistry, GlobalListContents> for State {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<WlOutput, ()> for State {
    fn event(
        state: &mut Self,
        output: &WlOutput,
        event: wl_output::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_output::Event::Name { name } = event
            && let Some((_, named)) = state.outputs.iter_mut().find(|(kept, _)| kept == output)
        {
            *named = name;
        }
    }
}

impl Dispatch<ExtForeignToplevelListV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &ExtForeignToplevelListV1,
        event: ext_foreign_toplevel_list_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            ext_foreign_toplevel_list_v1::Event::Toplevel { toplevel } => {
                state.toplevels.push((toplevel, String::new()));
            }
            ext_foreign_toplevel_list_v1::Event::Finished => state.listed = true,
            _ => {}
        }
    }

    wayland_client::event_created_child!(State, ExtForeignToplevelListV1, [
        ext_foreign_toplevel_list_v1::EVT_TOPLEVEL_OPCODE => (ExtForeignToplevelHandleV1, ()),
    ]);
}

impl Dispatch<ExtForeignToplevelHandleV1, ()> for State {
    fn event(
        state: &mut Self,
        toplevel: &ExtForeignToplevelHandleV1,
        event: ext_foreign_toplevel_handle_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let ext_foreign_toplevel_handle_v1::Event::Identifier { identifier } = event
            && let Some((_, named)) = state
                .toplevels
                .iter_mut()
                .find(|(kept, _)| kept == toplevel)
        {
            *named = identifier;
        }
    }
}

impl Dispatch<ExtImageCopyCaptureSessionV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &ExtImageCopyCaptureSessionV1,
        event: ext_image_copy_capture_session_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use ext_image_copy_capture_session_v1::Event;
        let pending = &mut state.pending;
        match event {
            Event::BufferSize { width, height } => {
                pending.width = width;
                pending.height = height;
            }
            Event::ShmFormat {
                format: WEnum::Value(format),
            } => pending.shm.push(format),
            Event::DmabufDevice { device } => {
                pending.device = device.try_into().ok().map(u64::from_ne_bytes);
            }
            Event::DmabufFormat { format, modifiers } => {
                let modifiers = modifiers
                    .as_chunks::<8>()
                    .0
                    .iter()
                    .map(|&bytes| u64::from_ne_bytes(bytes))
                    .collect();
                pending.dmabuf.push((format, modifiers));
            }
            Event::Done => {
                let constraints = std::mem::take(pending);
                state.heard.push_back(QueuedEvent::Constraints(constraints));
            }
            Event::Stopped => state.heard.push_back(QueuedEvent::Stopped),
            _ => {}
        }
    }
}

impl Dispatch<ExtImageCopyCaptureFrameV1, u64> for State {
    fn event(
        state: &mut Self,
        _: &ExtImageCopyCaptureFrameV1,
        event: ext_image_copy_capture_frame_v1::Event,
        &serial: &u64,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use ext_image_copy_capture_frame_v1::Event;
        match event {
            Event::Transform {
                transform: WEnum::Value(transform),
            } => state.set_frame_transform(serial, transform),
            Event::PresentationTime {
                tv_sec_hi,
                tv_sec_lo,
                tv_nsec,
            } => {
                let seconds = (u64::from(tv_sec_hi) << 32) | u64::from(tv_sec_lo);
                state.set_frame_shown(serial, Duration::new(seconds, tv_nsec));
            }
            Event::Ready => {
                let (transform, shown) = state.take_frame_meta(serial);
                state.push_frame_ready(serial, transform, shown);
            }
            Event::Failed { reason } => {
                let _ = state.take_frame_meta(serial);
                // New constraints come on their own and the frame is asked
                // again with them.
                state.push_frame_failed(
                    serial,
                    matches!(reason, WEnum::Value(FailureReason::Stopped)),
                );
            }
            _ => {}
        }
    }
}

delegate_noop!(State: ignore WlShm);
delegate_noop!(State: ignore WlShmPool);
delegate_noop!(State: ignore WlBuffer);
delegate_noop!(State: ignore ZwpLinuxDmabufV1);
delegate_noop!(State: ignore ZwpLinuxBufferParamsV1);
delegate_noop!(State: ExtImageCopyCaptureManagerV1);
delegate_noop!(State: ExtOutputImageCaptureSourceManagerV1);
delegate_noop!(State: ExtForeignToplevelImageCaptureSourceManagerV1);
delegate_noop!(State: ExtImageCaptureSourceV1);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_buffer_layout_rejects_zero_and_overflow() {
        assert_eq!(shared_buffer_layout(0, 100), None);
        assert_eq!(shared_buffer_layout(100, 0), None);
        assert_eq!(shared_buffer_layout(u32::MAX / 4 + 1, 1), None);
        assert_eq!(shared_buffer_layout(i32::MAX as u32 / 4 + 1, 1), None);
        assert_eq!(shared_buffer_layout(32_768, 32_768), None);
        assert_eq!(
            shared_buffer_layout(1920, 1080),
            Some((1920, 1080, 7_680, 8_294_400))
        );
    }

    #[test]
    fn stale_ready_and_failed_after_constraints_are_ignored() {
        let mut state = State::default();
        let mut active = Some(1);
        state
            .heard
            .push_back(QueuedEvent::Constraints(Constraints::default()));
        state.push_frame_ready(1, Transform::Normal, Some(Duration::from_millis(16)));

        assert!(matches!(
            state.pop_heard(&mut active),
            Some(CaptureEvent::Constraints(_))
        ));
        assert_eq!(active, None);
        active = Some(2);
        assert!(
            state.pop_heard(&mut active).is_none(),
            "stale Ready from frame 1 must be dropped after Constraints"
        );
        assert_eq!(
            active,
            Some(2),
            "stale Ready must not destroy newly requested frame 2"
        );

        state
            .heard
            .push_back(QueuedEvent::Constraints(Constraints::default()));
        state.push_frame_failed(2, false);
        assert!(matches!(
            state.pop_heard(&mut active),
            Some(CaptureEvent::Constraints(_))
        ));
        active = Some(3);
        assert!(
            state.pop_heard(&mut active).is_none(),
            "stale Failed from frame 2 must be dropped after Constraints"
        );
        assert_eq!(
            active,
            Some(3),
            "stale Failed must not destroy newly requested frame 3"
        );

        state.push_frame_ready(3, Transform::_90, Some(Duration::from_millis(32)));
        assert!(matches!(
            state.pop_heard(&mut active),
            Some(CaptureEvent::Ready(Transform::_90, Some(at)))
                if at == Duration::from_millis(32)
        ));
        assert_eq!(active, None);
    }
}
