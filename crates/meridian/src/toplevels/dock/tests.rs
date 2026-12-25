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

fn glass_lamp_snapshot(
    gpu: &mut crate::backend::Gpu,
    frame: crate::geometry::Rectangle<i32, crate::geometry::Logical>,
) -> crate::render::snapshot::Snapshot {
    use meridian_renderer::glass::pane::Contrast;

    use crate::{
        animation::Pose,
        geometry::{Logical, Physical, Rectangle, Size, Transform},
        render::snapshot::{BackdropPane, LampBackdrop, Snapshot},
        renderer,
        scene::{self, Draw, Element, Id},
    };

    let phys_size = Size::<i32, Physical>::from((frame.size.w, frame.size.h));
    let half_w = phys_size.w / 2;
    let texture = renderer::texture(
        &mut gpu.renderer,
        "lamp-glass-dock-test",
        (phys_size.w, phys_size.h),
    )
    .expect("snapshot texture");
    let elements = vec![
        Element::new(
            Id::new(),
            Rectangle::new((0, 0).into(), (half_w, phys_size.h).into()),
            Draw::Solid([0.12 * 0.25, 0.14 * 0.25, 0.18 * 0.25, 0.25]),
        ),
        Element::new(
            Id::new(),
            Rectangle::new(
                (half_w, 0).into(),
                (phys_size.w - half_w, phys_size.h).into(),
            ),
            Draw::Solid([0.188_235, 0.376_471, 0.752_941, 1.0]),
        ),
    ];
    scene::draw_into(
        &mut gpu.renderer,
        &texture,
        elements,
        phys_size,
        Transform::Normal,
        [0.0; 4],
    )
    .expect("draw glass snapshot");
    let half_logical = f64::from(frame.size.w) / 2.0;
    let height_logical = f64::from(frame.size.h);
    Snapshot::for_test(
        texture,
        Pose::at(frame, false),
        Rectangle::<i32, Logical>::from_size(frame.size),
        LampBackdrop {
            panes: vec![BackdropPane {
                rect: Rectangle::new((0.0, 0.0).into(), (half_logical, height_logical).into()),
                radii: [0.0; 4],
                opacity: 1.0,
                contrast: Contrast::Dark,
                frost: 4,
            }],
            clip: Some((
                Rectangle::new(
                    (0.0, 0.0).into(),
                    (f64::from(frame.size.w), height_logical).into(),
                ),
                [0.0; 4],
            )),
        },
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum DockEvent {
    Preview { page: [u8; 4], sidebar_alpha: u8 },
    Minimized,
}

struct IconClient {
    icons:
        meridian_protocols::window_icons::client::meridian_window_icons_v1::MeridianWindowIconsV1,
    events: std::sync::Arc<std::sync::Mutex<Vec<DockEvent>>>,
    minimized_seen: bool,
    icon_handle: Option<
        meridian_protocols::window_icons::client::meridian_window_icon_v1::MeridianWindowIconV1,
    >,
}

impl
    wayland_client::Dispatch<
        wayland_client::protocol::wl_registry::WlRegistry,
        wayland_client::globals::GlobalListContents,
    > for IconClient
{
    fn event(
        _: &mut Self,
        _: &wayland_client::protocol::wl_registry::WlRegistry,
        _: wayland_client::protocol::wl_registry::Event,
        _: &wayland_client::globals::GlobalListContents,
        _: &wayland_client::Connection,
        _: &wayland_client::QueueHandle<Self>,
    ) {
    }
}

wayland_client::delegate_noop!(
    IconClient: ignore meridian_protocols::window_icons::client::meridian_window_icons_v1::MeridianWindowIconsV1
);

impl
    wayland_client::Dispatch<
        wayland_protocols_wlr::foreign_toplevel::v1::client::zwlr_foreign_toplevel_manager_v1::ZwlrForeignToplevelManagerV1,
        (),
    > for IconClient
{
    fn event(
        _: &mut Self,
        _: &wayland_protocols_wlr::foreign_toplevel::v1::client::zwlr_foreign_toplevel_manager_v1::ZwlrForeignToplevelManagerV1,
        _: wayland_protocols_wlr::foreign_toplevel::v1::client::zwlr_foreign_toplevel_manager_v1::Event,
        (): &(),
        _: &wayland_client::Connection,
        _: &wayland_client::QueueHandle<Self>,
    ) {
    }

    wayland_client::event_created_child!(
        IconClient,
        wayland_protocols_wlr::foreign_toplevel::v1::client::zwlr_foreign_toplevel_manager_v1::ZwlrForeignToplevelManagerV1,
        [
            wayland_protocols_wlr::foreign_toplevel::v1::client::zwlr_foreign_toplevel_manager_v1::EVT_TOPLEVEL_OPCODE => (
                wayland_protocols_wlr::foreign_toplevel::v1::client::zwlr_foreign_toplevel_handle_v1::ZwlrForeignToplevelHandleV1,
                ()
            ),
        ]
    );
}

impl
    wayland_client::Dispatch<
        wayland_protocols_wlr::foreign_toplevel::v1::client::zwlr_foreign_toplevel_handle_v1::ZwlrForeignToplevelHandleV1,
        (),
    > for IconClient
{
    fn event(
        client: &mut Self,
        handle: &wayland_protocols_wlr::foreign_toplevel::v1::client::zwlr_foreign_toplevel_handle_v1::ZwlrForeignToplevelHandleV1,
        event: wayland_protocols_wlr::foreign_toplevel::v1::client::zwlr_foreign_toplevel_handle_v1::Event,
        (): &(),
        _: &wayland_client::Connection,
        qh: &wayland_client::QueueHandle<Self>,
    ) {
        use wayland_protocols_wlr::foreign_toplevel::v1::client::zwlr_foreign_toplevel_handle_v1::{
            Event, State,
        };
        if client.icon_handle.is_none() {
            client.icon_handle = Some(client.icons.get_icon(handle, qh, ()));
        }
        if let Event::State { state } = event {
            let minimized = state.as_chunks::<4>().0.iter().any(|&bytes| {
                matches!(
                    wayland_client::WEnum::<State>::from(u32::from_ne_bytes(bytes)),
                    wayland_client::WEnum::Value(State::Minimized)
                )
            });
            if minimized && !client.minimized_seen {
                client.minimized_seen = true;
                client.events.lock().unwrap().push(DockEvent::Minimized);
            }
        }
    }
}

impl
    wayland_client::Dispatch<
        meridian_protocols::window_icons::client::meridian_window_icon_v1::MeridianWindowIconV1,
        (),
    > for IconClient
{
    fn event(
        client: &mut Self,
        _: &meridian_protocols::window_icons::client::meridian_window_icon_v1::MeridianWindowIconV1,
        event: meridian_protocols::window_icons::client::meridian_window_icon_v1::Event,
        (): &(),
        _: &wayland_client::Connection,
        _: &wayland_client::QueueHandle<Self>,
    ) {
        use std::{fs::File, os::unix::fs::FileExt};

        if let meridian_protocols::window_icons::client::meridian_window_icon_v1::Event::Preview {
            fd,
            width,
            height,
            stride,
        } = event
        {
            let file = File::from(fd);
            let read_bgra = |x: u32, y: u32| {
                let mut bgra = [0u8; 4];
                file.read_exact_at(&mut bgra, u64::from(y * stride + x * 4))
                    .expect("read preview pixel");
                [bgra[2], bgra[1], bgra[0], bgra[3]]
            };
            let page = read_bgra((width * 3) / 4, height / 2);
            let sidebar = read_bgra(width / 4, height / 2);
            client.events.lock().unwrap().push(DockEvent::Preview {
                page,
                sidebar_alpha: sidebar[3],
            });
        }
    }
}

fn spawn_icon_client(
    state: &mut crate::state::State,
) -> (
    std::sync::Arc<std::sync::Mutex<Vec<DockEvent>>>,
    std::thread::JoinHandle<()>,
) {
    use std::{
        os::unix::net::UnixStream,
        sync::{Arc, Mutex},
        thread,
    };

    use meridian_protocols::window_icons::client::meridian_window_icons_v1::MeridianWindowIconsV1;
    use wayland_client::{Connection, globals::registry_queue_init};
    use wayland_protocols_wlr::foreign_toplevel::v1::client::zwlr_foreign_toplevel_manager_v1::ZwlrForeignToplevelManagerV1;

    let (server_end, client_end) = UnixStream::pair().expect("socket pair");
    state.add_client(server_end);
    let events = Arc::new(Mutex::new(Vec::new()));
    let client_events = Arc::clone(&events);
    let handle = thread::spawn(move || {
        let conn = Connection::from_socket(client_end).expect("connection");
        let (globals, mut queue) = registry_queue_init::<IconClient>(&conn).expect("registry");
        let qh = queue.handle();
        let _manager: ZwlrForeignToplevelManagerV1 = globals
            .bind(&qh, 1..=3, ())
            .expect("zwlr_foreign_toplevel_manager_v1");
        let icons: MeridianWindowIconsV1 = globals
            .bind(&qh, 1..=4, ())
            .expect("meridian_window_icons_v1");
        let mut data = IconClient {
            icons,
            events: client_events,
            minimized_seen: false,
            icon_handle: None,
        };
        while queue.blocking_dispatch(&mut data).is_ok() {}
    });
    (events, handle)
}

#[test]
fn ensure_preview_reuses_magic_lamp_snapshot_with_behind_window_glass_without_repainting() {
    use crate::{geometry::Rectangle, render::lamp::Lamp};

    let (mut event_loop, mut state) = headless_state(1, (800, 600), false);
    let _green = spawn_shm_window(&mut state, (300, 200), None, 0xFF60_C030);
    turn_until(&mut state, &mut event_loop, |state| {
        state
            .shell
            .windows
            .first()
            .is_some_and(|window| window.mapped)
    });
    let green_id = state.shell.windows[0].id;
    let frame = state.shell.windows[0].frame();
    let glass_snapshot = glass_lamp_snapshot(state.backend.gpu_mut(), frame);
    state.shell.window_mut(green_id).expect("green window").lamp = Some(Lamp::new(
        glass_snapshot,
        Rectangle::from_size((48.0, 48.0).into()),
    ));

    let preview = state
        .ensure_preview(green_id, (256, 170).into())
        .expect("reused glass lamp preview");
    let pixel = |x: u32, y: u32| -> [u8; 4] {
        let idx = ((y * preview.width + x) * 4) as usize;
        preview.pixels[idx..idx + 4].try_into().expect("rgba pixel")
    };
    let page = pixel((preview.width * 3) / 4, preview.height / 2);
    assert!(
        page[2] > page[1] + 60 && page[3] == 0xFF,
        "ensure_preview must downsample the blue behind_window Magic Lamp snapshot instead of repainting green window, got {page:?}"
    );
    let sidebar = pixel(preview.width / 4, preview.height / 2);
    assert_eq!(
        sidebar[3], 0xFF,
        "punched-out behind_window sidebar must be composited over an opaque backing, got {sidebar:?}"
    );
}

#[test]
fn publish_dock_delivers_glass_lamp_preview_before_minimized_handle_and_prunes_pending() {
    use crate::{
        animation::{Kind, Pose},
        geometry::Rectangle,
        render::lamp::Lamp,
    };

    let (mut event_loop, mut state) = headless_state(1, (800, 600), true);
    state.shell.desktop.live_previews = false;
    let _green = spawn_shm_window(&mut state, (300, 200), None, 0xFF60_C030);
    turn_until(&mut state, &mut event_loop, |state| {
        state
            .shell
            .windows
            .first()
            .is_some_and(|window| window.mapped)
    });
    let green_id = state.shell.windows[0].id;
    let (events, dock_thread) = spawn_icon_client(&mut state);

    state.queue_frame();
    turn_until(&mut state, &mut event_loop, |state| {
        !state.dock.icons.is_empty()
    });

    let frame = state.shell.window(green_id).expect("green window").frame();
    let icon_rect = Rectangle::new((350.0, 540.0).into(), (48.0, 48.0).into());
    let glass_snapshot = glass_lamp_snapshot(state.backend.gpu_mut(), frame);
    let bend_motion = state.shell.motion(
        Kind::Bend,
        Pose::at(frame, false),
        Some(Pose::at(
            Rectangle::new((350, 540).into(), (48, 48).into()),
            false,
        )),
    );
    state.set_minimized(green_id, true);
    let window = state.shell.window_mut(green_id).expect("green window");
    window.lamp = Some(Lamp::new(glass_snapshot, icon_rect));
    window.motion = bend_motion;

    state.queue_frame();
    turn_until(&mut state, &mut event_loop, |_state| {
        let log = events.lock().unwrap();
        log.iter()
            .any(|event| matches!(event, DockEvent::Preview { .. }))
            && log.contains(&DockEvent::Minimized)
    });

    let log = events.lock().unwrap().clone();
    let preview_pos = log
        .iter()
        .position(|event| matches!(event, DockEvent::Preview { .. }))
        .expect("preview event");
    let minimized_pos = log
        .iter()
        .position(|event| *event == DockEvent::Minimized)
        .expect("minimized event");
    assert!(
        preview_pos < minimized_pos,
        "Preview must arrive before Minimized handle state, saw {log:?}"
    );
    let DockEvent::Preview {
        page,
        sidebar_alpha,
    } = log[preview_pos]
    else {
        unreachable!()
    };
    assert!(
        page[2] > page[1] + 60 && page[3] == 0xFF,
        "preview must reuse blue glass lamp snapshot without repainting green window, got {page:?}"
    );
    assert_eq!(
        sidebar_alpha, 0xFF,
        "punched-out behind_window pane must composite opaque in dock preview"
    );
    assert!(!state.dock.has_pending_previews());

    let readback = state
        .start_preview_readback(green_id, (64, 64).into())
        .expect("started readback");
    state.dock.pending_previews.push(super::PendingPreview {
        window: green_id,
        minimizations: 99,
        readback,
    });
    assert!(state.dock.has_pending_previews());
    state.take_preview(green_id);
    assert!(
        !state.dock.has_pending_previews(),
        "take_preview must prune stale pending readbacks for that window"
    );

    drop((state, event_loop));
    dock_thread.join().expect("dock client");
}
