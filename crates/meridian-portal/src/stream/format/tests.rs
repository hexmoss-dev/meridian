use super::{CapabilityAction, checked_shm_layout, update_peer_capability};

#[test]
fn checked_shm_layout_rejects_non_positive_and_overflow() {
    assert_eq!(checked_shm_layout(0, 100), None);
    assert_eq!(checked_shm_layout(100, -1), None);
    assert_eq!(checked_shm_layout(i32::MAX, 1), None);
    assert_eq!(checked_shm_layout(65536, 65536), None);
    assert_eq!(checked_shm_layout(1920, 1080), Some((7680, 8_294_400)));
}

#[test]
fn peer_capability_reannounces_when_device_negotiation_flips() {
    let mut known = false;
    let mut negotiates = false;

    assert_eq!(
        update_peer_capability(&mut known, &mut negotiates, true),
        CapabilityAction::AnnounceAndActivate
    );
    assert!(known);
    assert!(negotiates);

    assert_eq!(
        update_peer_capability(&mut known, &mut negotiates, true),
        CapabilityAction::None
    );

    assert_eq!(
        update_peer_capability(&mut known, &mut negotiates, false),
        CapabilityAction::Announce
    );
    assert!(!negotiates);

    assert_eq!(
        update_peer_capability(&mut known, &mut negotiates, true),
        CapabilityAction::Announce
    );
    assert!(negotiates);
}
