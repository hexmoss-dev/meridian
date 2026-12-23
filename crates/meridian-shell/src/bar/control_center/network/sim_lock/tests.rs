use super::*;

#[test]
fn the_card_tells_the_tries_left_and_the_operator() {
    let sim = Sim {
        operator: "Home Mobile".to_owned(),
        ..Sim::default()
    };
    assert_eq!(
        question(&sim, Lock::Pin, Some(2)).body,
        "Enter the PIN of the SIM from Home Mobile. 2 tries left."
    );
    assert_eq!(
        question(&Sim::default(), Lock::Pin, None).body,
        "Enter the PIN of the SIM."
    );
    let blocked = question(&sim, Lock::Puk, Some(1));
    assert_eq!(blocked.heading, "SIM PUK");
    assert!(blocked.body.ends_with("1 try left."));
}
