use std::{
    collections::HashMap,
    net::{SocketAddr, TcpStream},
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant},
};

use async_io::Async;
use meridian_paired::PairedDevice;
use uuid::Uuid;
use zeroize::Zeroizing;

use super::{
    PairingSessionInfo, ServiceError, ServiceEvent, ServiceInner, dial_tcp, ensure_session,
    net::PeerBucket, resolve_socket_addr_async,
};
use crate::{
    clipboard::ClipboardReject,
    crypto::{
        self, CryptoError, DEFAULT_PORT, MAX_PAIR_ATTEMPTS, PairHello, PairOutcome, PairRequest,
    },
    identity::Identity,
    transfer::unix_now_secs,
};

/// Lifetime of an open 6-digit pairing session or pending incoming prompt.
pub(super) const PAIR_SESSION_TTL: Duration = Duration::from_secs(120);
/// Cooldown between unauthenticated incoming pairing prompt requests per peer bucket.
const PAIR_REQUEST_COOLDOWN: Duration = Duration::from_secs(10);
// Bounds tracked per-bucket pair-request cooldown timestamps against memory
// growth from rotated or spoofed LAN peers.
const MAX_PAIR_REQUEST_COOLDOWNS: usize = 64;
/// Maximum outstanding outbound pairing requests kept in memory.
const MAX_OUTBOUND_PAIR_REQUESTS: usize = 16;

pub(super) struct ActivePairing {
    pub(super) session_id: String,
    pub(super) code: Zeroizing<String>,
    pub(super) expires_at: Instant,
    pub(super) attempts_used: u32,
    pub(super) in_flight: bool,
}

pub(super) struct PendingPairRequest {
    pub(super) session_id: String,
    pub(super) peer_name: String,
    pub(super) expires_at: Instant,
}

pub(super) struct OutboundPairRequest {
    pub(super) address: String,
    pub(super) port: u16,
    pub(super) created_at: Instant,
}

struct PeekedPairing {
    session_id: String,
    code: Zeroizing<String>,
}

enum PeekOutcome {
    Active(PeekedPairing),
    Reject { too_many: bool },
}

struct ReservedAttempt {
    session_id: String,
    identity: Identity,
    local_hello: PairHello,
}

struct InFlightGuard {
    inner: Arc<Mutex<ServiceInner>>,
    session_id: String,
}

impl Drop for InFlightGuard {
    fn drop(&mut self) {
        let mut guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        let mut locked_out = false;
        if let Some(session) = guard.active_pairing.as_mut()
            && session.session_id == self.session_id
        {
            session.in_flight = false;
            if session.attempts_used >= MAX_PAIR_ATTEMPTS {
                locked_out = true;
            }
        }
        if locked_out {
            guard.active_pairing = None;
            guard.pair_request_cooldowns.clear();
            guard.emit(&ServiceEvent::PairingStateChanged {
                session_id: self.session_id.clone(),
                state: "failed".to_owned(),
                peer_name: String::new(),
            });
        }
    }
}

enum ReserveOutcome {
    Ready(ReservedAttempt, InFlightGuard),
    Reject { too_many: bool },
}

fn peek_pairing_session(inner: &Arc<Mutex<ServiceInner>>) -> PeekOutcome {
    let mut guard = inner.lock().unwrap_or_else(PoisonError::into_inner);
    let now = Instant::now();
    if !guard.config.enabled {
        return PeekOutcome::Reject { too_many: false };
    }
    if guard
        .active_pairing
        .as_ref()
        .is_some_and(|session| session.expires_at <= now)
    {
        guard.active_pairing = None;
    }
    let Some(session) = guard.active_pairing.as_ref() else {
        return PeekOutcome::Reject { too_many: false };
    };
    if session.in_flight || session.attempts_used >= MAX_PAIR_ATTEMPTS {
        return PeekOutcome::Reject { too_many: true };
    }
    PeekOutcome::Active(PeekedPairing {
        session_id: session.session_id.clone(),
        code: session.code.clone(),
    })
}

fn reserve_pairing_attempt(
    inner: &Arc<Mutex<ServiceInner>>,
    expected_session_id: &str,
) -> ReserveOutcome {
    let mut guard = inner.lock().unwrap_or_else(PoisonError::into_inner);
    let now = Instant::now();
    if !guard.config.enabled {
        return ReserveOutcome::Reject { too_many: false };
    }
    if guard
        .active_pairing
        .as_ref()
        .is_some_and(|session| session.expires_at <= now)
    {
        guard.active_pairing = None;
    }
    let Some(session) = guard.active_pairing.as_mut() else {
        return ReserveOutcome::Reject { too_many: false };
    };
    if session.session_id != expected_session_id {
        return ReserveOutcome::Reject { too_many: false };
    }
    if session.in_flight || session.attempts_used >= MAX_PAIR_ATTEMPTS {
        return ReserveOutcome::Reject { too_many: true };
    }
    session.attempts_used += 1;
    session.in_flight = true;
    let attempt = ReservedAttempt {
        session_id: session.session_id.clone(),
        identity: guard.identity.clone(),
        local_hello: guard.local_pair_hello(),
    };
    let in_flight = InFlightGuard {
        inner: Arc::clone(inner),
        session_id: attempt.session_id.clone(),
    };
    ReserveOutcome::Ready(attempt, in_flight)
}

async fn commit_incoming_pair(
    inner: Arc<Mutex<ServiceInner>>,
    session_id: String,
    peer_ip: String,
    outcome: PairOutcome,
) -> Result<(), CryptoError> {
    let (store, existed_before) = active_store_for_session(&inner, &session_id, &outcome.peer_id)?;
    let persist_store = store.clone();
    let persist_outcome = outcome.clone();
    let device = meridian_loop::off_thread(move || {
        persist_store.upsert_paired(
            persist_outcome.public_key,
            &persist_outcome.name,
            persist_outcome.kind,
            Some(&peer_ip),
            unix_now_secs(),
        )
    })
    .await
    .map_err(|_| CryptoError::CommitFailed)?
    .map_err(|error| {
        tracing::warn!(
            "failed persisting paired device {}: {error}",
            outcome.peer_id
        );
        CryptoError::CommitFailed
    })?;

    finalize_committed_pair(&inner, store, session_id, &outcome, device, existed_before)
}

fn active_store_for_session(
    inner: &Arc<Mutex<ServiceInner>>,
    session_id: &str,
    peer_id: &str,
) -> Result<(meridian_paired::PairedStore, bool), CryptoError> {
    let guard = inner.lock().unwrap_or_else(PoisonError::into_inner);
    let valid = guard.config.enabled
        && guard
            .active_pairing
            .as_ref()
            .is_some_and(|s| s.session_id == session_id && s.expires_at > Instant::now());
    if !valid {
        return Err(CryptoError::NotPairing);
    }
    Ok((
        guard.store.clone(),
        guard.paired_cache.contains_key(peer_id),
    ))
}

fn finalize_committed_pair(
    inner: &Arc<Mutex<ServiceInner>>,
    store: meridian_paired::PairedStore,
    session_id: String,
    outcome: &PairOutcome,
    device: PairedDevice,
    existed_before: bool,
) -> Result<(), CryptoError> {
    let mut guard = inner.lock().unwrap_or_else(PoisonError::into_inner);
    let still_valid = guard.config.enabled
        && guard
            .active_pairing
            .as_ref()
            .is_some_and(|s| s.session_id == session_id && s.expires_at > Instant::now());
    if !still_valid {
        if !existed_before {
            let rollback_id = device.id;
            meridian_loop::spawn(async move {
                let _ = meridian_loop::off_thread(move || store.forget(&rollback_id)).await;
            });
        }
        return Err(CryptoError::NotPairing);
    }
    guard.active_pairing = None;
    if outcome.listen_port > 0 {
        guard
            .known_ports
            .insert(outcome.peer_id.clone(), outcome.listen_port);
    }
    let peer_name = device.name.clone();
    guard.reconnect_backoff.remove(&device.id);
    guard.paired_cache.insert(device.id.clone(), device);
    guard.emit(&ServiceEvent::PairingStateChanged {
        session_id,
        state: "paired".to_owned(),
        peer_name,
    });
    guard.emit(&ServiceEvent::DevicesChanged);
    Ok(())
}

pub(super) async fn handle_incoming_pairing(
    inner: Arc<Mutex<ServiceInner>>,
    mut stream: Async<TcpStream>,
    peer_addr: SocketAddr,
) {
    let peeked = match peek_pairing_session(&inner) {
        PeekOutcome::Active(peeked) => peeked,
        PeekOutcome::Reject { too_many } => {
            crypto::reject_pairing(stream, too_many).await;
            return;
        }
    };
    let Ok(msg_a) = crypto::read_pair_spake_msg(&mut stream).await else {
        return;
    };
    let Ok(prepared) = crypto::prepare_spake_responder(&peeked.code, &msg_a) else {
        tracing::debug!("dropped invalid SPAKE2 pairing message from {peer_addr}");
        return;
    };
    let (attempt, _in_flight) = match reserve_pairing_attempt(&inner, &peeked.session_id) {
        ReserveOutcome::Ready(attempt, guard) => (attempt, guard),
        ReserveOutcome::Reject { too_many } => {
            crypto::write_pair_rejection(stream, too_many).await;
            return;
        }
    };
    let commit_inner = Arc::clone(&inner);
    let commit_session = attempt.session_id.clone();
    let peer_ip = peer_addr.ip().to_string();
    let result = crypto::finish_pair_respond(
        stream,
        &attempt.identity,
        &attempt.local_hello,
        &prepared,
        move |outcome| commit_incoming_pair(commit_inner, commit_session, peer_ip, outcome),
    )
    .await;
    if let Err(error) = result {
        tracing::debug!("pairing from {peer_addr} failed: {error}");
    }
}

fn prune_pair_request_cooldowns(cooldowns: &mut HashMap<PeerBucket, Instant>, now: Instant) {
    cooldowns.retain(|_, last| now.duration_since(*last) < PAIR_REQUEST_COOLDOWN);
}

fn bucket_in_pair_cooldown(
    cooldowns: &HashMap<PeerBucket, Instant>,
    bucket: PeerBucket,
    now: Instant,
) -> bool {
    cooldowns
        .get(&bucket)
        .is_some_and(|last| now.duration_since(*last) < PAIR_REQUEST_COOLDOWN)
}

fn record_pair_request_cooldown(
    cooldowns: &mut HashMap<PeerBucket, Instant>,
    bucket: PeerBucket,
    now: Instant,
) {
    prune_pair_request_cooldowns(cooldowns, now);
    if cooldowns.len() >= MAX_PAIR_REQUEST_COOLDOWNS
        && !cooldowns.contains_key(&bucket)
        && let Some(&oldest) = cooldowns
            .iter()
            .min_by_key(|(_, at)| *at)
            .map(|(key, _)| key)
    {
        cooldowns.remove(&oldest);
    }
    cooldowns.insert(bucket, now);
}

pub(super) async fn handle_incoming_pair_request(
    inner: Arc<Mutex<ServiceInner>>,
    stream: Async<TcpStream>,
    peer_addr: SocketAddr,
) {
    let bucket = PeerBucket::from_ip(peer_addr.ip());
    let allowed = {
        let mut guard = inner.lock().unwrap_or_else(PoisonError::into_inner);
        let now = Instant::now();
        prune_pair_request_cooldowns(&mut guard.pair_request_cooldowns, now);
        guard.config.enabled
            && !guard.clipboard.is_locked()
            && !has_active_or_pending_pairing(&guard, now)
            && !bucket_in_pair_cooldown(&guard.pair_request_cooldowns, bucket, now)
    };
    if !allowed {
        return;
    }
    let Ok(req) = crypto::read_pair_request(stream).await else {
        return;
    };
    let peer_label = if req.name.is_empty() {
        peer_addr.ip().to_string()
    } else {
        req.name
    };
    let session_id = Uuid::new_v4().to_string();
    let mut guard = inner.lock().unwrap_or_else(PoisonError::into_inner);
    let now = Instant::now();
    prune_pair_request_cooldowns(&mut guard.pair_request_cooldowns, now);
    if !guard.config.enabled
        || guard.clipboard.is_locked()
        || has_active_or_pending_pairing(&guard, now)
        || bucket_in_pair_cooldown(&guard.pair_request_cooldowns, bucket, now)
    {
        return;
    }
    record_pair_request_cooldown(&mut guard.pair_request_cooldowns, bucket, now);
    guard.pending_pair_request = Some(PendingPairRequest {
        session_id: session_id.clone(),
        peer_name: peer_label.clone(),
        expires_at: now + PAIR_SESSION_TTL,
    });
    guard.emit(&ServiceEvent::PairingStateChanged {
        session_id,
        state: "requested".to_owned(),
        peer_name: peer_label,
    });
}

fn has_active_or_pending_pairing(guard: &ServiceInner, now: Instant) -> bool {
    let active = guard
        .active_pairing
        .as_ref()
        .is_some_and(|session| session.expires_at > now);
    let pending = guard
        .pending_pair_request
        .as_ref()
        .is_some_and(|req| req.expires_at > now);
    active || pending
}

pub(super) fn accept_pairing_request_inner(
    inner: &Arc<Mutex<ServiceInner>>,
    session_id: &str,
) -> Result<PairingSessionInfo, ServiceError> {
    let mut guard = inner.lock().unwrap_or_else(PoisonError::into_inner);
    if !guard.config.enabled {
        return Err(ServiceError::Disabled);
    }
    if guard.clipboard.is_locked() {
        return Err(ServiceError::Clipboard(ClipboardReject::Locked));
    }
    let now = Instant::now();
    let matching = guard
        .pending_pair_request
        .as_ref()
        .is_some_and(|req| req.session_id == session_id && req.expires_at > now);
    if !matching {
        return Err(ServiceError::UnknownPairingSession(session_id.to_owned()));
    }
    let pending = guard
        .pending_pair_request
        .take()
        .ok_or_else(|| ServiceError::UnknownPairingSession(session_id.to_owned()))?;
    arm_pairing_session(&mut guard, pending.session_id, pending.peer_name)
}

pub(super) fn start_pairing_inner(
    inner: &Arc<Mutex<ServiceInner>>,
) -> Result<PairingSessionInfo, ServiceError> {
    let mut guard = inner.lock().unwrap_or_else(PoisonError::into_inner);
    if !guard.config.enabled {
        return Err(ServiceError::Disabled);
    }
    guard.pending_pair_request = None;
    arm_pairing_session(&mut guard, Uuid::new_v4().to_string(), String::new())
}

fn arm_pairing_session(
    guard: &mut ServiceInner,
    session_id: String,
    peer_name: String,
) -> Result<PairingSessionInfo, ServiceError> {
    let code = crypto::generate_pairing_code()?;
    let expires_unix = unix_now_secs().saturating_add(PAIR_SESSION_TTL.as_secs());
    let info = PairingSessionInfo {
        session_id: session_id.clone(),
        code: code.as_str().to_owned(),
        expires_at: expires_unix,
    };
    guard.active_pairing = Some(ActivePairing {
        session_id: session_id.clone(),
        code,
        expires_at: Instant::now() + PAIR_SESSION_TTL,
        attempts_used: 0,
        in_flight: false,
    });
    guard.emit(&ServiceEvent::PairingStateChanged {
        session_id,
        state: "waiting".to_owned(),
        peer_name,
    });
    Ok(info)
}

pub(super) async fn pair_with_address_inner(
    inner: &Arc<Mutex<ServiceInner>>,
    address: &str,
    port: u16,
    code: &str,
) -> Result<PairedDevice, ServiceError> {
    let (identity, local_hello, store) = {
        let guard = inner.lock().unwrap_or_else(PoisonError::into_inner);
        if !guard.config.enabled {
            return Err(ServiceError::Disabled);
        }
        (
            guard.identity.clone(),
            guard.local_pair_hello(),
            guard.store.clone(),
        )
    };
    let port = if port == 0 { DEFAULT_PORT } else { port };
    let target = resolve_socket_addr_async(address, port).await?;
    let stream = dial_tcp(target).await?;
    let outcome = crypto::pair_initiate(stream, &identity, &local_hello, code).await?;

    let addr_owned = address.to_owned();
    let persist_outcome = outcome.clone();
    let device = meridian_loop::off_thread(move || {
        store.upsert_paired(
            persist_outcome.public_key,
            &persist_outcome.name,
            persist_outcome.kind,
            Some(&addr_owned),
            unix_now_secs(),
        )
    })
    .await
    .map_err(|_| ServiceError::Stopped)??;

    {
        let mut guard = inner.lock().unwrap_or_else(PoisonError::into_inner);
        let recorded_port = if outcome.listen_port > 0 {
            outcome.listen_port
        } else {
            port
        };
        guard
            .known_ports
            .insert(outcome.peer_id.clone(), recorded_port);
        guard.reconnect_backoff.remove(&device.id);
        guard.paired_cache.insert(device.id.clone(), device.clone());
        guard.emit(&ServiceEvent::DevicesChanged);
    }
    let _ = ensure_session(inner, &device.id).await;
    Ok(device)
}

pub(super) async fn request_pairing_inner(
    inner: &Arc<Mutex<ServiceInner>>,
    address: String,
    port: u16,
) -> Result<String, ServiceError> {
    let req = {
        let guard = inner.lock().unwrap_or_else(PoisonError::into_inner);
        if !guard.config.enabled {
            return Err(ServiceError::Disabled);
        }
        PairRequest {
            name: guard.effective_name(),
            kind: guard.device_kind,
            listen_port: guard.listen_port,
        }
    };
    let port = if port == 0 { DEFAULT_PORT } else { port };
    let target = resolve_socket_addr_async(&address, port).await?;
    let stream = dial_tcp(target).await?;
    crypto::send_pair_request(stream, &req).await?;

    let session_id = Uuid::new_v4().to_string();
    let mut guard = inner.lock().unwrap_or_else(PoisonError::into_inner);
    let now = Instant::now();
    guard
        .outbound_pair_requests
        .retain(|_, existing| now.duration_since(existing.created_at) < PAIR_SESSION_TTL);
    if guard.outbound_pair_requests.len() >= MAX_OUTBOUND_PAIR_REQUESTS
        && let Some(oldest) = guard
            .outbound_pair_requests
            .iter()
            .min_by_key(|(_, existing)| existing.created_at)
            .map(|(id, _)| id.clone())
    {
        guard.outbound_pair_requests.remove(&oldest);
    }
    guard.outbound_pair_requests.insert(
        session_id.clone(),
        OutboundPairRequest {
            address,
            port,
            created_at: now,
        },
    );
    Ok(session_id)
}

pub(super) async fn confirm_pairing_inner(
    inner: &Arc<Mutex<ServiceInner>>,
    session_id: &str,
    code: &str,
) -> Result<PairedDevice, ServiceError> {
    let target = {
        let mut guard = inner.lock().unwrap_or_else(PoisonError::into_inner);
        let now = Instant::now();
        guard
            .outbound_pair_requests
            .retain(|_, req| now.duration_since(req.created_at) < PAIR_SESSION_TTL);
        guard
            .outbound_pair_requests
            .get(session_id)
            .map(|req| (req.address.clone(), req.port))
    };
    let Some((address, port)) = target else {
        return Err(ServiceError::UnknownPairingSession(session_id.to_owned()));
    };
    let result = pair_with_address_inner(inner, &address, port, code).await;
    if matches!(
        result,
        Ok(_)
            | Err(ServiceError::Crypto(
                CryptoError::WrongCode | CryptoError::TooManyAttempts
            ))
    ) {
        inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .outbound_pair_requests
            .remove(session_id);
    }
    result
}

pub(super) fn cancel_pairing_inner(inner: &Arc<Mutex<ServiceInner>>, session_id: &str) {
    let mut guard = inner.lock().unwrap_or_else(PoisonError::into_inner);
    let mut canceled = false;
    if guard
        .active_pairing
        .as_ref()
        .is_some_and(|session| session_id.is_empty() || session.session_id == session_id)
    {
        guard.active_pairing = None;
        canceled = true;
    }
    if guard
        .pending_pair_request
        .as_ref()
        .is_some_and(|req| session_id.is_empty() || req.session_id == session_id)
    {
        guard.pending_pair_request = None;
        canceled = true;
    }
    if guard.outbound_pair_requests.remove(session_id).is_some() {
        canceled = true;
    }
    if canceled {
        guard.emit(&ServiceEvent::PairingStateChanged {
            session_id: session_id.to_owned(),
            state: "canceled".to_owned(),
            peer_name: String::new(),
        });
    }
}
