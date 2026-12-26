use super::*;

#[test]
fn parses_pipewire_default_metadata_json() {
    assert_eq!(
        parse_default_node_name(r#"{"name":"alsa_output.pci-0000_00_1f.3.analog-stereo"}"#),
        Some("alsa_output.pci-0000_00_1f.3.analog-stereo".to_owned())
    );
    assert_eq!(
        parse_default_node_name(r#"{"note":"fake \"name\":\"wrong\"","name":"real-sink"}"#),
        Some("real-sink".to_owned())
    );
    assert_eq!(
        parse_default_node_name(r#"{"name":"alsa_output.\u0073ink"}"#),
        Some("alsa_output.sink".to_owned())
    );
    assert_eq!(parse_default_node_name("{}"), None);
}

#[test]
fn audio_duplex_is_classified_as_both_output_and_input() {
    assert_eq!(audio_device_kinds("Audio/Sink"), &[AudioDeviceKind::Output]);
    assert_eq!(
        audio_device_kinds("Audio/Source"),
        &[AudioDeviceKind::Input]
    );
    assert_eq!(
        audio_device_kinds("Audio/Duplex"),
        &[AudioDeviceKind::Output, AudioDeviceKind::Input]
    );
    assert_eq!(audio_device_kinds("Stream/Output/Audio"), &[]);
}
