//! Root helper for external display brightness over DDC/CI.
//!
//! Only accepts requests from unsandboxed processes of the active seat user,
//! resolves connectors strictly under `/sys/class/drm`, binds I²C address 0x37
//! only, and executes only VCP 0x10 (luminance) get/set operations.

mod ddc;

use std::{
    collections::HashMap,
    fs, io,
    os::{fd::AsFd, unix::net::UnixStream},
    path::{Path, PathBuf},
    process::ExitCode,
    sync::{Arc, Mutex, PoisonError},
    thread,
    time::Duration,
};

use meridian_daemon::ddc_protocol::{self, Request, Response};
use rustix::{
    event::{PollFd, PollFlags, Timespec, poll},
    net::sockopt,
};

/// Exits after this much inactivity when socket-activated by systemd.
const IDLE_EXIT: Duration = Duration::from_mins(10);
/// Caps cached connector entries to bound memory if many connectors are queried.
const MAX_CACHED_CONNECTORS: usize = 32;
const MAX_CONCURRENT_PEERS: usize = 16;

#[derive(Default)]
struct PeerSlots {
    active: Mutex<usize>,
}

struct PeerGuard {
    slots: Arc<PeerSlots>,
}

impl PeerSlots {
    fn try_acquire(slots: &Arc<Self>) -> Option<PeerGuard> {
        let mut active = slots.active.lock().unwrap_or_else(PoisonError::into_inner);
        if *active >= MAX_CONCURRENT_PEERS {
            return None;
        }
        *active += 1;
        Some(PeerGuard {
            slots: Arc::clone(slots),
        })
    }

    fn is_idle(&self) -> bool {
        *self.active.lock().unwrap_or_else(PoisonError::into_inner) == 0
    }
}

impl Drop for PeerGuard {
    fn drop(&mut self) {
        let mut active = self
            .slots
            .active
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        *active = active.saturating_sub(1);
    }
}

trait BusBackend: Send + Sync {
    type Device: ddc::Channel + Send;

    fn find_connector(&self, connector: &str) -> Option<(PathBuf, Vec<PathBuf>)>;
    fn is_connected(&self, status_path: &Path) -> bool;
    fn open_devices(&self, paths: &[PathBuf]) -> io::Result<Vec<Self::Device>>;
}

struct SysfsBackend {
    drm: PathBuf,
    dev: PathBuf,
}

impl SysfsBackend {
    fn system() -> Self {
        Self {
            drm: PathBuf::from("/sys/class/drm"),
            dev: PathBuf::from("/dev"),
        }
    }
}

fn status_is_connected(status_path: &Path) -> bool {
    fs::read_to_string(status_path).is_ok_and(|status| status.trim() == "connected")
}

fn connector_status_path(drm: &Path, connector: &str) -> Option<PathBuf> {
    let entries = fs::read_dir(drm).ok()?;
    for entry in entries.filter_map(Result::ok) {
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        let Some((_, found)) = name.split_once('-') else {
            continue;
        };
        if found != connector {
            continue;
        }
        let status = entry.path().join("status");
        if status_is_connected(&status) {
            return Some(status);
        }
    }
    None
}

impl BusBackend for SysfsBackend {
    type Device = ddc::Device;

    fn find_connector(&self, connector: &str) -> Option<(PathBuf, Vec<PathBuf>)> {
        let found = ddc::find(&self.drm, &self.dev)
            .into_iter()
            .find(|display| display.connector == connector)?;
        let status = connector_status_path(&self.drm, connector)?;
        Some((status, found.devices))
    }

    fn is_connected(&self, status_path: &Path) -> bool {
        status_is_connected(status_path)
    }

    fn open_devices(&self, paths: &[PathBuf]) -> io::Result<Vec<Self::Device>> {
        ddc::open_devices(paths).map(|opened| opened.into_iter().map(|(_, dev)| dev).collect())
    }
}

struct CachedDevice<C> {
    status_path: PathBuf,
    known_devices: Vec<PathBuf>,
    device: C,
}

type ConnectorTarget = (PathBuf, Vec<PathBuf>);
type Slot<C> = Arc<Mutex<Option<CachedDevice<C>>>>;

struct ConnectorCache<B: BusBackend> {
    backend: B,
    slots: Mutex<HashMap<String, Slot<B::Device>>>,
}

impl<B: BusBackend> ConnectorCache<B> {
    fn new(backend: B) -> Self {
        Self {
            backend,
            slots: Mutex::new(HashMap::new()),
        }
    }

    fn dispatch(&self, request: &Request) -> Response {
        let connector = match request {
            Request::Get { connector } | Request::Set { connector, .. } => connector,
        };
        if !ddc_protocol::valid_connector(connector) {
            return Response::err(&io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid connector name",
            ));
        }
        let (slot, initial) = match self.slot_for(connector) {
            Ok(found) => found,
            Err(error) => return Response::err(&error),
        };
        self.run_on_slot(&slot, connector, initial, request)
    }

    fn slot_for(&self, connector: &str) -> io::Result<(Slot<B::Device>, Option<ConnectorTarget>)> {
        {
            let slots = self.slots.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(slot) = slots.get(connector) {
                return Ok((Arc::clone(slot), None));
            }
        }
        let Some(target) = self.backend.find_connector(connector) else {
            return Err(no_display(connector));
        };
        let mut slots = self.slots.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(slot) = slots.get(connector) {
            return Ok((Arc::clone(slot), Some(target)));
        }
        if slots.len() >= MAX_CACHED_CONNECTORS {
            self.evict_stale(&mut slots);
        }
        if slots.len() >= MAX_CACHED_CONNECTORS {
            return Err(io::Error::other("too many cached connectors"));
        }
        let slot = Arc::new(Mutex::new(None));
        slots.insert(connector.to_owned(), Arc::clone(&slot));
        Ok((slot, Some(target)))
    }

    fn evict_stale(&self, slots: &mut HashMap<String, Slot<B::Device>>) {
        slots.retain(|_, slot| {
            let Ok(guard) = slot.try_lock() else {
                return true;
            };
            guard
                .as_ref()
                .is_some_and(|cached| self.backend.is_connected(&cached.status_path))
        });
    }

    fn run_on_slot(
        &self,
        slot: &Mutex<Option<CachedDevice<B::Device>>>,
        connector: &str,
        initial: Option<ConnectorTarget>,
        request: &Request,
    ) -> Response {
        let mut guard = slot.lock().unwrap_or_else(PoisonError::into_inner);
        let mut previous_devices = None;
        if let Some(cached) = guard.as_mut() {
            if self.backend.is_connected(&cached.status_path) {
                match run_cached(&mut cached.device, request) {
                    Ok(response) => return response,
                    Err(error) if error.kind() == io::ErrorKind::Unsupported => {
                        return Response::err(&error);
                    }
                    Err(error) => {
                        previous_devices = Some((cached.known_devices.clone(), error));
                        *guard = None;
                    }
                }
            } else {
                *guard = None;
            }
        }
        match self.discover(connector, initial, previous_devices, request) {
            Ok((cached, response)) => {
                *guard = Some(cached);
                response
            }
            Err(error) => Response::err(&error),
        }
    }

    fn discover(
        &self,
        connector: &str,
        initial: Option<ConnectorTarget>,
        previous: Option<(Vec<PathBuf>, io::Error)>,
        request: &Request,
    ) -> io::Result<(CachedDevice<B::Device>, Response)> {
        let Some((status_path, devices)) =
            initial.or_else(|| self.backend.find_connector(connector))
        else {
            return Err(no_display(connector));
        };
        // Same bus list already failed all retries on its working bus; do not
        // re-probe dead sibling buses for a display that is simply unresponsive.
        if let Some((known_devices, error)) = previous
            && devices == known_devices
        {
            return Err(error);
        }
        let opened = self.backend.open_devices(&devices)?;
        let (device, response) = ddc::try_channels(opened, |channel| run_once(channel, request))?;
        Ok((
            CachedDevice {
                status_path,
                known_devices: devices,
                device,
            },
            response,
        ))
    }
}

fn no_display(connector: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::NotFound,
        format!("no external display {connector}"),
    )
}

fn run_cached(device: &mut impl ddc::Channel, request: &Request) -> io::Result<Response> {
    match request {
        Request::Get { .. } => ddc::brightness(device).map(|(c, m)| Response::value(c, m)),
        Request::Set { value, .. } => {
            ddc::set_brightness(device, *value).map(|()| Response::done())
        }
    }
}

fn run_once(device: &mut impl ddc::Channel, request: &Request) -> io::Result<Response> {
    match request {
        Request::Get { .. } => ddc::brightness_once(device).map(|(c, m)| Response::value(c, m)),
        Request::Set { value, .. } => {
            ddc::set_brightness_once(device, *value).map(|()| Response::done())
        }
    }
}

fn main() -> ExitCode {
    meridian_log::init();
    let (listener, activated) =
        match meridian_desktop::system::listen_unix(&ddc_protocol::socket_path(), 0o666) {
            Ok(pair) => pair,
            Err(error) => {
                tracing::error!("cannot listen on DDC helper socket: {error}");
                return ExitCode::FAILURE;
            }
        };
    let cache = Arc::new(ConnectorCache::new(SysfsBackend::system()));
    let peers = Arc::new(PeerSlots::default());
    loop {
        if activated {
            let mut fds = [PollFd::new(&listener, PollFlags::IN)];
            let timeout = Timespec {
                tv_sec: IDLE_EXIT.as_secs().cast_signed(),
                tv_nsec: 0,
            };
            match poll(&mut fds, Some(&timeout)) {
                Ok(0) if peers.is_idle() => return ExitCode::SUCCESS,
                Ok(0) | Err(rustix::io::Errno::INTR) => continue,
                Ok(_) => {}
                Err(error) => {
                    tracing::warn!("DDC helper poll failed: {error}");
                    return ExitCode::FAILURE;
                }
            }
        }
        match listener.accept() {
            Ok((stream, _)) => {
                accept_peer(
                    stream,
                    &peers,
                    &cache,
                    meridian_desktop::access::allow_seat_peer,
                );
            }
            Err(error) => tracing::warn!("DDC helper accept failed: {error}"),
        }
    }
}

fn accept_peer<B: BusBackend + 'static>(
    mut stream: UnixStream,
    peers: &Arc<PeerSlots>,
    cache: &Arc<ConnectorCache<B>>,
    allow_peer: fn(u32, u32) -> bool,
) -> bool {
    let allowed = sockopt::socket_peercred(stream.as_fd()).is_ok_and(|cred| {
        let pid = cred.pid.as_raw_nonzero().get().cast_unsigned();
        let uid = cred.uid.as_raw();
        allow_peer(pid, uid)
    });
    if !allowed {
        let _ = stream.set_nonblocking(true);
        let error = io::Error::new(
            io::ErrorKind::PermissionDenied,
            "caller is not an unsandboxed active seat session",
        );
        let _ = ddc_protocol::write_line(&mut stream, &Response::err(&error));
        return false;
    }
    let Some(guard) = PeerSlots::try_acquire(peers) else {
        let _ = stream.set_nonblocking(true);
        let busy = io::Error::new(
            io::ErrorKind::WouldBlock,
            "too many concurrent DDC requests",
        );
        let _ = ddc_protocol::write_line(&mut stream, &Response::err(&busy));
        return false;
    };
    let cache = Arc::clone(cache);
    let spawned = thread::Builder::new()
        .name("ddc-peer".to_owned())
        .spawn(move || {
            let _guard = guard;
            handle_peer(&mut stream, &cache);
        });
    if let Err(error) = spawned {
        tracing::warn!("DDC helper could not spawn peer thread: {error}");
        return false;
    }
    true
}

fn handle_peer<B: BusBackend>(stream: &mut UnixStream, cache: &ConnectorCache<B>) {
    if let Err(error) = stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .and_then(|()| stream.set_write_timeout(Some(Duration::from_secs(5))))
    {
        tracing::warn!("DDC helper could not set socket timeouts: {error}");
        return;
    }
    let response = match ddc_protocol::read_bounded_line(stream).and_then(|line| {
        serde_json::from_str::<Request>(&line)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, error))
    }) {
        Ok(request) => cache.dispatch(&request),
        Err(error) => Response::err(&error),
    };
    let _ = ddc_protocol::write_line(stream, &response);
}

#[cfg(test)]
mod ddc_helper_tests;
