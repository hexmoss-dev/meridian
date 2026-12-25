use crate::{
    handlers::tests::{headless_state, spawn_shm_window, turn_until},
    outputs::Mode,
};

#[test]
fn gpu_snapshot_uses_window_output_scale_not_largest_scale() {
    let (mut event_loop, mut state) = headless_state(2, (640, 480), false);
    state.shell.outputs[0].change_current_state(
        Some(Mode {
            size: (640, 480).into(),
            refresh: 60_000,
        }),
        None,
        Some(1.0),
        Some((0, 0).into()),
    );
    state.shell.outputs[1].change_current_state(
        Some(Mode {
            size: (1280, 960).into(),
            refresh: 60_000,
        }),
        None,
        Some(2.0),
        Some((640, 0).into()),
    );

    let _client = spawn_shm_window(&mut state, (200, 150), None, 0xFF30_60C0);
    turn_until(&mut state, &mut event_loop, |state| {
        state
            .shell
            .windows
            .first()
            .is_some_and(|window| window.mapped)
    });

    let id = state.shell.windows[0].id;
    state.move_to(id, (100, 100).into());
    let snap_1x = state
        .backend
        .gpu_mut()
        .snapshot(&mut state.shell, id)
        .expect("1x snapshot");
    let expected_1x = (
        snap_1x.area().size.w.cast_unsigned(),
        snap_1x.area().size.h.cast_unsigned(),
    );
    assert_eq!(
        snap_1x.texture().size(),
        expected_1x,
        "snapshot on 1x output must allocate 1x texture, not 2x largest_scale"
    );

    state.move_to(id, (700, 100).into());
    let snap_2x = state
        .backend
        .gpu_mut()
        .snapshot(&mut state.shell, id)
        .expect("2x snapshot");
    assert_eq!(
        snap_2x.texture().size(),
        (expected_1x.0 * 2, expected_1x.1 * 2),
        "snapshot on 2x output must allocate 2x texture"
    );
}

#[test]
fn picture_from_snapshot_crops_shadow_margin_and_keeps_titlebar_and_content() {
    let (mut event_loop, mut state) = headless_state(1, (800, 600), false);
    let _client = spawn_shm_window(&mut state, (300, 200), None, 0xFF30_60C0);
    turn_until(&mut state, &mut event_loop, |state| {
        state
            .shell
            .windows
            .first()
            .is_some_and(|window| window.mapped)
    });

    let id = state.shell.windows[0].id;
    state.shell.window_mut(id).expect("window").decorated = true;
    let snapshot = state
        .backend
        .gpu_mut()
        .glazed_snapshot(&mut state.shell, id)
        .expect("glazed snapshot");
    assert!(
        snapshot.area().loc.x < 0 && snapshot.area().loc.y < 0,
        "floating snapshot should include a shadow margin to crop"
    );
    let preview = state
        .backend
        .gpu_mut()
        .picture_from_snapshot(&snapshot, (256, 200).into())
        .expect("downsampled preview");
    assert_eq!((preview.width, preview.height), (256, 200));

    let pixel = |x: u32, y: u32| -> [u8; 4] {
        let idx = ((y * preview.width + x) * 4) as usize;
        preview.pixels[idx..idx + 4].try_into().expect("rgba pixel")
    };
    let mid = pixel(preview.width / 2, preview.height / 2);
    assert_eq!(mid, [0x30, 0x60, 0xC0, 0xFF], "center pixel mismatch");
    let titlebar = pixel(preview.width / 8, 4);
    assert_eq!(
        titlebar[3], 0xFF,
        "titlebar must be opaque, not shadow margin"
    );
    assert_ne!(
        titlebar,
        [0x30, 0x60, 0xC0, 0xFF],
        "top area must show titlebar, not client body"
    );
}
