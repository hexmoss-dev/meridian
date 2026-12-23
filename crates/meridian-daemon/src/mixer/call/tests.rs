use super::*;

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
        (100_u32, (Some(500), None, Some("org.example.Voice"))),
        (101_u32, (Some(600), None, Some("chat-client"))),
        (102_u32, (Some(600), None, Some("chat-client"))),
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
    let clients = HashMap::from([(103_u32, (Some(700), None, Some("hfp-caller")))]);
    let lookup = |id: u32| nodes.get(&id).map(|(facts, running)| (facts, *running));
    let client_lookup = |id: u32| clients.get(&id).copied();
    let hfp_now = HashSet::from([10_u32]);
    let rec_ids = [(1, false), (5, false)];
    let rec_links = [(1, 5)];

    let mut prev_hfp = HashSet::new();
    let mut preexisting = HashSet::new();
    let devs_with_rec = hfp_devices_with_recording(&rec_ids, &rec_links, &lookup, &hfp_now);
    update_preexisting_hfp_in(&mut prev_hfp, &mut preexisting, &hfp_now, &devs_with_rec);
    assert_eq!(preexisting, HashSet::new());
    let autoswitched = call_clients_in(
        &rec_ids,
        &rec_links,
        &lookup,
        client_lookup,
        &hfp_now,
        &preexisting,
    );
    assert_eq!(autoswitched.len(), 1);
    assert_eq!(autoswitched[0].pid, Some(700));

    // Entered HFP with zero recording streams, so preexisting manual HFP is
    // excluded from autoswitched-call detection.
    let mut prev_hfp = HashSet::new();
    let mut preexisting = HashSet::new();
    update_preexisting_hfp_in(&mut prev_hfp, &mut preexisting, &hfp_now, &HashSet::new());
    assert!(preexisting.contains(&10));
    let manual_hfp = call_clients_in(
        &rec_ids,
        &rec_links,
        &lookup,
        client_lookup,
        &hfp_now,
        &preexisting,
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
    let clients = HashMap::from([(104_u32, (Some(800), None, Some("filtered-caller")))]);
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
