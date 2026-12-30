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

const LONG_UNICODE_TITLE: &str = "Оригінальний профіль — Long Browser Window";

fn open_single_window_switcher(
    output_size: (i32, i32),
    title: &'static str,
) -> (
    calloop::EventLoop<'static, State>,
    State,
    crate::outputs::tests::MappedHarness,
) {
    use crate::outputs::tests::{MappedHarness, TestWindowSpec, headless_state_with};

    let (mut event_loop, mut state) = headless_state_with(1, output_size, false);
    let (client, _ids) = MappedHarness::spawn(
        &mut state,
        &mut event_loop,
        vec![TestWindowSpec {
            app_id: "org.example.Browser",
            title,
            ..TestWindowSpec::default()
        }],
    );
    let alt = Modifiers {
        alt: true,
        ..Modifiers::default()
    };
    state.switch_windows(false, false, alt);
    (event_loop, state, client)
}

fn assert_title_inside_panel(panel: Rectangle<f64, Logical>, text_size: Size<f64, Logical>) {
    let inner_width = (panel.size.w - 2.0 * PADDING).max(1.0);
    assert!(
        text_size.w <= inner_width + 0.5,
        "switcher title width {:.2} exceeds inner panel width {:.2} (panel {panel:?})",
        text_size.w,
        inner_width
    );
    let at = title_at(panel, text_size);
    assert!(
        at.x >= panel.loc.x + PADDING - 1.0,
        "switcher title left edge {:.2} overflows panel inner left {:.2}",
        at.x,
        panel.loc.x + PADDING
    );
    assert!(
        at.x + text_size.w <= panel.loc.x + panel.size.w - PADDING + 1.0,
        "switcher title right edge {:.2} overflows panel inner right {:.2}",
        at.x + text_size.w,
        panel.loc.x + panel.size.w - PADDING
    );
}

#[test]
fn single_window_long_title_stays_inside_panel_padding() {
    let (_event_loop, state, client) = open_single_window_switcher((800, 600), LONG_UNICODE_TITLE);
    let switcher = state.shell.switcher.as_ref().expect("switcher open");
    assert_eq!(switcher.panel.size.w, SLOT_WIDTH + 2.0 * PADDING);
    let title = switcher.title.as_ref().expect("switcher title set");
    assert_title_inside_panel(switcher.panel, title.text.size);
    drop(client);
}

#[test]
fn narrow_output_long_title_stays_inside_panel_padding() {
    let (_event_loop, state, client) = open_single_window_switcher((320, 480), LONG_UNICODE_TITLE);
    let switcher = state.shell.switcher.as_ref().expect("switcher open");
    assert!(
        switcher.panel.size.w < SLOT_WIDTH + 2.0 * PADDING,
        "narrow output should shrink panel below single-slot width, got {:?}",
        switcher.panel
    );
    let title = switcher.title.as_ref().expect("switcher title set");
    assert_title_inside_panel(switcher.panel, title.text.size);
    drop(client);
}

#[test]
fn apply_desktop_refreshes_open_switcher_title_for_look_and_scheme() {
    let (_event_loop, mut state, client) =
        open_single_window_switcher((800, 600), LONG_UNICODE_TITLE);
    let initial_ink = state
        .shell
        .switcher
        .as_ref()
        .and_then(|switcher| switcher.title.as_ref())
        .expect("initial switcher title")
        .ink;

    let mut desktop = state.shell.desktop.clone();
    let toggled_dark = !desktop.look.shell_is_dark();
    desktop.look.dark = toggled_dark;
    desktop.look.shell_dark = toggled_dark;
    desktop.look.title_font = meridian_text::Font::from_description("Sans 20");
    state.apply_desktop(desktop);

    let switcher = state.shell.switcher.as_ref().expect("switcher still open");
    let updated = switcher.title.as_ref().expect("updated switcher title");
    assert_ne!(
        updated.ink, initial_ink,
        "switching shell color scheme must refresh open switcher title ink"
    );
    assert_title_inside_panel(switcher.panel, updated.text.size);
    drop(client);
}
