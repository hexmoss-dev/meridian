use std::time::{Duration, Instant};

use super::{HeldSlider, KeyStep, SLID_KEPT, Slider};

fn at(ms: u64) -> Instant {
    thread_local!(static START: Instant = Instant::now());
    START.with(|start| *start + Duration::from_millis(ms))
}

#[test]
fn a_held_key_steps_on_from_what_it_set() {
    let mut last = KeyStep::default();
    assert!((last.stepped(at(10_000), 0.5, 0.05, 1.0) - 0.55).abs() < 1e-9);
    // The service has not caught up yet.
    assert!((last.stepped(at(10_100), 0.5, 0.05, 1.0) - 0.6).abs() < 1e-9);
    // Let go for long, it starts from what the service says.
    assert!((last.stepped(at(20_000), 0.3, 0.05, 1.0) - 0.35).abs() < 1e-9);
}

#[test]
fn a_key_steps_on_from_a_level_set_elsewhere_meanwhile() {
    let mut last = KeyStep::default();
    assert!((last.stepped(at(10_000), 0.1, -0.05, 1.0) - 0.05).abs() < 1e-9);
    // Caught up with the key, then turned up with the slider, all
    // within the moment a held key would take.
    assert!((last.stepped(at(10_100), 0.8, -0.05, 1.0) - 0.75).abs() < 1e-9);
}

#[test]
fn keys_go_no_louder_than_normal_unless_it_already_is() {
    let mut last = KeyStep::default();
    assert!((last.stepped(at(10_000), 0.98, 0.05, 1.0) - 1.0).abs() < 1e-9);
    let mut last = KeyStep::default();
    assert!((last.stepped(at(10_000), 1.2, 0.05, 1.0) - 1.2).abs() < 1e-9);
    assert!((last.stepped(at(30_000), 0.02, -0.05, 1.0)).abs() < 1e-9);
}

#[test]
fn a_released_slider_keeps_its_value_until_settled() {
    let held = HeldSlider::new(Slider::Volume, 0.75, true, at(10_000));
    assert_eq!(held.shown(&Slider::Volume, at(20_000)), Some(0.75));
    assert_eq!(held.shown(&Slider::Brightness, at(10_000)), None);
    assert!(held.same_value(&Slider::Volume, 0.75));
    assert!(!held.same_value(&Slider::Volume, 0.80));
    assert!(!held.settled(at(20_000)));

    let released = HeldSlider::new(Slider::Volume, 0.75, false, at(10_000));
    assert!(!released.same_value(&Slider::Volume, 0.75));
    assert_eq!(released.shown(&Slider::Volume, at(10_100)), Some(0.75));
    assert!(!released.settled(at(10_100)));
    let after = at(10_000) + SLID_KEPT;
    assert_eq!(released.shown(&Slider::Volume, after), None);
    assert!(released.settled(after));
}

#[test]
fn display_view_only_builds_brightness_rows_without_hdr_sliders() {
    let one = (0.7, vec![("DP-1".to_owned(), 0.7, true)]);
    let rows = super::brightness_rows(Some(&one), true, |_, level| level, str::to_owned);
    assert_eq!(rows.len(), 1);
    let empty = super::brightness_rows(None, true, |_, level| level, str::to_owned);
    assert!(empty.is_empty());
}

#[test]
fn media_key_dispatch_splits_pause_stop_and_suppresses_avrcp_play() {
    assert_eq!(
        super::media_method_for_key("play-pause", false, false),
        Some("PlayPause")
    );
    assert_eq!(
        super::media_method_for_key("play-pause", true, false),
        Some("PlayPause")
    );
    assert_eq!(
        super::media_method_for_key("avrcp-play", false, false),
        Some("PlayPause")
    );
    assert_eq!(
        super::media_method_for_key("avrcp-play", false, true),
        Some("PlayPause")
    );
    assert_eq!(super::media_method_for_key("avrcp-play", true, false), None);
    assert_eq!(
        super::media_method_for_key("avrcp-play", true, true),
        Some("Pause")
    );
    assert_eq!(
        super::media_method_for_key("media-pause", false, false),
        Some("Pause")
    );
    assert_eq!(
        super::media_method_for_key("media-pause", true, true),
        Some("Pause")
    );
    assert_eq!(
        super::media_method_for_key("media-stop", false, false),
        Some("Stop")
    );
    assert_eq!(
        super::media_method_for_key("media-stop", true, true),
        Some("Stop")
    );
    assert_eq!(
        super::media_method_for_key("next-track", true, false),
        Some("Next")
    );
    assert_eq!(
        super::media_method_for_key("previous-track", true, false),
        Some("Previous")
    );
}

#[test]
fn control_center_level_slider_updates_value_under_shell_glass() {
    use meridian_toolkit::{
        Context, empty,
        surface::{Component, Surface, WindowOptions, window},
        testing::Driver,
    };

    use crate::bar::{Bars, Message, control_center::Event};

    struct LevelHost {
        value: f64,
        events: Vec<(f64, bool)>,
    }

    impl Component for LevelHost {
        type Message = Message;

        fn update(&mut self, message: Message) {
            if let Message::Center(Event::Slide(Slider::Volume, value, held)) = message {
                self.value = value;
                self.events.push((value, held));
            }
        }

        fn view(&self, _: &Context) -> Vec<Surface<Message>> {
            vec![window(
                "level-host",
                WindowOptions::new().title("Level Host"),
                Bars::level(
                    Slider::Volume,
                    (empty(), "Volume".to_owned()),
                    None,
                    (self.value, 1.0),
                ),
            )]
        }
    }

    let mut driver = Driver::with_size(240.0, 52.0, |_| LevelHost {
        value: 0.4,
        events: Vec::new(),
    });
    assert!((driver.numeric_value_of("Volume").expect("volume slider") - 40.0).abs() < 1e-3);
    driver.set_value("Volume", 75.0);
    assert!((driver.numeric_value_of("Volume").expect("updated slider") - 75.0).abs() < 1e-3);
    assert!(driver.with(|host| { host.events.iter().any(|&(v, _)| (v - 0.75).abs() < 1e-3) }));
}
