use std::{
    io,
    net::{Ipv4Addr, SocketAddr, SocketAddrV4},
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant},
};

use async_channel::Receiver;
use async_io::{Async, Timer};
use futures_util::{
    future::{Either, select},
    pin_mut,
};

use super::{ServiceEvent, ServiceInner, ensure_session};
use crate::mdns::{
    self, LocalAnnouncement, MAX_MDNS_PACKET_BYTES, MDNS_ADDR, MDNS_PORT, RECORD_TTL_SECS,
};

/// Interval between Tailscale peer availability probes.
const TAILSCALE_PROBE_INTERVAL: Duration = Duration::from_secs(30);
/// Minimum interval between replies to incoming mDNS PTR queries (RFC 6762).
const MDNS_QUERY_COOLDOWN: Duration = Duration::from_secs(1);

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
            LoopEvent::Packet(Ok((len, _))) => self.handle_packet(&buf[..len]).await,
            LoopEvent::Packet(Err(_)) => {}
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

    async fn handle_packet(&mut self, packet: &[u8]) {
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
        let mut guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        let local_id = guard.identity.device_id().to_owned();
        if guard.discovery.apply_packet(&local_id, packet, now) {
            guard.emit(&ServiceEvent::DiscoveryChanged);
        }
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

pub(super) async fn run_tailscale_probe_loop(inner: Arc<Mutex<ServiceInner>>, stop: Receiver<()>) {
    loop {
        if let Some(tailnet) = meridian_tailscale::read().await
            && tailnet.running()
        {
            let candidates: Vec<String> = {
                let guard = inner.lock().unwrap_or_else(PoisonError::into_inner);
                guard
                    .paired_cache
                    .values()
                    .filter(|device| {
                        !device.tailscale_addresses.is_empty()
                            && !guard.sessions.contains_key(&device.id)
                    })
                    .map(|device| device.id.clone())
                    .collect()
            };
            for device_id in candidates {
                let _ = ensure_session(&inner, &device_id).await;
            }
        }
        let timer = Timer::after(TAILSCALE_PROBE_INTERVAL);
        let stop_fut = stop.recv();
        pin_mut!(timer, stop_fut);
        if matches!(select(timer, stop_fut).await, Either::Right(_)) {
            break;
        }
    }
}
