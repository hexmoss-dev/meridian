use std::{
    collections::HashMap,
    io,
    net::{
        IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, SocketAddrV4, SocketAddrV6, TcpListener, TcpStream,
        ToSocketAddrs,
    },
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant},
};

use async_channel::{Receiver, Sender};
use async_io::{Async, Timer};
use futures_util::{
    AsyncReadExt,
    future::{Either, select},
    pin_mut,
};
use meridian_paired::{is_tailscale_address, parse_device_id};
use rustix::net::{
    AddressFamily, SocketAddrAny, SocketFlags, SocketType, bind, listen, socket_with,
    sockopt::{set_ipv6_v6only, set_socket_reuseaddr},
};

use super::{
    MAX_ACTIVE_SESSIONS, ServiceError, ServiceInner,
    discovery::{run_mdns_loop, run_peer_reconnect_loop},
    pairing::{handle_incoming_pair_request, handle_incoming_pairing},
    session::{SessionChannels, spawn_session},
};
use crate::crypto::{
    self, DEFAULT_PORT, HANDSHAKE_TIMEOUT, MODE_PAIR, MODE_PAIR_REQUEST, MODE_SESSION,
};

/// Maximum simultaneous unauthenticated inbound handshakes from LAN/non-Tailscale peers.
const MAX_PENDING_HANDSHAKES: usize = 16;
// Dedicated inbound handshake pool for Tailscale peers so LAN floods cannot
// starve authenticated reconnections over the tailnet.
const MAX_PENDING_TAILSCALE_HANDSHAKES: usize = 8;
// Caps concurrent unauthenticated MODE_PAIR and MODE_PAIR_REQUEST handshakes
// so pairing traffic cannot exhaust MODE_SESSION capacity.
const MAX_PENDING_PAIR_HANDSHAKES: usize = 4;
// Maximum simultaneous inbound handshakes per IPv4 host or IPv6 /64 prefix.
const MAX_PENDING_HANDSHAKES_PER_BUCKET: usize = 4;
/// Upper bound for reading the 1-byte connection mode preamble.
const MODE_BYTE_TIMEOUT: Duration = Duration::from_secs(3);
/// Outbound TCP dial timeout.
const DIAL_TIMEOUT: Duration = Duration::from_secs(5);
/// TCP listen backlog for inbound connections.
const LISTEN_BACKLOG: i32 = 128;

fn bind_tcp_listener(bind_addr: SocketAddr) -> io::Result<TcpListener> {
    let SocketAddr::V6(v6) = bind_addr else {
        let listener = TcpListener::bind(bind_addr)?;
        listener.set_nonblocking(true)?;
        return Ok(listener);
    };
    match bind_v6_listener(v6) {
        Ok(listener) => Ok(listener),
        Err(error) if v6.ip().is_unspecified() => {
            tracing::debug!("dual-stack IPv6 bind failed ({error}); falling back to IPv4");
            let fallback = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, v6.port()));
            let listener = TcpListener::bind(fallback)?;
            listener.set_nonblocking(true)?;
            Ok(listener)
        }
        Err(error) => Err(error),
    }
}

fn bind_v6_listener(v6: SocketAddrV6) -> io::Result<TcpListener> {
    let fd = socket_with(
        AddressFamily::INET6,
        SocketType::STREAM,
        SocketFlags::NONBLOCK | SocketFlags::CLOEXEC,
        None,
    )?;
    set_socket_reuseaddr(&fd, true)?;
    if v6.ip().is_unspecified() {
        set_ipv6_v6only(&fd, false)?;
    }
    bind(&fd, &SocketAddrAny::from(SocketAddr::V6(v6)))?;
    listen(&fd, LISTEN_BACKLOG)?;
    Ok(TcpListener::from(fd))
}

pub(super) fn start_network_tasks(inner: &Arc<Mutex<ServiceInner>>) -> Result<(), ServiceError> {
    let (bind_addr, enable_mdns, enable_ts) = {
        let guard = inner.lock().unwrap_or_else(PoisonError::into_inner);
        (
            guard.bind_addr,
            guard.enable_mdns,
            guard.enable_tailscale_probe,
        )
    };

    let std_listener = bind_tcp_listener(bind_addr)?;
    let actual_port = std_listener.local_addr()?.port();
    let listener = Async::new(std_listener)?;

    let (listener_stop, listener_stop_rx) = async_channel::bounded::<()>(1);
    let (mdns_stop, mdns_stop_rx) = async_channel::bounded::<()>(1);
    let (mdns_refresh, mdns_refresh_rx) = async_channel::bounded::<()>(4);
    let (reconnect_stop, reconnect_stop_rx) = async_channel::bounded::<()>(1);
    let (reconnect_wake, reconnect_wake_rx) = async_channel::bounded::<()>(1);

    {
        let mut guard = inner.lock().unwrap_or_else(PoisonError::into_inner);
        guard.stop_network_tasks();
        guard.listen_port = actual_port;
        guard.listener_stop = Some(listener_stop);
        guard.reconnect_stop = Some(reconnect_stop);
        guard.reconnect_wake = Some(reconnect_wake);
        if enable_mdns {
            guard.mdns_stop = Some(mdns_stop);
            guard.mdns_refresh = Some(mdns_refresh);
        }
    }

    let accept_inner = Arc::clone(inner);
    meridian_loop::spawn(async move {
        run_accept_loop(accept_inner, listener, listener_stop_rx).await;
    });
    if enable_mdns {
        let mdns_inner = Arc::clone(inner);
        meridian_loop::spawn(async move {
            run_mdns_loop(mdns_inner, mdns_stop_rx, mdns_refresh_rx).await;
        });
    }
    let reconnect_inner = Arc::clone(inner);
    meridian_loop::spawn(async move {
        run_peer_reconnect_loop(
            reconnect_inner,
            reconnect_stop_rx,
            reconnect_wake_rx,
            enable_ts,
        )
        .await;
    });
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum PeerBucket {
    V4(Ipv4Addr),
    V6Loopback,
    V6Prefix([u8; 8]),
}

impl PeerBucket {
    pub(super) fn from_ip(ip: IpAddr) -> Self {
        match ip {
            IpAddr::V4(v4) => Self::V4(v4),
            IpAddr::V6(v6) => {
                if let Some(v4) = v6.to_ipv4_mapped() {
                    Self::V4(v4)
                } else if v6.is_loopback() {
                    Self::V6Loopback
                } else {
                    let octets = v6.octets();
                    Self::V6Prefix([
                        octets[0], octets[1], octets[2], octets[3], octets[4], octets[5],
                        octets[6], octets[7],
                    ])
                }
            }
        }
    }

    pub(super) fn is_tailscale(self) -> bool {
        match self {
            Self::V4(v4) => is_tailscale_address(&v4.to_string()),
            Self::V6Loopback => false,
            Self::V6Prefix(prefix) => {
                let mut octets = [0_u8; 16];
                octets[..8].copy_from_slice(&prefix);
                is_tailscale_address(&Ipv6Addr::from(octets).to_string())
            }
        }
    }
}

#[derive(Default)]
struct PendingHandshakeCounts {
    total: usize,
    tailscale_total: usize,
    pairing_total: usize,
    per_bucket: HashMap<PeerBucket, usize>,
}

#[derive(Clone, Default)]
pub(super) struct PendingHandshakes {
    counts: Arc<Mutex<PendingHandshakeCounts>>,
}

pub(super) struct PendingHandshakeGuard {
    counts: Arc<Mutex<PendingHandshakeCounts>>,
    bucket: PeerBucket,
    tailscale: bool,
    pairing: bool,
}

impl PendingHandshakeGuard {
    pub(super) fn enter_pairing(&mut self) -> bool {
        if self.pairing {
            return true;
        }
        let mut counts = self.counts.lock().unwrap_or_else(PoisonError::into_inner);
        if counts.pairing_total >= MAX_PENDING_PAIR_HANDSHAKES {
            return false;
        }
        counts.pairing_total += 1;
        self.pairing = true;
        true
    }
}

impl Drop for PendingHandshakeGuard {
    fn drop(&mut self) {
        let mut counts = self.counts.lock().unwrap_or_else(PoisonError::into_inner);
        if self.tailscale {
            counts.tailscale_total = counts.tailscale_total.saturating_sub(1);
        } else {
            counts.total = counts.total.saturating_sub(1);
        }
        if self.pairing {
            counts.pairing_total = counts.pairing_total.saturating_sub(1);
        }
        if let Some(entry) = counts.per_bucket.get_mut(&self.bucket) {
            *entry = entry.saturating_sub(1);
            if *entry == 0 {
                counts.per_bucket.remove(&self.bucket);
            }
        }
    }
}

impl PendingHandshakes {
    pub(super) fn try_acquire(&self, ip: IpAddr) -> Option<PendingHandshakeGuard> {
        let bucket = PeerBucket::from_ip(ip);
        let tailscale = bucket.is_tailscale();
        let mut counts = self.counts.lock().unwrap_or_else(PoisonError::into_inner);
        let per_bucket = counts.per_bucket.get(&bucket).copied().unwrap_or(0);
        let pool_full = if tailscale {
            counts.tailscale_total >= MAX_PENDING_TAILSCALE_HANDSHAKES
        } else {
            counts.total >= MAX_PENDING_HANDSHAKES
        };
        if pool_full || per_bucket >= MAX_PENDING_HANDSHAKES_PER_BUCKET {
            return None;
        }
        if tailscale {
            counts.tailscale_total += 1;
        } else {
            counts.total += 1;
        }
        counts.per_bucket.insert(bucket, per_bucket + 1);
        Some(PendingHandshakeGuard {
            counts: Arc::clone(&self.counts),
            bucket,
            tailscale,
            pairing: false,
        })
    }
}

async fn run_accept_loop(
    inner: Arc<Mutex<ServiceInner>>,
    listener: Async<TcpListener>,
    stop: Receiver<()>,
) {
    let pending = inner
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .pending_handshakes
        .clone();
    loop {
        let accept_fut = listener.accept();
        let stop_fut = stop.recv();
        pin_mut!(accept_fut, stop_fut);
        match select(accept_fut, stop_fut).await {
            Either::Left((Ok((stream, raw_addr)), _)) => {
                let peer_addr = normalize_peer_addr(raw_addr);
                let Some(slot) = pending.try_acquire(peer_addr.ip()) else {
                    tracing::debug!(
                        "dropped inbound connection from {peer_addr}: handshake cap reached"
                    );
                    continue;
                };
                let conn_inner = Arc::clone(&inner);
                meridian_loop::spawn(async move {
                    handle_incoming_connection(conn_inner, stream, peer_addr, slot).await;
                });
            }
            Either::Left((Err(error), _)) => {
                tracing::warn!("accept failed: {error}");
                Timer::after(Duration::from_millis(100)).await;
            }
            Either::Right(_) => break,
        }
    }
}

fn normalize_peer_addr(addr: SocketAddr) -> SocketAddr {
    if let IpAddr::V6(v6) = addr.ip()
        && let Some(v4) = v6.to_ipv4_mapped()
    {
        return SocketAddr::new(IpAddr::V4(v4), addr.port());
    }
    addr
}

async fn handle_incoming_connection(
    inner: Arc<Mutex<ServiceInner>>,
    stream: Async<TcpStream>,
    peer_addr: SocketAddr,
    slot: PendingHandshakeGuard,
) {
    let handshake = run_incoming_handshake(inner, stream, peer_addr, slot);
    let overall = Timer::after(HANDSHAKE_TIMEOUT);
    pin_mut!(handshake, overall);
    if matches!(select(handshake, overall).await, Either::Right(_)) {
        tracing::debug!("dropped inbound connection from {peer_addr}: handshake timeout");
    }
}

async fn run_incoming_handshake(
    inner: Arc<Mutex<ServiceInner>>,
    mut stream: Async<TcpStream>,
    peer_addr: SocketAddr,
    mut slot: PendingHandshakeGuard,
) {
    let mut mode = [0_u8; 1];
    let read_mode = async { stream.read_exact(&mut mode).await };
    let mode_timeout = Timer::after(MODE_BYTE_TIMEOUT);
    pin_mut!(read_mode, mode_timeout);
    if !matches!(
        select(read_mode, mode_timeout).await,
        Either::Left((Ok(()), _))
    ) {
        return;
    }
    match mode[0] {
        MODE_SESSION => handle_incoming_session(inner, stream, peer_addr).await,
        MODE_PAIR if slot.enter_pairing() => {
            handle_incoming_pairing(inner, stream, peer_addr).await;
        }
        MODE_PAIR_REQUEST if slot.enter_pairing() => {
            handle_incoming_pair_request(inner, stream, peer_addr).await;
        }
        _ => {}
    }
}

async fn handle_incoming_session(
    inner: Arc<Mutex<ServiceInner>>,
    stream: Async<TcpStream>,
    peer_addr: SocketAddr,
) {
    let (identity, allowed) = {
        let guard = inner.lock().unwrap_or_else(PoisonError::into_inner);
        (
            guard.identity.clone(),
            guard.config.enabled && guard.sessions.len() < MAX_ACTIVE_SESSIONS,
        )
    };
    if !allowed {
        return;
    }
    let lookup_inner = Arc::clone(&inner);
    let result = crypto::accept_authenticated(stream, &identity, move |key| {
        let guard = lookup_inner.lock().unwrap_or_else(PoisonError::into_inner);
        guard
            .config
            .enabled
            .then(|| guard.paired_by_key(key))
            .flatten()
    })
    .await;
    match result {
        Ok((encrypted, device)) => {
            let _ = spawn_session(inner, &device, peer_addr, encrypted);
        }
        Err(error) => {
            tracing::debug!("rejected session from {peer_addr}: {error}");
        }
    }
}

pub(super) struct InFlightDial {
    pub(super) token: u64,
    _done_tx: Sender<()>,
    done_rx: Receiver<()>,
}

pub(super) struct DialGuard {
    inner: Arc<Mutex<ServiceInner>>,
    device_id: String,
    token: u64,
}

impl Drop for DialGuard {
    fn drop(&mut self) {
        let mut guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        if guard
            .in_flight_dials
            .get(&self.device_id)
            .is_some_and(|dial| dial.token == self.token)
        {
            guard.in_flight_dials.remove(&self.device_id);
        }
    }
}

pub(super) enum DialReservation {
    Active(SessionChannels),
    Wait(Receiver<()>),
    Dial(DialGuard),
}

fn active_session_channels(guard: &ServiceInner, device_id: &str) -> Option<SessionChannels> {
    guard
        .sessions
        .get(device_id)
        .filter(|session| !session.channels.control.is_closed())
        .map(|session| session.channels.clone())
}

pub(super) fn reserve_dial(
    inner: &Arc<Mutex<ServiceInner>>,
    device_id: &str,
) -> Result<DialReservation, ServiceError> {
    let mut guard = inner.lock().unwrap_or_else(PoisonError::into_inner);
    if !guard.config.enabled {
        return Err(ServiceError::Disabled);
    }
    if !guard.paired_cache.contains_key(device_id) {
        return Err(ServiceError::NotPaired(device_id.to_owned()));
    }
    if let Some(active) = active_session_channels(&guard, device_id) {
        return Ok(DialReservation::Active(active));
    }
    if let Some(in_flight) = guard.in_flight_dials.get(device_id) {
        return Ok(DialReservation::Wait(in_flight.done_rx.clone()));
    }
    let token = guard.allocate_dial_token();
    let (done_tx, done_rx) = async_channel::bounded(1);
    guard.in_flight_dials.insert(
        device_id.to_owned(),
        InFlightDial {
            token,
            _done_tx: done_tx,
            done_rx,
        },
    );
    Ok(DialReservation::Dial(DialGuard {
        inner: Arc::clone(inner),
        device_id: device_id.to_owned(),
        token,
    }))
}

pub(super) async fn ensure_session(
    inner: &Arc<Mutex<ServiceInner>>,
    device_id: &str,
) -> Result<SessionChannels, ServiceError> {
    if parse_device_id(device_id).is_none() {
        return Err(ServiceError::InvalidArgument(
            "invalid device id".to_owned(),
        ));
    }
    let _dial_guard = match reserve_dial(inner, device_id)? {
        DialReservation::Active(channels) => return Ok(channels),
        DialReservation::Wait(rx) => {
            let _ = rx.recv().await;
            return after_in_flight_dial(inner, device_id);
        }
        DialReservation::Dial(guard) => guard,
    };
    let (identity, mut candidates, hostnames, port) = collect_peer_targets(inner, device_id)?;
    for host in hostnames {
        if let Ok(addr) = resolve_socket_addr_async(&host, port).await
            && !candidates.contains(&addr)
        {
            candidates.push(addr);
        }
    }
    dial_candidates(inner, &identity, device_id, &candidates).await
}

fn after_in_flight_dial(
    inner: &Arc<Mutex<ServiceInner>>,
    device_id: &str,
) -> Result<SessionChannels, ServiceError> {
    let guard = inner.lock().unwrap_or_else(PoisonError::into_inner);
    if !guard.config.enabled {
        return Err(ServiceError::Disabled);
    }
    if let Some(active) = active_session_channels(&guard, device_id) {
        return Ok(active);
    }
    Err(ServiceError::Unreachable(device_id.to_owned()))
}

async fn dial_candidates(
    inner: &Arc<Mutex<ServiceInner>>,
    identity: &crate::identity::Identity,
    device_id: &str,
    candidates: &[SocketAddr],
) -> Result<SessionChannels, ServiceError> {
    for &addr in candidates {
        if let Some(active) = existing_session_channels(inner, device_id) {
            return Ok(active);
        }
        let Ok(stream) = dial_tcp(addr).await else {
            continue;
        };
        let lookup_inner = Arc::clone(inner);
        let auth = crypto::connect_authenticated(stream, identity, Some(device_id), move |key| {
            let guard = lookup_inner.lock().unwrap_or_else(PoisonError::into_inner);
            guard
                .config
                .enabled
                .then(|| guard.paired_by_key(key))
                .flatten()
        })
        .await;
        match auth {
            Ok((encrypted, device)) => {
                if let Some(active) = existing_session_channels(inner, device_id) {
                    return Ok(active);
                }
                if let Some(channels) = spawn_session(Arc::clone(inner), &device, addr, encrypted) {
                    return Ok(channels);
                }
                return Err(ServiceError::Disabled);
            }
            Err(error) => {
                tracing::debug!("authenticated connect to {addr} failed: {error}");
            }
        }
    }
    Err(ServiceError::Unreachable(device_id.to_owned()))
}

pub(super) fn existing_session_channels(
    inner: &Arc<Mutex<ServiceInner>>,
    device_id: &str,
) -> Option<SessionChannels> {
    let guard = inner.lock().unwrap_or_else(PoisonError::into_inner);
    active_session_channels(&guard, device_id)
}

fn collect_peer_targets(
    inner: &Arc<Mutex<ServiceInner>>,
    device_id: &str,
) -> Result<(crate::identity::Identity, Vec<SocketAddr>, Vec<String>, u16), ServiceError> {
    let guard = inner.lock().unwrap_or_else(PoisonError::into_inner);
    if !guard.config.enabled {
        return Err(ServiceError::Disabled);
    }
    let Some(device) = guard.paired_cache.get(device_id) else {
        return Err(ServiceError::NotPaired(device_id.to_owned()));
    };
    let discovered = guard.discovery.get(device_id, Instant::now());
    let saved_port = guard
        .known_ports
        .get(device_id)
        .copied()
        .unwrap_or(DEFAULT_PORT);
    let mut direct = Vec::new();
    if let Some(found) = discovered
        && found.port > 0
    {
        for ip in found.addresses {
            let addr = SocketAddr::V4(SocketAddrV4::new(ip, found.port));
            if !direct.contains(&addr) {
                direct.push(addr);
            }
        }
    }
    let mut hostnames = Vec::new();
    for address in device
        .lan_addresses
        .iter()
        .chain(device.tailscale_addresses.iter())
    {
        if let Some(addr) = parse_literal_socket_addr(address, saved_port) {
            if !direct.contains(&addr) {
                direct.push(addr);
            }
        } else {
            hostnames.push(address.clone());
        }
    }
    Ok((guard.identity.clone(), direct, hostnames, saved_port))
}

fn parse_literal_socket_addr(address: &str, default_port: u16) -> Option<SocketAddr> {
    let trimmed = address.trim();
    if let Ok(ip) = trimmed.parse::<IpAddr>() {
        return Some(SocketAddr::new(ip, default_port));
    }
    trimmed.parse::<SocketAddr>().ok()
}

pub(super) async fn resolve_socket_addr_async(
    address: &str,
    default_port: u16,
) -> Result<SocketAddr, ServiceError> {
    let trimmed = address.trim();
    if trimmed.is_empty() || trimmed.len() > 256 || trimmed.chars().any(char::is_control) {
        return Err(ServiceError::InvalidArgument(
            "invalid peer address".to_owned(),
        ));
    }
    if let Some(addr) = parse_literal_socket_addr(trimmed, default_port) {
        return Ok(addr);
    }
    let host = trimmed.to_owned();
    let resolved = meridian_loop::off_thread(move || {
        (host.as_str(), default_port)
            .to_socket_addrs()
            .ok()
            .and_then(|mut iter| iter.next())
    })
    .await
    .map_err(|_| ServiceError::Stopped)?;
    resolved.ok_or_else(|| ServiceError::Unreachable(trimmed.to_owned()))
}

pub(super) async fn dial_tcp(addr: SocketAddr) -> Result<Async<TcpStream>, ServiceError> {
    let connect_fut = Async::<TcpStream>::connect(addr);
    let timeout = Timer::after(DIAL_TIMEOUT);
    pin_mut!(connect_fut, timeout);
    match select(connect_fut, timeout).await {
        Either::Left((Ok(stream), _)) => Ok(stream),
        Either::Left((Err(error), _)) => Err(ServiceError::Io(error)),
        Either::Right(_) => Err(ServiceError::Unreachable(addr.to_string())),
    }
}

#[cfg(test)]
mod tests;
