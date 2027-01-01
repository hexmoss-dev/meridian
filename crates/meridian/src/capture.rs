//! ext-image-copy-capture: clients copy what an output or a window shows into
//! buffers of their own, frame after frame, drawn into on the GPU. A frame
//! after the first waits until there is something new to show, and tells
//! what changed. The cursor can be had apart from the picture, as its own
//! image and where it is.

mod copy;
mod delivery;
pub mod screencopy;
mod sources;
#[cfg(test)]
mod tests;

use std::{cell::RefCell, rc::Rc, time::Instant};

#[cfg(test)]
use self::delivery::buffer_damage;
pub use self::delivery::write_stored_into;
pub(crate) use self::delivery::{finish_copy, reply_readback_rgba, when_readback_ready};
use self::{
    copy::{Asked, Kind},
    delivery::InFlightDeliveries,
};
use crate::{
    backend::{
        BufferCopy, Capture, CaptureInto, Drawn, Gpu, Seen,
        gpu::{CursorPart, cursor_parts},
    },
    dmabuf::dmabuf_of,
    geometry::{Buffer as BufferCoords, Logical, Physical, Point, Rectangle, Size, Transform},
    outputs::{Output, WeakOutput},
    render::{self, CursorImage},
    state::{Shell, State},
    window::{Window, WindowId},
};
use meridian_kms::drm::buffer::DrmFourcc;
use tracing::warn;
use wayland_protocols::ext::image_copy_capture::v1::server::{
    ext_image_copy_capture_cursor_session_v1::ExtImageCopyCaptureCursorSessionV1,
    ext_image_copy_capture_frame_v1::{ExtImageCopyCaptureFrameV1, FailureReason},
    ext_image_copy_capture_session_v1::ExtImageCopyCaptureSessionV1,
};
use wayland_server::{
    DisplayHandle, Resource,
    protocol::{wl_buffer::WlBuffer, wl_shm},
};

/// What a capture source shows.
#[derive(Debug, Clone)]
pub enum Target {
    Output(WeakOutput),
    Window(WindowId),
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Geometry {
    size: Size<i32, Physical>,
    scale: f64,
    transform: Transform,
}

#[derive(Debug, Clone, PartialEq)]
struct Constraints {
    size: Size<i32, BufferCoords>,
    device: Option<libc::dev_t>,
    dmabuf: Vec<(DrmFourcc, Vec<u64>)>,
}

/// The formats a buffer in memory may have, with and without alpha, as
/// `wl_shm` and DRM name them.
const SHM_FORMATS: [(wl_shm::Format, DrmFourcc); 2] = [
    (wl_shm::Format::Argb8888, DrmFourcc::Argb8888),
    (wl_shm::Format::Xrgb8888, DrmFourcc::Xrgb8888),
];
// 64 covers simultaneous live previews, screencasts, and recordings while
// bounding pending frames and per-session GPU damage trackers.
const MAX_CAPTURE_SESSIONS: usize = 64;
// 64 matches the capture session cap and bounds per-frame cursor tracking.
const MAX_CURSOR_SESSIONS: usize = 64;

#[derive(Debug)]
struct Session {
    resource: ExtImageCopyCaptureSessionV1,
    target: Target,
    kind: Kind,
    told: Constraints,
    changed: bool,
    commits: u64,
    cursor: Vec<CursorPart>,
    seen: Option<(Geometry, Rc<Seen>)>,
}

impl Session {
    fn seen(&mut self, geometry: Geometry) -> Rc<Seen> {
        match &self.seen {
            Some((kept, seen)) if *kept == geometry => seen.clone(),
            _ => {
                let fresh = Rc::new(Seen::new(
                    geometry.transform.transform_size(geometry.size),
                    geometry.transform,
                ));
                self.seen = Some((geometry, fresh.clone()));
                fresh
            }
        }
    }

    fn resize_to(&mut self, size: Size<i32, BufferCoords>) -> Option<Size<i32, BufferCoords>> {
        if self.told.size == size {
            return None;
        }
        let previous = std::mem::replace(&mut self.told.size, size);
        tell(&self.resource, &self.told);
        Some(previous)
    }
}

#[derive(Debug)]
struct Cursor {
    resource: ExtImageCopyCaptureCursorSessionV1,
    target: Target,
    at: Option<Point<i32, Physical>>,
    hotspot: Point<i32, Physical>,
}

impl Cursor {
    fn set_hotspot(&mut self, hotspot: Point<i32, Physical>) {
        if self.hotspot != hotspot {
            self.hotspot = hotspot;
            if self.at.is_some() {
                self.resource.hotspot(hotspot.x, hotspot.y);
            }
        }
    }

    fn place(&mut self, at: Option<Point<i32, Physical>>) {
        if self.at == at {
            return;
        }
        match at {
            Some(at) => {
                if self.at.is_none() {
                    self.resource.enter();
                    self.resource.hotspot(self.hotspot.x, self.hotspot.y);
                }
                self.resource.position(at.x, at.y);
            }
            None => self.resource.leave(),
        }
        self.at = at;
    }
}

#[derive(Debug, Clone, Copy)]
struct SourcePlace {
    origin: Point<f64, Logical>,
    scale: f64,
    area: Size<i32, Physical>,
}

type Waiting = Rc<RefCell<Vec<(ExtImageCopyCaptureSessionV1, Asked)>>>;

pub struct Captures {
    sessions: Vec<Session>,
    cursors: Vec<Cursor>,
    waiting: Waiting,
    in_flight: InFlightDeliveries,
}

impl std::fmt::Debug for Captures {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Captures")
            .field("sessions", &self.sessions.len())
            .field("cursors", &self.cursors.len())
            .finish_non_exhaustive()
    }
}

impl Captures {
    pub fn new(display: &DisplayHandle) -> Self {
        screencopy::create_global(display);
        sources::create_globals(display);
        copy::create_global(display);
        Self {
            sessions: Vec::new(),
            cursors: Vec::new(),
            waiting: Waiting::default(),
            in_flight: InFlightDeliveries::default(),
        }
    }

    /// Drops cached damage trackers holding GPU textures from a previous device
    /// and cancels in-flight readbacks referencing that device.
    pub fn drop_gpu_caches(&mut self) {
        self.in_flight.cancel_all();
        for session in &mut self.sessions {
            session.seen = None;
            session.changed = true;
        }
    }

    /// Refreshes active capture session constraints from the current GPU and
    /// resends them to clients whenever device or dmabuf formats change.
    pub fn refresh_constraints(&mut self, gpu: &Gpu) {
        for session in &mut self.sessions {
            let size = Size::from((session.told.size.w, session.told.size.h));
            let next = constraints(size, gpu);
            if session.told != next {
                session.told = next;
                tell(&session.resource, &session.told);
            }
        }
    }

    fn stop(&mut self, ends: impl Fn(&Session) -> bool) {
        let mut stopped = Vec::new();
        self.sessions.retain(|session| {
            let kept = !ends(session);
            if !kept {
                session.resource.stopped();
                stopped.push(session.resource.clone());
            }
            kept
        });
        if stopped.is_empty() {
            return;
        }
        let waiting = std::mem::take(&mut *self.waiting.borrow_mut());
        let (ended, kept): (Vec<_>, Vec<_>) = waiting
            .into_iter()
            .partition(|(session, _)| stopped.contains(session));
        *self.waiting.borrow_mut() = kept;
        for (_, asked) in ended {
            asked.fail(FailureReason::Stopped);
        }
        self.in_flight.cancel_sessions(&stopped);
    }
}

fn window_geometry(window: &Window, scale: f64) -> Geometry {
    let size = window
        .geometry()
        .size
        .to_f64()
        .to_physical(scale)
        .to_i32_round();
    Geometry {
        size: (size.w.max(1), size.h.max(1)).into(),
        scale,
        transform: Transform::Normal,
    }
}

fn window_cursor_elements(
    gpu: &mut Gpu,
    shell: &Shell,
    window: &Window,
    scale: f64,
) -> Vec<render::OutputElement> {
    if !shell.shows(window) {
        return Vec::new();
    }
    let content = Rectangle::new(window.content_origin(), window.geometry().size).to_f64();
    if !content.contains(shell.pointer) {
        return Vec::new();
    }
    let relative = (shell.pointer - window.content_origin().to_f64())
        .to_physical(scale)
        .to_i32_round();
    let Some(CursorImage { elements, area }) =
        render::cursor_image(&mut gpu.renderer, &gpu.assets, shell, scale, Instant::now())
    else {
        return Vec::new();
    };
    let offset = relative + area.loc;
    elements
        .into_iter()
        .map(|element| element.moved(offset))
        .collect()
}

fn output_geometry(output: &Output) -> Geometry {
    let size = output
        .current_mode()
        .map(|mode| mode.size)
        .unwrap_or_default();
    Geometry {
        size: (size.w.max(1), size.h.max(1)).into(),
        scale: output.current_scale(),
        transform: output.current_transform(),
    }
}

fn buffer_size(size: Size<i32, Physical>) -> Size<i32, BufferCoords> {
    (size.w, size.h).into()
}

fn constraints(size: Size<i32, Physical>, gpu: &Gpu) -> Constraints {
    let device = gpu.node().map(|node| node.dev_id());
    let dmabuf = if device.is_some() {
        let formats = gpu.render_formats();
        [DrmFourcc::Argb8888, DrmFourcc::Xrgb8888]
            .into_iter()
            .filter_map(|code| {
                let modifiers: Vec<u64> = formats
                    .iter()
                    .filter(|format| format.fourcc == code as u32)
                    .map(|format| format.modifier)
                    .collect();
                (!modifiers.is_empty()).then_some((code, modifiers))
            })
            .collect()
    } else {
        Vec::new()
    };
    Constraints {
        size: buffer_size(size),
        device,
        dmabuf,
    }
}

fn tell(session: &ExtImageCopyCaptureSessionV1, told: &Constraints) {
    session.buffer_size(told.size.w.cast_unsigned(), told.size.h.cast_unsigned());
    for (format, _) in SHM_FORMATS {
        session.shm_format(format);
    }
    if let Some(device) = told.device
        && !told.dmabuf.is_empty()
    {
        session.dmabuf_device(device.to_ne_bytes().to_vec());
        for (code, modifiers) in &told.dmabuf {
            let modifiers = modifiers
                .iter()
                .flat_map(|modifier| modifier.to_ne_bytes())
                .collect();
            session.dmabuf_format(*code as u32, modifiers);
        }
    }
    session.done();
}

fn fits(buffer: &WlBuffer, told: &Constraints) -> bool {
    if let Some(shm) = crate::shm::buffer_of(buffer) {
        return shm.size() == told.size
            && SHM_FORMATS
                .iter()
                .any(|&(_, fourcc)| fourcc as u32 == shm.fourcc());
    }
    if let Some(dmabuf) = dmabuf_of(buffer) {
        let format = dmabuf.format();
        return told.device.is_some()
            && dmabuf.size() == told.size
            && told.dmabuf.iter().any(|(code, modifiers)| {
                *code as u32 == format.fourcc && modifiers.contains(&format.modifier)
            });
    }
    false
}

impl State {
    pub(crate) fn start_capture(
        &mut self,
        resource: ExtImageCopyCaptureSessionV1,
        target: Option<Target>,
        kind: Kind,
    ) {
        if self.protocols.captures.sessions.len() >= MAX_CAPTURE_SESSIONS {
            warn!(
                limit = MAX_CAPTURE_SESSIONS,
                "capture session limit reached"
            );
            resource.stopped();
            return;
        }
        let size = match (&target, &kind) {
            (Some(target), _) if !self.exists(target) => None,
            (Some(target), Kind::Picture { .. }) => {
                self.picture_geometry(target).map(|geometry| geometry.size)
            }
            (Some(target), Kind::Cursor(_)) => self.cursor_size(target),
            (None, _) => None,
        };
        let (Some(target), Some(size)) = (target, size) else {
            resource.stopped();
            return;
        };
        let told = constraints(size, self.backend.gpu());
        tell(&resource, &told);
        self.protocols.captures.sessions.push(Session {
            resource,
            target,
            kind,
            told,
            changed: true,
            commits: 0,
            cursor: Vec::new(),
            seen: None,
        });
        self.sync_captured_windows();
    }

    fn stop_sessions(&mut self, ends: impl Fn(&Session) -> bool) {
        self.protocols.captures.stop(ends);
        self.sync_captured_windows();
        if self.protocols.captures.sessions.is_empty() {
            self.backend.gpu_mut().clear_capture_targets();
        }
    }

    fn resize_session(&mut self, index: usize, size: Size<i32, BufferCoords>) {
        let (resource, old_size) = {
            let session = &mut self.protocols.captures.sessions[index];
            let Some(old) = session.resize_to(size) else {
                return;
            };
            (session.resource.clone(), old)
        };
        self.protocols
            .captures
            .in_flight
            .cancel_resized(&resource, size);
        if !self
            .protocols
            .captures
            .sessions
            .iter()
            .any(|session| session.told.size == old_size)
        {
            self.backend
                .gpu_mut()
                .evict_capture_target((old_size.w, old_size.h));
        }
    }

    pub(crate) fn capture_ended(&mut self, resource: &ExtImageCopyCaptureSessionV1) {
        self.stop_sessions(|session| session.resource == *resource);
    }

    fn sync_captured_windows(&mut self) {
        self.shell.captured_windows.clear();
        for session in &self.protocols.captures.sessions {
            if matches!(session.kind, Kind::Picture { .. })
                && let Target::Window(id) = session.target
                && !self.shell.captured_windows.contains(&id)
            {
                self.shell.captured_windows.push(id);
            }
        }
    }

    pub(crate) fn follow_cursor_for(
        &mut self,
        resource: ExtImageCopyCaptureCursorSessionV1,
        target: Option<Target>,
    ) {
        if self.protocols.captures.cursors.len() >= MAX_CURSOR_SESSIONS {
            warn!(
                limit = MAX_CURSOR_SESSIONS,
                "cursor capture session limit reached"
            );
            return;
        }
        if let Some(target) = target.filter(|target| self.exists(target)) {
            self.protocols.captures.cursors.push(Cursor {
                resource,
                target,
                at: None,
                hotspot: Point::default(),
            });
            self.follow_cursor();
        }
    }

    pub(crate) fn followed_cursor_target(
        &self,
        resource: &ExtImageCopyCaptureCursorSessionV1,
    ) -> Option<Target> {
        self.protocols
            .captures
            .cursors
            .iter()
            .find(|cursor| cursor.resource == *resource)
            .map(|cursor| cursor.target.clone())
    }

    pub(crate) fn cursor_unfollowed(&mut self, resource: &ExtImageCopyCaptureCursorSessionV1) {
        self.protocols
            .captures
            .cursors
            .retain(|cursor| cursor.resource != *resource);
        self.stop_sessions(|session| matches!(&session.kind, Kind::Cursor(of) if of == resource));
    }

    pub(crate) fn capture(&mut self, session: &ExtImageCopyCaptureSessionV1, asked: Asked) {
        if let Some(waiting) = self.fill_frame(session.clone(), asked) {
            self.protocols.captures.waiting.borrow_mut().push(waiting);
        }
    }

    pub(crate) fn frame_dropped(&mut self, frame: &ExtImageCopyCaptureFrameV1) {
        self.protocols
            .captures
            .waiting
            .borrow_mut()
            .retain(|(_, asked)| asked.frame() != frame);
        self.protocols.captures.in_flight.cancel_frame(frame);
    }

    fn exists(&self, target: &Target) -> bool {
        match target {
            Target::Output(output) => output.upgrade().is_some_and(|output| {
                self.protocols
                    .heads
                    .iter()
                    .any(|head| head.output == output)
            }),
            Target::Window(id) => self.shell.window(*id).is_some_and(|window| window.mapped),
        }
    }

    fn window_capture_geometry(&self, window: &Window) -> Geometry {
        let scale = self
            .home_of(window)
            .map_or(1.0, |output| output.current_scale());
        window_geometry(window, scale)
    }

    fn picture_geometry(&self, target: &Target) -> Option<Geometry> {
        match target {
            Target::Output(output) => Some(output_geometry(&output.upgrade()?)),
            Target::Window(id) => Some(self.window_capture_geometry(self.shell.window(*id)?)),
        }
    }

    fn cursor_size(&mut self, target: &Target) -> Option<Size<i32, Physical>> {
        let SourcePlace { scale, .. } = self.source_place(target)?;
        let gpu = self.backend.gpu_mut();
        let image = render::cursor_image(
            &mut gpu.renderer,
            &gpu.assets,
            &self.shell,
            scale,
            Instant::now(),
        );
        Some(image.map_or((1, 1).into(), |image| image.area.size))
    }

    pub(crate) fn stage_waiting_output_captures(&mut self, later: &[Output]) {
        if !self.backend.showing() {
            return;
        }
        let waiting = std::mem::take(&mut *self.protocols.captures.waiting.borrow_mut());
        let mut kept_waiting = Vec::new();
        for (session, asked) in waiting {
            let Some(index) = self
                .protocols
                .captures
                .sessions
                .iter()
                .position(|kept| kept.resource == session)
            else {
                asked.fail(FailureReason::Stopped);
                continue;
            };
            let (target, kind) = {
                let kept = &self.protocols.captures.sessions[index];
                (kept.target.clone(), kept.kind.clone())
            };
            let (Kind::Picture { cursor }, Target::Output(weak)) = (kind, target) else {
                kept_waiting.push((session, asked));
                continue;
            };
            let Some(output) = weak.upgrade() else {
                self.stop_sessions(|kept| kept.resource == session);
                asked.fail(FailureReason::Stopped);
                continue;
            };
            if !self.lit(&output)
                || later.contains(&output)
                || self.backend.awaits_frame_on(&output)
            {
                kept_waiting.push((session, asked));
                continue;
            }
            if let Some(capture) = self.build_output_capture(index, session, &output, cursor, asked)
            {
                self.backend.stage_capture(&output, capture);
            }
        }
        if !kept_waiting.is_empty() {
            self.protocols
                .captures
                .waiting
                .borrow_mut()
                .extend(kept_waiting);
        }
    }

    pub(crate) fn outputs_drawn(&mut self, changed: &[Output]) {
        for session in &mut self.protocols.captures.sessions {
            if let Target::Output(output) = &session.target
                && output.upgrade().is_some_and(|output| {
                    changed.contains(&output) && !self.backend.has_ahead_on(&output)
                })
            {
                session.changed = true;
            }
        }
        self.follow_cursor();
        let waiting = std::mem::take(&mut *self.protocols.captures.waiting.borrow_mut());
        for (session, asked) in waiting {
            if let Some(waiting) = self.fill_frame(session, asked) {
                self.protocols.captures.waiting.borrow_mut().push(waiting);
            }
        }
    }

    fn fill_frame(
        &mut self,
        session: ExtImageCopyCaptureSessionV1,
        asked: Asked,
    ) -> Option<(ExtImageCopyCaptureSessionV1, Asked)> {
        let Some(index) = self
            .protocols
            .captures
            .sessions
            .iter()
            .position(|kept| kept.resource == session)
        else {
            asked.fail(FailureReason::Stopped);
            return None;
        };
        let (target, kind) = {
            let kept = &self.protocols.captures.sessions[index];
            (kept.target.clone(), kept.kind.clone())
        };
        match (kind, target) {
            (Kind::Cursor(_), target) => self.fill_cursor_frame(index, session, &target, asked),
            (Kind::Picture { cursor }, Target::Output(output)) => {
                self.fill_output_frame(index, session, &output, cursor, asked)
            }
            // Nothing of a window leaves the session while it is locked.
            (Kind::Picture { .. }, Target::Window(_)) if self.locked() => Some((session, asked)),
            (Kind::Picture { cursor }, Target::Window(id)) => {
                self.fill_window_frame(index, session, id, cursor, asked)
            }
        }
    }

    fn build_output_capture(
        &mut self,
        index: usize,
        session: ExtImageCopyCaptureSessionV1,
        output: &Output,
        cursor: bool,
        asked: Asked,
    ) -> Option<Capture> {
        let geometry = output_geometry(output);
        self.resize_session(index, buffer_size(geometry.size));
        if !asked.buffer.is_alive() {
            asked.fail(FailureReason::Unknown);
            return None;
        }
        let kept = &mut self.protocols.captures.sessions[index];
        if !fits(&asked.buffer, &kept.told) {
            asked.fail(FailureReason::BufferConstraints);
            return None;
        }
        kept.changed = false;
        let seen = kept.seen(geometry);
        let buffer = asked.buffer.clone();
        let (waiting, in_flight, handle) = (
            self.protocols.captures.waiting.clone(),
            self.protocols.captures.in_flight.clone(),
            self.loop_handle.clone(),
        );
        let done = Box::new(move |drawn: Result<Option<Drawn>, &str>| match drawn {
            Ok(Some(drawn)) => in_flight.deliver(session, asked, drawn, geometry, &handle),
            Ok(None) => waiting.borrow_mut().push((session, asked)),
            Err(_) => asked.fail(FailureReason::Unknown),
        });
        Some(Capture {
            cursor,
            as_shown: false,
            into: CaptureInto::Buffer(BufferCopy { buffer, seen, done }),
        })
    }

    fn fill_output_frame(
        &mut self,
        index: usize,
        session: ExtImageCopyCaptureSessionV1,
        output: &WeakOutput,
        cursor: bool,
        asked: Asked,
    ) -> Option<(ExtImageCopyCaptureSessionV1, Asked)> {
        let Some(output) = output.upgrade() else {
            self.stop_sessions(|kept| kept.resource == session);
            asked.fail(FailureReason::Stopped);
            return None;
        };
        // A dark output has nothing new to show until it lights again.
        if !self.lit(&output) || !self.backend.showing() {
            return Some((session, asked));
        }
        let geometry = output_geometry(&output);
        self.resize_session(index, buffer_size(geometry.size));
        if !asked.buffer.is_alive() {
            asked.fail(FailureReason::Unknown);
            return None;
        }
        let kept = &mut self.protocols.captures.sessions[index];
        if !fits(&asked.buffer, &kept.told) {
            asked.fail(FailureReason::BufferConstraints);
            return None;
        }
        if !std::mem::take(&mut kept.changed) {
            return Some((session, asked));
        }
        if let Some(capture) = self.build_output_capture(index, session, &output, cursor, asked) {
            self.capture_output(&output, capture);
        }
        None
    }

    fn fill_window_frame(
        &mut self,
        index: usize,
        session: ExtImageCopyCaptureSessionV1,
        id: WindowId,
        cursor: bool,
        asked: Asked,
    ) -> Option<(ExtImageCopyCaptureSessionV1, Asked)> {
        let Some(window) = self.shell.window(id).filter(|window| window.mapped) else {
            // Ended at once, not only at the next frame, so the client hears
            // the window is gone.
            self.stop_sessions(|kept| kept.resource == session);
            asked.fail(FailureReason::Stopped);
            return None;
        };
        let geometry = self.window_capture_geometry(window);
        let kept_out = self.shell.kept_out().contains(&id);
        self.resize_session(index, buffer_size(geometry.size));
        if !asked.buffer.is_alive() {
            asked.fail(FailureReason::Unknown);
            return None;
        }
        let Some(window) = self.shell.window(id).filter(|window| window.mapped) else {
            self.stop_sessions(|kept| kept.resource == session);
            asked.fail(FailureReason::Stopped);
            return None;
        };
        let kept = &mut self.protocols.captures.sessions[index];
        if !fits(&asked.buffer, &kept.told) {
            asked.fail(FailureReason::BufferConstraints);
            return None;
        }
        let first = std::mem::take(&mut kept.changed);
        let cursor_elements = if cursor && !kept_out {
            window_cursor_elements(self.backend.gpu_mut(), &self.shell, window, geometry.scale)
        } else {
            Vec::new()
        };
        let cursor_state = cursor_parts(&cursor_elements);
        let cursor_changed = cursor && kept.cursor != cursor_state;
        if !first && kept.commits == window.commits && !cursor_changed {
            return Some((session, asked));
        }
        kept.commits = window.commits;
        kept.cursor = cursor_state;
        let seen = kept.seen(geometry);
        // Kept out of captures, it comes black.
        let gpu = self.backend.gpu_mut();
        let (elements, clear) = if kept_out {
            (Vec::new(), [0.0, 0.0, 0.0, 1.0])
        } else {
            let mut elements = cursor_elements;
            elements.extend(gpu.window_elements(
                &self.shell,
                window,
                geometry.size,
                geometry.scale,
            ));
            (elements, [0.0; 4])
        };
        let result = gpu.copy(&asked.buffer, &seen, elements, clear);
        self.deliver_copy_result(session, asked, geometry, result)
    }

    fn deliver_copy_result(
        &self,
        session: ExtImageCopyCaptureSessionV1,
        asked: Asked,
        geometry: Geometry,
        result: Result<Option<Drawn>, &'static str>,
    ) -> Option<(ExtImageCopyCaptureSessionV1, Asked)> {
        match result {
            Ok(Some(drawn)) => {
                self.protocols.captures.in_flight.deliver(
                    session,
                    asked,
                    drawn,
                    geometry,
                    &self.loop_handle,
                );
                None
            }
            Ok(None) => Some((session, asked)),
            Err(_) => {
                asked.fail(FailureReason::Unknown);
                None
            }
        }
    }

    /// Draws the cursor's image into a frame when it changed since the
    /// session's last one; hands the frame back when it did not.
    fn fill_cursor_frame(
        &mut self,
        index: usize,
        session: ExtImageCopyCaptureSessionV1,
        target: &Target,
        asked: Asked,
    ) -> Option<(ExtImageCopyCaptureSessionV1, Asked)> {
        let Some(SourcePlace { scale, .. }) = self.source_place(target) else {
            self.stop_sessions(|kept| kept.resource == session);
            asked.fail(FailureReason::Stopped);
            return None;
        };
        let gpu = self.backend.gpu_mut();
        let Some(CursorImage {
            elements,
            area: image,
        }) = render::cursor_image(
            &mut gpu.renderer,
            &gpu.assets,
            &self.shell,
            scale,
            Instant::now(),
        )
        else {
            return Some((session, asked));
        };
        self.resize_session(index, buffer_size(image.size));
        if !asked.buffer.is_alive() {
            asked.fail(FailureReason::Unknown);
            return None;
        }
        let kept = &mut self.protocols.captures.sessions[index];
        if !fits(&asked.buffer, &kept.told) {
            asked.fail(FailureReason::BufferConstraints);
            return None;
        }
        let geometry = Geometry {
            size: image.size,
            scale,
            transform: Transform::Normal,
        };
        let seen = kept.seen(geometry);
        let result = self
            .backend
            .gpu_mut()
            .copy(&asked.buffer, &seen, elements, [0.0; 4]);
        self.deliver_copy_result(session, asked, geometry, result)
    }

    fn source_place(&self, target: &Target) -> Option<SourcePlace> {
        match target {
            Target::Output(output) => {
                let output = output.upgrade()?;
                let geometry = output_geometry(&output);
                Some(SourcePlace {
                    origin: output.current_location().to_f64(),
                    scale: geometry.scale,
                    area: geometry.transform.transform_size(geometry.size),
                })
            }
            Target::Window(id) => {
                let window = self.shell.window(*id)?;
                let geometry = self.window_capture_geometry(window);
                Some(SourcePlace {
                    origin: window.content_origin().to_f64(),
                    scale: geometry.scale,
                    area: geometry.size,
                })
            }
        }
    }

    fn follow_cursor(&mut self) {
        if self.protocols.captures.cursors.is_empty() {
            return;
        }
        let now = Instant::now();
        for index in 0..self.protocols.captures.cursors.len() {
            let is_stream_display = matches!(
                &self.protocols.captures.cursors[index].target,
                Target::Output(output)
                    if self.shell.stream_display.is_some()
                        && output.upgrade() == self.shell.stream_display
            );
            let hidden = self.locked() && !is_stream_display;
            let Some(SourcePlace {
                origin,
                scale,
                area,
            }) = self.source_place(&self.protocols.captures.cursors[index].target)
            else {
                continue;
            };
            let gpu = self.backend.gpu_mut();
            let image =
                render::cursor_image(&mut gpu.renderer, &gpu.assets, &self.shell, scale, now)
                    .filter(|_| !hidden);
            let Captures {
                sessions, cursors, ..
            } = &mut self.protocols.captures;
            let cursor = &mut cursors[index];
            let Some(CursorImage { area: image, .. }) = image else {
                cursor.place(None);
                continue;
            };
            let resize_indices: Vec<usize> = sessions
                .iter()
                .enumerate()
                .filter_map(|(session_index, session)| {
                    matches!(&session.kind, Kind::Cursor(of) if *of == cursor.resource)
                        .then_some(session_index)
                })
                .collect();
            let hotspot = Point::<i32, Physical>::default() - image.loc;
            cursor.set_hotspot(hotspot);
            let at = (self.shell.pointer - origin)
                .to_physical(scale)
                .to_i32_round();
            let covered = Rectangle::new(at - hotspot, image.size);
            cursor.place(covered.overlaps(Rectangle::from_size(area)).then_some(at));
            for session_index in resize_indices {
                self.resize_session(session_index, buffer_size(image.size));
            }
        }
    }

    pub(crate) fn captures_changed(&mut self) {
        let gone: Vec<ExtImageCopyCaptureSessionV1> = self
            .protocols
            .captures
            .sessions
            .iter()
            .filter(|session| !self.exists(&session.target))
            .map(|session| session.resource.clone())
            .collect();
        self.stop_sessions(|session| gone.contains(&session.resource));
        let followed: Vec<bool> = self
            .protocols
            .captures
            .cursors
            .iter()
            .map(|cursor| self.exists(&cursor.target))
            .collect();
        let mut followed = followed.into_iter();
        self.protocols
            .captures
            .cursors
            .retain(|_| followed.next().unwrap_or(false));
        let sizes: Vec<Option<Size<i32, BufferCoords>>> = self
            .protocols
            .captures
            .sessions
            .iter()
            .map(|session| match session.kind {
                Kind::Picture { .. } => self
                    .picture_geometry(&session.target)
                    .map(|geometry| buffer_size(geometry.size)),
                Kind::Cursor(_) => None,
            })
            .collect();
        for (index, size) in sizes.into_iter().enumerate() {
            if let Some(size) = size {
                self.resize_session(index, size);
            }
        }
    }

    pub(crate) fn captured_outputs(&self) -> Vec<(Output, bool)> {
        self.protocols
            .captures
            .sessions
            .iter()
            .filter_map(|session| match (&session.kind, &session.target) {
                (Kind::Picture { cursor }, Target::Output(output)) => {
                    Some((output.upgrade()?, *cursor))
                }
                _ => None,
            })
            .collect()
    }

    pub(crate) fn captured(&self, id: WindowId) -> bool {
        self.protocols.captures.sessions.iter().any(|session| {
            matches!(session.kind, Kind::Picture { .. })
                && matches!(session.target, Target::Window(captured) if captured == id)
        })
    }
}
