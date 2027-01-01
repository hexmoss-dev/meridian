use std::{io, net::TcpStream, sync::Arc, time::Duration};

use async_io::{Async, Timer};
use futures_util::{
    AsyncReadExt, AsyncWriteExt,
    future::{Either, select},
    io::{ReadHalf, WriteHalf},
    pin_mut,
};
use meridian_paired::{DeviceKind, PairedDevice, clean_name, device_id_for_key, parse_device_id};
use serde::{Deserialize, Serialize};
use snow::{Builder, HandshakeState, StatelessTransportState, params::NoiseParams};
use spake2::{Ed25519Group, Identity as SpakeId, Password, Spake2};
use subtle::ConstantTimeEq as _;
use zeroize::Zeroizing;

use crate::identity::{Identity, KEY_BYTES};

/// Default TCP port for `meridian-connect`, beside `meridian-stream`'s UDP ports.
pub const DEFAULT_PORT: u16 = 47_992;

/// Connection preamble byte for mutually authenticated paired sessions.
pub const MODE_SESSION: u8 = 0x01;
/// Connection preamble byte for 6-digit SPAKE2 + Noise `XXpsk0` pairing.
pub const MODE_PAIR: u8 = 0x02;
/// Connection preamble byte for initiating a pairing prompt on a peer.
pub const MODE_PAIR_REQUEST: u8 = 0x03;

const NOISE_SESSION_PATTERN: &str = "Noise_XX_25519_AESGCM_SHA256";
const NOISE_PAIR_PATTERN: &str = "Noise_XXpsk0_25519_AESGCM_SHA256";
const SPAKE_INIT_IDENTITY: &[u8] = b"meridian-connect-pair-init-v1";
const SPAKE_RESP_IDENTITY: &[u8] = b"meridian-connect-pair-resp-v1";
const PAIR_CONFIRM_BYTES: &[u8] = b"meridian-connect-paired-v1";
const SESSION_CONFIRM_KIND: u8 = 0x00;
const SESSION_CONFIRM_BYTES: &[u8] = b"meridian-connect-session-v1";

/// Noise protocol maximum encrypted transport message size.
pub const MAX_NOISE_MESSAGE: usize = 65_535;
const NOISE_TAG_BYTES: usize = 16;
/// Maximum plaintext bytes carried in one Noise transport message.
pub const MAX_NOISE_PLAINTEXT: usize = MAX_NOISE_MESSAGE - NOISE_TAG_BYTES;
/// Upper bound on Noise XX session handshake messages (no payload; msg2/3 <= 96 bytes).
const MAX_SESSION_HANDSHAKE_BYTES: usize = 1024;
/// Upper bound on Noise `XXpsk0` pairing handshake messages (carries `PairHello`).
const MAX_PAIR_HANDSHAKE_BYTES: usize = 2048;
/// `Ed25519Group` SPAKE2 message size: 1-byte side prefix plus 32-byte point.
const SPAKE_MESSAGE_BYTES: usize = 33;
/// Number of decimal digits in a pairing verification code.
pub const PAIR_CODE_DIGITS: u32 = 6;
/// Pairing codes are single-attempt: one failed attempt closes the session so
/// retries must generate a fresh verification code.
pub const MAX_PAIR_ATTEMPTS: u32 = 1;
/// Caps pairing metadata JSON payload exchanged inside Noise `XXpsk0`.
const MAX_PAIR_HELLO_BYTES: usize = 1024;
/// Caps unauthenticated pairing request JSON payload.
pub const MAX_PAIR_REQUEST_BYTES: usize = 512;
/// Upper bound on any single handshake or pairing exchange.
pub const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(15);
// Bounds how long an accepted connection may stall after its mode byte before
// sending the first protocol message, so half-open peers cannot pin slots for
// the full HANDSHAKE_TIMEOUT.
pub const FIRST_MESSAGE_TIMEOUT: Duration = Duration::from_secs(3);
/// Logical frame header size: 1-byte kind + 4-byte big-endian payload length.
const FRAME_HEADER_BYTES: usize = 5;

const PAIR_STATUS_OK: u8 = 0x00;
const PAIR_STATUS_WRONG_CODE: u8 = 0x01;
const PAIR_STATUS_NOT_PAIRING: u8 = 0x02;
const PAIR_STATUS_TOO_MANY_ATTEMPTS: u8 = 0x03;
const PAIR_STATUS_COMMIT_FAILED: u8 = 0x04;

#[derive(Debug, thiserror::Error)]
pub enum CryptoError {
    #[error("network I/O error: {0}")]
    Io(#[from] io::Error),
    #[error("noise cryptographic error: {0}")]
    Noise(#[from] snow::Error),
    #[error("handshake timed out")]
    Timeout,
    #[error("peer is not paired")]
    UnpairedPeer,
    #[error("peer identity matches local device")]
    SelfPeer,
    #[error("peer identity did not match expected device")]
    PeerMismatch,
    #[error("wrong pairing code")]
    WrongCode,
    #[error("peer is not currently accepting pairing")]
    NotPairing,
    #[error("too many failed pairing attempts")]
    TooManyAttempts,
    #[error("peer could not persist pairing trust record")]
    CommitFailed,
    #[error("protocol violation: {0}")]
    Protocol(&'static str),
    #[error("frame payload of {actual} bytes exceeds limit {limit}")]
    FrameTooLarge { actual: usize, limit: usize },
    #[error("random number generator error: {0}")]
    Randomness(getrandom::Error),
}

/// Device metadata exchanged under the SPAKE2-authenticated pairing tunnel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairHello {
    pub name: String,
    pub kind: DeviceKind,
    pub listen_port: u16,
}

/// Unauthenticated metadata carried by a pairing request prompt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairRequest {
    pub name: String,
    pub kind: DeviceKind,
    pub listen_port: u16,
}

/// Verified remote identity produced by a completed SPAKE2 pairing exchange.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairOutcome {
    pub public_key: [u8; KEY_BYTES],
    pub peer_id: String,
    pub name: String,
    pub kind: DeviceKind,
    pub listen_port: u16,
}

/// Generates a uniformly distributed 6-digit pairing code using rejection
/// sampling from OS randomness.
///
/// # Errors
/// When the operating system CSPRNG fails.
pub fn generate_pairing_code() -> Result<Zeroizing<String>, CryptoError> {
    let range = 10_u32.pow(PAIR_CODE_DIGITS);
    let fair_limit = u32::MAX - (u32::MAX % range);
    loop {
        let mut bytes = [0_u8; 4];
        getrandom::fill(&mut bytes).map_err(CryptoError::Randomness)?;
        let value = u32::from_le_bytes(bytes);
        if value < fair_limit {
            return Ok(Zeroizing::new(format!(
                "{:0width$}",
                value % range,
                width = PAIR_CODE_DIGITS as usize
            )));
        }
    }
}

/// Normalizes a user-supplied pairing code by stripping whitespace and dashes
/// and verifying it contains exactly 6 ASCII digits.
pub fn normalize_pairing_code(raw: &str) -> Option<Zeroizing<String>> {
    let digits: String = raw
        .chars()
        .filter(|ch| !ch.is_whitespace() && *ch != '-')
        .collect();
    if digits.len() == PAIR_CODE_DIGITS as usize && digits.bytes().all(|b| b.is_ascii_digit()) {
        Some(Zeroizing::new(digits))
    } else {
        None
    }
}

fn build_handshake(
    pattern: &str,
    private_key: &[u8],
    psk: Option<&[u8; 32]>,
    initiator: bool,
) -> Result<HandshakeState, snow::Error> {
    let params: NoiseParams = pattern.parse()?;
    let builder = Builder::new(params).local_private_key(private_key)?;
    let builder = match psk {
        Some(psk) => builder.psk(0, psk)?,
        None => builder,
    };
    if initiator {
        builder.build_initiator()
    } else {
        builder.build_responder()
    }
}

async fn with_timeout<T>(
    duration: Duration,
    future: impl std::future::Future<Output = Result<T, CryptoError>>,
) -> Result<T, CryptoError> {
    pin_mut!(future);
    let timer = Timer::after(duration);
    pin_mut!(timer);
    match select(future, timer).await {
        Either::Left((result, _)) => result,
        Either::Right(_) => Err(CryptoError::Timeout),
    }
}

async fn write_packet(stream: &mut Async<TcpStream>, bytes: &[u8]) -> Result<(), CryptoError> {
    let len = u16::try_from(bytes.len()).map_err(|_| CryptoError::FrameTooLarge {
        actual: bytes.len(),
        limit: MAX_NOISE_MESSAGE,
    })?;
    stream.write_all(&len.to_be_bytes()).await?;
    stream.write_all(bytes).await?;
    stream.flush().await?;
    Ok(())
}

async fn read_packet(stream: &mut Async<TcpStream>, limit: usize) -> Result<Vec<u8>, CryptoError> {
    let mut header = [0_u8; 2];
    stream.read_exact(&mut header).await?;
    let len = usize::from(u16::from_be_bytes(header));
    if len == 0 || len > limit {
        return Err(CryptoError::FrameTooLarge { actual: len, limit });
    }
    let mut buf = vec![0_u8; len];
    stream.read_exact(&mut buf).await?;
    Ok(buf)
}

/// Sends an unauthenticated pairing request prompt on a freshly connected TCP
/// stream. Grants no trust; the peer still displays a 6-digit SPAKE2 code.
///
/// # Errors
/// When the request cannot be serialized or transmitted within timeout.
pub async fn send_pair_request(
    mut stream: Async<TcpStream>,
    request: &PairRequest,
) -> Result<(), CryptoError> {
    with_timeout(HANDSHAKE_TIMEOUT, async {
        let encoded = serde_json::to_vec(request)
            .map_err(|_| CryptoError::Protocol("failed to encode pair request"))?;
        if encoded.len() > MAX_PAIR_REQUEST_BYTES {
            return Err(CryptoError::FrameTooLarge {
                actual: encoded.len(),
                limit: MAX_PAIR_REQUEST_BYTES,
            });
        }
        stream.write_all(&[MODE_PAIR_REQUEST]).await?;
        write_packet(&mut stream, &encoded).await
    })
    .await
}

/// Reads an unauthenticated pairing request payload after `MODE_PAIR_REQUEST`
/// has already been consumed from `stream`.
///
/// # Errors
/// When the payload is invalid, oversized, or times out.
pub async fn read_pair_request(mut stream: Async<TcpStream>) -> Result<PairRequest, CryptoError> {
    with_timeout(FIRST_MESSAGE_TIMEOUT, async {
        let bytes = read_packet(&mut stream, MAX_PAIR_REQUEST_BYTES).await?;
        let mut req: PairRequest = serde_json::from_slice(&bytes)
            .map_err(|_| CryptoError::Protocol("invalid pair request"))?;
        req.name = clean_name(&req.name);
        Ok(req)
    })
    .await
}

/// Initiates an authenticated Noise XX session over TCP and verifies the
/// responder's static key via `lookup` before sending our static key.
///
/// # Errors
/// When the handshake fails, times out, matches self, or is not pinned.
pub async fn connect_authenticated(
    mut stream: Async<TcpStream>,
    identity: &Identity,
    expected_peer_id: Option<&str>,
    lookup: impl FnOnce(&[u8; KEY_BYTES]) -> Option<PairedDevice>,
) -> Result<(EncryptedStream, PairedDevice), CryptoError> {
    with_timeout(HANDSHAKE_TIMEOUT, async {
        stream.write_all(&[MODE_SESSION]).await?;
        let mut noise = build_handshake(NOISE_SESSION_PATTERN, identity.private_key(), None, true)?;
        let mut out = vec![0_u8; MAX_SESSION_HANDSHAKE_BYTES];
        let mut plain = vec![0_u8; MAX_SESSION_HANDSHAKE_BYTES];

        let len = noise.write_message(&[], &mut out)?;
        write_packet(&mut stream, &out[..len]).await?;

        let msg2 = read_packet(&mut stream, MAX_SESSION_HANDSHAKE_BYTES).await?;
        noise.read_message(&msg2, &mut plain)?;
        let remote_key = extract_verified_remote_static(&noise, identity)?;
        let device = verify_pinned_peer(&remote_key, expected_peer_id, lookup)?;

        let len = noise.write_message(&[], &mut out)?;
        write_packet(&mut stream, &out[..len]).await?;

        let transport = noise.into_stateless_transport_mode()?;
        let mut encrypted = EncryptedStream::new(stream, transport);
        let (kind, confirm) = encrypted
            .read_frame(SESSION_CONFIRM_BYTES.len())
            .await
            .map_err(|error| match error {
                CryptoError::Io(io_err)
                    if matches!(
                        io_err.kind(),
                        io::ErrorKind::UnexpectedEof | io::ErrorKind::ConnectionReset
                    ) =>
                {
                    CryptoError::UnpairedPeer
                }
                other => other,
            })?;
        if kind != SESSION_CONFIRM_KIND
            || !bool::from(confirm.as_slice().ct_eq(SESSION_CONFIRM_BYTES))
        {
            return Err(CryptoError::Protocol("invalid session confirmation"));
        }
        Ok((encrypted, device))
    })
    .await
}

/// Accepts an incoming `MODE_SESSION` TCP stream, completing Noise XX and
/// rejecting any peer whose static key is not pinned by `lookup`.
///
/// # Errors
/// When the handshake fails, times out, matches self, or is not pinned.
pub async fn accept_authenticated(
    mut stream: Async<TcpStream>,
    identity: &Identity,
    lookup: impl FnOnce(&[u8; KEY_BYTES]) -> Option<PairedDevice>,
) -> Result<(EncryptedStream, PairedDevice), CryptoError> {
    with_timeout(HANDSHAKE_TIMEOUT, async {
        // Read first message under FIRST_MESSAGE_TIMEOUT before allocating
        // handshake state or buffers.
        let msg1 = with_timeout(
            FIRST_MESSAGE_TIMEOUT,
            read_packet(&mut stream, MAX_SESSION_HANDSHAKE_BYTES),
        )
        .await?;
        let mut noise =
            build_handshake(NOISE_SESSION_PATTERN, identity.private_key(), None, false)?;
        let mut out = vec![0_u8; MAX_SESSION_HANDSHAKE_BYTES];
        let mut plain = vec![0_u8; MAX_SESSION_HANDSHAKE_BYTES];

        noise.read_message(&msg1, &mut plain)?;
        let len = noise.write_message(&[], &mut out)?;
        write_packet(&mut stream, &out[..len]).await?;

        let msg3 = read_packet(&mut stream, MAX_SESSION_HANDSHAKE_BYTES).await?;
        noise.read_message(&msg3, &mut plain)?;
        let remote_key = extract_verified_remote_static(&noise, identity)?;
        let device = verify_pinned_peer(&remote_key, None, lookup)?;

        let transport = noise.into_stateless_transport_mode()?;
        let mut encrypted = EncryptedStream::new(stream, transport);
        encrypted
            .write_frame(SESSION_CONFIRM_KIND, SESSION_CONFIRM_BYTES)
            .await?;
        Ok((encrypted, device))
    })
    .await
}

fn verify_pinned_peer(
    remote_key: &[u8; KEY_BYTES],
    expected_peer_id: Option<&str>,
    lookup: impl FnOnce(&[u8; KEY_BYTES]) -> Option<PairedDevice>,
) -> Result<PairedDevice, CryptoError> {
    if let Some(expected_id) = expected_peer_id {
        let expected_key = parse_device_id(expected_id).ok_or(CryptoError::PeerMismatch)?;
        if !bool::from(remote_key.ct_eq(&expected_key)) {
            return Err(CryptoError::PeerMismatch);
        }
    }
    let device = lookup(remote_key).ok_or(CryptoError::UnpairedPeer)?;
    if !bool::from(device.public_key.ct_eq(remote_key)) {
        return Err(CryptoError::UnpairedPeer);
    }
    Ok(device)
}

/// Initiates symmetric 6-digit SPAKE2 + Noise `XXpsk0` pairing over TCP.
///
/// # Errors
/// When the code is invalid, rejected by the peer, matches self, or fails I/O.
pub async fn pair_initiate(
    mut stream: Async<TcpStream>,
    identity: &Identity,
    local_hello: &PairHello,
    code: &str,
) -> Result<PairOutcome, CryptoError> {
    let code = normalize_pairing_code(code).ok_or(CryptoError::WrongCode)?;
    with_timeout(HANDSHAKE_TIMEOUT, async {
        stream.write_all(&[MODE_PAIR]).await?;
        let psk = run_spake_initiator(&mut stream, &code).await?;
        run_noise_pair_initiator(&mut stream, identity, local_hello, &psk).await
    })
    .await
}

async fn run_spake_initiator(
    stream: &mut Async<TcpStream>,
    code: &str,
) -> Result<Zeroizing<[u8; 32]>, CryptoError> {
    let (spake, msg_a) = Spake2::<Ed25519Group>::start_a(
        &Password::new(code.as_bytes()),
        &SpakeId::new(SPAKE_INIT_IDENTITY),
        &SpakeId::new(SPAKE_RESP_IDENTITY),
    );
    write_packet(stream, &msg_a).await?;
    check_pair_status(read_status_byte(stream).await?)?;
    let msg_b = read_packet(stream, SPAKE_MESSAGE_BYTES).await?;
    let raw = Zeroizing::new(spake.finish(&msg_b).map_err(|_| CryptoError::WrongCode)?);
    let key: [u8; 32] = raw
        .as_slice()
        .try_into()
        .map_err(|_| CryptoError::WrongCode)?;
    Ok(Zeroizing::new(key))
}

async fn run_noise_pair_initiator(
    stream: &mut Async<TcpStream>,
    identity: &Identity,
    local_hello: &PairHello,
    psk: &[u8; 32],
) -> Result<PairOutcome, CryptoError> {
    let mut noise = build_handshake(NOISE_PAIR_PATTERN, identity.private_key(), Some(psk), true)?;
    let mut out = vec![0_u8; MAX_PAIR_HANDSHAKE_BYTES];
    let mut plain = vec![0_u8; MAX_PAIR_HANDSHAKE_BYTES];

    let len = noise.write_message(&[], &mut out)?;
    write_packet(stream, &out[..len]).await?;

    check_pair_status(read_status_byte(stream).await?)?;
    let msg2 = read_packet(stream, MAX_PAIR_HANDSHAKE_BYTES).await?;
    let read = noise
        .read_message(&msg2, &mut plain)
        .map_err(|_| CryptoError::WrongCode)?;
    let remote_hello = decode_pair_hello(&plain[..read])?;
    let remote_key = extract_verified_remote_static(&noise, identity)?;

    let hello_bytes = encode_pair_hello(local_hello)?;
    let len = noise.write_message(&hello_bytes, &mut out)?;
    write_packet(stream, &out[..len]).await?;

    check_pair_status(read_status_byte(stream).await?)?;
    let confirm_ct = read_packet(stream, MAX_PAIR_HANDSHAKE_BYTES).await?;
    let transport = noise.into_stateless_transport_mode()?;
    let read = transport
        .read_message(0, &confirm_ct, &mut plain)
        .map_err(|_| CryptoError::WrongCode)?;
    if !bool::from(plain[..read].ct_eq(PAIR_CONFIRM_BYTES)) {
        return Err(CryptoError::WrongCode);
    }

    Ok(PairOutcome {
        public_key: remote_key,
        peer_id: device_id_for_key(&remote_key),
        name: clean_name(&remote_hello.name),
        kind: remote_hello.kind,
        listen_port: remote_hello.listen_port,
    })
}

/// Validated SPAKE2 responder state computed before consuming a pairing attempt
/// or writing a reply to the socket.
pub struct PreparedSpake {
    msg_b: Vec<u8>,
    psk: Zeroizing<[u8; 32]>,
}

/// Writes a pairing rejection status byte when `msg_a` has already been read.
pub async fn write_pair_rejection(mut stream: Async<TcpStream>, too_many: bool) {
    let status = if too_many {
        PAIR_STATUS_TOO_MANY_ATTEMPTS
    } else {
        PAIR_STATUS_NOT_PAIRING
    };
    let _ = with_timeout(Duration::from_secs(2), async {
        write_status(&mut stream, status).await
    })
    .await;
}

/// Rejects an incoming `MODE_PAIR` stream when no active pairing session exists
/// or attempts have been exhausted.
pub async fn reject_pairing(mut stream: Async<TcpStream>, too_many: bool) {
    let status = if too_many {
        PAIR_STATUS_TOO_MANY_ATTEMPTS
    } else {
        PAIR_STATUS_NOT_PAIRING
    };
    let _ = with_timeout(Duration::from_secs(2), async {
        let _ = read_packet(&mut stream, SPAKE_MESSAGE_BYTES).await;
        write_status(&mut stream, status).await
    })
    .await;
}

/// Reads the peer's 33-byte SPAKE2 `msg_a` packet after `MODE_PAIR`.
///
/// # Errors
/// When the peer closes, times out, or sends a length other than 33 bytes.
pub async fn read_pair_spake_msg(
    stream: &mut Async<TcpStream>,
) -> Result<[u8; SPAKE_MESSAGE_BYTES], CryptoError> {
    with_timeout(FIRST_MESSAGE_TIMEOUT, async {
        let raw = read_packet(stream, SPAKE_MESSAGE_BYTES).await?;
        raw.try_into()
            .map_err(|_| CryptoError::Protocol("invalid SPAKE2 message length"))
    })
    .await
}

/// Validates `msg_a` as a SPAKE2 initiator message and derives the responder
/// reply and PSK without writing anything to the wire.
///
/// # Errors
/// When `msg_a` does not carry the initiator side prefix or a valid Ed25519 point.
pub fn prepare_spake_responder(
    expected_code: &str,
    msg_a: &[u8; SPAKE_MESSAGE_BYTES],
) -> Result<PreparedSpake, CryptoError> {
    let (spake, msg_b) = Spake2::<Ed25519Group>::start_b(
        &Password::new(expected_code.as_bytes()),
        &SpakeId::new(SPAKE_INIT_IDENTITY),
        &SpakeId::new(SPAKE_RESP_IDENTITY),
    );
    let raw = Zeroizing::new(spake.finish(msg_a).map_err(|_| CryptoError::WrongCode)?);
    let key: [u8; 32] = raw
        .as_slice()
        .try_into()
        .map_err(|_| CryptoError::WrongCode)?;
    Ok(PreparedSpake {
        msg_b,
        psk: Zeroizing::new(key),
    })
}

/// Completes a pairing response after `msg_a` has been validated and the single
/// pairing attempt has been reserved.
///
/// # Errors
/// When the peer fails Noise `XXpsk0` authentication, matches self, times out,
/// or `commit` fails.
pub async fn finish_pair_respond<F, Fut>(
    mut stream: Async<TcpStream>,
    identity: &Identity,
    local_hello: &PairHello,
    prepared: &PreparedSpake,
    commit: F,
) -> Result<PairOutcome, CryptoError>
where
    F: FnOnce(PairOutcome) -> Fut,
    Fut: std::future::Future<Output = Result<(), CryptoError>>,
{
    with_timeout(HANDSHAKE_TIMEOUT, async {
        write_status(&mut stream, PAIR_STATUS_OK).await?;
        write_packet(&mut stream, &prepared.msg_b).await?;
        let (transport, outcome) =
            run_noise_pair_responder(&mut stream, identity, local_hello, &prepared.psk).await?;
        if let Err(error) = commit(outcome.clone()).await {
            let _ = write_status(&mut stream, PAIR_STATUS_COMMIT_FAILED).await;
            return Err(error);
        }
        let mut out = vec![0_u8; MAX_PAIR_HANDSHAKE_BYTES];
        let len = transport.write_message(0, PAIR_CONFIRM_BYTES, &mut out)?;
        write_status(&mut stream, PAIR_STATUS_OK).await?;
        write_packet(&mut stream, &out[..len]).await?;
        Ok(outcome)
    })
    .await
}

/// Responds to an incoming `MODE_PAIR` stream using `expected_code`, invoking
/// `commit` to persist the peer BEFORE sending the encrypted confirmation.
///
/// # Errors
/// When the peer submits a wrong code, matches self, times out, or `commit` fails.
pub async fn pair_respond<F, Fut>(
    mut stream: Async<TcpStream>,
    identity: &Identity,
    local_hello: &PairHello,
    expected_code: &str,
    commit: F,
) -> Result<PairOutcome, CryptoError>
where
    F: FnOnce(PairOutcome) -> Fut,
    Fut: std::future::Future<Output = Result<(), CryptoError>>,
{
    let msg_a = read_pair_spake_msg(&mut stream).await?;
    let prepared = prepare_spake_responder(expected_code, &msg_a)?;
    finish_pair_respond(stream, identity, local_hello, &prepared, commit).await
}

async fn run_noise_pair_responder(
    stream: &mut Async<TcpStream>,
    identity: &Identity,
    local_hello: &PairHello,
    psk: &[u8; 32],
) -> Result<(StatelessTransportState, PairOutcome), CryptoError> {
    let mut noise = build_handshake(NOISE_PAIR_PATTERN, identity.private_key(), Some(psk), false)?;
    let mut out = vec![0_u8; MAX_PAIR_HANDSHAKE_BYTES];
    let mut plain = vec![0_u8; MAX_PAIR_HANDSHAKE_BYTES];

    let msg1 = read_packet(stream, MAX_PAIR_HANDSHAKE_BYTES).await?;
    if noise.read_message(&msg1, &mut plain).is_err() {
        let _ = write_status(stream, PAIR_STATUS_WRONG_CODE).await;
        return Err(CryptoError::WrongCode);
    }

    let hello_bytes = encode_pair_hello(local_hello)?;
    let len = noise.write_message(&hello_bytes, &mut out)?;
    write_status(stream, PAIR_STATUS_OK).await?;
    write_packet(stream, &out[..len]).await?;

    let msg3 = read_packet(stream, MAX_PAIR_HANDSHAKE_BYTES).await?;
    let Ok(read) = noise.read_message(&msg3, &mut plain) else {
        let _ = write_status(stream, PAIR_STATUS_WRONG_CODE).await;
        return Err(CryptoError::WrongCode);
    };
    let remote_hello = decode_pair_hello(&plain[..read])?;
    let remote_key = match extract_verified_remote_static(&noise, identity) {
        Ok(key) => key,
        Err(error) => {
            let _ = write_status(stream, PAIR_STATUS_COMMIT_FAILED).await;
            return Err(error);
        }
    };
    let transport = noise.into_stateless_transport_mode()?;
    let outcome = PairOutcome {
        public_key: remote_key,
        peer_id: device_id_for_key(&remote_key),
        name: clean_name(&remote_hello.name),
        kind: remote_hello.kind,
        listen_port: remote_hello.listen_port,
    };
    Ok((transport, outcome))
}

fn extract_verified_remote_static(
    noise: &HandshakeState,
    identity: &Identity,
) -> Result<[u8; KEY_BYTES], CryptoError> {
    let raw = noise
        .get_remote_static()
        .ok_or(CryptoError::Protocol("missing remote static key"))?;
    let remote_key = <[u8; KEY_BYTES]>::try_from(raw)
        .map_err(|_| CryptoError::Protocol("remote static key has wrong length"))?;
    if bool::from(remote_key.ct_eq(&identity.public_key())) {
        return Err(CryptoError::SelfPeer);
    }
    Ok(remote_key)
}

fn encode_pair_hello(hello: &PairHello) -> Result<Vec<u8>, CryptoError> {
    let bytes = serde_json::to_vec(hello)
        .map_err(|_| CryptoError::Protocol("failed to encode pair hello"))?;
    if bytes.len() > MAX_PAIR_HELLO_BYTES {
        return Err(CryptoError::FrameTooLarge {
            actual: bytes.len(),
            limit: MAX_PAIR_HELLO_BYTES,
        });
    }
    Ok(bytes)
}

fn decode_pair_hello(bytes: &[u8]) -> Result<PairHello, CryptoError> {
    if bytes.len() > MAX_PAIR_HELLO_BYTES {
        return Err(CryptoError::FrameTooLarge {
            actual: bytes.len(),
            limit: MAX_PAIR_HELLO_BYTES,
        });
    }
    serde_json::from_slice(bytes).map_err(|_| CryptoError::Protocol("invalid pair hello"))
}

async fn write_status(stream: &mut Async<TcpStream>, status: u8) -> Result<(), CryptoError> {
    stream.write_all(&[status]).await?;
    stream.flush().await?;
    Ok(())
}

async fn read_status_byte(stream: &mut Async<TcpStream>) -> Result<u8, CryptoError> {
    let mut byte = [0_u8; 1];
    stream.read_exact(&mut byte).await?;
    Ok(byte[0])
}

fn check_pair_status(status: u8) -> Result<(), CryptoError> {
    match status {
        PAIR_STATUS_OK => Ok(()),
        PAIR_STATUS_WRONG_CODE => Err(CryptoError::WrongCode),
        PAIR_STATUS_NOT_PAIRING => Err(CryptoError::NotPairing),
        PAIR_STATUS_TOO_MANY_ATTEMPTS => Err(CryptoError::TooManyAttempts),
        PAIR_STATUS_COMMIT_FAILED => Err(CryptoError::CommitFailed),
        _ => Err(CryptoError::Protocol("unknown pairing status")),
    }
}

/// Forward-secret, AEAD-authenticated TCP stream split into independent reader
/// and writer halves with strict monotonic 64-bit nonces.
pub struct EncryptedStream {
    reader: EncryptedReader,
    writer: EncryptedWriter,
}

impl EncryptedStream {
    fn new(stream: Async<TcpStream>, transport: StatelessTransportState) -> Self {
        let transport = Arc::new(transport);
        let (read_half, write_half) = stream.split();
        Self {
            reader: EncryptedReader {
                stream: read_half,
                transport: Arc::clone(&transport),
                nonce: 0,
                cipher_buf: vec![0_u8; MAX_NOISE_MESSAGE],
                plain_buf: vec![0_u8; MAX_NOISE_MESSAGE],
            },
            writer: EncryptedWriter {
                stream: write_half,
                transport,
                nonce: 0,
                cipher_buf: vec![0_u8; MAX_NOISE_MESSAGE],
            },
        }
    }

    pub fn split(self) -> (EncryptedReader, EncryptedWriter) {
        (self.reader, self.writer)
    }

    /// Writes a logical frame `(kind, payload)` over the encrypted stream.
    ///
    /// # Errors
    /// When encryption or writing fails.
    pub async fn write_frame(&mut self, kind: u8, payload: &[u8]) -> Result<(), CryptoError> {
        self.writer.write_frame(kind, payload).await
    }

    /// Reads the next logical frame `(kind, payload)` bounded by `max_payload`.
    ///
    /// # Errors
    /// When decryption, authentication, bounds checking, or reading fails.
    pub async fn read_frame(&mut self, max_payload: usize) -> Result<(u8, Vec<u8>), CryptoError> {
        self.reader.read_frame(max_payload).await
    }
}

pub struct EncryptedReader {
    stream: ReadHalf<Async<TcpStream>>,
    transport: Arc<StatelessTransportState>,
    nonce: u64,
    cipher_buf: Vec<u8>,
    plain_buf: Vec<u8>,
}

impl EncryptedReader {
    /// Reads and authenticates one logical frame whose payload size is at most
    /// `max_payload` bytes.
    ///
    /// # Errors
    /// When the connection closes, authentication fails, or `max_payload` is exceeded.
    pub async fn read_frame(&mut self, max_payload: usize) -> Result<(u8, Vec<u8>), CryptoError> {
        let first_len = self.read_chunk().await?;
        if first_len < FRAME_HEADER_BYTES {
            return Err(CryptoError::Protocol("truncated frame header"));
        }
        let kind = self.plain_buf[0];
        let total = u32::from_be_bytes([
            self.plain_buf[1],
            self.plain_buf[2],
            self.plain_buf[3],
            self.plain_buf[4],
        ]) as usize;
        if total > max_payload {
            return Err(CryptoError::FrameTooLarge {
                actual: total,
                limit: max_payload,
            });
        }
        let first_payload = &self.plain_buf[FRAME_HEADER_BYTES..first_len];
        if first_payload.len() > total {
            return Err(CryptoError::Protocol(
                "frame chunk exceeded declared length",
            ));
        }
        let mut payload = Vec::with_capacity(total);
        payload.extend_from_slice(first_payload);
        while payload.len() < total {
            let chunk_len = self.read_chunk().await?;
            let remaining = total - payload.len();
            if chunk_len > remaining {
                return Err(CryptoError::Protocol("trailing bytes in frame chunk"));
            }
            payload.extend_from_slice(&self.plain_buf[..chunk_len]);
        }
        Ok((kind, payload))
    }

    async fn read_chunk(&mut self) -> Result<usize, CryptoError> {
        if self.nonce == u64::MAX {
            return Err(CryptoError::Noise(snow::Error::State(
                snow::error::StateProblem::Exhausted,
            )));
        }
        let mut header = [0_u8; 2];
        self.stream.read_exact(&mut header).await?;
        let ct_len = usize::from(u16::from_be_bytes(header));
        if ct_len <= NOISE_TAG_BYTES || ct_len > MAX_NOISE_MESSAGE {
            return Err(CryptoError::Protocol("invalid ciphertext length"));
        }
        self.stream
            .read_exact(&mut self.cipher_buf[..ct_len])
            .await?;
        let read = self.transport.read_message(
            self.nonce,
            &self.cipher_buf[..ct_len],
            &mut self.plain_buf,
        )?;
        self.nonce += 1;
        Ok(read)
    }
}

pub struct EncryptedWriter {
    stream: WriteHalf<Async<TcpStream>>,
    transport: Arc<StatelessTransportState>,
    nonce: u64,
    cipher_buf: Vec<u8>,
}

impl EncryptedWriter {
    /// Encrypts and writes one logical frame `(kind, payload)`.
    ///
    /// # Errors
    /// When the nonce space is exhausted, `payload` exceeds `u32::MAX`, or I/O fails.
    pub async fn write_frame(&mut self, kind: u8, payload: &[u8]) -> Result<(), CryptoError> {
        let total = u32::try_from(payload.len()).map_err(|_| CryptoError::FrameTooLarge {
            actual: payload.len(),
            limit: u32::MAX as usize,
        })?;
        let first_cap = MAX_NOISE_PLAINTEXT - FRAME_HEADER_BYTES;
        let first_take = payload.len().min(first_cap);
        let mut first = Vec::with_capacity(FRAME_HEADER_BYTES + first_take);
        first.push(kind);
        first.extend_from_slice(&total.to_be_bytes());
        first.extend_from_slice(&payload[..first_take]);
        self.write_chunk(&first).await?;

        let mut offset = first_take;
        while offset < payload.len() {
            let end = (offset + MAX_NOISE_PLAINTEXT).min(payload.len());
            self.write_chunk(&payload[offset..end]).await?;
            offset = end;
        }
        self.stream.flush().await?;
        Ok(())
    }

    async fn write_chunk(&mut self, plain: &[u8]) -> Result<(), CryptoError> {
        if self.nonce == u64::MAX {
            return Err(CryptoError::Noise(snow::Error::State(
                snow::error::StateProblem::Exhausted,
            )));
        }
        let written = self
            .transport
            .write_message(self.nonce, plain, &mut self.cipher_buf)?;
        self.nonce += 1;
        let len = u16::try_from(written).map_err(|_| CryptoError::FrameTooLarge {
            actual: written,
            limit: MAX_NOISE_MESSAGE,
        })?;
        self.stream.write_all(&len.to_be_bytes()).await?;
        self.stream.write_all(&self.cipher_buf[..written]).await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
