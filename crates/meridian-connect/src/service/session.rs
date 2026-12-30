use std::{
    collections::HashMap,
    net::SocketAddr,
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant},
};

use async_channel::{Receiver, Sender};
use async_io::Timer;
use futures_util::{
    future::{Either, select},
    pin_mut,
};
use meridian_paired::{PairedDevice, is_tailscale_address};
use subtle::ConstantTimeEq as _;

use super::{
    MAX_ACTIVE_SESSIONS, OnlinePeer, ServiceError, ServiceEvent, ServiceInner, TransportKind,
    transfers::{
        handle_file_chunk, handle_file_complete, handle_transfer_complete,
        handle_transfer_decision, handle_transfer_offer,
    },
};
use crate::{
    clipboard::{ClipboardPayload, InboundClipboard},
    crypto::{EncryptedReader, EncryptedStream, EncryptedWriter},
    protocol::{
        ClipboardChunk, ClipboardComplete, ClipboardOffer, ClipboardReject, Frame,
        MAX_DATA_CHUNK_BYTES, MAX_WIRE_FRAME_BYTES, PROTOCOL_VERSION, SessionHello,
    },
    transfer::unix_now_secs,
};

/// Bounded priority queue for session control frames (`Hello`, `Ping`, `TransferDecision`, etc.).
const CONTROL_QUEUE_CAPACITY: usize = 128;
/// Bounded bulk queue for ordered data streams (`FileChunk`, `FileComplete`, clipboard payloads).
const DATA_QUEUE_CAPACITY: usize = 32;
/// Interval between keepalive `Ping` probes on idle peer sessions.
const KEEPALIVE_INTERVAL: Duration = Duration::from_secs(30);
/// Maximum silence before a peer session is treated as dead and closed.
const IDLE_TIMEOUT: Duration = Duration::from_secs(90);

#[derive(Clone)]
pub(super) struct SessionChannels {
    pub(super) control: Sender<Frame>,
    pub(super) data: Sender<Frame>,
}

pub(super) struct ActiveSession {
    pub(super) session_id: u64,
    pub(super) peer_id: String,
    pub(super) peer_addr: SocketAddr,
    pub(super) transport: TransportKind,
    pub(super) channels: SessionChannels,
    pub(super) stop: Sender<()>,
}

struct PendingClipboard {
    origin_id: String,
    mime_type: String,
    sha256: [u8; 32],
    sha256_hex: String,
    expected_bytes: usize,
    buffer: Vec<u8>,
}

struct ReaderContext {
    inner: Arc<Mutex<ServiceInner>>,
    peer_id: String,
    session_id: u64,
    peer_addr: SocketAddr,
    channels: SessionChannels,
}

pub(super) fn spawn_session(
    inner: Arc<Mutex<ServiceInner>>,
    device: &PairedDevice,
    peer_addr: SocketAddr,
    stream: EncryptedStream,
) -> Option<SessionChannels> {
    let (control_tx, control_rx) = async_channel::bounded::<Frame>(CONTROL_QUEUE_CAPACITY);
    let (data_tx, data_rx) = async_channel::bounded::<Frame>(DATA_QUEUE_CAPACITY);
    let (stop_tx, stop_rx) = async_channel::bounded::<()>(1);
    let channels = SessionChannels {
        control: control_tx,
        data: data_tx,
    };
    let peer_id = device.id.clone();
    let (session_id, hello) = register_session(
        &inner,
        &peer_id,
        peer_addr,
        channels.clone(),
        stop_tx.clone(),
    )?;
    let _ = channels.control.try_send(Frame::Hello(hello));

    let (reader, writer) = stream.split();
    let last_activity = Arc::new(Mutex::new(Instant::now()));

    let writer_inner = Arc::clone(&inner);
    let writer_peer = peer_id.clone();
    let writer_stop = stop_rx.clone();
    meridian_loop::spawn(async move {
        run_writer(writer, control_rx, data_rx, writer_stop).await;
        teardown_session(&writer_inner, &writer_peer, session_id);
    });
    let ka_control = channels.control.clone();
    let ka_stop_rx = stop_rx.clone();
    let ka_activity = Arc::clone(&last_activity);
    meridian_loop::spawn(async move {
        run_keepalive(ka_control, stop_tx, ka_stop_rx, ka_activity).await;
    });
    let ctx = ReaderContext {
        inner: Arc::clone(&inner),
        peer_id: peer_id.clone(),
        session_id,
        peer_addr,
        channels: channels.clone(),
    };
    meridian_loop::spawn(async move {
        run_reader(&ctx, reader, stop_rx, last_activity).await;
        teardown_session(&inner, &peer_id, session_id);
    });
    Some(channels)
}

fn register_session(
    inner: &Arc<Mutex<ServiceInner>>,
    peer_id: &str,
    peer_addr: SocketAddr,
    channels: SessionChannels,
    stop: Sender<()>,
) -> Option<(u64, SessionHello)> {
    let transport = if is_tailscale_address(&peer_addr.ip().to_string()) {
        TransportKind::Tailscale
    } else {
        TransportKind::Lan
    };
    let mut guard = inner.lock().unwrap_or_else(PoisonError::into_inner);
    if !guard.config.enabled || !guard.paired_cache.contains_key(peer_id) {
        return None;
    }
    if let Some(old) = guard.sessions.remove(peer_id) {
        old.stop.close();
        guard.abort_peer_transfers(peer_id, "session replaced");
    } else if guard.sessions.len() >= MAX_ACTIVE_SESSIONS {
        return None;
    }
    let session_id = guard.next_session_id;
    guard.next_session_id = guard.next_session_id.saturating_add(1);
    guard.sessions.insert(
        peer_id.to_owned(),
        ActiveSession {
            session_id,
            peer_id: peer_id.to_owned(),
            peer_addr,
            transport,
            channels,
            stop,
        },
    );
    guard.reconnect_backoff.remove(peer_id);
    let hello = SessionHello {
        protocol_version: PROTOCOL_VERSION,
        device_name: guard.effective_name(),
        device_kind: guard.device_kind,
        listen_port: guard.listen_port,
        clipboard_images: guard.clipboard.config().images_enabled,
    };
    guard.emit(&ServiceEvent::DevicesChanged);
    Some((session_id, hello))
}

async fn run_writer(
    mut writer: EncryptedWriter,
    control_rx: Receiver<Frame>,
    data_rx: Receiver<Frame>,
    stop_rx: Receiver<()>,
) {
    loop {
        let frame = if let Ok(priority) = control_rx.try_recv() {
            priority
        } else {
            let Some(next) = next_writer_frame(&control_rx, &data_rx, &stop_rx).await else {
                break;
            };
            next
        };
        let Ok((kind, payload)) = frame.encode() else {
            continue;
        };
        let write_fut = writer.write_frame(kind, &payload);
        let stop_fut = stop_rx.recv();
        pin_mut!(write_fut, stop_fut);
        match select(stop_fut, write_fut).await {
            Either::Right((Ok(()), _)) => {}
            Either::Left(_) | Either::Right((Err(_), _)) => break,
        }
    }
}

async fn run_keepalive(
    control_tx: Sender<Frame>,
    stop_tx: Sender<()>,
    stop_rx: Receiver<()>,
    last_activity: Arc<Mutex<Instant>>,
) {
    let mut ping_nonce = 1_u64;
    loop {
        let tick_fut = Timer::after(KEEPALIVE_INTERVAL);
        let stop_fut = stop_rx.recv();
        pin_mut!(tick_fut, stop_fut);
        if matches!(select(stop_fut, tick_fut).await, Either::Left(_)) {
            break;
        }
        let elapsed = last_activity
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .elapsed();
        if elapsed >= IDLE_TIMEOUT {
            stop_tx.close();
            break;
        }
        let _ = control_tx.try_send(Frame::Ping(ping_nonce));
        ping_nonce = ping_nonce.wrapping_add(1);
    }
}

async fn next_writer_frame(
    control_rx: &Receiver<Frame>,
    data_rx: &Receiver<Frame>,
    stop_rx: &Receiver<()>,
) -> Option<Frame> {
    let stop_fut = stop_rx.recv();
    let control_fut = control_rx.recv();
    let data_fut = data_rx.recv();
    pin_mut!(stop_fut, control_fut, data_fut);
    match select(stop_fut, select(control_fut, data_fut)).await {
        Either::Right((Either::Left((Ok(frame), _)) | Either::Right((Ok(frame), _)), _)) => {
            Some(frame)
        }
        Either::Left(_) | Either::Right(_) => None,
    }
}

async fn run_reader(
    ctx: &ReaderContext,
    mut reader: EncryptedReader,
    stop_rx: Receiver<()>,
    last_activity: Arc<Mutex<Instant>>,
) {
    let mut pending_clip: Option<PendingClipboard> = None;
    loop {
        let stop_fut = stop_rx.recv();
        let read_fut = reader.read_frame(MAX_WIRE_FRAME_BYTES);
        pin_mut!(stop_fut, read_fut);
        let (kind, payload) = match select(stop_fut, read_fut).await {
            Either::Right((Ok(frame), _)) => frame,
            Either::Left(_) | Either::Right((Err(_), _)) => break,
        };
        *last_activity.lock().unwrap_or_else(PoisonError::into_inner) = Instant::now();
        let Ok(frame) = Frame::decode(kind, &payload) else {
            tracing::warn!(
                "closing session with {}: malformed frame {kind:#x}",
                ctx.peer_id
            );
            break;
        };
        if !dispatch_frame(ctx, frame, &mut pending_clip).await {
            break;
        }
    }
}

async fn dispatch_frame(
    ctx: &ReaderContext,
    frame: Frame,
    pending_clip: &mut Option<PendingClipboard>,
) -> bool {
    match frame {
        Frame::Hello(hello) => return handle_hello(ctx, &hello),
        Frame::Ping(nonce) => {
            let _ = ctx.channels.control.try_send(Frame::Pong(nonce));
        }
        Frame::Pong(_) | Frame::ClipboardReject(_) => {}
        Frame::TransferOffer(offer) => {
            handle_transfer_offer(
                &ctx.inner,
                &ctx.peer_id,
                ctx.session_id,
                offer,
                &ctx.channels,
            )
            .await;
        }
        Frame::TransferDecision(decision) => {
            handle_transfer_decision(&ctx.inner, &ctx.peer_id, decision, &ctx.channels).await;
        }
        Frame::FileChunk(chunk) => {
            handle_file_chunk(&ctx.inner, &ctx.peer_id, chunk, &ctx.channels).await;
        }
        Frame::FileComplete(done) => {
            handle_file_complete(&ctx.inner, &ctx.peer_id, done, &ctx.channels).await;
        }
        Frame::TransferComplete(done) => {
            handle_transfer_complete(&ctx.inner, &ctx.peer_id, done, &ctx.channels).await;
        }
        Frame::ClipboardOffer(offer) => {
            handle_clipboard_offer(ctx, offer, pending_clip).await;
        }
        Frame::ClipboardChunk(chunk) => handle_clipboard_chunk(&chunk, pending_clip),
        Frame::ClipboardComplete(done) => {
            handle_clipboard_complete(ctx, &done, pending_clip);
        }
    }
    true
}

fn teardown_session(inner: &Arc<Mutex<ServiceInner>>, peer_id: &str, session_id: u64) {
    let mut guard = inner.lock().unwrap_or_else(PoisonError::into_inner);
    let matches = guard
        .sessions
        .get(peer_id)
        .is_some_and(|session| session.session_id == session_id);
    if !matches {
        return;
    }
    if let Some(session) = guard.sessions.remove(peer_id) {
        session.stop.close();
    }
    if guard.config.enabled && guard.paired_cache.contains_key(peer_id) {
        guard.reconnect_backoff.insert(
            peer_id.to_owned(),
            super::discovery::PeerBackoff::initial(Instant::now()),
        );
        guard.wake_reconnect();
    }
    guard.abort_peer_transfers(peer_id, "peer disconnected");
    guard.emit(&ServiceEvent::DevicesChanged);
}

fn handle_hello(ctx: &ReaderContext, hello: &SessionHello) -> bool {
    if hello.protocol_version != PROTOCOL_VERSION {
        tracing::warn!(
            "closing session with {}: unsupported protocol version {}",
            ctx.peer_id,
            hello.protocol_version
        );
        return false;
    }
    let (store, ip_str, name, kind, seen_at) = {
        let mut guard = ctx.inner.lock().unwrap_or_else(PoisonError::into_inner);
        if hello.listen_port > 0 {
            guard
                .known_ports
                .insert(ctx.peer_id.clone(), hello.listen_port);
        }
        let ip_str = ctx.peer_addr.ip().to_string();
        let seen_at = unix_now_secs();
        if let Some(device) = guard.paired_cache.get_mut(&ctx.peer_id) {
            if !hello.device_name.is_empty() {
                device.name = meridian_paired::clean_name(&hello.device_name);
            }
            device.kind = hello.device_kind;
            device.last_seen = seen_at;
            device.record_address(&ip_str);
        }
        guard.emit(&ServiceEvent::DevicesChanged);
        (
            guard.store.clone(),
            ip_str,
            hello.device_name.clone(),
            hello.device_kind,
            seen_at,
        )
    };
    let peer_id = ctx.peer_id.clone();
    meridian_loop::spawn(async move {
        let id_for_log = peer_id.clone();
        let saved = meridian_loop::off_thread(move || {
            store.touch_seen(&peer_id, Some(&name), Some(kind), Some(&ip_str), seen_at)
        })
        .await;
        match saved {
            Ok(Err(error)) => tracing::warn!("touch_seen failed for {id_for_log}: {error}"),
            Err(_) => tracing::debug!("touch_seen aborted during shutdown for {id_for_log}"),
            Ok(Ok(_)) => {}
        }
    });
    true
}

async fn handle_clipboard_offer(
    ctx: &ReaderContext,
    offer: ClipboardOffer,
    pending: &mut Option<PendingClipboard>,
) {
    *pending = None;
    let mut sha256 = [0_u8; 32];
    if hex::decode_to_slice(&offer.sha256_hex, &mut sha256).is_err() {
        send_clipboard_reject(&ctx.channels.control, offer.sha256_hex, "invalid sha256").await;
        return;
    }
    if let Some(reason) = evaluate_clipboard_offer(ctx, offer.clone(), sha256, pending) {
        send_clipboard_reject(&ctx.channels.control, offer.sha256_hex, &reason).await;
    }
}

fn evaluate_clipboard_offer(
    ctx: &ReaderContext,
    offer: ClipboardOffer,
    sha256: [u8; 32],
    pending: &mut Option<PendingClipboard>,
) -> Option<String> {
    let mut guard = ctx.inner.lock().unwrap_or_else(PoisonError::into_inner);
    if !guard.config.enabled {
        return None;
    }
    let policy = guard.paired_cache.get(&ctx.peer_id)?.clipboard;
    let total = offer.total_bytes as usize;
    match guard.clipboard.check_incoming_offer(
        policy,
        &offer.origin_id,
        &offer.mime_type,
        &sha256,
        total,
        Instant::now(),
    ) {
        Ok(true) => {
            *pending = Some(PendingClipboard {
                origin_id: offer.origin_id,
                mime_type: offer.mime_type,
                sha256,
                sha256_hex: offer.sha256_hex,
                expected_bytes: total,
                buffer: Vec::with_capacity(total.min(MAX_DATA_CHUNK_BYTES)),
            });
            None
        }
        Ok(false) => None,
        Err(reason) => Some(reason.to_string()),
    }
}

async fn send_clipboard_reject(control: &Sender<Frame>, sha256_hex: String, reason: &str) {
    let _ = control
        .send(Frame::ClipboardReject(ClipboardReject {
            sha256_hex,
            reason: reason.to_owned(),
        }))
        .await;
}

fn handle_clipboard_chunk(chunk: &ClipboardChunk, pending: &mut Option<PendingClipboard>) {
    let Some(active) = pending.as_mut() else {
        return;
    };
    if !bool::from(active.sha256.ct_eq(&chunk.sha256))
        || chunk.offset as usize != active.buffer.len()
    {
        *pending = None;
        return;
    }
    if active
        .buffer
        .len()
        .checked_add(chunk.data.len())
        .is_none_or(|next| next > active.expected_bytes)
    {
        *pending = None;
        return;
    }
    active.buffer.extend_from_slice(&chunk.data);
}

fn handle_clipboard_complete(
    ctx: &ReaderContext,
    done: &ClipboardComplete,
    pending: &mut Option<PendingClipboard>,
) {
    let Some(active) = pending.take() else {
        return;
    };
    if active.sha256_hex != done.sha256_hex
        || active.origin_id != done.origin_id
        || active.buffer.len() != active.expected_bytes
    {
        return;
    }
    let mut guard = ctx.inner.lock().unwrap_or_else(PoisonError::into_inner);
    if !guard.config.enabled {
        return;
    }
    let Some(policy) = guard
        .paired_cache
        .get(&ctx.peer_id)
        .map(|device| device.clipboard)
    else {
        return;
    };
    let accepted = guard.clipboard.accept_inbound(
        InboundClipboard {
            peer_id: &ctx.peer_id,
            policy,
            origin_id: &active.origin_id,
            mime_type: &active.mime_type,
            expected_sha256: active.sha256,
            bytes: active.buffer,
        },
        Instant::now(),
        unix_now_secs(),
    );
    if let Ok(Some(payload)) = accepted {
        guard.emit(&ServiceEvent::ClipboardReceived {
            peer_id: ctx.peer_id.clone(),
            mime_type: payload.mime_type,
            bytes: payload.bytes,
            sha256_hex: payload.sha256_hex,
        });
    }
}

pub(super) async fn push_clipboard_inner(
    inner: &Arc<Mutex<ServiceInner>>,
    offered_mimes: Vec<String>,
    secret_hint: Option<Vec<u8>>,
    mime_type: String,
    bytes: Vec<u8>,
) -> Result<u32, ServiceError> {
    let (payload, targets) = {
        let mut guard = inner.lock().unwrap_or_else(PoisonError::into_inner);
        if !guard.config.enabled {
            return Err(ServiceError::Disabled);
        }
        let Some(payload) = guard.clipboard.prepare_outbound(
            &offered_mimes,
            secret_hint.as_deref(),
            &mime_type,
            bytes,
            Instant::now(),
        )?
        else {
            return Ok(0);
        };
        let mut targets = Vec::new();
        for (peer_id, session) in &guard.sessions {
            if let Some(device) = guard.paired_cache.get(peer_id)
                && device.clipboard.can_send()
                && !session.channels.data.is_closed()
            {
                targets.push((peer_id.clone(), session.channels.data.clone()));
            }
        }
        (payload, targets)
    };

    let mut sent_count = 0_u32;
    let size_bytes = payload.bytes.len() as u64;
    for (peer_id, data_tx) in targets {
        if send_clipboard_frames(&data_tx, &payload).await {
            sent_count += 1;
            let mut guard = inner.lock().unwrap_or_else(PoisonError::into_inner);
            guard
                .clipboard
                .record_outbound_sync(&peer_id, &payload.mime_type, unix_now_secs());
            guard.emit(&ServiceEvent::ClipboardSent {
                peer_id,
                mime_type: payload.mime_type.clone(),
                size_bytes,
            });
        }
    }
    Ok(sent_count)
}

async fn send_clipboard_frames(data_tx: &Sender<Frame>, payload: &ClipboardPayload) -> bool {
    let Ok(total_bytes) = u32::try_from(payload.bytes.len()) else {
        return false;
    };
    let offer = Frame::ClipboardOffer(ClipboardOffer {
        origin_id: payload.origin_id.clone(),
        sha256_hex: payload.sha256_hex.clone(),
        mime_type: payload.mime_type.clone(),
        total_bytes,
    });
    if data_tx.send(offer).await.is_err() {
        return false;
    }
    let mut offset = 0_usize;
    while offset < payload.bytes.len() {
        let end = (offset + MAX_DATA_CHUNK_BYTES).min(payload.bytes.len());
        let chunk = Frame::ClipboardChunk(ClipboardChunk {
            sha256: payload.sha256,
            offset: offset as u32,
            data: payload.bytes[offset..end].to_vec(),
        });
        if data_tx.send(chunk).await.is_err() {
            return false;
        }
        offset = end;
    }
    data_tx
        .send(Frame::ClipboardComplete(ClipboardComplete {
            origin_id: payload.origin_id.clone(),
            sha256_hex: payload.sha256_hex.clone(),
        }))
        .await
        .is_ok()
}

pub(super) fn list_online_peers(
    sessions: &HashMap<String, ActiveSession>,
    paired_cache: &HashMap<String, PairedDevice>,
) -> Vec<OnlinePeer> {
    let mut online = Vec::new();
    for session in sessions.values() {
        if let Some(device) = paired_cache.get(&session.peer_id).cloned() {
            online.push(OnlinePeer {
                device,
                address: session.peer_addr.ip().to_string(),
                port: session.peer_addr.port(),
                transport: session.transport,
            });
        }
    }
    online.sort_by(|left, right| {
        left.device
            .name
            .to_lowercase()
            .cmp(&right.device.name.to_lowercase())
            .then_with(|| left.device.id.cmp(&right.device.id))
    });
    online
}
