use std::{
    io,
    net::{
        IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4, SocketAddrV6, TcpListener, TcpStream,
        ToSocketAddrs,
    },
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

use async_channel::Receiver;
use async_io::{Async, Timer};
use futures_util::{
    AsyncReadExt,
    future::{Either, select},
    pin_mut,
};
use meridian_paired::parse_device_id;
use rustix::net::{
    AddressFamily, SocketAddrAny, SocketFlags, SocketType, bind, listen, socket_with,
    sockopt::{set_ipv6_v6only, set_socket_reuseaddr},
};

use super::{
    MAX_ACTIVE_SESSIONS, ServiceError, ServiceInner,
    discovery::{run_mdns_loop, run_tailscale_probe_loop},
    pairing::{handle_incoming_pair_request, handle_incoming_pairing},
    session::{SessionChannels, spawn_session},
};
use crate::crypto::{
    self, DEFAULT_PORT, HANDSHAKE_TIMEOUT, MODE_PAIR, MODE_PAIR_REQUEST, MODE_SESSION,
};

/// Maximum simultaneous unauthenticated inbound handshakes/pairing attempts.
const MAX_PENDING_HANDSHAKES: usize = 16;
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
    let (ts_stop, ts_stop_rx) = async_channel::bounded::<()>(1);

    {
        let mut guard = inner.lock().unwrap_or_else(PoisonError::into_inner);
        guard.stop_network_tasks();
        guard.listen_port = actual_port;
        guard.listener_stop = Some(listener_stop);
        if enable_mdns {
            guard.mdns_stop = Some(mdns_stop);
            guard.mdns_refresh = Some(mdns_refresh);
        }
        if enable_ts {
            guard.tailscale_stop = Some(ts_stop);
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
    if enable_ts {
        let ts_inner = Arc::clone(inner);
        meridian_loop::spawn(async move {
            run_tailscale_probe_loop(ts_inner, ts_stop_rx).await;
        });
    }
    Ok(())
}

struct PendingHandshakeGuard(Arc<AtomicUsize>);

impl Drop for PendingHandshakeGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

fn try_acquire_pending_slot(counter: &Arc<AtomicUsize>) -> Option<PendingHandshakeGuard> {
    loop {
        let current = counter.load(Ordering::Acquire);
        if current >= MAX_PENDING_HANDSHAKES {
            return None;
        }
        if counter
            .compare_exchange_weak(current, current + 1, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
        {
            return Some(PendingHandshakeGuard(Arc::clone(counter)));
        }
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
                let Some(slot) = try_acquire_pending_slot(&pending) else {
                    tracing::debug!("dropped inbound connection: handshake cap reached");
                    continue;
                };
                let peer_addr = normalize_peer_addr(raw_addr);
                let conn_inner = Arc::clone(&inner);
                meridian_loop::spawn(async move {
                    let _slot = slot;
                    handle_incoming_connection(conn_inner, stream, peer_addr).await;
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
    mut stream: Async<TcpStream>,
    peer_addr: SocketAddr,
) {
    let mut mode = [0_u8; 1];
    let read_mode = async { stream.read_exact(&mut mode).await };
    let timeout = Timer::after(HANDSHAKE_TIMEOUT);
    pin_mut!(read_mode, timeout);
    if !matches!(select(read_mode, timeout).await, Either::Left((Ok(()), _))) {
        return;
    }
    match mode[0] {
        MODE_SESSION => handle_incoming_session(inner, stream, peer_addr).await,
        MODE_PAIR => handle_incoming_pairing(inner, stream, peer_addr).await,
        MODE_PAIR_REQUEST => handle_incoming_pair_request(inner, stream, peer_addr).await,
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

pub(super) async fn ensure_session(
    inner: &Arc<Mutex<ServiceInner>>,
    device_id: &str,
) -> Result<SessionChannels, ServiceError> {
    if parse_device_id(device_id).is_none() {
        return Err(ServiceError::InvalidArgument(
            "invalid device id".to_owned(),
        ));
    }
    let (identity, mut candidates, hostnames, port) = collect_peer_targets(inner, device_id)?;
    if let Some(active) = existing_session_channels(inner, device_id) {
        return Ok(active);
    }
    for host in hostnames {
        if let Ok(addr) = resolve_socket_addr_async(&host, port).await
            && !candidates.contains(&addr)
        {
            candidates.push(addr);
        }
    }

    for addr in candidates {
        let Ok(stream) = dial_tcp(addr).await else {
            continue;
        };
        let lookup_inner = Arc::clone(inner);
        let auth = crypto::connect_authenticated(stream, &identity, Some(device_id), move |key| {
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

fn existing_session_channels(
    inner: &Arc<Mutex<ServiceInner>>,
    device_id: &str,
) -> Option<SessionChannels> {
    let guard = inner.lock().unwrap_or_else(PoisonError::into_inner);
    guard
        .sessions
        .get(device_id)
        .filter(|session| !session.channels.control.is_closed())
        .map(|session| session.channels.clone())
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
    let mut direct = Vec::new();
    if let Some(found) = guard.discovery.get(device_id, Instant::now()) {
        direct.push(SocketAddr::V4(SocketAddrV4::new(found.address, found.port)));
    }
    let port = guard
        .known_ports
        .get(device_id)
        .copied()
        .unwrap_or(DEFAULT_PORT);
    let mut hostnames = Vec::new();
    for address in device
        .lan_addresses
        .iter()
        .chain(device.tailscale_addresses.iter())
    {
        if let Some(addr) = parse_literal_socket_addr(address, port) {
            if !direct.contains(&addr) {
                direct.push(addr);
            }
        } else {
            hostnames.push(address.clone());
        }
    }
    Ok((guard.identity.clone(), direct, hostnames, port))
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
