//! Tailscale as `tailscaled` tells it on its local socket: whether it is up,
//! the tailnet, the exit node in use and those offered; and its two
//! switches, up or down and the exit node, which only its operator may
//! turn.

use std::{
    collections::HashMap,
    ffi::OsStr,
    io,
    os::{
        fd::OwnedFd,
        unix::{ffi::OsStrExt, net::UnixStream},
    },
    path::{Path, PathBuf},
    sync::OnceLock,
    time::Duration,
};

use async_io::Async;
use futures_util::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, io::BufReader};
use rustix::fs::inotify;
use serde::Deserialize;

const HOST: &str = "local-tailscaled.sock";

fn socket() -> PathBuf {
    std::env::var_os("MERIDIAN_TAILSCALE_SOCKET").map_or_else(
        || PathBuf::from("/run/tailscale/tailscaled.sock"),
        PathBuf::from,
    )
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("tailscaled cannot be reached: {0}")]
    Unreachable(#[from] io::Error),
    #[error("tailscaled answered {status}: {body}")]
    Refused { status: u16, body: String },
    #[error("tailscaled answered what is not JSON: {0}")]
    Unreadable(#[from] serde_json::Error),
}

/// Tailscale as it is now.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tailnet {
    pub state: State,
    /// The tailnet's name, while logged in.
    pub tailnet: String,
    /// This machine's name on the tailnet.
    pub name: String,
    pub addresses: Vec<String>,
    /// The machines offering to be an exit node, by name.
    pub exit_nodes: Vec<Peer>,
    /// The id of the exit node the traffic leaves through.
    pub exit_node: Option<String>,
    pub peers_online: usize,
    /// Whether this user may switch it: its operator, or root.
    pub operator: bool,
}

impl Tailnet {
    pub fn running(&self) -> bool {
        self.state == State::Running
    }

    /// Whether the traffic leaves through an exit node.
    pub fn exiting(&self) -> bool {
        self.running() && self.exit_node.is_some()
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum State {
    Running,
    Starting,
    #[default]
    Stopped,
    /// Logged out, or never logged in.
    NeedsLogin,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Peer {
    pub id: String,
    pub name: String,
    pub online: bool,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "PascalCase", default)]
struct Status {
    backend_state: String,
    #[serde(rename = "Self")]
    this: Option<PeerStatus>,
    current_tailnet: Option<CurrentTailnet>,
    #[serde(deserialize_with = "null_as_empty")]
    peer: HashMap<String, PeerStatus>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "PascalCase", default)]
struct CurrentTailnet {
    name: String,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "PascalCase", default)]
struct PeerStatus {
    #[serde(rename = "ID")]
    id: String,
    host_name: String,
    #[serde(rename = "DNSName")]
    dns_name: String,
    #[serde(rename = "TailscaleIPs", deserialize_with = "null_as_empty")]
    tailscale_ips: Vec<String>,
    online: bool,
    exit_node: bool,
    exit_node_option: bool,
}

impl PeerStatus {
    fn name(&self) -> String {
        self.dns_name
            .split('.')
            .next()
            .filter(|name| !name.is_empty())
            .unwrap_or(&self.host_name)
            .to_owned()
    }
}

fn null_as_empty<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de> + Default,
{
    Ok(Option::deserialize(deserializer)?.unwrap_or_default())
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "PascalCase", default)]
struct Prefs {
    operator_user: String,
}

fn tailnet(status: Status, prefs: &Prefs, user: &str, root: bool) -> Tailnet {
    let state = match status.backend_state.as_str() {
        "Running" => State::Running,
        "Starting" => State::Starting,
        "NeedsLogin" | "NeedsMachineAuth" | "NoState" => State::NeedsLogin,
        _ => State::Stopped,
    };
    let mut exit_nodes: Vec<Peer> = status
        .peer
        .values()
        .filter(|peer| peer.exit_node_option || peer.exit_node)
        .map(|peer| Peer {
            id: peer.id.clone(),
            name: peer.name(),
            online: peer.online,
        })
        .collect();
    exit_nodes.sort_by_cached_key(|peer| peer.name.to_lowercase());
    let this = status.this.unwrap_or_default();
    Tailnet {
        state,
        tailnet: status.current_tailnet.unwrap_or_default().name,
        name: this.name(),
        addresses: this.tailscale_ips,
        exit_node: status
            .peer
            .values()
            .find(|peer| peer.exit_node)
            .map(|peer| peer.id.clone()),
        exit_nodes,
        peers_online: status.peer.values().filter(|peer| peer.online).count(),
        operator: root || (!prefs.operator_user.is_empty() && prefs.operator_user == user),
    }
}

/// Tailscale as it is now, or `None` without `tailscaled`.
pub async fn read() -> Option<Tailnet> {
    let status = request("GET", "/localapi/v0/status", None).await;
    let status = match status.and_then(|body| Ok(serde_json::from_slice(&body)?)) {
        Ok(status) => status,
        Err(Error::Unreachable(_)) => return None,
        Err(error) => {
            tracing::warn!("{error}");
            return None;
        }
    };
    let prefs = request("GET", "/localapi/v0/prefs", None)
        .await
        .and_then(|body| Ok(serde_json::from_slice(&body)?))
        .unwrap_or_default();
    let user = cached_user_name().await.unwrap_or_default();
    Some(tailnet(
        status,
        &prefs,
        user,
        rustix::process::getuid().is_root(),
    ))
}

/// Brings Tailscale up or down.
///
/// # Errors
/// When `tailscaled` cannot be reached, or refuses a user not its operator.
pub async fn set_running(on: bool) -> Result<(), Error> {
    edit(&serde_json::json!({ "WantRunning": on, "WantRunningSet": true })).await
}

/// Sends the traffic out through the exit node `id`, or through none.
///
/// # Errors
/// As [`set_running`].
pub async fn use_exit_node(id: Option<&str>) -> Result<(), Error> {
    edit(&serde_json::json!({
        "ExitNodeID": id.unwrap_or_default(),
        "ExitNodeIDSet": true,
        "ExitNodeIP": "",
        "ExitNodeIPSet": true,
    }))
    .await
}

async fn edit(prefs: &serde_json::Value) -> Result<(), Error> {
    request("PATCH", "/localapi/v0/prefs", Some(&prefs.to_string()))
        .await
        .map(drop)
}

async fn connect() -> io::Result<Async<UnixStream>> {
    Async::<UnixStream>::connect(socket()).await
}

static USER_NAME: OnceLock<Option<String>> = OnceLock::new();

async fn cached_user_name() -> Option<&'static str> {
    if let Some(cached) = USER_NAME.get() {
        return cached.as_deref();
    }
    let uid = rustix::process::getuid().as_raw();
    let Ok((reader, writer)) = UnixStream::pair() else {
        return None;
    };
    if reader.set_nonblocking(true).is_err() {
        return None;
    }
    let Ok(ready) = Async::new(reader) else {
        return None;
    };
    let spawned = std::thread::Builder::new()
        .name("tailscale-user".to_owned())
        .spawn(move || {
            let login = meridian_desktop::system::account_of(uid).map(|account| account.login);
            let _ = USER_NAME.set(login);
            drop(writer);
        });
    if spawned.is_err() {
        return None;
    }
    let _ = ready.readable().await;
    USER_NAME.get().and_then(|cached| cached.as_deref())
}

/// The head of a request to `path`. HTTP/1.0, so that the body comes
/// unchunked and ends with the connection.
fn head(method: &str, path: &str, length: usize) -> String {
    format!("{method} {path} HTTP/1.0\r\nHost: {HOST}\r\nContent-Length: {length}\r\n\r\n")
}

// Bounds local tailscaled HTTP round-trips so a hung daemon cannot stall callers.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
// Caps localapi HTTP response buffering so a corrupt stream cannot exhaust memory.
const MAX_RESPONSE_BYTES: usize = 4 * 1024 * 1024;
// Caps a single watch-ipn-bus header or notice line to bound heap growth.
const MAX_NOTICE_LINE_BYTES: usize = 1024 * 1024;

async fn request(method: &str, path: &str, body: Option<&str>) -> Result<Vec<u8>, Error> {
    let exchange = async {
        let mut connection = connect().await?;
        let body = body.unwrap_or_default();
        let request = head(method, path, body.len()) + body;
        connection.write_all(request.as_bytes()).await?;
        let mut answer = Vec::new();
        let mut limited = connection.take((MAX_RESPONSE_BYTES + 1) as u64);
        limited.read_to_end(&mut answer).await?;
        if answer.len() > MAX_RESPONSE_BYTES {
            return Err(Error::Unreachable(io::Error::new(
                io::ErrorKind::InvalidData,
                "tailscaled response exceeded size limit",
            )));
        }
        let (status, body) = split(&answer);
        if (200..300).contains(&status) {
            Ok(body.to_vec())
        } else {
            Err(Error::Refused {
                status,
                body: String::from_utf8_lossy(body).trim().to_owned(),
            })
        }
    };
    futures_util::pin_mut!(exchange);
    let timeout = async_io::Timer::after(REQUEST_TIMEOUT);
    futures_util::pin_mut!(timeout);
    match futures_util::future::select(exchange, timeout).await {
        futures_util::future::Either::Left((result, _)) => result,
        futures_util::future::Either::Right(_) => Err(Error::Unreachable(io::Error::new(
            io::ErrorKind::TimedOut,
            "tailscaled request timed out",
        ))),
    }
}

fn split(answer: &[u8]) -> (u16, &[u8]) {
    let end = answer
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .map_or(answer.len(), |at| at + 4);
    let status = std::str::from_utf8(&answer[..end])
        .ok()
        .and_then(|head| head.split_whitespace().nth(1))
        .and_then(|status| status.parse().ok())
        .unwrap_or(0);
    (status, &answer[end..])
}

/// Each time Tailscale may have changed: as `tailscaled` comes and goes,
/// and whatever it says changed while it runs.
pub struct Changes {
    socket: PathBuf,
    made: Option<SocketWatch>,
    stage: Stage,
    retry_delay: Duration,
}

const WATCH_MASK: inotify::WatchFlags = inotify::WatchFlags::CREATE
    .union(inotify::WatchFlags::MOVED_TO)
    .union(inotify::WatchFlags::ATTRIB)
    .union(inotify::WatchFlags::DELETE_SELF)
    .union(inotify::WatchFlags::MOVE_SELF);
// Exponential backoff for reconnecting when tailscaled's socket path already
// exists (for example after a transient stream close or bind-before-listen race).
const RETRY_BASE: Duration = Duration::from_millis(100);
const RETRY_MAX: Duration = Duration::from_secs(5);

struct SocketWatch {
    fd: Async<OwnedFd>,
    wd: Option<i32>,
    watched: Option<PathBuf>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum HeaderStage {
    Status,
    Headers,
    Body,
}

enum Stage {
    Tell,
    Listen,
    Notices {
        reader: BufReader<Async<UnixStream>>,
        header: HeaderStage,
    },
    Gone,
}

/// Follows `tailscaled`, for as long as what this returns is kept.
pub fn follow() -> Changes {
    follow_at(socket())
}

fn follow_at(socket: PathBuf) -> Changes {
    let made = SocketWatch::new(&socket)
        .inspect_err(|error| tracing::debug!("tailscaled's socket is not followed: {error}"))
        .ok();
    Changes {
        socket,
        made,
        stage: Stage::Tell,
        retry_delay: RETRY_BASE,
    }
}

fn socket_folder(socket: &Path) -> &Path {
    match socket.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ if socket.is_absolute() => Path::new("/"),
        _ => Path::new("."),
    }
}

fn watch_target(folder: &Path) -> &Path {
    folder
        .ancestors()
        .find(|above| !above.as_os_str().is_empty() && above.is_dir())
        .unwrap_or_else(|| {
            if folder.is_absolute() {
                Path::new("/")
            } else {
                Path::new(".")
            }
        })
}

impl SocketWatch {
    fn new(socket: &Path) -> io::Result<Self> {
        let fd = inotify::init(inotify::CreateFlags::CLOEXEC | inotify::CreateFlags::NONBLOCK)?;
        let mut watch = Self {
            fd: Async::new(fd)?,
            wd: None,
            watched: None,
        };
        watch.arm(socket, true, true);
        Ok(watch)
    }

    fn remove_watch(&self, wd: i32) {
        if let Err(error) = inotify::remove_watch(self.fd.get_ref(), wd)
            && error != rustix::io::Errno::INVAL
        {
            tracing::debug!("removing old tailscale watch failed: {error}");
        }
    }

    fn arm(&mut self, socket: &Path, force: bool, old_ignored: bool) -> bool {
        let folder = socket_folder(socket);
        let desired = watch_target(folder);
        if !force && self.watched.as_deref() == Some(desired) && self.wd.is_some() {
            return false;
        }
        let old_wd = self.wd.take();
        self.watched = None;
        let mut attached_folder = false;
        for above in folder.ancestors() {
            let candidate = if above.as_os_str().is_empty() {
                Path::new(".")
            } else {
                above
            };
            match inotify::add_watch(self.fd.get_ref(), candidate, WATCH_MASK) {
                Ok(wd) => {
                    self.wd = Some(wd);
                    self.watched = Some(candidate.to_owned());
                    attached_folder = candidate == folder;
                    break;
                }
                Err(rustix::io::Errno::NOENT | rustix::io::Errno::NOTDIR) => {}
                Err(error) => {
                    tracing::debug!(
                        "tailscaled's folder {} is not watched: {error}",
                        candidate.display()
                    );
                    break;
                }
            }
        }
        if let Some(old) = old_wd
            && !old_ignored
            && self.wd != Some(old)
        {
            self.remove_watch(old);
        }
        attached_folder
    }

    fn poll_socket(&mut self, socket: &Path) -> bool {
        let folder = socket_folder(socket);
        let watching_folder = self.watched.as_deref() == Some(folder);
        let name = socket.file_name();
        let mut room = [std::mem::MaybeUninit::uninit(); 4096];
        let mut events = inotify::Reader::new(self.fd.get_ref(), &mut room);
        let mut seen_socket = false;
        let mut watch_lost = false;
        let mut old_ignored = false;
        let mut overflowed = false;
        loop {
            let event = match events.next() {
                Ok(event) => event,
                Err(rustix::io::Errno::INTR) => continue,
                Err(_) => break,
            };
            let flags = event.events();
            if flags.contains(inotify::ReadFlags::IGNORED) && Some(event.wd()) == self.wd {
                watch_lost = true;
                old_ignored = true;
            }
            if flags.intersects(inotify::ReadFlags::DELETE_SELF | inotify::ReadFlags::MOVE_SELF) {
                watch_lost = true;
            }
            if flags.contains(inotify::ReadFlags::QUEUE_OVERFLOW) {
                overflowed = true;
            }
            if watching_folder
                && event
                    .file_name()
                    .is_some_and(|made| Some(OsStr::from_bytes(made.to_bytes())) == name)
            {
                seen_socket = true;
            }
        }
        let rearmed_folder = self.arm(socket, watch_lost || overflowed, old_ignored);
        seen_socket || overflowed || (rearmed_folder && socket.symlink_metadata().is_ok())
    }
}

impl Changes {
    /// Waits for the next time Tailscale may have changed; none once that
    /// can no longer be told.
    pub async fn next(&mut self) -> Option<()> {
        loop {
            match &mut self.stage {
                Stage::Tell => {
                    self.stage = Stage::Listen;
                    return Some(());
                }
                Stage::Listen => {
                    // What was made before is behind this connection.
                    if let Some(watch) = &mut self.made {
                        watch.poll_socket(&self.socket);
                    }
                    self.stage = match listen(&self.socket, REQUEST_TIMEOUT).await {
                        Ok(reader) => {
                            self.retry_delay = RETRY_BASE;
                            Stage::Notices {
                                reader,
                                header: HeaderStage::Status,
                            }
                        }
                        Err(_) => Stage::Gone,
                    };
                }
                // Once the head is in, notices come of every change, but none
                // of one made while it connected, so its end is told too.
                Stage::Notices { reader, header } => {
                    let Ok(Some(line)) = read_bounded_line(reader, MAX_NOTICE_LINE_BYTES).await
                    else {
                        self.stage = Stage::Gone;
                        return Some(());
                    };
                    match *header {
                        HeaderStage::Status => {
                            let status = line
                                .split_whitespace()
                                .nth(1)
                                .and_then(|code| code.parse::<u16>().ok())
                                .unwrap_or(0);
                            if !(200..300).contains(&status) {
                                self.stage = Stage::Gone;
                                return Some(());
                            }
                            *header = HeaderStage::Headers;
                        }
                        HeaderStage::Headers => {
                            if line.trim_end().is_empty() {
                                *header = HeaderStage::Body;
                                return Some(());
                            }
                        }
                        HeaderStage::Body => return Some(()),
                    }
                }
                Stage::Gone => {
                    let made = self.made.as_ref().filter(|watch| watch.wd.is_some())?;
                    if self.socket.symlink_metadata().is_ok() {
                        let outcome = {
                            let readable = std::pin::pin!(made.fd.readable());
                            let retry = async_io::Timer::after(self.retry_delay);
                            match futures_util::future::select(readable, retry).await {
                                futures_util::future::Either::Left((ready, _)) => Some(ready),
                                futures_util::future::Either::Right(_) => None,
                            }
                        };
                        match outcome {
                            Some(Err(_)) => {
                                self.made = None;
                                return None;
                            }
                            Some(Ok(())) => {
                                if self
                                    .made
                                    .as_mut()
                                    .is_some_and(|watch| watch.poll_socket(&self.socket))
                                {
                                    self.retry_delay = RETRY_BASE;
                                    self.stage = Stage::Tell;
                                }
                            }
                            None => {
                                self.retry_delay = (self.retry_delay * 2).min(RETRY_MAX);
                                self.stage = Stage::Listen;
                            }
                        }
                    } else {
                        self.retry_delay = RETRY_BASE;
                        if made.fd.readable().await.is_err() {
                            self.made = None;
                            return None;
                        }
                        if self
                            .made
                            .as_mut()
                            .is_some_and(|watch| watch.poll_socket(&self.socket))
                        {
                            self.stage = Stage::Tell;
                        }
                    }
                }
            }
        }
    }
}

async fn listen(socket: &Path, timeout: Duration) -> io::Result<BufReader<Async<UnixStream>>> {
    let setup = async {
        let mut connection = Async::<UnixStream>::connect(socket).await?;
        let request = head("GET", "/localapi/v0/watch-ipn-bus?mask=0", 0);
        connection.write_all(request.as_bytes()).await?;
        Ok(BufReader::new(connection))
    };
    futures_util::pin_mut!(setup);
    let deadline = async_io::Timer::after(timeout);
    futures_util::pin_mut!(deadline);
    match futures_util::future::select(setup, deadline).await {
        futures_util::future::Either::Left((result, _)) => result,
        futures_util::future::Either::Right(_) => Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "tailscaled watch handshake timed out",
        )),
    }
}

async fn read_bounded_line(
    reader: &mut BufReader<Async<UnixStream>>,
    limit: usize,
) -> io::Result<Option<String>> {
    let mut bytes = Vec::new();
    loop {
        let available = reader.fill_buf().await?;
        if available.is_empty() {
            if bytes.is_empty() {
                return Ok(None);
            }
            break;
        }
        let newline = available.iter().position(|&byte| byte == b'\n');
        let take = newline.map_or(available.len(), |index| index + 1);
        if bytes.len().saturating_add(take) > limit {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "tailscaled notice line exceeded size limit",
            ));
        }
        bytes.extend_from_slice(&available[..take]);
        reader.consume_unpin(take);
        if newline.is_some() {
            break;
        }
    }
    String::from_utf8(bytes)
        .map(Some)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "tailscaled notice is not UTF-8"))
}

#[cfg(test)]
mod tests;
