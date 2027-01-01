//! Pairing code normalization, SPAKE2 responder validation, pairing JSON frames,
//! and clipboard offer/payload validation.

#![no_main]

use std::time::Instant;

use libfuzzer_sys::fuzz_target;
use meridian_connect::{
    clipboard::{
        ClipboardConfig, ClipboardEngine, InboundClipboard, MIME_PNG, MIME_TEXT_UTF8,
        is_secret_offer, normalize_mime,
    },
    crypto::{PairHello, PairRequest, normalize_pairing_code, prepare_spake_responder},
};
use meridian_paired::ClipboardPolicy;
use sha2::{Digest as _, Sha256};

const LOCAL_ID: &str = "0000000000000000000000000000000000000000000000000000000000000000";
const REMOTE_ID: &str = "1111111111111111111111111111111111111111111111111111111111111111";
const SPAKE_MESSAGE_BYTES: usize = 33;

fuzz_target!(|data: &[u8]| {
    if let Ok(msg_a) =
        <[u8; SPAKE_MESSAGE_BYTES]>::try_from(&data[..data.len().min(SPAKE_MESSAGE_BYTES)])
    {
        let _ = prepare_spake_responder("123456", &msg_a);
    }

    let _ = serde_json::from_slice::<PairHello>(data);
    let _ = serde_json::from_slice::<PairRequest>(data);

    let now = Instant::now();
    let mut engine = ClipboardEngine::new(LOCAL_ID.to_owned(), ClipboardConfig::default());

    if let Ok(text) = std::str::from_utf8(data) {
        let _ = normalize_pairing_code(text);
        let _ = normalize_mime(text, true);
        let _ = normalize_mime(text, false);

        let offered: Vec<String> = text.lines().take(8).map(str::to_owned).collect();
        let hint = data.split_first().map(|(_, rest)| rest);
        let _ = is_secret_offer(&offered, hint);
        let _ = is_secret_offer(&offered, None);
        let _ = engine.prepare_outbound(&offered, hint, MIME_TEXT_UTF8, data.to_vec(), now);
    }

    let mime = match data.first().map(|byte| byte % 3) {
        Some(0) => MIME_TEXT_UTF8,
        Some(1) => MIME_PNG,
        _ => std::str::from_utf8(data).unwrap_or(MIME_TEXT_UTF8),
    };
    let payload = data.get(1..).unwrap_or(&[]);
    let digest: [u8; 32] = Sha256::digest(payload).into();
    let _ = engine.check_incoming_offer(
        ClipboardPolicy::Both,
        REMOTE_ID,
        mime,
        &digest,
        payload.len(),
        now,
    );
    let _ = engine.accept_inbound(
        InboundClipboard {
            peer_id: REMOTE_ID,
            policy: ClipboardPolicy::Both,
            origin_id: REMOTE_ID,
            mime_type: mime,
            expected_sha256: digest,
            bytes: payload.to_vec(),
        },
        now,
        0,
    );
});
