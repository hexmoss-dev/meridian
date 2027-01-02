use super::*;

fn at(ms: u64) -> Instant {
    thread_local!(static START: Instant = Instant::now());
    START.with(|start| *start + Duration::from_millis(ms))
}

fn native_client(pid: u32, app: &str) -> ClientFacts<'_> {
    ClientFacts {
        sec_pid: Some(pid),
        app_pid: Some(pid),
        pulse_proxy: false,
        sandboxed: None,
        app_id: Some(app),
    }
}

#[test]
fn bluez_headset_profile_matches_hfp_hsp_and_bap_duplex_only() {
    assert!(is_bluez_headset_profile_name(
        Some("bluez5"),
        Some("headset-head-unit")
    ));
    assert!(is_bluez_headset_profile_name(
        Some("bluez5"),
        Some("headset-head-unit-cvsd")
    ));
    assert!(is_bluez_headset_profile_name(
        Some("bluez5"),
        Some("bap-duplex")
    ));
    assert!(!is_bluez_headset_profile_name(
        Some("bluez5"),
        Some("a2dp-sink-aac")
    ));
    assert!(!is_bluez_headset_profile_name(
        Some("alsa"),
        Some("headset-head-unit")
    ));
    assert!(!is_bluez_headset_profile_name(Some("bluez5"), None));
}

#[test]
fn call_detection_matches_explicit_role_and_same_pid_full_duplex() {
    let nodes = HashMap::from([
        (
            1_u32,
            (
                NodeFacts {
                    media_class: SOURCE.to_owned(),
                    device: Some(10),
                    ..NodeFacts::default()
                },
                true,
            ),
        ),
        (
            2_u32,
            (
                NodeFacts {
                    media_class: PLAYING.to_owned(),
                    media_role: Some("Communication".to_owned()),
                    client: Some(100),
                    app_id: Some("org.example.Voice".to_owned()),
                    ..NodeFacts::default()
                },
                true,
            ),
        ),
        (
            3_u32,
            (
                NodeFacts {
                    media_class: PLAYING.to_owned(),
                    client: Some(101),
                    app_id: Some("chat-client".to_owned()),
                    ..NodeFacts::default()
                },
                true,
            ),
        ),
        (
            4_u32,
            (
                NodeFacts {
                    media_class: RECORDING.to_owned(),
                    client: Some(102),
                    app_id: Some("chat-client".to_owned()),
                    ..NodeFacts::default()
                },
                true,
            ),
        ),
    ]);
    let clients = HashMap::from([
        (100_u32, native_client(500, "org.example.Voice")),
        (101_u32, native_client(600, "chat-client")),
        (102_u32, native_client(600, "chat-client")),
    ]);
    let lookup = |id: u32| nodes.get(&id).map(|(facts, running)| (facts, *running));
    let client_lookup = |id: u32| clients.get(&id).copied();

    let role_only = call_clients_in(
        &[(1, false), (2, false)],
        &[],
        &lookup,
        client_lookup,
        &HashSet::new(),
        &HashSet::new(),
    );
    assert_eq!(role_only.len(), 1);
    assert_eq!(role_only[0].pid, Some(500));

    // Two PipeWire clients sharing PID 600 (one playing, one recording).
    let duplex = call_clients_in(
        &[(1, false), (3, false), (4, false)],
        &[(1, 4)],
        &lookup,
        client_lookup,
        &HashSet::new(),
        &HashSet::new(),
    );
    assert_eq!(duplex.len(), 1);
    assert_eq!(duplex[0].pid, Some(600));
}

#[test]
fn call_detection_distinguishes_autoswitched_hfp_from_preexisting_hfp() {
    let nodes = HashMap::from([
        (
            1_u32,
            (
                NodeFacts {
                    media_class: SOURCE.to_owned(),
                    device: Some(10),
                    ..NodeFacts::default()
                },
                true,
            ),
        ),
        (
            5_u32,
            (
                NodeFacts {
                    media_class: RECORDING.to_owned(),
                    client: Some(103),
                    app_id: Some("hfp-caller".to_owned()),
                    ..NodeFacts::default()
                },
                true,
            ),
        ),
    ]);
    let clients = HashMap::from([(103_u32, native_client(700, "hfp-caller"))]);
    let lookup = |id: u32| nodes.get(&id).map(|(facts, running)| (facts, *running));
    let client_lookup = |id: u32| clients.get(&id).copied();
    let hfp_now = HashSet::from([10_u32]);
    let rec_ids = [(1, false), (5, false)];
    let rec_links = [(1, 5)];

    let mut tracker = HfpTracker::default();
    let devs_with_rec = hfp_devices_with_recording(&rec_ids, &rec_links, &lookup, &hfp_now);
    let has_rec = has_recording_stream_in(&rec_ids, &rec_links, &lookup);
    tracker.update(&hfp_now, &devs_with_rec, has_rec, at(1_000));
    assert_eq!(tracker.preexisting(), &HashSet::new());
    let autoswitched = call_clients_in(
        &rec_ids,
        &rec_links,
        &lookup,
        client_lookup,
        &hfp_now,
        tracker.preexisting(),
    );
    assert_eq!(autoswitched.len(), 1);
    assert_eq!(autoswitched[0].pid, Some(700));

    // Entered HFP with zero recording streams and stayed idle past the relink
    // window, so preexisting manual HFP is excluded from autoswitched calls.
    let mut manual_tracker = HfpTracker::default();
    manual_tracker.update(&hfp_now, &HashSet::new(), false, at(1_000));
    manual_tracker.update(
        &hfp_now,
        &devs_with_rec,
        has_rec,
        at(1_000) + HFP_RELINK_WINDOW,
    );
    assert!(manual_tracker.preexisting().contains(&10));
    let manual_hfp = call_clients_in(
        &rec_ids,
        &rec_links,
        &lookup,
        client_lookup,
        &hfp_now,
        manual_tracker.preexisting(),
    );
    assert_eq!(manual_hfp, []);
}

#[test]
fn hfp_graph_traverses_link_group_filter_chain_to_headset_source() {
    let nodes = HashMap::from([
        (
            1_u32,
            (
                NodeFacts {
                    media_class: SOURCE.to_owned(),
                    device: Some(10),
                    ..NodeFacts::default()
                },
                true,
            ),
        ),
        (
            2_u32,
            (
                NodeFacts {
                    media_class: "Stream/Input/Audio/Internal".to_owned(),
                    link_group: Some("rnnoise".to_owned()),
                    ..NodeFacts::default()
                },
                true,
            ),
        ),
        (
            3_u32,
            (
                NodeFacts {
                    media_class: SOURCE.to_owned(),
                    link_group: Some("rnnoise".to_owned()),
                    ..NodeFacts::default()
                },
                true,
            ),
        ),
        (
            4_u32,
            (
                NodeFacts {
                    media_class: RECORDING.to_owned(),
                    client: Some(104),
                    app_id: Some("filtered-caller".to_owned()),
                    ..NodeFacts::default()
                },
                true,
            ),
        ),
    ]);
    let clients = HashMap::from([(104_u32, native_client(800, "filtered-caller"))]);
    let lookup = |id: u32| nodes.get(&id).map(|(facts, running)| (facts, *running));
    let client_lookup = |id: u32| clients.get(&id).copied();
    let hfp_now = HashSet::from([10_u32]);
    let node_ids = [(1, false), (2, false), (3, false), (4, false)];
    let links = [(1, 2), (3, 4)];

    let found = hfp_devices_with_recording(&node_ids, &links, &lookup, &hfp_now);
    assert_eq!(found, HashSet::from([10_u32]));
    let detected = call_clients_in(
        &node_ids,
        &links,
        &lookup,
        client_lookup,
        &hfp_now,
        &HashSet::new(),
    );
    assert_eq!(detected.len(), 1);
    assert_eq!(detected[0].pid, Some(800));
}

fn stream_node(class: &str, client: u32, app_id: Option<&str>) -> (NodeFacts, bool) {
    (
        NodeFacts {
            media_class: class.to_owned(),
            client: Some(client),
            app_id: app_id.map(str::to_owned),
            ..NodeFacts::default()
        },
        true,
    )
}

fn source_node(device: Option<u32>) -> (NodeFacts, bool) {
    (
        NodeFacts {
            media_class: SOURCE.to_owned(),
            device,
            ..NodeFacts::default()
        },
        true,
    )
}

fn pulse_client(sec_pid: u32, app_pid: Option<u32>, app: &str) -> ClientFacts<'_> {
    ClientFacts {
        sec_pid: Some(sec_pid),
        app_pid,
        pulse_proxy: true,
        sandboxed: None,
        app_id: Some(app),
    }
}

#[test]
fn pulse_proxy_clients_do_not_collapse_onto_shared_sec_pid() {
    let nodes = HashMap::from([
        (1_u32, source_node(None)),
        (2_u32, stream_node(PLAYING, 101, Some("music-player"))),
        (3_u32, stream_node(RECORDING, 102, Some("voice-notes"))),
        (4_u32, stream_node(PLAYING, 103, None)),
        (5_u32, stream_node(RECORDING, 104, None)),
        (6_u32, stream_node(PLAYING, 105, Some("pa-call"))),
        (7_u32, stream_node(RECORDING, 106, Some("pa-call"))),
        (8_u32, stream_node(RECORDING, 103, None)),
    ]);
    let pulse_pid = 1000;
    let clients = HashMap::from([
        (101_u32, pulse_client(pulse_pid, Some(2001), "music-player")),
        (102_u32, pulse_client(pulse_pid, Some(2002), "voice-notes")),
        (103_u32, pulse_client(pulse_pid, None, "pa-anon-a")),
        (104_u32, pulse_client(pulse_pid, None, "pa-anon-b")),
        (105_u32, pulse_client(pulse_pid, Some(2003), "pa-call")),
        (106_u32, pulse_client(pulse_pid, Some(2003), "pa-call")),
    ]);
    let lookup = |id: u32| nodes.get(&id).map(|(facts, running)| (facts, *running));
    let client_lookup = |id: u32| clients.get(&id).copied();

    // Two unrelated PA apps sharing pipewire-pulse's sec_pid do not trigger a call.
    assert_eq!(
        call_clients_in(
            &[(1, false), (2, false), (3, false)],
            &[(1, 3)],
            &lookup,
            client_lookup,
            &HashSet::new(),
            &HashSet::new(),
        ),
        []
    );

    // Two PA apps missing application.process.id fall back to distinct client IDs.
    assert_eq!(
        call_clients_in(
            &[(1, false), (4, false), (5, false)],
            &[(1, 5)],
            &lookup,
            client_lookup,
            &HashSet::new(),
            &HashSet::new(),
        ),
        []
    );

    // One PA app doing full duplex uses its real app_pid, not pipewire-pulse's sec_pid.
    let pa_call = call_clients_in(
        &[(1, false), (6, false), (7, false)],
        &[(1, 7)],
        &lookup,
        client_lookup,
        &HashSet::new(),
        &HashSet::new(),
    );
    assert_eq!(pa_call.len(), 1);
    assert_eq!(pa_call[0].pid, Some(2003));

    // A single PA client without app_pid still triggers duplex via client.id.
    let same_client_duplex = call_clients_in(
        &[(1, false), (4, false), (8, false)],
        &[(1, 8)],
        &lookup,
        client_lookup,
        &HashSet::new(),
        &HashSet::new(),
    );
    assert_eq!(same_client_duplex.len(), 1);
    assert_eq!(same_client_duplex[0].pid, None);
}

#[test]
fn shared_sec_pid_with_distinct_app_pids_does_not_collapse_unrelated_clients() {
    let nodes = HashMap::from([
        (1_u32, source_node(None)),
        (2_u32, stream_node(PLAYING, 201, None)),
        (3_u32, stream_node(RECORDING, 202, None)),
        (4_u32, stream_node(PLAYING, 203, None)),
        (5_u32, stream_node(RECORDING, 204, None)),
    ]);
    let proxy = |app_pid| ClientFacts {
        sec_pid: Some(3000),
        app_pid,
        pulse_proxy: false,
        sandboxed: None,
        app_id: None,
    };
    let clients = HashMap::from([
        (201_u32, proxy(Some(4001))),
        (202_u32, proxy(Some(4002))),
        (203_u32, proxy(None)),
        (204_u32, proxy(None)),
    ]);
    let lookup = |id: u32| nodes.get(&id).map(|(facts, running)| (facts, *running));
    let client_lookup = |id: u32| clients.get(&id).copied();

    let detected = call_clients_in(
        &[(1, false), (2, false), (3, false), (4, false), (5, false)],
        &[(1, 3), (1, 5)],
        &lookup,
        client_lookup,
        &HashSet::new(),
        &HashSet::new(),
    );
    assert_eq!(detected, []);
}

#[test]
fn sandboxed_clients_group_by_app_id_and_never_collide_on_container_pid() {
    let nodes = HashMap::from([
        (1_u32, source_node(None)),
        (2_u32, stream_node(PLAYING, 301, None)),
        (3_u32, stream_node(RECORDING, 302, None)),
        (4_u32, stream_node(PLAYING, 303, None)),
        (5_u32, stream_node(RECORDING, 304, None)),
    ]);
    let boxed = |sec_pid, app_pid, app| ClientFacts {
        sec_pid: Some(sec_pid),
        app_pid: Some(app_pid),
        pulse_proxy: false,
        sandboxed: Some(app),
        app_id: Some(app),
    };
    let clients = HashMap::from([
        (301_u32, boxed(7001, 2, "org.example.SplitCall")),
        (302_u32, boxed(7002, 15, "org.example.SplitCall")),
        (303_u32, boxed(8001, 2, "org.example.Music")),
        (304_u32, boxed(8002, 2, "org.example.Recorder")),
    ]);
    let lookup = |id: u32| nodes.get(&id).map(|(facts, running)| (facts, *running));
    let client_lookup = |id: u32| clients.get(&id).copied();

    // Split-PID processes inside the same sandbox group as one duplex call.
    let split = call_clients_in(
        &[(1, false), (2, false), (3, false)],
        &[(1, 3)],
        &lookup,
        client_lookup,
        &HashSet::new(),
        &HashSet::new(),
    );
    assert_eq!(split.len(), 1);
    assert_eq!(split[0].sandboxed.as_deref(), Some("org.example.SplitCall"));

    // Distinct sandboxes sharing namespace PID 2 must not collapse into a call.
    assert_eq!(
        call_clients_in(
            &[(1, false), (4, false), (5, false)],
            &[(1, 5)],
            &lookup,
            client_lookup,
            &HashSet::new(),
            &HashSet::new(),
        ),
        []
    );
}

#[test]
fn hfp_autoswitch_race_before_source_link_is_not_marked_preexisting() {
    let hfp_now = HashSet::from([10_u32]);
    let clients = HashMap::from([(103_u32, native_client(700, "hfp-caller"))]);
    let client_lookup = |id: u32| clients.get(&id).copied();

    // Case 1: Recording stream already exists unlinked when Profile switches to HFP.
    let unlinked_nodes = HashMap::from([(
        5_u32,
        (
            NodeFacts {
                media_class: RECORDING.to_owned(),
                client: Some(103),
                app_id: Some("hfp-caller".to_owned()),
                ..NodeFacts::default()
            },
            false,
        ),
    )]);
    let unlinked_lookup = |id: u32| unlinked_nodes.get(&id).map(|(f, r)| (f, *r));
    let mut tracker = HfpTracker::default();
    let has_rec = has_recording_stream_in(&[(5, false)], &[], &unlinked_lookup);
    assert!(has_rec);
    tracker.update(&hfp_now, &HashSet::new(), has_rec, at(1_000));

    let linked_nodes = HashMap::from([
        (1_u32, source_node(Some(10))),
        (5_u32, stream_node(RECORDING, 103, Some("hfp-caller"))),
    ]);
    let linked_lookup = |id: u32| linked_nodes.get(&id).map(|(f, r)| (f, *r));
    let linked_ids = [(1, false), (5, false)];
    let linked_edges = [(1, 5)];
    let devs_with_rec =
        hfp_devices_with_recording(&linked_ids, &linked_edges, &linked_lookup, &hfp_now);
    tracker.update(
        &hfp_now,
        &devs_with_rec,
        true,
        at(1_000) + HFP_RELINK_WINDOW + Duration::from_secs(1),
    );
    assert!(!tracker.preexisting().contains(&10));
    let detected = call_clients_in(
        &linked_ids,
        &linked_edges,
        &linked_lookup,
        client_lookup,
        &hfp_now,
        tracker.preexisting(),
    );
    assert_eq!(detected.len(), 1);
    assert_eq!(detected[0].pid, Some(700));

    // Case 2: Profile arrives before the recording node appears, then relinks inside the window.
    let mut race_tracker = HfpTracker::default();
    race_tracker.update(&hfp_now, &HashSet::new(), false, at(1_000));
    race_tracker.update(&hfp_now, &devs_with_rec, true, at(1_300));
    assert!(!race_tracker.preexisting().contains(&10));
    assert_eq!(
        call_clients_in(
            &linked_ids,
            &linked_edges,
            &linked_lookup,
            client_lookup,
            &hfp_now,
            race_tracker.preexisting(),
        )
        .len(),
        1
    );

    // Case 3: Sink-monitor capture streams do not count as microphone recordings.
    let monitor_nodes = HashMap::from([(
        9_u32,
        (
            NodeFacts {
                media_class: RECORDING.to_owned(),
                capture_sink: true,
                ..NodeFacts::default()
            },
            true,
        ),
    )]);
    let monitor_lookup = |id: u32| monitor_nodes.get(&id).map(|(f, r)| (f, *r));
    assert!(!has_recording_stream_in(
        &[(9, false)],
        &[],
        &monitor_lookup
    ));
}

#[test]
fn call_client_label_formats_app_and_pid_variants() {
    assert_eq!(
        CallClient {
            pid: Some(42),
            sandboxed: Some("org.example.Box".to_owned()),
            app_id: Some("ignored".to_owned()),
        }
        .label(),
        "org.example.Box (pid 42)"
    );
    assert_eq!(
        CallClient {
            pid: None,
            sandboxed: None,
            app_id: Some("voice".to_owned()),
        }
        .label(),
        "voice"
    );
    assert_eq!(
        CallClient {
            pid: Some(7),
            sandboxed: None,
            app_id: None,
        }
        .label(),
        "pid 7"
    );
    assert_eq!(CallClient::default().label(), UNKNOWN_APP);
}

fn ignored_call_nodes() -> HashMap<u32, (NodeFacts, bool)> {
    let internal = "Stream/Input/Audio/Internal".to_owned();
    let comm = Some("Communication".to_owned());
    HashMap::from([
        (1, source_node(Some(10))),
        (
            2,
            (
                NodeFacts {
                    media_class: internal.clone(),
                    bluez5_loopback: true,
                    client: Some(100),
                    ..NodeFacts::default()
                },
                true,
            ),
        ),
        (
            3,
            (
                NodeFacts {
                    media_class: internal.clone(),
                    name: Some("bluez_capture_internal.10".to_owned()),
                    client: Some(100),
                    ..NodeFacts::default()
                },
                true,
            ),
        ),
        (
            4,
            (
                NodeFacts {
                    media_class: RECORDING.to_owned(),
                    media_role: comm.clone(),
                    client: Some(101),
                    ..NodeFacts::default()
                },
                false,
            ),
        ),
        (
            5,
            (
                NodeFacts {
                    media_class: RECORDING.to_owned(),
                    media_role: comm,
                    client: Some(102),
                    ..NodeFacts::default()
                },
                true,
            ),
        ),
        (
            6,
            (
                NodeFacts {
                    media_class: internal,
                    link_group: Some("chain".to_owned()),
                    client: Some(103),
                    ..NodeFacts::default()
                },
                true,
            ),
        ),
        (
            7,
            (
                NodeFacts {
                    media_class: RECORDING.to_owned(),
                    ..NodeFacts::default()
                },
                false,
            ),
        ),
        (
            8,
            (
                NodeFacts {
                    media_class: SOURCE.to_owned(),
                    link_group: Some("chain".to_owned()),
                    ..NodeFacts::default()
                },
                true,
            ),
        ),
    ])
}

#[test]
fn bluez_internal_own_suspended_and_non_recording_nodes_are_ignored() {
    let nodes = ignored_call_nodes();
    let clients = HashMap::from([
        (100_u32, native_client(500, "loopback")),
        (101_u32, native_client(501, "paused-call")),
        (102_u32, native_client(502, "own-daemon")),
        (103_u32, native_client(503, "filter")),
    ]);
    let lookup = |id: u32| nodes.get(&id).map(|(f, r)| (f, *r));
    let client_lookup = |id: u32| clients.get(&id).copied();
    let hfp_now = HashSet::from([10_u32]);

    let ids = [
        (1, false),
        (2, false),
        (3, false),
        (4, false),
        (5, true),
        (6, false),
        (8, false),
    ];
    let links = [(1, 2), (1, 3), (1, 4), (1, 5), (1, 6), (8, 5)];
    assert!(hfp_devices_with_recording(&ids, &links, &lookup, &hfp_now).is_empty());
    assert_eq!(
        call_clients_in(
            &ids,
            &links,
            &lookup,
            client_lookup,
            &hfp_now,
            &HashSet::new()
        ),
        []
    );
    assert!(!has_recording_stream_in(
        &[(2, false), (3, false)],
        &[(1, 2), (1, 3)],
        &lookup
    ));
    assert!(has_recording_stream_in(&[(7, false)], &[(1, 2)], &lookup));
}

#[test]
fn hfp_tracker_clears_pending_on_recording_and_forgets_removed_device() {
    let hfp_now = HashSet::from([10_u32]);

    // Idle HFP past window promotes to preexisting; remove clears all tracking.
    let mut tracker = HfpTracker::default();
    tracker.update(&hfp_now, &HashSet::new(), false, at(1_000));
    tracker.update(&hfp_now, &HashSet::new(), false, at(1_500));
    tracker.update(
        &hfp_now,
        &HashSet::new(),
        false,
        at(1_000) + HFP_RELINK_WINDOW,
    );
    assert!(tracker.preexisting().contains(&10));
    tracker.remove(10);
    assert!(!tracker.preexisting().contains(&10));

    // Unlinked recording stream alone clears pending_preexisting.
    let mut unlinked = HfpTracker::default();
    unlinked.update(&hfp_now, &HashSet::new(), false, at(1_000));
    unlinked.update(&hfp_now, &HashSet::new(), true, at(1_500));
    unlinked.update(
        &hfp_now,
        &HashSet::new(),
        false,
        at(1_000) + HFP_RELINK_WINDOW + Duration::from_secs(1),
    );
    assert!(!unlinked.preexisting().contains(&10));

    // Device-linked recording alone clears pending_preexisting.
    let mut linked = HfpTracker::default();
    linked.update(&hfp_now, &HashSet::new(), false, at(1_000));
    linked.update(&hfp_now, &hfp_now, false, at(1_500));
    linked.update(
        &hfp_now,
        &HashSet::new(),
        false,
        at(1_000) + HFP_RELINK_WINDOW + Duration::from_secs(1),
    );
    assert!(!linked.preexisting().contains(&10));
}

#[test]
fn effective_client_pid_preserves_unshared_sec_pid_for_native_and_sandboxed_clients() {
    let comm_node = |client| {
        (
            NodeFacts {
                media_class: PLAYING.to_owned(),
                media_role: Some("Communication".to_owned()),
                client: Some(client),
                ..NodeFacts::default()
            },
            true,
        )
    };
    let nodes = HashMap::from([(2_u32, comm_node(201)), (3_u32, comm_node(202))]);
    let clients = HashMap::from([
        (
            201_u32,
            ClientFacts {
                sec_pid: Some(555),
                app_id: Some("native-no-app-pid"),
                ..ClientFacts::default()
            },
        ),
        (
            202_u32,
            ClientFacts {
                sec_pid: Some(777),
                app_pid: Some(2),
                sandboxed: Some("org.example.BoxCall"),
                app_id: Some("org.example.BoxCall"),
                ..ClientFacts::default()
            },
        ),
    ]);
    let lookup = |id: u32| nodes.get(&id).map(|(f, r)| (f, *r));
    let found = call_clients_in(
        &[(2, false), (3, false)],
        &[],
        &lookup,
        |id| clients.get(&id).copied(),
        &HashSet::new(),
        &HashSet::new(),
    );
    assert_eq!(found.len(), 2);
    assert_eq!(found[0].pid, Some(555));
    assert_eq!(found[1].pid, Some(777));
}
