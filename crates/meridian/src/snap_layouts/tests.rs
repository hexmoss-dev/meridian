use super::*;

#[test]
fn the_panel_hangs_under_the_button_and_stays_on_the_output() {
    let output = Rectangle::new((0.0, 0.0).into(), (1000.0, 800.0).into());
    let button = Rectangle::new((500.0, 6.0).into(), (28.0, 28.0).into());
    let panel = panel_under(button, output);
    assert!((panel.loc.y - 38.0).abs() < 1e-9);
    assert!((panel.loc.x + panel.size.w / 2.0 - 514.0).abs() < 1e-9);
    let near_edge = Rectangle::new((960.0, 6.0).into(), (28.0, 28.0).into());
    let panel = panel_under(near_edge, output);
    assert!((panel.loc.x + panel.size.w - 1000.0).abs() < 1e-9);
}

#[test]
fn every_part_of_every_layout_is_on_the_panel_and_apart() {
    let panel = panel_under(
        Rectangle::new((500.0, 6.0).into(), (28.0, 28.0).into()),
        Rectangle::new((0.0, 0.0).into(), (1000.0, 800.0).into()),
    );
    let parts = parts(panel);
    assert_eq!(
        parts.len(),
        LAYOUTS.iter().map(|layout| layout.len()).sum::<usize>()
    );
    assert_eq!(parts.first().map(|part| part.group), Some(0));
    assert_eq!(parts.last().map(|part| part.group), Some(LAYOUTS.len() - 1));
    for (index, part) in parts.iter().enumerate() {
        assert!(panel.contains_rect(part.area), "{:?}", part.tile);
        for other in &parts[index + 1..] {
            assert!(
                !part.area.overlaps(other.area),
                "{:?} {:?}",
                part.tile,
                other.tile
            );
        }
    }
}

#[test]
fn delayed_snap_layouts_does_not_animate_during_show_after_delay() {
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
    output.change_current_state(
        Some(crate::outputs::Mode {
            size: (1000, 800).into(),
            refresh: 60_000,
        }),
        None,
        None,
        Some((0, 0).into()),
    );
    let since = Instant::now();
    let layouts = SnapLayouts::new(
        WindowId(1),
        output,
        Rectangle::new((500.0, 6.0).into(), (28.0, 28.0).into()),
        since,
        Spring::QUICK,
    );
    // During the 400 ms delay, animating() is false and shows_at() schedules one wakeup.
    assert!(!layouts.animating(since));
    assert!(!layouts.animating(since + SHOW_AFTER.saturating_sub(Duration::from_millis(1))));
    assert_eq!(layouts.shows_at(since), Some(since + SHOW_AFTER));
    // Once SHOW_AFTER elapses, animating() is true and shows_at() is None.
    assert!(layouts.animating(since + SHOW_AFTER));
    assert_eq!(layouts.shows_at(since + SHOW_AFTER), None);
}

#[test]
fn snap_layouts_omits_tiles_violating_window_size_limits() {
    use crate::outputs::tests::{MappedHarness, TestWindowSpec, headless_state_with};

    let (mut event_loop, mut state) = headless_state_with(1, (800, 600), false);
    state.shell.desktop.look.buttons.right = vec![WindowButton::Close, WindowButton::Maximize];
    let (_client, ids) = MappedHarness::spawn(
        &mut state,
        &mut event_loop,
        vec![
            TestWindowSpec {
                app_id: "half-only",
                size: (400, 360),
                min_size: Some((350, 350)),
                decorated: true,
                ..TestWindowSpec::default()
            },
            TestWindowSpec {
                app_id: "no-tiles",
                size: (620, 320),
                min_size: Some((600, 300)),
                decorated: true,
                ..TestWindowSpec::default()
            },
        ],
    );
    let (half_only, no_tiles) = (ids[0], ids[1]);
    state.move_to(half_only, (100, 100).into());
    state.focus(Some(half_only));

    let frame = state.shell.window(half_only).expect("half_only").frame();
    let button = Titlebar::button_area(
        &state.shell.desktop.look,
        frame.size.w,
        true,
        WindowButton::Maximize,
    )
    .expect("maximize button");
    let hover = Point::from((
        f64::from(frame.loc.x) + button.loc.x + button.size.w / 2.0,
        f64::from(frame.loc.y) + button.loc.y + button.size.h / 2.0,
    ));
    state.snap_layouts_hover(hover);
    let layouts = state
        .shell
        .snap_layouts
        .as_ref()
        .expect("halves and two-thirds should open snap layouts");
    let tiles: Vec<Tile> = layouts.parts.iter().map(|part| part.tile).collect();
    assert!(
        tiles.contains(&Tile::LEFT),
        "LEFT should be offered: {tiles:?}"
    );
    assert!(
        !tiles.contains(&Tile::LEFT_THIRD),
        "LEFT_THIRD violates min width 350 on 800px output: {tiles:?}"
    );
    assert!(
        !tiles.contains(&Tile::TOP_LEFT),
        "TOP_LEFT violates min height 350 on 600px output: {tiles:?}"
    );

    state.let_snap_layouts_go();
    state.move_to(no_tiles, (60, 100).into());
    state.focus(Some(no_tiles));
    let frame = state.shell.window(no_tiles).expect("no_tiles").frame();
    let button = Titlebar::button_area(
        &state.shell.desktop.look,
        frame.size.w,
        true,
        WindowButton::Maximize,
    )
    .expect("maximize button");
    let hover = Point::from((
        f64::from(frame.loc.x) + button.loc.x + button.size.w / 2.0,
        f64::from(frame.loc.y) + button.loc.y + button.size.h / 2.0,
    ));
    state.snap_layouts_hover(hover);
    assert!(
        state.shell.snap_layouts.is_none(),
        "snap layouts must not open when no tile satisfies window size limits"
    );
}
