//! One source recorded into one PipeWire stream. The stream's buffers are
//! ours, GPU buffers when the app can take them and shared memory when it
//! cannot, and the compositor copies each new frame straight into one of
//! them.

mod buffer;
mod format;
mod session;

use std::{
    cell::RefCell,
    os::fd::OwnedFd,
    rc::{Rc, Weak},
    sync::Arc,
};

use futures_channel::{mpsc, oneshot};
use futures_util::{
    FutureExt, StreamExt,
    future::{Shared, pending},
};
use pipewire::stream::{StreamListener, StreamRc};
use wayland_protocols::ext::{
    image_capture_source::v1::client::ext_image_capture_source_v1::ExtImageCaptureSourceV1,
    image_copy_capture::v1::client::{
        ext_image_copy_capture_frame_v1::ExtImageCopyCaptureFrameV1,
        ext_image_copy_capture_manager_v1::Options,
        ext_image_copy_capture_session_v1::ExtImageCopyCaptureSessionV1,
    },
};

use self::{
    buffer::{Buffer, Damage},
    format::{Constraints, Layout, Memory},
    session::{Call, CapturePacer, StreamEvent, with_inner},
};
use crate::{
    gpu::Gpu,
    pipewire::PipeWire,
    pointer::{self, Pointer},
    spa::{Buffers, TriggerDone},
    wayland::{Sink, Wayland},
};

/// How the pointer goes along with the picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CursorMode {
    Hidden,
    Embedded,
    Metadata,
}

struct Inner {
    wayland: Rc<Wayland>,
    pipewire: Rc<PipeWire>,
    session: ExtImageCopyCaptureSessionV1,
    hand_on: Arc<dyn Fn(StreamEvent) + Send + Sync>,
    weak: Weak<RefCell<Inner>>,

    offered: Constraints,
    size: (i32, i32),
    shm_layout: Option<Layout>,
    gpu_layout: Option<Layout>,
    modifiers: Vec<u64>,
    gpu_failed: bool,
    gpu: Option<Rc<Gpu>>,
    capabilities_known: bool,
    negotiates_devices: bool,
    memory: Memory,

    buffers: Buffers<Buffer>,
    next_buffer: u64,
    current: Option<u64>,
    /// Holds a frame, or news of the pointer alone, and goes back to the
    /// stream on its next cycle. The stream takes one buffer a cycle, so
    /// there is never more than one.
    filled: Option<u64>,
    spare: Option<u64>,
    frame: Option<(u64, ExtImageCopyCaptureFrameV1)>,
    next_frame: u64,
    frame_damage: Vec<Damage>,
    frame_transform: u32,

    pointer: Option<Pointer>,
    sent_cursor_image: u64,

    // Listeners drop before `stream` so hooks always unlink while pw_stream is live.
    trigger_done: Option<TriggerDone>,
    listener: Option<StreamListener<Weak<RefCell<Inner>>>>,
    stream: Option<StreamRc>,
    calls: Vec<Call>,
    announced: bool,
    streaming: bool,
    cycling: bool,
    cycle_wanted: bool,
    pacer: CapturePacer,
    retry: Option<meridian_loop::Source>,
    pointer_retry: Option<meridian_loop::Source>,
    pointer_news: bool,
    release_watch: Option<meridian_loop::Source>,
    release_event: Option<OwnedFd>,
    ready: Option<oneshot::Sender<()>>,
    ended: Option<oneshot::Sender<()>>,
}

/// A source being recorded, until dropped.
pub struct Stream {
    inner: Rc<RefCell<Inner>>,
    task: Option<meridian_loop::Task>,
    ready: Shared<oneshot::Receiver<()>>,
    ended: Shared<oneshot::Receiver<()>>,
}

impl Stream {
    /// Records `source` into a stream of its own once the compositor has
    /// described its frames.
    pub fn new(
        wayland: &Rc<Wayland>,
        pipewire: &Rc<PipeWire>,
        source: &ExtImageCaptureSourceV1,
        cursor: CursorMode,
    ) -> Self {
        let (events, mut heard) = mpsc::unbounded();
        let hand_on: Arc<dyn Fn(StreamEvent) + Send + Sync> = Arc::new(move |heard| {
            let _ = events.unbounded_send(heard);
        });
        let handle = wayland.handle();
        let options = if cursor == CursorMode::Embedded {
            Options::PaintCursors
        } else {
            Options::empty()
        };
        let session_hand_on = Arc::clone(&hand_on);
        let session = wayland.globals.copy.create_session(
            source,
            options,
            &handle,
            Sink::new(move |event| session_hand_on(StreamEvent::Session(event))),
        );
        let pointer = (cursor == CursorMode::Metadata)
            .then(|| create_pointer(wayland, source, &hand_on))
            .flatten();
        wayland.flush();

        let (ready, readied) = oneshot::channel();
        let (ended, ends) = oneshot::channel();
        let inner = Rc::new_cyclic(|weak| {
            RefCell::new(Inner {
                wayland: Rc::clone(wayland),
                pipewire: Rc::clone(pipewire),
                session,
                hand_on,
                weak: weak.clone(),
                offered: Constraints::default(),
                size: (0, 0),
                shm_layout: None,
                gpu_layout: None,
                modifiers: Vec::new(),
                gpu_failed: false,
                gpu: None,
                capabilities_known: false,
                negotiates_devices: false,
                memory: Memory::Shared,
                buffers: Buffers::default(),
                next_buffer: 0,
                current: None,
                filled: None,
                spare: None,
                frame: None,
                next_frame: 0,
                frame_damage: Vec::new(),
                frame_transform: 0,
                pointer,
                sent_cursor_image: 0,
                trigger_done: None,
                listener: None,
                stream: None,
                calls: Vec::new(),
                announced: false,
                streaming: false,
                cycling: false,
                cycle_wanted: false,
                pacer: CapturePacer::default(),
                retry: None,
                pointer_retry: None,
                pointer_news: false,
                release_watch: None,
                release_event: None,
                ready: Some(ready),
                ended: Some(ended),
            })
        });
        let hearing = Rc::downgrade(&inner);
        let task = meridian_loop::Task::start(async move {
            while let Some(heard) = heard.next().await {
                if hearing.strong_count() == 0 {
                    return;
                }
                with_inner(&hearing, |inner| inner.heard(heard));
            }
        });
        Self {
            inner,
            task: Some(task),
            ready: readied.shared(),
            ended: ends.shared(),
        }
    }

    /// Whether the node made it onto the graph, to be handed to the app;
    /// false once the stream has ended instead.
    pub async fn ready(&self) -> bool {
        let ended = self.ended.clone();
        futures_util::select! {
            ready = self.ready.clone().fuse() => ready.is_ok(),
            _ = ended.fuse() => false,
        }
    }

    /// Done once the source is gone, or PipeWire is.
    pub fn ended_signal(&self) -> impl Future<Output = ()> + 'static {
        let ended = self.ended.clone();
        async move {
            if ended.await.is_err() {
                pending::<()>().await;
            }
        }
    }

    pub fn node(&self) -> Option<u32> {
        self.inner
            .borrow()
            .stream
            .as_ref()
            .map(|stream| stream.node_id())
    }

    /// Unlike node ids, never handed out again once the node is gone.
    pub fn serial(&self) -> Option<u64> {
        let inner = self.inner.borrow();
        inner
            .stream
            .as_ref()?
            .properties()
            .get("object.serial")?
            .parse()
            .ok()
    }

    pub fn size(&self) -> (i32, i32) {
        self.inner.borrow().size
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        self.task.take();
        // Taken out first: the stream tells its listeners it is going,
        // which must find nothing borrowed, and nothing listening.
        let (listener, trigger_done, stream) = self.inner.borrow_mut().shut_down();
        drop(trigger_done);
        drop(listener);
        drop(stream);
    }
}

fn create_pointer(
    wayland: &Rc<Wayland>,
    source: &ExtImageCaptureSourceV1,
    hand_on: &Arc<dyn Fn(StreamEvent) + Send + Sync>,
) -> Option<Pointer> {
    let pointer = wayland.pointer()?;
    let pointer_hand_on = Arc::clone(hand_on);
    let cursor = wayland.globals.copy.create_pointer_cursor_session(
        source,
        &pointer,
        &wayland.handle(),
        Sink::new(move |event| {
            pointer_hand_on(StreamEvent::Pointer(pointer::PointerEvent::Cursor(event)));
        }),
    );
    let images_hand_on = Arc::clone(hand_on);
    Some(Pointer::new(
        Rc::clone(wayland),
        cursor,
        Arc::new(move |heard| images_hand_on(StreamEvent::Pointer(heard))),
    ))
}
