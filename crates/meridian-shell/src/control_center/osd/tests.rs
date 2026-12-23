use std::time::Duration;

use meridian_config::groups::Motion;
use meridian_toolkit::testing::Driver;

use super::{Cover, Message, Pill, SHOWN_MSEC, SONG_SHOWN_MSEC, Sets, osd_dwell};

fn osd_driver() -> Driver<Pill> {
    Driver::new(|sender| Pill {
        sender,
        shows: None,
        shown: 0,
        timer: None,
        held: false,
        slid: Box::new(|_, _, _| {}),
        bottom: 0,
    })
}

#[test]
fn a_song_replacing_a_held_slider_clears_held_and_arms_the_hide_timer() {
    let mut driver = osd_driver();
    driver.send(Message::Setting(
        "audio-volume-medium-symbolic".to_owned(),
        Some((0.5, 1.0, Sets::Volume)),
    ));
    driver.send(Message::Slid(Sets::Volume, 0.6, true));
    assert!(driver.with(|pill| pill.held && pill.timer.is_none()));

    driver.send(Message::Song(
        "Track".to_owned(),
        "Artist".to_owned(),
        Cover::None,
    ));
    assert!(
        driver.with(|pill| !pill.held),
        "song OSD must clear held state from the replaced slider"
    );
    assert!(
        driver.with(|pill| pill.timer.is_some()),
        "song OSD must arm a hide timer so it does not stay stuck visible"
    );
    let shown = driver.with(|pill| pill.shown);
    driver.send(Message::Hide(shown));
    assert!(driver.with(|pill| pill.shows.is_none()));
}

#[test]
fn a_late_slide_event_does_not_hold_a_song_osd_open() {
    let mut driver = osd_driver();
    driver.send(Message::Song(
        "Track".to_owned(),
        "Artist".to_owned(),
        Cover::None,
    ));
    assert!(driver.with(|pill| !pill.held && pill.timer.is_some()));

    driver.send(Message::Slid(Sets::Volume, 0.6, true));
    assert!(
        driver.with(|pill| !pill.held && pill.timer.is_some()),
        "late slider event must not set held or disarm the song OSD hide timer"
    );
}

#[test]
fn osd_reading_dwell_is_constant_wall_clock_regardless_of_motion_speed() {
    for speed in [0.5, 1.0, 2.0] {
        let motion = Motion {
            speed,
            ..Motion::default()
        };
        if (speed - 1.0).abs() > f64::EPSILON {
            assert_ne!(crate::motion::at_speed_for(&motion, SHOWN_MSEC), SHOWN_MSEC);
            assert_ne!(
                crate::motion::at_speed_for(&motion, SONG_SHOWN_MSEC),
                SONG_SHOWN_MSEC
            );
        }
        assert_eq!(osd_dwell(SHOWN_MSEC), Duration::from_millis(1500));
        assert_eq!(osd_dwell(SONG_SHOWN_MSEC), Duration::from_millis(3000));
    }
}
