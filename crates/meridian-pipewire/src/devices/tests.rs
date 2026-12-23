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
