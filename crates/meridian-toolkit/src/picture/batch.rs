//! Picture decoding, premultiplied shared-memory conversion, and warm batch worker pool.

use std::{
    fs::File,
    io::{self, Read, Write},
    num::NonZero,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
    sync::{
        Arc, Condvar, Mutex, OnceLock, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

/// Maximum requested side length routed to the warm sandboxed batch loader pool.
const SMALL_PICTURE_MAX_SIDE: u32 = 512;
/// Maximum encoded file size routed to the warm batch loader pool (4 MiB).
const SMALL_PICTURE_MAX_FILE_BYTES: u64 = 4 << 20;
/// Maximum decoded RGBA payload accepted from a warm batch worker (16 MiB).
const SMALL_PICTURE_MAX_DECODED_BYTES: usize = 16 << 20;
/// Maximum warm sandboxed batch loader processes kept per toolkit process.
const MAX_SMALL_WORKERS: usize = 8;
/// Matches the loader's per-worker request cap before recycling cleanly.
const SMALL_WORKER_MAX_JOBS: u32 = 128;
/// Idle warm batch workers are retired after this period without requests.
pub(super) const SMALL_WORKER_IDLE_TTL: Duration = Duration::from_secs(15);
/// Matches `meridian-picture`'s `LOADER_TIMEOUT` so a stalled batch worker
/// cannot block a pool thread or hold a worker slot indefinitely.
const BATCH_EXCHANGE_TIMEOUT: Duration = Duration::from_secs(30);
const BATCH_STATUS_OK: u32 = 0;
const BATCH_STATUS_ERROR: u32 = 1;
const BATCH_STATUS_UNSUPPORTED: u32 = 2;
const BATCH_MAX_ERROR_BYTES: usize = 512;
const BATCH_READY_MAGIC: [u8; 4] = *b"MBL1";
const EXIT_BAD_ARGUMENT: i32 = 2;

pub(super) struct Pixels {
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) stride: u32,
    pub(super) bytes: Vec<u8>,
    pub(super) drawing: bool,
}

pub(super) async fn decode(
    path: &Path,
    largest: Option<u32>,
    side: Option<u32>,
) -> Result<Pixels, meridian_picture::LoadError> {
    if is_small_request(largest, side) {
        match decode_small_pooled(path, largest, side).await {
            BatchOutcome::Decoded(pixels) => return Ok(pixels),
            BatchOutcome::Error(error) => return Err(error),
            BatchOutcome::Fallback => {}
        }
    }
    let picture = meridian_picture::load_drawn(path, largest, side).await?;
    convert_decoded(picture).await
}

pub(super) const fn is_small_request(largest: Option<u32>, side: Option<u32>) -> bool {
    matches!(side, Some(side) if side <= SMALL_PICTURE_MAX_SIDE)
        || matches!(largest, Some(largest) if largest <= SMALL_PICTURE_MAX_SIDE)
}

pub(super) enum BatchOutcome {
    Decoded(Pixels),
    Error(meridian_picture::LoadError),
    Fallback,
}

struct BatchWorker {
    child: Child,
    stdin: Option<ChildStdin>,
    stdout: ChildStdout,
    jobs: u32,
    last_used: Instant,
    broken: bool,
}

enum SpawnError {
    Unsupported,
    Failed,
}

fn wait_readable_until(stdout: &ChildStdout, deadline: Instant) -> io::Result<()> {
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "batch loader read timed out",
            ));
        }
        let timeout = rustix::event::Timespec::try_from(remaining).map_err(io::Error::other)?;
        let mut fds = [rustix::event::PollFd::new(
            stdout,
            rustix::event::PollFlags::IN,
        )];
        match rustix::event::poll(&mut fds, Some(&timeout)) {
            Ok(0) => {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "batch loader read timed out",
                ));
            }
            Ok(_) => return Ok(()),
            Err(rustix::io::Errno::INTR) => {}
            Err(error) => return Err(io::Error::from(error)),
        }
    }
}

fn read_exact_until(
    stdout: &mut ChildStdout,
    mut buf: &mut [u8],
    deadline: Instant,
) -> io::Result<()> {
    while !buf.is_empty() {
        wait_readable_until(stdout, deadline)?;
        match stdout.read(buf) {
            Ok(0) => {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "batch loader closed stdout early",
                ));
            }
            Ok(read) => buf = &mut buf[read..],
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

impl BatchWorker {
    fn spawn(loader: &Path, timeout: Duration) -> Result<Self, SpawnError> {
        let mut child = Command::new(loader)
            .args(["--batch", "--ready"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| SpawnError::Failed)?;
        let stdin = child.stdin.take().ok_or(SpawnError::Failed)?;
        let mut stdout = child.stdout.take().ok_or(SpawnError::Failed)?;
        let mut magic = [0_u8; 4];
        match read_exact_until(&mut stdout, &mut magic, Instant::now() + timeout) {
            Ok(()) if magic == BATCH_READY_MAGIC => Ok(Self {
                child,
                stdin: Some(stdin),
                stdout,
                jobs: 0,
                last_used: Instant::now(),
                broken: false,
            }),
            Ok(()) => {
                drop(stdin);
                drop(stdout);
                let _ = child.kill();
                let _ = child.wait();
                Err(SpawnError::Unsupported)
            }
            Err(error) => {
                drop(stdin);
                drop(stdout);
                if error.kind() == io::ErrorKind::TimedOut {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(SpawnError::Failed);
                }
                // Exit code 2 marks unknown/invalid CLI flags; exit code 1 covers
                // older loader binaries that predate --batch/--ready.
                let unsupported = matches!(
                    child.wait().ok().and_then(|status| status.code()),
                    Some(EXIT_BAD_ARGUMENT | 1)
                );
                Err(if unsupported {
                    SpawnError::Unsupported
                } else {
                    SpawnError::Failed
                })
            }
        }
    }

    fn write_request(
        &mut self,
        data: &[u8],
        largest: Option<u32>,
        side: Option<u32>,
    ) -> io::Result<()> {
        let stdin = self
            .stdin
            .as_mut()
            .ok_or_else(|| io::Error::other("batch loader stdin closed"))?;
        let header = [
            u32::try_from(data.len()).unwrap_or(u32::MAX),
            largest.unwrap_or(0),
            side.unwrap_or(0),
        ];
        for word in header {
            stdin.write_all(&word.to_le_bytes())?;
        }
        stdin.write_all(data)?;
        stdin.flush()
    }

    fn read_ok_payload(
        &mut self,
        width: u32,
        height: u32,
        drawing: u32,
        payload_len: usize,
        deadline: Instant,
    ) -> io::Result<BatchOutcome> {
        let expected = u64::from(width)
            .checked_mul(u64::from(height))
            .and_then(|px| px.checked_mul(4))
            .and_then(|bytes| usize::try_from(bytes).ok());
        if width == 0
            || height == 0
            || expected != Some(payload_len)
            || payload_len > SMALL_PICTURE_MAX_DECODED_BYTES
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid batch loader response geometry",
            ));
        }
        let mut pixels = vec![0_u8; payload_len];
        read_exact_until(&mut self.stdout, &mut pixels, deadline)?;
        let picture = meridian_picture::Picture {
            width,
            height,
            pixels,
            drawing: drawing == 1,
        };
        Ok(BatchOutcome::Decoded(in_shared_memory_order(picture)))
    }

    fn exchange(
        &mut self,
        data: &[u8],
        largest: Option<u32>,
        side: Option<u32>,
        timeout: Duration,
    ) -> io::Result<BatchOutcome> {
        self.write_request(data, largest, side)?;
        let deadline = Instant::now() + timeout;
        let mut reply = [0_u8; 20];
        read_exact_until(&mut self.stdout, &mut reply, deadline)?;
        let word = |at: usize| {
            u32::from_le_bytes([reply[at], reply[at + 1], reply[at + 2], reply[at + 3]])
        };
        let (status, width, height, drawing, payload_len) =
            (word(0), word(4), word(8), word(12), word(16) as usize);
        self.jobs += 1;
        self.last_used = Instant::now();
        match status {
            BATCH_STATUS_OK => self.read_ok_payload(width, height, drawing, payload_len, deadline),
            BATCH_STATUS_ERROR => {
                if payload_len > BATCH_MAX_ERROR_BYTES {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "oversized batch error detail",
                    ));
                }
                let mut detail = vec![0_u8; payload_len];
                read_exact_until(&mut self.stdout, &mut detail, deadline)?;
                Ok(BatchOutcome::Error(meridian_picture::LoadError::Refused(
                    String::from_utf8_lossy(&detail).into_owned(),
                )))
            }
            BATCH_STATUS_UNSUPPORTED if payload_len == 0 => Ok(BatchOutcome::Fallback),
            _ => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "unknown batch loader response status",
            )),
        }
    }
}

impl Drop for BatchWorker {
    fn drop(&mut self) {
        self.stdin.take();
        if self.broken {
            let _ = self.child.kill();
        }
        let _ = self.child.wait();
    }
}

struct IdleWorkers {
    workers: Vec<BatchWorker>,
    reaper_active: bool,
    shutdown: bool,
}

struct IdleState {
    inner: Mutex<IdleWorkers>,
    wake: Condvar,
    idle_ttl: Duration,
}

pub(super) struct BatchPool {
    loader: PathBuf,
    give_back: async_channel::Sender<()>,
    wait: async_channel::Receiver<()>,
    idle: Arc<IdleState>,
    exchange_timeout: Duration,
    pub(super) unsupported: AtomicBool,
}

struct BatchPermit(&'static BatchPool);

impl Drop for BatchPermit {
    fn drop(&mut self) {
        let _ = self.0.give_back.try_send(());
    }
}

impl Drop for BatchPool {
    fn drop(&mut self) {
        let remaining = {
            let mut guard = self
                .idle
                .inner
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            guard.shutdown = true;
            self.idle.wake.notify_all();
            std::mem::take(&mut guard.workers)
        };
        drop(remaining);
    }
}

fn reap_idle_workers(state: &IdleState) {
    let mut guard = state.inner.lock().unwrap_or_else(PoisonError::into_inner);
    loop {
        if guard.shutdown || guard.workers.is_empty() {
            guard.reaper_active = false;
            return;
        }
        let now = Instant::now();
        let expired: Vec<BatchWorker> = guard
            .workers
            .extract_if(.., |worker| {
                now.saturating_duration_since(worker.last_used) >= state.idle_ttl
            })
            .collect();
        if !expired.is_empty() {
            drop(guard);
            drop(expired);
            guard = state.inner.lock().unwrap_or_else(PoisonError::into_inner);
            continue;
        }
        let next_wait = guard
            .workers
            .iter()
            .map(|worker| {
                state
                    .idle_ttl
                    .saturating_sub(now.saturating_duration_since(worker.last_used))
            })
            .min()
            .unwrap_or(state.idle_ttl);
        guard = state
            .wake
            .wait_timeout(guard, next_wait)
            .unwrap_or_else(PoisonError::into_inner)
            .0;
    }
}

impl BatchPool {
    pub(super) fn new(loader: PathBuf, idle_ttl: Duration) -> Self {
        let workers = std::thread::available_parallelism()
            .map_or(1, NonZero::get)
            .min(MAX_SMALL_WORKERS);
        let (give_back, wait) = async_channel::bounded(workers);
        for _ in 0..workers {
            let _ = give_back.try_send(());
        }
        Self {
            loader,
            give_back,
            wait,
            idle: Arc::new(IdleState {
                inner: Mutex::new(IdleWorkers {
                    workers: Vec::new(),
                    reaper_active: false,
                    shutdown: false,
                }),
                wake: Condvar::new(),
                idle_ttl,
            }),
            exchange_timeout: BATCH_EXCHANGE_TIMEOUT,
            unsupported: AtomicBool::new(false),
        }
    }

    #[cfg(test)]
    pub(super) fn with_exchange_timeout(mut self, timeout: Duration) -> Self {
        self.exchange_timeout = timeout;
        self
    }

    fn global() -> &'static Self {
        static POOL: OnceLock<BatchPool> = OnceLock::new();
        POOL.get_or_init(|| Self::new(meridian_picture::loader().clone(), SMALL_WORKER_IDLE_TTL))
    }

    #[cfg(test)]
    pub(super) fn idle_count(&self) -> usize {
        self.idle
            .inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .workers
            .len()
    }

    async fn acquire(&'static self) -> BatchPermit {
        let _ = self.wait.recv().await;
        BatchPermit(self)
    }

    fn take_idle(&self) -> Option<BatchWorker> {
        let now = Instant::now();
        let (worker, expired) = {
            let mut guard = self
                .idle
                .inner
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            let expired: Vec<BatchWorker> = guard
                .workers
                .extract_if(.., |worker| {
                    now.saturating_duration_since(worker.last_used) >= self.idle.idle_ttl
                })
                .collect();
            let worker = guard.workers.pop();
            if guard.workers.is_empty() {
                self.idle.wake.notify_one();
            }
            (worker, expired)
        };
        drop(expired);
        worker
    }

    fn put_idle(&self, worker: BatchWorker) {
        if worker.jobs >= SMALL_WORKER_MAX_JOBS || worker.broken {
            return;
        }
        let should_spawn = {
            let mut guard = self
                .idle
                .inner
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if guard.shutdown || guard.workers.len() >= MAX_SMALL_WORKERS {
                return;
            }
            guard.workers.push(worker);
            let spawn = !guard.reaper_active;
            if spawn {
                guard.reaper_active = true;
            }
            self.idle.wake.notify_one();
            spawn
        };
        if should_spawn {
            let state = Arc::clone(&self.idle);
            if std::thread::Builder::new()
                .name("picture-batch-reaper".to_owned())
                .spawn(move || reap_idle_workers(&state))
                .is_err()
            {
                let mut guard = self
                    .idle
                    .inner
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                guard.reaper_active = false;
            }
        }
    }

    pub(super) fn decode_file(
        &self,
        path: &Path,
        largest: Option<u32>,
        side: Option<u32>,
    ) -> BatchOutcome {
        if self.unsupported.load(Ordering::Relaxed) {
            return BatchOutcome::Fallback;
        }
        let data = match read_small_regular_file(path) {
            Ok(Some(data)) => data,
            Ok(None) => return BatchOutcome::Fallback,
            Err(error) => return BatchOutcome::Error(error),
        };
        if let Some(mut worker) = self.take_idle() {
            match worker.exchange(&data, largest, side, self.exchange_timeout) {
                Ok(outcome) => {
                    self.put_idle(worker);
                    return outcome;
                }
                Err(error) => {
                    worker.broken = true;
                    if error.kind() == io::ErrorKind::TimedOut {
                        return BatchOutcome::Fallback;
                    }
                }
            }
        }
        let mut worker = match BatchWorker::spawn(&self.loader, self.exchange_timeout) {
            Ok(worker) => worker,
            Err(SpawnError::Unsupported) => {
                self.unsupported.store(true, Ordering::Relaxed);
                return BatchOutcome::Fallback;
            }
            Err(SpawnError::Failed) => return BatchOutcome::Fallback,
        };
        if let Ok(outcome) = worker.exchange(&data, largest, side, self.exchange_timeout) {
            self.put_idle(worker);
            outcome
        } else {
            worker.broken = true;
            BatchOutcome::Fallback
        }
    }
}

pub(super) fn read_small_regular_file(
    path: &Path,
) -> Result<Option<Vec<u8>>, meridian_picture::LoadError> {
    let file = File::options()
        .read(true)
        .custom_flags(rustix::fs::OFlags::NONBLOCK.bits().cast_signed())
        .open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(meridian_picture::LoadError::NotFile);
    }
    if meta.len() == 0 || meta.len() > SMALL_PICTURE_MAX_FILE_BYTES {
        return Ok(None);
    }
    let mut data = Vec::with_capacity(usize::try_from(meta.len()).unwrap_or(0));
    file.take(SMALL_PICTURE_MAX_FILE_BYTES + 1)
        .read_to_end(&mut data)?;
    if data.is_empty() || data.len() as u64 > SMALL_PICTURE_MAX_FILE_BYTES {
        return Ok(None);
    }
    Ok(Some(data))
}

async fn decode_small_pooled(path: &Path, largest: Option<u32>, side: Option<u32>) -> BatchOutcome {
    let pool = BatchPool::global();
    if pool.unsupported.load(Ordering::Relaxed) {
        return BatchOutcome::Fallback;
    }
    let _permit = pool.acquire().await;
    let path = path.to_path_buf();
    meridian_loop::off_thread(move || pool.decode_file(&path, largest, side))
        .await
        .unwrap_or(BatchOutcome::Fallback)
}

pub(super) async fn decode_bytes(
    bytes: Arc<[u8]>,
    largest: Option<u32>,
    side: Option<u32>,
) -> Result<Pixels, meridian_picture::LoadError> {
    let picture = meridian_picture::load_bytes(bytes, largest, side).await?;
    convert_decoded(picture).await
}

async fn convert_decoded(
    picture: meridian_picture::Picture,
) -> Result<Pixels, meridian_picture::LoadError> {
    meridian_loop::off_thread(move || in_shared_memory_order(picture))
        .await
        .map_err(|_| {
            meridian_picture::LoadError::Handover(std::io::Error::other(
                "picture conversion panicked",
            ))
        })
}

fn in_shared_memory_order(mut picture: meridian_picture::Picture) -> Pixels {
    picture.premultiply();
    for pixel in picture.pixels.as_chunks_mut::<4>().0 {
        let [red, green, blue, alpha] = [pixel[0], pixel[1], pixel[2], pixel[3]];
        let ordered = if cfg!(target_endian = "little") {
            [blue, green, red, alpha]
        } else {
            [alpha, red, green, blue]
        };
        pixel.copy_from_slice(&ordered);
    }
    Pixels {
        width: picture.width,
        height: picture.height,
        stride: picture.width * 4,
        bytes: picture.pixels,
        drawing: picture.drawing,
    }
}
