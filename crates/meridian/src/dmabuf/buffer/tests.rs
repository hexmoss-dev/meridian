use std::{
    cell::Cell,
    rc::Rc,
    time::{Duration, Instant},
};

use calloop::EventLoop;
use rustix::{io::write, pipe::pipe};

use super::*;

fn fence() -> (Plane, OwnedFd) {
    let (read, write) = pipe().expect("a pipe");
    let plane = Plane {
        fd: read,
        offset: 0,
        stride: 256,
    };
    (plane, write)
}

fn dmabuf(planes: Vec<Plane>) -> Option<Dmabuf> {
    let format = Format {
        fourcc: DrmFourcc::Argb8888 as u32,
        modifier: MOD_LINEAR,
    };
    Dmabuf::new(Size::new(64, 32), format, false, planes)
}

#[test]
fn a_dmabuf_has_one_to_four_planes() {
    assert!(dmabuf(Vec::new()).is_none());
    let planes = |count| (0..count).map(|_| fence().0).collect();
    assert!(dmabuf(planes(4)).is_some());
    assert!(dmabuf(planes(5)).is_none());
}

#[test]
fn dmabufs_are_the_same_only_when_they_are_one_buffer() {
    let one = dmabuf(vec![fence().0]).expect("a dmabuf");
    let other = dmabuf(vec![fence().0]).expect("a dmabuf");
    assert_eq!(one, one.clone());
    assert_ne!(one, other);
    let weak = one.weak();
    assert_eq!(weak, one.clone().weak());
    assert_ne!(weak, other.weak());
    assert!(!weak.is_gone());
    drop(one);
    assert!(weak.is_gone());
}

#[test]
fn written_fires_once_every_plane_is_written() {
    let ((first, first_fence), (second, second_fence)) = (fence(), fence());
    let dmabuf = dmabuf(vec![first, second]).expect("a dmabuf");
    let mut events = EventLoop::<()>::try_new().expect("an event loop");
    let fired = Rc::new(Cell::new(0));
    let source = Written::new(&dmabuf).expect("unwritten");
    let counted = Rc::clone(&fired);
    events
        .handle()
        .insert_source(source, move |(), (), ()| {
            counted.set(counted.get() + 1);
            Ok(())
        })
        .expect("watched");
    let turn = |events: &mut EventLoop<()>| {
        events
            .dispatch(Some(Duration::from_millis(10)), &mut ())
            .expect("a turn");
    };
    turn(&mut events);
    write(&first_fence, b"1").expect("a write");
    turn(&mut events);
    // The plane written is no longer watched: nothing wakes the loop.
    let waited = Instant::now();
    turn(&mut events);
    assert!(waited.elapsed() >= Duration::from_millis(9));
    assert!(!dmabuf.written());
    assert_eq!(fired.get(), 0);
    write(&second_fence, b"1").expect("a write");
    turn(&mut events);
    turn(&mut events);
    assert!(dmabuf.written());
    assert_eq!(fired.get(), 1);
    assert!(Written::new(&dmabuf).is_none());
}

#[test]
fn without_modifiers_a_buffer_is_laid_out_only_as_asked() {
    let linear = Some((BufferObjectFlags::LINEAR, MOD_LINEAR));
    assert_eq!(implicit(&[MOD_LINEAR]), linear);
    assert_eq!(implicit(&[MOD_INVALID, MOD_LINEAR]), linear);
    assert_eq!(
        implicit(&[MOD_INVALID]),
        Some((BufferObjectFlags::empty(), MOD_INVALID))
    );
    assert_eq!(implicit(&[0x0200_0000_0000_0001]), None);
}

#[test]
fn a_linear_buffer_is_allocated_on_the_gpu() {
    let Some(node) = crate::backend::gpu::test_node() else {
        return;
    };
    let file = File::options()
        .read(true)
        .write(true)
        .open(node)
        .expect("the render node opens");
    let device = gbm::Device::new(file).expect("gbm on the render node");
    let fourcc = DrmFourcc::Argb8888 as u32;
    let dmabuf = Dmabuf::allocate(
        &device,
        (64, 32),
        fourcc,
        &[MOD_LINEAR],
        BufferObjectFlags::RENDERING,
    )
    .expect("a buffer");
    assert_eq!(
        (dmabuf.size(), dmabuf.format()),
        (
            Size::new(64, 32),
            Format {
                fourcc,
                modifier: MOD_LINEAR
            }
        )
    );
    assert_eq!(dmabuf.planes().len(), 1);
    assert!(dmabuf.planes()[0].stride >= 64 * 4);
    assert!(dmabuf.written());
}

struct CountingWritten {
    inner: Written,
    process_calls: Rc<Cell<usize>>,
}

impl EventSource for CountingWritten {
    type Event = ();
    type Metadata = ();
    type Ret = io::Result<()>;
    type Error = io::Error;

    fn process_events<F>(
        &mut self,
        readiness: Readiness,
        token: Token,
        callback: F,
    ) -> io::Result<PostAction>
    where
        F: FnMut((), &mut ()) -> io::Result<()>,
    {
        self.process_calls.set(self.process_calls.get() + 1);
        self.inner.process_events(readiness, token, callback)
    }

    fn register(&mut self, poll: &mut Poll, tokens: &mut TokenFactory) -> calloop::Result<()> {
        self.inner.register(poll, tokens)
    }

    fn reregister(&mut self, poll: &mut Poll, tokens: &mut TokenFactory) -> calloop::Result<()> {
        self.inner.reregister(poll, tokens)
    }

    fn unregister(&mut self, poll: &mut Poll) -> calloop::Result<()> {
        self.inner.unregister(poll)
    }
}

struct CalloopWarnCounter(Arc<std::sync::atomic::AtomicUsize>);

impl tracing::Subscriber for CalloopWarnCounter {
    fn enabled(&self, metadata: &tracing::Metadata<'_>) -> bool {
        metadata.target().starts_with("calloop") && *metadata.level() <= tracing::Level::WARN
    }

    fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        tracing::span::Id::from_u64(1)
    }

    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}

    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}

    fn event(&self, event: &tracing::Event<'_>) {
        if self.enabled(event.metadata()) {
            self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
    }

    fn enter(&self, _: &tracing::span::Id) {}

    fn exit(&self, _: &tracing::span::Id) {}
}

#[test]
fn written_watches_one_plane_at_a_time_without_duplicate_batch_wakeups() {
    let ((first, first_fence), (second, second_fence), (third, third_fence)) =
        (fence(), fence(), fence());
    let dmabuf = dmabuf(vec![first, second, third]).expect("3-plane dmabuf");
    let mut events = EventLoop::<()>::try_new().expect("event loop");
    let fired = Rc::new(Cell::new(0));
    let process_calls = Rc::new(Cell::new(0));
    let source = CountingWritten {
        inner: Written::new(&dmabuf).expect("unwritten"),
        process_calls: Rc::clone(&process_calls),
    };
    let counted = Rc::clone(&fired);
    events
        .handle()
        .insert_source(source, move |(), (), ()| {
            counted.set(counted.get() + 1);
            Ok(())
        })
        .expect("insert source");

    // Signaling plane 1 while plane 0 is still unwritten must not wake the loop.
    write(&second_fence, b"1").expect("signal second plane");
    events
        .dispatch(Some(Duration::from_millis(15)), &mut ())
        .expect("dispatch while first plane pending");
    assert_eq!(
        process_calls.get(),
        0,
        "only the first unwritten plane should be registered in epoll"
    );
    assert_eq!(fired.get(), 0);

    // Signaling plane 0 drains already-ready plane 1 in one wakeup and waits on plane 2.
    write(&first_fence, b"1").expect("signal first plane");
    events
        .dispatch(Some(Duration::from_millis(15)), &mut ())
        .expect("dispatch after first plane");
    assert_eq!(process_calls.get(), 1);
    assert_eq!(fired.get(), 0);
    assert!(!dmabuf.written());

    let waited = Instant::now();
    events
        .dispatch(Some(Duration::from_millis(15)), &mut ())
        .expect("idle wait while third plane pending");
    assert!(waited.elapsed() >= Duration::from_millis(12));
    assert_eq!(process_calls.get(), 1);
    assert_eq!(fired.get(), 0);

    write(&third_fence, b"1").expect("signal third plane");
    events
        .dispatch(Some(Duration::from_millis(15)), &mut ())
        .expect("dispatch final plane");
    assert!(dmabuf.written());
    assert_eq!(fired.get(), 1);
    assert_eq!(process_calls.get(), 2);
}

#[test]
fn written_simultaneous_multi_plane_signal_fires_once_without_calloop_warnings() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    let ((first, first_fence), (second, second_fence), (third, third_fence)) =
        (fence(), fence(), fence());
    let dmabuf = dmabuf(vec![first, second, third]).expect("3-plane dmabuf");
    let mut events = EventLoop::<()>::try_new().expect("event loop");
    let fired = Rc::new(Cell::new(0));
    let source = Written::new(&dmabuf).expect("unwritten");
    let counted = Rc::clone(&fired);
    events
        .handle()
        .insert_source(source, move |(), (), ()| {
            counted.set(counted.get() + 1);
            Ok(())
        })
        .expect("insert source");

    write(&first_fence, b"1").expect("signal first");
    write(&second_fence, b"1").expect("signal second");
    write(&third_fence, b"1").expect("signal third");

    let warnings = Arc::new(AtomicUsize::new(0));
    let subscriber = CalloopWarnCounter(Arc::clone(&warnings));
    tracing::subscriber::with_default(subscriber, || {
        events
            .dispatch(Some(Duration::from_millis(15)), &mut ())
            .expect("dispatch simultaneous ready planes");
        events
            .dispatch(Some(Duration::ZERO), &mut ())
            .expect("follow-up dispatch");
    });

    assert!(dmabuf.written());
    assert_eq!(fired.get(), 1);
    assert_eq!(
        warnings.load(Ordering::Relaxed),
        0,
        "simultaneous multi-plane readiness must not trigger calloop warnings"
    );
}
