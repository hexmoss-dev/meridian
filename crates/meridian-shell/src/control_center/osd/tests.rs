use std::time::Duration;

use meridian_config::groups::Motion;
use meridian_toolkit::testing::Driver;

use super::{
    BASE_BOTTOM_MARGIN, Cover, MARGIN, Message, Pill, SHOWN_MSEC, SONG_SHOWN_MSEC, Sets,
    osd_bottom_margin, osd_dwell,
};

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
fn late_cover_update_does_not_open_closed_osd() {
    let mut driver = osd_driver();
    driver.send(Message::Cover(Cover::None));
    assert!(
        driver.with(|pill| pill.shows.is_none() && pill.timer.is_none()),
        "cover update must not open the OSD when no song is shown"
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

#[test]
fn osd_pill_shows_and_hides_across_all_motion_presets() {
    use meridian_motion::MotionStyle;
    use meridian_toolkit::{
        Context,
        style::Choices,
        surface::{Component, Surface},
    };

    struct StyledPill {
        motion_style: MotionStyle,
        inner: Pill,
    }

    impl Component for StyledPill {
        type Message = Message;

        fn choices(&self, session: Choices) -> Choices {
            Choices {
                motion_style: self.motion_style,
                ..self.inner.choices(session)
            }
        }

        fn update(&mut self, message: Message) {
            self.inner.update(message);
        }

        fn view(&self, cx: &Context) -> Vec<Surface<Message>> {
            self.inner.view(cx)
        }
    }

    for motion_style in [
        MotionStyle::DepthPeel,
        MotionStyle::MagneticFan,
        MotionStyle::StackLift,
    ] {
        let mut driver = Driver::new(|sender| StyledPill {
            motion_style,
            inner: Pill {
                sender,
                shows: None,
                shown: 0,
                timer: None,
                held: false,
                slid: Box::new(|_, _, _| {}),
                bottom: 0,
            },
        });
        driver.send(Message::Song(
            "Track".to_owned(),
            "Artist".to_owned(),
            Cover::None,
        ));
        assert!(
            driver.shows("Track"),
            "OSD shows song under {motion_style:?}"
        );
        let shown = driver.with(|pill| pill.inner.shown);
        driver.send(Message::Hide(shown));
        assert!(driver.with(|pill| pill.inner.shows.is_none()));
    }
}

#[test]
fn osd_margins_preserve_resting_height_and_clear_motion_travel() {
    use meridian_motion::MotionStyle;

    let dock_clearance = 80;
    assert_eq!(MARGIN.bottom, 52.0);
    assert_eq!(
        osd_bottom_margin(dock_clearance) + MARGIN.bottom as i32,
        dock_clearance + BASE_BOTTOM_MARGIN,
        "expanded surface margin must keep resting OSD height unchanged"
    );
    assert_eq!(osd_bottom_margin(0), 0);

    let fan = crate::motion::osd_pose(MotionStyle::MagneticFan);
    assert!(
        MARGIN.bottom >= fan.offset.1 + BASE_BOTTOM_MARGIN as f32,
        "bottom margin must clear MagneticFan entrance plus shadow"
    );
    let lift = crate::motion::osd_pose(MotionStyle::StackLift);
    let bloom_reach = (lift.lift * 1.4).clamp(6.0, 22.0) + (lift.lift * 0.25).clamp(1.0, 4.0);
    let bloom_drop = (lift.lift * 0.7).clamp(3.0, 10.0);
    assert!(
        MARGIN.bottom >= lift.offset.1 + bloom_reach + bloom_drop,
        "bottom margin must clear StackLift entrance plus shadow bloom"
    );
    assert!(
        MARGIN.top >= lift.lift * 1.4 + bloom_reach,
        "top margin must clear StackLift upward impulse and shadow bloom"
    );
}
