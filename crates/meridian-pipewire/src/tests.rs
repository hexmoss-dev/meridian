use pipewire::spa::utils::Id;

use super::*;

#[test]
fn profile_parses_from_pod_and_reads_current_index() {
    let enum_profile = Object {
        type_: spa::SPA_TYPE_OBJECT_ParamProfile,
        id: spa::SPA_PARAM_EnumProfile,
        properties: vec![
            property(spa::SPA_PARAM_PROFILE_index, Value::Int(3)),
            property(
                spa::SPA_PARAM_PROFILE_name,
                Value::String("output:analog-stereo".to_owned()),
            ),
            property(
                spa::SPA_PARAM_PROFILE_description,
                Value::String("Analog Stereo Output".to_owned()),
            ),
            property(spa::SPA_PARAM_PROFILE_priority, Value::Int(6500)),
            property(
                spa::SPA_PARAM_PROFILE_available,
                Value::Id(Id(spa::SPA_PARAM_AVAILABILITY_yes)),
            ),
        ],
    };
    let bytes = serialized(&Value::Object(enum_profile)).expect("serialized");
    let parsed = object_of(Pod::from_bytes(&bytes)).expect("object");
    let profile = Profile::from_param(&parsed).expect("profile");
    assert_eq!(
        profile,
        Profile {
            index: 3,
            name: "output:analog-stereo".to_owned(),
            description: "Analog Stereo Output".to_owned(),
            priority: 6500,
            available: true,
        }
    );
    assert_eq!(Profile::current(&parsed), Some(3));
}

#[test]
fn f32_format_serializes_valid_enum_format_pod() {
    let bytes = f32_format(
        48_000,
        &[spa::SPA_AUDIO_CHANNEL_FL, spa::SPA_AUDIO_CHANNEL_FR],
    );
    let object = object_of(Pod::from_bytes(&bytes)).expect("valid pod");
    assert_eq!(object.type_, spa::SPA_TYPE_OBJECT_Format);
    assert_eq!(object.id, spa::SPA_PARAM_EnumFormat);
}

#[test]
fn capture_properties_sets_sink_flag_only_when_requested() {
    let output = capture_properties("node", "media", "960/48000", true);
    assert_eq!(output.get(*keys::STREAM_CAPTURE_SINK), Some("true"));
    assert_eq!(output.get(*keys::NODE_NAME), Some("node"));

    let input = capture_properties("node", "media", "960/48000", false);
    assert_eq!(input.get(*keys::STREAM_CAPTURE_SINK), None);
}

#[test]
fn f32_samples_respects_offset_and_clamps_bounds() {
    let mut bytes = Vec::new();
    for sample in [0.1f32, 0.2, 0.75, -0.5] {
        bytes.extend_from_slice(&sample.to_le_bytes());
    }
    let mid: Vec<f32> = f32_samples(&bytes, 8, 8).collect();
    assert_eq!(mid, [0.75, -0.5]);
    assert!(f32_samples(&bytes, 64, 8).next().is_none());
    assert!(f32_samples(&bytes, u32::MAX, 16).next().is_none());
    let tail: Vec<f32> = f32_samples(&bytes, 12, 64).collect();
    assert_eq!(tail, [-0.5]);
}
