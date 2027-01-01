use super::starting_scale;

#[test]
fn dense_displays_start_at_twice_and_others_as_they_are() {
    // A tablet, a 4K laptop, a 4K 27-inch monitor and a 1080p laptop.
    assert_eq!(starting_scale((1800, 2880).into(), (148, 237).into()), 2.0);
    assert_eq!(starting_scale((3840, 2160).into(), (344, 194).into()), 2.0);
    assert_eq!(starting_scale((3840, 2160).into(), (597, 336).into()), 1.0);
    assert_eq!(starting_scale((1920, 1080).into(), (294, 165).into()), 1.0);
}

#[test]
fn a_display_of_unknown_or_shape_only_size_starts_as_it_is() {
    assert_eq!(starting_scale((3840, 2160).into(), (0, 0).into()), 1.0);
    assert_eq!(starting_scale((3840, 2160).into(), (160, 90).into()), 1.0);
}

#[test]
fn a_small_dense_display_keeps_its_room() {
    assert_eq!(starting_scale((1080, 1920).into(), (62, 110).into()), 1.0);
}

#[test]
fn configure_outputs_test_only_checks_backend_modes() {
    use calloop::EventLoop;

    use super::{
        Change, ConfigureError, Head, Mode, Output, PhysicalProperties, Setting, Subpixel,
    };
    use crate::{
        config::{BackendKind, Config, SettingsSource},
        geometry::Size,
        state::State,
    };

    let mut event_loop = EventLoop::try_new().expect("event loop");
    let config = Config {
        backend: BackendKind::Headless { outputs: 1 },
        output_size: Some(Size::from((64, 48))),
        settings: SettingsSource::Fixed,
        ..Config::default()
    };
    let mut state = State::new(&config, &mut event_loop, false).expect("headless state");
    let missing = Output::new(
        "GHOST-1".to_owned(),
        PhysicalProperties {
            size: (0, 0).into(),
            subpixel: Subpixel::Unknown,
            make: String::new(),
            model: String::new(),
            serial_number: String::new(),
        },
    );
    state.protocols.heads.push(Head {
        output: missing.clone(),
        variable_refresh_rate: false,
        refresh_following: false,
    });
    let err = state
        .configure_outputs(
            vec![(
                missing,
                Setting::Enabled(Change {
                    mode: Some(Mode {
                        size: (128, 96).into(),
                        refresh: 60_000,
                    }),
                    ..Change::default()
                }),
            )],
            true,
        )
        .expect_err("test_only must validate backend mode support");
    assert!(matches!(err, ConfigureError::Mode { .. }));
}

#[test]
fn configure_outputs_rolls_back_on_mid_loop_set_mode_failure() {
    use calloop::EventLoop;

    use super::{Change, ConfigureError, Mode, Setting};
    use crate::{
        config::{BackendKind, Config, SettingsSource},
        geometry::Size,
        state::State,
    };

    let mut event_loop = EventLoop::try_new().expect("event loop");
    let config = Config {
        backend: BackendKind::Headless { outputs: 2 },
        output_size: Some(Size::from((64, 48))),
        settings: SettingsSource::Fixed,
        ..Config::default()
    };
    let mut state = State::new(&config, &mut event_loop, false).expect("headless state");
    let first = state.shell.outputs[0].clone();
    let second = state.shell.outputs[1].clone();
    let initial_mode = first.current_mode().expect("initial mode");
    let invalid_gpu_mode = Mode {
        size: (1_000_000, 1_000_000).into(),
        refresh: 60_000,
    };

    // Earlier disable must not stick if a later output's set_mode fails.
    let err = state
        .configure_outputs(
            vec![
                (first.clone(), Setting::Disabled),
                (
                    second.clone(),
                    Setting::Enabled(Change {
                        mode: Some(invalid_gpu_mode),
                        ..Change::default()
                    }),
                ),
            ],
            false,
        )
        .expect_err("oversized mode must fail");
    assert!(matches!(err, ConfigureError::Mode { .. }));
    assert!(state.enabled(&first));
    assert!(state.enabled(&second));

    // Earlier mode change must roll back on both output state and backend images.
    let err = state
        .configure_outputs(
            vec![
                (
                    first.clone(),
                    Setting::Enabled(Change {
                        mode: Some(Mode {
                            size: (128, 96).into(),
                            refresh: 60_000,
                        }),
                        ..Change::default()
                    }),
                ),
                (
                    second.clone(),
                    Setting::Enabled(Change {
                        mode: Some(invalid_gpu_mode),
                        ..Change::default()
                    }),
                ),
            ],
            false,
        )
        .expect_err("second oversized mode must fail");
    assert!(matches!(err, ConfigureError::Mode { .. }));
    assert_eq!(first.current_mode(), Some(initial_mode));
    state.frame();
    let crate::backend::Backend::Headless(headless) = &mut state.backend else {
        panic!("expected headless backend");
    };
    let drawn = headless
        .drawn_image(&first)
        .expect("first output image still valid");
    assert_eq!((drawn.width, drawn.height), (64, 48));
}

#[test]
fn switch_hdr_off_succeeds_even_if_restoring_eight_bit_fails() {
    let mut called_eight_bit = false;
    let outcome = super::apply_hdr_switch(
        &mut called_eight_bit,
        "DP-1",
        false,
        true,
        |_, on| {
            assert!(!on);
            Ok(())
        },
        |called, on| {
            assert!(!on);
            *called = true;
            Err(anyhow::anyhow!("8-bit swapchain refused"))
        },
    );
    assert!(called_eight_bit);
    assert!(outcome.is_ok());

    let mut unused = ();
    let failed_hdr = super::apply_hdr_switch(
        &mut unused,
        "DP-1",
        true,
        false,
        |(), _| Err(anyhow::anyhow!("HDR modeset refused")),
        |(), _| unreachable!("10-bit restore should not run on HDR enable"),
    );
    assert!(failed_hdr.is_err());
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct TestWindowSpec {
    pub(crate) app_id: &'static str,
    pub(crate) title: &'static str,
    pub(crate) size: (i32, i32),
    pub(crate) min_size: Option<(i32, i32)>,
    pub(crate) max_size: Option<(i32, i32)>,
    pub(crate) decorated: bool,
    pub(crate) parent: Option<usize>,
    pub(crate) modal: bool,
}

impl Default for TestWindowSpec {
    fn default() -> Self {
        Self {
            app_id: "org.example.Test",
            title: "",
            size: (200, 160),
            min_size: None,
            max_size: None,
            decorated: true,
            parent: None,
            modal: false,
        }
    }
}

#[derive(Default)]
struct HarnessClientState {
    configured: Vec<bool>,
    configures: Vec<Vec<(i32, i32)>>,
    bounds: Vec<Vec<(i32, i32)>>,
}

impl
    wayland_client::Dispatch<
        wayland_client::protocol::wl_registry::WlRegistry,
        wayland_client::globals::GlobalListContents,
    > for HarnessClientState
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

macro_rules! noop_harness_dispatch {
    ($($ty:ty),+ $(,)?) => {
        $(
            impl wayland_client::Dispatch<$ty, ()> for HarnessClientState {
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

noop_harness_dispatch!(
    wayland_client::protocol::wl_compositor::WlCompositor,
    wayland_client::protocol::wl_surface::WlSurface,
    wayland_client::protocol::wl_shm::WlShm,
    wayland_client::protocol::wl_shm_pool::WlShmPool,
    wayland_client::protocol::wl_buffer::WlBuffer,
    wayland_protocols::xdg::decoration::zv1::client::zxdg_decoration_manager_v1::ZxdgDecorationManagerV1,
    wayland_protocols::xdg::decoration::zv1::client::zxdg_toplevel_decoration_v1::ZxdgToplevelDecorationV1,
    wayland_protocols::xdg::dialog::v1::client::xdg_wm_dialog_v1::XdgWmDialogV1,
    wayland_protocols::xdg::dialog::v1::client::xdg_dialog_v1::XdgDialogV1,
);

impl wayland_client::Dispatch<wayland_protocols::xdg::shell::client::xdg_wm_base::XdgWmBase, ()>
    for HarnessClientState
{
    fn event(
        _: &mut Self,
        wm: &wayland_protocols::xdg::shell::client::xdg_wm_base::XdgWmBase,
        event: wayland_protocols::xdg::shell::client::xdg_wm_base::Event,
        (): &(),
        _: &wayland_client::Connection,
        _: &wayland_client::QueueHandle<Self>,
    ) {
        if let wayland_protocols::xdg::shell::client::xdg_wm_base::Event::Ping { serial } = event {
            wm.pong(serial);
        }
    }
}

impl wayland_client::Dispatch<wayland_protocols::xdg::shell::client::xdg_surface::XdgSurface, usize>
    for HarnessClientState
{
    fn event(
        state: &mut Self,
        surface: &wayland_protocols::xdg::shell::client::xdg_surface::XdgSurface,
        event: wayland_protocols::xdg::shell::client::xdg_surface::Event,
        &index: &usize,
        _: &wayland_client::Connection,
        _: &wayland_client::QueueHandle<Self>,
    ) {
        if let wayland_protocols::xdg::shell::client::xdg_surface::Event::Configure { serial } =
            event
        {
            surface.ack_configure(serial);
            state.configured[index] = true;
        }
    }
}

impl
    wayland_client::Dispatch<
        wayland_protocols::xdg::shell::client::xdg_toplevel::XdgToplevel,
        usize,
    > for HarnessClientState
{
    fn event(
        state: &mut Self,
        _: &wayland_protocols::xdg::shell::client::xdg_toplevel::XdgToplevel,
        event: wayland_protocols::xdg::shell::client::xdg_toplevel::Event,
        &index: &usize,
        _: &wayland_client::Connection,
        _: &wayland_client::QueueHandle<Self>,
    ) {
        use wayland_protocols::xdg::shell::client::xdg_toplevel::Event;
        match event {
            Event::Configure { width, height, .. } => {
                state.configures[index].push((width, height));
            }
            Event::ConfigureBounds { width, height } => {
                state.bounds[index].push((width, height));
            }
            _ => {}
        }
    }
}

pub(crate) type SyncedEvents = (Vec<Vec<(i32, i32)>>, Vec<Vec<(i32, i32)>>);

enum HarnessCommand {
    Sync(std::sync::mpsc::Sender<SyncedEvents>),
    Quit,
}

fn create_shm_buffer(
    shm: &wayland_client::protocol::wl_shm::WlShm,
    qh: &wayland_client::QueueHandle<HarnessClientState>,
    (w, h): (i32, i32),
) -> (
    wayland_client::protocol::wl_shm_pool::WlShmPool,
    wayland_client::protocol::wl_buffer::WlBuffer,
    std::fs::File,
) {
    use std::os::fd::AsFd;
    let bytes = (w * h * 4) as u64;
    let file = tempfile::tempfile().expect("shm file");
    file.set_len(bytes).expect("set len");
    let pool = shm.create_pool(file.as_fd(), bytes as i32, qh, ());
    let buffer = pool.create_buffer(
        0,
        w,
        h,
        w * 4,
        wayland_client::protocol::wl_shm::Format::Argb8888,
        qh,
        (),
    );
    (pool, buffer, file)
}

fn run_harness_client(
    client_end: std::os::unix::net::UnixStream,
    specs: Vec<TestWindowSpec>,
    ready_tx: &std::sync::mpsc::Sender<()>,
    cmd_rx: std::sync::mpsc::Receiver<HarnessCommand>,
) {
    use wayland_client::{
        Connection,
        globals::registry_queue_init,
        protocol::{wl_compositor::WlCompositor, wl_shm::WlShm},
    };
    use wayland_protocols::xdg::{
        decoration::zv1::client::{
            zxdg_decoration_manager_v1::ZxdgDecorationManagerV1, zxdg_toplevel_decoration_v1::Mode,
        },
        dialog::v1::client::xdg_wm_dialog_v1::XdgWmDialogV1,
        shell::client::xdg_wm_base::XdgWmBase,
    };

    let count = specs.len();
    let conn = Connection::from_socket(client_end).expect("wayland connection");
    let (globals, mut queue) =
        registry_queue_init::<HarnessClientState>(&conn).expect("registry init");
    let qh = queue.handle();
    let compositor: WlCompositor = globals.bind(&qh, 1..=6, ()).expect("wl_compositor");
    let shm: WlShm = globals.bind(&qh, 1..=1, ()).expect("wl_shm");
    let wm_base: XdgWmBase = globals.bind(&qh, 1..=7, ()).expect("xdg_wm_base");
    let decorations: ZxdgDecorationManagerV1 =
        globals.bind(&qh, 1..=2, ()).expect("xdg_decoration");
    let dialogs: XdgWmDialogV1 = globals.bind(&qh, 1..=1, ()).expect("xdg_dialog");

    let mut client = HarnessClientState {
        configured: vec![false; count],
        configures: vec![Vec::new(); count],
        bounds: vec![Vec::new(); count],
    };
    let mut held = Vec::with_capacity(count);
    let mut toplevels = Vec::with_capacity(count);

    for (index, spec) in specs.into_iter().enumerate() {
        let surface = compositor.create_surface(&qh, ());
        let xdg_surface = wm_base.get_xdg_surface(&surface, &qh, index);
        let toplevel = xdg_surface.get_toplevel(&qh, index);
        toplevel.set_app_id(spec.app_id.to_owned());
        if !spec.title.is_empty() {
            toplevel.set_title(spec.title.to_owned());
        }
        if let Some((w, h)) = spec.min_size {
            toplevel.set_min_size(w, h);
        }
        if let Some((w, h)) = spec.max_size {
            toplevel.set_max_size(w, h);
        }
        if let Some(parent_index) = spec.parent {
            toplevel.set_parent(Some(&toplevels[parent_index]));
        }
        let decoration = decorations.get_toplevel_decoration(&toplevel, &qh, ());
        decoration.set_mode(if spec.decorated {
            Mode::ServerSide
        } else {
            Mode::ClientSide
        });
        let dialog = spec.modal.then(|| {
            let dialog = dialogs.get_xdg_dialog(&toplevel, &qh, ());
            dialog.set_modal();
            dialog
        });
        surface.commit();
        while !client.configured[index] {
            queue.blocking_dispatch(&mut client).expect("configure");
        }
        let (pool, buffer, file) = create_shm_buffer(&shm, &qh, spec.size);
        surface.attach(Some(&buffer), 0, 0);
        surface.commit();
        queue.roundtrip(&mut client).expect("mapped");
        toplevels.push(toplevel);
        held.push((surface, xdg_surface, decoration, dialog, pool, buffer, file));
    }
    ready_tx.send(()).expect("ready");

    for cmd in cmd_rx {
        match cmd {
            HarnessCommand::Sync(reply) => {
                queue.roundtrip(&mut client).expect("sync");
                let _ = reply.send((client.configures.clone(), client.bounds.clone()));
            }
            HarnessCommand::Quit => break,
        }
    }
    drop(held);
    drop(toplevels);
}

pub(crate) struct MappedHarness {
    cmd_tx: std::sync::mpsc::Sender<HarnessCommand>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl MappedHarness {
    pub(crate) fn spawn(
        state: &mut crate::state::State,
        event_loop: &mut calloop::EventLoop<'static, crate::state::State>,
        specs: Vec<TestWindowSpec>,
    ) -> (Self, Vec<crate::window::WindowId>) {
        use std::{
            os::unix::net::UnixStream,
            sync::mpsc,
            time::{Duration, Instant},
        };

        let existing = state.shell.windows.len();
        let (server_end, client_end) = UnixStream::pair().expect("socket pair");
        state.add_client(server_end);
        let (ready_tx, ready_rx) = mpsc::channel();
        let (cmd_tx, cmd_rx) = mpsc::channel();
        let thread =
            std::thread::spawn(move || run_harness_client(client_end, specs, &ready_tx, cmd_rx));

        let deadline = Instant::now() + Duration::from_secs(5);
        while ready_rx.try_recv().is_err() {
            assert!(Instant::now() < deadline, "timed out mapping test windows");
            state
                .turn(event_loop, Some(Duration::from_millis(5)))
                .expect("turn");
        }
        let ids = state.shell.windows[existing..]
            .iter()
            .map(|window| window.id)
            .collect();
        (
            Self {
                cmd_tx,
                thread: Some(thread),
            },
            ids,
        )
    }

    pub(crate) fn sync(
        &self,
        state: &mut crate::state::State,
        event_loop: &mut calloop::EventLoop<'static, crate::state::State>,
    ) -> SyncedEvents {
        use std::{
            sync::mpsc,
            time::{Duration, Instant},
        };
        let (tx, rx) = mpsc::channel();
        self.cmd_tx.send(HarnessCommand::Sync(tx)).expect("sync");
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if let Ok(result) = rx.try_recv() {
                return result;
            }
            assert!(Instant::now() < deadline, "timed out syncing test client");
            state
                .turn(event_loop, Some(Duration::from_millis(5)))
                .expect("turn");
        }
    }
}

impl Drop for MappedHarness {
    fn drop(&mut self) {
        let _ = self.cmd_tx.send(HarnessCommand::Quit);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

pub(crate) fn headless_state_with(
    outputs: usize,
    size: (i32, i32),
    animated: bool,
) -> (
    calloop::EventLoop<'static, crate::state::State>,
    crate::state::State,
) {
    use crate::{
        config::{BackendKind, Config, SettingsSource},
        geometry::Size,
        state::State,
    };

    let mut event_loop = calloop::EventLoop::try_new().expect("event loop");
    let mut config = Config {
        backend: BackendKind::Headless { outputs },
        output_size: Some(Size::from(size)),
        settings: SettingsSource::Fixed,
        ..Config::default()
    };
    config.desktop.animations.enabled = animated;
    let state = State::new(&config, &mut event_loop, false).expect("headless state");
    (event_loop, state)
}

#[test]
fn outputs_changed_rescues_offscreen_window_and_clears_stale_snapping_and_snap_layouts() {
    use std::time::Instant;

    use super::Setting;
    use crate::{
        geometry::{Point, Rectangle},
        settings::{Animations, TileGaps, WindowButton},
        tiling::{Snap, Snapping, Tile},
        titlebar::Titlebar,
    };

    let (mut event_loop, mut state) = headless_state_with(2, (800, 600), false);
    state.shell.desktop.look.buttons.right = vec![WindowButton::Close, WindowButton::Maximize];
    let second = state.shell.outputs[1].clone();
    let (_client, ids) = MappedHarness::spawn(
        &mut state,
        &mut event_loop,
        vec![
            TestWindowSpec {
                app_id: "offscreen",
                size: (200, 160),
                ..TestWindowSpec::default()
            },
            TestWindowSpec {
                app_id: "on-second",
                size: (300, 200),
                ..TestWindowSpec::default()
            },
        ],
    );
    let (offscreen, on_second) = (ids[0], ids[1]);
    state.move_to(offscreen, Point::from((-1000, -1000)));
    state.move_to(on_second, Point::from((900, 100)));

    let frame = state.shell.window(on_second).expect("window").frame();
    state.shell.snapping = Some(Snapping::new(
        on_second,
        second.clone(),
        Snap::Tile(Tile::LEFT),
        TileGaps::default(),
        frame,
        Instant::now(),
        Animations::default(),
    ));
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
    assert!(state.shell.snap_layouts.is_some());

    state
        .configure_outputs(vec![(second, Setting::Disabled)], false)
        .expect("disable second output");

    let rescued = state.shell.window(offscreen).expect("offscreen window");
    let first_area = Rectangle::from_size((800, 600).into());
    assert!(
        first_area.contains(rescued.location),
        "offscreen window should be rescued onto remaining output, got {:?}",
        rescued.location
    );
    assert!(
        state.shell.snapping.is_none(),
        "stale snapping targeting removed output must be cleared"
    );
    assert!(
        state.shell.snap_layouts.is_none(),
        "stale snap_layouts targeting removed output must be cleared"
    );
}

#[test]
fn follow_refresh_rates_in_prepare_frame_does_not_queue_redundant_frame() {
    use std::time::{Duration, Instant};

    use crate::geometry::Point;

    let (mut event_loop, mut state) = headless_state_with(1, (800, 600), false);
    let (_client, ids) = MappedHarness::spawn(
        &mut state,
        &mut event_loop,
        vec![TestWindowSpec {
            app_id: "still-game",
            size: (800, 600),
            decorated: false,
            ..TestWindowSpec::default()
        }],
    );
    let id = ids[0];
    state.move_to(id, Point::from((0, 0)));
    let still_since = Instant::now()
        .checked_sub(Duration::from_secs(2))
        .expect("2 seconds before now");
    state.shell.window_mut(id).expect("window").committed = still_since;
    state.protocols.heads[0].variable_refresh_rate = true;
    state.protocols.heads[0].refresh_following = true;
    state.clear_scheduled_frame();

    state.prepare_frame();

    assert!(
        !state.protocols.heads[0].refresh_following,
        "VRR must disengage once covering window stays still"
    );
    assert!(
        !state.frame_queued(),
        "prepare_frame must not queue a redundant follow-up frame on a free output"
    );
    assert!(
        state.next_frame_due_at().is_none(),
        "prepare_frame must not arm next_frame for a VRR-off transition on a free output"
    );
}

#[test]
fn follow_refresh_rates_reconciles_reverted_vrr_and_queues_only_when_busy() {
    // Reverted VRR-on commit: backend stayed false while head was true; refused retry keeps head false.
    let mut head_following = true;
    let (changed, queue_followup) =
        super::update_refresh_following(&mut head_following, Some(false), true, false, |_| false);
    assert!(!head_following);
    assert!(changed);
    assert!(!queue_followup);

    // Reverted VRR-off commit: backend stayed true while head was false; refused retry keeps head true.
    let mut head_following = false;
    let (changed, queue_followup) =
        super::update_refresh_following(&mut head_following, Some(true), false, false, |_| false);
    assert!(head_following);
    assert!(changed);
    assert!(!queue_followup);

    // Free output turning VRR off does not schedule a redundant follow-up frame.
    let mut head_following = true;
    let (changed, queue_followup) =
        super::update_refresh_following(&mut head_following, Some(true), false, false, |_| true);
    assert!(!head_following);
    assert!(changed);
    assert!(!queue_followup);

    // Busy output with an in-flight flip queues a follow-up frame for both VRR off and VRR on.
    let mut head_following = true;
    let (changed, queue_followup) =
        super::update_refresh_following(&mut head_following, Some(true), false, true, |_| true);
    assert!(!head_following);
    assert!(changed);
    assert!(queue_followup);

    let mut head_following = false;
    let (changed, queue_followup) =
        super::update_refresh_following(&mut head_following, Some(false), true, true, |_| true);
    assert!(head_following);
    assert!(changed);
    assert!(queue_followup);
}

fn drain_frames(
    state: &mut crate::state::State,
    event_loop: &mut calloop::EventLoop<'static, crate::state::State>,
) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    while state.frame_queued() {
        assert!(
            std::time::Instant::now() < deadline,
            "state never became idle"
        );
        state.frame();
        state
            .turn(event_loop, Some(std::time::Duration::from_millis(5)))
            .expect("turn");
    }
}

#[test]
fn disabling_pointer_output_clamps_pointer_repoints_and_queues_frame() {
    use super::Setting;
    use crate::geometry::Point;

    let (mut event_loop, mut state) = headless_state_with(2, (800, 600), false);
    let second = state.shell.outputs[1].clone();
    state.shell.pointer = Point::from((1200.0, 300.0));
    drain_frames(&mut state, &mut event_loop);
    assert!(!state.frame_queued());

    state
        .configure_outputs(vec![(second, Setting::Disabled)], false)
        .expect("disable second output");

    assert!(
        state.shell.pointer.x < 800.0 && state.shell.pointer.x >= 0.0,
        "pointer must be clamped into the remaining output, got {:?}",
        state.shell.pointer
    );
    assert!(state.frame_queued(), "outputs_changed must queue a frame");
}

#[derive(Default)]
struct PowerPeer;

impl
    wayland_client::Dispatch<
        wayland_client::protocol::wl_registry::WlRegistry,
        wayland_client::globals::GlobalListContents,
    > for PowerPeer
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

impl wayland_client::Dispatch<wayland_client::protocol::wl_output::WlOutput, ()> for PowerPeer {
    fn event(
        _: &mut Self,
        _: &wayland_client::protocol::wl_output::WlOutput,
        _: wayland_client::protocol::wl_output::Event,
        (): &(),
        _: &wayland_client::Connection,
        _: &wayland_client::QueueHandle<Self>,
    ) {
    }
}

impl
    wayland_client::Dispatch<
        wayland_protocols_wlr::output_power_management::v1::client::zwlr_output_power_manager_v1::ZwlrOutputPowerManagerV1,
        (),
    > for PowerPeer
{
    fn event(
        _: &mut Self,
        _: &wayland_protocols_wlr::output_power_management::v1::client::zwlr_output_power_manager_v1::ZwlrOutputPowerManagerV1,
        _: wayland_protocols_wlr::output_power_management::v1::client::zwlr_output_power_manager_v1::Event,
        (): &(),
        _: &wayland_client::Connection,
        _: &wayland_client::QueueHandle<Self>,
    ) {
    }
}

impl
    wayland_client::Dispatch<
        wayland_protocols_wlr::output_power_management::v1::client::zwlr_output_power_v1::ZwlrOutputPowerV1,
        (),
    > for PowerPeer
{
    fn event(
        _: &mut Self,
        _: &wayland_protocols_wlr::output_power_management::v1::client::zwlr_output_power_v1::ZwlrOutputPowerV1,
        _: wayland_protocols_wlr::output_power_management::v1::client::zwlr_output_power_v1::Event,
        (): &(),
        _: &wayland_client::Connection,
        _: &wayland_client::QueueHandle<Self>,
    ) {
    }
}

#[test]
fn set_lit_and_wake_outputs_queue_frame_and_unknown_power_mode_posts_invalid_mode() {
    use std::{
        os::unix::net::UnixStream,
        sync::mpsc,
        thread,
        time::{Duration, Instant},
    };
    use wayland_client::{
        Connection, Proxy,
        backend::{WaylandError, protocol::Argument, protocol::Message},
        globals::registry_queue_init,
        protocol::wl_output::WlOutput,
    };
    use wayland_protocols_wlr::output_power_management::v1::client::{
        zwlr_output_power_manager_v1::ZwlrOutputPowerManagerV1, zwlr_output_power_v1,
    };

    let (mut event_loop, mut state) = headless_state_with(1, (800, 600), false);
    let output = state.shell.outputs[0].clone();

    drain_frames(&mut state, &mut event_loop);
    assert!(!state.frame_queued());
    state.set_lit(&output, false);
    assert!(state.frame_queued(), "set_lit(false) must queue a frame");

    drain_frames(&mut state, &mut event_loop);
    assert!(!state.frame_queued());
    state.wake_outputs();
    assert!(
        state.frame_queued(),
        "wake_outputs must queue a frame when waking unlit displays"
    );

    let (server_end, client_end) = UnixStream::pair().expect("socket pair");
    state.add_client(server_end);
    let (done_tx, done_rx) = mpsc::channel();
    let worker = thread::spawn(move || {
        let conn = Connection::from_socket(client_end).expect("connection");
        let (globals, mut queue) = registry_queue_init::<PowerPeer>(&conn).expect("registry");
        let qh = queue.handle();
        let manager: ZwlrOutputPowerManagerV1 = globals.bind(&qh, 1..=1, ()).expect("manager");
        let wl_output: WlOutput = globals.bind(&qh, 1..=4, ()).expect("wl_output");
        let power = manager.get_output_power(&wl_output, &qh, ());
        let mut peer = PowerPeer;
        queue.roundtrip(&mut peer).expect("power created");
        power
            .backend()
            .upgrade()
            .expect("backend")
            .send_request(
                Message {
                    sender_id: power.id(),
                    opcode: zwlr_output_power_v1::REQ_SET_MODE_OPCODE,
                    args: [Argument::Uint(99)].into_iter().collect(),
                },
                None,
                None,
            )
            .expect("send invalid mode");
        let err = queue.roundtrip(&mut peer).err();
        let _ = done_tx.send(err);
    });

    let deadline = Instant::now() + Duration::from_secs(5);
    let err = loop {
        if let Ok(err) = done_rx.try_recv() {
            break err;
        }
        assert!(Instant::now() < deadline, "timed out waiting on power test");
        state
            .turn(&mut event_loop, Some(Duration::from_millis(5)))
            .expect("turn");
    };
    worker.join().expect("worker");
    let Some(wayland_client::DispatchError::Backend(WaylandError::Protocol(protocol))) = err else {
        panic!("expected InvalidMode protocol error, got {err:?}");
    };
    assert_eq!(
        protocol.code,
        zwlr_output_power_v1::Error::InvalidMode as u32
    );
}

#[test]
fn plugging_output_after_zero_outputs_rescues_fullscreen_maximized_and_offscreen_windows() {
    use crate::{
        geometry::{Point, Rectangle, Size},
        tiling::Fit,
    };

    let (mut event_loop, mut state) = headless_state_with(1, (3840, 2160), false);
    let first = state.shell.outputs[0].clone();
    let (_client, ids) = MappedHarness::spawn(
        &mut state,
        &mut event_loop,
        vec![
            TestWindowSpec {
                app_id: "fullscreen",
                size: (400, 300),
                ..TestWindowSpec::default()
            },
            TestWindowSpec {
                app_id: "maximized",
                size: (400, 300),
                ..TestWindowSpec::default()
            },
            TestWindowSpec {
                app_id: "floating",
                size: (400, 300),
                ..TestWindowSpec::default()
            },
        ],
    );
    let (full, maxed, floating) = (ids[0], ids[1], ids[2]);
    state.arrange(full, Fit::Floating, Some(first.clone()));
    state.arrange(
        maxed,
        Fit::Maximized {
            output: first.clone(),
            from: None,
        },
        None,
    );
    state.move_to(floating, Point::from((2500, 1400)));
    state.shell.pointer = Point::from((3000.0, 1800.0));

    state.remove_output(&first).expect("unplug only output");
    assert_eq!(state.shell.outputs, [] as [super::Output; 0]);

    let replacement = state
        .add_output(Some(Size::from((1920, 1080))), Some(60_000), Some("PLUG-1"))
        .expect("plug replacement output");

    let full_window = state.shell.window(full).expect("fullscreen window");
    assert_eq!(full_window.fullscreen_on.as_ref(), Some(&replacement));
    assert!(full_window.covers(&replacement));

    let maxed_window = state.shell.window(maxed).expect("maximized window");
    assert_eq!(maxed_window.fit.output(), Some(&replacement));
    assert!(maxed_window.maximized());

    let floating_window = state.shell.window(floating).expect("floating window");
    let area = Rectangle::from_size((1920, 1080).into());
    assert!(
        area.contains(floating_window.location),
        "floating window stayed off-screen at {:?}",
        floating_window.location
    );
    assert!(
        state.shell.pointer.x < 1920.0 && state.shell.pointer.y < 1080.0,
        "pointer stayed off-screen at {:?}",
        state.shell.pointer
    );
}

#[test]
fn disabling_output_clamps_pointer_and_clears_bar_reveal() {
    use super::Setting;
    use crate::geometry::Point;

    let (mut _event_loop, mut state) = headless_state_with(2, (800, 600), false);
    let first = state.shell.outputs[0].clone();
    let second = state.shell.outputs[1].clone();

    state.shell.pointer = Point::from((1200.0, 300.0));
    state.lower_bar(&second, 0.8);
    assert!(state.shell.bar_reveal.is_some());

    state
        .configure_outputs(vec![(second, Setting::Disabled)], false)
        .expect("disable second output");

    assert!(
        state.shell.pointer.x < 800.0 && state.shell.pointer.x >= 0.0,
        "pointer must clamp onto surviving output after disable: {:?}",
        state.shell.pointer
    );
    assert_eq!(state.output_at(state.shell.pointer), Some(first));
    assert!(
        state.shell.bar_reveal.is_none(),
        "bar_reveal targeting disabled output must be cleared"
    );
}
