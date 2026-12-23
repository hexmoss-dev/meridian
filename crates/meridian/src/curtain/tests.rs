use super::*;

#[test]
fn held_it_stays_black_and_lifted_it_goes() {
    let now = Instant::now();
    let held = Curtain::held(now);
    assert!(held.alpha(now + PATIENCE) >= 1.0);
    assert!(!held.gone(now + PATIENCE));
    assert!(!held.closing());

    let lifting = Curtain::moving(now, 1.0, 0.0, Spring::SLOW);
    let lifted = lifting.alpha(now + Duration::from_millis(160));
    assert!(lifted > 0.3 && lifted < 0.7, "{lifted}");
    assert!(!lifting.gone(now + Duration::from_millis(160)));
    assert!(!lifting.closing());
    assert!(lifting.alpha(now + PATIENCE) <= 0.0);
    assert!(lifting.gone(now + PATIENCE));
}

#[test]
fn going_under_it_ends_black_and_stays() {
    let now = Instant::now();
    let falling = Curtain::moving(now, 0.0, 1.0, Spring::SMOOTH);
    assert!(falling.closing());
    assert!(falling.alpha(now) <= 0.0);
    assert!(falling.alpha(falling.black.ends()) >= 1.0);
    assert!(!falling.gone(falling.black.ends()));
}
