use meridian_displays::arrangement::Mode;

use super::*;

fn panel(width: i32, height: i32, transform: u32) -> Head {
    let mode = Mode {
        width,
        height,
        refresh: 60_000,
        preferred: true,
    };
    Head {
        modes: vec![mode],
        current: Some(mode),
        transform,
        ..Head::default()
    }
}

fn named(head: &Head) -> &'static str {
    orientations(head)
        .iter()
        .find(|(transform, _)| *transform == head.transform)
        .map(|(_, name)| *name)
        .unwrap_or_default()
}

#[test]
fn a_portrait_panel_turned_a_quarter_is_in_landscape() {
    let tablet = panel(1800, 2880, 3);
    assert_eq!(named(&tablet), "landscape-left");
    assert_eq!(size_label(1800, 2880, tablet.transform), "2880 × 1800");
    assert_eq!(named(&panel(1800, 2880, 0)), "portrait");
}

#[test]
fn a_landscape_monitor_turned_a_quarter_is_in_portrait() {
    let monitor = panel(2560, 1440, 1);
    assert_eq!(named(&monitor), "portrait-right");
    assert_eq!(size_label(2560, 1440, monitor.transform), "1440 × 2560");
    assert_eq!(size_label(2560, 1440, 0), "2560 × 1440");
}

struct RevealHarness {
    sender: Sender<Shown>,
    displays: Displays,
    head: Head,
    scrolled: Rc<std::cell::Cell<f32>>,
}

impl meridian_toolkit::App for RevealHarness {
    type Message = Shown;

    fn update(&mut self, message: Self::Message) {
        if let Shown::Choose(run) = message {
            run();
        }
    }

    fn body(&self, _cx: &meridian_toolkit::Context) -> meridian_toolkit::Body<Self::Message> {
        use meridian_toolkit::WidgetLayout;

        let scrolled = Rc::clone(&self.scrolled);
        let content = sections([
            meridian_toolkit::empty().min_size(0.0, 400.0),
            self.displays.head_group(&self.head, true),
            meridian_toolkit::empty().min_size(0.0, 1200.0),
            brightness_group(),
        ])
        .scrolled()
        .on_scrolled(move |offset| {
            let scrolled = Rc::clone(&scrolled);
            Shown::Choose(Rc::new(move || scrolled.set(offset)))
        });
        meridian_toolkit::Body::page(meridian_toolkit::Page::new(content))
    }
}

#[test]
fn revealing_brightness_scrolls_to_brightness_section_past_display_controls() {
    let scrolled = Rc::new(std::cell::Cell::new(0.0));
    let scrolled_in_harness = Rc::clone(&scrolled);
    let mut app = meridian_toolkit::testing::AppDriver::new(|sender| {
        let mut head = panel(1920, 1080, 0);
        head.name = "DP-1".to_owned();
        head.enabled = true;
        RevealHarness {
            displays: Displays {
                sender: sender.clone(),
                outputs: None,
                arrangement: Arrangement::default(),
                can_vary_refresh: HashMap::new(),
                seamless_outputs: Rc::from([]),
                keeping: None,
                _watch: None,
            },
            sender,
            head,
            scrolled: scrolled_in_harness,
        }
    });
    // Zero height resets `was_laid` so the reveal applies its scroll offset
    // immediately on resize instead of starting an unstepped spring glide.
    app.resize(800.0, 0.0);
    let sender = app.with(|harness| harness.sender.clone());
    sender.reveal_centered("brightness");
    app.send(Shown::Refresh);
    app.resize(800.0, 600.0);
    let offset = scrolled.get();
    assert!(
        offset > 1400.0,
        "revealing \"brightness\" scrolled to {offset}, not the Brightness section"
    );
}

#[test]
fn adaptive_refresh_row_shows_only_for_displays_with_seamless_modes() {
    let mut head = panel(1800, 2880, 3);
    head.name = "DSI-1".to_owned();
    head.enabled = true;
    let change: Rc<dyn Fn(Change) -> Shown> =
        Rc::new(|change| told(Message::Change("DSI-1".to_owned(), change)));
    let app = meridian_toolkit::testing::AppDriver::new(|sender| RevealHarness {
        displays: Displays {
            sender: sender.clone(),
            outputs: None,
            arrangement: Arrangement::default(),
            can_vary_refresh: HashMap::new(),
            seamless_outputs: Rc::from([]),
            keeping: None,
            _watch: None,
        },
        sender,
        head: head.clone(),
        scrolled: Rc::new(std::cell::Cell::new(0.0)),
    });
    let sender = app.with(|harness| harness.sender.clone());
    let mut displays = Displays {
        sender,
        outputs: None,
        arrangement: Arrangement::default(),
        can_vary_refresh: HashMap::new(),
        seamless_outputs: Rc::from([]),
        keeping: None,
        _watch: None,
    };
    assert!(displays.vrr_rows(&head, &change).is_empty());
    displays.update(
        &Ui::default(),
        &told(Message::SeamlessOutputs(Rc::from(["DSI-1".to_owned()]))),
    );
    assert_eq!(displays.vrr_rows(&head, &change).len(), 1);
    displays.update(
        &Ui::default(),
        &told(Message::SeamlessOutputs(Rc::from(["DP-1".to_owned()]))),
    );
    assert!(displays.vrr_rows(&head, &change).is_empty());
}
