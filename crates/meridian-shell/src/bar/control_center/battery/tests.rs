use super::*;

#[test]
fn battery_status_line_combines_state_and_time_remaining() {
    assert_eq!(
        battery_status_line(CHARGING, Some("0:42".to_owned())).as_deref(),
        Some("Charging · 0:42")
    );
    assert_eq!(
        battery_status_line(DISCHARGING, Some("4:15".to_owned())).as_deref(),
        Some("On Battery · 4:15")
    );
    assert_eq!(
        battery_status_line(FULLY_CHARGED, None).as_deref(),
        Some("Fully Charged")
    );
    assert_eq!(
        battery_status_line(PENDING_CHARGE, None).as_deref(),
        Some("Not Charging")
    );
    assert_eq!(battery_status_line(0, None), None);
}

#[test]
fn profile_display_maps_known_power_modes() {
    assert_eq!(
        super::super::controls::profile_display("power-saver"),
        Some((
            "power-profile-power-saver-symbolic",
            "Power Saver".to_owned()
        ))
    );
    assert_eq!(
        super::super::controls::profile_display("balanced"),
        Some(("power-profile-balanced-symbolic", "Balanced".to_owned()))
    );
    assert_eq!(
        super::super::controls::profile_display("performance"),
        Some((
            "power-profile-performance-symbolic",
            "Performance".to_owned()
        ))
    );
    assert_eq!(super::super::controls::profile_display("unknown"), None);
}
