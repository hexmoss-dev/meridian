use std::{
    fmt::Write as _,
    os::unix::net::UnixStream,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

use calloop::EventLoop;
use meridian_protocols::shortcuts::client::{
    meridian_shortcut_v1::{self, MeridianShortcutV1},
    meridian_shortcuts_v1::MeridianShortcutsV1,
};
use wayland_client::{
    Connection, Dispatch, EventQueue, Proxy, QueueHandle,
    globals::{GlobalListContents, registry_queue_init},
    protocol::wl_registry::WlRegistry,
};

use crate::{outputs::tests::headless_state_with, state::State};

const BOUND_SHORTCUT_LIMIT: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reply {
    Bound,
    Refused,
}

#[derive(Default)]
struct ShortcutPeerData {
    replies: Vec<Reply>,
}

impl Dispatch<WlRegistry, GlobalListContents> for ShortcutPeerData {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: wayland_client::protocol::wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<MeridianShortcutsV1, ()> for ShortcutPeerData {
    fn event(
        _: &mut Self,
        _: &MeridianShortcutsV1,
        _: <MeridianShortcutsV1 as Proxy>::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<MeridianShortcutV1, ()> for ShortcutPeerData {
    fn event(
        data: &mut Self,
        _: &MeridianShortcutV1,
        event: meridian_shortcut_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            meridian_shortcut_v1::Event::Bound => data.replies.push(Reply::Bound),
            meridian_shortcut_v1::Event::Refused => data.replies.push(Reply::Refused),
            _ => {}
        }
    }
}

struct ShortcutPeer {
    queue: EventQueue<ShortcutPeerData>,
    data: ShortcutPeerData,
    manager: MeridianShortcutsV1,
}

impl ShortcutPeer {
    fn connect(stream: UnixStream) -> Self {
        let conn = Connection::from_socket(stream).expect("connection");
        let (globals, queue) = registry_queue_init::<ShortcutPeerData>(&conn).expect("registry");
        let qh = queue.handle();
        let manager = globals.bind(&qh, 1..=1, ()).expect("meridian_shortcuts_v1");
        Self {
            queue,
            data: ShortcutPeerData::default(),
            manager,
        }
    }

    fn bind(&mut self, accelerator: String) -> (MeridianShortcutV1, Reply) {
        let before = self.data.replies.len();
        let shortcut = self.manager.bind(accelerator, &self.queue.handle(), ());
        self.queue.roundtrip(&mut self.data).expect("bind");
        assert_eq!(self.data.replies.len(), before + 1);
        (shortcut, self.data.replies[before])
    }
}

fn recv_turn<T>(
    state: &mut State,
    event_loop: &mut EventLoop<'static, State>,
    rx: &mpsc::Receiver<T>,
) -> T {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Ok(value) = rx.try_recv() {
            return value;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting on global shortcuts test"
        );
        state
            .turn(event_loop, Some(Duration::from_millis(5)))
            .expect("turn");
    }
}

fn step<T>(step_tx: &mpsc::Sender<T>, go_rx: &mpsc::Receiver<()>, value: T) -> bool {
    step_tx.send(value).is_ok() && go_rx.recv().is_ok()
}

fn free_accelerators(count: usize) -> Vec<String> {
    let mut list = Vec::with_capacity(count);
    for key in 13..=35u32 {
        for mask in 0..16u8 {
            let mut text = String::new();
            if mask & 1 != 0 {
                text.push_str("<Shift>");
            }
            if mask & 2 != 0 {
                text.push_str("<Control>");
            }
            if mask & 4 != 0 {
                text.push_str("<Alt>");
            }
            if mask & 8 != 0 {
                text.push_str("<Super>");
            }
            let _ = write!(text, "F{key}");
            list.push(text);
            if list.len() == count {
                return list;
            }
        }
    }
    list
}

#[test]
fn oversized_accelerators_are_refused() {
    let (mut event_loop, mut state) = headless_state_with(1, (128, 128), false);
    let (server_end, client_end) = UnixStream::pair().expect("socket pair");
    state.add_client(server_end);
    let (step_tx, step_rx) = mpsc::channel();
    let (go_tx, go_rx) = mpsc::channel();
    let worker = thread::spawn(move || {
        let mut peer = ShortcutPeer::connect(client_end);
        let within_limit = format!("{}F13", "<Control>".repeat(25));
        let over_limit = format!("{}F14", "<Control>".repeat(29));
        let huge = format!("{}F15", "<Control>".repeat(200));
        assert!(within_limit.len() <= 256);
        assert!(over_limit.len() > 256);
        let (ok, ok_reply) = peer.bind(within_limit);
        let (over, over_reply) = peer.bind(over_limit);
        let (big, big_reply) = peer.bind(huge);
        let _ = step(&step_tx, &go_rx, (ok_reply, over_reply, big_reply));
        drop((ok, over, big, peer));
    });

    let (ok_reply, over_reply, big_reply) = recv_turn(&mut state, &mut event_loop, &step_rx);
    assert_eq!(ok_reply, Reply::Bound);
    assert_eq!(over_reply, Reply::Refused);
    assert_eq!(big_reply, Reply::Refused);
    assert_eq!(state.keys.global_shortcuts.bound.len(), 1);
    let _ = go_tx.send(());
    worker.join().expect("worker");
}

#[test]
fn bound_shortcuts_are_capped_and_freed_on_destroy() {
    let (mut event_loop, mut state) = headless_state_with(1, (128, 128), false);
    let (server_end, client_end) = UnixStream::pair().expect("socket pair");
    state.add_client(server_end);
    let (step_tx, step_rx) = mpsc::channel();
    let (go_tx, go_rx) = mpsc::channel();
    let worker = thread::spawn(move || {
        let mut peer = ShortcutPeer::connect(client_end);
        let mut names = free_accelerators(BOUND_SHORTCUT_LIMIT + 2).into_iter();
        let mut bound = Vec::with_capacity(BOUND_SHORTCUT_LIMIT);
        for _ in 0..BOUND_SHORTCUT_LIMIT {
            let (shortcut, reply) = peer.bind(names.next().expect("accelerator"));
            assert_eq!(reply, Reply::Bound);
            bound.push(shortcut);
        }
        let extra_one_name = names.next().expect("extra 1");
        let (extra_one, reply_one) = peer.bind(extra_one_name.clone());
        let (extra_two, reply_two) = peer.bind(names.next().expect("extra 2"));
        if !step(&step_tx, &go_rx, (reply_one, reply_two)) {
            return;
        }
        extra_one.destroy();
        extra_two.destroy();
        bound.pop().expect("bound").destroy();
        peer.queue.roundtrip(&mut peer.data).expect("unbind");
        let (recovered, reply_recovered) = peer.bind(extra_one_name);
        let _ = step(&step_tx, &go_rx, (reply_recovered, reply_two));
        drop((recovered, bound, peer));
    });

    let (reply_one, reply_two) = recv_turn(&mut state, &mut event_loop, &step_rx);
    assert_eq!((reply_one, reply_two), (Reply::Refused, Reply::Refused));
    assert_eq!(
        state.keys.global_shortcuts.bound.len(),
        BOUND_SHORTCUT_LIMIT
    );
    go_tx.send(()).expect("continue");

    let (reply_recovered, _) = recv_turn(&mut state, &mut event_loop, &step_rx);
    assert_eq!(reply_recovered, Reply::Bound);
    assert_eq!(
        state.keys.global_shortcuts.bound.len(),
        BOUND_SHORTCUT_LIMIT
    );
    let _ = go_tx.send(());
    worker.join().expect("worker");
}
