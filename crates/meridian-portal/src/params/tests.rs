use super::*;

fn pod(bytes: &[u8]) -> &Pod {
    Pod::from_bytes(bytes).expect("a pod")
}

#[test]
fn a_format_says_how_its_modifiers_are_to_be_settled() {
    let size = (64, 48);
    let shared = format(sys::SPA_VIDEO_FORMAT_BGRx, size, &[], None);
    assert_eq!(modifiers(pod(&shared)), Modifiers::None);
    let settled = format(sys::SPA_VIDEO_FORMAT_BGRx, size, &[7], Some(1));
    assert_eq!(modifiers(pod(&settled)), Modifiers::Fixed(7));
    let open = format(sys::SPA_VIDEO_FORMAT_BGRx, size, &[7, 0], Some(1));
    assert_eq!(modifiers(pod(&open)), Modifiers::Choose(vec![7, 0]));
}

#[test]
fn modifiers_preserves_default_in_single_element_and_non_duplicated_enum() {
    let enum_pod = |default: i64, alternatives: Vec<i64>| {
        object(
            sys::SPA_TYPE_OBJECT_Format,
            sys::SPA_PARAM_Format,
            vec![Property {
                key: sys::SPA_FORMAT_VIDEO_modifier,
                flags: PropertyFlags::MANDATORY | PropertyFlags::DONT_FIXATE,
                value: Value::Choice(ChoiceValue::Long(Choice(
                    ChoiceFlags::empty(),
                    ChoiceEnum::Enum {
                        default,
                        alternatives,
                    },
                ))),
            }],
        )
    };
    let single = enum_pod(7, Vec::new());
    assert_eq!(modifiers(pod(&single)), Modifiers::Choose(vec![7]));
    let distinct = enum_pod(7, vec![0]);
    assert_eq!(modifiers(pod(&distinct)), Modifiers::Choose(vec![7, 0]));
    let duplicated = enum_pod(7, vec![7, 0]);
    assert_eq!(modifiers(pod(&duplicated)), Modifiers::Choose(vec![7, 0]));
}

#[test]
fn a_peer_that_negotiates_devices_is_known_by_its_capabilities() {
    let peers = |dict: Option<Vec<u8>>| {
        let value = dict
            .and_then(|bytes| parse(pod(&bytes)))
            .unwrap_or(Value::None);
        serialize(&Value::Object(Object {
            type_: sys::SPA_TYPE_OBJECT_PeerParam,
            id: sys::SPA_PARAM_PeerCapability,
            properties: vec![Property::new(3, value)],
        }))
    };
    assert!(negotiates_devices(pod(&peers(Some(capability(Some(42)))))));
    assert!(!negotiates_devices(pod(&peers(None))));
}

fn format_with_props(properties: Vec<Property>) -> Vec<u8> {
    object(
        sys::SPA_TYPE_OBJECT_Format,
        sys::SPA_PARAM_Format,
        properties,
    )
}

#[test]
fn frame_interval_parses_max_framerate_and_variable_and_invalid_values() {
    let default_offer = format(sys::SPA_VIDEO_FORMAT_BGRx, (640, 480), &[], None);
    assert_eq!(
        frame_interval(pod(&default_offer)),
        Some(Duration::from_nanos(16_666_667))
    );

    let with_device = format(sys::SPA_VIDEO_FORMAT_BGRx, (640, 480), &[0], Some(42));
    assert_eq!(
        frame_interval(pod(&with_device)),
        Some(Duration::from_nanos(16_666_667))
    );

    let fixed_max = format_with_props(vec![
        property(
            sys::SPA_FORMAT_VIDEO_framerate,
            Value::Fraction(Fraction { num: 0, denom: 1 }),
        ),
        property(
            sys::SPA_FORMAT_VIDEO_maxFramerate,
            Value::Fraction(Fraction { num: 30, denom: 1 }),
        ),
    ]);
    assert_eq!(
        frame_interval(pod(&fixed_max)),
        Some(Duration::from_nanos(33_333_334))
    );

    let choice_none = format_with_props(vec![
        property(
            sys::SPA_FORMAT_VIDEO_framerate,
            Value::Choice(ChoiceValue::Fraction(Choice(
                ChoiceFlags::empty(),
                ChoiceEnum::None(Fraction { num: 0, denom: 1 }),
            ))),
        ),
        property(
            sys::SPA_FORMAT_VIDEO_maxFramerate,
            Value::Choice(ChoiceValue::Fraction(Choice(
                ChoiceFlags::empty(),
                ChoiceEnum::None(Fraction {
                    num: 24_000,
                    denom: 1001,
                }),
            ))),
        ),
    ]);
    assert_eq!(
        frame_interval(pod(&choice_none)),
        Some(Duration::from_nanos(41_708_334))
    );

    let variable_unbounded = format_with_props(vec![
        property(
            sys::SPA_FORMAT_VIDEO_framerate,
            Value::Fraction(Fraction { num: 0, denom: 1 }),
        ),
        property(
            sys::SPA_FORMAT_VIDEO_maxFramerate,
            Value::Fraction(Fraction { num: 0, denom: 1 }),
        ),
    ]);
    assert_eq!(frame_interval(pod(&variable_unbounded)), None);

    let missing = format_with_props(vec![property(
        sys::SPA_FORMAT_VIDEO_format,
        Value::Id(Id(sys::SPA_VIDEO_FORMAT_BGRx)),
    )]);
    assert_eq!(frame_interval(pod(&missing)), None);

    let zero_denom = format_with_props(vec![
        property(
            sys::SPA_FORMAT_VIDEO_framerate,
            Value::Fraction(Fraction { num: 0, denom: 1 }),
        ),
        property(
            sys::SPA_FORMAT_VIDEO_maxFramerate,
            Value::Fraction(Fraction { num: 60, denom: 0 }),
        ),
    ]);
    assert_eq!(frame_interval(pod(&zero_denom)), None);

    let both_zero_denom = format_with_props(vec![
        property(
            sys::SPA_FORMAT_VIDEO_framerate,
            Value::Fraction(Fraction { num: 30, denom: 0 }),
        ),
        property(
            sys::SPA_FORMAT_VIDEO_maxFramerate,
            Value::Fraction(Fraction { num: 0, denom: 0 }),
        ),
    ]);
    assert_eq!(frame_interval(pod(&both_zero_denom)), None);
}

#[test]
fn frame_interval_handles_fixed_framerate_interaction() {
    // Fixed framerate takes precedence over maxFramerate per SPA video spec.
    let fixed_overrides_higher_max = format_with_props(vec![
        property(
            sys::SPA_FORMAT_VIDEO_framerate,
            Value::Fraction(Fraction { num: 30, denom: 1 }),
        ),
        property(
            sys::SPA_FORMAT_VIDEO_maxFramerate,
            Value::Fraction(Fraction { num: 60, denom: 1 }),
        ),
    ]);
    assert_eq!(
        frame_interval(pod(&fixed_overrides_higher_max)),
        Some(Duration::from_nanos(33_333_334))
    );

    let fixed_overrides_lower_max = format_with_props(vec![
        property(
            sys::SPA_FORMAT_VIDEO_framerate,
            Value::Fraction(Fraction { num: 120, denom: 1 }),
        ),
        property(
            sys::SPA_FORMAT_VIDEO_maxFramerate,
            Value::Fraction(Fraction { num: 60, denom: 1 }),
        ),
    ]);
    assert_eq!(
        frame_interval(pod(&fixed_overrides_lower_max)),
        Some(Duration::from_nanos(8_333_334))
    );

    // Invalid framerate falls back safely to valid maxFramerate.
    let invalid_framerate_uses_max = format_with_props(vec![
        property(
            sys::SPA_FORMAT_VIDEO_framerate,
            Value::Fraction(Fraction { num: 30, denom: 0 }),
        ),
        property(
            sys::SPA_FORMAT_VIDEO_maxFramerate,
            Value::Fraction(Fraction { num: 20, denom: 1 }),
        ),
    ]);
    assert_eq!(
        frame_interval(pod(&invalid_framerate_uses_max)),
        Some(Duration::from_millis(50))
    );
}

#[test]
fn frame_interval_handles_extreme_and_choice_fractions() {
    let very_high = format_with_props(vec![property(
        sys::SPA_FORMAT_VIDEO_maxFramerate,
        Value::Fraction(Fraction {
            num: u32::MAX,
            denom: 1,
        }),
    )]);
    assert_eq!(
        frame_interval(pod(&very_high)),
        Some(Duration::from_nanos(1))
    );

    let very_low = format_with_props(vec![property(
        sys::SPA_FORMAT_VIDEO_maxFramerate,
        Value::Fraction(Fraction {
            num: 1,
            denom: u32::MAX,
        }),
    )]);
    assert_eq!(frame_interval(pod(&very_low)), Some(MAX_FRAME_INTERVAL));

    let large_unity = format_with_props(vec![property(
        sys::SPA_FORMAT_VIDEO_maxFramerate,
        Value::Fraction(Fraction {
            num: u32::MAX,
            denom: u32::MAX,
        }),
    )]);
    assert_eq!(
        frame_interval(pod(&large_unity)),
        Some(Duration::from_secs(1))
    );

    let fractional_slow = format_with_props(vec![property(
        sys::SPA_FORMAT_VIDEO_maxFramerate,
        Value::Fraction(Fraction { num: 1, denom: 2 }),
    )]);
    assert_eq!(
        frame_interval(pod(&fractional_slow)),
        Some(Duration::from_secs(2))
    );

    let choice_step = format_with_props(vec![property(
        sys::SPA_FORMAT_VIDEO_maxFramerate,
        Value::Choice(ChoiceValue::Fraction(Choice(
            ChoiceFlags::empty(),
            ChoiceEnum::Step {
                default: Fraction { num: 25, denom: 1 },
                min: Fraction { num: 5, denom: 1 },
                max: Fraction { num: 60, denom: 1 },
                step: Fraction { num: 5, denom: 1 },
            },
        ))),
    )]);
    assert_eq!(
        frame_interval(pod(&choice_step)),
        Some(Duration::from_millis(40))
    );

    let choice_enum = format_with_props(vec![property(
        sys::SPA_FORMAT_VIDEO_maxFramerate,
        Value::Choice(ChoiceValue::Fraction(Choice(
            ChoiceFlags::empty(),
            ChoiceEnum::Enum {
                default: Fraction { num: 50, denom: 1 },
                alternatives: vec![Fraction { num: 25, denom: 1 }],
            },
        ))),
    )]);
    assert_eq!(
        frame_interval(pod(&choice_enum)),
        Some(Duration::from_millis(20))
    );
}

fn find_prop(bytes: &[u8], key: u32) -> Option<Value> {
    let Value::Object(obj) = parse(pod(bytes))? else {
        return None;
    };
    obj.properties
        .into_iter()
        .find(|prop| prop.key == key)
        .map(|prop| prop.value)
}

#[test]
fn cursor_meta_size_and_buffer_and_meta_pods_encode_expected_properties() {
    assert_eq!(
        CURSOR_META_SIZE,
        size_of::<sys::spa_meta_cursor>() + size_of::<sys::spa_meta_bitmap>() + 256 * 256 * 4
    );

    let gpu_plain = gpu_buffers(2, false);
    assert_eq!(
        find_prop(&gpu_plain, sys::SPA_PARAM_BUFFERS_blocks),
        Some(Value::Int(2))
    );
    assert_eq!(
        find_prop(&gpu_plain, sys::SPA_PARAM_BUFFERS_dataType),
        Some(int_flags(1 << sys::SPA_DATA_DmaBuf))
    );
    assert_eq!(find_prop(&gpu_plain, sys::SPA_PARAM_BUFFERS_metaType), None);

    let gpu_timeline = gpu_buffers(2, true);
    assert_eq!(
        find_prop(&gpu_timeline, sys::SPA_PARAM_BUFFERS_blocks),
        Some(Value::Int(4))
    );
    assert_eq!(
        find_prop(&gpu_timeline, sys::SPA_PARAM_BUFFERS_metaType),
        Some(Value::Int(1 << sys::SPA_META_SyncTimeline))
    );

    let shm = shared_buffers(256, 65_536);
    assert_eq!(
        find_prop(&shm, sys::SPA_PARAM_BUFFERS_blocks),
        Some(Value::Int(1))
    );
    assert_eq!(
        find_prop(&shm, sys::SPA_PARAM_BUFFERS_stride),
        Some(Value::Int(256))
    );
    assert_eq!(
        find_prop(&shm, sys::SPA_PARAM_BUFFERS_size),
        Some(Value::Int(65_536))
    );
    assert_eq!(
        find_prop(&shm, sys::SPA_PARAM_BUFFERS_dataType),
        Some(int_flags(1 << sys::SPA_DATA_MemFd))
    );

    let cursor_meta = meta(sys::SPA_META_Cursor, meta_size(CURSOR_META_SIZE));
    assert_eq!(
        find_prop(&cursor_meta, sys::SPA_PARAM_META_type),
        Some(Value::Id(Id(sys::SPA_META_Cursor)))
    );
    assert_eq!(
        find_prop(&cursor_meta, sys::SPA_PARAM_META_size),
        Some(Value::Int(i32::try_from(CURSOR_META_SIZE).unwrap()))
    );
}

#[test]
fn negotiates_devices_requires_matching_key_and_positive_version() {
    let peer_with_entry = |key: &str, value: &str| {
        let dict = object(
            sys::SPA_TYPE_OBJECT_ParamDict,
            sys::SPA_PARAM_Capability,
            vec![Property {
                key: sys::SPA_PARAM_DICT_info,
                flags: PropertyFlags::HINT_DICT,
                value: Value::Struct(vec![
                    Value::Int(1),
                    Value::String(key.to_owned()),
                    Value::String(value.to_owned()),
                ]),
            }],
        );
        let parsed = parse(pod(&dict)).expect("dict pod");
        serialize(&Value::Object(Object {
            type_: sys::SPA_TYPE_OBJECT_PeerParam,
            id: sys::SPA_PARAM_PeerCapability,
            properties: vec![Property::new(1, parsed)],
        }))
    };

    assert!(!negotiates_devices(pod(&peer_with_entry(
        DEVICE_ID_NEGOTIATION,
        "0"
    ))));
    assert!(!negotiates_devices(pod(&peer_with_entry(
        "pipewire.unrelated",
        "1"
    ))));
    assert!(negotiates_devices(pod(&peer_with_entry(
        DEVICE_ID_NEGOTIATION,
        "1"
    ))));
}

#[test]
fn modifiers_distinguishes_fixated_and_unfixated_choices() {
    let choice_pod = |flags: PropertyFlags, choice: ChoiceEnum<i64>| {
        object(
            sys::SPA_TYPE_OBJECT_Format,
            sys::SPA_PARAM_Format,
            vec![Property {
                key: sys::SPA_FORMAT_VIDEO_modifier,
                flags,
                value: Value::Choice(ChoiceValue::Long(Choice(ChoiceFlags::empty(), choice))),
            }],
        )
    };

    let unfixated_none = choice_pod(
        PropertyFlags::MANDATORY | PropertyFlags::DONT_FIXATE,
        ChoiceEnum::None(9),
    );
    assert_eq!(modifiers(pod(&unfixated_none)), Modifiers::Choose(vec![9]));

    let fixated_none = choice_pod(PropertyFlags::MANDATORY, ChoiceEnum::None(9));
    assert_eq!(modifiers(pod(&fixated_none)), Modifiers::Fixed(9));

    let fixated_enum = choice_pod(
        PropertyFlags::MANDATORY,
        ChoiceEnum::Enum {
            default: 7,
            alternatives: vec![7, 0],
        },
    );
    assert_eq!(modifiers(pod(&fixated_enum)), Modifiers::Fixed(7));
}
