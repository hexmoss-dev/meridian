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

    assert!(state.protocols.dock.icons.is_empty());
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
        !state.protocols.dock.icons.is_empty()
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
    assert!(!state.protocols.dock.has_pending_previews());

    let readback = state
        .start_preview_readback(green_id, (64, 64).into())
        .expect("started readback");
    state.queue_pending_preview(green_id, 99, readback);
    assert!(state.protocols.dock.has_pending_previews());
    state.take_preview(green_id);
    assert!(
        !state.protocols.dock.has_pending_previews(),
        "take_preview must prune stale pending readbacks for that window"
    );

    drop((state, event_loop));
    dock_thread.join().expect("dock client");
}

#[test]
fn pending_preview_does_not_schedule_frame_polling_and_wakes_on_sync_file() {
    use std::time::{Duration, Instant};

    let (mut event_loop, mut state) = headless_state(1, (800, 600), false);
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
        !state.protocols.dock.icons.is_empty()
    });
    // Drain any initial animations/frames so only a pending preview could keep
    // frames running.
    state.clear_scheduled_frame();

    state.set_minimized(green_id, true);
    let minimizations = state.shell.window(green_id).expect("window").minimizations;
    let readback = state
        .start_preview_readback(green_id, (64, 64).into())
        .expect("start preview readback");
    if readback.sync_file().is_none() {
        drop((state, event_loop));
        dock_thread.join().expect("dock client");
        return;
    }
    state.queue_pending_preview(green_id, minimizations, readback);
    assert!(state.protocols.dock.has_pending_previews());
    assert!(
        !state.protocols.dock.has_unwatched_pending_previews(),
        "pending preview with sync_file must register a calloop watch"
    );
    // Once the GPU work completes and cleanup clears `running`, a watched
    // pending preview alone must not force keeps_moving() to schedule frames.
    while !state.protocols.dock.pending_previews[0]
        .readback
        .ready()
        .expect("ready")
    {
        std::thread::yield_now();
    }
    state.backend.gpu_mut().renderer.cleanup();
    assert!(
        !state.keeps_moving(),
        "watched pending preview must not keep frame polling active in keeps_moving()"
    );

    // Without calling queue_frame() or frame(), dispatching the event loop alone
    // must wake on the readback sync_file, harvest window.preview, and deliver
    // Preview before Minimized.
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline {
        event_loop
            .dispatch(Some(Duration::from_millis(10)), &mut state)
            .expect("dispatch");
        let log = events.lock().unwrap();
        if log
            .iter()
            .any(|event| matches!(event, DockEvent::Preview { .. }))
            && log.contains(&DockEvent::Minimized)
        {
            break;
        }
    }
    let log = events.lock().unwrap().clone();
    assert!(
        log.iter()
            .any(|event| matches!(event, DockEvent::Preview { .. }))
            && log.contains(&DockEvent::Minimized),
        "calloop sync_file watch must harvest and deliver Preview + Minimized without frame polling, saw {log:?}"
    );
    let preview_pos = log
        .iter()
        .position(|event| matches!(event, DockEvent::Preview { .. }))
        .expect("preview");
    let minimized_pos = log
        .iter()
        .position(|event| *event == DockEvent::Minimized)
        .expect("minimized");
    assert!(
        preview_pos < minimized_pos,
        "Preview must arrive before Minimized, saw {log:?}"
    );
    assert!(!state.protocols.dock.has_pending_previews());

    assert_unwatched_fallback_keeps_moving(&mut state, green_id, minimizations + 1);

    drop((state, event_loop));
    dock_thread.join().expect("dock client");
}

fn assert_unwatched_fallback_keeps_moving(
    state: &mut crate::state::State,
    window: crate::window::WindowId,
    minimizations: u64,
) {
    // An unwatched pending preview (fallback when sync_file is unavailable) must
    // still keep keeps_moving() true so polling drains it.
    let fallback = state
        .start_preview_readback(window, (64, 64).into())
        .expect("fallback readback");
    while !fallback.ready().expect("ready") {
        std::thread::yield_now();
    }
    state.backend.gpu_mut().renderer.cleanup();
    state
        .protocols
        .dock
        .pending_previews
        .push(super::PendingPreview {
            id: 999,
            window,
            minimizations,
            readback: fallback,
            watch: None,
        });
    assert!(state.protocols.dock.has_unwatched_pending_previews());
    assert!(state.keeps_moving());
    state.take_preview(window);
    assert!(!state.protocols.dock.has_pending_previews());
}

mod panel_popup_dodge {
    use std::{
        io::Write as _,
        os::{fd::AsFd, unix::net::UnixStream},
        sync::mpsc,
        thread,
    };

    use wayland_client::{
        Connection, Dispatch, QueueHandle, delegate_noop,
        globals::{GlobalListContents, registry_queue_init},
        protocol::{
            wl_buffer::WlBuffer,
            wl_compositor::WlCompositor,
            wl_region::WlRegion,
            wl_registry::WlRegistry,
            wl_shm::{self, WlShm},
            wl_shm_pool::WlShmPool,
            wl_surface::WlSurface,
        },
    };
    use wayland_protocols::xdg::shell::client::{
        xdg_popup::XdgPopup,
        xdg_positioner::{self, XdgPositioner},
        xdg_surface::{self, XdgSurface},
        xdg_wm_base::{self, XdgWmBase},
    };
    use wayland_protocols_wlr::layer_shell::v1::client::{
        zwlr_layer_shell_v1::{Layer as ClientLayer, ZwlrLayerShellV1},
        zwlr_layer_surface_v1::{self, Anchor as ClientAnchor, ZwlrLayerSurfaceV1},
    };

    use crate::{
        geometry::Rectangle,
        handlers::tests::{headless_state, turn_until},
    };

    #[derive(Default)]
    struct ClientData;

    impl Dispatch<WlRegistry, GlobalListContents> for ClientData {
        fn event(
            _: &mut Self,
            _: &WlRegistry,
            _: wayland_client::protocol::wl_registry::Event,
            _: &GlobalListContents,
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }

    delegate_noop!(ClientData: ignore WlCompositor);
    delegate_noop!(ClientData: ignore WlRegion);
    delegate_noop!(ClientData: ignore WlSurface);
    delegate_noop!(ClientData: ignore WlShm);
    delegate_noop!(ClientData: ignore WlShmPool);
    delegate_noop!(ClientData: ignore WlBuffer);
    delegate_noop!(ClientData: ignore ZwlrLayerShellV1);
    delegate_noop!(ClientData: ignore XdgPositioner);
    delegate_noop!(ClientData: ignore XdgPopup);

    impl Dispatch<XdgWmBase, ()> for ClientData {
        fn event(
            _: &mut Self,
            wm_base: &XdgWmBase,
            event: xdg_wm_base::Event,
            (): &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            if let xdg_wm_base::Event::Ping { serial } = event {
                wm_base.pong(serial);
            }
        }
    }

    impl Dispatch<ZwlrLayerSurfaceV1, ()> for ClientData {
        fn event(
            _: &mut Self,
            layer: &ZwlrLayerSurfaceV1,
            event: zwlr_layer_surface_v1::Event,
            (): &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            if let zwlr_layer_surface_v1::Event::Configure { serial, .. } = event {
                layer.ack_configure(serial);
            }
        }
    }

    impl Dispatch<XdgSurface, ()> for ClientData {
        fn event(
            _: &mut Self,
            surface: &XdgSurface,
            event: xdg_surface::Event,
            (): &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            if let xdg_surface::Event::Configure { serial } = event {
                surface.ack_configure(serial);
            }
        }
    }

    enum Cmd {
        OpenPanelPopup { passive: bool },
        OpenDockPopup,
        ClosePopup,
        Quit,
    }

    struct OpenPopup {
        surface: WlSurface,
        xdg: XdgSurface,
        popup: XdgPopup,
        _pool: WlShmPool,
        _buffer: WlBuffer,
    }

    fn open_popup(
        compositor: &WlCompositor,
        shm: &WlShm,
        wm_base: &XdgWmBase,
        layer: &ZwlrLayerSurfaceV1,
        queue: &mut wayland_client::EventQueue<ClientData>,
        data: &mut ClientData,
        passive: bool,
    ) -> OpenPopup {
        let qh = queue.handle();
        let surface = compositor.create_surface(&qh, ());
        let xdg = wm_base.get_xdg_surface(&surface, &qh, ());
        let pos = wm_base.create_positioner(&qh, ());
        pos.set_size(240, 500);
        pos.set_anchor_rect(100, 4, 40, 24);
        pos.set_anchor(xdg_positioner::Anchor::Bottom);
        pos.set_gravity(xdg_positioner::Gravity::Bottom);
        let popup = xdg.get_popup(None, &pos, &qh, ());
        layer.get_popup(&popup);
        pos.destroy();
        if passive {
            let empty = compositor.create_region(&qh, ());
            surface.set_input_region(Some(&empty));
            empty.destroy();
        }
        surface.commit();
        queue.roundtrip(data).expect("popup configure roundtrip");

        let byte_len = 240 * 500 * 4;
        let mut file = tempfile::tempfile().expect("shm file");
        file.write_all(&vec![0xFF_u8; byte_len as usize])
            .expect("write shm");
        let pool = shm.create_pool(file.as_fd(), byte_len, &qh, ());
        let buffer = pool.create_buffer(0, 240, 500, 240 * 4, wl_shm::Format::Argb8888, &qh, ());
        surface.attach(Some(&buffer), 0, 0);
        surface.damage_buffer(0, 0, 240, 500);
        surface.commit();
        queue.roundtrip(data).expect("popup map roundtrip");
        OpenPopup {
            surface,
            xdg,
            popup,
            _pool: pool,
            _buffer: buffer,
        }
    }

    fn spawn_panel_and_dock(
        client_end: UnixStream,
        step_tx: mpsc::Sender<()>,
        cmd_rx: mpsc::Receiver<Cmd>,
    ) -> thread::JoinHandle<()> {
        thread::spawn(move || {
            let conn = Connection::from_socket(client_end).expect("connection");
            let (globals, mut queue) = registry_queue_init::<ClientData>(&conn).expect("registry");
            let qh = queue.handle();
            let compositor: WlCompositor = globals.bind(&qh, 1..=6, ()).expect("wl_compositor");
            let shm: WlShm = globals.bind(&qh, 1..=1, ()).expect("wl_shm");
            let shell: ZwlrLayerShellV1 = globals.bind(&qh, 1..=4, ()).expect("layer_shell");
            let wm_base: XdgWmBase = globals.bind(&qh, 1..=6, ()).expect("xdg_wm_base");

            let panel_surface = compositor.create_surface(&qh, ());
            let panel = shell.get_layer_surface(
                &panel_surface,
                None,
                ClientLayer::Top,
                "panel".into(),
                &qh,
                (),
            );
            panel.set_anchor(ClientAnchor::Top | ClientAnchor::Left | ClientAnchor::Right);
            panel.set_size(0, 32);
            panel.set_exclusive_zone(32);
            panel_surface.commit();

            let dock_surface = compositor.create_surface(&qh, ());
            let dock = shell.get_layer_surface(
                &dock_surface,
                None,
                ClientLayer::Top,
                "dock".into(),
                &qh,
                (),
            );
            dock.set_anchor(ClientAnchor::Bottom | ClientAnchor::Left | ClientAnchor::Right);
            dock.set_size(0, 60);
            dock.set_exclusive_zone(60);
            dock_surface.commit();

            let mut data = ClientData;
            queue.roundtrip(&mut data).expect("layer roundtrip");
            step_tx.send(()).expect("ready");

            let mut popup_objs: Option<OpenPopup> = None;
            while let Ok(cmd) = cmd_rx.recv() {
                match cmd {
                    Cmd::OpenPanelPopup { passive } => {
                        popup_objs = Some(open_popup(
                            &compositor,
                            &shm,
                            &wm_base,
                            &panel,
                            &mut queue,
                            &mut data,
                            passive,
                        ));
                        step_tx.send(()).expect("panel popup ready");
                    }
                    Cmd::OpenDockPopup => {
                        popup_objs = Some(open_popup(
                            &compositor,
                            &shm,
                            &wm_base,
                            &dock,
                            &mut queue,
                            &mut data,
                            false,
                        ));
                        step_tx.send(()).expect("dock popup ready");
                    }
                    Cmd::ClosePopup => {
                        if let Some(open) = popup_objs.take() {
                            open.popup.destroy();
                            open.xdg.destroy();
                            open.surface.destroy();
                            queue.roundtrip(&mut data).expect("close roundtrip");
                        }
                        step_tx.send(()).expect("closed");
                    }
                    Cmd::Quit => break,
                }
            }
            drop((popup_objs, dock, dock_surface, panel, panel_surface));
        })
    }

    #[test]
    fn active_window_popup_box_includes_interactive_panel_popups_and_excludes_passive_and_dock() {
        let (mut event_loop, mut state) = headless_state(1, (800, 600), false);
        let (server_end, client_end) = UnixStream::pair().expect("socket pair");
        state.add_client(server_end);
        let (step_tx, step_rx) = mpsc::channel();
        let (cmd_tx, cmd_rx) = mpsc::channel();
        let client = spawn_panel_and_dock(client_end, step_tx, cmd_rx);
        let wait = |state: &mut crate::state::State, event_loop: &mut _| {
            turn_until(state, event_loop, |_| step_rx.try_recv().is_ok());
        };
        wait(&mut state, &mut event_loop);

        cmd_tx
            .send(Cmd::OpenPanelPopup { passive: false })
            .expect("open interactive panel popup");
        wait(&mut state, &mut event_loop);
        let panel_box = state.active_window_popup_box();
        assert_eq!(
            panel_box,
            Rectangle::new((0, 28).into(), (240, 500).into()),
            "interactive panel popup must be reported for dock dodging"
        );

        cmd_tx.send(Cmd::ClosePopup).expect("close");
        wait(&mut state, &mut event_loop);
        assert_eq!(state.active_window_popup_box(), Rectangle::default());

        cmd_tx
            .send(Cmd::OpenPanelPopup { passive: true })
            .expect("open passive panel popup");
        wait(&mut state, &mut event_loop);
        assert_eq!(
            state.active_window_popup_box(),
            Rectangle::default(),
            "passive panel tooltip must not trigger dock dodging"
        );

        cmd_tx.send(Cmd::ClosePopup).expect("close");
        wait(&mut state, &mut event_loop);

        cmd_tx.send(Cmd::OpenDockPopup).expect("open dock popup");
        wait(&mut state, &mut event_loop);
        assert_eq!(
            state.active_window_popup_box(),
            Rectangle::default(),
            "dock's own popup must not trigger dock dodging"
        );

        let _ = cmd_tx.send(Cmd::Quit);
        client.join().expect("client finished");
    }
}
