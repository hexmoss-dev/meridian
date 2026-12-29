use std::collections::HashMap;

use zbus::{OwnedVariant, Variant};

use super::*;

fn ov<T>(val: T) -> OwnedVariant
where
    Variant<'static>: From<T>,
{
    Variant::from(val).try_into().expect("owned value")
}

#[test]
fn take_in_drops_unknown_keys_and_bounds_metadata_values() {
    let mut props = Properties::new();
    let mut incoming = Properties::new();
    for i in 0..1_000 {
        incoming.insert(format!("x-bogus-{i}"), ov("A".repeat(256)));
    }
    let mut meta: HashMap<String, OwnedVariant> = HashMap::new();
    meta.insert("xesam:title".to_owned(), ov("T".repeat(16 * 1024)));
    meta.insert(
        "mpris:artUrl".to_owned(),
        ov(format!("https://example.invalid/{}", "a".repeat(8192))),
    );
    meta.insert(
        "xesam:artist".to_owned(),
        ov(vec!["Artist".repeat(200); 200]),
    );
    for i in 0..500 {
        meta.insert(format!("x-meta-bogus-{i}"), ov("B".repeat(256)));
    }
    incoming.insert("Metadata".to_owned(), ov(meta));
    incoming.insert("PlaybackStatus".to_owned(), ov("Playing"));

    take_in(&mut props, incoming, &[]);

    assert!(
        props.len() <= 12,
        "unknown player keys must be dropped at ingest, retained {} keys",
        props.len()
    );
    let stored_meta = bus::get::<Properties>(&props, "Metadata").expect("Metadata retained");
    assert!(
        stored_meta.len() <= 5,
        "unknown metadata keys must be dropped at ingest, retained {} keys",
        stored_meta.len()
    );
    let title = bus::get::<String>(&stored_meta, "xesam:title").expect("title retained");
    assert!(
        title.len() <= super::super::MAX_TEXT_BYTES,
        "title must be bounded at ingest, got {} bytes",
        title.len()
    );
    assert!(
        !stored_meta.contains_key("mpris:artUrl"),
        "oversized artUrl must be dropped at ingest"
    );
    let artists = bus::get::<Vec<String>>(&stored_meta, "xesam:artist").expect("artist retained");
    let total_artist_bytes: usize = artists.iter().map(String::len).sum();
    assert!(
        total_artist_bytes <= super::super::MAX_TEXT_BYTES,
        "artist list must be bounded at ingest, got {total_artist_bytes} bytes"
    );
}
