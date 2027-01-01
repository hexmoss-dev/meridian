use std::{
    io,
    net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4},
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant},
};

use async_channel::Receiver;
use async_io::{Async, Timer};
use futures_util::{
    future::{Either, select},
    pin_mut,
};

use super::{
    ServiceError, ServiceEvent, ServiceInner, ensure_session, net::existing_session_channels,
};
use crate::mdns::{
    self, LocalAnnouncement, MAX_MDNS_PACKET_BYTES, MDNS_ADDR, MDNS_PORT, RECORD_TTL_SECS,
};

/// Interval between Tailscale and idle peer availability checks.
const PEER_RECONNECT_IDLE_INTERVAL: Duration = Duration::from_secs(30);
/// Minimum interval between replies to incoming mDNS PTR queries (RFC 6762).
const MDNS_QUERY_COOLDOWN: Duration = Duration::from_secs(1);
/// Backoff after a UDP receive error to avoid busy-spinning on broken sockets.
const MDNS_ERROR_BACKOFF: Duration = Duration::from_millis(100);
/// Initial per-peer reconnect backoff after disconnect or failed dial.
const INITIAL_RECONNECT_BACKOFF: Duration = Duration::from_secs(2);
/// Upper bound on exponential per-peer reconnect backoff.
const MAX_RECONNECT_BACKOFF: Duration = Duration::from_secs(60);
/// Tie-breaker stagger applied to the lexicographically smaller device ID on
/// background auto-dials so simultaneous boot/discovery does not cross-close.
const PEER_STAGGER_DELAY: Duration = Duration::from_millis(250);
/// Caps simultaneous background auto-dial tasks so dead peers stay bounded.
const MAX_CONCURRENT_AUTO_DIALS: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct PeerBackoff {
    pub(super) next_attempt_at: Instant,
    pub(super) delay: Duration,
}

impl PeerBackoff {
    pub(super) fn initial(now: Instant) -> Self {
        Self {
            next_attempt_at: now + INITIAL_RECONNECT_BACKOFF,
            delay: INITIAL_RECONNECT_BACKOFF,
        }
    }

    pub(super) fn advance(previous: Option<Self>, now: Instant) -> Self {
        let delay = previous.map_or(INITIAL_RECONNECT_BACKOFF, |prev| {
            prev.delay
                .saturating_mul(2)
                .min(MAX_RECONNECT_BACKOFF)
                .max(INITIAL_RECONNECT_BACKOFF)
        });
        Self {
            next_attempt_at: now + delay,
            delay,
        }
    }
}

enum LoopEvent {
    Packet(io::Result<(usize, SocketAddr)>),
    Tick,
    Refresh,
    Stop,
}

struct MdnsRunner {
    inner: Arc<Mutex<ServiceInner>>,
    socket: Async<std::net::UdpSocket>,
    dest: SocketAddr,
    query: Vec<u8>,
    next_announce: Instant,
    next_query: Instant,
    last_query_reply: Option<Instant>,
    last_announcement: Option<LocalAnnouncement>,
}

pub(super) async fn run_mdns_loop(
    inner: Arc<Mutex<ServiceInner>>,
    stop: Receiver<()>,
    refresh: Receiver<()>,
) {
    let socket = match mdns::bind_multicast_socket() {
        Ok(socket) => socket,
        Err(error) => {
            tracing::warn!("mDNS LAN discovery unavailable: {error}");
            return;
        }
    };
    let now = Instant::now();
    let mut runner = MdnsRunner {
        inner,
        socket,
        dest: SocketAddr::V4(SocketAddrV4::new(MDNS_ADDR, MDNS_PORT)),
        query: mdns::build_query_packet(),
        next_announce: now + Duration::from_secs(60),
        next_query: now + Duration::from_secs(5),
        last_query_reply: None,
        last_announcement: None,
    };
    runner.announce_and_cache().await;
    let _ = runner.socket.send_to(&runner.query, runner.dest).await;

    let mut buf = vec![0_u8; MAX_MDNS_PACKET_BYTES];
    loop {
        let wait = runner.next_wait();
        let event = next_mdns_event(&runner.socket, &mut buf, wait, &refresh, &stop).await;
        if !runner.handle_event(event, &buf).await {
            break;
        }
    }
}

impl MdnsRunner {
    fn next_wait(&self) -> Duration {
        self.next_announce
            .min(self.next_query)
            .saturating_duration_since(Instant::now())
            .max(Duration::from_millis(200))
    }

    async fn handle_event(&mut self, event: LoopEvent, buf: &[u8]) -> bool {
        match event {
            LoopEvent::Packet(Ok((len, src))) => self.handle_packet(&buf[..len], src).await,
            LoopEvent::Packet(Err(error)) => {
                tracing::debug!("mDNS recv_from failed: {error}");
                Timer::after(MDNS_ERROR_BACKOFF).await;
            }
            LoopEvent::Refresh => {
                self.announce_and_cache().await;
                let _ = self.socket.send_to(&self.query, self.dest).await;
            }
            LoopEvent::Tick => self.handle_tick().await,
            LoopEvent::Stop => {
                if let Some(announced) = self.last_announcement.as_ref() {
                    let goodbye = mdns::build_announcement_packet(announced, 0);
                    let _ = self.socket.send_to(&goodbye, self.dest).await;
                }
                return false;
            }
        }
        true
    }

    async fn handle_packet(&mut self, packet: &[u8], src: SocketAddr) {
        let now = Instant::now();
        if mdns::is_query_for_us(packet) {
            if self
                .last_query_reply
                .is_none_or(|last| now.duration_since(last) >= MDNS_QUERY_COOLDOWN)
            {
                self.last_query_reply = Some(now);
                self.announce_and_cache().await;
            }
            return;
        }
        apply_mdns_response(&self.inner, packet, ipv4_source(src), now);
    }

    async fn handle_tick(&mut self) {
        let now = Instant::now();
        {
            let mut guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
            if guard.discovery.prune_expired(now) {
                guard.emit(&ServiceEvent::DiscoveryChanged);
            }
        }
        if now >= self.next_announce {
            self.announce_and_cache().await;
            self.next_announce = now + Duration::from_secs(60);
        }
        if now >= self.next_query {
            let _ = self.socket.send_to(&self.query, self.dest).await;
            self.next_query = now + Duration::from_secs(30);
        }
    }

    async fn announce_and_cache(&mut self) {
        let announcement = {
            let guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
            let addresses: Vec<Ipv4Addr> = meridian_desktop::system::local_ipv4_addresses()
                .unwrap_or_default()
                .into_iter()
                .map(|(_, ip)| ip)
                .collect();
            if addresses.is_empty() || guard.listen_port == 0 {
                return;
            }
            LocalAnnouncement {
                device_id: guard.identity.device_id().to_owned(),
                device_name: guard.effective_name(),
                device_kind: guard.device_kind,
                port: guard.listen_port,
                addresses,
            }
        };
        let packet = mdns::build_announcement_packet(&announcement, RECORD_TTL_SECS);
        let _ = self.socket.send_to(&packet, self.dest).await;
        self.last_announcement = Some(announcement);
    }
}

fn ipv4_source(src: SocketAddr) -> Option<Ipv4Addr> {
    match src.ip() {
        IpAddr::V4(v4) => Some(v4),
        IpAddr::V6(v6) => v6.to_ipv4_mapped(),
    }
}

fn apply_mdns_response(
    inner: &Arc<Mutex<ServiceInner>>,
    packet: &[u8],
    source_ip: Option<Ipv4Addr>,
    now: Instant,
) {
    let mut guard = inner.lock().unwrap_or_else(PoisonError::into_inner);
    let local_id = guard.identity.device_id().to_owned();
    let result = {
        let ServiceInner {
            discovery,
            paired_cache,
            ..
        } = &mut *guard;
        discovery.apply_packet_from_with_protected(&local_id, packet, source_ip, now, |id| {
            paired_cache.contains_key(id)
        })
    };
    if result.changed {
        guard.emit(&ServiceEvent::DiscoveryChanged);
    }
    let mut should_wake = false;
    for peer_id in result.seen_peers {
        if !guard.paired_cache.contains_key(&peer_id) || guard.sessions.contains_key(&peer_id) {
            continue;
        }
        if result.changed_peers.contains(&peer_id) {
            guard.reconnect_backoff.remove(&peer_id);
            should_wake = true;
        } else if guard
            .reconnect_backoff
            .get(&peer_id)
            .is_none_or(|backoff| backoff.next_attempt_at <= now)
        {
            should_wake = true;
        }
    }
    if should_wake {
        guard.wake_reconnect();
    }
}

async fn next_mdns_event(
    socket: &Async<std::net::UdpSocket>,
    buf: &mut [u8],
    wait: Duration,
    refresh: &Receiver<()>,
    stop: &Receiver<()>,
) -> LoopEvent {
    let recv_fut = socket.recv_from(buf);
    let tick_fut = Timer::after(wait);
    let refresh_fut = refresh.recv();
    let stop_fut = stop.recv();
    pin_mut!(recv_fut, tick_fut, refresh_fut, stop_fut);
    match select(select(recv_fut, tick_fut), select(refresh_fut, stop_fut)).await {
        Either::Left((Either::Left((pkt, _)), _)) => LoopEvent::Packet(pkt),
        Either::Left((Either::Right(_), _)) => LoopEvent::Tick,
        Either::Right((Either::Left(_), _)) => LoopEvent::Refresh,
        Either::Right((Either::Right(_), _)) => LoopEvent::Stop,
    }
}

struct AutoDialGuard {
    inner: Arc<Mutex<ServiceInner>>,
    device_id: String,
    token: u64,
}

impl Drop for AutoDialGuard {
    fn drop(&mut self) {
        let mut guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        if guard.auto_dialing.get(&self.device_id) == Some(&self.token) {
            guard.auto_dialing.remove(&self.device_id);
            guard.wake_reconnect();
        }
    }
}

pub(super) async fn run_peer_reconnect_loop(
    inner: Arc<Mutex<ServiceInner>>,
    stop: Receiver<()>,
    wake: Receiver<()>,
    enable_tailscale_probe: bool,
) {
    loop {
        let now = Instant::now();
        let tailscale_running = if enable_tailscale_probe && has_due_tailscale_peer(&inner, now) {
            meridian_tailscale::read()
                .await
                .is_some_and(|tailnet| tailnet.running())
        } else {
            false
        };
        let (batch, earliest_next) =
            reserve_reconnect_batch(&inner, Instant::now(), tailscale_running);
        for (device_id, token, stagger) in batch {
            spawn_auto_dial_peer(Arc::clone(&inner), device_id, token, stagger, stop.clone());
        }
        let wait = earliest_next.map_or(PEER_RECONNECT_IDLE_INTERVAL, |at| {
            at.saturating_duration_since(Instant::now())
                .clamp(Duration::from_millis(100), PEER_RECONNECT_IDLE_INTERVAL)
        });
        if !wait_for_reconnect_tick(wait, &wake, &stop).await {
            break;
        }
    }
}

fn has_due_tailscale_peer(inner: &Arc<Mutex<ServiceInner>>, now: Instant) -> bool {
    let guard = inner.lock().unwrap_or_else(PoisonError::into_inner);
    guard.paired_cache.values().any(|device| {
        !device.tailscale_addresses.is_empty()
            && !guard.sessions.contains_key(&device.id)
            && !guard.auto_dialing.contains_key(&device.id)
            && guard
                .reconnect_backoff
                .get(&device.id)
                .is_none_or(|backoff| backoff.next_attempt_at <= now)
    })
}

fn reserve_reconnect_batch(
    inner: &Arc<Mutex<ServiceInner>>,
    now: Instant,
    tailscale_running: bool,
) -> (Vec<(String, u64, bool)>, Option<Instant>) {
    let mut guard = inner.lock().unwrap_or_else(PoisonError::into_inner);
    if !guard.config.enabled {
        return (Vec::new(), None);
    }
    let available_slots = MAX_CONCURRENT_AUTO_DIALS.saturating_sub(guard.auto_dialing.len());
    let local_id = guard.identity.device_id().to_owned();
    let mut due = Vec::new();
    let mut earliest_next: Option<Instant> = None;

    for device in guard.paired_cache.values() {
        if guard.sessions.contains_key(&device.id)
            || guard.in_flight_dials.contains_key(&device.id)
            || guard.auto_dialing.contains_key(&device.id)
        {
            continue;
        }
        let has_target = guard.discovery.get(&device.id, now).is_some()
            || !device.lan_addresses.is_empty()
            || (tailscale_running && !device.tailscale_addresses.is_empty());
        if !has_target {
            continue;
        }
        if let Some(backoff) = guard.reconnect_backoff.get(&device.id)
            && backoff.next_attempt_at > now
        {
            earliest_next = Some(earliest_next.map_or(backoff.next_attempt_at, |cur| {
                cur.min(backoff.next_attempt_at)
            }));
            continue;
        }
        due.push(device.id.clone());
    }
    due.sort();
    due.truncate(available_slots);
    let mut reserved = Vec::with_capacity(due.len());
    for device_id in due {
        let token = guard.allocate_dial_token();
        guard.auto_dialing.insert(device_id.clone(), token);
        let stagger = local_id < device_id;
        reserved.push((device_id, token, stagger));
    }
    (reserved, earliest_next)
}

fn spawn_auto_dial_peer(
    inner: Arc<Mutex<ServiceInner>>,
    device_id: String,
    token: u64,
    stagger: bool,
    stop: Receiver<()>,
) {
    let guard = AutoDialGuard {
        inner: Arc::clone(&inner),
        device_id: device_id.clone(),
        token,
    };
    meridian_loop::spawn(async move {
        let _guard = guard;
        if stagger {
            let wait = Timer::after(PEER_STAGGER_DELAY);
            let stop_fut = stop.recv();
            pin_mut!(wait, stop_fut);
            if matches!(select(wait, stop_fut).await, Either::Right(_)) {
                return;
            }
            if existing_session_channels(&inner, &device_id).is_some() {
                return;
            }
        }
        match ensure_session(&inner, &device_id).await {
            Ok(_) | Err(ServiceError::Disabled | ServiceError::NotPaired(_)) => {}
            Err(_) => {
                let mut state = inner.lock().unwrap_or_else(PoisonError::into_inner);
                if state.config.enabled
                    && state.paired_cache.contains_key(&device_id)
                    && !state.sessions.contains_key(&device_id)
                {
                    let prev = state.reconnect_backoff.get(&device_id).copied();
                    state
                        .reconnect_backoff
                        .insert(device_id, PeerBackoff::advance(prev, Instant::now()));
                }
            }
        }
    });
}

async fn wait_for_reconnect_tick(wait: Duration, wake: &Receiver<()>, stop: &Receiver<()>) -> bool {
    let timer = Timer::after(wait);
    let wake_fut = wake.recv();
    let stop_fut = stop.recv();
    pin_mut!(timer, wake_fut, stop_fut);
    !matches!(
        select(stop_fut, select(timer, wake_fut)).await,
        Either::Left(_)
    )
}

#[cfg(test)]
mod tests;
