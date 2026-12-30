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

struct CenterSlidersHost {
    brightness: f64,
    volume: f64,
    tile_page: usize,
    muted: usize,
    opened_outputs: usize,
    held_settings: usize,
}

impl meridian_toolkit::surface::Component for CenterSlidersHost {
    type Message = crate::bar::Message;

    fn update(&mut self, message: crate::bar::Message) {
        use crate::bar::control_center::{Event, Page};
        let crate::bar::Message::Center(event) = message else {
            return;
        };
        match event {
            Event::Slide(Slider::Brightness, value, _) => self.brightness = value,
            Event::Slide(Slider::Volume, value, _) => self.volume = value,
            Event::TilesTurned(page) => self.tile_page = page,
            Event::Mute => self.muted += 1,
            Event::Open(Page::Outputs) => self.opened_outputs += 1,
            Event::Held(_) => self.held_settings += 1,
            _ => {}
        }
    }

    fn view(
        &self,
        _: &meridian_toolkit::Context,
    ) -> Vec<meridian_toolkit::surface::Surface<crate::bar::Message>> {
        use meridian_toolkit::{
            Align, Axis, Insets, Widget, WidgetInput, WidgetLayout, carousel, empty, grid, icon,
            overlay,
            surface::{WindowOptions, window},
        };

        use crate::bar::{
            Bars, Message,
            control_center::{
                CARD_ACROSS, CARD_PADDING, Event, Page,
                controls::CARD_TILES,
                view::{card_frame_box, frame_escape},
            },
        };

        let bright = Bars::level(
            Slider::Brightness,
            (
                icon("display-brightness-symbolic", super::SLIDER_SYMBOL).into(),
                "Brightness".to_owned(),
            ),
            None,
            (self.brightness, 1.0),
        );
        let mute = super::slider_button(
            "audio-volume-medium-symbolic",
            "Mute".to_owned(),
            Event::Mute,
        );
        let more = super::slider_button(
            "go-next-symbolic",
            "Sound Output".to_owned(),
            Event::Open(Page::Outputs),
        );
        let vol = Bars::level(
            Slider::Volume,
            (mute, "Speakers".to_owned()),
            Some(more),
            (self.volume, 1.0),
        );
        let display_tile = overlay![super::slider_tile(CARD_TILES, vec![bright])]
            .on_long_press(Message::Center(Event::Held("displays")))
            .on_secondary_press(|_, _| Message::Center(Event::Held("displays")))
            .align(Align::Fill, Align::Fill)
            .cell(0, 0, 2, 1)
            .key("display");
        let sound_tile = overlay![super::slider_tile(CARD_TILES, vec![vol])]
            .on_long_press(Message::Center(Event::Held("sound")))
            .on_secondary_press(|_, _| Message::Center(Event::Held("sound")))
            .align(Align::Fill, Align::Fill)
            .cell(2, 0, 2, 1)
            .key("sound");
        let cells: Vec<meridian_toolkit::View<Message>> = vec![
            display_tile.into(),
            sound_tile.into(),
            empty().cell(0, 0, 1, 1),
            empty().cell(1, 0, 1, 1),
            empty().cell(2, 0, 1, 1),
            empty().cell(3, 0, 1, 1),
        ];
        let tiles_grid = grid(cells)
            .grid_spacing(CARD_TILES.spacing, CARD_TILES.spacing)
            .grid_homogeneous(true, false)
            .input_overflow()
            .margin(Insets {
                left: CARD_PADDING.left,
                right: CARD_PADDING.right,
                ..Insets::default()
            });
        let pages = carousel(Axis::Across, [tiles_grid.into(), empty()])
            .page(self.tile_page)
            .on_page_changed(|page| Message::Center(Event::TilesTurned(page)));
        let inside = overlay![
            overlay![pages]
                .margin(Insets {
                    left: -CARD_PADDING.left,
                    right: -CARD_PADDING.right,
                    ..Insets::default()
                })
                .margin(CARD_PADDING)
        ];
        let card = card_frame_box(
            CARD_ACROSS,
            400.0,
            meridian_motion::MotionStyle::DepthPeel,
            inside.into(),
            Some(|x, y| Message::Center(Event::PressedAt(x, y))),
            frame_escape,
        )
        .align(Align::Start, Align::Start);
        vec![window("cc-sliders", WindowOptions::default(), card)]
    }
}

#[test]
fn control_center_brightness_and_volume_sliders_respond_to_touch_tap_and_drag_inside_carousel() {
    use meridian_toolkit::testing::Driver;

    use crate::bar::control_center::CARD_ACROSS;

    let mut driver = Driver::with_size(CARD_ACROSS, 400.0, |_| CenterSlidersHost {
        brightness: 0.20,
        volume: 0.20,
        tile_page: 0,
        muted: 0,
        opened_outputs: 0,
        held_settings: 0,
    });
    let mut now = Instant::now();

    // Brightness tile spans x = 12..185 (width 173), y = 12..64 (center y = 38).
    driver.touch_down(1, 12.0 + 173.0 * 0.75, 38.0, now);
    now += Duration::from_millis(32);
    driver.touch_up(1, now);
    let bright_after_tap = driver.with(|h| h.brightness);
    assert!(
        (bright_after_tap - 0.75).abs() < 0.08,
        "touch tap on brightness slider must set ~0.75, got {bright_after_tap}"
    );

    now += Duration::from_millis(50);
    driver.touch_down(2, 12.0 + 173.0 * 0.25, 38.0, now);
    for frac in [0.45_f32, 0.70, 0.95] {
        now += Duration::from_millis(16);
        driver.touch_move(2, 12.0 + 173.0 * frac, 38.0, now);
    }
    now += Duration::from_millis(16);
    driver.touch_up(2, now);
    let (bright_after_drag, page_after_bright) = driver.with(|h| (h.brightness, h.tile_page));
    assert!(
        (bright_after_drag - 0.95).abs() < 0.08,
        "touch drag on brightness slider must reach ~0.95, got {bright_after_drag}"
    );
    assert_eq!(page_after_bright, 0);

    // Volume tile spans x = 195..368 (width 173), y = 12..64 (center y = 38).
    now += Duration::from_millis(50);
    driver.touch_down(3, 195.0 + 173.0 * 0.60, 38.0, now);
    now += Duration::from_millis(32);
    driver.touch_up(3, now);
    let vol_after_tap = driver.with(|h| h.volume);
    assert!(
        (vol_after_tap - 0.60).abs() < 0.08,
        "touch tap on volume slider must set ~0.60, got {vol_after_tap}"
    );

    now += Duration::from_millis(50);
    driver.touch_down(4, 195.0 + 173.0 * 0.50, 38.0, now);
    for frac in [0.65_f32, 0.80, 0.90] {
        now += Duration::from_millis(16);
        driver.touch_move(4, 195.0 + 173.0 * frac, 38.0, now);
    }
    now += Duration::from_millis(16);
    driver.touch_up(4, now);
    let (vol_after_drag, page_after_vol) = driver.with(|h| (h.volume, h.tile_page));
    assert!(
        (vol_after_drag - 0.90).abs() < 0.08,
        "touch drag on volume slider must reach ~0.90, got {vol_after_drag}"
    );
    assert_eq!(page_after_vol, 0);

    // Mute and Outputs buttons inside the Volume bar still respond to touch taps.
    now += Duration::from_millis(50);
    driver.touch_down(5, 195.0 + 24.0, 38.0, now);
    now += Duration::from_millis(32);
    driver.touch_up(5, now);
    now += Duration::from_millis(50);
    driver.touch_down(6, 368.0 - 20.0, 38.0, now);
    now += Duration::from_millis(32);
    driver.touch_up(6, now);
    assert_eq!(driver.with(|h| (h.muted, h.opened_outputs)), (1, 1));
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
            false,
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
            false,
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

fn watch_volume_card_services(
    has_input: bool,
    inputs: Vec<(&'static str, &'static str)>,
    recording: Vec<&'static str>,
) -> (
    tempfile::TempDir,
    meridian_testing::Bus,
    meridian_testing::Service,
    crate::bar::control_center::Services,
) {
    let dir = tempfile::tempdir().expect("tempdir");
    let bus = meridian_testing::Bus::start(dir.path());
    let audio_xml = r#"<interface name="org.hexmoss.meridian.Audio">
        <property name="Outputs" type="a(ss)" access="read"/>
        <property name="DefaultOutput" type="s" access="read"/>
        <property name="HasInput" type="b" access="read"/>
        <property name="InputMuted" type="b" access="read"/>
        <property name="InputVolume" type="d" access="read"/>
        <property name="Inputs" type="a(ss)" access="read"/>
        <property name="DefaultInput" type="s" access="read"/>
    </interface>"#;
    let privacy_xml = r#"<interface name="org.hexmoss.meridian.Privacy">
        <property name="Recording" type="as" access="read"/>
    </interface>"#;
    let service = meridian_testing::Service::builder("org.hexmoss.meridian.Daemon")
        .object_with_properties(
            "/org/hexmoss/meridian/Audio",
            audio_xml,
            [
                (
                    "Outputs",
                    meridian_testing::value(vec![
                        ("speakers", "Speakers"),
                        ("headphones", "Headphones"),
                    ]),
                ),
                ("DefaultOutput", meridian_testing::value("speakers")),
                ("HasInput", meridian_testing::value(has_input)),
                ("InputMuted", meridian_testing::value(false)),
                ("InputVolume", meridian_testing::value(0.4_f64)),
                ("Inputs", meridian_testing::value(inputs)),
                ("DefaultInput", meridian_testing::value("mic")),
            ],
            |_, _| Ok(meridian_testing::Reply::empty()),
        )
        .object_with_properties(
            "/org/hexmoss/meridian/Privacy",
            privacy_xml,
            [("Recording", meridian_testing::value(recording))],
            |_, _| Ok(meridian_testing::Reply::empty()),
        )
        .start(bus.address());

    let mut running = meridian_loop::Loop::new().expect("loop");
    let address = bus.address().to_owned();
    let watched = std::rc::Rc::new(std::cell::RefCell::new(None));
    let out = std::rc::Rc::clone(&watched);
    meridian_loop::spawn(async move {
        let connection = zbus::connection::Builder::address(address.as_str())
            .build()
            .await
            .expect("bus connection");
        let audio = meridian_loop::bus::watch(
            &connection,
            (
                "org.hexmoss.meridian.Daemon",
                "/org/hexmoss/meridian/Audio",
                "org.hexmoss.meridian.Audio",
            ),
            false,
            |_| {},
        )
        .await
        .expect("watch audio");
        let privacy = meridian_loop::bus::watch(
            &connection,
            (
                "org.hexmoss.meridian.Daemon",
                "/org/hexmoss/meridian/Privacy",
                "org.hexmoss.meridian.Privacy",
            ),
            false,
            |_| {},
        )
        .await
        .expect("watch privacy");
        *out.borrow_mut() = Some((audio, privacy));
    });
    running.turn_until(|| {
        watched.borrow().as_ref().is_some_and(|(audio, privacy)| {
            audio.owned()
                && audio.get::<bool>("HasInput").is_some()
                && privacy.owned()
                && privacy.get::<Vec<String>>("Recording").is_some()
        })
    });
    let (audio, privacy) = watched.borrow_mut().take().expect("watched services");
    let services = crate::bar::control_center::Services {
        audio: Some(audio),
        privacy: Some(privacy),
        ..crate::bar::control_center::Services::default()
    };
    (dir, bus, service, services)
}

struct VolumeCardHost {
    services: crate::bar::control_center::Services,
    events: Vec<crate::bar::control_center::Event>,
}

impl meridian_toolkit::surface::Component for VolumeCardHost {
    type Message = crate::bar::Message;

    fn update(&mut self, message: crate::bar::Message) {
        if let crate::bar::Message::Center(event) = message {
            self.events.push(event);
        }
    }

    fn view(
        &self,
        cx: &meridian_toolkit::Context,
    ) -> Vec<meridian_toolkit::surface::Surface<crate::bar::Message>> {
        use meridian_toolkit::{
            Align, WidgetLayout, menu_card,
            surface::{WindowOptions, window},
        };

        use crate::bar::control_center::view::STATUS_CARD_WIDTH;

        let content = super::volume_card_content(
            &self.services,
            cx.style(),
            (0.6, false, 1.0),
            |_, value| value,
            Vec::new(),
        );
        let card = menu_card(
            content
                .min_size(STATUS_CARD_WIDTH, 0.0)
                .max_width(STATUS_CARD_WIDTH),
        )
        .align(Align::Start, Align::Start);
        vec![window("volume-card", WindowOptions::new(), card)]
    }
}

#[test]
fn volume_applet_card_shows_microphone_without_recording_and_hides_when_unavailable() {
    use meridian_toolkit::testing::Driver;

    use crate::bar::control_center::Event;

    let metrics = meridian_toolkit::density_metrics();
    let knob_count = |driver: &Driver<VolumeCardHost>| {
        driver
            .drawn_backgrounds()
            .into_iter()
            .filter(|rect| {
                (rect.rect.width - metrics.slider_knob).abs() < 0.5
                    && (rect.rect.height - metrics.slider_knob).abs() < 0.5
            })
            .count()
    };

    let (_dir, _bus, _service, services) = watch_volume_card_services(
        true,
        vec![("mic", "Built-in Mic"), ("headset", "USB Headset")],
        Vec::new(),
    );
    let mut with_input = Driver::with_size(320.0, 480.0, |_| VolumeCardHost {
        services,
        events: Vec::new(),
    });
    assert_eq!(
        knob_count(&with_input),
        2,
        "volume applet must draw both output and microphone knob sliders when HasInput is true even without recording"
    );
    assert!(
        with_input.shows("Sound Input"),
        "volume applet must show Sound Input heading when inputs exist"
    );
    assert!(with_input.shows("Built-in Mic"));
    assert!(with_input.shows("USB Headset"));

    // Output knob row sits at y = 53; microphone knob row sits directly below at y = 89.
    with_input.click_at(160.0, 89.0);
    with_input.press_nth("Mute", 1);
    with_input.press("USB Headset");
    with_input.with(|host| {
        assert!(
            host.events
                .iter()
                .any(|e| matches!(e, Event::Slide(Slider::Input, _, _))),
            "clicking microphone knob slider must emit Slider::Input"
        );
        assert!(
            host.events.iter().any(|e| matches!(e, Event::InputMute)),
            "microphone mute button must emit Event::InputMute"
        );
        assert!(
            host.events
                .iter()
                .any(|e| matches!(e, Event::Input(id) if id == "headset")),
            "input device picker must emit Event::Input"
        );
    });

    let (_dir2, _bus2, _service2, no_input_services) =
        watch_volume_card_services(false, Vec::new(), Vec::new());
    let mut without_input = Driver::with_size(320.0, 480.0, |_| VolumeCardHost {
        services: no_input_services,
        events: Vec::new(),
    });
    assert_eq!(
        knob_count(&without_input),
        1,
        "microphone slider must hide when HasInput is false"
    );
    assert!(
        !without_input.shows("Sound Input"),
        "Sound Input section must hide when HasInput is false"
    );
    without_input.press("Mute");
    without_input.with(|host| {
        assert!(host.events.iter().any(|e| matches!(e, Event::Mute)));
        assert!(!host.events.iter().any(|e| matches!(e, Event::InputMute)));
    });
}

#[test]
fn app_level_rows_display_localized_desktop_name_and_fall_back_to_raw_name() {
    use std::path::Path;

    use meridian_desktop::{DesktopEntry, KeyFile};
    use meridian_toolkit::{
        column,
        surface::{Component, Surface, WindowOptions, window},
        testing::Driver,
    };

    struct AppLevelsHost {
        installed: Vec<DesktopEntry>,
        compact: bool,
    }

    impl Component for AppLevelsHost {
        type Message = crate::bar::Message;

        fn update(&mut self, _: crate::bar::Message) {}

        fn view(&self, _: &meridian_toolkit::Context) -> Vec<Surface<crate::bar::Message>> {
            let playing = vec![
                (
                    1_u32,
                    "pulse".to_owned(),
                    String::new(),
                    "org.hexmoss.Pulse".to_owned(),
                    0.5_f64,
                    false,
                    String::new(),
                ),
                (
                    2_u32,
                    "pulse".to_owned(),
                    String::new(),
                    "meridian-pulse".to_owned(),
                    0.6_f64,
                    false,
                    String::new(),
                ),
                (
                    3_u32,
                    "custom-synth".to_owned(),
                    String::new(),
                    "unknown-synth".to_owned(),
                    0.7_f64,
                    false,
                    String::new(),
                ),
            ];
            let rows = super::app_level_rows(playing, &self.installed, self.compact, 1.0, |_, v| v);
            vec![window("app-levels", WindowOptions::new(), column(rows))]
        }
    }

    let pulse = DesktopEntry::of(
        "org.hexmoss.Pulse.desktop",
        Path::new("/usr/share/applications/org.hexmoss.Pulse.desktop"),
        KeyFile::parse(
            "[Desktop Entry]\nType=Application\nName=Pulse\nExec=/usr/bin/meridian-pulse\nIcon=org.hexmoss.Pulse\n",
        ),
    )
    .expect("desktop entry");
    let expected = pulse.name();

    for compact in [true, false] {
        let installed = vec![pulse.clone()];
        let driver = Driver::with_size(320.0, 400.0, move |_| AppLevelsHost { installed, compact });
        assert!(
            driver.shows(&expected),
            "compact={compact}: matched stream must show localized desktop entry Name ({expected:?})"
        );
        assert!(
            !driver.shows("pulse"),
            "compact={compact}: raw lowercase PipeWire name must be replaced by desktop Name"
        );
        assert!(
            driver.shows("custom-synth"),
            "compact={compact}: unmatched stream must keep its raw PipeWire name"
        );
    }
}

#[test]
fn muted_app_stream_shows_zero_level_and_unmute_control_with_bottom_padding() {
    use meridian_toolkit::{
        column,
        surface::{Component, Surface, WindowOptions, window},
        testing::Driver,
    };

    use crate::bar::{Message, control_center::Event};

    struct MutedAppHost {
        compact: bool,
        events: Vec<Event>,
    }

    impl Component for MutedAppHost {
        type Message = Message;

        fn update(&mut self, message: Message) {
            if let Message::Center(event) = message {
                self.events.push(event);
            }
        }

        fn view(&self, _: &meridian_toolkit::Context) -> Vec<Surface<Message>> {
            let playing = vec![
                (
                    10_u32,
                    "Video Player".to_owned(),
                    String::new(),
                    String::new(),
                    0.85_f64,
                    false,
                    String::new(),
                ),
                (
                    11_u32,
                    "Audio Player".to_owned(),
                    String::new(),
                    String::new(),
                    0.40_f64,
                    true,
                    String::new(),
                ),
            ];
            let rows = super::app_level_rows(playing, &[], self.compact, 1.0, |_, v| v);
            vec![window("muted-apps", WindowOptions::new(), column(rows))]
        }
    }

    const {
        assert!(
            super::COMPACT_APP_PADDING.bottom >= 6.0,
            "compact app rows must leave bottom clearance for the slider thumb"
        );
    }

    for compact in [true, false] {
        let mut driver = Driver::with_size(320.0, 400.0, move |_| MutedAppHost {
            compact,
            events: Vec::new(),
        });
        let unmuted = driver
            .numeric_value_of("Video Player")
            .expect("unmuted app slider");
        let muted = driver
            .numeric_value_of("Audio Player")
            .expect("muted app slider");
        assert!(
            (unmuted - 85.0).abs() < 1e-3,
            "compact={compact}: unmuted stream must show 85%, got {unmuted}"
        );
        assert!(
            muted.abs() < 1e-3,
            "compact={compact}: muted stream must display 0% instead of active {muted}%"
        );
        driver.press(&meridian_locale::tr!("unmute"));
        driver.with(|host| {
            assert!(
                host.events
                    .iter()
                    .any(|event| matches!(event, Event::AppMute(11, false))),
                "compact={compact}: clicking unmute on muted stream must emit AppMute(11, false)"
            );
        });
    }
}
