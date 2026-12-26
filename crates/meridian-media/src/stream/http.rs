//! A seekable reader over HTTP(S): `Range` requests fill a bounded block
//! cache ahead of the read position on a background thread, with retries,
//! mirror failover, and sequential reading for servers without ranges.

use std::{
    collections::HashMap,
    io::{self, Read, Seek, SeekFrom},
    sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, Weak},
    thread,
    time::Duration,
};

use ureq::{
    Agent, Body,
    config::AutoHeaderValue,
    http::{HeaderName, HeaderValue, Response, StatusCode, header},
};

/// Bytes fetched per block, the unit of caching and of prefetch: about a
/// second of high-bitrate video, so a request's overhead stays small against
/// its transfer while a seek waits for little more than it needs.
const BLOCK_BYTES: u64 = 256 << 10;
/// Most bytes the block cache holds: half of it ahead of the read position
/// for prefetch, the rest recently read blocks kept for seeking back.
const CACHE_BYTES: u64 = 16 << 20;
const CACHE_BLOCKS: usize = (CACHE_BYTES / BLOCK_BYTES) as usize;
const PREFETCH_BLOCKS: u64 = CACHE_BLOCKS as u64 / 2;
/// Leaves headroom above the highest seekable offset so block index and
/// prefetch window arithmetic cannot overflow `u64`.
const MAX_SEEK_OFFSET: u64 = u64::MAX - BLOCK_BYTES * PREFETCH_BLOCKS;
/// Bytes read from a connection per call, so closing is noticed between reads.
const READ_CHUNK: usize = 64 << 10;
/// Consecutive failed attempts at one position before the stream fails:
/// with the doubling backoff, several seconds of trying across mirrors.
const MAX_ATTEMPTS: u32 = 6;
/// Delay before the first retry, doubled after each further failure.
const FIRST_BACKOFF: Duration = Duration::from_millis(100);
const MAX_BACKOFF: Duration = Duration::from_secs(2);
/// Most mirrors one source lists; failover walks them in turn, and more
/// than this many copies of one stream is a list nobody maintains.
pub const MAX_MIRRORS: usize = 16;
/// Most custom headers one source sends, past the few tokens and cookies a
/// media host asks for.
pub const MAX_HEADERS: usize = 32;
/// Time to resolve, connect and send a request; a reachable server is far
/// quicker on any network media plays over.
const DEFAULT_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// Time a response or the next body bytes may take before the connection
/// counts as stalled and is retried.
const DEFAULT_READ_TIMEOUT: Duration = Duration::from_secs(20);
const DEFAULT_MAX_REDIRECTS: u32 = 8;
/// Response header bytes accepted, generous for cookies and CDN headers.
const DEFAULT_MAX_HEADER_BYTES: usize = 64 << 10;

#[derive(Debug, Clone, thiserror::Error)]
pub enum HttpError {
    #[error("invalid stream URL {0:?}")]
    InvalidUrl(String),
    #[error("{0} mirrors listed, at most {MAX_MIRRORS} are allowed")]
    TooManyMirrors(usize),
    #[error("{0} custom headers listed, at most {MAX_HEADERS} are allowed")]
    TooManyHeaders(usize),
    #[error("invalid HTTP header {0:?}")]
    InvalidHeader(String),
    #[error("{url} answered HTTP {status}")]
    Status { url: String, status: u16 },
    #[error("{url}: {source}")]
    Transport {
        url: String,
        #[source]
        source: Arc<ureq::Error>,
    },
    #[error("{url}: {source}")]
    Read {
        url: String,
        #[source]
        source: Arc<io::Error>,
    },
    #[error("{url} answered a range other than the one asked for, from byte {asked}")]
    Range { url: String, asked: u64 },
    #[error("{url} ended at byte {at}, before the {length} bytes it stated")]
    Truncated { url: String, at: u64, length: u64 },
    #[error("{url} holds more than {largest} bytes")]
    TooLarge { url: String, largest: u64 },
    #[error("cannot start the fetch thread: {0}")]
    Thread(#[source] Arc<io::Error>),
    #[error("stream open canceled")]
    Canceled,
}

impl HttpError {
    /// Whether another attempt, perhaps at a mirror, may succeed.
    fn is_transient(&self) -> bool {
        match self {
            Self::Status { status, .. } => *status >= 500,
            Self::Transport { .. } | Self::Read { .. } | Self::Truncated { .. } => true,
            _ => false,
        }
    }
}

/// Headers sent with every request of a source.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StreamHeaders {
    pub referer: Option<String>,
    pub user_agent: Option<String>,
    /// Further `(name, value)` headers, at most [`MAX_HEADERS`].
    pub custom: Vec<(String, String)>,
}

/// Where and how to fetch a stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamSource {
    pub url: String,
    /// Addresses of the same bytes, tried in turn when `url` fails with a
    /// transport error or a server error; at most [`MAX_MIRRORS`].
    pub mirrors: Vec<String>,
    pub headers: StreamHeaders,
    /// Byte position reading starts at, to resume.
    pub start: u64,
    pub connect_timeout: Duration,
    pub read_timeout: Duration,
    pub max_redirects: u32,
    pub max_header_bytes: usize,
}

fn validate_http_url(raw: &str) -> Result<(), HttpError> {
    let parsed = url::Url::parse(raw).map_err(|_| HttpError::InvalidUrl(raw.to_owned()))?;
    if !matches!(parsed.scheme(), "http" | "https") || !parsed.has_host() {
        return Err(HttpError::InvalidUrl(raw.to_owned()));
    }
    Ok(())
}

impl StreamSource {
    pub fn new(url: impl Into<String>) -> Self {
        Self {
            url: url.into(),
            mirrors: Vec::new(),
            headers: StreamHeaders::default(),
            start: 0,
            connect_timeout: DEFAULT_CONNECT_TIMEOUT,
            read_timeout: DEFAULT_READ_TIMEOUT,
            max_redirects: DEFAULT_MAX_REDIRECTS,
            max_header_bytes: DEFAULT_MAX_HEADER_BYTES,
        }
    }

    /// Checks URL schemes, mirror and header bounds, and header validity.
    ///
    /// # Errors
    /// When a URL is not HTTP(S), a bound is exceeded, or a header is malformed.
    pub fn validate(&self) -> Result<(), HttpError> {
        validate_http_url(&self.url)?;
        if self.mirrors.len() > MAX_MIRRORS {
            return Err(HttpError::TooManyMirrors(self.mirrors.len()));
        }
        for mirror in &self.mirrors {
            validate_http_url(mirror)?;
        }
        if self.headers.custom.len() > MAX_HEADERS {
            return Err(HttpError::TooManyHeaders(self.headers.custom.len()));
        }
        if self.start > MAX_SEEK_OFFSET {
            return Err(HttpError::Range {
                url: self.url.clone(),
                asked: self.start,
            });
        }
        let fixed = [
            ("Referer", self.headers.referer.as_deref()),
            ("User-Agent", self.headers.user_agent.as_deref()),
        ];
        let custom = self
            .headers
            .custom
            .iter()
            .map(|(name, value)| (name.as_str(), Some(value.as_str())));
        for (name, value) in fixed.into_iter().chain(custom) {
            let Some(value) = value else { continue };
            if HeaderName::from_bytes(name.as_bytes()).is_err()
                || HeaderValue::from_str(value).is_err()
            {
                return Err(HttpError::InvalidHeader(name.to_owned()));
            }
        }
        Ok(())
    }

    /// An agent following at most `max_redirects` redirects, with the
    /// source's timeouts and the system's certificates.
    pub(crate) fn agent(&self) -> Agent {
        Agent::config_builder()
            .tls_config(meridian_network::tls_config())
            .timeout_resolve(Some(self.connect_timeout))
            .timeout_connect(Some(self.connect_timeout))
            .timeout_send_request(Some(self.connect_timeout))
            .timeout_recv_response(Some(self.read_timeout))
            .timeout_per_read(Some(self.read_timeout))
            .max_redirects(self.max_redirects)
            .max_response_header_size(self.max_header_bytes)
            .http_status_as_error(false)
            // Byte positions count the resource itself, never a compressed form.
            .accept_encoding(AutoHeaderValue::None)
            .build()
            .into()
    }

    /// Sends a GET for `url` with the source's headers and `range`.
    fn get(
        &self,
        agent: &Agent,
        url: &str,
        range: Option<&str>,
    ) -> Result<Response<Body>, HttpError> {
        let mut request = agent.get(url);
        if let Some(referer) = &self.headers.referer {
            request = request.header(header::REFERER, referer);
        }
        if let Some(user_agent) = &self.headers.user_agent {
            request = request.header(header::USER_AGENT, user_agent);
        }
        for (name, value) in &self.headers.custom {
            if is_managed_header(name) {
                continue;
            }
            request = request.header(name, value);
        }
        if let Some(range) = range {
            request = request.header(header::RANGE, range);
        }
        request.call().map_err(|source| HttpError::Transport {
            url: url.to_owned(),
            source: Arc::new(source),
        })
    }

    /// The whole body of `url`, or of the `(offset, length)` byte range of
    /// it, at most `largest` bytes, retrying transient failures. Returns it
    /// with the address it came from after redirects.
    ///
    /// # Errors
    /// When every attempt fails, the server refuses, or the body is larger.
    pub(crate) fn fetch(
        &self,
        agent: &Agent,
        url: &str,
        range: Option<(u64, u64)>,
        largest: u64,
    ) -> Result<(Vec<u8>, String), HttpError> {
        self.fetch_with_cancel(agent, url, range, largest, None)
    }

    pub(crate) fn fetch_with_cancel(
        &self,
        agent: &Agent,
        url: &str,
        range: Option<(u64, u64)>,
        largest: u64,
        cancel: Option<&CancelFlag>,
    ) -> Result<(Vec<u8>, String), HttpError> {
        let range = match range {
            None => None,
            Some((offset, length)) => {
                let end = offset
                    .checked_add(length.saturating_sub(1))
                    .ok_or_else(|| HttpError::Range {
                        url: url.to_owned(),
                        asked: offset,
                    })?;
                Some(format!("bytes={offset}-{end}"))
            }
        };
        let mut backoff = FIRST_BACKOFF;
        let mut attempt = 1;
        loop {
            if cancel.is_some_and(CancelFlag::is_canceled) {
                return Err(HttpError::Canceled);
            }
            match self.fetch_once(agent, url, range.as_deref(), largest) {
                Err(error) if error.is_transient() && attempt < MAX_ATTEMPTS => {
                    tracing::debug!(%error, attempt, "retrying fetch");
                    if let Some(flag) = cancel {
                        if flag.wait_canceled(backoff) {
                            return Err(HttpError::Canceled);
                        }
                    } else {
                        thread::sleep(backoff);
                    }
                    backoff = (backoff * 2).min(MAX_BACKOFF);
                    attempt += 1;
                }
                fetched => return fetched,
            }
        }
    }

    fn fetch_once(
        &self,
        agent: &Agent,
        url: &str,
        range: Option<&str>,
        largest: u64,
    ) -> Result<(Vec<u8>, String), HttpError> {
        let response = self.get(agent, url, range)?;
        let status = response.status();
        if !(status == StatusCode::OK || status == StatusCode::PARTIAL_CONTENT) {
            return Err(HttpError::Status {
                url: url.to_owned(),
                status: status.as_u16(),
            });
        }
        let landed = ureq::ResponseExt::get_uri(&response).to_string();
        let mut body = response.into_body();
        let bytes =
            body.with_config()
                .limit(largest)
                .read_to_vec()
                .map_err(|source| match source {
                    ureq::Error::BodyExceedsLimit(_) => HttpError::TooLarge {
                        url: url.to_owned(),
                        largest,
                    },
                    source => HttpError::Transport {
                        url: url.to_owned(),
                        source: Arc::new(source),
                    },
                })?;
        Ok((bytes, landed))
    }
}

/// Headers managed by the HTTP range reader itself; caller-supplied copies
/// would corrupt byte offsets, framing, or connection reuse.
fn is_managed_header(name: &str) -> bool {
    name.eq_ignore_ascii_case("accept-encoding")
        || name.eq_ignore_ascii_case("range")
        || name.eq_ignore_ascii_case("host")
        || name.eq_ignore_ascii_case("connection")
        || name.eq_ignore_ascii_case("content-length")
        || name.eq_ignore_ascii_case("transfer-encoding")
}

/// How much of a stream is ready around the read position.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Buffering {
    pub position: u64,
    /// The stream's length, once a server stated it.
    pub length: Option<u64>,
    /// Bytes cached contiguously from `position` on.
    pub ahead: u64,
    /// Whether the server serves byte ranges; without them a seek back
    /// reads the stream again from its start.
    pub ranges: bool,
    /// Whether fetching gave up; reads past the cache fail.
    pub failed: bool,
}

struct Block {
    bytes: Vec<u8>,
    used: u64,
}

struct State {
    blocks: HashMap<u64, Block>,
    /// Use counter for evicting the least recently used block.
    clock: u64,
    /// The block the reader reads; prefetch runs ahead of it.
    wanted: u64,
    length: Option<u64>,
    /// Whether the server serves ranges, once it answered.
    ranges: Option<bool>,
    failure: Option<HttpError>,
    closed: bool,
}

impl State {
    fn bytes(&mut self, index: u64) -> Option<&[u8]> {
        self.clock += 1;
        let block = self.blocks.get_mut(&index)?;
        block.used = self.clock;
        Some(&block.bytes)
    }

    fn insert(&mut self, index: u64, bytes: Vec<u8>) {
        while self.blocks.len() >= CACHE_BLOCKS {
            let window = self.wanted..self.wanted.saturating_add(PREFETCH_BLOCKS);
            let oldest = self
                .blocks
                .iter()
                .filter(|(index, _)| !window.contains(index))
                .min_by_key(|(_, block)| block.used)
                .map(|(&index, _)| index);
            let Some(oldest) = oldest else { break };
            self.blocks.remove(&oldest);
        }
        self.clock += 1;
        let used = self.clock;
        self.blocks.insert(index, Block { bytes, used });
    }

    /// The first block of the prefetch window not yet cached.
    fn missing(&self) -> Option<u64> {
        (self.wanted..self.wanted.saturating_add(PREFETCH_BLOCKS)).find(|index| {
            !self.blocks.contains_key(index)
                && self.length.is_none_or(|length| {
                    index
                        .checked_mul(BLOCK_BYTES)
                        .is_some_and(|offset| offset < length)
                })
        })
    }
}

struct Shared {
    state: Mutex<State>,
    changed: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn wait<'a>(&self, state: MutexGuard<'a, State>) -> MutexGuard<'a, State> {
        self.changed
            .wait(state)
            .unwrap_or_else(PoisonError::into_inner)
    }
}

/// A seekable byte stream over HTTP(S).
///
/// Dropping it stops fetching: the background thread ends after the read
/// in flight, without the drop waiting for it.
pub struct HttpReader {
    shared: Arc<Shared>,
    position: u64,
}

/// Handle that cancels an [`HttpReader`] from another thread, waking blocked
/// reads and stopping background prefetching.
#[derive(Clone)]
pub struct StreamCancel(Arc<Shared>);

impl StreamCancel {
    pub fn cancel(&self) {
        self.0.lock().closed = true;
        self.0.changed.notify_all();
    }
}

/// Cooperative cancellation flag shared across one or more in-flight
/// [`HttpReader::open_with_cancel`] calls and the readers they produce.
#[derive(Clone, Default)]
pub struct CancelFlag(Arc<(Mutex<CancelFlagInner>, Condvar)>);

#[derive(Default)]
struct CancelFlagInner {
    canceled: bool,
    readers: Vec<Weak<Shared>>,
}

impl CancelFlag {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn is_canceled(&self) -> bool {
        self.0
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .canceled
    }

    /// Marks the flag canceled and wakes every attached reader immediately.
    pub fn cancel(&self) {
        let readers = {
            let mut inner = self.0.0.lock().unwrap_or_else(PoisonError::into_inner);
            inner.canceled = true;
            self.0.1.notify_all();
            std::mem::take(&mut inner.readers)
        };
        for weak in readers {
            if let Some(shared) = weak.upgrade() {
                shared.lock().closed = true;
                shared.changed.notify_all();
            }
        }
    }

    fn wait_canceled(&self, delay: Duration) -> bool {
        let inner = self.0.0.lock().unwrap_or_else(PoisonError::into_inner);
        let (inner, _) = self
            .0
            .1
            .wait_timeout_while(inner, delay, |state| !state.canceled)
            .unwrap_or_else(PoisonError::into_inner);
        inner.canceled
    }

    fn attach(&self, shared: &Arc<Shared>) -> bool {
        let mut inner = self.0.0.lock().unwrap_or_else(PoisonError::into_inner);
        if inner.canceled {
            shared.lock().closed = true;
            return false;
        }
        inner.readers.retain(|weak| weak.strong_count() > 0);
        inner.readers.push(Arc::downgrade(shared));
        true
    }
}

impl HttpReader {
    /// Returns a handle that cancels this reader and wakes any blocked `read`.
    #[must_use]
    pub fn cancel_handle(&self) -> StreamCancel {
        StreamCancel(Arc::clone(&self.shared))
    }

    /// Starts fetching `source` and waits for its first answer, so a missing
    /// or refused stream fails here. It blocks, so it is run off the main
    /// loop.
    ///
    /// # Errors
    /// When the source is invalid, or every address fails.
    pub fn open(source: StreamSource) -> Result<Self, HttpError> {
        Self::open_inner(source, None)
    }

    /// Same as [`Self::open`], aborting promptly with [`HttpError::Canceled`]
    /// if `cancel` is triggered before or during the initial probe.
    ///
    /// # Errors
    /// When canceled, the source is invalid, or every address fails.
    pub fn open_with_cancel(source: StreamSource, cancel: &CancelFlag) -> Result<Self, HttpError> {
        Self::open_inner(source, Some(cancel))
    }

    fn open_inner(source: StreamSource, cancel: Option<&CancelFlag>) -> Result<Self, HttpError> {
        if cancel.is_some_and(CancelFlag::is_canceled) {
            return Err(HttpError::Canceled);
        }
        source.validate()?;
        let start = source.start;
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                blocks: HashMap::new(),
                clock: 0,
                wanted: start / BLOCK_BYTES,
                length: None,
                ranges: None,
                failure: None,
                closed: false,
            }),
            changed: Condvar::new(),
        });
        if cancel.is_some_and(|flag| !flag.attach(&shared)) {
            return Err(HttpError::Canceled);
        }
        let fetcher = Fetcher::new(Arc::clone(&shared), source);
        thread::Builder::new()
            .name("http-stream".to_owned())
            .spawn(move || fetcher.run())
            .map_err(|error| HttpError::Thread(Arc::new(error)))?;
        let mut state = shared.lock();
        while state.ranges.is_none() && state.failure.is_none() && !state.closed {
            state = shared.wait(state);
        }
        if state.closed {
            return Err(HttpError::Canceled);
        }
        if let Some(failure) = state.failure.clone() {
            return Err(failure);
        }
        drop(state);
        Ok(Self {
            shared,
            position: start,
        })
    }

    /// What is cached around the read position.
    pub fn buffering(&self) -> Buffering {
        let state = self.shared.lock();
        let mut ahead = 0u64;
        let mut index = self.position / BLOCK_BYTES;
        let mut skip = self.position % BLOCK_BYTES;
        while let Some(bytes) = state
            .blocks
            .get(&index)
            .map(|block| block.bytes.len() as u64)
        {
            ahead += bytes.saturating_sub(skip);
            if bytes < BLOCK_BYTES {
                break;
            }
            skip = 0;
            index += 1;
        }
        Buffering {
            position: self.position,
            length: state.length,
            ahead,
            ranges: state.ranges == Some(true),
            failed: state.failure.is_some(),
        }
    }
}

impl Read for HttpReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        let index = self.position / BLOCK_BYTES;
        let offset = (self.position % BLOCK_BYTES) as usize;
        let mut state = self.shared.lock();
        if state.wanted != index {
            state.wanted = index;
            self.shared.changed.notify_all();
        }
        loop {
            if state.closed {
                return Err(io::Error::new(io::ErrorKind::Interrupted, "stream closed"));
            }
            if state.length.is_some_and(|length| self.position >= length) {
                return Ok(0);
            }
            if let Some(bytes) = state.bytes(index) {
                let available = bytes.get(offset..).unwrap_or_default();
                let count = available.len().min(buf.len());
                buf[..count].copy_from_slice(&available[..count]);
                self.position = self.position.saturating_add(count as u64);
                return Ok(count);
            }
            if let Some(failure) = &state.failure {
                return Err(io::Error::other(failure.clone()));
            }
            state = self.shared.wait(state);
        }
    }
}

impl Seek for HttpReader {
    /// Seeking from the end needs the length the server stated; without it
    /// the seek fails with [`io::ErrorKind::Unsupported`].
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        let invalid = || io::Error::new(io::ErrorKind::InvalidInput, "seek offset out of range");
        let target = match pos {
            SeekFrom::Start(offset) => offset,
            SeekFrom::Current(delta) => self
                .position
                .checked_add_signed(delta)
                .ok_or_else(invalid)?,
            SeekFrom::End(delta) => {
                let length = self.shared.lock().length.ok_or_else(|| {
                    io::Error::new(io::ErrorKind::Unsupported, "stream length unknown")
                })?;
                length.checked_add_signed(delta).ok_or_else(invalid)?
            }
        };
        if target > MAX_SEEK_OFFSET {
            return Err(invalid());
        }
        self.position = target;
        Ok(self.position)
    }
}

impl Drop for HttpReader {
    fn drop(&mut self) {
        self.shared.lock().closed = true;
        self.shared.changed.notify_all();
    }
}

/// Where an answer's body starts, the length it states, and whether the
/// server served the range asked for.
struct Span {
    position: u64,
    length: Option<u64>,
    ranges: bool,
}

/// An open response body and the byte position it has reached.
struct Connection {
    body: ureq::BodyReader<'static>,
    position: u64,
    url: String,
}

struct Fetcher {
    shared: Arc<Shared>,
    agent: Agent,
    urls: Vec<String>,
    url: usize,
    source: StreamSource,
    connection: Option<Connection>,
}

enum Fill {
    Stored,
    /// The block lies past the end of the stream.
    End,
}

impl Fetcher {
    fn new(shared: Arc<Shared>, source: StreamSource) -> Self {
        let urls = std::iter::once(source.url.clone())
            .chain(source.mirrors.iter().cloned())
            .collect();
        Self {
            shared,
            agent: source.agent(),
            urls,
            url: 0,
            source,
            connection: None,
        }
    }

    fn run(mut self) {
        let mut attempt = 0;
        let mut backoff = FIRST_BACKOFF;
        while let Some(index) = self.next_block() {
            match self.fill(index) {
                Ok(Fill::Stored | Fill::End) => {
                    attempt = 0;
                    backoff = FIRST_BACKOFF;
                }
                Err(_) if self.shared.lock().closed => return,
                Err(error) if error.is_transient() && attempt + 1 < MAX_ATTEMPTS => {
                    attempt += 1;
                    tracing::debug!(%error, attempt, "retrying stream fetch");
                    self.connection = None;
                    self.url = (self.url + 1) % self.urls.len();
                    if !self.pause(backoff) {
                        return;
                    }
                    backoff = (backoff * 2).min(MAX_BACKOFF);
                }
                Err(error) => {
                    tracing::warn!(%error, "stream fetch failed");
                    self.shared.lock().failure = Some(error);
                    self.shared.changed.notify_all();
                    return;
                }
            }
        }
    }

    /// The next block to fetch, waiting until one is wanted; `None` once
    /// the reader is gone.
    fn next_block(&self) -> Option<u64> {
        let mut state = self.shared.lock();
        loop {
            if state.closed {
                return None;
            }
            if let Some(index) = state.missing() {
                return Some(index);
            }
            state = self.shared.wait(state);
        }
    }

    /// Waits `delay` unless the reader goes away first; `false` when it did.
    fn pause(&self, delay: Duration) -> bool {
        let state = self.shared.lock();
        let (state, _) = self
            .shared
            .changed
            .wait_timeout_while(state, delay, |state| !state.closed)
            .unwrap_or_else(PoisonError::into_inner);
        !state.closed
    }

    fn fill(&mut self, index: u64) -> Result<Fill, HttpError> {
        let Some(start) = index.checked_mul(BLOCK_BYTES) else {
            return Ok(Fill::End);
        };
        let reusable = match &self.connection {
            Some(connection) if connection.position == start => true,
            // Without ranges, reading on is the only way forward.
            Some(connection) => connection.position < start && self.ranges() == Some(false),
            None => false,
        };
        if !reusable && self.open(start)? {
            return Ok(Fill::End);
        }
        // Without ranges the connection may start before `start`; the blocks
        // read on the way there are cached too.
        loop {
            let Some(position) = self
                .connection
                .as_ref()
                .map(|connection| connection.position)
            else {
                return Ok(Fill::End);
            };
            if position > start {
                return Ok(Fill::Stored);
            }
            let block = self.read_block()?;
            let full = block.len() as u64 == BLOCK_BYTES;
            let mut state = self.shared.lock();
            if state.closed {
                return Ok(Fill::Stored);
            }
            if !full {
                state.length = Some(position + block.len() as u64);
                self.connection = None;
            }
            state.insert(position / BLOCK_BYTES, block);
            drop(state);
            self.shared.changed.notify_all();
            if position == start {
                return Ok(Fill::Stored);
            }
        }
    }

    fn ranges(&self) -> Option<bool> {
        self.shared.lock().ranges
    }

    /// Opens a connection reading from `start`, or from byte 0 when the
    /// server ignores ranges. Returns `true` when `start` is past the end.
    fn open(&mut self, start: u64) -> Result<bool, HttpError> {
        if self.shared.lock().closed {
            return Ok(true);
        }
        let url = self.urls[self.url].clone();
        let range = format!("bytes={start}-");
        let response = self.source.get(&self.agent, &url, Some(&range))?;
        if self.shared.lock().closed {
            return Ok(true);
        }
        let Some(span) = self.span(&url, start, &response)? else {
            return Ok(true);
        };
        let mut state = self.shared.lock();
        state.ranges = Some(span.ranges);
        if span.length.is_some() {
            state.length = span.length;
        }
        drop(state);
        self.shared.changed.notify_all();
        self.connection = Some(Connection {
            body: response.into_body().into_reader(),
            position: span.position,
            url,
        });
        Ok(false)
    }

    /// What `response` to a range request from `start` holds; `None` when
    /// `start` lies past the end, which it records as the length.
    fn span(
        &self,
        url: &str,
        start: u64,
        response: &Response<Body>,
    ) -> Result<Option<Span>, HttpError> {
        let content_range = response
            .headers()
            .get(header::CONTENT_RANGE)
            .and_then(|value| value.to_str().ok())
            .and_then(parse_content_range);
        match response.status() {
            StatusCode::PARTIAL_CONTENT => match content_range {
                Some((Some(first), length)) if first == start => Ok(Some(Span {
                    position: start,
                    length,
                    ranges: true,
                })),
                _ => Err(HttpError::Range {
                    url: url.to_owned(),
                    asked: start,
                }),
            },
            StatusCode::OK => Ok(Some(Span {
                position: 0,
                length: response.body().content_length(),
                ranges: false,
            })),
            StatusCode::RANGE_NOT_SATISFIABLE => {
                let mut state = self.shared.lock();
                state.length = Some(content_range.and_then(|(_, total)| total).unwrap_or(start));
                state.ranges = Some(true);
                drop(state);
                self.shared.changed.notify_all();
                Ok(None)
            }
            status => Err(HttpError::Status {
                url: url.to_owned(),
                status: status.as_u16(),
            }),
        }
    }

    /// Reads up to one block from the connection at its block boundary;
    /// a short block is the end of the stream.
    fn read_block(&mut self) -> Result<Vec<u8>, HttpError> {
        let length = self.shared.lock().length;
        let Some(connection) = self.connection.as_mut() else {
            return Ok(Vec::new());
        };
        let mut block = vec![0u8; BLOCK_BYTES as usize];
        let mut filled = 0;
        while filled < block.len() {
            if self.shared.lock().closed {
                break;
            }
            let end = (filled + READ_CHUNK).min(block.len());
            match connection.body.read(&mut block[filled..end]) {
                Ok(0) => break,
                Ok(count) => filled += count,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) => {
                    return Err(HttpError::Read {
                        url: connection.url.clone(),
                        source: Arc::new(error),
                    });
                }
            }
        }
        block.truncate(filled);
        let Some(at) = connection.position.checked_add(filled as u64) else {
            return Err(HttpError::TooLarge {
                url: connection.url.clone(),
                largest: u64::MAX,
            });
        };
        if filled < BLOCK_BYTES as usize
            && let Some(length) = length
            && at < length
        {
            return Err(HttpError::Truncated {
                url: connection.url.clone(),
                at,
                length,
            });
        }
        connection.position = at;
        Ok(block)
    }
}

/// `bytes first-last/total` into its first byte and total, either `None`
/// when given as `*`.
fn parse_content_range(value: &str) -> Option<(Option<u64>, Option<u64>)> {
    let (span, total) = value.trim().strip_prefix("bytes")?.trim().split_once('/')?;
    let first = match span.trim() {
        "*" => None,
        span => Some(span.split_once('-')?.0.trim().parse().ok()?),
    };
    let total = match total.trim() {
        "*" => None,
        total => Some(total.parse().ok()?),
    };
    Some((first, total))
}

#[cfg(test)]
mod tests;
