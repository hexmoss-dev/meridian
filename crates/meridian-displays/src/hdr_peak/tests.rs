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
fn a_peak_follows_its_display_by_serial_number() {
    let peaks = [HdrPeak {
        identity: identity("DP-1", "A1"),
        peak: 600.0,
    }];
    assert_eq!(peak_of(&peaks, &identity("DP-2", "A1")), Some(600.0));
    assert_eq!(peak_of(&peaks, &identity("DP-1", "B2")), None);
}
