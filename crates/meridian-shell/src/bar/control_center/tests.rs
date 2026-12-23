use super::*;

#[test]
fn page_turn_with_zero_linger_skips_leaving_state() {
    let mut current = Page::Card;
    let mut leaving = None;
    assert_eq!(
        apply_page_turn(&mut current, &mut leaving, Page::Network, Duration::ZERO),
        PageTurn::Immediate
    );
    assert_eq!(current, Page::Network);
    assert_eq!(leaving, None);
}

#[test]
fn rapid_back_navigation_clears_leaving_instead_of_duplicating_key() {
    let linger = Duration::from_millis(200);
    let mut current = Page::Card;
    let mut leaving = None;
    assert_eq!(
        apply_page_turn(&mut current, &mut leaving, Page::Network, linger),
        PageTurn::Fade(linger)
    );
    assert_eq!(current, Page::Network);
    assert_eq!(leaving, Some(Page::Card));

    assert_eq!(
        apply_page_turn(&mut current, &mut leaving, Page::Card, linger),
        PageTurn::Immediate
    );
    assert_eq!(current, Page::Card);
    assert_eq!(leaving, None);
}

#[test]
fn rapid_redirect_preserves_original_leaving_page_without_duplicate() {
    let linger = Duration::from_millis(200);
    let mut current = Page::Card;
    let mut leaving = None;
    assert_eq!(
        apply_page_turn(&mut current, &mut leaving, Page::Network, linger),
        PageTurn::Fade(linger)
    );
    assert_eq!(
        apply_page_turn(&mut current, &mut leaving, Page::Bluetooth, linger),
        PageTurn::Fade(linger)
    );
    assert_eq!(current, Page::Bluetooth);
    assert_eq!(leaving, Some(Page::Card));
    assert_ne!(Some(current), leaving);
}

#[test]
fn turning_to_same_page_is_unchanged() {
    let linger = Duration::from_millis(200);
    let mut current = Page::Network;
    let mut leaving = Some(Page::Card);
    assert_eq!(
        apply_page_turn(&mut current, &mut leaving, Page::Network, linger),
        PageTurn::Unchanged
    );
    assert_eq!(current, Page::Network);
    assert_eq!(leaving, Some(Page::Card));
}
