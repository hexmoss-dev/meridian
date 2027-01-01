use super::super::*;
use super::{headless_state, headless_state_sized};

#[test]
fn queue_refresh_frame_schedules_render_without_setting_frame_asked() {
    let (_loop, mut state, _output) = headless_state();
    state.pacing.next_frame = None;
    state.pacing.frame_asked = None;

    state.queue_refresh_frame();
    assert!(state.pacing.next_frame.is_some());
    assert!(state.pacing.frame_asked.is_none());
    assert!(!state.frame_queued());

    state.queue_frame();
    assert!(state.pacing.frame_asked.is_some());
    assert!(state.frame_queued());
}

#[derive(Default)]
struct RefreshWindowClient {
    configured: bool,
    locked: bool,
}

impl
    wayland_client::Dispatch<
        wayland_client::protocol::wl_registry::WlRegistry,
        wayland_client::globals::GlobalListContents,
    > for RefreshWindowClient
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

macro_rules! noop_dispatch {
    ($($ty:ty),+ $(,)?) => {
        $(
            impl wayland_client::Dispatch<$ty, ()> for RefreshWindowClient {
                fn event(
                    _: &mut Self,
                    _: &$ty,
                    _: <$ty as wayland_client::Proxy>::Event,
                    (): &(),
                    _: &wayland_client::Connection,
                    _: &wayland_client::QueueHandle<Self>,
                ) {
                }
            }
        )+
    };
}

noop_dispatch!(
    wayland_client::protocol::wl_compositor::WlCompositor,
    wayland_client::protocol::wl_surface::WlSurface,
    wayland_client::protocol::wl_shm::WlShm,
    wayland_client::protocol::wl_shm_pool::WlShmPool,
    wayland_client::protocol::wl_buffer::WlBuffer,
    wayland_protocols::xdg::shell::client::xdg_toplevel::XdgToplevel,
    wayland_protocols::xdg::toplevel_tag::v1::client::xdg_toplevel_tag_manager_v1::XdgToplevelTagManagerV1,
    wayland_protocols::ext::session_lock::v1::client::ext_session_lock_manager_v1::ExtSessionLockManagerV1,
);

impl wayland_client::Dispatch<wayland_protocols::xdg::shell::client::xdg_wm_base::XdgWmBase, ()>
    for RefreshWindowClient
{
    fn event(
        _: &mut Self,
        wm_base: &wayland_protocols::xdg::shell::client::xdg_wm_base::XdgWmBase,
        event: wayland_protocols::xdg::shell::client::xdg_wm_base::Event,
        (): &(),
        _: &wayland_client::Connection,
        _: &wayland_client::QueueHandle<Self>,
    ) {
        if let wayland_protocols::xdg::shell::client::xdg_wm_base::Event::Ping { serial } = event {
            wm_base.pong(serial);
        }
    }
}

impl wayland_client::Dispatch<wayland_protocols::xdg::shell::client::xdg_surface::XdgSurface, ()>
    for RefreshWindowClient
{
    fn event(
        client: &mut Self,
        surface: &wayland_protocols::xdg::shell::client::xdg_surface::XdgSurface,
        event: wayland_protocols::xdg::shell::client::xdg_surface::Event,
        (): &(),
        _: &wayland_client::Connection,
        _: &wayland_client::QueueHandle<Self>,
    ) {
        if let wayland_protocols::xdg::shell::client::xdg_surface::Event::Configure { serial } =
            event
        {
            surface.ack_configure(serial);
            client.configured = true;
        }
    }
}

impl
    wayland_client::Dispatch<
        wayland_protocols::ext::session_lock::v1::client::ext_session_lock_v1::ExtSessionLockV1,
        (),
    > for RefreshWindowClient
{
    fn event(
        client: &mut Self,
        _: &wayland_protocols::ext::session_lock::v1::client::ext_session_lock_v1::ExtSessionLockV1,
        event: wayland_protocols::ext::session_lock::v1::client::ext_session_lock_v1::Event,
        (): &(),
        _: &wayland_client::Connection,
        _: &wayland_client::QueueHandle<Self>,
    ) {
        if matches!(
            event,
            wayland_protocols::ext::session_lock::v1::client::ext_session_lock_v1::Event::Locked
        ) {
            client.locked = true;
        }
    }
}

enum RefreshStep {
    SetTitle(&'static str),
    SetAppId(&'static str),
    SetTag(&'static str),
    Lock,
    Unlock,
    Close,
}

fn spawn_refresh_window_client(
    client_end: UnixStream,
    cmd_rx: std::sync::mpsc::Receiver<RefreshStep>,
    ack_tx: std::sync::mpsc::Sender<()>,
) -> std::thread::JoinHandle<()> {
    use std::os::fd::AsFd;
    use wayland_client::{
        Connection,
        globals::registry_queue_init,
        protocol::{wl_compositor::WlCompositor, wl_shm::WlShm},
    };
    use wayland_protocols::{
        ext::session_lock::v1::client::ext_session_lock_manager_v1::ExtSessionLockManagerV1,
        xdg::{
            shell::client::xdg_wm_base::XdgWmBase,
            toplevel_tag::v1::client::xdg_toplevel_tag_manager_v1::XdgToplevelTagManagerV1,
        },
    };

    std::thread::spawn(move || {
        let conn = Connection::from_socket(client_end).expect("wayland connection");
        let (globals, mut queue) =
            registry_queue_init::<RefreshWindowClient>(&conn).expect("registry init");
        let qh = queue.handle();
        let compositor: WlCompositor = globals.bind(&qh, 1..=6, ()).expect("wl_compositor");
        let shm: WlShm = globals.bind(&qh, 1..=1, ()).expect("wl_shm");
        let wm_base: XdgWmBase = globals.bind(&qh, 1..=6, ()).expect("xdg_wm_base");
        let tags: XdgToplevelTagManagerV1 = globals.bind(&qh, 1..=1, ()).expect("tags");
        let locker: ExtSessionLockManagerV1 = globals.bind(&qh, 1..=1, ()).expect("locker");

        let surface = compositor.create_surface(&qh, ());
        let xdg_surface = wm_base.get_xdg_surface(&surface, &qh, ());
        let toplevel = xdg_surface.get_toplevel(&qh, ());
        toplevel.set_app_id("org.example.Player".to_owned());
        toplevel.set_title("Idle".to_owned());
        surface.commit();

        let mut client = RefreshWindowClient::default();
        while !client.configured {
            queue.blocking_dispatch(&mut client).expect("configure");
        }
        let file = tempfile::tempfile().expect("shm file");
        file.set_len(32 * 32 * 4).expect("set len");
        let pool = shm.create_pool(file.as_fd(), 32 * 32 * 4, &qh, ());
        let buffer = pool.create_buffer(
            0,
            32,
            32,
            32 * 4,
            wayland_client::protocol::wl_shm::Format::Argb8888,
            &qh,
            (),
        );
        surface.attach(Some(&buffer), 0, 0);
        surface.commit();
        queue.roundtrip(&mut client).expect("mapped");
        ack_tx.send(()).expect("mapped ack");

        let mut active_lock = None;
        for step in cmd_rx {
            match step {
                RefreshStep::SetTitle(title) => toplevel.set_title(title.to_owned()),
                RefreshStep::SetAppId(app_id) => toplevel.set_app_id(app_id.to_owned()),
                RefreshStep::SetTag(tag) => tags.set_toplevel_tag(&toplevel, tag.to_owned()),
                RefreshStep::Lock => active_lock = Some(locker.lock(&qh, ())),
                RefreshStep::Unlock => {
                    if let Some(lock) = active_lock.take() {
                        lock.unlock_and_destroy();
                    }
                }
                RefreshStep::Close => {
                    toplevel.destroy();
                    xdg_surface.destroy();
                    surface.destroy();
                }
            }
            queue.roundtrip(&mut client).expect("step roundtrip");
            ack_tx.send(()).expect("step ack");
        }
    })
}

fn wait_client_ack(
    state: &mut State,
    event_loop: &mut EventLoop<'static, State>,
    ack_rx: &std::sync::mpsc::Receiver<()>,
) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while ack_rx.try_recv().is_err() {
        assert!(Instant::now() < deadline, "timed out waiting for client");
        state
            .turn(event_loop, Some(Duration::from_millis(5)))
            .expect("turn");
    }
}

#[test]
fn refresh_policy_triggers_on_overview_lock_fullscreen_title_tag_and_close() {
    let (mut event_loop, mut state, output) = headless_state_sized((800, 600));
    let (server_end, client_end) = UnixStream::pair().expect("socket pair");
    state.add_client(server_end);

    let (cmd_tx, cmd_rx) = std::sync::mpsc::channel();
    let (ack_tx, ack_rx) = std::sync::mpsc::channel();
    let client_thread = spawn_refresh_window_client(client_end, cmd_rx, ack_tx);

    wait_client_ack(&mut state, &mut event_loop, &ack_rx);
    let id = state.shell.windows[0].id;

    let mut desktop = state.shell.desktop.clone();
    desktop.window_rules = vec![
        crate::settings::WindowRule {
            app_id: "org.example.Player".to_owned(),
            title: "Movie".to_owned(),
            refresh_cap: Some(48),
            ..crate::settings::WindowRule::default()
        },
        crate::settings::WindowRule {
            app_id: "org.example.Reader".to_owned(),
            refresh_cap: Some(60),
            ..crate::settings::WindowRule::default()
        },
        crate::settings::WindowRule {
            tag: "slow".to_owned(),
            refresh_cap: Some(30),
            ..crate::settings::WindowRule::default()
        },
    ];
    state.apply_desktop(desktop);
    assert_eq!(state.shell.refresh_cap_on(&output), None);

    let before = state.pacing.refresh_policy_checks;
    cmd_tx
        .send(RefreshStep::SetTitle("Movie Night"))
        .expect("send");
    wait_client_ack(&mut state, &mut event_loop, &ack_rx);
    assert!(state.pacing.refresh_policy_checks > before);
    assert_eq!(state.shell.refresh_cap_on(&output), Some(48));

    let before = state.pacing.refresh_policy_checks;
    state.open_overview();
    assert!(state.pacing.refresh_policy_checks > before);
    assert_eq!(state.shell.refresh_cap_on(&output), None);

    let before = state.pacing.refresh_policy_checks;
    state.close_overview(None);
    state.frame();
    assert!(state.pacing.refresh_policy_checks > before);
    assert_eq!(state.shell.refresh_cap_on(&output), Some(48));

    let before = state.pacing.refresh_policy_checks;
    cmd_tx.send(RefreshStep::Lock).expect("send");
    wait_client_ack(&mut state, &mut event_loop, &ack_rx);
    assert!(state.pacing.refresh_policy_checks > before);
    assert_eq!(state.shell.refresh_cap_on(&output), None);
    state.frame();

    let before = state.pacing.refresh_policy_checks;
    cmd_tx.send(RefreshStep::Unlock).expect("send");
    wait_client_ack(&mut state, &mut event_loop, &ack_rx);
    assert!(state.pacing.refresh_policy_checks > before);
    assert_eq!(state.shell.refresh_cap_on(&output), Some(48));

    let before = state.pacing.refresh_policy_checks;
    state.set_fullscreen(id, true);
    assert!(state.pacing.refresh_policy_checks > before);

    let before = state.pacing.refresh_policy_checks;
    cmd_tx
        .send(RefreshStep::SetAppId("org.example.Reader"))
        .expect("send");
    wait_client_ack(&mut state, &mut event_loop, &ack_rx);
    assert!(state.pacing.refresh_policy_checks > before);
    assert_eq!(state.shell.refresh_cap_on(&output), Some(60));

    let before = state.pacing.refresh_policy_checks;
    cmd_tx.send(RefreshStep::SetTag("slow")).expect("send");
    wait_client_ack(&mut state, &mut event_loop, &ack_rx);
    assert!(state.pacing.refresh_policy_checks > before);
    assert_eq!(state.shell.refresh_cap_on(&output), Some(30));

    let before = state.pacing.refresh_policy_checks;
    cmd_tx.send(RefreshStep::Close).expect("send");
    wait_client_ack(&mut state, &mut event_loop, &ack_rx);
    assert!(state.pacing.refresh_policy_checks > before);
    assert_eq!(state.shell.refresh_cap_on(&output), None);

    drop(cmd_tx);
    client_thread.join().expect("client thread");
}

#[test]
fn video_candidate_is_gated_when_adaptive_step_down_is_disabled_and_cached_cap_tracks_rules() {
    let (mut event_loop, mut state, output) = headless_state_sized((800, 600));
    let (server_end, client_end) = UnixStream::pair().expect("socket pair");
    state.add_client(server_end);

    let (cmd_tx, cmd_rx) = std::sync::mpsc::channel();
    let (ack_tx, ack_rx) = std::sync::mpsc::channel();
    let client_thread = spawn_refresh_window_client(client_end, cmd_rx, ack_tx);

    wait_client_ack(&mut state, &mut event_loop, &ack_rx);
    let id = state.shell.windows[0].id;
    state.set_fullscreen(id, true);

    // Disabled by default -> video_candidate returns None without scanning.
    assert!(!state.shell.desktop.idle_refresh_step_down);
    assert!(state.shell.video_candidate(&output).is_none());

    // Enabled -> fullscreen window is returned as a video candidate.
    let mut desktop = state.shell.desktop.clone();
    desktop.idle_refresh_step_down = true;
    desktop.window_rules = vec![crate::settings::WindowRule {
        app_id: "org.example.Player".to_owned(),
        opacity: Some(0.9),
        ..crate::settings::WindowRule::default()
    }];
    state.apply_desktop(desktop);
    assert!(
        state
            .shell
            .video_candidate(&output)
            .is_some_and(|c| c.id == id)
    );

    // Rules without refresh_cap keep has_refresh_cap_rules false and cached cap None.
    assert!(!state.shell.has_refresh_cap_rules);
    assert_eq!(state.shell.window(id).and_then(|w| w.refresh_cap), None);
    let checks_before = state.pacing.refresh_policy_checks;
    cmd_tx
        .send(RefreshStep::SetTitle("Episode 1"))
        .expect("send");
    wait_client_ack(&mut state, &mut event_loop, &ack_rx);
    assert_eq!(state.pacing.refresh_policy_checks, checks_before);

    // Adding a title-matched refresh_cap rule updates the cached cap on rule reload and title edits.
    let mut with_cap = state.shell.desktop.clone();
    with_cap.window_rules = vec![crate::settings::WindowRule {
        app_id: "org.example.Player".to_owned(),
        title: "Episode 2".to_owned(),
        refresh_cap: Some(48),
        ..crate::settings::WindowRule::default()
    }];
    state.apply_desktop(with_cap);
    assert!(state.shell.has_refresh_cap_rules);
    assert_eq!(state.shell.window(id).and_then(|w| w.refresh_cap), None);
    assert_eq!(state.shell.refresh_cap_on(&output), None);

    cmd_tx
        .send(RefreshStep::SetTitle("Episode 2"))
        .expect("send");
    wait_client_ack(&mut state, &mut event_loop, &ack_rx);
    assert_eq!(state.shell.window(id).and_then(|w| w.refresh_cap), Some(48));
    assert_eq!(state.shell.refresh_cap_on(&output), Some(48));

    // Clearing refresh_cap rules clears the cached cap on all windows.
    let mut cleared = state.shell.desktop.clone();
    cleared.window_rules.clear();
    state.apply_desktop(cleared);
    assert!(!state.shell.has_refresh_cap_rules);
    assert_eq!(state.shell.window(id).and_then(|w| w.refresh_cap), None);
    assert_eq!(state.shell.refresh_cap_on(&output), None);

    drop(cmd_tx);
    client_thread.join().expect("client thread");
}

#[test]
fn corner_scale_springs_smoothly_without_theme_fade_and_snaps_when_animations_off() {
    let (_event_loop, mut state, _output) = headless_state();
    state.shell.desktop.animations.enabled = true;
    state.shell.desktop.look.corner_scale = 1.0;
    state.shell.corner_scale = None;

    let mut larger = state.shell.desktop.clone();
    larger.look.corner_scale = 2.0;
    let started = Instant::now();
    state.apply_desktop(larger);

    assert!(
        state.shell.theme_fade.is_none(),
        "corner_scale change must not freeze outputs with ThemeFade"
    );
    assert!(
        state.shell.corner_scale.is_some(),
        "corner_scale change must launch a smooth compositor spring"
    );
    assert!(state.shell.animating());
    let mid = state
        .shell
        .corner_scale(started + Duration::from_millis(60));
    assert!(
        mid > 1.05 && mid < 1.98,
        "mid-flight corner_scale should smoothly interpolate between 1.0 and 2.0, got {mid}"
    );
    let settled = state.shell.corner_scale(started + Duration::from_secs(2));
    assert!(
        (settled - 2.0).abs() < 1e-4,
        "settled corner_scale should reach target 2.0, got {settled}"
    );

    // Turning animations off snaps immediately without holding an active spring.
    let mut snapped = state.shell.desktop.clone();
    snapped.animations.enabled = false;
    snapped.look.corner_scale = 0.0;
    state.apply_desktop(snapped);
    assert!(state.shell.corner_scale.is_none());
    assert_eq!(state.shell.corner_scale(Instant::now()), 0.0);
}

#[test]
fn magic_lamp_warp_skips_live_window_glass_and_gauges_until_done() {
    use crate::{
        animation::{Kind, Motion, Pose},
        backend::gpu::{active_gauge_canvases, glass_surfaces},
        geometry::Rectangle,
        render::{
            lamp::Lamp,
            snapshot::{LampBackdrop, Snapshot},
        },
    };

    let (mut event_loop, mut state, _output) = headless_state_sized((800, 600));
    let (server_end, client_end) = UnixStream::pair().expect("socket pair");
    state.add_client(server_end);

    let (cmd_tx, cmd_rx) = std::sync::mpsc::channel();
    let (ack_tx, ack_rx) = std::sync::mpsc::channel();
    let client_thread = spawn_refresh_window_client(client_end, cmd_rx, ack_tx);
    wait_client_ack(&mut state, &mut event_loop, &ack_rx);

    let surface = state.shell.windows[0].wl_surface().clone();
    state.shell.glazed.push(surface.clone());
    state.shell.canvases.push(surface.clone());

    let start = Instant::now();
    assert!(!state.shell.windows[0].lamp_warping(start));
    assert!(active_gauge_canvases(&state.shell, start).contains(&surface));
    let (glazed, canvases) = glass_surfaces(&state.shell, Some(start));
    assert!(glazed.contains(&surface) && canvases.contains(&surface));

    let tex = crate::renderer::texture(&mut state.backend.gpu_mut().renderer, "lamp", (64, 64))
        .expect("lamp texture");
    let frame = Rectangle::new((100, 80).into(), (400, 300).into());
    let icon = Rectangle::new((260.0, 540.0).into(), (48.0, 48.0).into());
    let from = Pose::at(frame, true);
    let to = from.iconified(Rectangle::new((260, 540).into(), (48, 48).into()));
    let snap = Snapshot::for_test(
        tex,
        from,
        Rectangle::from_size(frame.size),
        LampBackdrop::default(),
    );
    state.shell.windows[0].lamp = Some(Lamp::new(snap, icon));
    state.shell.windows[0].motion = Some(Motion::new(Kind::Bend, from, Some(to), start, 1.0));

    let mid = start + Duration::from_millis(50);
    assert!(state.shell.windows[0].lamp_warping(mid));
    assert!(!active_gauge_canvases(&state.shell, mid).contains(&surface));
    let (glazed, canvases) = glass_surfaces(&state.shell, Some(mid));
    assert!(!glazed.contains(&surface) && !canvases.contains(&surface));
    // Snapshot capture (`warped_at: None`) still sees the surface to glaze its snapshot.
    let (snap_glazed, snap_canvases) = glass_surfaces(&state.shell, None);
    assert!(snap_glazed.contains(&surface) && snap_canvases.contains(&surface));

    state.shell.windows[0].motion = Some(Motion::new(Kind::Unbend, to, None, start, 1.0));
    assert!(state.shell.windows[0].lamp_warping(mid));
    assert!(!active_gauge_canvases(&state.shell, mid).contains(&surface));
    let (glazed, canvases) = glass_surfaces(&state.shell, Some(mid));
    assert!(!glazed.contains(&surface) && !canvases.contains(&surface));

    let done = start + Duration::from_secs(10);
    assert!(!state.shell.windows[0].lamp_warping(done));
    assert!(active_gauge_canvases(&state.shell, done).contains(&surface));
    let (glazed, canvases) = glass_surfaces(&state.shell, Some(done));
    assert!(glazed.contains(&surface) && canvases.contains(&surface));

    drop(cmd_tx);
    client_thread.join().expect("client thread");
}
