use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

use super::{
    ASK_AGAIN, Rules, SCAN_INTERVAL, SWITCH_LOOKS, Switched, Target, due, next_scan_delay, plan,
};

#[test]
fn a_display_switching_hdr_is_looked_at_until_it_says_the_same_twice() {
    let mut switched = Switched::default();
    assert_eq!(switched.looked(None), (false, false));
    assert_eq!(switched.looked(Some(0.3)), (true, false));
    assert_eq!(switched.looked(Some(0.9)), (true, false));
    assert_eq!(switched.looked(None), (false, false));
    assert_eq!(switched.looked(Some(0.9)), (false, true));
}

#[test]
fn a_display_that_stays_silent_after_switching_hdr_is_let_be() {
    let mut switched = Switched::default();
    for _ in 1..SWITCH_LOOKS {
        assert_eq!(switched.looked(None), (false, false));
    }
    assert_eq!(switched.looked(None), (false, true));
}

#[test]
fn a_display_given_up_on_is_asked_again_a_minute_later() {
    let start = Instant::now();
    let given_up = HashMap::from([("DP-1".to_owned(), start)]);
    assert_eq!(due(&given_up, start + Duration::from_secs(3)), [""; 0]);
    assert_eq!(due(&given_up, start + ASK_AGAIN), ["DP-1"]);
}

const DISPLAYS: [&str; 3] = ["eDP-1", "DP-1", "HDMI-A-1"];

#[test]
fn a_level_goes_to_the_display_it_is_for() {
    let rules = Rules::default();
    assert_eq!(
        plan(&DISPLAYS, Target::Main, 0.4, rules),
        Some((vec!["eDP-1"], 0.4))
    );
    assert_eq!(
        plan(&DISPLAYS, Target::Named("DP-1"), 0.4, rules),
        Some((vec!["DP-1"], 0.4))
    );
    assert_eq!(
        plan(&DISPLAYS, Target::All, 0.4, rules),
        Some((DISPLAYS.to_vec(), 0.4))
    );
    assert_eq!(plan(&DISPLAYS, Target::Named("DP-9"), 0.4, rules), None);
}

#[test]
fn with_the_same_brightness_everywhere_every_display_follows() {
    let rules = Rules {
        same: true,
        lowest: 0.0,
    };
    for target in [Target::Main, Target::Named("HDMI-A-1")] {
        assert_eq!(
            plan(&DISPLAYS, target, 0.7, rules),
            Some((DISPLAYS.to_vec(), 0.7))
        );
    }
    assert_eq!(plan(&DISPLAYS, Target::Named("DP-9"), 0.7, rules), None);
}

#[test]
fn no_level_goes_below_the_lowest_or_above_full() {
    let rules = Rules {
        same: false,
        lowest: 0.1,
    };
    assert_eq!(
        plan(&DISPLAYS, Target::Main, 0.02, rules),
        Some((vec!["eDP-1"], 0.1))
    );
    assert_eq!(
        plan(&DISPLAYS, Target::Main, 1.5, rules),
        Some((vec!["eDP-1"], 1.0))
    );
}

#[test]
fn without_displays_nothing_is_set_and_nothing_is_wrong() {
    assert_eq!(
        plan(&[], Target::Main, 0.5, Rules::default()),
        Some((Vec::new(), 0.5))
    );
}

#[test]
fn lit_actual_ignores_blanking_zero_and_powered_down_backlight() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path();
    let dir_bl = root.join("class/backlight/panel");
    std::fs::create_dir_all(&dir_bl).expect("create backlight dir");
    let backlight = super::Backlight {
        name: "panel".to_owned(),
        max: 100,
        connector: "DSI-1".to_owned(),
    };

    std::fs::write(dir_bl.join("actual_brightness"), "40\n").expect("write actual");
    assert_eq!(backlight.lit_actual(root), Some(40));

    std::fs::write(dir_bl.join("actual_brightness"), "0\n").expect("write zero");
    assert_eq!(backlight.lit_actual(root), None);

    std::fs::write(dir_bl.join("actual_brightness"), "40\n").expect("restore actual");
    std::fs::write(dir_bl.join("bl_power"), "4\n").expect("write bl_power off");
    assert_eq!(backlight.lit_actual(root), None);

    std::fs::write(dir_bl.join("bl_power"), "0\n").expect("write bl_power on");
    assert_eq!(backlight.lit_actual(root), Some(40));
}

#[test]
fn next_scan_delay_disarms_when_settled_and_schedules_retries() {
    let start = Instant::now();
    let empty = HashMap::new();

    assert_eq!(
        next_scan_delay(true, false, false, &empty, start),
        None,
        "settled connected state with no pending work must arm no timer"
    );
    assert_eq!(
        next_scan_delay(false, false, false, &empty, start),
        Some(SCAN_INTERVAL),
        "disconnected compositor picture must retry at SCAN_INTERVAL"
    );
    assert_eq!(
        next_scan_delay(true, true, false, &empty, start),
        Some(SCAN_INTERVAL),
        "pending DDC probe retries must schedule SCAN_INTERVAL"
    );
    assert_eq!(
        next_scan_delay(true, false, true, &empty, start),
        Some(SCAN_INTERVAL),
        "active HDR switch queries must schedule SCAN_INTERVAL"
    );

    let given_up = HashMap::from([
        ("DP-1".to_owned(), start),
        ("HDMI-A-1".to_owned(), start + Duration::from_secs(20)),
    ]);
    assert_eq!(
        next_scan_delay(
            true,
            false,
            false,
            &given_up,
            start + Duration::from_secs(10)
        ),
        Some(ASK_AGAIN.saturating_sub(Duration::from_secs(10))),
        "only given_up entries must schedule directly at the earliest ASK_AGAIN deadline"
    );
    assert_eq!(
        next_scan_delay(true, false, false, &given_up, start + ASK_AGAIN),
        Some(Duration::ZERO),
        "elapsed given_up entry must not underflow"
    );
}
