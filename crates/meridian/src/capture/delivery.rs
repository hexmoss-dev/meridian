//! Asynchronous capture delivery: watches GPU sync files on the event loop
//! and writes native-format `wl_shm` readbacks without blocking the main thread.

use std::{
    cell::RefCell,
    os::fd::OwnedFd,
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

use calloop::{Interest, LoopHandle, Mode, PostAction, RegistrationToken, generic::Generic};
use meridian_vulkan::Readback;
use tracing::warn;
use wayland_protocols::ext::image_copy_capture::v1::server::{
    ext_image_copy_capture_frame_v1::{ExtImageCopyCaptureFrameV1, FailureReason},
    ext_image_copy_capture_session_v1::ExtImageCopyCaptureSessionV1,
};
use wayland_server::{Resource, protocol::wl_buffer::WlBuffer};

use super::{Geometry, copy::Asked};
use crate::{
    backend::{CopyEnd, Drawn},
    clock,
    geometry::{Buffer as BufferCoords, Logical, Physical, Rectangle, Size, Transform},
    state::State,
};

static NEXT_DELIVERY_ID: AtomicU64 = AtomicU64::new(1);

pub(super) fn buffer_damage(
    damage: &[Rectangle<i32, Physical>],
    size: Size<i32, Physical>,
    transform: Transform,
) -> Vec<Rectangle<i32, BufferCoords>> {
    let area = transform.transform_size(Size::<i32, Logical>::from((size.w, size.h)));
    let undo = transform.invert();
    damage
        .iter()
        .map(|rect| {
            Rectangle::<i32, Logical>::new(
                (rect.loc.x, rect.loc.y).into(),
                (rect.size.w, rect.size.h).into(),
            )
            .to_buffer(1, undo, &area)
        })
        .collect()
}

/// Copies packed native-format pixels directly into a client's shared memory
/// buffer without allocating or swizzling; false when the buffer is not shared
/// memory or cannot be written.
pub fn write_stored_into(buffer: &WlBuffer, (width, height): (u32, u32), pixels: &[u8]) -> bool {
    let Some(shm) = crate::shm::buffer_of(buffer) else {
        return false;
    };
    let (Ok(shm_w), Ok(shm_h)) = (usize::try_from(shm.size().w), usize::try_from(shm.size().h))
    else {
        return false;
    };
    let src_width = width as usize;
    let columns = shm_w.min(src_width);
    let rows = shm_h.min(height as usize);
    if columns == 0 || rows == 0 {
        return true;
    }
    let Some(src_stride) = src_width.checked_mul(4) else {
        return false;
    };
    let Some(needed) = src_stride.checked_mul(rows) else {
        return false;
    };
    if pixels.len() < needed {
        return false;
    }
    let row_bytes = columns * 4;
    shm.write(
        pixels[..needed]
            .chunks_exact(src_stride)
            .map(|row| &row[..row_bytes])
            .enumerate(),
    )
    .inspect_err(|error| tracing::debug!("a copy not written: {error}"))
    .is_ok()
}

fn watch_fence<T: 'static>(
    fence: OwnedFd,
    handle: &LoopHandle<'static, State>,
    payload: T,
    label: &'static str,
    finish: impl FnOnce(T) + 'static,
) {
    let slot = Rc::new(RefCell::new(Some((payload, finish))));
    let on_ready = Rc::clone(&slot);
    let inserted = handle.insert_source(
        Generic::new(fence, Interest::READ, Mode::OneShot),
        move |_, _, state: &mut State| {
            if let Some((payload, finish)) = on_ready.borrow_mut().take() {
                finish(payload);
                state.backend.gpu_mut().renderer.cleanup();
                state.flush();
            }
            Ok(PostAction::Remove)
        },
    );
    if let Err(error) = inserted {
        warn!("a {label} is lost: {error}");
        if let Some((payload, finish)) = slot.borrow_mut().take() {
            finish(payload);
        }
    }
}

/// Runs `then` once `readback` finishes on the GPU, watching its sync file on
/// `handle` when the GPU copy is still running.
pub(crate) fn when_readback_ready(
    readback: Readback,
    handle: &LoopHandle<'static, State>,
    then: impl FnOnce(Readback) + 'static,
) {
    if readback.ready().unwrap_or(true) {
        then(readback);
        return;
    }
    let Some(fence) = readback
        .sync_file()
        .and_then(|fence| fence.try_clone_to_owned().ok())
    else {
        then(readback);
        return;
    };
    watch_fence(fence, handle, readback, "captured readback", then);
}

pub(crate) type ReadbackDone = Box<dyn FnOnce(Result<Readback, &'static str>)>;

/// Builds a `CaptureInto::Memory` completion callback that waits on the GPU
/// readback asynchronously and sends a control-socket reply from its RGBA bytes.
pub(crate) fn reply_readback_rgba(
    reply: crate::control::Reply,
    handle: LoopHandle<'static, State>,
    build: impl FnOnce((u32, u32), Vec<u8>) -> crate::control::Response + 'static,
) -> ReadbackDone {
    Box::new(move |readback| match readback {
        Ok(readback) => when_readback_ready(readback, &handle, move |readback| {
            let size = readback.size();
            reply.send(match readback.rgba() {
                Ok(pixels) => build(size, pixels),
                Err(_) => crate::control::Response::error("the frame could not be read back"),
            });
        }),
        Err(error) => reply.send(crate::control::Response::error(error)),
    })
}

/// Completes a standalone GPU copy (such as `meridian_canvas_v1.copy`) once
/// its GPU work finishes, writing `wl_shm` bytes without blocking on submit.
pub(crate) fn finish_copy(
    end: CopyEnd,
    buffer: WlBuffer,
    handle: &LoopHandle<'static, State>,
    then: impl FnOnce(Result<(), &'static str>) + 'static,
) {
    if copy_end_ready(&end) {
        then(complete_copy_end(end, &buffer));
        return;
    }
    let Some(fence) = copy_end_fence(&end) else {
        then(complete_copy_end(end, &buffer));
        return;
    };
    watch_fence(
        fence,
        handle,
        (end, buffer),
        "copied frame",
        move |(end, buffer)| then(complete_copy_end(end, &buffer)),
    );
}

struct DeliveryMeta {
    session: ExtImageCopyCaptureSessionV1,
    geometry: Geometry,
    damage: Vec<Rectangle<i32, BufferCoords>>,
    shown: Duration,
}

struct InFlight {
    id: u64,
    asked: Asked,
    meta: DeliveryMeta,
    end: CopyEnd,
    token: RegistrationToken,
}

#[derive(Default)]
struct InFlightState {
    handle: Option<LoopHandle<'static, State>>,
    entries: Vec<InFlight>,
}

impl Drop for InFlightState {
    fn drop(&mut self) {
        if let Some(handle) = &self.handle {
            for entry in self.entries.drain(..) {
                handle.remove(entry.token);
                entry.asked.cancel();
            }
        }
    }
}

#[derive(Clone, Default)]
pub(super) struct InFlightDeliveries(Rc<RefCell<InFlightState>>);

impl InFlightDeliveries {
    pub(super) fn deliver(
        &self,
        session: ExtImageCopyCaptureSessionV1,
        asked: Asked,
        drawn: Drawn,
        geometry: Geometry,
        handle: &LoopHandle<'static, State>,
    ) {
        if !asked.frame().is_alive() {
            asked.cancel();
            return;
        }
        if matches!(drawn.end, CopyEnd::Shm(_)) && !asked.buffer.is_alive() {
            asked.fail(FailureReason::Unknown);
            return;
        }
        let shown = clock::of(drawn.shown);
        let damage = buffer_damage(&drawn.damage, geometry.size, geometry.transform);
        if copy_end_ready(&drawn.end) {
            finish_asked(asked, drawn.end, geometry, &damage, shown);
            return;
        }
        let Some(fence) = copy_end_fence(&drawn.end) else {
            finish_asked(asked, drawn.end, geometry, &damage, shown);
            return;
        };
        self.register_watch(
            DeliveryMeta {
                session,
                geometry,
                damage,
                shown,
            },
            asked,
            drawn.end,
            fence,
            handle,
        );
    }

    fn register_watch(
        &self,
        meta: DeliveryMeta,
        asked: Asked,
        end: CopyEnd,
        fence: OwnedFd,
        handle: &LoopHandle<'static, State>,
    ) {
        let id = NEXT_DELIVERY_ID.fetch_add(1, Ordering::Relaxed);
        let deliveries = self.clone();
        let inserted = handle.insert_source(
            Generic::new(fence, Interest::READ, Mode::OneShot),
            move |_, _, state: &mut State| {
                deliveries.complete(id, state);
                Ok(PostAction::Remove)
            },
        );
        match inserted {
            Ok(token) => {
                let mut inner = self.0.borrow_mut();
                inner.handle.get_or_insert_with(|| handle.clone());
                inner.entries.push(InFlight {
                    id,
                    asked,
                    meta,
                    end,
                    token,
                });
            }
            Err(error) => {
                warn!("a captured frame is lost: {error}");
                asked.fail(FailureReason::Unknown);
            }
        }
    }

    fn complete(&self, id: u64, state: &mut State) {
        let entry = {
            let mut inner = self.0.borrow_mut();
            let Some(index) = inner.entries.iter().position(|entry| entry.id == id) else {
                return;
            };
            inner.entries.swap_remove(index)
        };
        if !entry.asked.frame().is_alive() {
            entry.asked.cancel();
            drop(entry.end);
            state.backend.gpu_mut().renderer.cleanup();
            return;
        }
        let outcome = complete_copy_end(entry.end, &entry.asked.buffer);
        state.backend.gpu_mut().renderer.cleanup();
        match outcome {
            Ok(()) => entry.asked.ready(
                entry.meta.geometry.transform,
                &entry.meta.damage,
                entry.meta.shown,
            ),
            Err(_) => entry.asked.fail(FailureReason::Unknown),
        }
        state.flush();
    }

    pub(super) fn cancel_frame(&self, frame: &ExtImageCopyCaptureFrameV1) {
        self.cancel_matching(|entry| entry.asked.frame() == frame, None);
    }

    pub(super) fn cancel_sessions(&self, stopped: &[ExtImageCopyCaptureSessionV1]) {
        self.cancel_matching(
            |entry| stopped.contains(&entry.meta.session),
            Some(FailureReason::Stopped),
        );
    }

    pub(super) fn cancel_resized(
        &self,
        session: &ExtImageCopyCaptureSessionV1,
        new_size: Size<i32, BufferCoords>,
    ) {
        self.cancel_matching(
            |entry| {
                entry.meta.session == *session
                    && Size::from((entry.meta.geometry.size.w, entry.meta.geometry.size.h))
                        != new_size
            },
            Some(FailureReason::BufferConstraints),
        );
    }

    pub(super) fn cancel_all(&self) {
        self.cancel_matching(|_| true, Some(FailureReason::Unknown));
    }

    fn cancel_matching(&self, matches: impl Fn(&InFlight) -> bool, reason: Option<FailureReason>) {
        let canceled: Vec<InFlight> = {
            let mut inner = self.0.borrow_mut();
            let handle = inner.handle.clone();
            let mut dropped = Vec::new();
            let mut kept = Vec::with_capacity(inner.entries.len());
            for entry in inner.entries.drain(..) {
                if matches(&entry) {
                    if let Some(handle) = &handle {
                        handle.remove(entry.token);
                    }
                    dropped.push(entry);
                } else {
                    kept.push(entry);
                }
            }
            inner.entries = kept;
            dropped
        };
        for entry in canceled {
            drop(entry.end);
            match reason {
                Some(reason) if entry.asked.frame().is_alive() => entry.asked.fail(reason),
                _ => entry.asked.cancel(),
            }
        }
    }

    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.0.borrow().entries.len()
    }

    #[cfg(test)]
    pub(super) fn park_for_test(
        &self,
        session: ExtImageCopyCaptureSessionV1,
        asked: Asked,
        drawn: Drawn,
        geometry: Geometry,
        fence: OwnedFd,
        handle: &LoopHandle<'static, State>,
    ) {
        let shown = clock::of(drawn.shown);
        let damage = buffer_damage(&drawn.damage, geometry.size, geometry.transform);
        self.register_watch(
            DeliveryMeta {
                session,
                geometry,
                damage,
                shown,
            },
            asked,
            drawn.end,
            fence,
            handle,
        );
    }
}

fn copy_end_ready(end: &CopyEnd) -> bool {
    match end {
        CopyEnd::Dmabuf(ended) => ended.reached().unwrap_or(true),
        CopyEnd::Shm(readback) => readback.ready().unwrap_or(true),
    }
}

fn copy_end_fence(end: &CopyEnd) -> Option<OwnedFd> {
    let fd = match end {
        CopyEnd::Dmabuf(ended) => ended.sync_file()?,
        CopyEnd::Shm(readback) => readback.sync_file()?,
    };
    fd.try_clone_to_owned().ok()
}

fn complete_copy_end(end: CopyEnd, buffer: &WlBuffer) -> Result<(), &'static str> {
    match end {
        CopyEnd::Dmabuf(ended) => {
            ended.wait(None).map_err(|_| "waiting for the GPU failed")?;
            Ok(())
        }
        CopyEnd::Shm(readback) => {
            if !buffer.is_alive() {
                return Err("the capture buffer was destroyed");
            }
            let bytes = readback
                .stored()
                .map_err(|_| "the frame could not be read back")?;
            if !write_stored_into(buffer, readback.size(), bytes) {
                return Err("the buffer could not be written");
            }
            Ok(())
        }
    }
}

fn finish_asked(
    asked: Asked,
    end: CopyEnd,
    geometry: Geometry,
    damage: &[Rectangle<i32, BufferCoords>],
    shown: Duration,
) {
    match complete_copy_end(end, &asked.buffer) {
        Ok(()) => asked.ready(geometry.transform, damage, shown),
        Err(_) => asked.fail(FailureReason::Unknown),
    }
}
