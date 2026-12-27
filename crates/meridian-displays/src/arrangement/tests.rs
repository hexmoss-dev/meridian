use super::*;

fn mode(width: i32, height: i32, refresh: i32, preferred: bool) -> Mode {
    Mode {
        width,
        height,
        refresh,
        preferred,
    }
}

fn head(name: &str, modes: Vec<Mode>, x: i32) -> Head {
    Head {
        name: name.to_owned(),
        current: modes.first().copied(),
        modes,
        enabled: true,
        x,
        scale: 1.0,
        ..Head::default()
    }
}

fn wide() -> Head {
    head(
        "DP-1",
        vec![
            mode(2560, 1440, 59951, true),
            mode(2560, 1440, 143_912, false),
            mode(1920, 1080, 60000, false),
            mode(1920, 1080, 50000, false),
        ],
        0,
    )
}

fn office(x: i32) -> Head {
    head(
        "DP-2",
        vec![
            mode(1920, 1080, 60000, true),
            mode(1920, 1080, 75000, false),
        ],
        x,
    )
}

#[test]
fn a_size_keeps_its_rate_or_takes_the_preferred_or_fastest() {
    let mut setup = Setup::of(&wide());
    setup.set_size(1920, 1080);
    assert_eq!(setup.refresh, 60000);
    setup.refresh = 50000;
    setup.set_size(1920, 1080);
    assert_eq!(setup.refresh, 50000);
    setup.set_size(2560, 1440);
    assert_eq!(setup.refresh, 59951);
}

#[test]
fn a_display_that_shrinks_keeps_its_neighbour_touching() {
    let mut setups = vec![Setup::of(&wide()), Setup::of(&office(2560))];
    let before = setups[0].clone();
    setups[0].scale = 2.0;
    let after = setups[0].clone();
    keep_touching(&mut setups, &before, &after);
    assert_eq!(setups[1].x, 1280);
}

#[test]
fn a_display_turned_on_goes_right_of_the_others_in_its_preferred_mode() {
    let mut off = office(0);
    off.enabled = false;
    off.current = None;
    let mut setups = vec![Setup::of(&wide()), Setup::of(&off)];
    turn_on(&mut setups, 1);
    assert_eq!(
        (setups[1].x, setups[1].width, setups[1].refresh),
        (2560, 1920, 60000)
    );
}

#[test]
fn mirroring_takes_the_largest_size_all_have() {
    let mut setups = vec![Setup::of(&wide()), Setup::of(&office(2560))];
    assert!(!mirrored(&setups));
    assert!(mirror(&mut setups));
    assert!(mirrored(&setups));
    assert_eq!((setups[0].width, setups[0].refresh), (1920, 60000));
    assert_eq!(setups[1].x, 0);
}

#[test]
fn joining_puts_them_side_by_side_in_order() {
    let mut setups = vec![Setup::of(&wide()), Setup::of(&office(0))];
    setups[0].x = 10;
    join(&mut setups);
    assert_eq!((setups[1].x, setups[0].x), (0, 1920));
}

#[test]
fn mirroring_rejects_single_mode_panel_without_common_size() {
    let panel = head("DSI-1", vec![mode(1800, 2880, 120_000, true)], 0);
    let mut setups = vec![Setup::of(&panel), Setup::of(&wide())];
    assert!(!mirror(&mut setups));
}

#[test]
fn mirroring_handles_large_dimensions_without_area_overflow() {
    let first = head(
        "DP-1",
        vec![
            mode(50_000, 50_000, 60_000, false),
            mode(60_000, 60_000, 60_000, true),
        ],
        0,
    );
    let second = head(
        "DP-2",
        vec![
            mode(50_000, 50_000, 60_000, false),
            mode(60_000, 60_000, 60_000, true),
        ],
        50_000,
    );
    let mut setups = vec![Setup::of(&first), Setup::of(&second)];
    assert!(mirror(&mut setups));
    assert_eq!((setups[0].width, setups[0].height), (60_000, 60_000));
}

#[test]
fn invalid_scale_and_extreme_positions_do_not_overflow_or_panic() {
    for bad_scale in [0.0, -2.0, f64::NAN, f64::INFINITY] {
        let mut setup = Setup::of(&wide());
        setup.scale = bad_scale;
        assert_eq!(setup.logical_width(), 2560);
        assert_eq!(setup.logical_height(), 1440);
    }

    let mut setups = vec![Setup::of(&wide()), Setup::of(&office(i32::MAX))];
    let before = setups[1].clone();
    setups[1].scale = 2.0;
    let after = setups[1].clone();
    keep_touching(&mut setups, &before, &after);

    let mut off = office(0);
    off.enabled = false;
    let mut turn_setups = vec![Setup::of(&office(i32::MAX)), Setup::of(&off)];
    turn_on(&mut turn_setups, 1);
    assert_eq!(turn_setups[1].x, i32::MAX);

    let mut join_setups = vec![Setup::of(&wide()), Setup::of(&office(0))];
    join_setups[0].width = i32::MAX;
    join(&mut join_setups);
    assert_eq!(join_setups[1].x, i32::MAX);
}
