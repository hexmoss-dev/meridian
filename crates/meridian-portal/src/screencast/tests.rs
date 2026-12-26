use std::time::Duration;

use super::{
    MAX_RESTORE_TARGETS, MAX_STREAMS_PER_SESSION, RestoreEntry, await_stream_ready, restore,
    restore_data, restore_targets, screen_title, valid_stream_node, validate_stream_count,
};
use crate::portal::{Properties, Response};
use zbus::zvariant::Value;

#[test]
fn restore_data_is_read_as_it_was_written() {
    let entries: Vec<RestoreEntry> = vec![(2, "7".into(), "org.example.App".into(), "Red".into())];
    let options = Properties::from([(
        "restore_data".to_owned(),
        restore(Value::from(entries.clone())),
    )]);
    assert_eq!(
        restore_data::<Vec<RestoreEntry>>(&options),
        Some(entries.clone())
    );
    let options = Properties::from([(
        "restore_data".to_owned(),
        restore(Value::from((3u32, true, entries.clone()))),
    )]);
    assert_eq!(
        restore_data::<(u32, bool, Vec<RestoreEntry>)>(&options),
        Some((3, true, entries))
    );
}

#[test]
fn oversized_restore_targets_are_rejected_while_valid_counts_pass() {
    let make = |count: usize| -> Vec<RestoreEntry> {
        (0..count)
            .map(|i| {
                (
                    1,
                    format!("DP-{i}"),
                    "org.example.App".to_owned(),
                    format!("Display {i}"),
                )
            })
            .collect()
    };
    assert_eq!(
        restore_targets(make(MAX_RESTORE_TARGETS)).len(),
        MAX_RESTORE_TARGETS
    );
    assert!(
        restore_targets(make(MAX_RESTORE_TARGETS + 1)).is_empty(),
        "oversized restore_data must be rejected"
    );
}

#[test]
fn a_screen_goes_by_its_make_and_model_or_its_connector() {
    assert_eq!(
        screen_title("Dell Inc. - DELL U2720Q - DP-1", "DP-1"),
        "Dell Inc. DELL U2720Q"
    );
    assert_eq!(screen_title(" -  - HEADLESS-1", "HEADLESS-1"), "HEADLESS-1");
    assert_eq!(screen_title("", "eDP-1"), "eDP-1");
}

#[test]
fn valid_stream_node_rejects_missing_and_any_ids() {
    assert!(!valid_stream_node(None));
    assert!(!valid_stream_node(Some(pipewire::constants::ID_ANY)));
    assert!(valid_stream_node(Some(42)));
}

#[test]
fn validate_stream_count_caps_multi_stream_requests() {
    assert_eq!(validate_stream_count(MAX_STREAMS_PER_SESSION), Ok(()));
    assert_eq!(
        validate_stream_count(MAX_STREAMS_PER_SESSION + 1),
        Err(Response::Other)
    );
}

#[test]
fn await_stream_ready_returns_false_on_timeout() {
    let mut event_loop = meridian_loop::Loop::new().expect("loop");
    let result = std::rc::Rc::new(std::cell::Cell::new(None));
    let done = std::rc::Rc::clone(&result);
    meridian_loop::spawn(async move {
        let ready =
            await_stream_ready(std::future::pending::<bool>(), Duration::from_millis(20)).await;
        done.set(Some(ready));
    });
    event_loop.turn_until(|| result.get().is_some());
    assert_eq!(result.get(), Some(false));
}
