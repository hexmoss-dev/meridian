//! Pictures read from files: decoded by Meridian's picture loader, each in
//! a sandbox of its own, and handed to the compositor once, for the canvases
//! of the connection to draw for as long as one of them shows the picture.

use std::{
    collections::{HashMap, HashSet, VecDeque},
    fs::File,
    io::{self, Read, Write},
    num::NonZero,
    os::{fd::AsFd, unix::fs::OpenOptionsExt},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
    rc::{Rc, Weak},
    sync::{
        Arc, Condvar, Mutex, OnceLock, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

fn warn_decode_error(context: &str, error: &meridian_picture::LoadError, quiet: bool) {
    static WARNED_LOADER: AtomicBool = AtomicBool::new(false);
    if matches!(error, meridian_picture::LoadError::Loader { .. }) {
        if WARNED_LOADER.swap(true, Ordering::Relaxed) {
            tracing::debug!("cannot decode {context}: {error}");
        } else {
            tracing::warn!("cannot decode {context}: {error}");
        }
        return;
    }
    if quiet {
        tracing::debug!("cannot decode {context}: {error}");
    } else {
        tracing::warn!("cannot decode {context}: {error}");
    }
}

/// Maximum concurrent file picture decodes; lets small viewport thumbnail grids
/// decode in parallel via the warm batch pool while large images still queue in
/// `meridian-picture`.
const MAX_IN_FLIGHT_PICTURES: usize = 8;
const MAX_CACHED_PICTURES: usize = 64;
/// Maximum decoded pixel bytes kept warm across unshown file pictures.
const MAX_CACHED_PICTURES_MEMORY: usize = 64 * 1024 * 1024;
/// Maximum concurrent thumbnail decodes across the warm batch worker pool.
const MAX_IN_FLIGHT_THUMBNAILS: usize = 8;
const MAX_CACHED_THUMBNAILS: usize = 128;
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
const SMALL_WORKER_IDLE_TTL: Duration = Duration::from_secs(15);
const BATCH_STATUS_OK: u32 = 0;
const BATCH_STATUS_ERROR: u32 = 1;
const BATCH_STATUS_UNSUPPORTED: u32 = 2;
const BATCH_MAX_ERROR_BYTES: usize = 512;
const BATCH_READY_MAGIC: [u8; 4] = *b"MBL1";
const EXIT_BAD_ARGUMENT: i32 = 2;
/// Maximum number of in-memory picture decoders running concurrently.
const MAX_IN_FLIGHT_BYTES_PICTURES: usize = 4;
/// Maximum number of unshown decoded in-memory pictures kept warm in LRU cache.
const MAX_CACHED_BYTES_PICTURES: usize = 64;
/// Maximum decoded pixel bytes kept warm across unshown in-memory pictures.
const MAX_CACHED_BYTES_MEMORY: usize = 64 * 1024 * 1024;
/// Maximum cached `Arc` pointer-to-digest entries before pruning dead weak refs.
const MAX_PTR_DIGEST_CACHE: usize = 256;

pub(crate) type BytesKey = (u64, usize);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct PathId(u64);

use meridian_canvas::ImageId;
use rustix::fs::MemfdFlags;
use wayland_client::{
    Connection, Dispatch, QueueHandle,
    protocol::{
        wl_buffer::WlBuffer,
        wl_shm::{self, WlShm},
        wl_shm_pool::WlShmPool,
    },
};
use wayland_protocols::wp::linux_dmabuf::zv1::client::zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1;

use crate::{
    display::{Canvases, Display, Heard, Shared},
    draw,
    image::Handed,
    protocol::meridian_canvas_image_v1::{self, MeridianCanvasImageV1},
};

pub(crate) struct Pictures {
    pub(crate) canvases: Canvases,
    pub(crate) shm: Option<WlShm>,
    pub(crate) dmabuf: Option<ZwpLinuxDmabufV1>,
    pub(crate) handle: QueueHandle<Heard>,
    shared: Weak<Shared>,
    next_path_id: u64,
    path_to_id: HashMap<PathBuf, PathId>,
    id_to_path: HashMap<PathId, (PathBuf, usize)>,
    pictures: PictureCache<PathId, Option<u32>, FileExtra>,
    largest: Option<u32>,
    pub(crate) picturing: HashMap<ImageId, Picturing>,
    next: u32,
    files: Option<Files>,
    thumbnails: PictureCache<(PathId, u32), (), ()>,
    bytes: PictureCache<BytesKey, BytesJob, ()>,
    /// Fast pointer-to-digest cache avoiding repeated hashing of the same `Arc<[u8]>`.
    bytes_ptr_ids: HashMap<usize, (std::sync::Weak<[u8]>, BytesKey)>,
}

type BytesJob = (Arc<[u8]>, Option<u32>);
type DecodedPicture = (ImageId, (u32, u32));

struct PictureCache<K, Q, E> {
    entries: HashMap<K, CacheEntry<E>>,
    queue: VecDeque<(K, Q, bool)>,
    in_flight: usize,
    lru: VecDeque<K>,
    lru_memory: usize,
    max_in_flight: usize,
    max_entries: usize,
    max_memory: Option<usize>,
}

struct CacheEntry<E> {
    shown: usize,
    drawing: bool,
    side: Option<u32>,
    again: Option<meridian_loop::Task>,
    state: DecodeState,
    extra: E,
}

struct LetGo<K, E> {
    removed: Vec<(K, CacheEntry<E>)>,
    needs_pump: bool,
}

impl<K: Eq + std::hash::Hash + Copy, Q, E> PictureCache<K, Q, E> {
    fn new(max_in_flight: usize, max_entries: usize, max_memory: Option<usize>) -> Self {
        Self {
            entries: HashMap::new(),
            queue: VecDeque::new(),
            in_flight: 0,
            lru: VecDeque::new(),
            lru_memory: 0,
            max_in_flight,
            max_entries,
            max_memory,
        }
    }

    fn claim_from_lru(&mut self, key: &K) {
        let Some(entry) = self.entries.get(key) else {
            return;
        };
        let prev_len = self.lru.len();
        self.lru.retain(|cached| cached != key);
        if self.lru.len() < prev_len
            && let DecodeState::Read { memory, .. } = entry.state
        {
            self.lru_memory = self.lru_memory.saturating_sub(memory);
        }
    }

    fn enqueue(&mut self, key: K, job: Q, again: bool) {
        self.queue
            .retain(|(queued, _, queued_again)| !(*queued == key && *queued_again == again));
        self.queue.push_back((key, job, again));
    }

    fn next_to_start(&mut self) -> Option<(K, Q, bool)> {
        while self.in_flight < self.max_in_flight {
            let (key, job, again) = self.queue.pop_front()?;
            let should_start = self.entries.get(&key).is_some_and(|entry| {
                if again {
                    matches!(entry.state, DecodeState::Read { .. })
                } else {
                    matches!(entry.state, DecodeState::Queued)
                }
            });
            if should_start {
                return Some((key, job, again));
            }
        }
        None
    }

    fn mark_started(&mut self, key: &K, task: meridian_loop::Task, again: bool) {
        self.in_flight += 1;
        let Some(entry) = self.entries.get_mut(key) else {
            self.in_flight = self.in_flight.saturating_sub(1);
            return;
        };
        if again {
            if entry.again.replace(task).is_some() {
                self.in_flight = self.in_flight.saturating_sub(1);
            }
        } else {
            entry.state = DecodeState::Reading(task);
        }
    }

    fn let_go(&mut self, key: K) -> LetGo<K, E> {
        let Some(entry) = self.entries.get_mut(&key) else {
            return LetGo {
                removed: Vec::new(),
                needs_pump: false,
            };
        };
        entry.shown = entry.shown.saturating_sub(1);
        if entry.shown > 0 {
            return LetGo {
                removed: Vec::new(),
                needs_pump: false,
            };
        }
        let canceled_again = entry.again.take().is_some();
        let prev_queue_len = self.queue.len();
        self.queue.retain(|(queued, ..)| *queued != key);
        let pruned_again = self.queue.len() < prev_queue_len;
        let mut removed = Vec::new();
        let mut needs_pump = false;
        match entry.state {
            DecodeState::Read { memory, .. } => {
                if canceled_again || pruned_again {
                    entry.side = None;
                }
                if canceled_again {
                    self.in_flight = self.in_flight.saturating_sub(1);
                    needs_pump = true;
                }
                let prev_len = self.lru.len();
                self.lru.retain(|cached| *cached != key);
                if self.lru.len() == prev_len {
                    self.lru_memory = self.lru_memory.saturating_add(memory);
                }
                self.lru.push_back(key);
                self.evict_into(&mut removed);
            }
            DecodeState::Queued | DecodeState::Unreadable => {
                if let Some(entry) = self.entries.remove(&key) {
                    removed.push((key, entry));
                }
            }
            DecodeState::Reading(_) => {
                if let Some(entry) = self.entries.remove(&key) {
                    removed.push((key, entry));
                }
                self.in_flight = self
                    .in_flight
                    .saturating_sub(1 + usize::from(canceled_again));
                needs_pump = true;
            }
        }
        LetGo {
            removed,
            needs_pump,
        }
    }

    fn evict(&mut self) -> Vec<(K, CacheEntry<E>)> {
        let mut removed = Vec::new();
        self.evict_into(&mut removed);
        removed
    }

    fn evict_into(&mut self, removed: &mut Vec<(K, CacheEntry<E>)>) {
        while self.lru.len() > self.max_entries
            || self.max_memory.is_some_and(|cap| self.lru_memory > cap)
        {
            let Some(oldest) = self.lru.pop_front() else {
                self.lru_memory = 0;
                break;
            };
            if self
                .entries
                .get(&oldest)
                .is_some_and(|entry| entry.shown == 0)
                && let Some(entry) = self.entries.remove(&oldest)
            {
                if let DecodeState::Read { memory, .. } = entry.state {
                    self.lru_memory = self.lru_memory.saturating_sub(memory);
                }
                removed.push((oldest, entry));
            }
        }
    }

    fn is_pending(&self, key: &K) -> bool {
        matches!(
            self.entries.get(key).map(|entry| &entry.state),
            Some(DecodeState::Queued | DecodeState::Reading(_))
        )
    }

    fn adjust_lru_memory(
        &mut self,
        key: &K,
        old_memory: usize,
        next_memory: Option<usize>,
    ) -> bool {
        let in_lru =
            self.entries.get(key).is_some_and(|entry| entry.shown == 0) && self.lru.contains(key);
        if in_lru {
            self.lru_memory = self.lru_memory.saturating_sub(old_memory);
            if let Some(added) = next_memory {
                self.lru_memory = self.lru_memory.saturating_add(added);
            }
        }
        in_lru
    }
}

struct Files {
    watch: meridian_files::Watch,
    _source: meridian_loop::Source,
}

#[derive(Default)]
struct FileExtra {
    waiting: Vec<Ready>,
    generation: u64,
    drawn: usize,
    earlier: Vec<(u64, Handed, usize)>,
}

type Ready = Box<dyn FnOnce(bool)>;

pub(crate) struct Picturing {
    pub(crate) object: MeridianCanvasImageV1,
    pub(crate) ready: Box<dyn FnOnce(Option<crate::Image>)>,
}

enum DecodeState {
    Queued,
    Reading(#[expect(dead_code, reason = "held for cancellation on drop")] meridian_loop::Task),
    Read {
        id: ImageId,
        size: (u32, u32),
        memory: usize,
        object: Handed,
    },
    Unreadable,
}

impl DecodeState {
    fn destroy(self) {
        if let Self::Read { object, .. } = self {
            object.destroy();
        }
    }
}

impl Pictures {
    pub(crate) fn new(
        canvases: Canvases,
        (shm, dmabuf): (Option<WlShm>, Option<ZwpLinuxDmabufV1>),
        handle: QueueHandle<Heard>,
        shared: Weak<Shared>,
    ) -> Self {
        Self {
            canvases,
            shm,
            dmabuf,
            handle,
            shared,
            next_path_id: 0,
            path_to_id: HashMap::new(),
            id_to_path: HashMap::new(),
            pictures: PictureCache::new(
                MAX_IN_FLIGHT_PICTURES,
                MAX_CACHED_PICTURES,
                Some(MAX_CACHED_PICTURES_MEMORY),
            ),
            largest: None,
            picturing: HashMap::new(),
            next: 0,
            files: None,
            thumbnails: PictureCache::new(MAX_IN_FLIGHT_THUMBNAILS, MAX_CACHED_THUMBNAILS, None),
            bytes: PictureCache::new(
                MAX_IN_FLIGHT_BYTES_PICTURES,
                MAX_CACHED_BYTES_PICTURES,
                Some(MAX_CACHED_BYTES_MEMORY),
            ),
            bytes_ptr_ids: HashMap::new(),
        }
    }

    fn intern_retain(&mut self, path: &Path) -> PathId {
        if let Some(&id) = self.path_to_id.get(path) {
            if let Some((_, refs)) = self.id_to_path.get_mut(&id) {
                *refs += 1;
            }
            return id;
        }
        let id = PathId(self.next_path_id);
        self.next_path_id += 1;
        let owned = path.to_path_buf();
        self.path_to_id.insert(owned.clone(), id);
        self.id_to_path.insert(id, (owned, 1));
        id
    }

    fn intern_release(&mut self, id: PathId) {
        let remove = if let Some((_, refs)) = self.id_to_path.get_mut(&id) {
            *refs = refs.saturating_sub(1);
            *refs == 0
        } else {
            false
        };
        if remove && let Some((path, _)) = self.id_to_path.remove(&id) {
            self.path_to_id.remove(&path);
        }
    }

    fn path_of(&self, id: PathId) -> Option<&Path> {
        self.id_to_path.get(&id).map(|(path, _)| path.as_path())
    }

    fn shown(&mut self, before: &HashMap<PathId, u64>, now: &HashMap<PathId, u64>) {
        for (&id, &generation) in now {
            let became_shown = if let Some(kept) = self.pictures.entries.get_mut(&id) {
                let was_unshown = kept.shown == 0;
                let was_present = before.contains_key(&id);
                if !was_present {
                    kept.shown += 1;
                }
                if before.get(&id) != Some(&generation) && kept.extra.generation == generation {
                    kept.extra.drawn += 1;
                }
                !was_present && was_unshown
            } else {
                false
            };
            if became_shown {
                self.pictures.claim_from_lru(&id);
            }
        }
        for (&id, &generation) in before {
            if now.get(&id) != Some(&generation) {
                self.undrawn(id, generation);
            }
            if !now.contains_key(&id) {
                self.let_go(id);
            }
        }
    }

    fn undrawn(&mut self, id: PathId, generation: u64) {
        let Some(kept) = self.pictures.entries.get_mut(&id) else {
            return;
        };
        if kept.extra.generation == generation {
            kept.extra.drawn = kept.extra.drawn.saturating_sub(1);
            return;
        }
        let Some(at) = kept
            .extra
            .earlier
            .iter()
            .position(|(earlier, ..)| *earlier == generation)
        else {
            return;
        };
        let surfaces = &mut kept.extra.earlier[at].2;
        *surfaces = surfaces.saturating_sub(1);
        if *surfaces == 0 {
            kept.extra.earlier.remove(at).1.destroy();
        }
    }

    fn let_go(&mut self, id: PathId) {
        let outcome = self.pictures.let_go(id);
        for (removed_id, entry) in outcome.removed {
            self.retire_file_entry(removed_id, entry);
        }
        if outcome.needs_pump {
            self.pump_pictures();
        }
    }

    fn retire_file_entry(&mut self, id: PathId, entry: CacheEntry<FileExtra>) {
        if let Some(files) = &mut self.files
            && let Some((path, _)) = self.id_to_path.get(&id)
        {
            files.watch.forget(path);
        }
        entry.state.destroy();
        for (_, object, _) in entry.extra.earlier {
            object.destroy();
        }
        self.intern_release(id);
    }

    fn enqueue_picture(&mut self, id: PathId, side: Option<u32>, again: bool) {
        self.pictures.enqueue(id, side, again);
        self.pump_pictures();
    }

    fn pump_pictures(&mut self) {
        while let Some((id, side, again)) = self.pictures.next_to_start() {
            let Some(path) = self.path_of(id).map(Path::to_path_buf) else {
                continue;
            };
            let task = self.read(id, path, again, side);
            self.pictures.mark_started(&id, task, again);
        }
    }

    fn shown_thumbnails(&mut self, before: &HashSet<(PathId, u32)>, now: &HashSet<(PathId, u32)>) {
        for &key in now {
            if !before.contains(&key)
                && let Some(kept) = self.thumbnails.entries.get_mut(&key)
            {
                let was_unshown = kept.shown == 0;
                kept.shown += 1;
                if was_unshown {
                    self.thumbnails.claim_from_lru(&key);
                }
            }
        }
        for &key in before {
            if !now.contains(&key) {
                self.let_go_thumbnail(key);
            }
        }
    }

    fn let_go_thumbnail(&mut self, key: (PathId, u32)) {
        let outcome = self.thumbnails.let_go(key);
        for (removed_key, entry) in outcome.removed {
            entry.state.destroy();
            self.intern_release(removed_key.0);
        }
        if outcome.needs_pump {
            self.pump_thumbnails();
        }
    }

    fn pump_thumbnails(&mut self) {
        while let Some((key, (), again)) = self.thumbnails.next_to_start() {
            let Some(path) = self.path_of(key.0).map(Path::to_path_buf) else {
                continue;
            };
            let task = self.read_thumbnail(key.0, path, key.1);
            self.thumbnails.mark_started(&key, task, again);
        }
    }

    fn read_thumbnail(&self, id: PathId, path: PathBuf, max_side: u32) -> meridian_loop::Task {
        let shared = self.shared.clone();
        meridian_loop::Task::start(async move {
            let decoded = decode(&path, Some(max_side), Some(max_side)).await;
            let Some(shared) = shared.upgrade() else {
                return;
            };
            {
                let mut pictures = shared.pictures.borrow_mut();
                pictures.thumbnails.in_flight = pictures.thumbnails.in_flight.saturating_sub(1);
                let key = (id, max_side);
                if pictures.thumbnails.entries.contains_key(&key) {
                    let state = match decoded {
                        Ok(pixels) => match pictures.hand_over(&path, &pixels) {
                            Ok(state) => state,
                            Err(error) => {
                                tracing::debug!(
                                    "cannot hand thumbnail {} over: {error}",
                                    path.display()
                                );
                                DecodeState::Unreadable
                            }
                        },
                        Err(error) => {
                            warn_decode_error(
                                &format!("thumbnail {}", path.display()),
                                &error,
                                true,
                            );
                            DecodeState::Unreadable
                        }
                    };
                    if let Some(kept) = pictures.thumbnails.entries.get_mut(&key) {
                        kept.state = state;
                    }
                }
                pictures.pump_thumbnails();
            }
            shared.heard.borrow_mut().changed = true;
            let display = Display(shared);
            display.flush();
            display.tell();
        })
    }

    fn request_thumbnail_key(
        &mut self,
        path: &Path,
        max_side: u32,
    ) -> Option<((PathId, u32), Option<DecodedPicture>)> {
        let side = max_side.max(1);
        let key = if let Some(&id) = self.path_to_id.get(path)
            && self.thumbnails.entries.contains_key(&(id, side))
        {
            (id, side)
        } else {
            if self.shm.is_none() && matches!(self.canvases, Canvases::Compositor(_)) {
                return None;
            }
            let id = self.intern_retain(path);
            let key = (id, side);
            self.thumbnails.entries.insert(
                key,
                CacheEntry {
                    shown: 0,
                    drawing: false,
                    side: None,
                    again: None,
                    state: DecodeState::Queued,
                    extra: (),
                },
            );
            self.thumbnails.enqueue(key, (), false);
            self.pump_thumbnails();
            key
        };
        let decoded = match self.thumbnails.entries.get(&key)?.state {
            DecodeState::Read { id, size, .. } => Some((id, size)),
            DecodeState::Queued | DecodeState::Reading(_) | DecodeState::Unreadable => None,
        };
        Some((key, decoded))
    }

    fn bytes_key(&mut self, bytes: &Arc<[u8]>) -> BytesKey {
        let ptr = Arc::as_ptr(bytes).cast::<()>() as usize;
        if let Some((weak, key)) = self.bytes_ptr_ids.get(&ptr)
            && weak.upgrade().is_some_and(|live| Arc::ptr_eq(&live, bytes))
        {
            return *key;
        }
        if self.bytes_ptr_ids.len() >= MAX_PTR_DIGEST_CACHE {
            self.bytes_ptr_ids
                .retain(|_, (weak, _)| weak.strong_count() > 0);
        }
        let key = (bytes_digest(bytes), bytes.len());
        self.bytes_ptr_ids.insert(ptr, (Arc::downgrade(bytes), key));
        key
    }

    fn shown_bytes(&mut self, before: &HashSet<BytesKey>, now: &HashSet<BytesKey>) {
        for &key in now {
            if !before.contains(&key)
                && let Some(kept) = self.bytes.entries.get_mut(&key)
            {
                let was_unshown = kept.shown == 0;
                kept.shown += 1;
                if was_unshown {
                    self.bytes.claim_from_lru(&key);
                }
            }
        }
        for &key in before {
            if !now.contains(&key) {
                self.let_go_bytes(key);
            }
        }
    }

    fn let_go_bytes(&mut self, key: BytesKey) {
        let outcome = self.bytes.let_go(key);
        for (_, entry) in outcome.removed {
            entry.state.destroy();
        }
        if outcome.needs_pump {
            self.pump_bytes_queue();
        }
    }

    fn enqueue_bytes(&mut self, key: BytesKey, bytes: Arc<[u8]>, side: Option<u32>, again: bool) {
        self.bytes.enqueue(key, (bytes, side), again);
        self.pump_bytes_queue();
    }

    fn pump_bytes_queue(&mut self) {
        while let Some((key, (bytes, side), again)) = self.bytes.next_to_start() {
            let task = self.read_bytes(key, bytes, side, again);
            self.bytes.mark_started(&key, task, again);
        }
    }

    fn read_bytes(
        &self,
        key: BytesKey,
        bytes: Arc<[u8]>,
        side: Option<u32>,
        again: bool,
    ) -> meridian_loop::Task {
        let (shared, largest) = (self.shared.clone(), self.largest);
        meridian_loop::Task::start(async move {
            let decoded = decode_bytes(bytes, largest, side).await;
            let Some(shared) = shared.upgrade() else {
                return;
            };
            {
                let mut pictures = shared.pictures.borrow_mut();
                pictures.bytes.in_flight = pictures.bytes.in_flight.saturating_sub(1);
                pictures.finish_bytes_decode(key, decoded, again);
                pictures.pump_bytes_queue();
            }
            shared.heard.borrow_mut().changed = true;
            let display = Display(shared);
            display.flush();
            display.tell();
        })
    }

    fn finish_bytes_decode(
        &mut self,
        key: BytesKey,
        decoded: Result<Pixels, meridian_picture::LoadError>,
        again: bool,
    ) {
        if !self.bytes.entries.contains_key(&key) {
            return;
        }
        let drawing = decoded.as_ref().is_ok_and(|pixels| pixels.drawing);
        let label = PathBuf::from(format!("memory:{:016x}", key.0));
        let next = match decoded {
            Ok(pixels) => match self.hand_over(&label, &pixels) {
                Ok(state) => state,
                Err(error) => {
                    tracing::warn!("cannot hand memory image {:016x} over: {error}", key.0);
                    DecodeState::Unreadable
                }
            },
            Err(error) => {
                warn_decode_error(&format!("memory image {:016x}", key.0), &error, false);
                DecodeState::Unreadable
            }
        };
        let Some(kept) = self.bytes.entries.get_mut(&key) else {
            next.destroy();
            return;
        };
        if again {
            kept.again = None;
            if !matches!(next, DecodeState::Read { .. }) {
                return;
            }
        }
        let next_memory = match next {
            DecodeState::Read { memory, .. } => {
                kept.drawing = drawing;
                Some(memory)
            }
            _ => None,
        };
        let old = std::mem::replace(&mut kept.state, next);
        if let DecodeState::Read {
            memory: old_memory,
            object,
            ..
        } = old
        {
            object.destroy();
            if self.bytes.adjust_lru_memory(&key, old_memory, next_memory) {
                for (_, entry) in self.bytes.evict() {
                    entry.state.destroy();
                }
            }
        }
    }

    fn request_bytes(
        &mut self,
        bytes: &Arc<[u8]>,
        room: (f32, f32),
        covering: bool,
    ) -> (BytesKey, Option<DecodedPicture>) {
        let key = self.bytes_key(bytes);
        if !self.bytes.entries.contains_key(&key) {
            if self.shm.is_none() && matches!(self.canvases, Canvases::Compositor(_)) {
                return (key, None);
            }
            let side = drawn_side(None, room, covering);
            self.bytes.entries.insert(
                key,
                CacheEntry {
                    shown: 0,
                    drawing: false,
                    side,
                    again: None,
                    state: DecodeState::Queued,
                    extra: (),
                },
            );
            self.enqueue_bytes(key, Arc::clone(bytes), side, false);
        }
        let Some(kept) = self.bytes.entries.get_mut(&key) else {
            return (key, None);
        };
        let (id, size) = match kept.state {
            DecodeState::Read { id, size, .. } => (id, size),
            DecodeState::Queued | DecodeState::Reading(_) | DecodeState::Unreadable => {
                return (key, None);
            }
        };
        let asked = kept.side.unwrap_or(size.0.max(size.1));
        if kept.drawing
            && kept.again.is_none()
            && let Some(wanted) =
                drawn_side(Some(size), room, covering).filter(|&wanted| wanted > asked)
        {
            kept.side = Some(wanted);
            self.enqueue_bytes(key, Arc::clone(bytes), Some(wanted), true);
        }
        (key, Some((id, size)))
    }

    fn changed(&mut self, path: &Path) {
        let Some(&id) = self.path_to_id.get(path) else {
            return;
        };
        let Some(kept) = self.pictures.entries.get(&id) else {
            return;
        };
        if kept.shown == 0 {
            let cancelled = usize::from(matches!(kept.state, DecodeState::Reading(_)))
                + usize::from(kept.again.is_some());
            self.pictures.claim_from_lru(&id);
            self.pictures.queue.retain(|&(queued, ..)| queued != id);
            if let Some(entry) = self.pictures.entries.remove(&id) {
                self.retire_file_entry(id, entry);
            }
            if cancelled > 0 {
                self.pictures.in_flight = self.pictures.in_flight.saturating_sub(cancelled);
                self.pump_pictures();
            }
            return;
        }
        let read = matches!(kept.state, DecodeState::Read { .. });
        let side = kept.side;
        if let Some(kept) = self.pictures.entries.get_mut(&id) {
            if !read {
                let was_reading = matches!(kept.state, DecodeState::Reading(_));
                kept.state = DecodeState::Queued;
                if was_reading {
                    self.pictures.in_flight = self.pictures.in_flight.saturating_sub(1);
                }
            } else if kept.again.take().is_some() {
                self.pictures.in_flight = self.pictures.in_flight.saturating_sub(1);
            }
        }
        self.enqueue_picture(id, side, read);
    }

    fn read(
        &self,
        id: PathId,
        path: PathBuf,
        again: bool,
        side: Option<u32>,
    ) -> meridian_loop::Task {
        let (shared, largest) = (self.shared.clone(), self.largest);
        meridian_loop::Task::start(async move {
            let decoded = decode(&path, largest, side).await;
            let Some(shared) = shared.upgrade() else {
                return;
            };
            let (read, waiting) = shared
                .pictures
                .borrow_mut()
                .decoded(id, &path, decoded, again);
            shared.heard.borrow_mut().changed = true;
            let display = Display(shared);
            display.flush();
            for ready in waiting {
                ready(read);
            }
            display.tell();
        })
    }

    fn decoded(
        &mut self,
        id: PathId,
        path: &Path,
        decoded: Result<Pixels, meridian_picture::LoadError>,
        again: bool,
    ) -> (bool, Vec<Ready>) {
        self.pictures.in_flight = self.pictures.in_flight.saturating_sub(1);
        if !self.pictures.entries.contains_key(&id) {
            self.pump_pictures();
            return (false, Vec::new());
        }
        let drawing = decoded.as_ref().is_ok_and(|pixels| pixels.drawing);
        let picture = match decoded {
            Ok(pixels) => match self.hand_over(path, &pixels) {
                Ok(picture) => picture,
                Err(error) => {
                    tracing::warn!("cannot hand {} over: {error}", path.display());
                    DecodeState::Unreadable
                }
            },
            Err(error) => {
                warn_decode_error(&path.display().to_string(), &error, false);
                DecodeState::Unreadable
            }
        };
        let (read, waiting) = self.apply_decoded(id, picture, drawing, again);
        self.pump_pictures();
        (read, waiting)
    }

    fn apply_decoded(
        &mut self,
        id: PathId,
        picture: DecodeState,
        drawing: bool,
        again: bool,
    ) -> (bool, Vec<Ready>) {
        let read = matches!(picture, DecodeState::Read { .. });
        let Some(kept) = self.pictures.entries.get_mut(&id) else {
            picture.destroy();
            return (false, Vec::new());
        };
        if read {
            kept.drawing = drawing;
        }
        if !again {
            kept.state = picture;
            return (read, std::mem::take(&mut kept.extra.waiting));
        }
        kept.again = None;
        if !read {
            return (false, Vec::new());
        }
        let next_memory = match picture {
            DecodeState::Read { memory, .. } => Some(memory),
            _ => None,
        };
        let old_memory = if let DecodeState::Read { object, memory, .. } =
            std::mem::replace(&mut kept.state, picture)
        {
            if kept.extra.drawn > 0 {
                kept.extra
                    .earlier
                    .push((kept.extra.generation, object, kept.extra.drawn));
            } else {
                object.destroy();
            }
            Some(memory)
        } else {
            None
        };
        kept.extra.generation += 1;
        kept.extra.drawn = 0;
        if let Some(old_memory) = old_memory
            && self
                .pictures
                .adjust_lru_memory(&id, old_memory, next_memory)
        {
            for (evicted_id, entry) in self.pictures.evict() {
                self.retire_file_entry(evicted_id, entry);
            }
        }
        (true, Vec::new())
    }

    fn ensure_kept(&mut self, path: &Path, side: Option<u32>) -> PathId {
        if let Some(&id) = self.path_to_id.get(path)
            && self.pictures.entries.contains_key(&id)
        {
            return id;
        }
        let unreadable = self.shm.is_none() && matches!(self.canvases, Canvases::Compositor(_));
        let state = if unreadable {
            tracing::warn!("cannot hand {} over without wl_shm", path.display());
            DecodeState::Unreadable
        } else {
            DecodeState::Queued
        };
        let id = self.intern_retain(path);
        self.pictures.entries.insert(
            id,
            CacheEntry {
                shown: 0,
                drawing: false,
                side,
                again: None,
                state,
                extra: FileExtra::default(),
            },
        );
        if !unreadable {
            self.follow(path);
            self.enqueue_picture(id, side, false);
        }
        id
    }

    fn read_ahead(
        &mut self,
        path: &Path,
        ready: impl FnOnce(bool) + 'static,
    ) -> (PathId, Option<(bool, impl FnOnce(bool) + 'static)>) {
        let id = self.ensure_kept(path, None);
        self.pictures.claim_from_lru(&id);
        let kept = self.pictures.entries.get_mut(&id).expect("kept");
        kept.shown += 1;
        let immediate = match kept.state {
            DecodeState::Queued | DecodeState::Reading(_) => {
                kept.extra.waiting.push(Box::new(ready));
                None
            }
            DecodeState::Read { .. } => Some((true, ready)),
            DecodeState::Unreadable => Some((false, ready)),
        };
        (id, immediate)
    }

    fn request_picture(
        &mut self,
        path: &Path,
        room: (f32, f32),
        covering: bool,
    ) -> (PathId, u64, Option<DecodedPicture>) {
        let id = self.ensure_kept(path, drawn_side(None, room, covering));
        let kept = self.pictures.entries.get_mut(&id).expect("kept");
        let generation = kept.extra.generation;
        let (image_id, size) = match kept.state {
            DecodeState::Read { id, size, .. } => (id, size),
            DecodeState::Queued | DecodeState::Reading(_) | DecodeState::Unreadable => {
                return (id, generation, None);
            }
        };
        let asked = kept.side.unwrap_or(size.0.max(size.1));
        if kept.drawing
            && kept.again.is_none()
            && let Some(wanted) =
                drawn_side(Some(size), room, covering).filter(|&wanted| wanted > asked)
        {
            kept.side = Some(wanted);
            self.enqueue_picture(id, Some(wanted), true);
        }
        (id, generation, Some((image_id, size)))
    }

    fn follow(&mut self, path: &Path) {
        if self.files.is_none() {
            self.files = self.start_following();
        }
        if let Some(files) = &mut self.files
            && let Err(error) = files.watch.file(path)
        {
            tracing::debug!("{} is not watched: {error}", path.display());
        }
    }

    fn start_following(&self) -> Option<Files> {
        let watch = meridian_files::Watch::new()
            .inspect_err(|error| tracing::debug!("pictures' files are not watched: {error}"))
            .ok()?;
        let waited = watch
            .as_fd()
            .try_clone_to_owned()
            .inspect_err(|error| tracing::debug!("pictures' files are not watched: {error}"))
            .ok()?;
        let shared = self.shared.clone();
        let source = meridian_loop::readable(waited, move || {
            // The source goes with the watch, before what it is in.
            if let Some(shared) = shared.upgrade() {
                let mut pictures = shared.pictures.borrow_mut();
                let changed = pictures
                    .files
                    .as_mut()
                    .map(|files| files.watch.changes())
                    .unwrap_or_default();
                for path in changed.iter().filter(|path| path.exists()) {
                    pictures.changed(path);
                }
            }
            true
        })
        .inspect_err(|error| tracing::debug!("pictures' files are not watched: {error}"))
        .ok()?;
        Some(Files {
            watch,
            _source: source,
        })
    }

    pub(crate) fn next_handle(&mut self) -> io::Result<ImageId> {
        let next = self
            .next
            .checked_add(1)
            .ok_or_else(|| io::Error::other("no image handles are left"))?;
        Ok(ImageId(std::mem::replace(&mut self.next, next)))
    }

    fn hand_over(&mut self, path: &Path, pixels: &Pixels) -> io::Result<DecodeState> {
        let (width, height, stride) = (pixels.width, pixels.height, pixels.stride);
        let manager = match &self.canvases {
            Canvases::Compositor(manager) => manager.clone(),
            #[cfg(feature = "own-drawing")]
            Canvases::Own(drawing) => {
                let drawing = Rc::clone(drawing);
                let id = self.next_handle()?;
                drawing
                    .image(id.0, (width, height), stride, &pixels.bytes)
                    .map_err(|error| io::Error::other(error.to_string()))?;
                return Ok(DecodeState::Read {
                    id,
                    size: (width, height),
                    memory: pixels.bytes.len(),
                    object: Handed::Own {
                        id: id.0,
                        drawing: Rc::downgrade(&drawing),
                        released: std::cell::RefCell::new(None),
                    },
                });
            }
        };
        let buffer = self.shm_buffer("picture", width, height, stride, &pixels.bytes)?;
        let id = self.next_handle()?;
        let object = manager.create_image(id.0, &buffer, &self.handle, path.to_owned());
        buffer.destroy();
        Ok(DecodeState::Read {
            id,
            size: (width, height),
            memory: pixels.bytes.len(),
            object: Handed::Compositor(object),
        })
    }

    pub(crate) fn shm_buffer(
        &self,
        name: &str,
        width: u32,
        height: u32,
        stride: u32,
        pixels: &[u8],
    ) -> io::Result<WlBuffer> {
        let shm = self
            .shm
            .as_ref()
            .ok_or_else(|| io::Error::other("no wl_shm"))?;
        let (shown_width, shown_height, row, length) =
            crate::image::validate_shm_geometry(width, height, stride)?;
        let min_bytes = (u64::from(height - 1) * u64::from(stride) + u64::from(width) * 4) as usize;
        if pixels.len() < min_bytes {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!(
                    "pixel buffer too short: {} bytes for {width}x{height} stride {stride}",
                    pixels.len()
                ),
            ));
        }
        let mut file = File::from(rustix::fs::memfd_create(name, MemfdFlags::CLOEXEC)?);
        file.set_len(length.unsigned_abs().into())?;
        // The last row can stop short of the stride.
        file.write_all(&pixels[..pixels.len().min(length.unsigned_abs() as usize)])?;
        let pool = shm.create_pool(file.as_fd(), length, &self.handle, ());
        let buffer = pool.create_buffer(
            0,
            shown_width,
            shown_height,
            row,
            wl_shm::Format::Argb8888,
            &self.handle,
            (),
        );
        pool.destroy();
        Ok(buffer)
    }
}

impl draw::Pictures for Pictures {
    fn picture(
        &mut self,
        path: &Path,
        room: (f32, f32),
        covering: bool,
    ) -> Option<(ImageId, (u32, u32))> {
        self.request_picture(path, room, covering).2
    }

    fn thumbnail(&mut self, path: &Path, max_side: u32) -> Option<(ImageId, (u32, u32))> {
        self.request_thumbnail_key(path, max_side)
            .and_then(|(_, decoded)| decoded)
    }

    fn picture_bytes(
        &mut self,
        bytes: &Arc<[u8]>,
        room: (f32, f32),
        covering: bool,
    ) -> Option<(ImageId, (u32, u32))> {
        self.request_bytes(bytes, room, covering).1
    }
}

fn bytes_digest(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for &byte in bytes {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

fn drawn_side(size: Option<(u32, u32)>, room: (f32, f32), covering: bool) -> Option<u32> {
    let longest = match size {
        Some((width, height)) if width > 0 && height > 0 => {
            let (width, height) = (width as f32, height as f32);
            let (across, down) = (room.0 / width, room.1 / height);
            let scale = if covering {
                across.max(down)
            } else {
                across.min(down)
            };
            width.max(height) * scale
        }
        _ => room.0.max(room.1),
    };
    (longest.round() >= 1.0).then(|| longest.round().min(u32::MAX as f32) as u32)
}

/// A picture read ahead of a surface showing it, kept read for as long as
/// this is held.
pub struct KeptPicture {
    id: PathId,
    shared: Weak<Shared>,
}

impl Display {
    /// Reads the picture in the file at `path` ahead of showing it, and
    /// tells `ready` whether it could be read once it is: at once, when it
    /// was read before. It stays read while what this returns is held, so
    /// a view showing it shows it from its first frame.
    pub fn read_picture(&self, path: &Path, ready: impl FnOnce(bool) + 'static) -> KeptPicture {
        let (id, read) = self.0.pictures.borrow_mut().read_ahead(path, ready);
        self.flush();
        if let Some((read, ready)) = read {
            ready(read);
        }
        KeptPicture {
            id,
            shared: Rc::downgrade(&self.0),
        }
    }
}

impl Display {
    /// Has every picture read from now on decoded at most `largest` pixels
    /// a side, scaled down by its loader: for a program that shows
    /// pictures others name, as large as they may be.
    pub fn limit_pictures(&self, largest: u32) {
        self.0.pictures.borrow_mut().largest = Some(largest);
    }
}

impl Display {
    /// How many pixels across and down the picture in the file at `path`
    /// is, once it is read, while a surface shows it or it is kept read.
    pub fn picture_size(&self, path: &Path) -> Option<(u32, u32)> {
        let pictures = self.0.pictures.borrow();
        let &id = pictures.path_to_id.get(path)?;
        match pictures.pictures.entries.get(&id)?.state {
            DecodeState::Read { size, .. } => Some(size),
            DecodeState::Queued | DecodeState::Reading(_) | DecodeState::Unreadable => None,
        }
    }
}

impl Drop for KeptPicture {
    fn drop(&mut self) {
        if let Some(shared) = self.shared.upgrade() {
            shared.pictures.borrow_mut().let_go(self.id);
        }
    }
}

struct Pixels {
    width: u32,
    height: u32,
    stride: u32,
    bytes: Vec<u8>,
    drawing: bool,
}

async fn decode(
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

const fn is_small_request(largest: Option<u32>, side: Option<u32>) -> bool {
    matches!(side, Some(side) if side <= SMALL_PICTURE_MAX_SIDE)
        || matches!(largest, Some(largest) if largest <= SMALL_PICTURE_MAX_SIDE)
}

enum BatchOutcome {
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

impl BatchWorker {
    fn spawn(loader: &Path) -> Result<Self, SpawnError> {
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
        match stdout.read_exact(&mut magic) {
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
            Err(_) => {
                drop(stdin);
                drop(stdout);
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
        self.stdout.read_exact(&mut pixels)?;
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
    ) -> io::Result<BatchOutcome> {
        self.write_request(data, largest, side)?;
        let mut reply = [0_u8; 20];
        self.stdout.read_exact(&mut reply)?;
        let word = |at: usize| {
            u32::from_le_bytes([reply[at], reply[at + 1], reply[at + 2], reply[at + 3]])
        };
        let (status, width, height, drawing, payload_len) =
            (word(0), word(4), word(8), word(12), word(16) as usize);
        self.jobs += 1;
        self.last_used = Instant::now();
        match status {
            BATCH_STATUS_OK => self.read_ok_payload(width, height, drawing, payload_len),
            BATCH_STATUS_ERROR => {
                if payload_len > BATCH_MAX_ERROR_BYTES {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "oversized batch error detail",
                    ));
                }
                let mut detail = vec![0_u8; payload_len];
                self.stdout.read_exact(&mut detail)?;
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

struct BatchPool {
    loader: PathBuf,
    give_back: async_channel::Sender<()>,
    wait: async_channel::Receiver<()>,
    idle: Arc<IdleState>,
    unsupported: AtomicBool,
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
    fn new(loader: PathBuf, idle_ttl: Duration) -> Self {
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
            unsupported: AtomicBool::new(false),
        }
    }

    fn global() -> &'static Self {
        static POOL: OnceLock<BatchPool> = OnceLock::new();
        POOL.get_or_init(|| Self::new(meridian_picture::loader().clone(), SMALL_WORKER_IDLE_TTL))
    }

    #[cfg(test)]
    fn idle_count(&self) -> usize {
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

    fn decode_file(&self, path: &Path, largest: Option<u32>, side: Option<u32>) -> BatchOutcome {
        if self.unsupported.load(Ordering::Relaxed) {
            return BatchOutcome::Fallback;
        }
        let data = match read_small_regular_file(path) {
            Ok(Some(data)) => data,
            Ok(None) => return BatchOutcome::Fallback,
            Err(error) => return BatchOutcome::Error(error),
        };
        if let Some(mut worker) = self.take_idle() {
            if let Ok(outcome) = worker.exchange(&data, largest, side) {
                self.put_idle(worker);
                return outcome;
            }
            worker.broken = true;
        }
        let mut worker = match BatchWorker::spawn(&self.loader) {
            Ok(worker) => worker,
            Err(SpawnError::Unsupported) => {
                self.unsupported.store(true, Ordering::Relaxed);
                return BatchOutcome::Fallback;
            }
            Err(SpawnError::Failed) => return BatchOutcome::Fallback,
        };
        if let Ok(outcome) = worker.exchange(&data, largest, side) {
            self.put_idle(worker);
            outcome
        } else {
            worker.broken = true;
            BatchOutcome::Fallback
        }
    }
}

fn read_small_regular_file(path: &Path) -> Result<Option<Vec<u8>>, meridian_picture::LoadError> {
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

async fn decode_bytes(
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

#[derive(Default)]
pub(crate) struct Shown {
    paths: HashMap<PathId, u64>,
    thumbnails: HashSet<(PathId, u32)>,
    bytes: HashSet<BytesKey>,
    asked_paths: HashMap<PathId, u64>,
    asked_thumbnails: HashSet<(PathId, u32)>,
    asked_bytes: HashSet<BytesKey>,
    paths_changed: bool,
    thumbnails_changed: bool,
    bytes_changed: bool,
    shared: Weak<Shared>,
}

pub(crate) struct Asking<'a> {
    pictures: &'a mut Pictures,
    shown: &'a mut Shown,
}

impl draw::Pictures for Asking<'_> {
    fn picture(
        &mut self,
        path: &Path,
        room: (f32, f32),
        covering: bool,
    ) -> Option<(ImageId, (u32, u32))> {
        let (id, generation, picture) = self.pictures.request_picture(path, room, covering);
        if let std::collections::hash_map::Entry::Vacant(entry) = self.shown.asked_paths.entry(id) {
            entry.insert(generation);
            if self.shown.paths.get(&id) != Some(&generation) {
                self.shown.paths_changed = true;
            }
        }
        picture
    }

    fn thumbnail(&mut self, path: &Path, max_side: u32) -> Option<(ImageId, (u32, u32))> {
        let (key, picture) = self.pictures.request_thumbnail_key(path, max_side)?;
        if self.shown.asked_thumbnails.insert(key) && !self.shown.thumbnails.contains(&key) {
            self.shown.thumbnails_changed = true;
        }
        picture
    }

    fn picture_bytes(
        &mut self,
        bytes: &Arc<[u8]>,
        room: (f32, f32),
        covering: bool,
    ) -> Option<(ImageId, (u32, u32))> {
        let (key, picture) = self.pictures.request_bytes(bytes, room, covering);
        if self.shown.asked_bytes.insert(key) && !self.shown.bytes.contains(&key) {
            self.shown.bytes_changed = true;
        }
        picture
    }
}

impl Asking<'_> {
    pub(crate) fn finish(mut self, display: &Display) {
        let non_empty = self.commit();
        if non_empty && self.shown.shared.strong_count() == 0 {
            self.shown.shared = Rc::downgrade(&display.0);
        }
    }

    fn commit(&mut self) -> bool {
        if self.shown.paths_changed || self.shown.asked_paths.len() != self.shown.paths.len() {
            self.pictures
                .shown(&self.shown.paths, &self.shown.asked_paths);
            std::mem::swap(&mut self.shown.paths, &mut self.shown.asked_paths);
        }
        if self.shown.thumbnails_changed
            || self.shown.asked_thumbnails.len() != self.shown.thumbnails.len()
        {
            self.pictures
                .shown_thumbnails(&self.shown.thumbnails, &self.shown.asked_thumbnails);
            std::mem::swap(&mut self.shown.thumbnails, &mut self.shown.asked_thumbnails);
        }
        if self.shown.bytes_changed || self.shown.asked_bytes.len() != self.shown.bytes.len() {
            self.pictures
                .shown_bytes(&self.shown.bytes, &self.shown.asked_bytes);
            std::mem::swap(&mut self.shown.bytes, &mut self.shown.asked_bytes);
        }
        !self.shown.paths.is_empty()
            || !self.shown.thumbnails.is_empty()
            || !self.shown.bytes.is_empty()
    }
}

impl Shown {
    pub(crate) fn reset_asked(&mut self) {
        self.asked_paths.clear();
        self.asked_thumbnails.clear();
        self.asked_bytes.clear();
        self.paths_changed = false;
        self.thumbnails_changed = false;
        self.bytes_changed = false;
    }

    pub(crate) fn ask_more<'a>(&'a mut self, pictures: &'a mut Pictures) -> Asking<'a> {
        Asking {
            pictures,
            shown: self,
        }
    }

    #[cfg(test)]
    pub(crate) fn begin<'a>(&'a mut self, pictures: &'a mut Pictures) -> Asking<'a> {
        self.reset_asked();
        self.ask_more(pictures)
    }

    pub(crate) fn preload_picture(
        &mut self,
        pictures: &mut Pictures,
        display: &Display,
        path: &Path,
        room: (f32, f32),
        covering: bool,
    ) -> Option<(ImageId, (u32, u32))> {
        let (id, generation, picture) = pictures.request_picture(path, room, covering);
        if self.paths.get(&id) != Some(&generation) {
            let previous = self.paths.insert(id, generation);
            if let Some(prev_gen) = previous {
                pictures.undrawn(id, prev_gen);
                if let Some(kept) = pictures.pictures.entries.get_mut(&id)
                    && kept.extra.generation == generation
                {
                    kept.extra.drawn += 1;
                }
            } else if let Some(kept) = pictures.pictures.entries.get_mut(&id) {
                let was_unshown = kept.shown == 0;
                kept.shown += 1;
                if kept.extra.generation == generation {
                    kept.extra.drawn += 1;
                }
                if was_unshown {
                    pictures.pictures.claim_from_lru(&id);
                }
            }
            if self.shared.strong_count() == 0 {
                self.shared = Rc::downgrade(&display.0);
            }
        }
        picture
    }
}

impl Shown {
    pub(crate) fn read(&self, display: &Display) -> bool {
        let pictures = display.shared().pictures.borrow();
        let full = self
            .paths
            .keys()
            .all(|id| !pictures.pictures.is_pending(id));
        let thumbs = self
            .thumbnails
            .iter()
            .all(|key| !pictures.thumbnails.is_pending(key));
        let bytes = self.bytes.iter().all(|key| !pictures.bytes.is_pending(key));
        full && thumbs && bytes
    }
}

impl Drop for Shown {
    fn drop(&mut self) {
        if self.paths.is_empty() && self.thumbnails.is_empty() && self.bytes.is_empty() {
            return;
        }
        if let Some(shared) = self.shared.upgrade() {
            let mut pictures = shared.pictures.borrow_mut();
            pictures.shown(&self.paths, &HashMap::new());
            pictures.shown_thumbnails(&self.thumbnails, &HashSet::new());
            pictures.shown_bytes(&self.bytes, &HashSet::new());
        }
    }
}

#[cfg(test)]
impl Pictures {
    pub(crate) fn insert_test_read(
        &mut self,
        connection: &Connection,
        path: &Path,
        size: (u32, u32),
    ) {
        let _ = tests::insert_read_picture(
            self,
            connection,
            path,
            size,
            (size.0 as usize) * (size.1 as usize) * 4,
            false,
        );
    }

    pub(crate) fn shown_count(&self, path: &Path) -> usize {
        self.path_to_id
            .get(path)
            .and_then(|id| self.pictures.entries.get(id))
            .map_or(0, |entry| entry.shown)
    }

    pub(crate) fn has_entry(&self, path: &Path) -> bool {
        self.path_to_id
            .get(path)
            .is_some_and(|id| self.pictures.entries.contains_key(id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_is_read_premultiplied_in_the_order_shared_memory_takes() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("half.png");
        let file = std::fs::File::create(&path).unwrap();
        let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), 3, 2);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder
            .write_header()
            .and_then(|mut writer| writer.write_image_data(&[0xFF, 0x80, 0x00, 0x80].repeat(6)))
            .unwrap();
        let pixels = zbus::block_on(decode(&path, None, None)).unwrap();
        assert_eq!((pixels.width, pixels.height), (3, 2));
        let pixel = &pixels.bytes[..4];
        let expected: [u8; 4] = if cfg!(target_endian = "little") {
            [0x00, 0x40, 0x80, 0x80]
        } else {
            [0x80, 0x80, 0x40, 0x00]
        };
        for (channel, expected) in pixel.iter().zip(expected) {
            assert!(channel.abs_diff(expected) <= 1, "{pixel:02x?}");
        }
    }

    #[test]
    fn a_picture_is_decoded_within_its_limit_and_from_files_alone() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("wide.png");
        let file = std::fs::File::create(&path).unwrap();
        let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), 200, 100);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder
            .write_header()
            .and_then(|mut writer| writer.write_image_data(&[0xFF; 4].repeat(200 * 100)))
            .unwrap();
        let pixels = zbus::block_on(decode(&path, Some(32), None)).unwrap();
        assert_eq!((pixels.width, pixels.height, pixels.stride), (32, 16, 128));
        let pipe = directory.path().join("pipe.png");
        rustix::fs::mkfifoat(
            rustix::fs::CWD,
            &pipe,
            rustix::fs::Mode::from_raw_mode(0o600),
        )
        .unwrap();
        assert!(matches!(
            zbus::block_on(decode(&pipe, Some(32), None)),
            Err(meridian_picture::LoadError::NotFile)
        ));
    }

    #[test]
    fn picture_bytes_decodes_in_memory_without_disk_file_and_enforces_limit() {
        let mut png_bytes = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut png_bytes, 40, 20);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            encoder
                .write_header()
                .and_then(|mut writer| {
                    writer.write_image_data(&[0xFF, 0x00, 0x80, 0xFF].repeat(800))
                })
                .unwrap();
        }
        let pixels = zbus::block_on(decode_bytes(Arc::from(png_bytes), Some(20), None)).unwrap();
        assert_eq!((pixels.width, pixels.height, pixels.stride), (20, 10, 80));

        // Corrupt bytes return an error without panicking.
        assert!(zbus::block_on(decode_bytes(Arc::from(&b"not an image"[..]), None, None)).is_err());

        // Oversized input is rejected before invoking the loader.
        let oversized: Arc<[u8]> = vec![0_u8; 64 * 1024 * 1024 + 1].into();
        assert!(matches!(
            zbus::block_on(decode_bytes(oversized, None, None)),
            Err(meridian_picture::LoadError::Refused(_))
        ));
    }

    fn test_pictures() -> (meridian_loop::Loop, Connection, Pictures) {
        use wayland_client::Proxy;

        let event_loop = meridian_loop::Loop::new().expect("event loop");
        let (client, _server) = std::os::unix::net::UnixStream::pair().expect("socket pair");
        let connection = Connection::from_socket(client).expect("wayland connection");
        let weak = connection.backend().downgrade();
        let canvases = Canvases::Compositor(
            crate::protocol::meridian_canvas_manager_v1::MeridianCanvasManagerV1::inert(
                weak.clone(),
            ),
        );
        let shm = Some(WlShm::inert(weak));
        let queue = connection.new_event_queue::<Heard>();
        let pictures = Pictures::new(canvases, (shm, None), queue.handle(), Weak::new());
        (event_loop, connection, pictures)
    }

    fn insert_read_vector(
        pictures: &mut Pictures,
        connection: &Connection,
        bytes: &Arc<[u8]>,
        side: u32,
        memory: usize,
    ) -> BytesKey {
        use wayland_client::Proxy;

        let key = pictures.bytes_key(bytes);
        let id = pictures.next_handle().expect("image handle");
        let object = Handed::Compositor(MeridianCanvasImageV1::inert(
            connection.backend().downgrade(),
        ));
        pictures.bytes.entries.insert(
            key,
            CacheEntry {
                shown: 1,
                drawing: true,
                side: Some(side),
                again: None,
                state: DecodeState::Read {
                    id,
                    size: (side, side),
                    memory,
                    object,
                },
                extra: (),
            },
        );
        key
    }

    #[test]
    fn let_go_bytes_releases_again_slot_and_prunes_queue() {
        let (_event_loop, connection, mut pictures) = test_pictures();
        for index in 0..5_u8 {
            let bytes: Arc<[u8]> = Arc::from([index; 8]);
            let key = insert_read_vector(&mut pictures, &connection, &bytes, 32, 1024);
            let _ = pictures.request_bytes(&bytes, (128.0, 128.0), false);
            assert!(
                pictures.bytes.entries[&key].again.is_some(),
                "vector re-decode {index} should start immediately"
            );
            pictures.let_go_bytes(key);
            assert_eq!(
                pictures.bytes.in_flight, 0,
                "canceling in-flight re-decode {index} must release its slot"
            );
        }

        let mut active_keys = Vec::new();
        for index in 10..14_u8 {
            let bytes: Arc<[u8]> = Arc::from([index; 8]);
            let key = insert_read_vector(&mut pictures, &connection, &bytes, 32, 1024);
            let _ = pictures.request_bytes(&bytes, (128.0, 128.0), false);
            active_keys.push(key);
        }
        assert_eq!(pictures.bytes.in_flight, MAX_IN_FLIGHT_BYTES_PICTURES);

        let queued_bytes: Arc<[u8]> = Arc::from([20_u8; 8]);
        let queued_key = insert_read_vector(&mut pictures, &connection, &queued_bytes, 32, 1024);
        let _ = pictures.request_bytes(&queued_bytes, (128.0, 128.0), false);
        assert!(pictures.bytes.queue.iter().any(|(q, ..)| *q == queued_key));
        pictures.let_go_bytes(queued_key);
        assert!(
            !pictures.bytes.queue.iter().any(|(q, ..)| *q == queued_key),
            "hiding an entry must prune its queued re-decode"
        );

        let waiting_bytes: Arc<[u8]> = Arc::from([21_u8; 8]);
        let waiting_key = insert_read_vector(&mut pictures, &connection, &waiting_bytes, 32, 1024);
        let _ = pictures.request_bytes(&waiting_bytes, (128.0, 128.0), false);
        pictures.let_go_bytes(active_keys[0]);
        assert!(
            pictures.bytes.entries[&waiting_key].again.is_some(),
            "releasing an active re-decode slot must pump queued work"
        );
    }

    #[test]
    fn request_bytes_deduplicates_queue_and_pump_decrements_replaced_again() {
        let (_event_loop, connection, mut pictures) = test_pictures();
        pictures.bytes.in_flight = MAX_IN_FLIGHT_BYTES_PICTURES;
        let bytes: Arc<[u8]> = Arc::from([30_u8; 8]);
        let key = insert_read_vector(&mut pictures, &connection, &bytes, 32, 1024);

        let _ = pictures.request_bytes(&bytes, (128.0, 128.0), false);
        let _ = pictures.request_bytes(&bytes, (256.0, 256.0), false);
        assert_eq!(
            pictures.bytes.queue.len(),
            1,
            "repeated re-decode requests must deduplicate bytes queue"
        );
        assert_eq!(pictures.bytes.queue[0].1.1, Some(256));

        pictures.bytes.queue.clear();
        pictures
            .bytes
            .entries
            .get_mut(&key)
            .expect("kept entry")
            .again = Some(meridian_loop::Task::start(async {}));
        pictures.bytes.in_flight = 1;
        pictures
            .bytes
            .queue
            .push_back((key, (Arc::clone(&bytes), Some(512)), true));
        pictures.pump_bytes_queue();
        assert_eq!(
            pictures.bytes.in_flight, 1,
            "replacing an existing again task must not leak a decoder slot"
        );
    }

    #[test]
    fn finish_bytes_decode_adjusts_lru_memory_for_unshown_entry() {
        let (_event_loop, connection, mut pictures) = test_pictures();
        let bytes: Arc<[u8]> = Arc::from([40_u8; 8]);
        let key = insert_read_vector(&mut pictures, &connection, &bytes, 32, 1000);
        pictures.let_go_bytes(key);
        assert_eq!(pictures.bytes.lru_memory, 1000);

        pictures.finish_bytes_decode(
            key,
            Ok(Pixels {
                width: 20,
                height: 50,
                stride: 80,
                bytes: vec![0_u8; 4000],
                drawing: true,
            }),
            true,
        );
        let current_memory = match pictures.bytes.entries.get(&key).map(|kept| &kept.state) {
            Some(DecodeState::Read { memory, .. }) => *memory,
            _ => unreachable!("cached read entry"),
        };
        assert_eq!(
            pictures.bytes.lru_memory, current_memory,
            "bytes lru_memory must stay synchronized with cached Read entry memory"
        );

        pictures.shown_bytes(&HashSet::new(), &HashSet::from([key]));
        assert_eq!(
            pictures.bytes.lru_memory, 0,
            "reclaiming the entry from LRU must subtract its full current memory"
        );
    }

    pub(super) fn insert_read_picture(
        pictures: &mut Pictures,
        connection: &Connection,
        path: &Path,
        size: (u32, u32),
        memory: usize,
        drawing: bool,
    ) -> PathId {
        use wayland_client::Proxy;

        let id = pictures.intern_retain(path);
        let image_id = pictures.next_handle().expect("image handle");
        let object = Handed::Compositor(MeridianCanvasImageV1::inert(
            connection.backend().downgrade(),
        ));
        pictures.pictures.entries.insert(
            id,
            CacheEntry {
                shown: 0,
                drawing,
                side: Some(size.0.max(size.1)),
                again: None,
                state: DecodeState::Read {
                    id: image_id,
                    size,
                    memory,
                    object,
                },
                extra: FileExtra::default(),
            },
        );
        id
    }

    #[test]
    fn shown_steady_frames_preserve_counts_and_apply_generation_bumps() {
        use crate::draw::Pictures as _;

        let (_event_loop, connection, mut pictures) = test_pictures();
        let path_a = Path::new("/tmp/steady_a.png");
        let path_b = Path::new("/tmp/steady_b.png");
        let id_a = insert_read_picture(&mut pictures, &connection, path_a, (64, 64), 4096, false);
        let id_b = insert_read_picture(&mut pictures, &connection, path_b, (64, 64), 4096, false);

        let mut shown = Shown::default();
        {
            let mut asking = shown.begin(&mut pictures);
            assert!(asking.picture(path_a, (64.0, 64.0), false).is_some());
            assert!(asking.picture(path_b, (64.0, 64.0), false).is_some());
            assert!(asking.shown.paths_changed);
            asking.commit();
        }
        assert_eq!(pictures.pictures.entries[&id_a].shown, 1);
        assert_eq!(pictures.pictures.entries[&id_a].extra.drawn, 1);
        assert_eq!(pictures.pictures.entries[&id_b].shown, 1);
        assert_eq!(pictures.pictures.entries[&id_b].extra.drawn, 1);

        // Steady frames with the same paths skip diffing and reuse scratch map capacity.
        let mut steady_capacity = 0;
        for frame in 0..5 {
            let mut asking = shown.begin(&mut pictures);
            assert!(asking.picture(path_a, (64.0, 64.0), false).is_some());
            assert!(asking.picture(path_b, (64.0, 64.0), false).is_some());
            assert!(!asking.shown.paths_changed);
            asking.commit();
            if frame == 0 {
                steady_capacity = shown.asked_paths.capacity();
                assert!(steady_capacity >= 2);
            } else {
                assert_eq!(shown.asked_paths.capacity(), steady_capacity);
            }
        }
        assert_eq!(pictures.pictures.entries[&id_a].shown, 1);
        assert_eq!(pictures.pictures.entries[&id_a].extra.drawn, 1);

        // Reloading path_a advances its generation and parks the previous object in `earlier`.
        let replacement = {
            use wayland_client::Proxy;
            let image_id = pictures.next_handle().expect("replacement handle");
            let object = Handed::Compositor(MeridianCanvasImageV1::inert(
                connection.backend().downgrade(),
            ));
            DecodeState::Read {
                id: image_id,
                size: (128, 128),
                memory: 16384,
                object,
            }
        };
        pictures.apply_decoded(id_a, replacement, false, true);
        assert_eq!(pictures.pictures.entries[&id_a].extra.generation, 1);
        assert_eq!(pictures.pictures.entries[&id_a].extra.earlier.len(), 1);
        assert_eq!(pictures.pictures.entries[&id_a].extra.drawn, 0);

        // Drawing the next frame detects the generation change and retires the earlier object.
        {
            let mut asking = shown.begin(&mut pictures);
            assert!(asking.picture(path_a, (64.0, 64.0), false).is_some());
            assert!(asking.picture(path_b, (64.0, 64.0), false).is_some());
            assert!(asking.shown.paths_changed);
            asking.commit();
        }
        assert_eq!(pictures.pictures.entries[&id_a].shown, 1);
        assert_eq!(pictures.pictures.entries[&id_a].extra.drawn, 1);
        assert!(pictures.pictures.entries[&id_a].extra.earlier.is_empty());
    }

    #[test]
    fn shown_retention_eviction_and_uninterning_stay_in_sync() {
        use crate::draw::Pictures as _;

        let (_event_loop, connection, mut pictures) = test_pictures();
        let path_a = Path::new("/tmp/evict_a.png");
        let path_b = Path::new("/tmp/evict_b.png");
        let half_cap = MAX_CACHED_PICTURES_MEMORY / 2 + 1024;
        let id_a = insert_read_picture(
            &mut pictures,
            &connection,
            path_a,
            (64, 64),
            half_cap,
            false,
        );
        let id_b = insert_read_picture(
            &mut pictures,
            &connection,
            path_b,
            (64, 64),
            half_cap,
            false,
        );

        let mut shown = Shown::default();
        {
            let mut asking = shown.begin(&mut pictures);
            assert!(asking.picture(path_a, (64.0, 64.0), false).is_some());
            asking.commit();
        }
        assert_eq!(pictures.pictures.entries[&id_a].shown, 1);
        assert!(pictures.pictures.lru.is_empty());

        {
            let mut asking = shown.begin(&mut pictures);
            assert!(asking.picture(path_b, (64.0, 64.0), false).is_some());
            asking.commit();
        }
        assert_eq!(pictures.pictures.entries[&id_a].shown, 0);
        assert_eq!(pictures.pictures.entries[&id_b].shown, 1);
        assert_eq!(pictures.pictures.lru_memory, half_cap);

        {
            let mut asking = shown.begin(&mut pictures);
            asking.commit();
        }
        assert!(!pictures.pictures.entries.contains_key(&id_a));
        assert!(!pictures.path_to_id.contains_key(path_a));
        assert!(!pictures.id_to_path.contains_key(&id_a));
        assert!(pictures.pictures.entries.contains_key(&id_b));
        assert_eq!(pictures.pictures.lru_memory, half_cap);

        {
            let mut asking = shown.begin(&mut pictures);
            assert!(asking.picture(path_b, (64.0, 64.0), false).is_some());
            asking.commit();
        }
        assert_eq!(pictures.pictures.entries[&id_b].shown, 1);
        assert_eq!(pictures.pictures.lru_memory, 0);
        assert!(pictures.pictures.lru.is_empty());
    }

    #[test]
    fn shown_multi_size_picture_and_thumbnails_share_one_path_id() {
        use crate::draw::Pictures as _;

        let (_event_loop, connection, mut pictures) = test_pictures();
        let path = Path::new("/tmp/multi_size.svg");
        let id = insert_read_picture(&mut pictures, &connection, path, (32, 32), 2048, true);

        let mut shown = Shown::default();
        // Same path drawn at two sizes triggers a larger re-decode while tracking one PathId.
        // Two thumbnail sizes share that same PathId without duplicating path storage.
        {
            let mut asking = shown.begin(&mut pictures);
            assert!(asking.picture(path, (32.0, 32.0), false).is_some());
            assert!(asking.picture(path, (128.0, 128.0), false).is_some());
            let _ = asking.thumbnail(path, 64);
            let _ = asking.thumbnail(path, 128);
            asking.commit();
        }
        assert_eq!(shown.paths.len(), 1);
        assert_eq!(shown.thumbnails.len(), 2);
        assert_eq!(pictures.pictures.entries[&id].side, Some(128));
        assert!(pictures.pictures.entries[&id].again.is_some());
        assert_eq!(pictures.path_to_id.len(), 1);
        assert_eq!(pictures.id_to_path[&id].1, 3);

        // Steady frame with the same two thumbnails skips thumbnail diffing.
        {
            let mut asking = shown.begin(&mut pictures);
            assert!(asking.picture(path, (32.0, 32.0), false).is_some());
            let _ = asking.thumbnail(path, 64);
            let _ = asking.thumbnail(path, 128);
            assert!(!asking.shown.paths_changed);
            assert!(!asking.shown.thumbnails_changed);
            asking.commit();
        }

        // Drop one thumbnail size; the PathId stays interned for the remaining thumbnail and picture.
        {
            let mut asking = shown.begin(&mut pictures);
            assert!(asking.picture(path, (32.0, 32.0), false).is_some());
            let _ = asking.thumbnail(path, 64);
            asking.commit();
        }
        assert_eq!(shown.thumbnails.len(), 1);
        assert_eq!(pictures.id_to_path[&id].1, 2);
    }

    #[test]
    fn shm_buffer_rejects_empty_narrow_stride_and_short_pixels() {
        use wayland_client::Proxy;

        let (_event_loop, connection, mut pictures) = test_pictures();
        pictures.shm = Some(WlShm::inert(connection.backend().downgrade()));

        assert!(pictures.shm_buffer("empty-w", 0, 4, 16, &[0; 64]).is_err());
        assert!(pictures.shm_buffer("empty-h", 4, 0, 16, &[0; 64]).is_err());
        assert!(
            pictures
                .shm_buffer("bad-stride", 4, 4, 12, &[0; 64])
                .is_err()
        );
        assert!(
            pictures
                .shm_buffer("short-buf", 4, 4, 16, &[0; 32])
                .is_err()
        );
    }

    #[test]
    fn picture_cache_resets_side_when_hiding_during_upscale() {
        let (_event_loop, connection, mut pictures) = test_pictures();
        let path = Path::new("/tmp/upscale_cancel.svg");
        let id = insert_read_picture(&mut pictures, &connection, path, (32, 32), 1024, true);
        pictures.pictures.entries.get_mut(&id).expect("entry").shown = 1;

        let _ = pictures.request_picture(path, (128.0, 128.0), false);
        assert_eq!(pictures.pictures.entries[&id].side, Some(128));
        assert!(pictures.pictures.entries[&id].again.is_some());

        pictures.let_go(id);
        assert_eq!(
            pictures.pictures.entries[&id].side, None,
            "canceling an in-flight upscale must clear requested side so reshown entry retries"
        );
        assert_eq!(pictures.pictures.in_flight, 0);

        // Reshowing at 128px triggers a fresh upscale decode.
        pictures.pictures.claim_from_lru(&id);
        pictures.pictures.entries.get_mut(&id).expect("entry").shown = 1;
        let _ = pictures.request_picture(path, (128.0, 128.0), false);
        assert_eq!(pictures.pictures.entries[&id].side, Some(128));
        assert!(pictures.pictures.entries[&id].again.is_some());
    }

    #[test]
    fn small_request_concurrency_and_batch_bounds_are_enforced() {
        assert_eq!(MAX_IN_FLIGHT_PICTURES, 8);
        assert_eq!(MAX_IN_FLIGHT_THUMBNAILS, 8);
        assert!(is_small_request(Some(256), None));
        assert!(is_small_request(None, Some(512)));
        assert!(!is_small_request(None, None));
        assert!(!is_small_request(Some(1024), Some(1024)));

        let dir = tempfile::tempdir().unwrap();
        let empty = dir.path().join("empty.png");
        std::fs::write(&empty, []).unwrap();
        assert!(read_small_regular_file(&empty).unwrap().is_none());

        let pipe = dir.path().join("fifo.png");
        rustix::fs::mkfifoat(
            rustix::fs::CWD,
            &pipe,
            rustix::fs::Mode::from_raw_mode(0o600),
        )
        .unwrap();
        assert!(matches!(
            read_small_regular_file(&pipe),
            Err(meridian_picture::LoadError::NotFile)
        ));
    }

    fn write_mock_loader(dir: &Path, name: &str, body: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;

        let path = dir.join(name);
        std::fs::write(&path, body).expect("write mock loader");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700))
            .expect("chmod mock loader");
        path
    }

    const MOCK_CRASHABLE_LOADER: &str = r#"#!/bin/sh
echo "$$" >> "$(dirname "$0")/pids.log"
ready=0
for arg in "$@"; do
    [ "$arg" = "--ready" ] && ready=1
done
[ "$ready" = 1 ] && printf 'MBL1'
while true; do
    hdr=$(dd bs=1 count=12 2>/dev/null | wc -c)
    [ "$hdr" -eq 0 ] && exit 0
    [ "$hdr" -eq 12 ] || exit 1
    body=$(dd bs=1 count=5 2>/dev/null)
    [ "$body" = "GOOD!" ] || exit 1
    printf '\000\000\000\000\001\000\000\000\001\000\000\000\000\000\000\000\004\000\000\000\012\024\036\377'
done
"#;

    #[test]
    fn batch_pool_survives_worker_crash_without_disabling_pool() {
        let dir = tempfile::tempdir().expect("tempdir");
        let loader = write_mock_loader(dir.path(), "mock-loader", MOCK_CRASHABLE_LOADER);
        let poison = dir.path().join("poison.img");
        let good = dir.path().join("good.img");
        std::fs::write(&poison, b"CRASH").expect("write poison");
        std::fs::write(&good, b"GOOD!").expect("write good");

        let pool = BatchPool::new(loader, SMALL_WORKER_IDLE_TTL);

        // Even a crash on the very first job must not permanently disable the pool.
        assert!(matches!(
            pool.decode_file(&poison, Some(64), None),
            BatchOutcome::Fallback
        ));
        assert!(
            !pool.unsupported.load(Ordering::Relaxed),
            "worker crash on a poison image must not mark batch mode unsupported"
        );
        assert!(matches!(
            pool.decode_file(&good, Some(64), None),
            BatchOutcome::Decoded(Pixels {
                width: 1,
                height: 1,
                ..
            })
        ));

        // A warm idle worker crashing on a poison image + retry worker crashing must still leave the pool usable.
        assert!(matches!(
            pool.decode_file(&poison, Some(64), None),
            BatchOutcome::Fallback
        ));
        assert!(!pool.unsupported.load(Ordering::Relaxed));
        assert!(matches!(
            pool.decode_file(&good, Some(64), None),
            BatchOutcome::Decoded(Pixels {
                width: 1,
                height: 1,
                ..
            })
        ));

        // A worker killed by a signal before completing the handshake is a transient failure,
        // not a permanent unsupported-loader condition.
        let sigkill_loader =
            write_mock_loader(dir.path(), "sigkill-loader", "#!/bin/sh\nkill -9 $$\n");
        let transient_pool = BatchPool::new(sigkill_loader, SMALL_WORKER_IDLE_TTL);
        assert!(matches!(
            transient_pool.decode_file(&good, Some(64), None),
            BatchOutcome::Fallback
        ));
        assert!(
            !transient_pool.unsupported.load(Ordering::Relaxed),
            "signal kill before handshake must not mark batch mode unsupported"
        );
    }

    #[test]
    fn batch_pool_reaps_idle_workers_without_subsequent_decode() {
        let dir = tempfile::tempdir().expect("tempdir");
        let loader = write_mock_loader(dir.path(), "mock-loader", MOCK_CRASHABLE_LOADER);
        let good = dir.path().join("good.img");
        std::fs::write(&good, b"GOOD!").expect("write good");

        let pool = BatchPool::new(loader, Duration::from_millis(80));
        assert!(matches!(
            pool.decode_file(&good, Some(64), None),
            BatchOutcome::Decoded(Pixels {
                width: 1,
                height: 1,
                ..
            })
        ));
        assert_eq!(pool.idle_count(), 1);
        let pid: u32 = std::fs::read_to_string(dir.path().join("pids.log"))
            .expect("pids.log")
            .trim()
            .parse()
            .expect("worker pid");

        let deadline = Instant::now() + Duration::from_secs(2);
        let proc_dir = PathBuf::from(format!("/proc/{pid}"));
        while (pool.idle_count() > 0 || proc_dir.exists()) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(
            pool.idle_count(),
            0,
            "idle batch worker must be removed after idle TTL without another decode"
        );
        assert!(
            !proc_dir.exists(),
            "expired idle worker process {pid} must exit and be reaped (no zombie)"
        );
    }

    #[test]
    fn batch_pool_marks_unsupported_on_legacy_loader_without_retrying() {
        for exit_code in [1, 2] {
            let dir = tempfile::tempdir().expect("tempdir");
            let script = format!(
                "#!/bin/sh\necho \"$$\" >> \"$(dirname \"$0\")/pids.log\"\necho \"unknown argument $1\" >&2\nexit {exit_code}\n"
            );
            let loader = write_mock_loader(dir.path(), "legacy-loader", &script);
            let good = dir.path().join("good.img");
            std::fs::write(&good, b"GOOD!").expect("write good");

            let pool = BatchPool::new(loader, SMALL_WORKER_IDLE_TTL);
            assert!(matches!(
                pool.decode_file(&good, Some(64), None),
                BatchOutcome::Fallback
            ));
            assert!(
                pool.unsupported.load(Ordering::Relaxed),
                "legacy loader exiting {exit_code} without handshake must mark batch unsupported"
            );
            assert!(matches!(
                pool.decode_file(&good, Some(64), None),
                BatchOutcome::Fallback
            ));
            let spawns = std::fs::read_to_string(dir.path().join("pids.log"))
                .expect("pids.log")
                .lines()
                .count();
            assert_eq!(
                spawns, 1,
                "unsupported batch pool must not respawn loader on subsequent calls"
            );
        }
    }
}

wayland_client::delegate_noop!(Heard: ignore WlShm);
wayland_client::delegate_noop!(Heard: ignore WlShmPool);
wayland_client::delegate_noop!(Heard: ignore WlBuffer);
impl Dispatch<MeridianCanvasImageV1, PathBuf> for Heard {
    fn event(
        _: &mut Self,
        _: &MeridianCanvasImageV1,
        event: meridian_canvas_image_v1::Event,
        path: &PathBuf,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let meridian_canvas_image_v1::Event::Failed { reason } = event {
            tracing::warn!("the compositor cannot draw {}: {reason}", path.display());
        }
    }
}
