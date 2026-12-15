//! Displays not for the desktop, as a VR headset's, lent to the client that
//! asks for them over wp-drm-lease: the connector with a CRTC and a primary
//! plane of its own, until the client gives them back. Only clients outside
//! a sandbox see the offer, as a lease hands over the display whole.

use std::{
    fs::File,
    os::fd::{AsFd, BorrowedFd, OwnedFd},
    path::{Path, PathBuf},
    sync::Mutex,
};

use meridian_kms::{
    Card,
    drm::{
        Device as _,
        control::{Device as _, LeaseId, RawResourceHandle, connector, crtc, plane},
    },
};
use tracing::{info, warn};
use wayland_protocols::wp::drm_lease::v1::server::{
    wp_drm_lease_connector_v1::{self, WpDrmLeaseConnectorV1},
    wp_drm_lease_device_v1::{self, WpDrmLeaseDeviceV1},
    wp_drm_lease_request_v1::{self, WpDrmLeaseRequestV1},
    wp_drm_lease_v1::{self, WpDrmLeaseV1},
};
use wayland_server::{Client, DataInit, DisplayHandle, New, Resource, Weak, backend::ClientId};

use super::session::{SeatFd, Session};
use crate::{
    dispatch::{Binds, Requests},
    security::unsandboxed,
    state::State,
};

pub(super) struct Leases {
    display: DisplayHandle,
    path: PathBuf,
    devices: Vec<WpDrmLeaseDeviceV1>,
    offers: Vec<Offer>,
    given: Vec<Given>,
}

struct Offer {
    connector: connector::Handle,
    name: String,
    description: String,
    objects: Vec<WpDrmLeaseConnectorV1>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Lendable {
    pub connector: connector::Handle,
    pub name: String,
    pub description: String,
}

pub(super) struct Given {
    lessee: LeaseId,
    pub connectors: Vec<connector::Handle>,
    pub crtcs: Vec<crtc::Handle>,
    pub planes: Vec<plane::Handle>,
    lease: Weak<WpDrmLeaseV1>,
}

impl Leases {
    /// Offers the displays of the card at `path` to clients outside a
    /// sandbox.
    pub fn new(display: &DisplayHandle, path: &Path) -> Self {
        display.create_global::<State, WpDrmLeaseDeviceV1, _>(1, DeviceGlobal);
        Self {
            display: display.clone(),
            path: path.to_owned(),
            devices: Vec::new(),
            offers: Vec::new(),
            given: Vec::new(),
        }
    }

    pub fn given(&self) -> &[Given] {
        &self.given
    }

    /// Offers `lendable` and nothing else: offers not in it are withdrawn,
    /// and clients are told of those new to it.
    pub fn offer(&mut self, lendable: &[Lendable]) {
        let mut changed = false;
        self.offers.retain(|offer| {
            let kept = lendable
                .iter()
                .any(|lendable| lendable.connector == offer.connector);
            if !kept {
                for object in &offer.objects {
                    object.withdrawn();
                }
                changed = true;
            }
            kept
        });
        for lendable in lendable {
            if self
                .offers
                .iter()
                .any(|offer| offer.connector == lendable.connector)
            {
                continue;
            }
            info!(
                name = lendable.name,
                description = lendable.description,
                "a display not for the desktop is offered to clients"
            );
            let mut offer = Offer {
                connector: lendable.connector,
                name: lendable.name.clone(),
                description: lendable.description.clone(),
                objects: Vec::new(),
            };
            for device in &self.devices {
                tell(&self.display, device, &mut offer);
            }
            self.offers.push(offer);
            changed = true;
        }
        if changed {
            for device in &self.devices {
                device.done();
            }
        }
    }

    /// Ends the leases of `card` holding any of `connectors`, taking back
    /// what they hold.
    pub fn revoke(&mut self, card: &Card, connectors: &[connector::Handle]) {
        self.given.retain(|given| {
            let kept = !given
                .connectors
                .iter()
                .any(|connector| connectors.contains(connector));
            if !kept {
                end(card, given);
            }
            kept
        });
    }

    fn given_back(&mut self, card: &Card, lease: &WpDrmLeaseV1) {
        self.given.retain(|given| {
            let kept = given.lease != *lease;
            if !kept {
                end(card, given);
            }
            kept
        });
    }

    fn reader(&self, session: &Session) -> std::io::Result<OpenedReader<SeatFd>> {
        open_reader(&self.path, session.is_active(), |path| {
            session.open_device(path)
        })
    }

    fn bind_device<F: AsFd>(&mut self, device: WpDrmLeaseDeviceV1, reader: std::io::Result<F>) {
        match reader {
            Ok(fd) => {
                device.drm_fd(fd.as_fd());
                for offer in &mut self.offers {
                    tell(&self.display, &device, offer);
                }
                device.done();
                self.devices.push(device);
            }
            Err(error) => {
                warn!("a client cannot read the card: {error}");
                device.done();
            }
        }
    }
}

fn open_reader_with<S: AsFd>(
    path: &Path,
    session_active: bool,
    open_file: impl FnOnce(&Path) -> std::io::Result<OwnedFd>,
    open_seat: impl FnOnce(&Path) -> std::io::Result<S>,
) -> std::io::Result<OpenedReader<S>> {
    let opened = match open_file(path) {
        Ok(fd) => OpenedReader::File(fd),
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied && session_active => {
            OpenedReader::Seat(open_seat(path)?)
        }
        Err(error) => return Err(error),
    };
    // Opened while nobody is master, it would be.
    let _ = Reader(opened.as_fd()).release_master_lock();
    Ok(opened)
}

fn open_reader<S: AsFd>(
    path: &Path,
    session_active: bool,
    open_seat: impl FnOnce(&Path) -> std::io::Result<S>,
) -> std::io::Result<OpenedReader<S>> {
    open_reader_with(
        path,
        session_active,
        |p| File::options().read(true).open(p).map(OwnedFd::from),
        open_seat,
    )
}

enum OpenedReader<S> {
    File(OwnedFd),
    Seat(S),
}

impl<S: AsFd> AsFd for OpenedReader<S> {
    fn as_fd(&self) -> BorrowedFd<'_> {
        match self {
            Self::File(fd) => fd.as_fd(),
            Self::Seat(fd) => fd.as_fd(),
        }
    }
}

fn end(card: &Card, given: &Given) {
    // A client that closed its descriptor ended the lease itself.
    if let Err(error) = card.revoke_lease(given.lessee)
        && error.raw_os_error() != Some(libc::ENOENT)
    {
        warn!("a lease of {:?} stays: {error}", given.connectors);
    }
    if let Ok(lease) = given.lease.upgrade() {
        lease.finished();
    }
}

fn tell(display: &DisplayHandle, device: &WpDrmLeaseDeviceV1, offer: &mut Offer) {
    let Some(client) = device.client() else {
        return;
    };
    let Ok(object) = client.create_resource::<WpDrmLeaseConnectorV1, _, State>(
        display,
        device.version(),
        ConnectorData(offer.connector),
    ) else {
        return;
    };
    device.connector(&object);
    object.name(offer.name.clone());
    object.description(offer.description.clone());
    object.connector_id(u32::from(offer.connector));
    object.done();
    offer.objects.push(object);
}

struct Reader<'a>(BorrowedFd<'a>);

impl AsFd for Reader<'_> {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.0
    }
}

impl meridian_kms::drm::Device for Reader<'_> {}

impl super::Tty {
    fn lend(&mut self, connectors: &[connector::Handle], lease: &WpDrmLeaseV1) {
        let lent = self.lent_objects(connectors).and_then(|(crtcs, planes)| {
            let objects: Vec<RawResourceHandle> = connectors
                .iter()
                .map(|&handle| handle.into())
                .chain(crtcs.iter().map(|&handle| handle.into()))
                .chain(planes.iter().map(|&handle| handle.into()))
                .collect();
            match self
                .device
                .card()
                .create_lease(&objects, libc::O_CLOEXEC.cast_unsigned())
            {
                Ok((lessee, fd)) => Some((lessee, fd, crtcs, planes)),
                Err(error) => {
                    warn!("{connectors:?} cannot be lent: {error}");
                    None
                }
            }
        });
        let Some((lessee, fd, crtcs, planes)) = lent else {
            lease.finished();
            return;
        };
        info!("{connectors:?} lent to a client");
        lease.lease_fd(fd.as_fd());
        self.leases.given.push(Given {
            lessee,
            connectors: connectors.to_vec(),
            crtcs,
            planes,
            lease: lease.downgrade(),
        });
        let lendable: Vec<Lendable> = self
            .leases
            .offers
            .iter()
            .filter(|offer| !connectors.contains(&offer.connector))
            .map(|offer| Lendable {
                connector: offer.connector,
                name: offer.name.clone(),
                description: offer.description.clone(),
            })
            .collect();
        self.leases.offer(&lendable);
    }

    fn lent_objects(
        &self,
        connectors: &[connector::Handle],
    ) -> Option<(Vec<crtc::Handle>, Vec<plane::Handle>)> {
        let objects = self
            .device
            .objects()
            .inspect_err(|error| warn!("cannot list the displays to lend: {error}"))
            .ok()?;
        let mut free = self.free_crtcs(&objects);
        let (mut crtcs, mut planes) = (Vec::new(), Vec::new());
        for handle in connectors {
            if !self
                .leases
                .offers
                .iter()
                .any(|offer| offer.connector == *handle)
            {
                return None;
            }
            let connector = objects
                .connectors
                .iter()
                .find(|connector| connector.handle == *handle)?;
            let at = free
                .iter()
                .position(|(crtc, _)| connector.possible_crtcs & crtc.bit() != 0)?;
            let (crtc, plane) = free.remove(at);
            free.retain(|(_, other)| *other != plane);
            crtcs.push(crtc.handle);
            planes.push(plane);
        }
        Some((crtcs, planes))
    }
}

#[derive(Debug)]
struct DeviceGlobal;

impl Binds<WpDrmLeaseDeviceV1> for DeviceGlobal {
    fn bind(
        &self,
        state: &mut State,
        _display: &DisplayHandle,
        _client: &Client,
        resource: New<WpDrmLeaseDeviceV1>,
        data_init: &mut DataInit<'_, State>,
    ) {
        let device = data_init.init(resource, DeviceData);
        let Some(tty) = state.tty() else {
            device.done();
            return;
        };
        let reader = tty.leases.reader(&tty.session);
        tty.leases.bind_device(device, reader);
    }

    fn can_view(&self, client: &Client) -> bool {
        unsandboxed(client)
    }
}

#[derive(Debug)]
struct DeviceData;

impl Requests<WpDrmLeaseDeviceV1> for DeviceData {
    fn request(
        &self,
        state: &mut State,
        _client: &Client,
        resource: &WpDrmLeaseDeviceV1,
        request: wp_drm_lease_device_v1::Request,
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, State>,
    ) {
        match request {
            wp_drm_lease_device_v1::Request::CreateLeaseRequest { id } => {
                data_init.init(id, RequestData::default());
            }
            wp_drm_lease_device_v1::Request::Release => {
                if let Some(tty) = state.tty() {
                    tty.leases.devices.retain(|device| device != resource);
                }
                resource.released();
            }
            _ => {}
        }
    }

    fn destroyed(&self, state: &mut State, _client: ClientId, resource: &WpDrmLeaseDeviceV1) {
        if let Some(tty) = state.tty() {
            tty.leases.devices.retain(|device| device != resource);
        }
    }
}

#[derive(Debug)]
struct ConnectorData(connector::Handle);

impl Requests<WpDrmLeaseConnectorV1> for ConnectorData {
    fn request(
        &self,
        _state: &mut State,
        _client: &Client,
        _resource: &WpDrmLeaseConnectorV1,
        _request: wp_drm_lease_connector_v1::Request,
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, State>,
    ) {
    }

    fn destroyed(&self, state: &mut State, _client: ClientId, resource: &WpDrmLeaseConnectorV1) {
        if let Some(tty) = state.tty() {
            for offer in &mut tty.leases.offers {
                offer.objects.retain(|object| object != resource);
            }
        }
    }
}

#[derive(Debug, Default)]
struct RequestData(Mutex<Vec<connector::Handle>>);

impl Requests<WpDrmLeaseRequestV1> for RequestData {
    fn request(
        &self,
        state: &mut State,
        _client: &Client,
        resource: &WpDrmLeaseRequestV1,
        request: wp_drm_lease_request_v1::Request,
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, State>,
    ) {
        let mut asked = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match request {
            wp_drm_lease_request_v1::Request::RequestConnector { connector } => {
                let Some(ConnectorData(handle)) = connector.data::<ConnectorData>() else {
                    return;
                };
                if asked.contains(handle) {
                    resource.post_error(
                        wp_drm_lease_request_v1::Error::DuplicateConnector,
                        "the connector was asked for already",
                    );
                    return;
                }
                asked.push(*handle);
            }
            wp_drm_lease_request_v1::Request::Submit { id } => {
                if asked.is_empty() {
                    resource.post_error(
                        wp_drm_lease_request_v1::Error::EmptyLease,
                        "a lease of no connector",
                    );
                    return;
                }
                let lease = data_init.init(id, LeaseData);
                match state.tty() {
                    Some(tty) => tty.lend(&asked, &lease),
                    None => lease.finished(),
                }
            }
            _ => {}
        }
    }
}

#[derive(Debug)]
struct LeaseData;

impl Requests<WpDrmLeaseV1> for LeaseData {
    fn request(
        &self,
        _state: &mut State,
        _client: &Client,
        _resource: &WpDrmLeaseV1,
        _request: wp_drm_lease_v1::Request,
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, State>,
    ) {
    }

    fn destroyed(&self, state: &mut State, _client: ClientId, resource: &WpDrmLeaseV1) {
        let Some(tty) = state.tty() else {
            return;
        };
        let card = std::sync::Arc::clone(tty.device.card());
        tty.leases.given_back(&card, resource);
        state.tty_scan();
    }
}

#[cfg(test)]
mod tests {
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
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000))
                .expect("chmod 0");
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
            let (globals, mut queue) =
                registry_queue_init::<ClientEvents>(&conn).expect("registry");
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
}
