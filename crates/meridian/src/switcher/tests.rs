use super::*;

fn area() -> Rectangle<f64, Logical> {
    Rectangle::new((0.0, 32.0).into(), (1280.0, 688.0).into())
}

#[test]
fn pictures_keep_their_shape_inside_their_slots() {
    let sizes = [
        Size::from((800.0, 600.0)),
        Size::from((300.0, 900.0)),
        Size::from((120.0, 80.0)),
    ];
    let (panel, places) = lay_out(area(), &sizes);
    assert!(area().contains_rect(panel));
    for ((slot, frame), size) in places.iter().zip(sizes) {
        assert!(panel.contains_rect(*slot), "{slot:?} outside {panel:?}");
        assert!(slot.contains_rect(*frame), "{frame:?} outside {slot:?}");
        let (shape, kept) = (size.w / size.h, frame.size.w / frame.size.h);
        assert!((shape - kept).abs() / shape < 0.05, "{size:?} as {frame:?}");
    }
    // A small window is not made larger.
    assert_eq!(places[2].1.size, Size::from((120.0, 80.0)));
}

#[test]
fn many_windows_still_fit_across() {
    let sizes = vec![Size::from((800.0, 600.0)); 20];
    let (panel, places) = lay_out(area(), &sizes);
    assert!(area().contains_rect(panel), "{panel:?}");
    for pair in places.windows(2) {
        assert!(!pair[0].0.overlaps(pair[1].0));
    }
}

#[test]
fn delayed_switcher_does_not_animate_during_show_after_delay() {
    let output = Output::new(
        "TEST-1".to_owned(),
        crate::outputs::PhysicalProperties {
            size: (0, 0).into(),
            subpixel: crate::outputs::Subpixel::Unknown,
            make: String::new(),
            model: String::new(),
            serial_number: String::new(),
        },
    );
    let opened = Instant::now();
    let switcher = Switcher {
        windows: vec![WindowId(1)],
        selected: 0,
        held: Modifiers::default(),
        output,
        opened,
        fade: Animated::at(0.0).toward(1.0, Spring::QUICK, opened + SHOW_AFTER),
        style: MotionStyle::DepthPeel,
        reduced: false,
        highlight: AnimatedRect::at(Rectangle::default()),
        highlight_index: Animated::at(0.0),
        pressed: false,
        panel: Rectangle::default(),
        thumbnails: Vec::new(),
        title: None,
        card: CardIds::new(),
        highlight_id: Id::new(),
        highlight_rim_id: Id::new(),
    };
    assert!(!switcher.animating(opened));
    assert!(!switcher.animating(opened + SHOW_AFTER.saturating_sub(Duration::from_millis(1))));
    assert_eq!(switcher.shows_at(opened), Some(opened + SHOW_AFTER));
    assert!(switcher.animating(opened + SHOW_AFTER));
    assert_eq!(switcher.shows_at(opened + SHOW_AFTER), None);
}

#[test]
fn switchable_excludes_tray_hidden_windows() {
    use crate::outputs::tests::{MappedHarness, TestWindowSpec, headless_state_with};

    let (mut event_loop, mut state) = headless_state_with(1, (800, 600), false);
    let (client, ids) = MappedHarness::spawn(
        &mut state,
        &mut event_loop,
        vec![
            TestWindowSpec {
                app_id: "org.example.Visible",
                ..TestWindowSpec::default()
            },
            TestWindowSpec {
                app_id: "org.example.Tray",
                ..TestWindowSpec::default()
            },
        ],
    );
    state.shell.window_mut(ids[1]).expect("tray").tray_hidden = true;

    let listed = state.switchable(false);
    assert!(listed.contains(&ids[0]));
    assert!(
        !listed.contains(&ids[1]),
        "tray-hidden autostart windows must not appear in the switcher"
    );
    drop(client);
}

#[test]
fn switcher_closes_on_output_disable_and_overview_open() {
    use crate::outputs::{
        Setting,
        tests::{MappedHarness, TestWindowSpec, headless_state_with},
    };

    let (mut event_loop, mut state) = headless_state_with(2, (800, 600), false);
    let second = state.shell.outputs[1].clone();
    let (client, _ids) = MappedHarness::spawn(
        &mut state,
        &mut event_loop,
        vec![
            TestWindowSpec {
                app_id: "org.example.One",
                ..TestWindowSpec::default()
            },
            TestWindowSpec {
                app_id: "org.example.Two",
                ..TestWindowSpec::default()
            },
        ],
    );
    let alt = Modifiers {
        alt: true,
        ..Modifiers::default()
    };

    state.shell.pointer = Point::from((900.0, 100.0));
    state.switch_windows(false, false, alt);
    assert!(state.switcher_open());
    assert_eq!(
        state.shell.switcher.as_ref().map(|s| &s.output),
        Some(&second)
    );

    state
        .configure_outputs(vec![(second, Setting::Disabled)], false)
        .expect("disable second output");
    assert!(
        !state.switcher_open(),
        "disabling the switcher's output must close the switcher"
    );

    state.shell.pointer = Point::from((100.0, 100.0));
    state.switch_windows(false, false, alt);
    assert!(state.switcher_open());

    state.open_overview();
    assert!(
        !state.switcher_open(),
        "opening overview must close an active switcher"
    );
    assert!(state.overview_active());
    drop(client);
}

#[test]
fn switcher_highlight_index_carries_velocity_when_stepping() {
    use crate::outputs::tests::{MappedHarness, TestWindowSpec, headless_state_with};

    let (mut event_loop, mut state) = headless_state_with(1, (800, 600), false);
    state.shell.desktop.animations.enabled = true;
    state.shell.desktop.animations.style = MotionStyle::MagneticFan;
    let (client, _ids) = MappedHarness::spawn(
        &mut state,
        &mut event_loop,
        vec![
            TestWindowSpec {
                app_id: "org.example.A",
                ..TestWindowSpec::default()
            },
            TestWindowSpec {
                app_id: "org.example.B",
                ..TestWindowSpec::default()
            },
            TestWindowSpec {
                app_id: "org.example.C",
                ..TestWindowSpec::default()
            },
        ],
    );
    let alt = Modifiers {
        alt: true,
        ..Modifiers::default()
    };
    state.switch_windows(false, false, alt);
    state.switch_windows(false, false, alt);
    let switcher = state.shell.switcher.as_ref().expect("switcher open");
    assert_eq!(switcher.selected, 2);
    let mid = Instant::now() + Duration::from_millis(30);
    assert!(
        switcher.highlight_index.velocity(mid) > 1.0,
        "stepping switcher should give highlight_index positive velocity for card banking"
    );
    drop(client);
}
