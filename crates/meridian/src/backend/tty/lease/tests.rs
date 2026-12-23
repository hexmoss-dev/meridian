use std::{
    io,
    os::unix::{fs::PermissionsExt, net::UnixStream},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use calloop::EventLoop;
use meridian_kms::drm::control::from_u32;
use wayland_client::{
    Connection, Dispatch, QueueHandle,
    globals::{GlobalListContents, registry_queue_init},
    protocol::wl_registry,
};
use wayland_protocols::wp::drm_lease::v1::client::{
    wp_drm_lease_connector_v1::{self, WpDrmLeaseConnectorV1 as ClientLeaseConnector},
    wp_drm_lease_device_v1::{self, WpDrmLeaseDeviceV1 as ClientLeaseDevice},
};

use super::*;
use crate::{
    config::{BackendKind, Config, SettingsSource},
    geometry::Size,
};

#[test]
fn open_reader_prefers_read_only_and_falls_back_to_seat_when_denied() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("card0");
    std::fs::write(&path, b"").expect("create file");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o444)).expect("chmod");

    let seat_called = AtomicBool::new(false);
    let opened = open_reader(&path, true, |_| -> io::Result<OwnedFd> {
        seat_called.store(true, Ordering::Relaxed);
        Err(io::Error::other("unexpected seat open"))
    })
    .expect("read-only file should open without O_RDWR or seat fallback");
    assert!(!seat_called.load(Ordering::Relaxed));
    drop(opened);

    // Permission denied: falls back to seat when active, fails without seat when inactive.
    let denied = |_: &Path| Err(io::Error::from(io::ErrorKind::PermissionDenied));
    let inactive = open_reader_with(&path, false, denied, |_| -> io::Result<OwnedFd> {
        seat_called.store(true, Ordering::Relaxed);
        Ok(OwnedFd::from(tempfile::tempfile().expect("tmp")))
    });
    assert!(inactive.is_err());
    assert!(!seat_called.load(Ordering::Relaxed));

    let active = open_reader_with(&path, true, denied, |_| {
        seat_called.store(true, Ordering::Relaxed);
        Ok(OwnedFd::from(tempfile::tempfile().expect("tmp")))
    });
    assert!(active.is_ok());
    assert!(seat_called.load(Ordering::Relaxed));

    // Non-root processes also get EACCES from the kernel on a 0000 file.
    if !rustix::process::geteuid().is_root() {
        seat_called.store(false, Ordering::Relaxed);
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).expect("chmod 0");
        let inactive = open_reader(&path, false, |_| -> io::Result<OwnedFd> {
            seat_called.store(true, Ordering::Relaxed);
            Ok(OwnedFd::from(tempfile::tempfile().expect("tmp")))
        });
        assert!(inactive.is_err());
        assert!(!seat_called.load(Ordering::Relaxed));

        let active = open_reader(&path, true, |_| {
            seat_called.store(true, Ordering::Relaxed);
            Ok(OwnedFd::from(tempfile::tempfile().expect("tmp")))
        });
        assert!(active.is_ok());
        assert!(seat_called.load(Ordering::Relaxed));
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644));
    }
}

struct TestLeaseGlobal {
    leases: Arc<Mutex<Leases>>,
    reader: Arc<Mutex<Option<io::Result<OwnedFd>>>>,
}

impl Binds<WpDrmLeaseDeviceV1> for TestLeaseGlobal {
    fn bind(
        &self,
        _state: &mut State,
        _display: &DisplayHandle,
        _client: &Client,
        resource: New<WpDrmLeaseDeviceV1>,
        data_init: &mut DataInit<'_, State>,
    ) {
        let device = data_init.init(resource, DeviceData);
        let reader = self
            .reader
            .lock()
            .expect("reader")
            .take()
            .unwrap_or_else(|| Err(io::Error::from(io::ErrorKind::PermissionDenied)));
        self.leases
            .lock()
            .expect("leases")
            .bind_device(device, reader);
    }

    fn can_view(&self, _client: &Client) -> bool {
        true
    }
}

#[derive(Default)]
struct ClientEvents {
    drm_fds: usize,
    connectors: usize,
    dones: usize,
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for ClientEvents {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ClientLeaseDevice, ()> for ClientEvents {
    fn event(
        state: &mut Self,
        _: &ClientLeaseDevice,
        event: wp_drm_lease_device_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wp_drm_lease_device_v1::Event::DrmFd { .. } => state.drm_fds += 1,
            wp_drm_lease_device_v1::Event::Connector { .. } => state.connectors += 1,
            wp_drm_lease_device_v1::Event::Done => state.dones += 1,
            _ => {}
        }
    }

    wayland_client::event_created_child!(ClientEvents, ClientLeaseDevice, [
        wp_drm_lease_device_v1::EVT_CONNECTOR_OPCODE => (ClientLeaseConnector, ()),
    ]);
}

impl Dispatch<ClientLeaseConnector, ()> for ClientEvents {
    fn event(
        _: &mut Self,
        _: &ClientLeaseConnector,
        _: wp_drm_lease_connector_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

fn run_bind_scenario(reader: io::Result<OwnedFd>) -> (ClientEvents, usize) {
    let mut event_loop = EventLoop::try_new().expect("event loop");
    let config = Config {
        backend: BackendKind::Headless { outputs: 1 },
        output_size: Some(Size::from((64, 48))),
        settings: SettingsSource::Fixed,
        ..Config::default()
    };
    let mut state = State::new(&config, &mut event_loop, false).expect("headless state");
    let mut leases = Leases {
        display: state.display.clone(),
        path: PathBuf::from("/dev/null"),
        devices: Vec::new(),
        offers: Vec::new(),
        given: Vec::new(),
    };
    let offer = Lendable {
        connector: from_u32(7).expect("connector handle"),
        name: "DP-9".to_owned(),
        description: "VR Headset".to_owned(),
    };
    leases.offer(std::slice::from_ref(&offer));
    let leases = Arc::new(Mutex::new(leases));
    let reader = Arc::new(Mutex::new(Some(reader)));
    state.display.create_global::<State, WpDrmLeaseDeviceV1, _>(
        1,
        TestLeaseGlobal {
            leases: Arc::clone(&leases),
            reader,
        },
    );

    let (server_end, client_end) = UnixStream::pair().expect("socket pair");
    state.add_client(server_end);

    let client_thread = std::thread::spawn(move || {
        let conn = Connection::from_socket(client_end).expect("connect");
        let (globals, mut queue) = registry_queue_init::<ClientEvents>(&conn).expect("registry");
        let _device: ClientLeaseDevice = globals
            .bind(&queue.handle(), 1..=1, ())
            .expect("bind lease device");
        let mut events = ClientEvents::default();
        queue.roundtrip(&mut events).expect("roundtrip");
        events
    });

    for _ in 0..40 {
        if client_thread.is_finished() {
            break;
        }
        let _ = state.turn(&mut event_loop, Some(std::time::Duration::from_millis(5)));
    }
    let events = client_thread.join().expect("client thread");
    let registered = leases.lock().expect("leases").devices.len();
    (events, registered)
}

#[test]
fn failed_lease_reader_emits_only_empty_done_without_connectors() {
    let (events, registered) =
        run_bind_scenario(Err(io::Error::from(io::ErrorKind::PermissionDenied)));
    assert_eq!(events.drm_fds, 0);
    assert_eq!(events.connectors, 0);
    assert_eq!(events.dones, 1);
    assert_eq!(registered, 0);

    let valid_fd = OwnedFd::from(tempfile::tempfile().expect("tmp"));
    let (ok_events, ok_registered) = run_bind_scenario(Ok(valid_fd));
    assert_eq!(ok_events.drm_fds, 1);
    assert_eq!(ok_events.connectors, 1);
    assert_eq!(ok_events.dones, 1);
    assert_eq!(ok_registered, 1);
}
