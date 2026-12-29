use super::*;
use crate::{
    geometry::Transform,
    outputs::{Mode, PhysicalProperties, Subpixel},
    workspaces::Workspaces,
};

fn output() -> Output {
    let output = Output::new(
        "ROW-1".to_owned(),
        PhysicalProperties {
            size: (0, 0).into(),
            subpixel: Subpixel::Unknown,
            make: String::new(),
            model: String::new(),
            serial_number: String::new(),
        },
    );
    let mode = Mode {
        size: (1000, 600).into(),
        refresh: 60_000,
    };
    output.change_current_state(Some(mode), Some(Transform::Normal), None, None);
    output
}

#[test]
fn anchored_row_shifts_workspaces_by_full_output_width() {
    let mut workspaces = Workspaces::default();
    workspaces.grow_to("", 2);
    let ids = workspaces.rows()[0].ids().to_vec();
    let stage = Rectangle::new((48.0, 128.0).into(), (904.0, 424.0).into());
    let stream = Rectangle::new((150.0, 128.0).into(), (700.0, 420.0).into());
    let mut view = View::new(output(), ids.clone(), ids.len(), ids[1], stage, stream);
    view.offset = Animated::at(0.5);
    let now = Instant::now();
    assert!((view.shift(ids[0], now) - -500.0).abs() < 1e-9);
    assert!((view.shift(ids[1], now) - 500.0).abs() < 1e-9);
    assert!(view.shows(ids[0], now));
    assert!(view.shows(ids[1], now));

    view.offset = Animated::at(0.0);
    assert!((view.shift(ids[0], now) - 0.0).abs() < 1e-9);
    assert!((view.shift(ids[1], now) - 1000.0).abs() < 1e-9);
    assert!(view.shows(ids[0], now));
    assert!(!view.shows(ids[1], now));
}

#[test]
fn view_follows_anchors_on_a_surviving_workspace_when_old_active_is_pruned() {
    let mut workspaces = Workspaces::default();
    workspaces.grow_to("", 3);
    let ids = workspaces.rows()[0].ids().to_vec();
    let stage = Rectangle::new((48.0, 128.0).into(), (904.0, 424.0).into());
    let stream = Rectangle::new((150.0, 128.0).into(), (700.0, 420.0).into());
    let now = Instant::now();

    let old = View::new(output(), ids.clone(), 3, ids[1], stage, stream);
    let mut next_right = View::new(output(), vec![ids[0], ids[2]], 2, ids[2], stage, stream);
    let shift_right = next_right.follows(&old, now, 1.0);
    assert!((shift_right - -1.0).abs() < 1e-9, "{shift_right}");
    assert!((next_right.offset_at(now) - 0.0).abs() < 1e-9);

    let mut next_left = View::new(output(), vec![ids[0], ids[2]], 2, ids[0], stage, stream);
    let shift_left = next_left.follows(&old, now, 1.0);
    assert!((shift_left - 0.0).abs() < 1e-9, "{shift_left}");
    assert!((next_left.offset_at(now) - 1.0).abs() < 1e-9);

    let stream_ws = workspaces.add_stream("").unwrap();
    let with_stream = View::new(
        output(),
        vec![ids[0], ids[1], stream_ws],
        2,
        stream_ws,
        stage,
        stream,
    );
    let mut pruned_before_stream = View::new(
        output(),
        vec![ids[0], stream_ws],
        1,
        stream_ws,
        stage,
        stream,
    );
    let shift_stream = pruned_before_stream.follows(&with_stream, now, 1.0);
    assert!((shift_stream - -1.0).abs() < 1e-9, "{shift_stream}");
    assert!((pruned_before_stream.offset_at(now) - 1.0).abs() < 1e-9);
}
