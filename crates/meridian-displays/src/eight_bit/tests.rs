use super::*;

fn identity(connector: &str, serial: &str) -> Identity {
    Identity {
        connector: connector.to_owned(),
        make: "Meridian".to_owned(),
        model: "Wide 27".to_owned(),
        serial: serial.to_owned(),
    }
}

#[test]
fn a_display_is_held_on_any_connector_by_its_serial_number() {
    let held = [identity("DP-1", "A1")];
    assert!(is_held(&held, &identity("DP-2", "A1")));
    assert!(!is_held(&held, &identity("DP-1", "B2")));
}

#[test]
fn look_alikes_without_a_serial_number_are_held_by_connector() {
    let held = [identity("DP-1", "")];
    assert!(is_held(&held, &identity("DP-1", "")));
    assert!(!is_held(&held, &identity("DP-2", "")));
}
