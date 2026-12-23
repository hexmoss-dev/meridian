use std::sync::atomic::AtomicUsize;

use super::*;

const REFRESH: Duration = Duration::from_millis(8);

struct Unfinished {
    after: Duration,
    asked: Arc<AtomicUsize>,
}

impl Blocker for Unfinished {
    fn state(&self) -> BlockerState {
        BlockerState::Pending
    }

    fn can_hand_to_gpu(&self, within: Duration) -> bool {
        self.after <= within
    }

    fn hand_to_gpu(&self, within: Duration) -> bool {
        self.asked.fetch_add(1, Ordering::Relaxed);
        self.after <= within
    }
}

fn unfinished(after: Duration, asked: &Arc<AtomicUsize>) -> Box<dyn Blocker + Send> {
    Box::new(Unfinished {
        after,
        asked: Arc::clone(asked),
    })
}

struct Cancelled;

impl Blocker for Cancelled {
    fn state(&self) -> BlockerState {
        BlockerState::Cancelled
    }
}

struct TestClient;

impl wayland_server::backend::ClientData for TestClient {
    fn initialized(&self, _client_id: wayland_server::backend::ClientId) {}

    fn disconnected(
        &self,
        _client_id: wayland_server::backend::ClientId,
        _reason: wayland_server::backend::DisconnectReason,
    ) {
    }
}

struct TestState;

impl wayland_server::Dispatch<WlSurface, ()> for TestState {
    fn request(
        _state: &mut Self,
        _client: &wayland_server::Client,
        _resource: &WlSurface,
        _request: wayland_server::protocol::wl_surface::Request,
        _data: &(),
        _display: &wayland_server::DisplayHandle,
        _data_init: &mut wayland_server::DataInit<'_, Self>,
    ) {
    }
}

fn live_surface() -> (
    wayland_server::Display<TestState>,
    std::os::unix::net::UnixStream,
    WlSurface,
) {
    let display = wayland_server::Display::<TestState>::new().expect("wayland display");
    let (server, peer) = std::os::unix::net::UnixStream::pair().expect("socket pair");
    let mut handle = display.handle();
    let client = handle
        .insert_client(server, Arc::new(TestClient))
        .expect("test client");
    let surface = client
        .create_resource::<WlSurface, (), TestState>(&handle, 1, ())
        .expect("test surface");
    (display, peer, surface)
}

#[test]
fn an_update_waiting_only_for_gpu_work_goes_when_unfinished_buffers_are_taken() {
    let asked = Arc::default();
    let blockers = [unfinished(REFRESH / 2, &asked)];
    assert_eq!(state_of(&blockers, None), BlockerState::Pending);
    assert_eq!(state_of(&blockers, Some(REFRESH)), BlockerState::Released);
}

#[test]
fn gpu_work_lately_longer_than_a_refresh_holds_its_update() {
    let asked = Arc::default();
    let blockers = [unfinished(REFRESH * 2, &asked)];
    assert_eq!(state_of(&blockers, Some(REFRESH)), BlockerState::Pending);
}

#[test]
fn a_barrier_before_gpu_work_holds_the_update_and_the_work_is_not_handed_over() {
    let asked = Arc::new(AtomicUsize::new(0));
    let blockers: [Box<dyn Blocker + Send>; 2] = [
        Box::new(Barrier::new(false)),
        unfinished(REFRESH / 2, &asked),
    ];
    assert_eq!(state_of(&blockers, Some(REFRESH)), BlockerState::Pending);
    assert_eq!(asked.load(Ordering::Relaxed), 0);
}

#[test]
fn gpu_work_handed_over_still_waits_for_a_barrier_after_it() {
    let asked = Arc::new(AtomicUsize::new(0));
    let blockers: [Box<dyn Blocker + Send>; 2] = [
        unfinished(REFRESH / 2, &asked),
        Box::new(Barrier::new(false)),
    ];
    assert_eq!(state_of(&blockers, Some(REFRESH)), BlockerState::Pending);
    assert_eq!(asked.load(Ordering::Relaxed), 0);
}

#[test]
fn a_cancelled_blocker_after_gpu_work_cancels_without_handing_over() {
    let asked = Arc::new(AtomicUsize::new(0));
    let blockers: [Box<dyn Blocker + Send>; 2] =
        [unfinished(REFRESH / 2, &asked), Box::new(Cancelled)];
    assert_eq!(state_of(&blockers, Some(REFRESH)), BlockerState::Cancelled);
    assert_eq!(asked.load(Ordering::Relaxed), 0);
}

#[test]
fn queued_update_behind_held_surface_does_not_hand_to_gpu_while_dropping_canceled() {
    let (_display, _peer, surface) = live_surface();
    let barrier = Barrier::new(false);
    let asked = Arc::new(AtomicUsize::new(0));

    let mut held = Transaction::default();
    held.add(&surface, 1);
    held.block(Box::new(barrier.clone()));

    let mut behind = Transaction::default();
    behind.add(&surface, 2);
    behind.block(unfinished(REFRESH / 2, &asked));

    let mut canceled = Transaction::default();
    canceled.add(&surface, 3);
    canceled.block(unfinished(REFRESH / 2, &asked));
    canceled.block(Box::new(Cancelled));

    let mut queue = Queue::default();
    queue.push(held);
    queue.push(behind);
    queue.push(canceled);

    assert!(queue.take_unfinished(REFRESH).is_empty());
    assert_eq!(asked.load(Ordering::Relaxed), 0);
    assert_eq!(queue.waiting.len(), 2);

    barrier.signal();
    let ready = queue.take_unfinished(REFRESH);
    assert_eq!(ready.len(), 2);
    assert_eq!(asked.load(Ordering::Relaxed), 1);
    assert!(queue.is_empty());
}
