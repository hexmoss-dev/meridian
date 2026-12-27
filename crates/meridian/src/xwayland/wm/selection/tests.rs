use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

use super::{
    STRING_ATOM, giving_way, match_offered_mime, missing_mime_types, resolve_remote_targets,
    x11_time_before,
};

#[test]
fn the_read_stalled_longest_gives_way_once_past_the_bound() {
    let start = Instant::now();
    let now = start + Duration::from_secs(30);
    let stalled = Duration::from_secs(10);
    let ago = |seconds: u64| start + Duration::from_secs(30 - seconds);
    assert_eq!(
        giving_way([(1, ago(12)), (2, ago(30)), (3, ago(1))], now, stalled),
        Some(2)
    );
    assert_eq!(giving_way([(1, ago(9)), (2, ago(10))], now, stalled), None);
    assert_eq!(giving_way::<u32>([], now, stalled), None);
}

#[test]
fn x11_timestamp_comparison_handles_32bit_wraparound() {
    assert!(!x11_time_before(10, u32::MAX - 5));
    assert!(x11_time_before(u32::MAX - 5, 10));
    assert!(!x11_time_before(0, 10));
    assert!(!x11_time_before(100, 100));
    assert!(x11_time_before(99, 100));
}

#[test]
fn remote_targets_preserve_exact_mime_atom_and_alias_string_fallback() {
    let utf8 = 300;
    let text = 301;
    let literal_utf8 = 500;
    let literal_plain = 501;

    // X11 owner offering ONLY literal text/plain;charset=utf-8 keeps atom 500, not UTF8_STRING.
    let (mimes, remote) = resolve_remote_targets(
        &[(literal_utf8, Some("text/plain;charset=utf-8"))],
        utf8,
        text,
        STRING_ATOM,
    );
    assert_eq!(mimes, vec!["text/plain;charset=utf-8"]);
    assert_eq!(remote.get("text/plain;charset=utf-8"), Some(&literal_utf8));

    // X11 owner offering ONLY STRING aliases to text/plain using STRING_ATOM.
    let (mimes, remote) =
        resolve_remote_targets(&[(STRING_ATOM, Some("STRING"))], utf8, text, STRING_ATOM);
    assert_eq!(mimes, vec!["text/plain"]);
    assert_eq!(remote.get("text/plain"), Some(&STRING_ATOM));

    // When both STRING and literal text/plain are offered, exact literal wins over STRING.
    let (mimes, remote) = resolve_remote_targets(
        &[
            (STRING_ATOM, Some("STRING")),
            (literal_plain, Some("text/plain")),
        ],
        utf8,
        text,
        STRING_ATOM,
    );
    assert_eq!(mimes, vec!["text/plain"]);
    assert_eq!(remote.get("text/plain"), Some(&literal_plain));
}

#[test]
fn match_offered_mime_supports_literal_mime_and_legacy_text_aliases() {
    let utf8 = 300;
    let text = 301;
    let literal_utf8 = 500;
    let offered = vec!["text/plain;charset=utf-8".to_owned()];

    assert_eq!(
        match_offered_mime(&offered, utf8, None, utf8, text, STRING_ATOM).as_deref(),
        Some("text/plain;charset=utf-8")
    );
    assert_eq!(
        match_offered_mime(
            &offered,
            literal_utf8,
            Some("text/plain;charset=utf-8"),
            utf8,
            text,
            STRING_ATOM
        )
        .as_deref(),
        Some("text/plain;charset=utf-8")
    );
    assert_eq!(
        match_offered_mime(
            &offered,
            STRING_ATOM,
            Some("STRING"),
            utf8,
            text,
            STRING_ATOM
        )
        .as_deref(),
        Some("text/plain;charset=utf-8")
    );
    assert_eq!(
        match_offered_mime(&offered, text, None, utf8, text, STRING_ATOM).as_deref(),
        Some("text/plain;charset=utf-8")
    );
}

#[test]
fn atom_cache_stops_interning_once_limit_is_reached() {
    let mut interned = HashMap::new();
    for index in 0..2046_u32 {
        interned.insert(format!("application/x-cached-{index}"), index + 100);
    }
    let batch: Vec<String> = (0..10)
        .map(|index| format!("application/x-fresh-{index}"))
        .collect();
    let to_intern = missing_mime_types(&interned, interned.len(), &batch);
    assert_eq!(
        to_intern.len(),
        2,
        "atom cache must cap interning at 2048 total cached atoms"
    );
}
