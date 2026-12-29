use super::*;

#[test]
fn the_picture_is_held_then_fades_away() {
    let started = Instant::now();
    let fade = ThemeFade::held(Vec::new(), Vec::new(), HOLD, 1.0, started);
    assert_eq!(fade.alpha(started + HOLD / 2), Some(1.0));
    let fading = fade
        .alpha(started + HOLD + Duration::from_millis(150))
        .unwrap();
    assert!(fading > 0.0 && fading < 0.5, "{fading}");
    assert_eq!(fade.alpha(started + HOLD + Duration::from_secs(2)), None);
}

#[test]
fn a_picture_turns_back_as_far_as_its_display_turned() {
    assert_eq!(
        turned(Transform::Normal, Transform::_90),
        Some(Transform::_90)
    );
    assert_eq!(
        turned(Transform::_90, Transform::Normal),
        Some(Transform::_270)
    );
    assert_eq!(
        turned(Transform::_270, Transform::_90),
        Some(Transform::_180)
    );
    assert_eq!(turned(Transform::Flipped, Transform::_90), None);
}

#[test]
fn only_what_apps_draw_differently_fades() {
    let look = Look::default();
    assert!(restyled(
        &look,
        &Look {
            dark: true,
            ..look.clone()
        }
    ));
    assert!(!restyled(
        &look,
        &Look {
            cursor_size: 48,
            ..look.clone()
        }
    ));
    assert!(restyled(
        &look,
        &Look {
            surface_tint: 0.0,
            ..look.clone()
        }
    ));
    assert!(!restyled(
        &Look {
            surface_tint: 0.05,
            ..look.clone()
        },
        &Look {
            surface_tint: 0.12,
            ..look.clone()
        }
    ));
    assert!(restyled(
        &look,
        &Look {
            glass_tint: 0.08,
            ..look.clone()
        }
    ));
    assert!(!restyled(
        &Look {
            glass_tint: 0.05,
            ..look.clone()
        },
        &Look {
            glass_tint: 0.12,
            ..look.clone()
        }
    ));
    assert!(restyled(
        &look,
        &Look {
            colored_window_buttons: false,
            ..look.clone()
        }
    ));
    assert!(!restyled(
        &look,
        &Look {
            corner_scale: 2.0,
            ..look.clone()
        }
    ));
}

#[test]
fn style_silent_deduplicates_caps_and_prunes_disconnected_clients() {
    use std::{os::unix::net::UnixStream, sync::Arc};

    use wayland_server::backend::{ClientData, DisconnectReason};

    use crate::state::MAX_STYLE_SILENT;

    struct DummyClient;
    impl ClientData for DummyClient {
        fn initialized(&self, _: ClientId) {}
        fn disconnected(&self, _: ClientId, _: DisconnectReason) {}
    }

    let (mut event_loop, mut state, _output) = crate::state::tests::headless_state();
    let mut peers = Vec::new();
    let mut clients = Vec::new();
    let mut ids = Vec::new();
    for _ in 0..(MAX_STYLE_SILENT + 20) {
        let (server, peer) = UnixStream::pair().expect("socket pair");
        let client = state
            .display
            .insert_client(server, Arc::new(DummyClient))
            .expect("insert client");
        ids.push(client.id());
        clients.push(client);
        peers.push(peer);
    }

    // Add duplicate entries and exceed MAX_STYLE_SILENT.
    let now = Instant::now();
    let mut awaited = ids.clone();
    awaited.push(ids[0].clone());
    awaited.push(ids[1].clone());
    let fade = ThemeFade::held(Vec::new(), awaited, HOLD, 1.0, now);
    state.shell.keep_silent(Some(fade));
    assert_eq!(state.shell.style_silent.len(), MAX_STYLE_SILENT);

    // Repeating keep_silent with existing IDs must not create duplicates.
    let repeat = ThemeFade::held(
        Vec::new(),
        vec![state.shell.style_silent[0].clone()],
        HOLD,
        1.0,
        now,
    );
    state.shell.keep_silent(Some(repeat));
    assert_eq!(state.shell.style_silent.len(), MAX_STYLE_SILENT);

    // Disconnecting a client causes clients_in_sight / prune_dead_style_silent to drop it.
    let doomed_idx = ids.len() - 1;
    let doomed_id = ids[doomed_idx].clone();
    let survivor_id = ids[doomed_idx - 1].clone();
    assert!(state.shell.style_silent.contains(&doomed_id));
    assert!(state.shell.style_silent.contains(&survivor_id));

    clients[doomed_idx].kill(
        &state.display,
        wayland_server::backend::protocol::ProtocolError {
            code: 0,
            object_id: 1,
            object_interface: "wl_display".to_owned(),
            message: "disconnect".to_owned(),
        },
    );
    drop(peers.pop());
    let _ = state.display.flush_clients();
    event_loop
        .dispatch(Some(Duration::from_millis(10)), &mut state)
        .expect("dispatch disconnect");
    let _ = state.clients_in_sight();

    assert!(
        !state.shell.style_silent.contains(&doomed_id),
        "disconnected client must be pruned from style_silent"
    );
    assert!(
        state.shell.style_silent.contains(&survivor_id),
        "live silent client must remain in style_silent"
    );
    drop(peers);
}
