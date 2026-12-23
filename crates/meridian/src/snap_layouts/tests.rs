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
