use std::{
    cell::RefCell,
    rc::Weak,
    sync::Arc,
    time::{Duration, Instant},
};

use pipewire::{
    properties::properties,
    spa::{pod::Pod, sys as spa_sys, utils::Direction},
    stream::{StreamFlags, StreamListener, StreamRc, StreamState},
};
use wayland_client::WEnum;
use wayland_protocols::ext::image_copy_capture::v1::client::{
    ext_image_copy_capture_frame_v1::{self, FailureReason},
    ext_image_copy_capture_session_v1,
};

use super::{
    Inner,
    buffer::{Damage, push_damage},
};
use crate::{
    params,
    pointer::{self, News},
    spa::{RawBuffer, TriggerDone},
    wayland::Sink,
};

const FAILED_RETRY: Duration = Duration::from_secs(1);
/// About a frame, for when the app still holds every buffer.
pub(super) const BUSY_RETRY: Duration = Duration::from_millis(8);

pub(super) enum StreamEvent {
    Session(ext_image_copy_capture_session_v1::Event),
    Frame(u64, ext_image_copy_capture_frame_v1::Event),
    Pointer(pointer::PointerEvent),
}

/// Enforces the negotiated minimum interval between delivered picture frames
/// with a one-shot event-loop timer.
#[derive(Default)]
pub(super) struct CapturePacer {
    interval: Option<Duration>,
    last_frame: Option<Instant>,
    timer: Option<meridian_loop::Source>,
}

impl CapturePacer {
    pub(super) fn set_interval(&mut self, interval: Option<Duration>) {
        self.interval = interval;
        self.timer.take();
    }

    pub(super) fn clear(&mut self) {
        self.interval = None;
        self.last_frame = None;
        self.timer.take();
    }

    pub(super) fn cancel(&mut self) {
        self.timer.take();
    }

    pub(super) fn record_frame(&mut self, now: Instant) {
        self.last_frame = Some(now);
        self.timer.take();
    }

    pub(super) fn delay_until(&self, now: Instant) -> Option<Duration> {
        let interval = self.interval?;
        let due = self.last_frame?.checked_add(interval)?;
        due.checked_duration_since(now)
            .filter(|remaining| !remaining.is_zero())
    }

    pub(super) fn ready_or_schedule(
        &mut self,
        now: Instant,
        on_due: impl FnOnce() + 'static,
    ) -> bool {
        let Some(delay) = self.delay_until(now) else {
            self.timer.take();
            return true;
        };
        if self.timer.is_none() {
            self.timer = Some(meridian_loop::after(delay, on_due));
        }
        false
    }

    pub(super) fn timer_fired(&mut self) {
        self.timer = None;
    }
}

pub(super) enum Call {
    Connect(Vec<Vec<u8>>),
    UpdateParams(Vec<Vec<u8>>),
    Activate,
    Trigger,
    Capture,
}

fn pods(params: &[Vec<u8>]) -> Vec<&Pod> {
    params
        .iter()
        .filter_map(|bytes| Pod::from_bytes(bytes))
        .collect()
}

impl Call {
    fn make(self, stream: &StreamRc, weak: &Weak<RefCell<Inner>>) {
        match self {
            Self::Connect(params) => {
                // A driver, so the app gets a frame as soon as there is one
                // instead of on some other node's clock.
                let flags =
                    StreamFlags::DRIVER | StreamFlags::ALLOC_BUFFERS | StreamFlags::INACTIVE;
                if let Err(error) =
                    stream.connect(Direction::Output, None, flags, &mut pods(&params))
                {
                    tracing::warn!("cannot publish a stream: {error}");
                    with_inner(weak, Inner::end);
                }
            }
            Self::UpdateParams(params) => {
                if let Err(error) = stream.update_params(&mut pods(&params)) {
                    tracing::warn!("cannot describe the stream: {error}");
                }
            }
            Self::Activate => {
                if let Err(error) = stream.set_active(true) {
                    tracing::warn!("cannot start the stream: {error}");
                }
            }
            Self::Trigger => {
                if let Err(error) = stream.trigger_process() {
                    tracing::warn!("cannot hand a frame over: {error}");
                    with_inner(weak, |inner| inner.cycling = false);
                }
            }
            Self::Capture => with_inner(weak, Inner::capture),
        }
    }
}

/// What is left of a stream once its state is shut down, to be dropped in
/// this order with the state free.
pub(super) type Remains = (
    Option<StreamListener<Weak<RefCell<Inner>>>>,
    Option<TriggerDone>,
    Option<StreamRc>,
);

pub(super) fn with_inner(weak: &Weak<RefCell<Inner>>, then: impl FnOnce(&mut Inner)) {
    let Some(inner) = weak.upgrade() else {
        return;
    };
    let Ok(mut borrowed) = inner.try_borrow_mut() else {
        tracing::error!("the stream heard from itself while busy");
        return;
    };
    then(&mut borrowed);
    let (stream, calls) = (borrowed.stream.clone(), std::mem::take(&mut borrowed.calls));
    drop(borrowed);
    if let Some(stream) = stream {
        for call in calls {
            call.make(&stream, weak);
        }
    }
}

impl Inner {
    pub(super) fn heard(&mut self, heard: StreamEvent) {
        use ext_image_copy_capture_session_v1::Event as Session;
        match heard {
            StreamEvent::Session(Session::BufferSize { width, height }) => {
                self.offered.size = (width.cast_signed(), height.cast_signed());
            }
            StreamEvent::Session(Session::ShmFormat {
                format: WEnum::Value(format),
            }) => self.offered.shm.push(format),
            StreamEvent::Session(Session::DmabufDevice { device }) => {
                self.offered.device = device.try_into().ok().map(u64::from_ne_bytes);
            }
            StreamEvent::Session(Session::DmabufFormat { format, modifiers }) => {
                let modifiers = modifiers
                    .as_chunks::<8>()
                    .0
                    .iter()
                    .map(|&bytes| u64::from_ne_bytes(bytes))
                    .collect();
                self.offered.dmabuf.push((format, modifiers));
            }
            StreamEvent::Session(Session::Done) => self.apply_constraints(),
            StreamEvent::Session(Session::Stopped) => self.end(),
            StreamEvent::Frame(serial, event)
                if self.frame.as_ref().is_some_and(|(id, _)| *id == serial) =>
            {
                self.frame_heard(&event);
            }
            StreamEvent::Pointer(heard) => {
                let news = self
                    .pointer
                    .as_mut()
                    .map_or(News::Nothing, |pointer| pointer.heard(&heard));
                match news {
                    News::Changed => self.pointer_changed(),
                    News::Retry => self.retry_pointer(),
                    News::Nothing => {}
                }
            }
            _ => {}
        }
    }

    fn frame_heard(&mut self, event: &ext_image_copy_capture_frame_v1::Event) {
        use ext_image_copy_capture_frame_v1::Event as Frame;
        match event {
            Frame::Transform {
                transform: WEnum::Value(transform),
            } => self.frame_transform = (*transform).into(),
            Frame::Damage {
                x,
                y,
                width,
                height,
            } => push_damage(
                &mut self.frame_damage,
                Damage::from_rect(*x, *y, *width, *height),
            ),
            Frame::Ready => self.frame_ready(),
            Frame::Failed { reason } => self.frame_failed(*reason),
            _ => {}
        }
    }

    #[expect(
        unsafe_code,
        reason = "PipeWire hands its buffers over as raw pointers"
    )]
    pub(super) fn connect(&mut self) {
        if !self.pipewire.connected() {
            self.end();
            return;
        }
        let stream = match StreamRc::new(
            self.pipewire.core().clone(),
            "meridian-screencast",
            // meridian-daemon tells the screen shared by the name.
            properties! {
                *pipewire::keys::MEDIA_CLASS => "Video/Source",
                *pipewire::keys::NODE_NAME => "meridian-screencast",
            },
        ) {
            Ok(stream) => stream,
            Err(error) => {
                tracing::warn!("cannot make a stream: {error}");
                self.end();
                return;
            }
        };
        let listener = stream
            .add_local_listener_with_user_data(self.weak.clone())
            .state_changed(|_, weak, old, state| {
                with_inner(weak, |inner| inner.state_changed(&old, state));
            })
            .param_changed(|_, weak, id, param| {
                with_inner(weak, |inner| match (id, param) {
                    (spa_sys::SPA_PARAM_Format, Some(format)) => inner.format_chosen(format),
                    (spa_sys::SPA_PARAM_Format, None) => inner.format_cleared(),
                    (spa_sys::SPA_PARAM_PeerCapability, capability) => {
                        inner.peer_capability(capability);
                    }
                    _ => {}
                });
            })
            .add_buffer(|_, weak, buffer| {
                // SAFETY: handed to add_buffer, and dropped in
                // remove_buffer below or when the stream goes.
                let buffer = unsafe { RawBuffer::new(buffer) };
                with_inner(weak, |inner| inner.add_buffer(buffer));
            })
            .remove_buffer(|_, weak, buffer| {
                with_inner(weak, |inner| inner.remove_buffer(buffer));
            })
            .process(|_, weak| with_inner(weak, Inner::process))
            .register();
        let listener = match listener {
            Ok(listener) => listener,
            Err(error) => {
                tracing::warn!("cannot follow a stream: {error}");
                self.end();
                return;
            }
        };
        let weak = self.weak.clone();
        let trigger_done = TriggerDone::listen(&stream, move || {
            with_inner(&weak, |inner| {
                inner.cycling = false;
                if std::mem::take(&mut inner.cycle_wanted) {
                    inner.run_cycle();
                }
            });
        });

        let layout = self
            .gpu_layout
            .or(self.shm_layout)
            .map_or(0, |layout| layout.video);
        let size = (self.size.0.unsigned_abs(), self.size.1.unsigned_abs());
        self.stream = Some(stream);
        self.listener = Some(listener);
        self.trigger_done = Some(trigger_done);
        self.calls.push(Call::Connect(vec![
            params::format(layout, size, &[], None),
            params::capability(self.device()),
        ]));
    }

    fn state_changed(&mut self, old: &StreamState, state: StreamState) {
        match state {
            StreamState::Paused => {
                self.streaming = false;
                self.pacer.cancel();
                self.retry.take();
                if !std::mem::replace(&mut self.announced, true)
                    && let Some(ready) = self.ready.take()
                {
                    let _ = ready.send(());
                }
            }
            StreamState::Streaming => {
                self.streaming = true;
                self.cycling = false;
                if self.filled.is_some() {
                    self.run_cycle();
                } else {
                    self.capture();
                }
            }
            StreamState::Error(error) => {
                tracing::warn!("the stream failed: {error}");
                self.end();
            }
            StreamState::Unconnected if !matches!(old, StreamState::Unconnected) => self.end(),
            _ => {}
        }
    }

    pub(super) fn capture(&mut self) {
        let picture_waiting = self
            .filled
            .and_then(|id| self.held(id))
            .is_some_and(|held| !held.metadata_only);
        if self.frame.is_some() || picture_waiting || !self.streaming || self.ended.is_none() {
            return;
        }
        let weak = self.weak.clone();
        if !self.pacer.ready_or_schedule(Instant::now(), move || {
            with_inner(&weak, |inner| {
                inner.pacer.timer_fired();
                inner.capture();
            });
        }) {
            return;
        }
        if self.current.is_none() {
            self.current = self.spare.take();
        }
        if self.current.is_none() {
            let Some(id) = self.dequeue() else {
                self.retry_later(BUSY_RETRY);
                return;
            };
            self.current = Some(id);
        }
        let Some(id) = self.current else {
            return;
        };
        let size = self.size;
        let Some(held) = self.held(id) else {
            self.current = None;
            return;
        };
        if held.size != size {
            // Made before the size changed; PipeWire replaces it once the
            // app agrees to the new size.
            self.retry_later(BUSY_RETRY);
            return;
        }
        if self.wait_for_release(id) {
            return;
        }
        let Some(held) = self.held(id) else {
            return;
        };
        let (proxy, outdated) = (held.proxy.clone(), held.outdated);
        self.next_frame += 1;
        let serial = self.next_frame;
        let hand_on = Arc::clone(&self.hand_on);
        let frame = self.session.create_frame(
            &self.wayland.handle(),
            Sink::new(move |event| hand_on(StreamEvent::Frame(serial, event))),
        );
        self.frame_damage.clear();
        frame.attach_buffer(&proxy);
        if !outdated.empty() {
            frame.damage_buffer(
                outdated.x1,
                outdated.y1,
                outdated.x2.saturating_sub(outdated.x1),
                outdated.y2.saturating_sub(outdated.y1),
            );
        }
        frame.capture();
        self.wayland.flush();
        self.retry.take();
        self.frame = Some((serial, frame));
    }

    pub(super) fn drop_frame(&mut self) {
        if let Some((_, frame)) = self.frame.take() {
            frame.destroy();
        }
    }

    fn frame_ready(&mut self) {
        self.drop_frame();
        let Some(id) = self.current.take() else {
            return;
        };
        let damage = std::mem::take(&mut self.frame_damage);
        let transform = self.frame_transform;
        for (_, held) in self.buffers.iter_mut() {
            if held.id == id {
                held.outdated = Damage::default();
                held.changed.clone_from(&damage);
                held.transform = transform;
                held.metadata_only = false;
            } else {
                for rectangle in &damage {
                    held.outdated.add(*rectangle);
                }
            }
        }
        if let Some(filled) = self.filled.replace(id) {
            self.spare = Some(filled);
        }
        if self.streaming {
            self.run_cycle();
        }
    }

    fn frame_failed(&mut self, reason: WEnum<FailureReason>) {
        self.drop_frame();
        // The compositor may have written some of it.
        if let Some(id) = self.current
            && let Some(held) = self.held(id)
        {
            held.outdated = Damage::whole(held.size.0, held.size.1);
        }
        if reason == WEnum::Value(FailureReason::Stopped) {
            self.end();
            return;
        }
        // New constraints bring a capture of their own with them; this is
        // for when none come.
        self.retry_later(FAILED_RETRY);
    }

    pub(super) fn retry_later(&mut self, after: Duration) {
        if self.retry.is_some() {
            return;
        }
        let weak = self.weak.clone();
        self.retry = Some(meridian_loop::after(after, move || {
            with_inner(&weak, |inner| {
                inner.retry = None;
                inner.capture();
            });
        }));
    }

    fn retry_pointer(&mut self) {
        if self.pointer_retry.is_some() {
            return;
        }
        let weak = self.weak.clone();
        self.pointer_retry = Some(meridian_loop::after(FAILED_RETRY, move || {
            with_inner(&weak, |inner| {
                inner.pointer_retry = None;
                if let Some(pointer) = &mut inner.pointer {
                    pointer.capture();
                }
            });
        }));
    }

    fn process(&mut self) {
        if let Some(id) = self.filled.take() {
            let picture = self.held(id).is_some_and(|held| !held.metadata_only);
            self.describe(id);
            if let (Some(stream), Some(index)) = (self.stream.clone(), self.index_of(id))
                && self.buffers.queue(&stream, index)
                && picture
            {
                self.pacer.record_frame(Instant::now());
            }
        }
        self.capture();
    }

    fn pointer_changed(&mut self) {
        if self.pointer_news {
            return;
        }
        self.pointer_news = true;
        let weak = self.weak.clone();
        meridian_loop::idle(move || {
            with_inner(&weak, |inner| {
                if std::mem::take(&mut inner.pointer_news) {
                    inner.send_pointer();
                }
            });
        });
    }

    /// The picture has not changed, so the pointer goes out in a buffer of
    /// its own, if one is free. If none is, it goes with the next picture.
    fn send_pointer(&mut self) {
        if !self.streaming || self.ended.is_none() || self.filled.is_some() {
            return;
        }
        let Some(id) = self.spare.take().or_else(|| self.dequeue()) else {
            return;
        };
        if let Some(held) = self.held(id) {
            held.metadata_only = true;
            held.changed.clear();
        }
        self.filled = Some(id);
        self.run_cycle();
    }

    /// A cycle started before the last one is done can drop the buffer the
    /// last one handed over, so they go one at a time.
    fn run_cycle(&mut self) {
        if self.cycling {
            self.cycle_wanted = true;
            return;
        }
        self.cycling = true;
        self.calls.push(Call::Trigger);
    }

    pub(super) fn end(&mut self) {
        self.pacer.cancel();
        self.retry.take();
        self.pointer_retry.take();
        if let Some(ended) = self.ended.take() {
            let _ = ended.send(());
        }
    }

    pub(super) fn shut_down(&mut self) -> Remains {
        self.pacer.cancel();
        self.retry.take();
        self.pointer_retry.take();
        self.pointer_news = false;
        self.release_watch.take();
        self.drop_frame();
        // While the stream still has them, so that it does not close what
        // it did not open once it goes.
        for (mut raw, _) in self.buffers.clear() {
            raw.forget_planes();
        }
        self.pointer = None;
        self.session.destroy();
        self.wayland.flush();
        (
            self.listener.take(),
            self.trigger_done.take(),
            self.stream.take(),
        )
    }
}

#[cfg(test)]
mod tests;
