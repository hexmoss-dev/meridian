//! Pictures read from files: decoded by Meridian's picture loader, each in
//! a sandbox of its own, and handed to the compositor once, for the canvases
//! of the connection to draw for as long as one of them shows the picture.

mod batch;
mod cache;
mod memory;
mod shown;
mod thumbnails;

pub(crate) use shown::{Asking, Shown};

use std::{
    collections::HashMap,
    fs::File,
    io::{self, Write},
    os::fd::AsFd,
    path::{Path, PathBuf},
    rc::{Rc, Weak},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

#[cfg(test)]
use batch::{
    BatchOutcome, BatchPool, SMALL_WORKER_IDLE_TTL, decode_bytes, is_small_request,
    read_small_regular_file,
};
use batch::{Pixels, decode};
use cache::{CacheEntry, DecodeState, PictureCache};
use memory::{
    BytesJob, MAX_CACHED_BYTES_MEMORY, MAX_CACHED_BYTES_PICTURES, MAX_IN_FLIGHT_BYTES_PICTURES,
};
use thumbnails::{MAX_CACHED_THUMBNAILS, MAX_IN_FLIGHT_THUMBNAILS};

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

type DecodedPicture = (ImageId, (u32, u32));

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
mod tests;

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
