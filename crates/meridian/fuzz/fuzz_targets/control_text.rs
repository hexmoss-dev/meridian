//! Control socket command tokenization, parsing, and bounded regex compilation.

#![no_main]

use libfuzzer_sys::fuzz_target;
use meridian::control::{Pattern, text};

fuzz_target!(|data: &[u8]| {
    let Ok(line) = std::str::from_utf8(data) else {
        return;
    };

    let words = text::split(line);
    let _ = text::parse(&words, &|_| Vec::new());

    if let Ok(pattern) = Pattern::compile(line) {
        let _ = pattern.is_match(line);
    }
});
