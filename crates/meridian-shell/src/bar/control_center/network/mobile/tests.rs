use super::*;

#[test]
fn the_tile_tells_the_network_or_what_keeps_the_modem_off_one() {
    let modem = |state| Modem {
        state,
        operator: "Home Mobile".to_owned(),
        technology: Some(meridian_modem::Technology::HspaPlus),
        ..Modem::default()
    };
    assert_eq!(
        status(&modem(State::Registered), true),
        "Home Mobile · HSPA+"
    );
    assert_eq!(status(&modem(State::Registered), false), "Off");
    assert_eq!(status(&modem(State::Searching), true), "Searching…");
    assert_eq!(status(&modem(State::NoSim), true), "No SIM");
    assert_eq!(status(&modem(State::Locked), false), "SIM Locked");
    let abroad = Modem {
        roaming: true,
        ..modem(State::Registered)
    };
    assert_eq!(status(&abroad, true), "Home Mobile · Roaming");
}
