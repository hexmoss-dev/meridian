use super::*;

fn rect(x: i32, y: i32, w: i32, h: i32) -> Rectangle<i32, Logical> {
    Rectangle::new((x, y).into(), (w, h).into())
}

#[test]
fn a_dialog_is_centred_on_its_parent() {
    let area = Some(rect(0, 0, 1000, 800));
    let at = over_parent((200, 100).into(), rect(100, 100, 400, 300), area);
    assert_eq!(at, Point::from((200, 200)));
}

#[test]
fn a_dialog_is_centred_on_what_shows_of_its_parent() {
    let area = Some(rect(0, 0, 1000, 800));
    let at = over_parent((200, 100).into(), rect(800, 100, 400, 300), area);
    assert_eq!(at, Point::from((800, 200)));
}

#[test]
fn a_dialog_stays_inside_the_area_where_it_fits() {
    let area = Some(rect(0, 32, 1000, 768));
    let at = over_parent((300, 200).into(), rect(-50, 0, 100, 100), area);
    assert_eq!(at, Point::from((0, 32)));
    let tall = over_parent((300, 900).into(), rect(100, 100, 400, 300), area);
    assert_eq!(tall.x, 150);
    assert_eq!(tall.y, 250 - 450);
}

#[test]
fn attach_dialogs_propagates_nested_modal_chain_in_one_call() {
    use crate::outputs::tests::{MappedHarness, TestWindowSpec, headless_state_with};

    let (mut event_loop, mut state) = headless_state_with(1, (1000, 800), false);
    let (_client, ids) = MappedHarness::spawn(
        &mut state,
        &mut event_loop,
        vec![
            TestWindowSpec {
                app_id: "root",
                size: (400, 300),
                ..TestWindowSpec::default()
            },
            TestWindowSpec {
                app_id: "modal-b",
                size: (260, 200),
                parent: Some(0),
                modal: true,
                ..TestWindowSpec::default()
            },
            TestWindowSpec {
                app_id: "modal-c",
                size: (140, 100),
                parent: Some(1),
                modal: true,
                ..TestWindowSpec::default()
            },
        ],
    );
    let (root, modal_b, modal_c) = (ids[0], ids[1], ids[2]);
    // Place child modal C before its parent modal B so a single pass visits C first.
    let pos_b = state
        .shell
        .windows
        .iter()
        .position(|w| w.id == modal_b)
        .expect("B");
    let pos_c = state
        .shell
        .windows
        .iter()
        .position(|w| w.id == modal_c)
        .expect("C");
    state.shell.windows.swap(pos_b, pos_c);

    state.move_to(root, Point::from((360, 220)));
    state.attach_dialogs();

    let expected_b = state.place_over(
        state.shell.window(modal_b).expect("B"),
        state.shell.window(root).expect("A"),
    );
    let actual_b = state.shell.window(modal_b).expect("B").location;
    assert_eq!(actual_b, expected_b);

    let expected_c = state.place_over(
        state.shell.window(modal_c).expect("C"),
        state.shell.window(modal_b).expect("B"),
    );
    let actual_c = state.shell.window(modal_c).expect("C").location;
    assert_eq!(
        actual_c, expected_c,
        "nested modal C must settle over B's new location in one attach_dialogs() call"
    );
}

#[test]
fn minimizing_parent_or_modal_minimizes_and_restores_family_together() {
    use crate::outputs::tests::{MappedHarness, TestWindowSpec, headless_state_with};

    let (mut event_loop, mut state) = headless_state_with(1, (1000, 800), false);
    let (_client, ids) = MappedHarness::spawn(
        &mut state,
        &mut event_loop,
        vec![
            TestWindowSpec {
                app_id: "root",
                size: (400, 300),
                ..TestWindowSpec::default()
            },
            TestWindowSpec {
                app_id: "modal",
                size: (200, 150),
                parent: Some(0),
                modal: true,
                ..TestWindowSpec::default()
            },
        ],
    );
    let (root, modal) = (ids[0], ids[1]);
    assert_eq!(state.focused(), Some(modal));

    state.set_minimized(root, true);
    assert!(state.shell.window(root).expect("root").minimized);
    assert!(
        state.shell.window(modal).expect("modal").minimized,
        "minimizing parent must also minimize its attached modal dialog"
    );
    assert!(state.shell.modal_child(root).is_none());
    assert!(state.attached_to(modal).is_none());

    state.focus(Some(root));
    assert!(!state.shell.window(root).expect("root").minimized);
    assert!(
        !state.shell.window(modal).expect("modal").minimized,
        "restoring parent must restore its attached modal dialog"
    );
    assert_eq!(state.focused(), Some(modal));

    state.set_minimized(modal, true);
    assert!(
        state.shell.window(modal).expect("modal").minimized,
        "minimizing modal must not immediately unminimize itself"
    );
    assert!(
        state.shell.window(root).expect("root").minimized,
        "minimizing an attached modal must minimize its root parent family"
    );
    assert_ne!(state.focused(), Some(modal));
}

#[test]
fn minimized_modal_never_blocks_or_attaches_to_parent() {
    use crate::outputs::tests::{MappedHarness, TestWindowSpec, headless_state_with};

    let (mut event_loop, mut state) = headless_state_with(1, (1000, 800), false);
    let (_client, ids) = MappedHarness::spawn(
        &mut state,
        &mut event_loop,
        vec![
            TestWindowSpec {
                app_id: "root",
                size: (400, 300),
                ..TestWindowSpec::default()
            },
            TestWindowSpec {
                app_id: "modal",
                size: (200, 150),
                parent: Some(0),
                modal: true,
                ..TestWindowSpec::default()
            },
        ],
    );
    let (root, modal) = (ids[0], ids[1]);
    state.shell.window_mut(modal).expect("modal").minimized = true;
    assert!(
        state.shell.modal_child(root).is_none(),
        "a minimized modal dialog must not block or dim its parent"
    );
    assert!(state.attached_to(modal).is_none());
}

#[test]
fn overview_places_nested_modal_chain_without_dropping_grandchild() {
    use crate::outputs::tests::{MappedHarness, TestWindowSpec, headless_state_with};

    let (mut event_loop, mut state) = headless_state_with(1, (1000, 800), false);
    let (_client, ids) = MappedHarness::spawn(
        &mut state,
        &mut event_loop,
        vec![
            TestWindowSpec {
                app_id: "root",
                size: (400, 300),
                ..TestWindowSpec::default()
            },
            TestWindowSpec {
                app_id: "modal-b",
                size: (260, 200),
                parent: Some(0),
                modal: true,
                ..TestWindowSpec::default()
            },
            TestWindowSpec {
                app_id: "modal-c",
                size: (140, 100),
                parent: Some(1),
                modal: true,
                ..TestWindowSpec::default()
            },
        ],
    );
    state.toggle_overview();
    let overview = state.shell.overview.as_ref().expect("overview active");
    for id in ids {
        assert!(
            overview.places().iter().any(|&(window, _)| window == id),
            "overview must include window {id} in nested modal chain"
        );
    }
}

#[derive(Default)]
struct LiveDialogClient {
    configured: std::collections::HashSet<wayland_client::backend::ObjectId>,
}

impl
    wayland_client::Dispatch<
        wayland_client::protocol::wl_registry::WlRegistry,
        wayland_client::globals::GlobalListContents,
    > for LiveDialogClient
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

wayland_client::delegate_noop!(LiveDialogClient: ignore wayland_client::protocol::wl_compositor::WlCompositor);
wayland_client::delegate_noop!(LiveDialogClient: ignore wayland_client::protocol::wl_surface::WlSurface);
wayland_client::delegate_noop!(LiveDialogClient: ignore wayland_client::protocol::wl_shm::WlShm);
wayland_client::delegate_noop!(LiveDialogClient: ignore wayland_client::protocol::wl_shm_pool::WlShmPool);
wayland_client::delegate_noop!(LiveDialogClient: ignore wayland_client::protocol::wl_buffer::WlBuffer);
wayland_client::delegate_noop!(LiveDialogClient: ignore wayland_protocols::xdg::shell::client::xdg_toplevel::XdgToplevel);
wayland_client::delegate_noop!(LiveDialogClient: ignore wayland_protocols::xdg::dialog::v1::client::xdg_wm_dialog_v1::XdgWmDialogV1);
wayland_client::delegate_noop!(LiveDialogClient: ignore wayland_protocols::xdg::dialog::v1::client::xdg_dialog_v1::XdgDialogV1);

impl wayland_client::Dispatch<wayland_protocols::xdg::shell::client::xdg_wm_base::XdgWmBase, ()>
    for LiveDialogClient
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
    for LiveDialogClient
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
            use wayland_client::Proxy as _;
            surface.ack_configure(serial);
            client.configured.insert(surface.id());
        }
    }
}

fn spawn_live_dialog_client(
    client_end: std::os::unix::net::UnixStream,
    cmd_rx: std::sync::mpsc::Receiver<()>,
    ack_tx: std::sync::mpsc::Sender<()>,
) -> std::thread::JoinHandle<()> {
    use std::{io::Write as _, os::fd::AsFd};
    use wayland_client::{
        Connection,
        globals::registry_queue_init,
        protocol::{
            wl_compositor::WlCompositor,
            wl_shm::{self, WlShm},
        },
    };
    use wayland_protocols::xdg::{
        dialog::v1::client::xdg_wm_dialog_v1::XdgWmDialogV1, shell::client::xdg_wm_base::XdgWmBase,
    };

    std::thread::spawn(move || {
        let conn = Connection::from_socket(client_end).expect("connection");
        let (globals, mut queue) =
            registry_queue_init::<LiveDialogClient>(&conn).expect("registry");
        let qh = queue.handle();
        let compositor: WlCompositor = globals.bind(&qh, 1..=6, ()).expect("wl_compositor");
        let shm: WlShm = globals.bind(&qh, 1..=1, ()).expect("wl_shm");
        let wm_base: XdgWmBase = globals.bind(&qh, 1..=6, ()).expect("xdg_wm_base");
        let wm_dialog: XdgWmDialogV1 = globals.bind(&qh, 1..=1, ()).expect("xdg_wm_dialog_v1");

        let mut file = tempfile::tempfile().expect("shm file");
        let byte_len = 200 * 150 * 4;
        file.write_all(&vec![0xFF_u8; byte_len as usize])
            .expect("write shm");
        let pool = shm.create_pool(file.as_fd(), byte_len, &qh, ());
        let buf = pool.create_buffer(0, 200, 150, 200 * 4, wl_shm::Format::Xrgb8888, &qh, ());

        let mut data = LiveDialogClient::default();
        let p_surf = compositor.create_surface(&qh, ());
        let p_xdg = wm_base.get_xdg_surface(&p_surf, &qh, ());
        let p_top = p_xdg.get_toplevel(&qh, ());
        p_surf.commit();
        while !data.configured.contains(&wayland_client::Proxy::id(&p_xdg)) {
            queue.blocking_dispatch(&mut data).expect("p cfg");
        }
        p_surf.attach(Some(&buf), 0, 0);
        p_surf.commit();
        queue.roundtrip(&mut data).expect("p map");

        let c_surf = compositor.create_surface(&qh, ());
        let c_xdg = wm_base.get_xdg_surface(&c_surf, &qh, ());
        let c_top = c_xdg.get_toplevel(&qh, ());
        c_top.set_parent(Some(&p_top));
        c_surf.commit();
        while !data.configured.contains(&wayland_client::Proxy::id(&c_xdg)) {
            queue.blocking_dispatch(&mut data).expect("c cfg");
        }
        c_surf.attach(Some(&buf), 0, 0);
        c_surf.commit();
        queue.roundtrip(&mut data).expect("c map");

        let dialog = wm_dialog.get_xdg_dialog(&c_top, &qh, ());
        cmd_rx.recv().expect("wait set_modal");
        dialog.set_modal();
        queue.roundtrip(&mut data).expect("set_modal roundtrip");
        ack_tx.send(()).expect("modal set");

        cmd_rx.recv().expect("wait unset_modal");
        dialog.unset_modal();
        queue.roundtrip(&mut data).expect("unset_modal roundtrip");
        ack_tx.send(()).expect("modal unset");
        let _ = cmd_rx.recv();
    })
}

#[test]
fn live_xdg_dialog_modal_toggle_syncs_capabilities_and_focus() {
    use std::{os::unix::net::UnixStream, sync::mpsc};

    let (mut event_loop, mut state) = crate::handlers::tests::headless_state(1, (800, 600), false);
    let (server_end, client_end) = UnixStream::pair().expect("socket pair");
    state.add_client(server_end);
    let (cmd_tx, cmd_rx) = mpsc::channel();
    let (ack_tx, ack_rx) = mpsc::channel();
    let client = spawn_live_dialog_client(client_end, cmd_rx, ack_tx);

    crate::handlers::tests::turn_until(&mut state, &mut event_loop, |state| {
        state.shell.windows.iter().filter(|w| w.mapped).count() == 2
    });
    let parent_id = state.shell.windows[0].id;
    let child_id = state.shell.windows[1].id;
    state.focus(Some(parent_id));
    assert_eq!(state.focused(), Some(parent_id));
    assert!(!state.shell.window(child_id).expect("child").no_maximize);

    cmd_tx.send(()).expect("trigger set_modal");
    crate::handlers::tests::turn_until(&mut state, &mut event_loop, |_| ack_rx.try_recv().is_ok());
    assert!(
        state.shell.window(child_id).expect("child").no_maximize,
        "live set_modal must immediately update child wm_capabilities"
    );
    assert_eq!(
        state.focused(),
        Some(child_id),
        "live set_modal while parent is focused must move focus to modal child"
    );

    cmd_tx.send(()).expect("trigger unset_modal");
    crate::handlers::tests::turn_until(&mut state, &mut event_loop, |_| ack_rx.try_recv().is_ok());
    assert!(
        !state.shell.window(child_id).expect("child").no_maximize,
        "live unset_modal must immediately restore maximize capability"
    );

    let _ = cmd_tx.send(());
    client.join().expect("client finished");
}
