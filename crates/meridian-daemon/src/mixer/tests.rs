use super::*;

fn profile(index: i32, name: &str, priority: i32, available: u32) -> Object {
    Object {
        type_: spa::SPA_TYPE_OBJECT_ParamProfile,
        id: spa::SPA_PARAM_EnumProfile,
        properties: vec![
            property(spa::SPA_PARAM_PROFILE_index, Value::Int(index)),
            property(spa::SPA_PARAM_PROFILE_name, Value::String(name.to_owned())),
            property(
                spa::SPA_PARAM_PROFILE_description,
                Value::String(format!("The {name}")),
            ),
            property(spa::SPA_PARAM_PROFILE_priority, Value::Int(priority)),
            property(
                spa::SPA_PARAM_PROFILE_available,
                Value::Id(pipewire::spa::utils::Id(available)),
            ),
        ],
    }
}

#[test]
fn the_profiles_offered_leave_out_off_and_the_unplugged_but_not_the_current() {
    let profiles: Vec<Profile> = [
        profile(0, "off", 0, spa::SPA_PARAM_AVAILABILITY_yes),
        profile(1, "analog", 100, spa::SPA_PARAM_AVAILABILITY_unknown),
        profile(2, "hdmi", 200, spa::SPA_PARAM_AVAILABILITY_yes),
        profile(3, "headset", 300, spa::SPA_PARAM_AVAILABILITY_no),
        profile(4, "surround", 50, spa::SPA_PARAM_AVAILABILITY_no),
    ]
    .iter()
    .filter_map(Profile::from_param)
    .collect();
    assert_eq!(profiles.len(), 5);
    let descriptions = |current| -> Vec<String> {
        offered(&profiles, current)
            .choices
            .into_iter()
            .map(|(_, description)| description)
            .collect()
    };
    assert_eq!(descriptions(Some(2)), ["The hdmi", "The analog"]);
    assert_eq!(
        descriptions(Some(4)),
        ["The hdmi", "The analog", "The surround"]
    );
}

#[test]
fn recording_label_falls_back_to_non_empty_placeholder_when_names_are_missing() {
    let empty = NodeFacts::default();
    assert_eq!(recording_label(None, &empty, None), UNKNOWN_APP);
    let blanks = NodeFacts {
        app: Some(String::new()),
        name: Some(String::new()),
        description: Some(String::new()),
        app_id: Some(String::new()),
        ..NodeFacts::default()
    };
    assert_eq!(recording_label(Some(""), &blanks, Some("")), UNKNOWN_APP);
    assert_eq!(
        recording_label(Some("org.example.App"), &blanks, Some("binary")),
        "org.example.App"
    );
    assert_eq!(recording_label(None, &blanks, Some("binary")), "binary");
}

#[test]
fn audio_input_matches_source_and_duplex_classes() {
    assert!(is_audio_input("Audio/Source"));
    assert!(is_audio_input("Audio/Source/Virtual"));
    assert!(is_audio_input("Audio/Duplex"));
    assert!(!is_audio_input("Audio/Sink"));
    assert!(!is_audio_input("Stream/Output/Audio"));
    assert!(!is_audio_input(""));
}

fn test_route(index: i32, device: i32) -> Route {
    Route {
        index,
        device,
        direction: None,
        volume: Volume {
            muted: false,
            channels: vec![1.0],
            positions: Vec::new(),
        },
    }
}

#[test]
fn device_routes_stay_intact_during_reenumeration_and_drop_stale_entries_on_finish() {
    let mut params = DeviceParams::default();
    let sync1 = AsyncSeq::from_seq(1);
    params.queue_enum(ParamType::Route, sync1);
    params.apply_route(test_route(0, 0));
    params.apply_route(test_route(1, 1));
    assert!(params.finish_enum(ParamType::Route, sync1));
    assert_eq!(
        params.routes.iter().map(|r| r.device).collect::<Vec<_>>(),
        [0, 1]
    );

    // Re-enumeration keeps previous routes live until sync completes so
    // mid-drag volume writes never fall back to node software volume.
    let sync2 = AsyncSeq::from_seq(2);
    params.queue_enum(ParamType::Route, sync2);
    assert_eq!(
        params.routes.iter().map(|r| r.device).collect::<Vec<_>>(),
        [0, 1]
    );
    params.apply_route(test_route(2, 2));
    assert!(params.finish_enum(ParamType::Route, sync2));
    assert_eq!(
        params.routes.iter().map(|r| r.device).collect::<Vec<_>>(),
        [2]
    );

    // Overlapping enumerations commit strictly in FIFO barrier order without
    // leaking batch 1 entries into batch 2.
    let sync3 = AsyncSeq::from_seq(3);
    let sync4 = AsyncSeq::from_seq(4);
    params.queue_enum(ParamType::Route, sync3);
    params.queue_enum(ParamType::Route, sync4);
    params.apply_route(test_route(2, 2));
    assert!(!params.finish_enum(ParamType::Route, sync4));
    assert!(!params.finish_enum(ParamType::Route, sync3));
    assert_eq!(
        params.routes.iter().map(|r| r.device).collect::<Vec<_>>(),
        [2]
    );
    params.apply_route(test_route(3, 3));
    assert!(params.finish_enum(ParamType::Route, sync4));
    assert_eq!(
        params.routes.iter().map(|r| r.device).collect::<Vec<_>>(),
        [3]
    );

    // An empty re-enumeration (e.g. profile switched off) clears stale routes on finish.
    let sync5 = AsyncSeq::from_seq(5);
    params.queue_enum(ParamType::Route, sync5);
    assert!(params.finish_enum(ParamType::Route, sync5));
    assert_eq!(params.routes, []);
}

#[test]
fn device_params_commits_routes_and_profiles_on_fifo_sync_barriers() {
    let mut params = DeviceParams::default();
    // Params arriving with no barrier queued are ignored.
    params.apply_route(test_route(0, 0));
    assert_eq!(params.pending_routes, []);

    let sync = AsyncSeq::from_seq(0x17);
    params.queue_enum(ParamType::Route, sync);
    params.queue_enum(ParamType::EnumProfile, sync);
    params.apply_route(test_route(0, 0));
    params.apply_profile_choice(
        Profile::from_param(&profile(1, "a2dp", 1000, spa::SPA_PARAM_AVAILABILITY_yes))
            .expect("profile"),
    );
    assert!(params.finish_enum(ParamType::Route, sync));
    assert!(params.finish_enum(ParamType::EnumProfile, sync));
    assert_eq!(params.routes.len(), 1);
    assert_eq!(params.profiles.len(), 1);
}

#[test]
fn staged_mute_is_preserved_for_zero_volume_and_cleared_when_turning_up() {
    let mut graph = Graph::default();
    graph.staged_volumes.insert(
        (7, None),
        (
            1,
            Volume {
                muted: true,
                channels: vec![0.25],
                positions: Vec::new(),
            },
        ),
    );
    let staged_muted = graph.effective_volume(7).is_some_and(|volume| volume.muted);
    assert!(staged_muted);
    assert!(resolve_volume_mute(Some(0.0), None, staged_muted));
    assert!(!resolve_volume_mute(Some(0.1), None, staged_muted));
    assert!(resolve_volume_mute(None, Some(true), false));
    assert!(!resolve_volume_mute(None, Some(false), true));
}

#[test]
fn bluez_internal_capture_filter_matches_wireplumber_loopback_only() {
    let loopback = NodeFacts {
        name: Some("bluez_capture_internal.AA_BB_CC".to_owned()),
        media_class: "Stream/Input/Audio/Internal".to_owned(),
        bluez5_loopback: true,
        ..NodeFacts::default()
    };
    assert!(is_bluez_internal_capture(&loopback));

    let spy = NodeFacts {
        name: Some("InternalSpy".to_owned()),
        media_class: "Stream/Input/Audio/Internal".to_owned(),
        bluez5_loopback: false,
        ..NodeFacts::default()
    };
    assert!(!is_bluez_internal_capture(&spy));

    let regular = NodeFacts {
        name: Some("bluez_capture_internal.spoof".to_owned()),
        media_class: RECORDING.to_owned(),
        bluez5_loopback: true,
        ..NodeFacts::default()
    };
    assert!(!is_bluez_internal_capture(&regular));
}

#[test]
fn bluez_internal_capture_is_excluded_from_recording_stream_classification() {
    let mut nodes = HashMap::new();
    nodes.insert(
        1_u32,
        (
            NodeFacts {
                media_class: SOURCE.to_owned(),
                ..NodeFacts::default()
            },
            true,
        ),
    );
    nodes.insert(
        2_u32,
        (
            NodeFacts {
                name: Some("bluez_capture_internal.AA_BB_CC".to_owned()),
                media_class: "Stream/Input/Audio/Internal".to_owned(),
                bluez5_loopback: true,
                ..NodeFacts::default()
            },
            true,
        ),
    );
    nodes.insert(
        3_u32,
        (
            NodeFacts {
                name: Some("voice-recorder".to_owned()),
                media_class: RECORDING.to_owned(),
                ..NodeFacts::default()
            },
            true,
        ),
    );
    let links = [(1, 2), (1, 3)];
    let lookup = |id: u32| nodes.get(&id).map(|(facts, running)| (facts, *running));
    assert_eq!(stream_class_in(2, false, &links, lookup), None);
    assert_eq!(stream_class_in(3, false, &links, lookup), Some(RECORDING));
}

#[test]
fn stream_keeps_awake_filters_notification_and_event_roles() {
    assert!(stream_keeps_awake(PLAYING, None));
    assert!(stream_keeps_awake(PLAYING, Some("Music")));
    assert!(stream_keeps_awake(PLAYING, Some("Movie")));
    assert!(!stream_keeps_awake(PLAYING, Some("Notification")));
    assert!(!stream_keeps_awake(PLAYING, Some("notification")));
    assert!(!stream_keeps_awake(PLAYING, Some("Event")));
    assert!(!stream_keeps_awake(PLAYING, Some("event")));
    assert!(stream_keeps_awake(RECORDING, None));
    assert!(stream_keeps_awake(RECORDING, Some("Notification")));
    assert!(!stream_keeps_awake(SINK, None));
}

#[test]
fn level_meter_and_its_filter_chain_are_not_reported_as_recordings() {
    let own_pid = 4242;
    assert!(is_own_internal_stream(
        Some(crate::levels::NODE_NAME),
        Some(own_pid),
        own_pid
    ));
    assert!(is_own_internal_stream(
        Some(crate::sounds::NODE_NAME),
        Some(own_pid),
        own_pid
    ));
    assert!(!is_own_internal_stream(
        Some("voice-recorder"),
        Some(own_pid),
        own_pid
    ));
    assert!(!is_own_internal_stream(None, Some(own_pid), own_pid));

    let mut nodes = HashMap::new();
    // Hardware microphone (1) -> filter-chain capture (2) + virtual source (3) -> level meter (4).
    nodes.insert(
        1_u32,
        (
            NodeFacts {
                media_class: SOURCE.to_owned(),
                ..NodeFacts::default()
            },
            true,
        ),
    );
    nodes.insert(
        2_u32,
        (
            NodeFacts {
                media_class: RECORDING.to_owned(),
                link_group: Some("dsp-mic".to_owned()),
                ..NodeFacts::default()
            },
            true,
        ),
    );
    nodes.insert(
        3_u32,
        (
            NodeFacts {
                media_class: "Audio/Source/Virtual".to_owned(),
                link_group: Some("dsp-mic".to_owned()),
                ..NodeFacts::default()
            },
            true,
        ),
    );
    nodes.insert(
        4_u32,
        (
            NodeFacts {
                name: Some(crate::levels::NODE_NAME.to_owned()),
                media_class: RECORDING.to_owned(),
                client: Some(10),
                ..NodeFacts::default()
            },
            true,
        ),
    );
    nodes.insert(
        5_u32,
        (
            NodeFacts {
                name: Some("voice-recorder".to_owned()),
                media_class: RECORDING.to_owned(),
                client: Some(11),
                ..NodeFacts::default()
            },
            true,
        ),
    );

    let client_pids = HashMap::from([(10_u32, own_pid), (11_u32, own_pid + 1)]);
    let lookup = |id: u32| nodes.get(&id).map(|(facts, running)| (facts, *running));
    let classify = |id: u32, links: &[(u32, u32)]| {
        let pid = nodes
            .get(&id)
            .and_then(|(facts, _)| facts.client)
            .and_then(|client| client_pids.get(&client).copied());
        let own = is_own_internal_stream(
            nodes.get(&id).and_then(|(facts, _)| facts.name.as_deref()),
            pid,
            own_pid,
        );
        stream_class_in(id, own, links, lookup)
    };

    let meter_only_links = [(1, 2), (3, 4)];
    assert!(recorded_further_in(2, meter_only_links, lookup));
    assert_eq!(classify(2, &meter_only_links), None);
    assert_eq!(classify(4, &meter_only_links), None);

    let with_app_links = [(1, 2), (3, 4), (3, 5)];
    assert!(recorded_further_in(2, with_app_links, lookup));
    assert_eq!(classify(5, &with_app_links), Some(RECORDING));
}

#[test]
fn foreign_client_spoofing_internal_stream_name_is_reported_as_recording() {
    let own_pid = std::process::id();
    let foreign_pid = own_pid.wrapping_add(1);
    let mut nodes = HashMap::new();
    nodes.insert(
        1_u32,
        (
            NodeFacts {
                media_class: SOURCE.to_owned(),
                ..NodeFacts::default()
            },
            true,
        ),
    );
    nodes.insert(
        2_u32,
        (
            NodeFacts {
                name: Some(crate::levels::NODE_NAME.to_owned()),
                media_class: RECORDING.to_owned(),
                client: Some(20),
                ..NodeFacts::default()
            },
            true,
        ),
    );
    nodes.insert(
        3_u32,
        (
            NodeFacts {
                name: Some(crate::levels::NODE_NAME.to_owned()),
                media_class: RECORDING.to_owned(),
                client: Some(21),
                ..NodeFacts::default()
            },
            true,
        ),
    );
    nodes.insert(
        4_u32,
        (
            NodeFacts {
                name: Some(crate::sounds::NODE_NAME.to_owned()),
                media_class: RECORDING.to_owned(),
                client: Some(21),
                ..NodeFacts::default()
            },
            true,
        ),
    );
    nodes.insert(
        5_u32,
        (
            NodeFacts {
                name: Some(crate::levels::NODE_NAME.to_owned()),
                media_class: RECORDING.to_owned(),
                client: None,
                ..NodeFacts::default()
            },
            true,
        ),
    );

    let client_pids = HashMap::from([(20_u32, own_pid), (21_u32, foreign_pid)]);
    let links = [(1, 2), (1, 3), (1, 4), (1, 5)];
    let lookup = |id: u32| nodes.get(&id).map(|(facts, running)| (facts, *running));
    let classify = |id: u32| {
        let pid = nodes
            .get(&id)
            .and_then(|(facts, _)| facts.client)
            .and_then(|client| client_pids.get(&client).copied());
        let own = is_own_internal_stream(
            nodes.get(&id).and_then(|(facts, _)| facts.name.as_deref()),
            pid,
            own_pid,
        );
        stream_class_in(id, own, &links, lookup)
    };

    assert_eq!(classify(2), None);
    assert_eq!(classify(3), Some(RECORDING));
    assert_eq!(classify(4), Some(RECORDING));
    assert_eq!(classify(5), Some(RECORDING));
}

#[test]
fn device_params_skips_unchanged_profiles_on_route_only_updates() {
    let mut params = DeviceParams::default();
    let initial = [
        (ParamType::Route, ParamInfoFlags::READWRITE),
        (ParamType::EnumProfile, ParamInfoFlags::READ),
        (ParamType::Profile, ParamInfoFlags::READWRITE),
    ];
    assert_eq!(
        params.take_changed_params(initial),
        DeviceParamUpdates {
            route: true,
            enum_profile: true,
            profile: true,
            cleared: false,
        }
    );

    // Volume drag flips only Route's SERIAL bit: EnumProfile and Profile are skipped.
    let route_tick_1 = [
        (
            ParamType::Route,
            ParamInfoFlags::READWRITE | ParamInfoFlags::SERIAL,
        ),
        (ParamType::EnumProfile, ParamInfoFlags::READ),
        (ParamType::Profile, ParamInfoFlags::READWRITE),
    ];
    assert_eq!(
        params.take_changed_params(route_tick_1),
        DeviceParamUpdates {
            route: true,
            enum_profile: false,
            profile: false,
            cleared: false,
        }
    );

    // Next drag tick flips Route's SERIAL bit back off.
    assert_eq!(
        params.take_changed_params(initial),
        DeviceParamUpdates {
            route: true,
            enum_profile: false,
            profile: false,
            cleared: false,
        }
    );

    // Real profile switch flips Profile and Route SERIAL bits.
    let profile_switch = [
        (
            ParamType::Route,
            ParamInfoFlags::READWRITE | ParamInfoFlags::SERIAL,
        ),
        (ParamType::EnumProfile, ParamInfoFlags::READ),
        (
            ParamType::Profile,
            ParamInfoFlags::READWRITE | ParamInfoFlags::SERIAL,
        ),
    ];
    assert_eq!(
        params.take_changed_params(profile_switch),
        DeviceParamUpdates {
            route: true,
            enum_profile: false,
            profile: true,
            cleared: false,
        }
    );

    // Profile list change flips EnumProfile SERIAL bit.
    let enum_profile_changed = [
        (
            ParamType::Route,
            ParamInfoFlags::READWRITE | ParamInfoFlags::SERIAL,
        ),
        (
            ParamType::EnumProfile,
            ParamInfoFlags::READ | ParamInfoFlags::SERIAL,
        ),
        (
            ParamType::Profile,
            ParamInfoFlags::READWRITE | ParamInfoFlags::SERIAL,
        ),
    ];
    assert_eq!(
        params.take_changed_params(enum_profile_changed),
        DeviceParamUpdates {
            route: false,
            enum_profile: true,
            profile: false,
            cleared: false,
        }
    );

    // Unrelated update with identical flags enumerates nothing.
    assert_eq!(
        params.take_changed_params(enum_profile_changed),
        DeviceParamUpdates::default()
    );
}

#[test]
fn volume_from_props_rejects_empty_channels_and_falls_back_to_scalar() {
    use pipewire::spa::pod::ValueArray;

    let empty_only = Object {
        type_: spa::SPA_TYPE_OBJECT_Props,
        id: spa::SPA_PARAM_Props,
        properties: vec![
            property(spa::SPA_PROP_mute, Value::Bool(false)),
            property(
                spa::SPA_PROP_channelVolumes,
                Value::ValueArray(ValueArray::Float(Vec::new())),
            ),
        ],
    };
    assert_eq!(Volume::from_props(&empty_only), None);

    let scalar_only = Object {
        type_: spa::SPA_TYPE_OBJECT_Props,
        id: spa::SPA_PARAM_Props,
        properties: vec![
            property(spa::SPA_PROP_mute, Value::Bool(false)),
            property(spa::SPA_PROP_volume, Value::Float(0.5)),
        ],
    };
    assert_eq!(
        Volume::from_props(&scalar_only),
        Some(Volume {
            muted: false,
            channels: vec![0.5],
            positions: Vec::new(),
        })
    );

    let empty_with_scalar = Object {
        type_: spa::SPA_TYPE_OBJECT_Props,
        id: spa::SPA_PARAM_Props,
        properties: vec![
            property(spa::SPA_PROP_mute, Value::Bool(true)),
            property(
                spa::SPA_PROP_channelVolumes,
                Value::ValueArray(ValueArray::Float(Vec::new())),
            ),
            property(spa::SPA_PROP_volume, Value::Float(0.25)),
        ],
    };
    assert_eq!(
        Volume::from_props(&empty_with_scalar),
        Some(Volume {
            muted: true,
            channels: vec![0.25],
            positions: Vec::new(),
        })
    );
}

#[test]
fn endpoint_class_matches_duplex_for_sinks_and_sources() {
    assert!(matches_endpoint_class("Audio/Sink", SINK));
    assert!(matches_endpoint_class("Audio/Sink/Virtual", SINK));
    assert!(matches_endpoint_class(DUPLEX, SINK));
    assert!(matches_endpoint_class("Audio/Source", SOURCE));
    assert!(matches_endpoint_class(DUPLEX, SOURCE));
    assert!(!matches_endpoint_class("Audio/Sink", SOURCE));
    assert!(!matches_endpoint_class("Audio/Source", SINK));
    assert!(!matches_endpoint_class(PLAYING, SINK));
}

#[test]
fn endpoint_node_excludes_virtual_auto_null_dummy_sink() {
    let dummy = NodeFacts {
        name: Some("auto_null".to_owned()),
        description: Some("Dummy Output".to_owned()),
        media_class: SINK.to_owned(),
        ..NodeFacts::default()
    };
    assert!(!is_endpoint_node(&dummy, SINK));

    let duplex_dummy = NodeFacts {
        name: Some("auto_null".to_owned()),
        media_class: DUPLEX.to_owned(),
        ..NodeFacts::default()
    };
    assert!(!is_endpoint_node(&duplex_dummy, SINK));
    assert!(is_endpoint_node(&duplex_dummy, SOURCE));

    let speakers = NodeFacts {
        name: Some("alsa_output.pci-0000_00_1f.3.analog-stereo".to_owned()),
        description: Some("Built-in Audio Analog Stereo".to_owned()),
        media_class: SINK.to_owned(),
        ..NodeFacts::default()
    };
    assert!(is_endpoint_node(&speakers, SINK));
}

#[test]
fn routes_with_same_device_and_distinct_directions_are_retained_and_matched() {
    use pipewire::spa::pod::ValueArray;

    let route_pod = |index: i32, device: i32, direction: u32, level: f32| Object {
        type_: spa::SPA_TYPE_OBJECT_ParamRoute,
        id: spa::SPA_PARAM_Route,
        properties: vec![
            property(spa::SPA_PARAM_ROUTE_index, Value::Int(index)),
            property(spa::SPA_PARAM_ROUTE_device, Value::Int(device)),
            property(
                spa::SPA_PARAM_ROUTE_direction,
                Value::Id(pipewire::spa::utils::Id(direction)),
            ),
            property(
                spa::SPA_PARAM_ROUTE_props,
                Value::Object(Object {
                    type_: spa::SPA_TYPE_OBJECT_Props,
                    id: spa::SPA_PARAM_Props,
                    properties: vec![
                        property(spa::SPA_PROP_mute, Value::Bool(false)),
                        property(
                            spa::SPA_PROP_channelVolumes,
                            Value::ValueArray(ValueArray::Float(vec![level])),
                        ),
                    ],
                }),
            ),
        ],
    };

    let input =
        Route::from_param(&route_pod(0, 0, spa::SPA_DIRECTION_INPUT, 0.25)).expect("input route");
    let output =
        Route::from_param(&route_pod(1, 0, spa::SPA_DIRECTION_OUTPUT, 0.75)).expect("output route");
    assert_eq!(input.direction, Some(spa::SPA_DIRECTION_INPUT));
    assert_eq!(output.direction, Some(spa::SPA_DIRECTION_OUTPUT));

    let mut params = DeviceParams::default();
    let sync = AsyncSeq::from_seq(1);
    params.queue_enum(ParamType::Route, sync);
    params.apply_route(input);
    params.apply_route(output);
    assert!(params.finish_enum(ParamType::Route, sync));
    assert_eq!(params.routes.len(), 2);

    assert_eq!(
        find_route(&params.routes, 0, Some(spa::SPA_DIRECTION_OUTPUT)).map(|r| r.index),
        Some(1)
    );
    assert_eq!(
        find_route(&params.routes, 0, Some(spa::SPA_DIRECTION_INPUT)).map(|r| r.index),
        Some(0)
    );
    assert_eq!(
        find_route(&params.routes[..1], 0, Some(spa::SPA_DIRECTION_OUTPUT)),
        None
    );
}

#[test]
fn staged_duplex_volumes_are_isolated_by_direction() {
    let mut graph = Graph::default();
    let output_key = (7, Some(spa::SPA_DIRECTION_OUTPUT));
    let input_key = (7, Some(spa::SPA_DIRECTION_INPUT));
    let output_vol = Volume {
        muted: true,
        channels: vec![0.8],
        positions: Vec::new(),
    };
    let input_vol = Volume {
        muted: false,
        channels: vec![0.3],
        positions: Vec::new(),
    };
    graph
        .staged_volumes
        .insert(output_key, (1, output_vol.clone()));
    assert_eq!(
        graph.effective_volume_for(7, Some(spa::SPA_DIRECTION_OUTPUT)),
        Some(output_vol.clone())
    );
    assert_eq!(
        graph.effective_volume_for(7, Some(spa::SPA_DIRECTION_INPUT)),
        None,
        "output stage on duplex node must not leak into input direction"
    );

    graph
        .staged_volumes
        .insert(input_key, (2, input_vol.clone()));
    assert_eq!(
        graph.effective_volume_for(7, Some(spa::SPA_DIRECTION_OUTPUT)),
        Some(output_vol)
    );
    assert_eq!(
        graph.effective_volume_for(7, Some(spa::SPA_DIRECTION_INPUT)),
        Some(input_vol.clone())
    );

    let confirm_seq = AsyncSeq::from_seq(10);
    graph.pending_syncs.push((
        confirm_seq,
        graph::PendingSync::VolumeConfirmed(output_key, 1),
    ));
    graph.finish_sync(confirm_seq);
    assert_eq!(
        graph.effective_volume_for(7, Some(spa::SPA_DIRECTION_OUTPUT)),
        None
    );
    assert_eq!(
        graph.effective_volume_for(7, Some(spa::SPA_DIRECTION_INPUT)),
        Some(input_vol)
    );
}

#[test]
fn device_params_clears_stale_routes_profiles_and_profile_when_absent() {
    let mut params = DeviceParams::default();
    let initial = [
        (ParamType::Route, ParamInfoFlags::READWRITE),
        (ParamType::EnumProfile, ParamInfoFlags::READ),
        (ParamType::Profile, ParamInfoFlags::READWRITE),
    ];
    let _ = params.take_changed_params(initial);
    params.routes.push(Route {
        index: 1,
        device: 2,
        direction: None,
        volume: Volume {
            channels: vec![0.8],
            muted: false,
            positions: Vec::new(),
        },
    });
    params.profiles.push(Profile {
        index: 1,
        name: "a2dp-sink".to_owned(),
        description: "High Fidelity".to_owned(),
        available: true,
        priority: 10,
    });
    params.profile = Some(1);

    let updates = params.take_changed_params([]);
    assert_eq!(
        updates,
        DeviceParamUpdates {
            route: false,
            enum_profile: false,
            profile: false,
            cleared: true,
        }
    );
    assert!(params.routes.is_empty(), "stale routes must be cleared");
    assert!(params.profiles.is_empty(), "stale profiles must be cleared");
    assert_eq!(params.profile, None, "stale active profile must be cleared");
}

#[test]
fn default_metadata_value_clears_property_for_empty_name() {
    assert_eq!(default_metadata_value(""), None);
    assert_eq!(
        default_metadata_value("alsa_output.pci"),
        Some((
            "Spa:String:JSON",
            r#"{"name":"alsa_output.pci"}"#.to_owned()
        ))
    );
}
