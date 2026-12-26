use super::*;

const VRR_PERIOD: Duration = Duration::from_nanos(6_944_444);
const FIXED_PERIOD: Duration = Duration::from_micros(8_333);

fn vrr_target(shown: Instant) -> RefreshTarget {
    RefreshTarget {
        shown,
        period: VRR_PERIOD,
        variable: true,
        lead_ahead: Duration::from_micros(2_500),
        lead_least: Duration::from_micros(1_250),
    }
}

fn fixed_target(shown: Instant, lead_ahead: Duration, lead_least: Duration) -> RefreshTarget {
    RefreshTarget {
        shown,
        period: FIXED_PERIOD,
        variable: false,
        lead_ahead,
        lead_least,
    }
}

#[test]
fn vrr_wakes_ahead_by_lead_before_requested_due_time() {
    let now = Instant::now();
    let target = Some(vrr_target(now + Duration::from_micros(6_444)));
    let lead = Duration::from_micros(2_500);
    let cap60 = Duration::from_micros(16_170);
    let cap120 = Duration::from_micros(7_830);
    assert_eq!(
        wake_for(cap60, now, target),
        (now + cap60).checked_sub(lead)
    );
    assert_eq!(
        wake_for(cap120, now, target),
        (now + cap120).checked_sub(lead)
    );

    let imminent_target = Some(vrr_target(now + Duration::from_micros(1_000)));
    assert_eq!(
        wake_for(Duration::from_micros(2_000), now, imminent_target),
        Some(now)
    );
}

#[test]
fn vrr_is_due_releases_at_lead_ahead_before_due() {
    let now = Instant::now();
    let clock = Duration::from_secs(10);
    let target = Some(vrr_target(now));
    let before_lead = clock + Duration::from_micros(3_500);
    let at_lead = clock + Duration::from_micros(2_500);
    assert!(!is_due(before_lead, clock, now, target));
    assert!(is_due(at_lead, clock, now, target));
    assert_eq!(
        wake_for(Duration::from_micros(2_500), now, target),
        Some(now)
    );
}

#[test]
fn vrr_not_before_records_exact_due_only_when_released_early_on_vrr() {
    let now = Instant::now();
    let clock = Duration::from_secs(10);
    let vrr = Some(vrr_target(now));
    let fixed = Some(fixed_target(
        now + FIXED_PERIOD,
        Duration::from_micros(4_500),
        Duration::from_micros(2_250),
    ));
    let future_due = clock + Duration::from_micros(2_500);

    assert_eq!(
        vrr_not_before(future_due, clock, now, vrr),
        Some(now + Duration::from_micros(2_500))
    );
    assert_eq!(vrr_not_before(clock, clock, now, vrr), None);
    assert_eq!(
        vrr_not_before(
            clock.saturating_sub(Duration::from_millis(1)),
            clock,
            now,
            vrr
        ),
        None
    );
    assert_eq!(vrr_not_before(future_due, clock, now, fixed), None);
    assert_eq!(vrr_not_before(future_due, clock, now, None), None);
}

#[test]
fn vrr_releases_once_minimum_period_reaches_due() {
    let now = Instant::now();
    let clock = Duration::from_secs(10);
    let target = Some(vrr_target(now + VRR_PERIOD));
    let due = clock + Duration::from_micros(6_444);
    assert!(is_due(due, clock, now, target));
    assert_eq!(
        wake_for(Duration::from_micros(6_444), now, target),
        Some(now)
    );
}

#[test]
fn fixed_refresh_wakes_at_target_draw_deadline() {
    let now = Instant::now();
    let lead_ahead = Duration::from_micros(4_500);
    let lead_least = Duration::from_micros(2_250);
    let first = now + Duration::from_micros(7_833);
    let target = Some(fixed_target(first, lead_ahead, lead_least));
    let due_left = Duration::from_micros(15_666);
    let second = first + FIXED_PERIOD;
    assert_eq!(
        wake_for(due_left, now, target),
        second.checked_sub(lead_ahead)
    );
}

#[test]
fn fixed_refresh_long_lead_waits_for_target_switch() {
    let now = Instant::now();
    let lead_ahead = Duration::from_millis(12);
    let lead_least = Duration::from_millis(2);
    let first = now + Duration::from_millis(7);
    let target = Some(fixed_target(first, lead_ahead, lead_least));
    let expected_switch = first.checked_sub(lead_least).unwrap() + Duration::from_nanos(1);
    assert_eq!(
        wake_for(Duration::from_millis(14), now, target),
        Some(expected_switch)
    );
}

#[test]
fn fixed_refresh_releases_when_drawn_for_reaches_due() {
    let now = Instant::now();
    let clock = Duration::from_secs(10);
    let second = now + FIXED_PERIOD + Duration::from_micros(2_166);
    let target = Some(fixed_target(
        second,
        Duration::from_micros(10_500),
        Duration::from_micros(5_250),
    ));
    let due = clock + Duration::from_millis(10);
    assert!(is_due(due, clock, now, target));
}

#[test]
fn without_output_clock_wakes_at_exact_due() {
    let now = Instant::now();
    let left = Duration::from_millis(25);
    assert_eq!(wake_for(left, now, None), Some(now + left));
}

#[test]
fn a_time_further_off_than_the_clock_counts_wakes_nothing() {
    let now = Instant::now();
    assert_eq!(wake_for(Duration::MAX, now, None), None);
    assert_eq!(
        wake_for(Duration::MAX, now, Some(vrr_target(now + VRR_PERIOD))),
        None
    );
    assert_eq!(
        wake_for(
            Duration::MAX,
            now,
            Some(fixed_target(
                now + FIXED_PERIOD,
                Duration::from_millis(3),
                Duration::from_millis(1),
            )),
        ),
        None
    );
}

#[test]
fn barrier_release_without_applied_or_unfinished_commit_skips_frame_queue() {
    let empty = TimedRelease {
        wake: None,
        applied: false,
        signalled: true,
        not_before: Vec::new(),
    };
    assert!(!empty.queues_frame(false));
    assert!(empty.queues_frame(true));
    let applied = TimedRelease {
        wake: None,
        applied: true,
        signalled: true,
        not_before: Vec::new(),
    };
    assert!(applied.queues_frame(false));
}

#[test]
fn clamp_due_bounds_far_future_timestamps_and_skips_past() {
    let now = Duration::from_secs(100);
    assert_eq!(clamp_due(now, now), None);
    assert_eq!(
        clamp_due(now.saturating_sub(Duration::from_millis(1)), now),
        None
    );

    let near = now + Duration::from_millis(50);
    assert_eq!(
        clamp_due(near, now),
        Some((near, Duration::from_millis(50)))
    );

    let far = Duration::MAX;
    assert_eq!(
        clamp_due(far, now),
        Some((now + MAX_TIMED_HORIZON, MAX_TIMED_HORIZON))
    );
}

#[test]
fn accept_timed_caps_per_surface_and_total_and_prunes_dead_entries() {
    let counter = Arc::new(AtomicUsize::new(0));
    let mut entries: Vec<(bool, PendingSlot)> = (0..MAX_TIMED_PER_SURFACE)
        .map(|_| (true, PendingSlot::acquire(&counter)))
        .collect();
    assert_eq!(counter.load(Ordering::Relaxed), MAX_TIMED_PER_SURFACE);
    assert!(!accept_timed(
        &mut entries,
        counter.load(Ordering::Relaxed),
        |&(alive, _)| alive,
        |_| {},
    ));
    assert!(accept_timed(&mut entries, 0, |&(alive, _)| alive, |_| {}));
    entries.pop();
    assert_eq!(counter.load(Ordering::Relaxed), MAX_TIMED_PER_SURFACE - 1);
    assert!(accept_timed(
        &mut entries,
        counter.load(Ordering::Relaxed),
        |&(alive, _)| alive,
        |_| {},
    ));

    let mut full: Vec<bool> = (0..MAX_TIMED_TOTAL).map(|index| index != 0).collect();
    let mut pruned = 0usize;
    assert!(accept_timed(&mut full, 0, |&alive| alive, |_| pruned += 1));
    assert_eq!(pruned, 1);
    assert_eq!(full.len(), MAX_TIMED_TOTAL - 1);

    full.push(true);
    assert!(!accept_timed(&mut full, 0, |&alive| alive, |_| {}));
}

#[derive(Default)]
struct FifoTestClient {
    configured: Vec<bool>,
}

macro_rules! ignore_fifo_dispatch {
    ($($ty:ty),+ $(,)?) => {
        $(
            impl wayland_client::Dispatch<$ty, ()> for FifoTestClient {
                fn event(
                    _: &mut Self,
                    _: &$ty,
                    _: <$ty as wayland_client::Proxy>::Event,
                    (): &(),
                    _: &wayland_client::Connection,
                    _: &wayland_client::QueueHandle<Self>,
                ) {}
            }
        )+
    };
}

ignore_fifo_dispatch!(
    wayland_client::protocol::wl_compositor::WlCompositor,
    wayland_client::protocol::wl_shm::WlShm,
    wayland_client::protocol::wl_shm_pool::WlShmPool,
    wayland_client::protocol::wl_buffer::WlBuffer,
    wayland_client::protocol::wl_surface::WlSurface,
    wayland_protocols::xdg::shell::client::xdg_toplevel::XdgToplevel,
    wayland_protocols::wp::fifo::v1::client::wp_fifo_manager_v1::WpFifoManagerV1,
    wayland_protocols::wp::fifo::v1::client::wp_fifo_v1::WpFifoV1,
);

impl
    wayland_client::Dispatch<
        wayland_client::protocol::wl_registry::WlRegistry,
        wayland_client::globals::GlobalListContents,
    > for FifoTestClient
{
    fn event(
        _: &mut Self,
        _: &wayland_client::protocol::wl_registry::WlRegistry,
        _: wayland_client::protocol::wl_registry::Event,
        _: &wayland_client::globals::GlobalListContents,
        _: &wayland_client::Connection,
        _: &wayland_client::QueueHandle<Self>,
    ) {
    }
}

impl wayland_client::Dispatch<wayland_protocols::xdg::shell::client::xdg_wm_base::XdgWmBase, ()>
    for FifoTestClient
{
    fn event(
        _: &mut Self,
        wm: &wayland_protocols::xdg::shell::client::xdg_wm_base::XdgWmBase,
        event: wayland_protocols::xdg::shell::client::xdg_wm_base::Event,
        (): &(),
        _: &wayland_client::Connection,
        _: &wayland_client::QueueHandle<Self>,
    ) {
        if let wayland_protocols::xdg::shell::client::xdg_wm_base::Event::Ping { serial } = event {
            wm.pong(serial);
        }
    }
}

impl wayland_client::Dispatch<wayland_protocols::xdg::shell::client::xdg_surface::XdgSurface, usize>
    for FifoTestClient
{
    fn event(
        state: &mut Self,
        surface: &wayland_protocols::xdg::shell::client::xdg_surface::XdgSurface,
        event: wayland_protocols::xdg::shell::client::xdg_surface::Event,
        &index: &usize,
        _: &wayland_client::Connection,
        _: &wayland_client::QueueHandle<Self>,
    ) {
        if let wayland_protocols::xdg::shell::client::xdg_surface::Event::Configure { serial } =
            event
        {
            surface.ack_configure(serial);
            state.configured[index] = true;
        }
    }
}

enum FifoClientCmd {
    QueuePair(usize),
    Quit,
}

fn spawn_fifo_client(
    client_end: std::os::unix::net::UnixStream,
    window_count: usize,
    mapped_tx: std::sync::mpsc::Sender<()>,
    queued_tx: std::sync::mpsc::Sender<()>,
    cmd_rx: std::sync::mpsc::Receiver<FifoClientCmd>,
) -> std::thread::JoinHandle<()> {
    use std::os::fd::AsFd;

    use wayland_client::{
        Connection,
        globals::registry_queue_init,
        protocol::{
            wl_compositor::WlCompositor,
            wl_shm::{Format, WlShm},
        },
    };
    use wayland_protocols::{
        wp::fifo::v1::client::wp_fifo_manager_v1::WpFifoManagerV1,
        xdg::shell::client::xdg_wm_base::XdgWmBase,
    };

    std::thread::spawn(move || {
        let conn = Connection::from_socket(client_end).expect("wayland connection");
        let (globals, mut queue) = registry_queue_init::<FifoTestClient>(&conn).expect("registry");
        let qh = queue.handle();
        let compositor: WlCompositor = globals.bind(&qh, 1..=6, ()).expect("wl_compositor");
        let shm: WlShm = globals.bind(&qh, 1..=1, ()).expect("wl_shm");
        let wm: XdgWmBase = globals.bind(&qh, 1..=7, ()).expect("xdg_wm_base");
        let fifo_mgr: WpFifoManagerV1 = globals.bind(&qh, 1..=1, ()).expect("wp_fifo_manager_v1");

        let mut client = FifoTestClient {
            configured: vec![false; window_count],
        };
        let mut surfaces = Vec::with_capacity(window_count);
        let mut fifos = Vec::with_capacity(window_count);
        let mut held = Vec::with_capacity(window_count);

        for index in 0..window_count {
            let surface = compositor.create_surface(&qh, ());
            let xdg_surface = wm.get_xdg_surface(&surface, &qh, index);
            let toplevel = xdg_surface.get_toplevel(&qh, ());
            surface.commit();
            while !client.configured[index] {
                queue.blocking_dispatch(&mut client).expect("configure");
            }
            let bytes = 64_u64 * 64 * 4;
            let file = tempfile::tempfile().expect("shm file");
            file.set_len(bytes).expect("set len");
            let pool = shm.create_pool(
                file.as_fd(),
                i32::try_from(bytes).expect("shm size"),
                &qh,
                (),
            );
            let buffer = pool.create_buffer(0, 64, 64, 64 * 4, Format::Argb8888, &qh, ());
            surface.attach(Some(&buffer), 0, 0);
            surface.commit();
            queue.roundtrip(&mut client).expect("mapped");
            let fifo = fifo_mgr.get_fifo(&surface, &qh, ());
            surfaces.push(surface);
            fifos.push(fifo);
            held.push((xdg_surface, toplevel, pool, buffer, file));
        }
        mapped_tx.send(()).expect("mapped");

        for cmd in cmd_rx {
            match cmd {
                FifoClientCmd::QueuePair(index) => {
                    for _ in 0..2 {
                        fifos[index].wait_barrier();
                        fifos[index].set_barrier();
                        surfaces[index].commit();
                    }
                    queue.roundtrip(&mut client).expect("queued");
                    queued_tx.send(()).expect("queued reply");
                }
                FifoClientCmd::Quit => break,
            }
        }
        drop(fifos);
        drop(held);
    })
}

struct FifoHarness {
    event_loop: calloop::EventLoop<'static, State>,
    state: State,
    queued_rx: std::sync::mpsc::Receiver<()>,
    cmd_tx: std::sync::mpsc::Sender<FifoClientCmd>,
    thread: std::thread::JoinHandle<()>,
}

impl FifoHarness {
    fn start(window_count: usize) -> Self {
        use std::{os::unix::net::UnixStream, sync::mpsc};

        use crate::{
            config::{BackendKind, Config, SettingsSource},
            geometry::Size,
        };

        let mut event_loop = calloop::EventLoop::try_new().expect("event loop");
        let mut config = Config {
            backend: BackendKind::Headless { outputs: 1 },
            output_size: Some(Size::from((800, 600))),
            settings: SettingsSource::Fixed,
            ..Config::default()
        };
        config.desktop.animations.enabled = false;
        let mut state = State::new(&config, &mut event_loop, false).expect("headless state");

        let (server_end, client_end) = UnixStream::pair().expect("socket pair");
        state.add_client(server_end);
        let (mapped_tx, mapped_rx) = mpsc::channel();
        let (queued_tx, queued_rx) = mpsc::channel();
        let (cmd_tx, cmd_rx) = mpsc::channel();
        let thread = spawn_fifo_client(client_end, window_count, mapped_tx, queued_tx, cmd_rx);

        turn_until(&mut event_loop, &mut state, &mapped_rx);
        Self {
            event_loop,
            state,
            queued_rx,
            cmd_tx,
            thread,
        }
    }

    fn queue_pair(&mut self, index: usize) {
        self.cmd_tx
            .send(FifoClientCmd::QueuePair(index))
            .expect("queue pair");
        turn_until(&mut self.event_loop, &mut self.state, &self.queued_rx);
    }

    fn finish(mut self) {
        let _ = self.cmd_tx.send(FifoClientCmd::Quit);
        let deadline = Instant::now() + Duration::from_secs(5);
        while !self.thread.is_finished() {
            assert!(Instant::now() < deadline, "timed out joining client");
            self.state
                .turn(&mut self.event_loop, Some(Duration::from_millis(5)))
                .expect("turn");
        }
        self.thread.join().expect("client thread");
    }
}

fn turn_until(
    event_loop: &mut calloop::EventLoop<'static, State>,
    state: &mut State,
    rx: &std::sync::mpsc::Receiver<()>,
) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while rx.try_recv().is_err() {
        assert!(Instant::now() < deadline, "timed out waiting for client");
        state
            .turn(event_loop, Some(Duration::from_millis(5)))
            .expect("turn");
    }
}

#[test]
fn hidden_minimized_fifo_window_paces_at_hidden_pace_while_visible_lowers_each_frame() {
    let mut harness = FifoHarness::start(2);
    let visible_id = harness.state.shell.windows[0].id;
    let hidden_id = harness.state.shell.windows[1].id;
    let hidden_surface = harness
        .state
        .shell
        .window(hidden_id)
        .expect("hidden window")
        .wl_surface()
        .clone();

    harness.state.set_minimized(hidden_id, true);
    harness.state.frame();
    harness.state.hidden_told = Instant::now();

    let visible_before = harness
        .state
        .shell
        .window(visible_id)
        .expect("visible")
        .commits;
    let hidden_before = harness
        .state
        .shell
        .window(hidden_id)
        .expect("hidden")
        .commits;

    harness.queue_pair(0);
    harness.queue_pair(1);

    for _ in 0..3 {
        harness.state.frame();
    }
    let visible_after = harness
        .state
        .shell
        .window(visible_id)
        .expect("visible")
        .commits;
    let hidden_after_fg = harness
        .state
        .shell
        .window(hidden_id)
        .expect("hidden")
        .commits;
    assert_eq!(
        visible_after,
        visible_before + 2,
        "visible FIFO window must unblock on foreground flips"
    );
    assert_eq!(
        hidden_after_fg,
        hidden_before + 1,
        "minimized FIFO window must not unblock its second commit before HIDDEN_PACE"
    );
    assert!(
        with_states(&hidden_surface, fifo::raised),
        "minimized FIFO barrier must remain raised before HIDDEN_PACE"
    );

    harness.state.hidden_told = Instant::now()
        .checked_sub(HIDDEN_PACE + Duration::from_millis(10))
        .expect("past hidden pace");
    harness.state.frame();
    let hidden_after_pace = harness
        .state
        .shell
        .window(hidden_id)
        .expect("hidden")
        .commits;
    assert_eq!(
        hidden_after_pace,
        hidden_before + 2,
        "minimized FIFO window must unblock once HIDDEN_PACE elapses"
    );

    harness.finish();
}

#[test]
fn unseen_session_paces_fifo_updates_at_hidden_pace() {
    use crate::backend::Backend;

    let mut harness = FifoHarness::start(1);
    let win_id = harness.state.shell.windows[0].id;
    let win_surface = harness
        .state
        .shell
        .window(win_id)
        .expect("window")
        .wl_surface()
        .clone();

    if let Backend::Headless(headless) = &mut harness.state.backend {
        headless.set_away(true);
    }
    harness.state.frame();
    harness.state.hidden_told = Instant::now();

    let before = harness.state.shell.window(win_id).expect("window").commits;
    harness.queue_pair(0);
    harness.state.frame();
    assert_eq!(
        harness.state.shell.window(win_id).expect("window").commits,
        before + 1,
        "switched-away session must not lower FIFO barriers before HIDDEN_PACE"
    );
    assert!(with_states(&win_surface, fifo::raised));

    harness.state.hidden_told = Instant::now()
        .checked_sub(HIDDEN_PACE + Duration::from_millis(10))
        .expect("past hidden pace");
    harness.state.frame();
    assert_eq!(
        harness.state.shell.window(win_id).expect("window").commits,
        before + 2,
        "switched-away session must lower FIFO barriers once HIDDEN_PACE elapses"
    );

    harness.finish();
}

#[test]
fn arm_timed_wake_records_immediate_due_wake_for_same_tick_release() {
    use calloop::EventLoop;

    use crate::{
        config::{BackendKind, Config, SettingsSource},
        geometry::Size,
        state::State,
    };

    let mut event_loop = EventLoop::try_new().expect("event loop");
    let config = Config {
        backend: BackendKind::Headless { outputs: 1 },
        output_size: Some(Size::from((64, 48))),
        settings: SettingsSource::Fixed,
        ..Config::default()
    };
    let mut state = State::new(&config, &mut event_loop, false).expect("headless state");

    let now = Instant::now();
    state.arm_timed_wake(Some(now));
    assert_eq!(
        state.timed_wake,
        Some(now),
        "immediately due timed commit must arm timed_wake so tick releases it in the same turn"
    );

    let later = now + Duration::from_millis(5);
    state.arm_timed_wake(Some(later));
    assert_eq!(state.timed_wake, Some(now));

    let earlier = now.checked_sub(Duration::from_millis(1)).unwrap_or(now);
    state.arm_timed_wake(Some(earlier));
    assert_eq!(state.timed_wake, Some(earlier));
}
