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

struct StandaloneHost;

impl meridian_toolkit::surface::Component for StandaloneHost {
    type Message = crate::bar::Message;

    fn update(&mut self, _: crate::bar::Message) {}

    fn view(
        &self,
        _: &meridian_toolkit::Context,
    ) -> Vec<meridian_toolkit::surface::Surface<crate::bar::Message>> {
        use meridian_toolkit::{
            Align, WidgetLayout, column, icon, menu_card,
            surface::{WindowOptions, window},
        };

        use crate::bar::{
            Bars,
            control_center::{Event, view::STATUS_CARD_WIDTH},
        };

        let output = Bars::knob_level(
            Slider::Volume,
            super::slider_button(
                "audio-volume-medium-symbolic",
                "Mute".to_owned(),
                Event::Mute,
            ),
            "Speakers".to_owned(),
            (0.5, 1.0),
        );
        let app = Bars::compact_app_level(
            Slider::App(7),
            icon("audio-x-generic-symbolic", 16.0).into(),
            "Player".to_owned(),
            (1.2, 1.5),
        );
        let card = menu_card(
            column![output, app]
                .min_size(STATUS_CARD_WIDTH, 0.0)
                .max_width(STATUS_CARD_WIDTH),
        )
        .align(Align::Start, Align::Start);
        vec![window("standalone", WindowOptions::new(), card)]
    }
}

struct CenterHost;

impl meridian_toolkit::surface::Component for CenterHost {
    type Message = crate::bar::Message;

    fn update(&mut self, _: crate::bar::Message) {}

    fn view(
        &self,
        _: &meridian_toolkit::Context,
    ) -> Vec<meridian_toolkit::surface::Surface<crate::bar::Message>> {
        use meridian_toolkit::{
            empty,
            surface::{WindowOptions, window},
        };

        let bar = crate::bar::Bars::level(
            Slider::Volume,
            (empty(), "Speakers".to_owned()),
            None,
            (0.5, 1.0),
        );
        vec![window("center", WindowOptions::new(), bar)]
    }
}

#[test]
fn standalone_volume_sliders_render_circular_knobs_while_control_center_keeps_level_bars() {
    use meridian_toolkit::testing::Driver;

    use crate::bar::control_center::controls::CARD_TILES;

    let metrics = meridian_toolkit::density_metrics();
    let standalone = Driver::with_size(320.0, 220.0, |_| StandaloneHost);
    let standalone_rects: Vec<(f32, f32)> = standalone
        .drawn_backgrounds()
        .into_iter()
        .map(|rect| (rect.rect.width, rect.rect.height))
        .collect();
    let is_knob = |&(width, height): &(f32, f32)| {
        (width - metrics.slider_knob).abs() < 0.5 && (height - metrics.slider_knob).abs() < 0.5
    };
    let is_track =
        |&(width, height): &(f32, f32)| (height - metrics.slider_track).abs() < 0.5 && width > 80.0;
    let is_level_bar =
        |&(width, height): &(f32, f32)| (height - CARD_TILES.height).abs() < 0.5 && width > 80.0;

    assert_eq!(
        standalone_rects.iter().filter(|rect| is_knob(rect)).count(),
        2,
        "standalone volume and app sliders must each draw a circular knob: {standalone_rects:?}"
    );
    assert!(
        standalone_rects
            .iter()
            .filter(|rect| is_track(rect))
            .count()
            >= 2,
        "standalone sliders must draw thin tracks: {standalone_rects:?}"
    );
    assert!(
        !standalone_rects.iter().any(is_level_bar),
        "standalone volume card must not draw Control Center pill level bars"
    );
    assert!(
        (standalone
            .numeric_value_of("Speakers")
            .expect("output slider")
            - 50.0)
            .abs()
            < 1e-3
    );
    assert!((standalone.numeric_value_of("Player").expect("app slider") - 80.0).abs() < 1e-3);

    let center = Driver::with_size(268.0, CARD_TILES.height, |_| CenterHost);
    let center_rects: Vec<(f32, f32)> = center
        .drawn_backgrounds()
        .into_iter()
        .map(|rect| (rect.rect.width, rect.rect.height))
        .collect();
    assert!(
        center_rects.iter().any(is_level_bar),
        "Control Center must keep level_slider pill bars: {center_rects:?}"
    );
    assert!(
        !center_rects.iter().any(is_knob) && !center_rects.iter().any(is_track),
        "Control Center level_slider must not draw knob sliders"
    );
}

struct KnobHost {
    output: f64,
    input: f64,
    app: f64,
    slides: Vec<(Slider, f64, bool)>,
    muted: bool,
    input_muted: bool,
}

impl meridian_toolkit::surface::Component for KnobHost {
    type Message = crate::bar::Message;

    fn update(&mut self, message: crate::bar::Message) {
        use crate::bar::{Message, control_center::Event};

        let Message::Center(event) = message else {
            return;
        };
        match event {
            Event::Slide(slider, value, held) => {
                match slider {
                    Slider::Volume => self.output = value,
                    Slider::Input => self.input = value,
                    Slider::App(7) => self.app = value,
                    _ => {}
                }
                self.slides.push((slider, value, held));
            }
            Event::Mute => self.muted = !self.muted,
            Event::InputMute => self.input_muted = !self.input_muted,
            _ => {}
        }
    }

    fn view(
        &self,
        _: &meridian_toolkit::Context,
    ) -> Vec<meridian_toolkit::surface::Surface<crate::bar::Message>> {
        use meridian_toolkit::{
            Align, WidgetLayout, column, icon, menu_card,
            surface::{WindowOptions, window},
        };

        use crate::bar::{
            Bars,
            control_center::{Event, view::STATUS_CARD_WIDTH},
        };

        let output = Bars::knob_level(
            Slider::Volume,
            super::slider_button(
                "audio-volume-medium-symbolic",
                "Mute Output".to_owned(),
                Event::Mute,
            ),
            "Speakers".to_owned(),
            (self.output, 1.5),
        );
        let input = Bars::knob_level(
            Slider::Input,
            super::slider_button(
                "audio-input-microphone-symbolic",
                "Mute Mic".to_owned(),
                Event::InputMute,
            ),
            "Microphone".to_owned(),
            (self.input, 1.0),
        );
        let app = Bars::compact_app_level(
            Slider::App(7),
            icon("audio-x-generic-symbolic", 16.0).into(),
            "Player".to_owned(),
            (self.app, 1.5),
        );
        let card = menu_card(
            column![output, input, app]
                .min_size(STATUS_CARD_WIDTH, 0.0)
                .max_width(STATUS_CARD_WIDTH),
        )
        .align(Align::Start, Align::Start);
        vec![window("knob-host", WindowOptions::new(), card)]
    }
}

#[test]
fn standalone_knob_sliders_forward_drag_release_keyboard_mute_and_overdrive() {
    use meridian_toolkit::testing::Driver;

    let mut driver = Driver::with_size(320.0, 240.0, |_| KnobHost {
        output: 0.5,
        input: 0.4,
        app: 0.6,
        slides: Vec::new(),
        muted: false,
        input_muted: false,
    });

    // Drag across the output knob slider past normal 100% into overdrive (top = 1.5).
    driver.drag_pointer((90.0, 21.0), (220.0, 21.0));
    driver.with(|host| {
        let held_move = host
            .slides
            .iter()
            .any(|(s, v, held)| *s == Slider::Volume && *held && *v > 1.0);
        let released = host
            .slides
            .last()
            .is_some_and(|(s, v, held)| *s == Slider::Volume && !*held && *v > 1.0);
        assert!(held_move, "expected held overdrive drag: {:?}", host.slides);
        assert!(released, "expected overdrive release: {:?}", host.slides);
    });

    // Keyboard/AT-SPI adjustment preserves range scaling for output, input, and app sliders.
    driver.set_value("Speakers", 80.0);
    driver.set_value("Microphone", 25.0);
    driver.set_value("Player", 100.0);
    driver.with(|host| {
        assert!((host.output - 1.2).abs() < 1e-3, "output {}", host.output);
        assert!((host.input - 0.25).abs() < 1e-3, "input {}", host.input);
        assert!((host.app - 1.5).abs() < 1e-3, "app {}", host.app);
    });
    driver.decrement("Microphone");
    driver.with(|host| {
        assert!(
            (host.input - 0.20).abs() < 1e-3,
            "stepped input {}",
            host.input
        );
    });

    // Mute buttons retain their toggle behavior.
    driver.press("Mute Output");
    driver.press("Mute Mic");
    driver.with(|host| {
        assert!(host.muted);
        assert!(host.input_muted);
    });
}
