//! Wire protocol frames and transfer offer path/link/label sanitizers.

#![no_main]

use libfuzzer_sys::fuzz_target;
use meridian_connect::{
    protocol::Frame,
    transfer::{
        is_valid_transfer_id, sanitize_label, sanitize_relative_path, validate_link_payload,
    },
};

fuzz_target!(|data: &[u8]| {
    let Some((&kind, payload)) = data.split_first() else {
        return;
    };

    if let Ok(frame) = Frame::decode(kind, payload) {
        if let Frame::TransferOffer(offer) = &frame {
            let _ = is_valid_transfer_id(&offer.transfer_id);
            let _ = sanitize_label(&offer.title, 64);
            for entry in &offer.entries {
                let _ = sanitize_relative_path(&entry.relative_path);
            }
            let _ = validate_link_payload(offer.link_url.as_deref(), offer.link_text.as_deref());
        }
        if let Ok((enc_kind, enc_payload)) = frame.encode() {
            let _ = Frame::decode(enc_kind, &enc_payload);
        }
    }

    if let Ok(text) = std::str::from_utf8(payload) {
        let _ = is_valid_transfer_id(text);
        let _ = sanitize_label(text, 64);
        let _ = sanitize_relative_path(text);
        let (first, second) = text.split_once('\0').unwrap_or((text, ""));
        let _ = validate_link_payload(
            (!first.is_empty()).then_some(first),
            (!second.is_empty()).then_some(second),
        );
    }
});
