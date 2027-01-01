use std::{os::unix::net::UnixStream, sync::mpsc, thread, time::Duration};

use wayland_client::{
    Connection, Dispatch, QueueHandle, event_created_child,
    globals::{GlobalListContents, registry_queue_init},
    protocol::wl_registry::WlRegistry,
};
use wayland_protocols::ext::workspace::v1::client::{
    ext_workspace_group_handle_v1::{self, ExtWorkspaceGroupHandleV1},
    ext_workspace_handle_v1::{self, ExtWorkspaceHandleV1},
    ext_workspace_manager_v1::{self, ExtWorkspaceManagerV1},
};

use crate::outputs::tests::headless_state_with;

#[derive(Default)]
struct WorkspaceClient {
    groups: Vec<ExtWorkspaceGroupHandleV1>,
    done: bool,
}

impl Dispatch<WlRegistry, GlobalListContents> for WorkspaceClient {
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

impl Dispatch<ExtWorkspaceManagerV1, ()> for WorkspaceClient {
    fn event(
        state: &mut Self,
        _: &ExtWorkspaceManagerV1,
        event: ext_workspace_manager_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            ext_workspace_manager_v1::Event::WorkspaceGroup { workspace_group } => {
                state.groups.push(workspace_group);
            }
            ext_workspace_manager_v1::Event::Done => state.done = true,
            _ => {}
        }
    }

    event_created_child!(WorkspaceClient, ExtWorkspaceManagerV1, [
        ext_workspace_manager_v1::EVT_WORKSPACE_GROUP_OPCODE => (ExtWorkspaceGroupHandleV1, ()),
        ext_workspace_manager_v1::EVT_WORKSPACE_OPCODE => (ExtWorkspaceHandleV1, ()),
    ]);
}

impl Dispatch<ExtWorkspaceGroupHandleV1, ()> for WorkspaceClient {
    fn event(
        _: &mut Self,
        _: &ExtWorkspaceGroupHandleV1,
        _: ext_workspace_group_handle_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ExtWorkspaceHandleV1, ()> for WorkspaceClient {
    fn event(
        _: &mut Self,
        _: &ExtWorkspaceHandleV1,
        _: ext_workspace_handle_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

#[test]
fn destroying_workspace_group_handle_prunes_dead_group() {
    let (mut event_loop, mut state) = headless_state_with(1, (800, 600), false);
    let (server, client_stream) = UnixStream::pair().expect("socket pair");
    state.add_client(server);

    let (destroy_tx, destroy_rx) = mpsc::channel::<()>();
    let (done_tx, done_rx) = mpsc::channel::<()>();
    let (stop_tx, stop_rx) = mpsc::channel::<()>();

    let handle = thread::spawn(move || {
        let conn = Connection::from_socket(client_stream).expect("connection");
        let (globals, mut queue) = registry_queue_init::<WorkspaceClient>(&conn).expect("registry");
        let qh = queue.handle();
        let mut client = WorkspaceClient::default();
        let _manager: ExtWorkspaceManagerV1 = globals
            .bind(&qh, 1..=1, ())
            .expect("ext_workspace_manager_v1");
        while !client.done {
            queue.blocking_dispatch(&mut client).expect("dispatch");
        }
        let _ = done_tx.send(());
        let _ = destroy_rx.recv();
        for group in client.groups.drain(..) {
            group.destroy();
        }
        conn.flush().expect("flush destroy");
        let _ = stop_rx.recv();
    });

    for _ in 0..100 {
        let _ = event_loop.dispatch(Some(Duration::from_millis(10)), &mut state);
        state.publish_workspaces();
        let _ = state.display.flush_clients();
        if done_rx.try_recv().is_ok() {
            break;
        }
    }
    assert_eq!(state.protocols.workspace_list.managers.len(), 1);
    assert_eq!(state.protocols.workspace_list.managers[0].groups.len(), 1);

    let _ = destroy_tx.send(());
    for _ in 0..40 {
        let _ = event_loop.dispatch(Some(Duration::from_millis(10)), &mut state);
        let _ = state.display.flush_clients();
        if state.protocols.workspace_list.managers[0].groups.is_empty() {
            break;
        }
    }
    assert!(
        state.protocols.workspace_list.managers[0].groups.is_empty(),
        "destroying ExtWorkspaceGroupHandleV1 must prune the dead group from manager.groups"
    );

    let _ = stop_tx.send(());
    let _ = handle.join();
}
