use meridian_modem::Technology;

use super::*;

#[test]
fn a_modem_is_said_to_be_on_its_network_or_what_keeps_it_off_one() {
    let modem = |state, roaming| Modem {
        state,
        roaming,
        operator: "Home Mobile".to_owned(),
        technology: Some(Technology::HspaPlus),
        ..Modem::default()
    };
    assert_eq!(
        status(&modem(State::Registered, false)),
        "Home Mobile · HSPA+"
    );
    assert_eq!(
        status(&modem(State::Registered, true)),
        "Home Mobile · HSPA+ · Roaming"
    );
    assert_eq!(status(&modem(State::NoSim, false)), "No SIM");
    assert_eq!(status(&modem(State::Locked, false)), "The SIM is locked");
    assert_eq!(
        status(&modem(State::Searching, false)),
        "Searching for a network…"
    );
}

#[test]
fn the_access_point_in_use_is_the_one_the_connection_goes_through() {
    let point = AccessPoint {
        apn: "internet".to_owned(),
        username: "home".to_owned(),
        ..AccessPoint::default()
    };
    let gsm = Gsm {
        path: String::new(),
        settings: Gsm::settings_for(&meridian_modem::Sim::default(), &point, ""),
    };
    assert_eq!(MobileNetwork::in_use(Some(&gsm)), Some(point));
    assert_eq!(MobileNetwork::in_use(None), None);
}
