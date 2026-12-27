use super::*;

fn identity(connector: &str, serial: &str) -> Identity {
    Identity {
        connector: connector.to_owned(),
        make: "Meridian".to_owned(),
        model: "Wide 27".to_owned(),
        serial: serial.to_owned(),
    }
}

fn kept(identity: Identity) -> Kept {
    Kept {
        identity,
        enabled: true,
        width: 0,
        height: 0,
        refresh: 0,
        x: 0,
        y: 0,
        transform: 0,
        scale: 1.0,
        primary: false,
        variable_refresh_rate: false,
        hdr: false,
    }
}

#[test]
fn a_serial_number_follows_a_display_to_another_connector() {
    assert!(identity("DP-1", "A1").same_as(&identity("DP-2", "A1")));
    assert!(!identity("DP-1", "A1").same_as(&identity("DP-1", "B2")));
}

#[test]
fn without_serial_numbers_the_connector_tells_displays_apart() {
    assert!(identity("DP-1", "").same_as(&identity("DP-1", "")));
    assert!(!identity("DP-1", "").same_as(&identity("DP-2", "")));
}

#[test]
fn a_layout_is_for_exactly_its_displays() {
    let alone = vec![kept(identity("DP-1", "A1"))];
    let pair = vec![kept(identity("DP-1", "A1")), kept(identity("DP-2", "B2"))];
    let layouts = [alone.clone(), pair.clone()];
    let connected = [identity("DP-1", "A1")];
    assert_eq!(layout_for(&layouts, &connected), Some(&alone));
    let connected = [identity("DP-2", "B2"), identity("HDMI-1", "A1")];
    assert_eq!(layout_for(&layouts, &connected), Some(&pair));
    assert_eq!(layout_for(&layouts, &[identity("DP-3", "C3")]), None);
}

#[test]
fn look_alikes_are_kept_by_their_connector() {
    let mut left = kept(identity("DP-1", ""));
    left.x = 0;
    let mut right = kept(identity("DP-2", ""));
    right.x = 1920;
    let layout = vec![left, right];
    assert_eq!(
        kept_in(&layout, &identity("DP-2", "")).map(|kept| kept.x),
        Some(1920)
    );
}

#[test]
fn same_displays_rejects_mismatched_multiplicities_with_shared_serials() {
    let a1 = identity("DP-1", "00000000");
    let a2 = identity("DP-2", "00000000");
    let b1 = identity("HDMI-1", "11111111");
    let b2 = identity("HDMI-2", "11111111");
    let layout = vec![kept(a1.clone()), kept(b1.clone()), kept(b2)];
    let layouts = [layout];
    assert_eq!(layout_for(&layouts, &[a1, a2, b1]), None);
}

#[test]
fn match_layout_pairs_shifted_identical_monitors_one_to_one() {
    let mut left = kept(identity("DP-1", "00000000"));
    left.x = 0;
    left.primary = true;
    let mut right = kept(identity("DP-2", "00000000"));
    right.x = 1920;
    right.primary = false;
    let layout = vec![left, right];

    let connected = [identity("DP-3", "00000000"), identity("DP-4", "00000000")];
    let matched = match_layout(&layout, &connected).expect("layout matches");
    assert_eq!(matched.len(), 2);
    assert_eq!((matched[0].x, matched[0].primary), (0, true));
    assert_eq!((matched[1].x, matched[1].primary), (1920, false));
}
