//! Virtual gamepad helper wire protocol: handshake framing, capability
//! validation, name sanitization, and fixed-size input/rumble frames.

#![no_main]

use std::io::Cursor;

use libfuzzer_sys::fuzz_target;
use meridian_stream::uinput_protocol::{
    EVENT_BYTES, RUMBLE_BYTES, decode_event, decode_rumble, read_handshake, sanitize_pad_name,
    validate_pad,
};

fuzz_target!(|data: &[u8]| {
    let mut cursor = Cursor::new(data);
    if let Ok(config) = read_handshake(&mut cursor) {
        let _ = validate_pad(&config);
    }

    if let Ok(bytes) = <[u8; EVENT_BYTES]>::try_from(&data[..data.len().min(EVENT_BYTES)]) {
        let _ = decode_event(bytes);
    }
    if let Ok(bytes) = <[u8; RUMBLE_BYTES]>::try_from(&data[..data.len().min(RUMBLE_BYTES)]) {
        let _ = decode_rumble(bytes);
    }

    if let Ok(text) = std::str::from_utf8(data) {
        let _ = sanitize_pad_name(text);
    }
});
