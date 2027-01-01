use std::{
    collections::BTreeSet,
    os::unix::net::UnixStream,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

use calloop::EventLoop;
use wayland_client::{
    Connection, Dispatch, QueueHandle,
    globals::{GlobalListContents, registry_queue_init},
    protocol::wl_registry::WlRegistry,
};

use super::{DETECTED_ENGINE, detected_sandbox_for_fd, detected_sandbox_for_peer};
use crate::{control::Sandbox, outputs::tests::headless_state_with, state::State};

const PRIVILEGED_CHECKED: &[&str] = &[
    "zwp_virtual_keyboard_manager_v1",
    "ext_data_control_manager_v1",
    "ext_image_copy_capture_manager_v1",
    "wp_security_context_manager_v1",
];

struct GlobalProbe;

impl Dispatch<WlRegistry, GlobalListContents> for GlobalProbe {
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

fn list_globals(
    state: &mut State,
    event_loop: &mut EventLoop<'static, State>,
    client_end: UnixStream,
) -> BTreeSet<String> {
    let (tx, rx) = mpsc::channel();
    let worker = thread::spawn(move || {
        let connection = Connection::from_socket(client_end).expect("wayland connection");
        let (globals, _queue) = registry_queue_init::<GlobalProbe>(&connection).expect("globals");
        let interfaces: BTreeSet<String> = globals
            .contents()
            .clone_list()
            .into_iter()
            .map(|global| global.interface)
            .collect();
        let _ = tx.send(interfaces);
    });
    let deadline = Instant::now() + Duration::from_secs(5);
    let interfaces = loop {
        if let Ok(interfaces) = rx.try_recv() {
            break interfaces;
        }
        assert!(Instant::now() < deadline, "timed out listing globals");
        state
            .turn(event_loop, Some(Duration::from_millis(5)))
            .expect("turn");
    };
    worker.join().expect("worker");
    interfaces
}

#[test]
fn detected_sandbox_for_peer_fails_closed_on_missing_credentials_and_sandboxed_pids() {
    assert_eq!(
        detected_sandbox_for_peer(None, |_| false, |_| Some("unused".to_owned())),
        Some(Sandbox {
            engine: Some(DETECTED_ENGINE.to_owned()),
            app_id: None,
            instance_id: None,
        })
    );
    assert_eq!(
        detected_sandbox_for_peer(Some(42), |_| true, |_| Some("org.example.App".to_owned())),
        Some(Sandbox {
            engine: Some(DETECTED_ENGINE.to_owned()),
            app_id: Some("org.example.App".to_owned()),
            instance_id: None,
        })
    );
    assert_eq!(
        detected_sandbox_for_peer(Some(42), |_| true, |_| None),
        Some(Sandbox {
            engine: Some(DETECTED_ENGINE.to_owned()),
            app_id: None,
            instance_id: None,
        })
    );
    assert_eq!(
        detected_sandbox_for_peer(Some(42), |_| false, |_| Some("org.example.App".to_owned())),
        None
    );
}

#[test]
fn socket_peercred_failure_on_non_socket_fd_fails_closed() {
    let (read_end, _write_end) = std::io::pipe().expect("pipe");
    assert_eq!(
        detected_sandbox_for_fd(&read_end),
        Some(Sandbox {
            engine: Some(DETECTED_ENGINE.to_owned()),
            app_id: None,
            instance_id: None,
        })
    );
}

#[test]
fn detected_sandbox_client_hides_privileged_globals_while_host_socket_client_sees_them() {
    let (mut event_loop, mut state) = headless_state_with(1, (128, 128), false);

    let (server_boxed, client_boxed) = UnixStream::pair().expect("socket pair");
    let detected = detected_sandbox_for_peer(Some(99), |_| true, |_| None);
    assert!(detected.is_some());
    state.insert_client(server_boxed, detected);
    let boxed_globals = list_globals(&mut state, &mut event_loop, client_boxed);
    assert!(boxed_globals.contains("wl_compositor"));
    assert!(boxed_globals.contains("xdg_wm_base"));
    for interface in PRIVILEGED_CHECKED {
        assert!(
            !boxed_globals.contains(*interface),
            "detected sandbox client unexpectedly saw {interface}"
        );
    }

    let (server_failed, client_failed) = UnixStream::pair().expect("socket pair");
    let (pipe_read, _pipe_write) = std::io::pipe().expect("pipe");
    let failed_cred = detected_sandbox_for_fd(&pipe_read);
    assert!(failed_cred.is_some());
    state.insert_client(server_failed, failed_cred);
    let failed_globals = list_globals(&mut state, &mut event_loop, client_failed);
    for interface in PRIVILEGED_CHECKED {
        assert!(
            !failed_globals.contains(*interface),
            "peercred-failed client unexpectedly saw {interface}"
        );
    }

    let (server_host, client_host) = UnixStream::pair().expect("socket pair");
    state.add_socket_client(server_host);
    let host_globals = list_globals(&mut state, &mut event_loop, client_host);
    for interface in PRIVILEGED_CHECKED {
        assert!(
            host_globals.contains(*interface),
            "unsandboxed host socket client missing {interface}"
        );
    }
}
