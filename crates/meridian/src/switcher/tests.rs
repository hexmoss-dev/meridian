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
        highlight: AnimatedRect::at(Rectangle::default()),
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
