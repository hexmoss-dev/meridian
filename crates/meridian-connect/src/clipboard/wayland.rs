//! Optional Wayland `ext-data-control-v1` clipboard bridge used by the user
//! daemon when running inside a Wayland session. Uses `eventfd` wakeup (zero
//! idle polling), ignores self-owned selections to prevent deadlock, skips
//! reading while disabled or locked, and bounds background pipe I/O.

use std::{
    fs::File,
    io::{self, Read as _, Write as _},
    os::fd::{AsFd as _, OwnedFd},
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use async_channel::{Receiver, Sender};
use rustix::{
    event::{EventfdFlags, PollFd, PollFlags, Timespec, eventfd, poll},
    fs::OFlags,
};
use wayland_client::{
    Connection, Dispatch, Proxy as _, QueueHandle,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{
        wl_registry::{self, WlRegistry},
        wl_seat::{self, WlSeat},
    },
};
use wayland_protocols::ext::data_control::v1::client::{
    ext_data_control_device_v1::{self, ExtDataControlDeviceV1},
    ext_data_control_manager_v1::ExtDataControlManagerV1,
    ext_data_control_offer_v1::{self, ExtDataControlOfferV1},
    ext_data_control_source_v1::{self, ExtDataControlSourceV1},
};

use super::{MIME_PNG, MIME_TEXT_UTF8, SECRET_HINT_MIME, has_inline_secret_mime, is_secret_offer};

const TEXT_MIMES: [&str; 4] = [MIME_TEXT_UTF8, "text/plain", "UTF8_STRING", "STRING"];
const SECRET_HINT_MAX_BYTES: usize = 64;
/// Upper bound for reading or writing a clipboard transfer pipe before aborting.
const PIPE_IO_TIMEOUT: Duration = Duration::from_secs(2);
/// Caps simultaneous background pipe reader threads spawned for clipboard offers.
const MAX_READ_WORKERS: usize = 2;
/// Caps simultaneous background pipe writer threads serving `Send` requests.
const MAX_SEND_WORKERS: usize = 4;

#[derive(Debug, Clone)]
pub struct LocalClipboardOffer {
    pub offered_mimes: Vec<String>,
    pub secret_hint: Option<Vec<u8>>,
    pub mime_type: String,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct SetClipboardCommand {
    pub mime_type: String,
    pub bytes: Vec<u8>,
}

/// Handle to the background Wayland clipboard thread.
pub struct WaylandClipboard {
    set_tx: Sender<SetClipboardCommand>,
    wake_fd: Arc<OwnedFd>,
    active: Arc<AtomicBool>,
    images_enabled: Arc<AtomicBool>,
    max_bytes: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
}

impl WaylandClipboard {
    /// Connects to the active Wayland display via `ext-data-control-v1` if
    /// available; returns `None` in headless environments.
    pub fn try_start(
        active: bool,
        images_enabled: bool,
        max_bytes: usize,
    ) -> Option<(Self, Receiver<LocalClipboardOffer>)> {
        let connection = Connection::connect_to_env().ok()?;
        let wake_fd = Arc::new(eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK).ok()?);
        let (offer_tx, offer_rx) = async_channel::bounded(8);
        let (set_tx, set_rx) = async_channel::bounded(8);
        let active_flag = Arc::new(AtomicBool::new(active));
        let images_flag = Arc::new(AtomicBool::new(images_enabled));
        let max_size = Arc::new(AtomicUsize::new(max_bytes));
        let stop = Arc::new(AtomicBool::new(false));

        let ctx = LoopContext {
            wake_fd: Arc::clone(&wake_fd),
            active: Arc::clone(&active_flag),
            images_enabled: Arc::clone(&images_flag),
            max_bytes: Arc::clone(&max_size),
            stop: Arc::clone(&stop),
            read_workers: Arc::new(AtomicUsize::new(0)),
            send_workers: Arc::new(AtomicUsize::new(0)),
        };
        let spawned = thread::Builder::new()
            .name("connect-clipboard".to_owned())
            .spawn(move || {
                run_wayland_loop(&connection, &offer_tx, &set_rx, &ctx);
            });
        if spawned.is_err() {
            return None;
        }
        Some((
            Self {
                set_tx,
                wake_fd,
                active: active_flag,
                images_enabled: images_flag,
                max_bytes: max_size,
                stop,
            },
            offer_rx,
        ))
    }

    pub fn set_active(&self, active: bool) {
        self.active.store(active, Ordering::Relaxed);
        signal_eventfd(&self.wake_fd);
    }

    pub fn update_limits(&self, images_enabled: bool, max_bytes: usize) {
        self.images_enabled.store(images_enabled, Ordering::Relaxed);
        self.max_bytes.store(max_bytes, Ordering::Relaxed);
    }

    pub fn apply_remote(&self, mime_type: String, bytes: Vec<u8>) {
        if self
            .set_tx
            .try_send(SetClipboardCommand { mime_type, bytes })
            .is_ok()
        {
            signal_eventfd(&self.wake_fd);
        }
    }
}

impl Drop for WaylandClipboard {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        signal_eventfd(&self.wake_fd);
    }
}

struct LoopContext {
    wake_fd: Arc<OwnedFd>,
    active: Arc<AtomicBool>,
    images_enabled: Arc<AtomicBool>,
    max_bytes: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
    read_workers: Arc<AtomicUsize>,
    send_workers: Arc<AtomicUsize>,
}

type OfferMimes = Mutex<Vec<String>>;

struct SourceData {
    bytes: Arc<[u8]>,
    send_workers: Arc<AtomicUsize>,
}

struct BridgeState {
    pending_offer: Option<ExtDataControlOfferV1>,
    manager: Option<ExtDataControlManagerV1>,
    device: Option<ExtDataControlDeviceV1>,
    own_source: Option<ExtDataControlSourceV1>,
}

fn run_wayland_loop(
    connection: &Connection,
    offer_tx: &Sender<LocalClipboardOffer>,
    set_rx: &Receiver<SetClipboardCommand>,
    ctx: &LoopContext,
) {
    let Ok((globals, mut queue)) = registry_queue_init::<BridgeState>(connection) else {
        return;
    };
    let handle = queue.handle();
    let Ok(manager) = globals.bind::<ExtDataControlManagerV1, _, _>(&handle, 1..=1, ()) else {
        tracing::info!("compositor lacks ext-data-control-v1; clipboard bridge inactive");
        return;
    };
    let Ok(seat) = globals.bind::<WlSeat, _, _>(&handle, 1..=9, ()) else {
        return;
    };
    let device = manager.get_data_device(&seat, &handle, ());
    let mut state = BridgeState {
        pending_offer: None,
        manager: Some(manager),
        device: Some(device),
        own_source: None,
    };
    if queue.roundtrip(&mut state).is_err() {
        return;
    }

    while !ctx.stop.load(Ordering::Relaxed) {
        drain_eventfd(&ctx.wake_fd);
        while let Ok(command) = set_rx.try_recv() {
            apply_selection(&mut state, &handle, connection, command, &ctx.send_workers);
        }
        if queue.dispatch_pending(&mut state).is_err() {
            break;
        }
        if let Some(offer) = state.pending_offer.take() {
            dispatch_offer(&state, &offer, connection, offer_tx, ctx);
        }
        let _ = connection.flush();
        if !wait_for_events(connection, &ctx.wake_fd) {
            break;
        }
    }
}

fn wait_for_events(connection: &Connection, wake_fd: &OwnedFd) -> bool {
    let Some(guard) = connection.prepare_read() else {
        return true;
    };
    let wl_fd = guard.connection_fd();
    let mut pollfds = [
        PollFd::new(&wl_fd, PollFlags::IN),
        PollFd::new(wake_fd, PollFlags::IN),
    ];
    match poll(&mut pollfds, None) {
        Ok(_) => {
            let revents = pollfds[0].revents();
            if revents.contains(PollFlags::IN) {
                match guard.read() {
                    Ok(0) if revents.intersects(PollFlags::ERR | PollFlags::HUP) => false,
                    Ok(_) => true,
                    Err(wayland_client::backend::WaylandError::Io(err))
                        if err.kind() == io::ErrorKind::WouldBlock =>
                    {
                        true
                    }
                    Err(_) => false,
                }
            } else {
                drop(guard);
                !revents.intersects(PollFlags::ERR | PollFlags::HUP)
            }
        }
        Err(rustix::io::Errno::INTR) => {
            drop(guard);
            true
        }
        Err(_) => false,
    }
}

fn apply_selection(
    state: &mut BridgeState,
    handle: &QueueHandle<BridgeState>,
    connection: &Connection,
    command: SetClipboardCommand,
    send_workers: &Arc<AtomicUsize>,
) {
    let (Some(manager), Some(device)) = (&state.manager, &state.device) else {
        return;
    };
    let data = SourceData {
        bytes: Arc::from(command.bytes),
        send_workers: Arc::clone(send_workers),
    };
    let source = manager.create_data_source(handle, data);
    if command.mime_type == MIME_TEXT_UTF8 {
        for mime in TEXT_MIMES {
            source.offer(mime.to_owned());
        }
    } else {
        source.offer(command.mime_type);
    }
    device.set_selection(Some(&source));
    if let Some(previous) = state.own_source.replace(source) {
        previous.destroy();
    }
    let _ = connection.flush();
}

fn dispatch_offer(
    state: &BridgeState,
    offer: &ExtDataControlOfferV1,
    connection: &Connection,
    offer_tx: &Sender<LocalClipboardOffer>,
    ctx: &LoopContext,
) {
    let Some((mimes, chosen, has_secret_mime, slot)) = select_readable_offer(state, offer, ctx)
    else {
        offer.destroy();
        let _ = connection.flush();
        return;
    };
    let hint_pipe = has_secret_mime
        .then(|| start_offer_pipe(offer, SECRET_HINT_MIME))
        .flatten();
    let data_pipe = start_offer_pipe(offer, chosen);
    offer.destroy();
    let _ = connection.flush();
    if let Some(data_pipe) = data_pipe {
        spawn_offer_reader(
            hint_pipe,
            data_pipe,
            mimes,
            chosen.to_owned(),
            ctx.max_bytes.load(Ordering::Relaxed),
            offer_tx.clone(),
            slot,
        );
    }
}

fn select_readable_offer(
    state: &BridgeState,
    offer: &ExtDataControlOfferV1,
    ctx: &LoopContext,
) -> Option<(Vec<String>, &'static str, bool, SlotGuard)> {
    if state.own_source.is_some() || !ctx.active.load(Ordering::Relaxed) {
        return None;
    }
    let mimes = offer
        .data::<OfferMimes>()
        .map(|data| data.lock().unwrap_or_else(PoisonError::into_inner).clone())
        .unwrap_or_default();
    if has_inline_secret_mime(&mimes) {
        return None;
    }
    let chosen = choose_offer_mime(&mimes, ctx.images_enabled.load(Ordering::Relaxed))?;
    if !try_acquire_slot(&ctx.read_workers, MAX_READ_WORKERS) {
        return None;
    }
    let has_secret_mime = mimes.iter().any(|mime| {
        let base = mime.split(';').next().unwrap_or(mime).trim();
        base.eq_ignore_ascii_case(SECRET_HINT_MIME)
    });
    Some((
        mimes,
        chosen,
        has_secret_mime,
        SlotGuard(Arc::clone(&ctx.read_workers)),
    ))
}

fn spawn_offer_reader(
    hint_pipe: Option<OwnedFd>,
    data_pipe: OwnedFd,
    mimes: Vec<String>,
    chosen_mime: String,
    max_bytes: usize,
    offer_tx: Sender<LocalClipboardOffer>,
    slot: SlotGuard,
) {
    let _ = thread::Builder::new()
        .name("connect-clip-read".to_owned())
        .spawn(move || {
            let _slot = slot;
            let secret_hint = hint_pipe
                .and_then(|fd| read_fd_bounded_timeout(fd, SECRET_HINT_MAX_BYTES, PIPE_IO_TIMEOUT));
            if is_secret_offer(&mimes, secret_hint.as_deref()) {
                return;
            }
            if let Some(bytes) = read_fd_bounded_timeout(data_pipe, max_bytes, PIPE_IO_TIMEOUT)
                && !bytes.is_empty()
            {
                let _ = offer_tx.try_send(LocalClipboardOffer {
                    offered_mimes: mimes,
                    secret_hint,
                    mime_type: chosen_mime,
                    bytes,
                });
            }
        });
}

fn start_offer_pipe(offer: &ExtDataControlOfferV1, mime: &str) -> Option<OwnedFd> {
    let (read_end, write_end) = std::io::pipe().ok()?;
    offer.receive(mime.to_owned(), write_end.as_fd());
    drop(write_end);
    Some(OwnedFd::from(read_end))
}

fn choose_offer_mime(mimes: &[String], images_enabled: bool) -> Option<&'static str> {
    for candidate in TEXT_MIMES {
        if mimes.iter().any(|offered| offered == candidate) {
            return Some(candidate);
        }
    }
    if images_enabled && mimes.iter().any(|offered| offered == MIME_PNG) {
        return Some(MIME_PNG);
    }
    None
}

/// Reads up to `limit` bytes from a non-blocking pipe FD within `timeout`.
pub(crate) fn read_fd_bounded_timeout(
    fd: OwnedFd,
    limit: usize,
    timeout: Duration,
) -> Option<Vec<u8>> {
    set_nonblocking(&fd).ok()?;
    let deadline = Instant::now() + timeout;
    let mut file = File::from(fd);
    let mut out = Vec::new();
    let mut chunk = [0_u8; 8192];
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return None;
        }
        let mut pollfd = [PollFd::new(&file, PollFlags::IN)];
        let ts = Timespec {
            tv_sec: remaining.as_secs().cast_signed(),
            tv_nsec: i64::from(remaining.subsec_nanos()),
        };
        match poll(&mut pollfd, Some(&ts)) {
            Ok(0) => return None,
            Ok(_) => {}
            Err(rustix::io::Errno::INTR) => continue,
            Err(_) => return None,
        }
        match file.read(&mut chunk) {
            Ok(0) => return Some(out),
            Ok(n) => {
                if out.len().saturating_add(n) > limit {
                    return None;
                }
                out.extend_from_slice(&chunk[..n]);
            }
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
            Err(_) => return None,
        }
    }
}

/// Writes `data` to a non-blocking pipe FD within `timeout`, returning `false`
/// if the reader stalls or closes early.
pub(crate) fn write_fd_timeout(fd: OwnedFd, data: &[u8], timeout: Duration) -> bool {
    if set_nonblocking(&fd).is_err() {
        return false;
    }
    let deadline = Instant::now() + timeout;
    let mut file = File::from(fd);
    let mut written = 0_usize;
    while written < data.len() {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return false;
        }
        let mut pollfd = [PollFd::new(&file, PollFlags::OUT)];
        let ts = Timespec {
            tv_sec: remaining.as_secs().cast_signed(),
            tv_nsec: i64::from(remaining.subsec_nanos()),
        };
        match poll(&mut pollfd, Some(&ts)) {
            Ok(0) => return false,
            Ok(_) => {}
            Err(rustix::io::Errno::INTR) => continue,
            Err(_) => return false,
        }
        match file.write(&data[written..]) {
            Ok(0) => return false,
            Ok(n) => written += n,
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
            Err(_) => return false,
        }
    }
    true
}

fn set_nonblocking(fd: &OwnedFd) -> io::Result<()> {
    let flags = rustix::fs::fcntl_getfl(fd)?;
    rustix::fs::fcntl_setfl(fd, flags | OFlags::NONBLOCK)?;
    Ok(())
}

fn signal_eventfd(fd: &OwnedFd) {
    let _ = rustix::io::write(fd, &1_u64.to_ne_bytes());
}

fn drain_eventfd(fd: &OwnedFd) {
    let mut buf = [0_u8; 8];
    let _ = rustix::io::read(fd, &mut buf);
}

fn try_acquire_slot(counter: &AtomicUsize, limit: usize) -> bool {
    loop {
        let current = counter.load(Ordering::Acquire);
        if current >= limit {
            return false;
        }
        if counter
            .compare_exchange_weak(current, current + 1, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
        {
            return true;
        }
    }
}

struct SlotGuard(Arc<AtomicUsize>);

impl Drop for SlotGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

impl Dispatch<WlRegistry, GlobalListContents> for BridgeState {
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

impl Dispatch<WlSeat, ()> for BridgeState {
    fn event(
        _: &mut Self,
        _: &WlSeat,
        _: wl_seat::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ExtDataControlManagerV1, ()> for BridgeState {
    fn event(
        _: &mut Self,
        _: &ExtDataControlManagerV1,
        _: <ExtDataControlManagerV1 as wayland_client::Proxy>::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ExtDataControlDeviceV1, ()> for BridgeState {
    fn event(
        state: &mut Self,
        device: &ExtDataControlDeviceV1,
        event: ext_data_control_device_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            ext_data_control_device_v1::Event::Selection { id } => {
                if let Some(previous) = std::mem::replace(&mut state.pending_offer, id) {
                    previous.destroy();
                }
            }
            ext_data_control_device_v1::Event::PrimarySelection { id: Some(offer) } => {
                offer.destroy();
            }
            ext_data_control_device_v1::Event::Finished => device.destroy(),
            _ => {}
        }
    }

    wayland_client::event_created_child!(BridgeState, ExtDataControlDeviceV1, [
        ext_data_control_device_v1::EVT_DATA_OFFER_OPCODE => (ExtDataControlOfferV1, OfferMimes::default()),
    ]);
}

impl Dispatch<ExtDataControlOfferV1, OfferMimes> for BridgeState {
    fn event(
        _: &mut Self,
        _: &ExtDataControlOfferV1,
        event: ext_data_control_offer_v1::Event,
        mimes: &OfferMimes,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let ext_data_control_offer_v1::Event::Offer { mime_type } = event {
            mimes
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(mime_type);
        }
    }
}

impl Dispatch<ExtDataControlSourceV1, SourceData> for BridgeState {
    fn event(
        state: &mut Self,
        source: &ExtDataControlSourceV1,
        event: ext_data_control_source_v1::Event,
        data: &SourceData,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            ext_data_control_source_v1::Event::Send { fd, .. } => {
                if !try_acquire_slot(&data.send_workers, MAX_SEND_WORKERS) {
                    return;
                }
                let slot = SlotGuard(Arc::clone(&data.send_workers));
                let bytes = Arc::clone(&data.bytes);
                let _ = thread::Builder::new()
                    .name("connect-clip-send".to_owned())
                    .spawn(move || {
                        let _slot = slot;
                        let _ = write_fd_timeout(fd, &bytes, PIPE_IO_TIMEOUT);
                    });
            }
            ext_data_control_source_v1::Event::Cancelled => {
                if state
                    .own_source
                    .as_ref()
                    .is_some_and(|active| active == source)
                {
                    state.own_source = None;
                }
                source.destroy();
            }
            _ => {}
        }
    }
}
