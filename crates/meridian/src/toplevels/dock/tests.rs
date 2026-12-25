use super::send_image;
use crate::{
    control::Image,
    handlers::tests::{headless_state, spawn_shm_window, turn_until},
};

#[test]
fn zero_dimension_or_mismatched_image_is_not_sent() {
    let invalid = [
        Image {
            width: 16,
            height: 0,
            pixels: Vec::new(),
        },
        Image {
            width: 0,
            height: 16,
            pixels: Vec::new(),
        },
        Image {
            width: 2,
            height: 2,
            pixels: vec![0; 4],
        },
    ];
    for image in &invalid {
        let mut sent = false;
        send_image(image, |_, _, _, _| sent = true);
        assert!(
            !sent,
            "invalid image {:?}x{} was sent",
            image.width, image.height
        );
    }
    let valid = Image {
        width: 1,
        height: 1,
        pixels: vec![1, 2, 3, 4],
    };
    let mut received = None;
    send_image(&valid, |_, width, height, stride| {
        received = Some((width, height, stride));
    });
    assert_eq!(received, Some((1, 1, 4)));
}

#[test]
fn resolve_popup_rect_avoids_double_scaling_and_falls_back_when_window_geometry_is_empty() {
    use crate::{
        geometry::{Point, Rectangle, Size},
        render::resolve_popup_rect,
    };

    let origin = Point::from((100, 100));
    let offset = Point::from((20, 30));

    // window_geometry() already carries logical coordinates from geometry_of();
    // client_scale = 2.0 must not scale it a second time.
    let logical_geom = Rectangle::new((4, 6).into(), (120, 80).into());
    assert_eq!(
        resolve_popup_rect(origin, offset, logical_geom, None, None, 2.0),
        Some(Rectangle::new((124, 136).into(), (120, 80).into()))
    );

    // Omitted set_window_geometry falls back to surface view bounds.
    let empty = Rectangle::default();
    assert_eq!(
        resolve_popup_rect(
            origin,
            offset,
            empty,
            Some((Point::from((2, 4)), Size::from((100, 60)))),
            None,
            2.0,
        ),
        Some(Rectangle::new((122, 134).into(), (100, 60).into()))
    );

    // When both window_geometry and view are absent, committed configured geometry
    // converts from client coordinates once.
    assert_eq!(
        resolve_popup_rect(
            origin,
            offset,
            empty,
            None,
            Some(Rectangle::new((0, 0).into(), (200, 140).into())),
            2.0,
        ),
        Some(Rectangle::new((120, 130).into(), (100, 70).into()))
    );

    assert_eq!(
        resolve_popup_rect(origin, offset, empty, None, None, 2.0),
        None
    );
}

#[test]
fn minimize_without_dock_icon_subscribers_skips_cpu_preview_readback() {
    let (mut event_loop, mut state) = headless_state(1, (640, 480), false);
    let _client = spawn_shm_window(&mut state, (200, 150), None, 0xFF30_60C0);
    turn_until(&mut state, &mut event_loop, |state| {
        state
            .shell
            .windows
            .first()
            .is_some_and(|window| window.mapped)
    });

    assert!(state.dock.icons.is_empty());
    let id = state.shell.windows[0].id;
    state.set_minimized(id, true);
    state.frame();

    let window = state.shell.window(id).expect("window");
    assert!(window.minimized);
    assert!(
        window.preview.is_none(),
        "minimizing without WindowIcon subscribers must skip synchronous CPU preview readback"
    );
}

#[test]
fn ensure_preview_reuses_magic_lamp_snapshot_without_repainting() {
    use crate::{geometry::Rectangle, render::lamp::Lamp};

    let (mut event_loop, mut state) = headless_state(1, (800, 600), false);
    let _blue = spawn_shm_window(&mut state, (300, 200), None, 0xFF30_60C0);
    turn_until(&mut state, &mut event_loop, |state| {
        state.shell.windows.len() == 1 && state.shell.windows[0].mapped
    });
    let blue_id = state.shell.windows[0].id;

    let _green = spawn_shm_window(&mut state, (300, 200), None, 0xFF60_C030);
    turn_until(&mut state, &mut event_loop, |state| {
        state.shell.windows.len() == 2 && state.shell.windows.iter().all(|window| window.mapped)
    });
    let green_id = state
        .shell
        .windows
        .iter()
        .find(|window| window.id != blue_id)
        .expect("green window")
        .id;
    let blue_snapshot = state
        .backend
        .gpu_mut()
        .glazed_snapshot(&mut state.shell, blue_id)
        .expect("blue lamp snapshot");
    state.shell.window_mut(green_id).expect("green window").lamp = Some(Lamp::new(
        blue_snapshot,
        Rectangle::from_size((48.0, 48.0).into()),
    ));

    let preview = state
        .ensure_preview(green_id, (256, 200).into())
        .expect("reused preview");
    let mid = ((preview.height / 2) * preview.width + preview.width / 2) as usize * 4;
    assert_eq!(
        &preview.pixels[mid..mid + 4],
        &[0x30, 0x60, 0xC0, 0xFF],
        "ensure_preview must downsample the Magic Lamp snapshot instead of repainting the window"
    );
}
