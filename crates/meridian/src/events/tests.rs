use super::*;

fn sample_output() -> OutputInfo {
    OutputInfo {
        name: "DP-1".to_owned(),
        x: 0,
        y: 0,
        width: 1920,
        height: 1080,
        scale: 1.0,
        powered: true,
        primary: true,
        usable: Rect {
            x: 0,
            y: 0,
            width: 1920,
            height: 1040,
        },
        adaptive_sync: false,
        hdr: false,
        ten_bit: false,
        tearing: false,
        pointer: false,
        pointer_at: None,
        warmth: 6500,
        app_gamma: false,
        refresh: None,
        active_refresh: None,
        seamless_modes: Vec::new(),
    }
}

#[test]
fn same_settled_ignores_ephemeral_fields_and_detects_settled_changes() {
    let base = sample_output();
    let ephemeral = OutputInfo {
        pointer: true,
        pointer_at: Some((400, 300)),
        warmth: 4200,
        ..base.clone()
    };
    assert!(same_settled(&base, &ephemeral));

    let scale_changed = OutputInfo {
        scale: 1.5,
        ..base.clone()
    };
    assert!(!same_settled(&base, &scale_changed));

    let hdr_changed = OutputInfo {
        hdr: true,
        ..base.clone()
    };
    assert!(!same_settled(&base, &hdr_changed));

    let gamma_changed = OutputInfo {
        app_gamma: true,
        ..base
    };
    assert!(!same_settled(&sample_output(), &gamma_changed));
}

#[test]
fn diff_window_snapshot_tracks_changes_and_defers_frame_while_dragging() {
    let before = WindowSnapshot {
        states: [false; 6],
        workspace: 1,
        frame: Rect {
            x: 10,
            y: 20,
            width: 400,
            height: 300,
        },
    };
    let moved = WindowSnapshot {
        frame: Rect {
            x: 80,
            y: 90,
            width: 400,
            height: 300,
        },
        ..before
    };

    let (kept, during_drag) = diff_window_snapshot(before, moved, true);
    assert_eq!(kept.frame, before.frame);
    assert_eq!(during_drag, [None, None, None]);

    let (settled, after_drag) = diff_window_snapshot(kept, moved, false);
    assert_eq!(settled.frame, moved.frame);
    assert_eq!(after_drag, [None, None, Some(WindowChange::Frame)]);

    let maximized = WindowSnapshot {
        states: [true, false, false, false, false, false],
        workspace: 2,
        ..settled
    };
    let (_, changes) = diff_window_snapshot(settled, maximized, false);
    assert_eq!(
        changes,
        [
            Some(WindowChange::State),
            Some(WindowChange::Workspace),
            None
        ]
    );
}
