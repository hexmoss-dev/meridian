//! Icons canvases draw from the session's icon theme, each found, read and
//! worked out at the size it shows at on as many threads as there are
//! cores, and drawn on the GPU; one the GPU cannot draw, or a picture, is
//! drawn into pixels there instead. A symbolic
//! icon is drawn with its foreground black and its success, warning and
//! error parts pure red, green and blue: drawing is linear in color, so
//! the GPU takes each part's share of a pixel back out and paints it in
//! the colors asked for, which change without the icon being drawn again.
//! A full-color icon's parts marked as the accent's are drawn in the
//! session's accent, and drawn again when it changes.
//! The widgets' own icons are drawn for Meridian: found before the theme's,
//! their strokes worked out at once and drawn on the GPU as the rest.

mod watch;

use std::{
    cell::RefCell,
    collections::{HashSet, hash_map::Entry},
    fmt::Write as _,
    os::unix::fs::MetadataExt as _,
    path::{Path, PathBuf},
    sync::{
        Arc, Condvar, Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::SystemTime,
};

use foldhash::{HashMap, HashMapExt};

use drm_fourcc::DrmFourcc;
use meridian_vulkan::{Renderer, Texture};
use resvg::{
    tiny_skia::{FilterQuality, Pixmap, PixmapPaint, Transform},
    usvg,
};
use tracing::warn;

use meridian_icons::IconTheme;

use super::{
    color_glyphs::{self, Job, Painted},
    raster::Rasterizer,
    svg,
};
use crate::geometry::{Logical, Physical, Point, Scale, Size};

const NICE: i32 = 10;

/// The most bytes of icons kept on the GPU while none of them was drawn in
/// the last two frames.
const MAX_BYTES: u64 = 16 << 20;

// Power-of-two bucket band around 1x canonical icon size: downscaling to 0.5x
// stays within bilinear's 2x2 footprint and upscaling to 1.25x absorbs drag
// lifts and spring overshoots without rasterizing transient sizes.
const ICON_BUCKET_MIN: f64 = 0.5 - 1e-4;
const ICON_BUCKET_MAX: f64 = 1.25;

/// Cap on distinct missing icon lookups remembered for one-time debug warnings.
#[cfg(debug_assertions)]
const MAX_WARNED_MISSING_ICONS: usize = 256;

/// How symbolic icons are colored as they are drawn: each part by the
/// class symbolic icons mark it with, the rest as foreground as far as it
/// is filled or stroked at all, over any color the icon gives. Rules are
/// sorted by specificity and usvg keeps the first important declaration
/// it meets, so those that must win come first, and the shapes' own rule
/// is made more specific with an attribute every shape drawn has.
const SYMBOLIC: &str = r#"
.success, .success-fill { fill: #ff0000 !important; }
.warning, .warning-fill { fill: #00ff00 !important; }
.error, .error-fill { fill: #0000ff !important; }
.success-stroke { stroke: #ff0000 !important; }
.warning-stroke { stroke: #00ff00 !important; }
.error-stroke { stroke: #0000ff !important; }
.foreground-fill { fill: #000000 !important; }
.foreground-stroke { stroke: #000000 !important; }
[fill="none"] { fill: none !important; }
[stroke="none"] { stroke: none !important; }
[stroke] { stroke: #000000 !important; }
rect[width], circle[r], ellipse[rx], path[d], polygon[points], polyline[points] {
    fill: #000000 !important;
}
"#;

/// How the parts of a full-color icon marked as the accent's are drawn,
/// over the color the file gives them: `accent` for the front of a body,
/// `accent-deep` and the other tones of the accent's hue for the rest, each
/// with `-stroke` for lines and `-stop` for gradient stops.
pub fn accent_sheet(accent: u32) -> String {
    let tones = meridian_accent::icon_tones(accent);
    [
        ("accent", tones.base),
        ("accent-deep", tones.deep),
        ("accent-light", tones.light),
        ("accent-page", tones.page),
        ("accent-fold", tones.fold),
        ("accent-pale", tones.pale),
        ("accent-ink", tones.ink),
    ]
    .iter()
    .fold(String::new(), |mut sheet, (class, tone)| {
        let _ = writeln!(
            sheet,
            ".{class} {{ fill: #{tone:06x} !important; }}\n\
             .{class}-stroke {{ stroke: #{tone:06x} !important; }}\n\
             .{class}-stop {{ stop-color: #{tone:06x} !important; }}"
        );
        sheet
    })
}

fn marks_accent(data: &[u8]) -> bool {
    const MARK: &[u8] = b"class=\"accent";
    data.windows(MARK.len()).any(|window| window == MARK)
}

/// An icon on the GPU, premultiplied.
#[derive(Debug, Clone)]
pub struct Icon {
    pub texture: Texture,
    pub symbolic: bool,
}

/// How an icon is drawn: the pixels across and down it is drawn in, its
/// logical layout size, and the whole scale of the output it is drawn for.
/// The theme's drawing is chosen for its logical size at that scale, so that
/// a 16 px icon at scale 2 or 1.5 keeps the 16 px drawing without
/// jumping to another optical size.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Drawing {
    pub pixels: (u32, u32),
    pub logical: u32,
    pub scale: u32,
}

impl Drawing {
    /// `pixels` across and down, on an output at `scale`.
    pub fn square(pixels: u32, scale: f64) -> Self {
        let pixels = pixels.max(1);
        let factor = scale.max(1e-6);
        let logical = (f64::from(pixels) / factor).round().max(1.0) as u32;
        let scale = scale.ceil().max(1.0) as u32;
        Self {
            pixels: (pixels, pixels),
            logical,
            scale,
        }
    }

    fn size(self) -> u32 {
        self.logical
    }
}

type Key = (Vec<String>, Drawing);

#[derive(Debug, Clone, PartialEq, Eq)]
struct FileStamp {
    len: u64,
    modified: Option<SystemTime>,
    dev: u64,
    ino: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Source {
    Widget,
    FallbackWidget,
    File {
        path: PathBuf,
        symbolic: bool,
        stamp: Option<FileStamp>,
        content_len: usize,
        content_hash: u64,
    },
}

#[derive(Clone)]
struct Revalidate {
    source: Option<Source>,
    has_icon: bool,
}

enum Outcome {
    Loaded {
        picture: Picture,
        symbolic: bool,
        source: Option<Source>,
    },
    Unchanged {
        source: Option<Source>,
    },
    Missing,
    KeepPrevious,
}

struct Drawn {
    theme: String,
    revision: u64,
    key: Key,
    outcome: Outcome,
    accent: Option<u32>,
}

enum Picture {
    Painted(Painted),
    Pixels(Pixmap),
}

#[derive(Default)]
struct Wanted {
    asked: Mutex<Asked>,
    changed: Condvar,
    wake_pending: AtomicBool,
}

#[derive(Default)]
struct Asked {
    sizes: HashMap<(String, Vec<String>), Drawing>,
    revalidate: HashMap<(String, Key), Revalidate>,
    revalidating_in_flight: usize,
    accent: u32,
    closed: bool,
}

struct JobRequest {
    theme: String,
    key: Key,
    accent: u32,
    previous: Option<Revalidate>,
}

/// What wakes whoever takes icons up, from the thread that drew them.
pub type Wake = Arc<dyn Fn() + Send + Sync>;

#[derive(Debug)]
pub struct Icons(RefCell<Kept>);

struct Kept {
    theme: String,
    theme_revision: u64,
    accent: u32,
    generation: u64,
    loaded: HashMap<Key, Loaded>,
    coming: HashMap<Vec<String>, Drawing>,
    revalidating: HashSet<Key>,
    taken: u64,
    changes: u64,
    wanted: Arc<Wanted>,
    drawn: mpsc::Receiver<Drawn>,
    sender: mpsc::Sender<Drawn>,
    drawing: bool,
    wake: Option<Wake>,
    #[cfg(debug_assertions)]
    warned_missing: std::collections::HashSet<Vec<String>>,
}

#[derive(Debug)]
struct Loaded {
    icon: Option<Icon>,
    used: u64,
    accented: bool,
    revision: u64,
    source: Option<Source>,
}

impl std::fmt::Debug for Kept {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Kept")
            .field("theme", &self.theme)
            .field("loaded", &self.loaded.len())
            .finish_non_exhaustive()
    }
}

impl Default for Icons {
    fn default() -> Self {
        let (sender, drawn) = mpsc::channel();
        Self(RefCell::new(Kept {
            theme: String::new(),
            theme_revision: IconTheme::revision(),
            accent: 0,
            generation: 0,
            loaded: HashMap::new(),
            coming: HashMap::new(),
            revalidating: HashSet::new(),
            taken: 0,
            changes: 0,
            wanted: Arc::default(),
            drawn,
            sender,
            drawing: false,
            wake: None,
            #[cfg(debug_assertions)]
            warned_missing: std::collections::HashSet::new(),
        }))
    }
}

impl Drop for Icons {
    fn drop(&mut self) {
        let kept = self.0.get_mut();
        kept.wanted
            .asked
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .closed = true;
        kept.wanted.changed.notify_all();
    }
}

impl Icons {
    /// Has `wake` called, on an icon thread, once icons asked for are
    /// drawn.
    pub fn wake_with(&self, wake: Wake) {
        self.0.borrow_mut().wake = Some(wake);
    }

    /// Draws the parts of icons marked as the accent's in `accent`,
    /// `0xRRGGBB`, from now on: those drawn in another are drawn again.
    pub fn set_accent(&self, accent: u32) {
        let kept = &mut *self.0.borrow_mut();
        if kept.accent == accent {
            return;
        }
        kept.accent = accent;
        kept.changes += 1;
        kept.loaded.retain(|_, loaded| !loaded.accented);
        kept.wanted
            .asked
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .accent = accent;
    }

    /// Starts an output's frame, icons from `theme`: what was not drawn
    /// lately goes while there is more than the budget.
    pub fn prepare(&self, theme: &str) {
        let kept = &mut *self.0.borrow_mut();
        kept.follow(theme);
        kept.generation += 1;
        let size = |loaded: &Loaded| loaded.icon.as_ref().map_or(0, |icon| icon.texture.bytes());
        let mut total: u64 = kept.loaded.values().map(size).fold(0, u64::saturating_add);
        if total <= MAX_BYTES {
            return;
        }
        let mut stale: Vec<(u64, Key)> = kept
            .loaded
            .iter()
            .filter(|(_, loaded)| loaded.used + 1 < kept.generation)
            .map(|(key, loaded)| (loaded.used, key.clone()))
            .collect();
        stale.sort_unstable();
        for (_, key) in stale {
            if total <= MAX_BYTES {
                break;
            }
            if let Some(loaded) = kept.loaded.remove(&key) {
                total = total.saturating_sub(size(&loaded));
            }
        }
    }

    /// The first of the icons `names` the theme has, drawn as `drawing`
    /// says once it is, at the size nearest it meanwhile; none where the
    /// theme has none of them.
    pub fn icon(&self, names: &[impl AsRef<str>], drawing: Drawing) -> Option<Icon> {
        let kept = &mut *self.0.borrow_mut();
        let generation = kept.generation;
        let names: Vec<String> = names.iter().map(|name| name.as_ref().to_owned()).collect();
        let key = (names, drawing);
        if let Some(loaded) = kept.loaded.get_mut(&key) {
            loaded.used = generation;
            return loaded.icon.clone();
        }
        let (names, _) = key;
        kept.ask(&names, drawing);
        let (width, height) = drawing.pixels;
        kept.loaded
            .iter_mut()
            .filter(|((loaded, _), found)| *loaded == names && found.icon.is_some())
            .min_by_key(|((_, other), _)| {
                other.pixels.0.abs_diff(width) + other.pixels.1.abs_diff(height)
            })
            .and_then(|(_, found)| {
                found.used = generation;
                found.icon.clone()
            })
    }

    /// Whether the first of `names` that `theme` has is drawn as `drawing`
    /// says, or it has none of them; asked for if not.
    pub fn want(&self, theme: &str, names: &[String], drawing: Drawing) -> bool {
        let kept = &mut *self.0.borrow_mut();
        kept.follow(theme);
        let key = (names.to_vec(), drawing);
        if let Some(loaded) = kept.loaded.get(&key) {
            if loaded.icon.is_some() || loaded.revision == kept.theme_revision {
                return true;
            }
            return !kept.revalidating.contains(&key) && !kept.ask(names, drawing);
        }
        !kept.ask(names, drawing)
    }

    /// How many times what an icon asked for draws may have changed since
    /// they were made: what was drawn with them holds while this stays.
    pub fn changes(&self) -> u64 {
        self.0.borrow().changes
    }

    /// Whether icons asked for are still on their way.
    pub fn coming(&self) -> bool {
        let kept = self.0.borrow();
        !kept.coming.is_empty() || !kept.revalidating.is_empty()
    }

    /// Changes each time icons are taken up, for pictures drawn once with
    /// what there was to be drawn again.
    pub fn taken(&self) -> u64 {
        self.0.borrow().taken
    }

    /// Takes the icons made ready since onto the GPU, drawing those worked
    /// out for it: how many were taken up, and how many of them drawn.
    pub fn take_up(&self, renderer: &mut Renderer, rasterizer: &mut Rasterizer) -> (usize, usize) {
        if renderer.device_lost() {
            return (0, 0);
        }
        let kept = &mut *self.0.borrow_mut();
        kept.sync_revision();
        kept.wanted.wake_pending.store(false, Ordering::SeqCst);
        let mut taken = 0;
        let mut painting = Vec::new();
        while let Ok(drawn) = kept.drawn.try_recv() {
            taken += kept.apply_drawn(drawn, renderer, &mut painting);
        }
        let jobs: Vec<Job<'_>> = painting
            .iter()
            .map(|(painted, texture)| Job {
                painted,
                target: texture,
                at: Point::from((0, 0)),
            })
            .collect();
        if let Err(error) = color_glyphs::draw(renderer, rasterizer, &jobs) {
            warn!("icons cannot be drawn: {error}");
            kept.loaded.retain(|_, loaded| {
                !loaded.icon.as_ref().is_some_and(|icon| {
                    painting
                        .iter()
                        .any(|(_, texture)| texture.same(&icon.texture))
                })
            });
        }
        (taken, painting.len())
    }
}

fn upload_picture(
    renderer: &mut Renderer,
    names: &[String],
    picture: Picture,
    symbolic: bool,
    painting: &mut Vec<(Painted, Texture)>,
) -> Option<Icon> {
    match picture {
        Picture::Pixels(pixmap) => {
            let (width, height) = (pixmap.width(), pixmap.height());
            match renderer.import_memory(
                pixmap.data(),
                DrmFourcc::Abgr8888 as u32,
                (width, height),
                width as usize * 4,
                false,
            ) {
                Ok(texture) => Some(Icon { texture, symbolic }),
                Err(error) => {
                    if !error.is_device_lost() {
                        warn!("icon {}: {error}", names.join(" "));
                    }
                    None
                }
            }
        }
        Picture::Painted(painted) => {
            let size = painted.bounds.size;
            match crate::gpu::texture(renderer, "icon", (size.w, size.h)) {
                Ok(texture) => {
                    painting.push((painted, texture.clone()));
                    Some(Icon { texture, symbolic })
                }
                Err(error) => {
                    if !error.is_device_lost() {
                        warn!("icon {}: {error}", names.join(" "));
                    }
                    None
                }
            }
        }
    }
}

impl Kept {
    fn apply_loaded(
        &mut self,
        key: Key,
        revision: u64,
        accented: bool,
        icon: Icon,
        source: Option<Source>,
    ) -> usize {
        let used = self
            .loaded
            .get(&key)
            .map_or(self.generation, |existing| existing.used);
        self.taken += 1;
        self.changes += 1;
        self.loaded.insert(
            key,
            Loaded {
                icon: Some(icon),
                used,
                accented,
                revision,
                source,
            },
        );
        1
    }

    fn apply_missing(&mut self, key: Key, revision: u64) -> usize {
        let changed = self
            .loaded
            .get(&key)
            .is_none_or(|existing| existing.icon.is_some());
        if changed {
            #[cfg(debug_assertions)]
            self.warn_missing(&key.0);
            self.taken += 1;
            self.changes += 1;
        }
        let used = self
            .loaded
            .get(&key)
            .map_or(self.generation, |existing| existing.used);
        self.loaded.insert(
            key,
            Loaded {
                icon: None,
                used,
                accented: false,
                revision,
                source: None,
            },
        );
        usize::from(changed)
    }

    fn apply_drawn(
        &mut self,
        drawn: Drawn,
        renderer: &mut Renderer,
        painting: &mut Vec<(Painted, Texture)>,
    ) -> usize {
        if drawn.theme != self.theme || drawn.revision != self.theme_revision {
            return 0;
        }
        let (names, drawing) = &drawn.key;
        if self.coming.get(names) == Some(drawing) {
            self.coming.remove(names);
        }
        self.revalidating.remove(&drawn.key);
        if drawn.accent.is_some_and(|accent| accent != self.accent) {
            return 0;
        }
        match drawn.outcome {
            Outcome::Unchanged { source } => {
                if let Some(loaded) = self.loaded.get_mut(&drawn.key) {
                    loaded.revision = drawn.revision;
                    loaded.source = source;
                }
                0
            }
            Outcome::KeepPrevious => {
                if let Some(loaded) = self.loaded.get_mut(&drawn.key) {
                    loaded.revision = drawn.revision;
                }
                0
            }
            Outcome::Loaded {
                picture,
                symbolic,
                source,
            } => {
                let Some(icon) = upload_picture(renderer, names, picture, symbolic, painting)
                else {
                    return 0;
                };
                self.apply_loaded(
                    drawn.key,
                    drawn.revision,
                    drawn.accent.is_some(),
                    icon,
                    source,
                )
            }
            Outcome::Missing => self.apply_missing(drawn.key, drawn.revision),
        }
    }

    #[cfg(debug_assertions)]
    fn warn_missing(&mut self, names: &[String]) {
        if self.warned_missing.len() >= MAX_WARNED_MISSING_ICONS {
            return;
        }
        if self.warned_missing.insert(names.to_vec()) {
            warn!(
                "icon not found in theme {:?}: {}",
                self.theme,
                names.join(", ")
            );
        }
    }

    fn clear_theme_cache(&mut self) {
        self.changes += 1;
        self.loaded.clear();
        self.coming.clear();
        self.revalidating.clear();
        #[cfg(debug_assertions)]
        self.warned_missing.clear();
        let mut asked = self
            .wanted
            .asked
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        asked.sizes.clear();
        asked.revalidate.clear();
    }

    fn revalidate_theme_cache(&mut self) {
        self.coming.clear();
        self.revalidating.clear();
        #[cfg(debug_assertions)]
        self.warned_missing.clear();
        let mut asked = self
            .wanted
            .asked
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        asked.sizes.clear();
        asked.revalidate.clear();
        if self.theme.is_empty() || self.loaded.is_empty() {
            return;
        }
        let mut queued = false;
        for (key, loaded) in &mut self.loaded {
            if loaded.source == Some(Source::Widget) {
                loaded.revision = self.theme_revision;
                continue;
            }
            asked.revalidate.insert(
                (self.theme.clone(), key.clone()),
                Revalidate {
                    source: loaded.source.clone(),
                    has_icon: loaded.icon.is_some(),
                },
            );
            self.revalidating.insert(key.clone());
            queued = true;
        }
        drop(asked);
        if queued {
            self.wanted.changed.notify_all();
            if !self.ensure_workers() {
                self.revalidating.clear();
            }
        }
    }

    fn sync_revision(&mut self) {
        let revision = IconTheme::revision();
        if self.theme_revision != revision {
            self.theme_revision = revision;
            self.revalidate_theme_cache();
        }
    }

    fn follow(&mut self, theme: &str) {
        let revision = IconTheme::revision();
        if self.theme == theme && self.theme_revision == revision {
            return;
        }
        if self.theme != theme {
            theme.clone_into(&mut self.theme);
            self.theme_revision = revision;
            self.clear_theme_cache();
            return;
        }
        self.theme_revision = revision;
        self.revalidate_theme_cache();
    }

    fn ensure_workers(&mut self) -> bool {
        if self.drawing {
            return true;
        }
        let threads = thread::available_parallelism().map_or(1, std::num::NonZero::get);
        for _ in 0..threads {
            let wanted = Arc::clone(&self.wanted);
            let sender = self.sender.clone();
            let wake = self.wake.clone();
            match thread::Builder::new()
                .name("icons".to_owned())
                .spawn(move || draw_wanted(&wanted, &sender, wake.as_ref()))
            {
                Ok(_) => self.drawing = true,
                Err(error) => warn!("an icon thread cannot be started: {error}"),
            }
        }
        self.drawing
    }

    fn ask(&mut self, names: &[String], drawing: Drawing) -> bool {
        match self.coming.entry(names.to_vec()) {
            Entry::Occupied(coming) if *coming.get() == drawing => return true,
            Entry::Occupied(mut coming) => {
                coming.insert(drawing);
            }
            Entry::Vacant(coming) => {
                coming.insert(drawing);
            }
        }
        if let Some(strokes) = names
            .first()
            .and_then(|name| meridian_icons::drawn::strokes(name))
        {
            let outcome = svg::stroked(
                strokes,
                drawing.pixels,
                meridian_icons::drawn::width(drawing.size()),
            )
            .map_or(Outcome::Missing, |painted| Outcome::Loaded {
                picture: Picture::Painted(painted),
                symbolic: true,
                source: Some(Source::Widget),
            });
            let drawn = Drawn {
                theme: self.theme.clone(),
                revision: self.theme_revision,
                key: (names.to_vec(), drawing),
                outcome,
                accent: None,
            };
            // The receiver is kept beside the sender.
            let _ = self.sender.send(drawn);
            notify_wake(&self.wanted, self.wake.as_ref());
            return true;
        }
        self.wanted
            .asked
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .sizes
            .insert((self.theme.clone(), names.to_vec()), drawing);
        self.wanted.changed.notify_one();
        if !self.ensure_workers() {
            // Asked for again, so that the next ask tries again.
            self.coming.clear();
        }
        self.drawing
    }
}

fn file_stamp(path: &Path) -> Option<FileStamp> {
    let meta = std::fs::metadata(path).ok()?;
    Some(FileStamp {
        len: meta.len(),
        modified: meta.modified().ok(),
        dev: meta.dev(),
        ino: meta.ino(),
    })
}

fn content_hash(data: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for &byte in data {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

fn next_job(wanted: &Wanted) -> Option<JobRequest> {
    let mut asked = wanted.asked.lock().unwrap_or_else(PoisonError::into_inner);
    loop {
        if asked.closed {
            return None;
        }
        if let Some(key) = asked.sizes.keys().next().cloned()
            && let Some(drawing) = asked.sizes.remove(&key)
        {
            return Some(JobRequest {
                theme: key.0,
                key: (key.1, drawing),
                accent: asked.accent,
                previous: None,
            });
        }
        if let Some(key) = asked.revalidate.keys().next().cloned()
            && let Some(previous) = asked.revalidate.remove(&key)
        {
            asked.revalidating_in_flight += 1;
            return Some(JobRequest {
                theme: key.0,
                key: key.1,
                accent: asked.accent,
                previous: Some(previous),
            });
        }
        asked = wanted
            .changed
            .wait(asked)
            .unwrap_or_else(PoisonError::into_inner);
    }
}

fn previous_file(
    previous: Option<&Revalidate>,
) -> Option<(&Path, bool, &Option<FileStamp>, usize, u64)> {
    match previous.filter(|prev| prev.has_icon)?.source.as_ref()? {
        Source::File {
            path,
            symbolic,
            stamp,
            content_len,
            content_hash,
        } => Some((
            path.as_path(),
            *symbolic,
            stamp,
            *content_len,
            *content_hash,
        )),
        Source::Widget | Source::FallbackWidget => None,
    }
}

fn resolve_file(
    file: &Path,
    symbolic: bool,
    drawing: Drawing,
    accent: u32,
    previous: Option<&Revalidate>,
) -> Option<(Outcome, Option<u32>)> {
    let stamp = file_stamp(file);
    let had_icon = previous.is_some_and(|prev| prev.has_icon);
    let prev_file = previous_file(previous);
    if let Some((prev_path, prev_sym, prev_stamp, _, _)) = prev_file
        && prev_path == file
        && prev_sym == symbolic
        && stamp.is_some()
        && *prev_stamp == stamp
    {
        let source = previous.and_then(|prev| prev.source.clone());
        return Some((Outcome::Unchanged { source }, None));
    }
    let data = match std::fs::read(file) {
        Ok(data) => data,
        Err(error) => {
            warn!("icon {}: {error}", file.display());
            return had_icon.then_some((Outcome::KeepPrevious, None));
        }
    };
    let hash = content_hash(&data);
    let source = Some(Source::File {
        path: file.to_path_buf(),
        symbolic,
        stamp,
        content_len: data.len(),
        content_hash: hash,
    });
    if let Some((_, prev_sym, _, prev_len, prev_hash)) = prev_file
        && prev_sym == symbolic
        && prev_len == data.len()
        && prev_hash == hash
    {
        return Some((Outcome::Unchanged { source }, None));
    }
    match drawn_bytes(file, &data, drawing.pixels, symbolic, accent) {
        Ok((picture, accented)) => Some((
            Outcome::Loaded {
                picture,
                symbolic,
                source,
            },
            accented.then_some(accent),
        )),
        Err(error) => {
            warn!("icon {}: {error}", file.display());
            had_icon.then_some((Outcome::KeepPrevious, None))
        }
    }
}

fn resolve_icon(
    icons: &IconTheme,
    names: &[String],
    drawing: Drawing,
    accent: u32,
    previous: Option<&Revalidate>,
) -> (Outcome, Option<u32>) {
    let widget = names
        .iter()
        .enumerate()
        .find_map(|(index, name)| Some((index, meridian_icons::drawn::strokes(name)?)));
    let search = widget.map_or(names, |(index, _)| &names[..index]);
    if let Some((name, file)) = icons.find_first(search, drawing.size(), drawing.scale) {
        let symbolic = name.ends_with("-symbolic");
        if let Some(resolved) = resolve_file(&file, symbolic, drawing, accent, previous) {
            return resolved;
        }
    }
    if let Some((_, strokes)) = widget {
        if previous.is_some_and(|prev| prev.has_icon && prev.source == Some(Source::FallbackWidget))
        {
            return (
                Outcome::Unchanged {
                    source: Some(Source::FallbackWidget),
                },
                None,
            );
        }
        if let Some(painted) = svg::stroked(
            strokes,
            drawing.pixels,
            meridian_icons::drawn::width(drawing.size()),
        ) {
            return (
                Outcome::Loaded {
                    picture: Picture::Painted(painted),
                    symbolic: true,
                    source: Some(Source::FallbackWidget),
                },
                None,
            );
        }
    }
    if previous.is_some_and(|prev| !prev.has_icon) {
        (Outcome::Unchanged { source: None }, None)
    } else {
        (Outcome::Missing, None)
    }
}

fn notify_wake(wanted: &Wanted, wake: Option<&Wake>) {
    let Some(wake) = wake else {
        return;
    };
    if !wanted.wake_pending.swap(true, Ordering::SeqCst) {
        wake();
    }
}

fn deliver_drawn(
    wanted: &Wanted,
    sender: &mpsc::Sender<Drawn>,
    wake: Option<&Wake>,
    drawn: Drawn,
    is_revalidation: bool,
) -> bool {
    let changed = matches!(drawn.outcome, Outcome::Loaded { .. } | Outcome::Missing);
    let sent = sender.send(drawn).is_ok();
    let batch_done = if is_revalidation {
        let mut asked = wanted.asked.lock().unwrap_or_else(PoisonError::into_inner);
        asked.revalidating_in_flight = asked.revalidating_in_flight.saturating_sub(1);
        asked.revalidate.is_empty() && asked.revalidating_in_flight == 0
    } else {
        true
    };
    if !sent {
        return false;
    }
    if changed || batch_done {
        notify_wake(wanted, wake);
    }
    true
}

fn draw_wanted(wanted: &Wanted, sender: &mpsc::Sender<Drawn>, wake: Option<&Wake>) {
    // Below what is on screen, which a burst of icons on every core would
    // otherwise hold up, though never left without a share, as a canvas
    // may wait to show until they are drawn.
    if let Err(error) = rustix::process::setpriority_process(None, NICE) {
        warn!("an icon thread keeps its priority: {error}");
    }
    while let Some(job) = next_job(wanted) {
        let icons = if watch::active() {
            IconTheme::cached_trusted(&job.theme)
        } else {
            IconTheme::cached(&job.theme)
        };
        watch::follow(&job.theme, &icons, wake);
        let revision = icons.loaded_revision();
        let is_revalidation = job.previous.is_some();
        let (outcome, accent) = resolve_icon(
            &icons,
            &job.key.0,
            job.key.1,
            job.accent,
            job.previous.as_ref(),
        );
        let drawn = Drawn {
            outcome,
            accent,
            theme: job.theme,
            revision,
            key: job.key,
        };
        if !deliver_drawn(wanted, sender, wake, drawn, is_revalidation) {
            return;
        }
    }
}

#[derive(Debug, thiserror::Error)]
enum DrawError {
    #[error("unread: {0}")]
    Unread(#[from] std::io::Error),
    #[error("no pixels to draw it in at {0}x{1}")]
    NoPixels(u32, u32),
    #[error("not an SVG: {0}")]
    Svg(#[from] usvg::Error),
    #[error("not a PNG: {0}")]
    Png(#[from] png::DecodingError),
}

#[cfg(test)]
fn drawn(
    file: &Path,
    pixels: (u32, u32),
    symbolic: bool,
    accent: u32,
) -> Result<(Picture, bool), DrawError> {
    let data = std::fs::read(file)?;
    drawn_bytes(file, &data, pixels, symbolic, accent)
}

fn drawn_svg(
    data: &[u8],
    (width, height): (u32, u32),
    symbolic: bool,
    accent: u32,
) -> Result<(Picture, bool), DrawError> {
    let accented = !symbolic && marks_accent(data);
    let style_sheet = if symbolic {
        Some(SYMBOLIC.to_owned())
    } else {
        accented.then(|| accent_sheet(accent))
    };
    let options = usvg::Options {
        style_sheet,
        // An icon is drawn from itself alone, never from other files.
        image_href_resolver: usvg::ImageHrefResolver {
            resolve_data: usvg::ImageHrefResolver::default_data_resolver(),
            resolve_string: Box::new(|_, _| None),
        },
        ..usvg::Options::default()
    };
    let tree = usvg::Tree::from_data(data, &options)?;
    if let Ok(painted) = svg::painted(&tree, (width, height)) {
        return Ok((Picture::Painted(painted), accented));
    }
    let mut pixmap = Pixmap::new(width, height).ok_or(DrawError::NoPixels(width, height))?;
    let size = tree.size();
    let scale = Transform::from_scale(width as f32 / size.width(), height as f32 / size.height());
    resvg::render(&tree, scale, &mut pixmap.as_mut());
    Ok((Picture::Pixels(pixmap), accented))
}

fn drawn_bytes(
    file: &Path,
    data: &[u8],
    (width, height): (u32, u32),
    symbolic: bool,
    accent: u32,
) -> Result<(Picture, bool), DrawError> {
    if width == 0 || height == 0 {
        return Err(DrawError::NoPixels(width, height));
    }
    if file.extension().is_some_and(|extension| extension == "svg") {
        return drawn_svg(data, (width, height), symbolic, accent);
    }
    let mut pixmap = Pixmap::new(width, height).ok_or(DrawError::NoPixels(width, height))?;
    let image = Pixmap::decode_png(data)?;
    pixmap.draw_pixmap(
        0,
        0,
        image.as_ref(),
        &PixmapPaint {
            quality: FilterQuality::Bicubic,
            ..PixmapPaint::default()
        },
        Transform::from_scale(
            width as f32 / image.width() as f32,
            height as f32 / image.height() as f32,
        ),
        None,
    );
    if symbolic {
        // A symbolic picture is all foreground, as far as it covers.
        for pixel in pixmap.data_mut().as_chunks_mut::<4>().0 {
            pixel[..3].fill(0);
        }
    }
    Ok((Picture::Pixels(pixmap), false))
}

/// How an icon `size` large is drawn on an output at `scale`.
pub fn icon_pixels(size: Size<f64, Physical>, scale: f64) -> Drawing {
    let whole = |length: f64| length.round().max(1.0) as u32;
    let factor = scale.max(1e-6);
    Drawing {
        pixels: (whole(size.w), whole(size.h)),
        logical: whole(size.w.max(size.h) / factor),
        scale: scale.ceil().max(1.0) as u32,
    }
}

fn icon_scale_bucket(scale: f64) -> f64 {
    if !scale.is_finite() || scale <= 0.0 {
        return 1.0;
    }
    if scale < ICON_BUCKET_MIN {
        let mut bucket = 0.5;
        while scale < bucket * 0.5 - 1e-4 && bucket > 1.0 / 64.0 {
            bucket *= 0.5;
        }
        bucket
    } else if scale > ICON_BUCKET_MAX {
        let max_scale = f64::from(meridian_canvas::limits::SCALE);
        let mut bucket = 2.0;
        while scale > bucket * ICON_BUCKET_MAX && bucket < max_scale {
            bucket *= 2.0;
        }
        bucket
    } else {
        1.0
    }
}

/// How an icon of canonical logical `size` is drawn under ancestor
/// `placing_scale` on an output at `output_scale`, quantized to power-of-two
/// scale buckets so continuous zoom or hover animations reuse cached textures.
pub fn scaled_icon_pixels(
    size: Size<f64, Logical>,
    placing_scale: (f64, f64),
    output_scale: Scale<f64>,
) -> Drawing {
    let bucket = icon_scale_bucket(placing_scale.0.max(placing_scale.1));
    let physical = Size::from((
        size.w * output_scale.x * bucket,
        size.h * output_scale.y * bucket,
    ));
    let mut drawing = icon_pixels(physical, output_scale.x);
    if bucket < 1.0 {
        // Keep the unscaled optical tier so downscaled icons never swap art
        // across theme size directories mid-animation.
        let natural = Size::from((size.w * output_scale.x, size.h * output_scale.y));
        drawing.logical = icon_pixels(natural, output_scale.x).logical;
    }
    drawing
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at_one(pixels: (u32, u32)) -> Drawing {
        Drawing {
            pixels,
            logical: pixels.0.max(pixels.1),
            scale: 1,
        }
    }

    #[test]
    fn an_icon_is_looked_for_at_its_size_on_the_layout() {
        assert_eq!(Drawing::square(32, 2.0).size(), 16);
        assert_eq!(Drawing::square(48, 2.0).size(), 24);
        assert_eq!(Drawing::square(32, 1.0).size(), 32);
        assert_eq!(icon_pixels(Size::new(24.0, 24.0), 1.5).size(), 16);
        assert_eq!(icon_pixels(Size::new(36.0, 36.0), 1.5).size(), 24);
        assert_eq!(icon_pixels(Size::new(48.0, 48.0), 1.5).size(), 32);
        assert_eq!(icon_pixels(Size::new(36.0, 36.0), 1.5).scale, 2);
    }

    fn svg(body: &str) -> std::path::PathBuf {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let file = std::env::temp_dir().join(format!(
            "meridian-icon-{}-{}.svg",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::write(
            &file,
            format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16">{body}</svg>"#
            ),
        )
        .expect("an icon written");
        file
    }

    fn pixels(picture: Picture) -> Vec<u8> {
        let painted = match picture {
            Picture::Pixels(pixmap) => return pixmap.data().to_vec(),
            Picture::Painted(painted) => painted,
        };
        let mut gpu = crate::gpu::testing::Gpu::any().expect("a GPU");
        let size = painted.bounds.size;
        let target =
            crate::gpu::texture(&mut gpu.renderer, "test", (size.w, size.h)).expect("a texture");
        let job = Job {
            painted: &painted,
            target: &target,
            at: Point::from((0, 0)),
        };
        color_glyphs::draw(&mut gpu.renderer, &mut Rasterizer::default(), &[job]).expect("drawn");
        crate::gpu::testing::read(&mut gpu.renderer, &target, painted.bounds)
            .expect("read back")
            .pixels
    }

    #[test]
    fn each_part_of_a_symbolic_icon_is_drawn_in_its_own_colour() {
        let file = svg(concat!(
            r##"<style>rect { fill: #ffffff }</style>"##,
            r##"<rect x="0" y="0" width="4" height="8" fill="#123456"/>"##,
            r##"<path d="M4 0h4v8h-4z" style="fill:#2e3436"/>"##,
            r##"<path class="error" d="M8 0h4v8h-4z" fill="#123456"/>"##,
            r##"<path class="success" d="M12 0h4v8h-4z" fill="#123456" opacity="0.5"/>"##,
            r##"<path d="M0 12h16" fill="none" stroke="#2e3436" stroke-width="2"/>"##,
            r##"<path d="M0 14h8v2h-8z" fill="none" stroke="none"/>"##,
        ));
        let pixels = pixels(drawn(&file, (16, 16), true, 0).expect("drawn").0);
        std::fs::remove_file(&file).expect("the icon removed");
        let pixel = |x: u32, y: u32| {
            let at = (y * 16 + x) as usize * 4;
            <[u8; 4]>::try_from(&pixels[at..at + 4]).expect("a pixel")
        };
        assert_eq!(pixel(2, 4), [0, 0, 0, 255], "foreground, over its styles");
        assert_eq!(
            pixel(6, 4),
            [0, 0, 0, 255],
            "foreground, over its own style"
        );
        assert_eq!(pixel(10, 4), [0, 0, 255, 255], "error");
        assert_eq!(pixel(14, 4), [128, 0, 0, 128], "half success");
        assert_eq!(pixel(4, 12), [0, 0, 0, 255], "a stroke in the foreground");
        assert_eq!(pixel(4, 15), [0; 4], "nothing where nothing is painted");
    }

    fn workspace_icons(relative: &str) -> Option<std::path::PathBuf> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(relative);
        if path.is_dir() {
            return Some(path);
        }
        assert!(
            !Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../Cargo.toml")).is_file(),
            "missing workspace icon directory at {}",
            path.display()
        );
        None
    }

    #[test]
    fn meridians_symbolic_icons_cover_in_one_colour_what_they_cover_drawn_as_they_are() {
        fn symbolic(directory: &Path, found: &mut Vec<std::path::PathBuf>) {
            for entry in std::fs::read_dir(directory).expect("a directory of icons") {
                let path = entry.expect("an entry").path();
                if path.is_dir() {
                    symbolic(&path, found);
                } else if path.to_string_lossy().ends_with("-symbolic.svg") {
                    found.push(path);
                }
            }
        }
        let Some(icons) = workspace_icons("../../data/icons") else {
            return;
        };
        let mut files = Vec::new();
        symbolic(&icons, &mut files);
        assert!(files.len() > 150, "{} icons", files.len());
        for file in files {
            let data = std::fs::read(&file).expect("an icon");
            let coverage = |style_sheet: Option<String>| {
                let options = usvg::Options {
                    style_sheet,
                    ..usvg::Options::default()
                };
                let tree = usvg::Tree::from_data(&data, &options).expect("an icon read");
                let mut pixmap = Pixmap::new(32, 32).expect("pixels");
                resvg::render(&tree, Transform::from_scale(2.0, 2.0), &mut pixmap.as_mut());
                pixmap
                    .pixels()
                    .iter()
                    .map(|pixel| pixel.alpha())
                    .collect::<Vec<u8>>()
            };
            let (own, coloured) = (coverage(None), coverage(Some(SYMBOLIC.to_owned())));
            let apart = own
                .iter()
                .zip(&coloured)
                .filter(|(own, coloured)| own.abs_diff(**coloured) > 8)
                .count();
            assert_eq!(apart, 0, "{}", file.display());
        }
    }

    #[test]
    fn meridians_full_colour_icons_are_all_painted_on_the_gpu() {
        fn full_colour(directory: &Path, found: &mut Vec<std::path::PathBuf>) {
            for entry in std::fs::read_dir(directory).expect("a directory of icons") {
                let path = entry.expect("an entry").path();
                if path.is_dir() {
                    full_colour(&path, found);
                } else if path.extension().is_some_and(|extension| extension == "svg")
                    && !path.to_string_lossy().ends_with("-symbolic.svg")
                {
                    found.push(path);
                }
            }
        }
        let Some(theme) = workspace_icons("../../data/icons/Meridian") else {
            return;
        };
        let mut files = Vec::new();
        full_colour(&theme, &mut files);
        assert!(files.len() > 300, "{} icons", files.len());
        let options = usvg::Options {
            style_sheet: Some(accent_sheet(0xe62d42)),
            ..usvg::Options::default()
        };
        for file in files {
            let data = std::fs::read(&file).expect("an icon");
            let tree = usvg::Tree::from_data(&data, &options).expect("an icon read");
            assert!(
                svg::painted(&tree, (64, 64)).is_ok(),
                "{} is left to resvg",
                file.display()
            );
        }
    }

    #[test]
    fn a_full_colour_icon_keeps_its_colours_and_reads_no_other_file() {
        let outside = svg(r##"<rect width="16" height="16" fill="#00ff00"/>"##);
        let file = svg(&format!(
            r##"<rect width="16" height="8" fill="#ff0000"/><image y="8" width="16" height="8" href="{}"/>"##,
            outside.display()
        ));
        let pixels = pixels(drawn(&file, (32, 32), false, 0).expect("drawn").0);
        std::fs::remove_file(&file).expect("the icon removed");
        std::fs::remove_file(&outside).expect("the other removed");
        assert_eq!(&pixels[..4], [255, 0, 0, 255]);
        let below = (24 * 32 + 16) * 4;
        assert_eq!(&pixels[below..below + 4], [0, 0, 0, 0]);
    }

    #[test]
    fn a_full_colour_icons_accent_parts_are_drawn_in_the_accent() {
        let file = svg(concat!(
            r##"<rect class="accent" width="8" height="8" fill="#3584e4"/>"##,
            r##"<rect class="accent-deep" x="8" width="8" height="8" fill="#3584e4"/>"##,
            r##"<rect y="8" width="16" height="8" fill="#ff0000"/>"##,
        ));
        let (picture, accented) = drawn(&file, (16, 16), false, 0x00ff00).expect("drawn");
        let colours = pixels(picture);
        assert!(accented);
        let tones = meridian_accent::icon_tones(0x00ff00);
        let rgba = |tone: u32| [(tone >> 16) as u8, (tone >> 8) as u8, tone as u8, 255];
        assert_eq!(&colours[..4], rgba(tones.base), "the front in the accent");
        assert_eq!(
            &colours[12 * 4..13 * 4],
            rgba(tones.deep),
            "the back a step deeper"
        );
        let below = (12 * 16 + 8) * 4;
        assert_eq!(
            &colours[below..below + 4],
            [255, 0, 0, 255],
            "its own colour"
        );
        let plain = svg(r##"<rect width="16" height="16" fill="#3584e4"/>"##);
        let (picture, accented) = drawn(&plain, (16, 16), false, 0x00ff00).expect("drawn");
        assert!(!accented);
        assert_eq!(
            &pixels(picture)[..4],
            [0x35, 0x84, 0xe4, 255],
            "as the file has it"
        );
        std::fs::remove_file(&file).expect("the icon removed");
        std::fs::remove_file(&plain).expect("the other removed");
    }

    #[test]
    fn a_full_colour_icons_accent_gradient_stops_recolour() {
        let file = svg(concat!(
            r##"<defs><linearGradient id="g" x1="0" y1="0" x2="0" y2="1">"##,
            r##"<stop offset="0%" class="accent-deep-stop" stop-color="#3584e4"/>"##,
            r##"<stop offset="100%" class="accent-deep-stop" stop-color="#3584e4"/>"##,
            r##"</linearGradient></defs><rect width="16" height="16" fill="url(#g)"/>"##,
        ));
        let (picture, accented) = drawn(&file, (16, 16), false, 0x00ff00).expect("drawn");
        let colours = pixels(picture);
        std::fs::remove_file(&file).expect("the icon removed");
        assert!(accented);
        let deep = meridian_accent::icon_tones(0x00ff00).deep;
        let expected = [(deep >> 16) as u8, (deep >> 8) as u8, deep as u8, 255];
        assert_eq!(&colours[..4], expected, "gradient stop follows accent-deep");
    }

    #[test]
    fn another_accent_or_theme_counts_as_a_change_of_icons() {
        let icons = Icons::default();
        icons.prepare("Meridian");
        icons.set_accent(0x3584e4);
        let before = icons.changes();
        icons.set_accent(0x3584e4);
        icons.prepare("Meridian");
        assert_eq!(icons.changes(), before, "the same accent and theme");
        icons.set_accent(0xe62d42);
        assert!(icons.changes() > before, "another accent");
        let before = icons.changes();
        icons.prepare("Other");
        assert!(icons.changes() > before, "another theme");
    }

    #[test]
    fn theme_reload_with_same_name_revalidates_in_place_without_blanking() {
        let icons = Icons::default();
        icons.prepare("Meridian");
        let names = vec![
            "org.example.DemoApp".to_owned(),
            "application-x-executable-symbolic".to_owned(),
        ];
        let drawing = at_one((64, 64));
        let key = (names.clone(), drawing);
        {
            let mut kept = icons.0.borrow_mut();
            let (used, revision) = (kept.generation, kept.theme_revision);
            kept.drawing = true;
            kept.loaded.insert(
                key.clone(),
                Loaded {
                    icon: None,
                    used,
                    accented: false,
                    revision,
                    source: None,
                },
            );
            kept.coming.insert(names.clone(), drawing);
            #[cfg(debug_assertions)]
            kept.warned_missing.insert(names.clone());
            kept.wanted
                .asked
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .sizes
                .insert(("Meridian".to_owned(), names), drawing);
        }
        let before = icons.changes();
        simulate_reload(&icons);
        assert_eq!(icons.changes(), before);
        let kept = icons.0.borrow();
        assert!(kept.loaded.contains_key(&key));
        assert!(kept.coming.is_empty());
        assert!(kept.revalidating.contains(&key));
        #[cfg(debug_assertions)]
        assert!(kept.warned_missing.is_empty());
        let asked = kept
            .wanted
            .asked
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        assert!(asked.sizes.is_empty());
        assert!(asked.revalidate.contains_key(&("Meridian".to_owned(), key)));
    }

    #[test]
    fn stale_revision_drawn_icon_is_discarded_by_take_up() {
        let mut gpu = crate::gpu::testing::Gpu::any().expect("a GPU");
        let icons = Icons::default();
        icons.prepare("Meridian");
        let stale_revision = icons.0.borrow().theme_revision.wrapping_sub(1);
        let key = (vec!["demo".to_owned()], at_one((16, 16)));
        icons
            .0
            .borrow()
            .sender
            .send(Drawn {
                theme: "Meridian".to_owned(),
                revision: stale_revision,
                key: key.clone(),
                outcome: Outcome::Missing,
                accent: None,
            })
            .expect("send stale drawn");
        assert_eq!(
            icons.take_up(&mut gpu.renderer, &mut Rasterizer::default()),
            (0, 0)
        );
        assert!(
            !icons.0.borrow().loaded.contains_key(&key),
            "stale-revision result must not enter cache"
        );
    }

    #[test]
    fn icons_in_another_accent_go_and_the_rest_stay() {
        let mut gpu = crate::gpu::testing::Gpu::any().expect("a GPU");
        let icons = Icons::default();
        icons.prepare("Meridian");
        icons.set_accent(0x3584e4);
        let revision = icons.0.borrow().theme_revision;
        for (name, accented) in [("folder", true), ("text-x-generic", false)] {
            let texture =
                crate::gpu::texture(&mut gpu.renderer, "test", (8, 8)).expect("a texture");
            icons.0.borrow_mut().loaded.insert(
                (vec![name.to_owned()], at_one((8, 8))),
                Loaded {
                    icon: Some(Icon {
                        texture,
                        symbolic: false,
                    }),
                    used: 0,
                    accented,
                    revision,
                    source: None,
                },
            );
        }
        icons.set_accent(0x3584e4);
        assert_eq!(
            icons.0.borrow().loaded.len(),
            2,
            "the same accent keeps both"
        );
        icons.set_accent(0xe62d42);
        let kept = |name: &str| {
            icons
                .0
                .borrow()
                .loaded
                .contains_key(&(vec![name.to_owned()], at_one((8, 8))))
        };
        assert!(!kept("folder"), "drawn again in the new accent");
        assert!(kept("text-x-generic"), "no part in the accent");
    }

    #[test]
    fn a_widget_icon_is_drawn_for_meridian_without_any_theme() {
        let mut gpu = crate::gpu::testing::Gpu::any().expect("a GPU");
        let icons = Icons::default();
        icons.prepare("no-such-theme");
        let name = "go-next-symbolic";
        assert!(!icons.want("no-such-theme", &[name.to_owned()], at_one((16, 16))));
        assert_eq!(
            icons.take_up(&mut gpu.renderer, &mut Rasterizer::default()),
            (1, 1)
        );
        assert!(!icons.0.borrow().drawing, "no thread looked in a theme");
        let icon = icons.icon(&[name], at_one((16, 16))).expect("the icon");
        assert!(icon.symbolic);
        let pixels = crate::gpu::testing::read(
            &mut gpu.renderer,
            &icon.texture,
            crate::geometry::Rectangle::from_size((16, 16).into()),
        )
        .expect("read back")
        .pixels;
        let pixel = |x: usize, y: usize| {
            <[u8; 4]>::try_from(&pixels[(y * 16 + x) * 4..][..4]).expect("a pixel")
        };
        let [red, green, blue, alpha] = pixel(8, 5);
        assert_eq!([red, green, blue], [0; 3], "in the foreground");
        assert!(alpha > 160, "on the stroke: {alpha}");
        assert_eq!(pixel(2, 8), [0; 4], "beside it");
        assert_eq!(pixel(13, 8), [0; 4], "past its tip");
    }

    #[test]
    fn a_fallback_widget_icon_is_not_drawn_before_asking_the_theme() {
        let icons = Icons::default();
        icons.prepare("no-such-theme");
        let names = [
            "custom-icon-symbolic".to_owned(),
            "go-next-symbolic".to_owned(),
        ];
        assert!(!icons.want("no-such-theme", &names, at_one((16, 16))));
        assert!(
            icons.0.borrow().drawing,
            "the earlier name is looked up in the theme first"
        );
    }

    #[test]
    fn scaled_icon_pixels_uses_canonical_power_of_two_buckets() {
        let size = Size::from((112.0, 112.0));
        let output = Scale::from(1.75);
        let natural = icon_pixels(Size::from((112.0 * 1.75, 112.0 * 1.75)), 1.75);

        // Rest (0.57x), intermediate hover frames, peak (1.0x), and slight
        // spring overshoot all map to the exact canonical peak drawing.
        for scale in [0.5, 0.5714, 0.72, 0.89, 0.95, 1.0, 1.05, 1.25] {
            assert_eq!(
                scaled_icon_pixels(size, (scale, scale), output),
                natural,
                "scale={scale}"
            );
        }

        // Deeper downscales use power-of-two half buckets while keeping the
        // canonical optical logical size.
        let half = scaled_icon_pixels(size, (0.4, 0.4), output);
        assert_eq!(half.pixels, (98, 98));
        assert_eq!(half.logical, natural.logical);
        assert_eq!(scaled_icon_pixels(size, (0.25, 0.25), output), half);

        let quarter = scaled_icon_pixels(size, (0.2, 0.2), output);
        assert_eq!(quarter.pixels, (49, 49));
        assert_eq!(quarter.logical, natural.logical);

        // Larger static upscales quantize to 2x, 4x buckets.
        let double = scaled_icon_pixels(Size::from((32.0, 32.0)), (2.0, 2.0), Scale::from(1.0));
        assert_eq!(double.pixels, (64, 64));
        assert_eq!(double.logical, 64);
        assert_eq!(
            scaled_icon_pixels(Size::from((32.0, 32.0)), (1.5, 1.5), Scale::from(1.0)),
            double
        );
    }

    fn quarter_budget_size(renderer: &mut Renderer) -> (i32, i32) {
        for height in (512..=1024).rev().step_by(32) {
            let size = (1024, height);
            let texture = crate::gpu::texture_of(renderer, "test", DrmFourcc::Abgr8888, size)
                .expect("a texture");
            let bytes = texture.bytes();
            if bytes * 4 <= MAX_BYTES && bytes * 5 > MAX_BYTES {
                return size;
            }
        }
        panic!("no test texture size sits between 1/5 and 1/4 of {MAX_BYTES}");
    }

    #[test]
    fn icons_not_drawn_lately_go_once_there_are_too_many() {
        let mut gpu = crate::gpu::testing::Gpu::any().expect("a GPU");
        let icons = Icons::default();
        icons.prepare("Adwaita");
        // Five textures each just under a quarter of MAX_BYTES: four fit, five evict.
        let size = quarter_budget_size(&mut gpu.renderer);
        let revision = icons.0.borrow().theme_revision;
        for (name, used) in [
            ("older", 0),
            ("old", 1),
            ("lately", 2),
            ("now", 3),
            ("too", 3),
        ] {
            let texture =
                crate::gpu::texture_of(&mut gpu.renderer, "test", DrmFourcc::Abgr8888, size)
                    .expect("a texture");
            icons.0.borrow_mut().loaded.insert(
                (vec![name.to_owned()], at_one((8, 8))),
                Loaded {
                    icon: Some(Icon {
                        texture,
                        symbolic: false,
                    }),
                    used,
                    accented: false,
                    revision,
                    source: None,
                },
            );
        }
        icons.0.borrow_mut().generation = 2;
        icons.prepare("Adwaita");
        let kept = |name: &str| {
            icons
                .0
                .borrow()
                .loaded
                .contains_key(&(vec![name.to_owned()], at_one((8, 8))))
        };
        assert!(!kept("older"), "the least lately drawn goes");
        assert!(
            ["old", "lately", "now", "too"].into_iter().all(kept),
            "the rest fit"
        );
        icons.prepare("AdwaitaLegacy");
        assert!(
            icons.0.borrow().loaded.is_empty(),
            "another theme starts over"
        );
    }

    #[test]
    fn icon_cache_budget_counts_actual_texture_bytes() {
        let mut gpu = crate::gpu::testing::Gpu::any().expect("a GPU");
        let icons = Icons::default();
        icons.prepare("Adwaita");
        let revision = icons.0.borrow().theme_revision;
        // Five 8-byte-per-pixel 720x720 textures: raw w*h*4 would be ~9.9 MiB
        // (under 16 MiB), whereas actual GPU memory is ~19.8 MiB (over 16 MiB).
        let side = 720;
        for (index, name) in ["a", "b", "c", "d", "e"].into_iter().enumerate() {
            let texture = crate::gpu::texture_of(
                &mut gpu.renderer,
                "test",
                DrmFourcc::Abgr16161616f,
                (side, side),
            )
            .expect("a texture");
            icons.0.borrow_mut().loaded.insert(
                (vec![name.to_owned()], at_one((8, 8))),
                Loaded {
                    icon: Some(Icon {
                        texture,
                        symbolic: false,
                    }),
                    used: index as u64,
                    accented: false,
                    revision,
                    source: None,
                },
            );
        }
        icons.0.borrow_mut().generation = 3;
        icons.prepare("Adwaita");
        assert!(
            !icons
                .0
                .borrow()
                .loaded
                .contains_key(&(vec!["a".to_owned()], at_one((8, 8)))),
            "eviction must use actual texture.bytes() rather than width * height * 4"
        );
    }

    #[test]
    fn icons_the_last_frame_drew_stay_however_many_there_are() {
        let mut gpu = crate::gpu::testing::Gpu::any().expect("a GPU");
        let icons = Icons::default();
        icons.prepare("Adwaita");
        let revision = icons.0.borrow().theme_revision;
        for name in ["one", "two", "three", "four", "five"] {
            let texture =
                crate::gpu::texture_of(&mut gpu.renderer, "test", DrmFourcc::Abgr8888, (960, 960))
                    .expect("a texture");
            icons.0.borrow_mut().loaded.insert(
                (vec![name.to_owned()], at_one((8, 8))),
                Loaded {
                    icon: Some(Icon {
                        texture,
                        symbolic: false,
                    }),
                    used: 1,
                    accented: false,
                    revision,
                    source: None,
                },
            );
        }
        // A frame not yet shown may still draw them.
        icons.prepare("Adwaita");
        assert_eq!(icons.0.borrow().loaded.len(), 5);
    }

    fn seed_icon(gpu: &mut crate::gpu::testing::Gpu, name: &str) -> (Icons, Key, Texture) {
        let icons = Icons::default();
        icons.prepare("Meridian");
        let key = (vec![name.to_owned()], at_one((16, 16)));
        let original = crate::gpu::texture(&mut gpu.renderer, "test", (16, 16)).expect("a texture");
        {
            let mut kept = icons.0.borrow_mut();
            let used = kept.generation;
            let revision = kept.theme_revision;
            kept.drawing = true;
            kept.loaded.insert(
                key.clone(),
                Loaded {
                    icon: Some(Icon {
                        texture: original.clone(),
                        symbolic: false,
                    }),
                    used,
                    accented: false,
                    revision,
                    source: None,
                },
            );
        }
        (icons, key, original)
    }

    fn simulate_reload(icons: &Icons) -> u64 {
        {
            let mut kept = icons.0.borrow_mut();
            kept.theme_revision = kept.theme_revision.wrapping_sub(1);
        }
        icons.prepare("Meridian");
        icons.0.borrow().theme_revision
    }

    fn send_outcome(icons: &Icons, revision: u64, key: Key, outcome: Outcome) {
        icons
            .0
            .borrow()
            .sender
            .send(Drawn {
                theme: "Meridian".to_owned(),
                revision,
                key,
                outcome,
                accent: None,
            })
            .expect("send drawn outcome");
    }

    #[test]
    fn theme_reload_keeps_unchanged_and_transiently_errored_icons_without_redraw() {
        let mut gpu = crate::gpu::testing::Gpu::any().expect("a GPU");
        let (icons, key, original) = seed_icon(&mut gpu, "org.example.DemoApp");
        let (names, drawing) = (&key.0, key.1);
        let changes_before = icons.changes();
        let taken_before = icons.taken();

        let rev = simulate_reload(&icons);
        assert!(icons.coming(), "revalidation should be in flight");
        assert!(icons.want("Meridian", names, drawing));
        assert!(icons.icon(names, drawing).unwrap().texture.same(&original));
        assert_eq!(icons.changes(), changes_before);

        send_outcome(
            &icons,
            rev,
            key.clone(),
            Outcome::Unchanged { source: None },
        );
        assert_eq!(
            icons.take_up(&mut gpu.renderer, &mut Rasterizer::default()),
            (0, 0)
        );
        assert!(!icons.coming());
        assert_eq!(icons.changes(), changes_before, "unchanged skips redraw");
        assert_eq!(icons.taken(), taken_before, "unchanged skips upload");
        assert!(icons.icon(names, drawing).unwrap().texture.same(&original));

        let rev = simulate_reload(&icons);
        send_outcome(&icons, rev, key.clone(), Outcome::KeepPrevious);
        assert_eq!(
            icons.take_up(&mut gpu.renderer, &mut Rasterizer::default()),
            (0, 0)
        );
        assert!(icons.icon(names, drawing).unwrap().texture.same(&original));
        assert_eq!(icons.changes(), changes_before);
    }

    #[test]
    fn theme_reload_swaps_updated_icon_atomically_and_removes_confirmed_missing() {
        let mut gpu = crate::gpu::testing::Gpu::any().expect("a GPU");
        let (icons, key, original) = seed_icon(&mut gpu, "org.example.DemoApp");
        let (names, drawing) = (&key.0, key.1);
        let changes_before = icons.changes();
        let taken_before = icons.taken();

        let rev = simulate_reload(&icons);
        assert!(icons.icon(names, drawing).unwrap().texture.same(&original));
        let replacement = Pixmap::new(16, 16).expect("pixmap");
        send_outcome(
            &icons,
            rev,
            key.clone(),
            Outcome::Loaded {
                picture: Picture::Pixels(replacement),
                symbolic: false,
                source: None,
            },
        );
        assert_eq!(
            icons.take_up(&mut gpu.renderer, &mut Rasterizer::default()),
            (1, 0)
        );
        let updated = icons.icon(names, drawing).expect("updated icon");
        assert!(!updated.texture.same(&original));
        assert_eq!(icons.changes(), changes_before + 1);
        assert_eq!(icons.taken(), taken_before + 1);

        let rev = simulate_reload(&icons);
        send_outcome(&icons, rev, key.clone(), Outcome::Missing);
        assert_eq!(
            icons.take_up(&mut gpu.renderer, &mut Rasterizer::default()),
            (1, 0)
        );
        assert!(icons.icon(names, drawing).is_none());
        assert_eq!(icons.changes(), changes_before + 2);
    }

    #[test]
    fn resolve_file_skips_unchanged_and_preserves_previous_on_transient_error() {
        let dir = tempfile::tempdir().expect("tempdir");
        let file = dir.path().join("app.svg");
        let red = r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"><rect width="16" height="16" fill="#ff0000"/></svg>"##;
        let blue = r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"><rect width="16" height="16" fill="#0000ff"/></svg>"##;
        std::fs::write(&file, red).expect("write initial svg");

        let drawing = at_one((16, 16));
        let (first, _) = resolve_file(&file, false, drawing, 0, None).expect("initial load");
        let Outcome::Loaded { source, .. } = first else {
            panic!("expected initial load");
        };
        let prev = Revalidate {
            source,
            has_icon: true,
        };

        // Untouched file hits the metadata fast path.
        let (same_stamp, _) =
            resolve_file(&file, false, drawing, 0, Some(&prev)).expect("same stamp");
        assert!(matches!(same_stamp, Outcome::Unchanged { .. }));

        // Reinstalled file (new inode via atomic rename, identical bytes) stays unchanged.
        let tmp = dir.path().join("app.svg.new");
        std::fs::write(&tmp, red).expect("write identical replacement");
        std::fs::rename(&tmp, &file).expect("atomic replace");
        let (same_bytes, _) =
            resolve_file(&file, false, drawing, 0, Some(&prev)).expect("same bytes");
        assert!(matches!(same_bytes, Outcome::Unchanged { .. }));

        // Half-written / corrupt file mid-transaction preserves previous icon instead of blanking.
        std::fs::write(&file, b"<svg").expect("write truncated svg");
        let (corrupt, _) =
            resolve_file(&file, false, drawing, 0, Some(&prev)).expect("corrupt svg");
        assert!(matches!(corrupt, Outcome::KeepPrevious));

        // Actual content change produces a new decoded icon.
        std::fs::write(&file, blue).expect("write updated svg");
        let (changed, _) =
            resolve_file(&file, false, drawing, 0, Some(&prev)).expect("updated svg");
        assert!(matches!(changed, Outcome::Loaded { .. }));
    }

    #[test]
    fn revalidation_coalesces_wakes_for_unchanged_and_burst_updates() {
        use std::sync::atomic::AtomicUsize;

        const COUNT: usize = 24;

        let wanted = Wanted::default();
        let (sender, receiver) = mpsc::channel();
        let wakes = Arc::new(AtomicUsize::new(0));
        let wake_counter = Arc::clone(&wakes);
        let wake: Wake = Arc::new(move || {
            wake_counter.fetch_add(1, Ordering::SeqCst);
        });

        // Queue 24 cached icons for revalidation.
        {
            let mut asked = wanted.asked.lock().unwrap();
            for i in 0..COUNT {
                asked.revalidate.insert(
                    (
                        "Meridian".to_owned(),
                        (vec![format!("icon-{i}")], at_one((16, 16))),
                    ),
                    Revalidate {
                        source: None,
                        has_icon: true,
                    },
                );
            }
        }

        // First 23 unchanged outcomes must not wake the main loop; final one wakes once.
        for i in 0..COUNT {
            let job = next_job(&wanted).expect("queued revalidation job");
            assert!(job.previous.is_some());
            assert!(deliver_drawn(
                &wanted,
                &sender,
                Some(&wake),
                Drawn {
                    theme: job.theme,
                    revision: 1,
                    key: job.key,
                    outcome: Outcome::Unchanged { source: None },
                    accent: None,
                },
                true,
            ));
            let expected_wakes = usize::from(i + 1 == COUNT);
            assert_eq!(wakes.load(Ordering::SeqCst), expected_wakes);
        }
        assert_eq!(receiver.try_iter().count(), COUNT);

        // Clearing wake_pending (as take_up does) re-arms coalesced waking for changed bursts.
        wanted.wake_pending.store(false, Ordering::SeqCst);
        {
            let mut asked = wanted.asked.lock().unwrap();
            for i in 0..5 {
                asked.revalidate.insert(
                    (
                        "Meridian".to_owned(),
                        (vec![format!("changed-{i}")], at_one((16, 16))),
                    ),
                    Revalidate {
                        source: None,
                        has_icon: true,
                    },
                );
            }
        }
        for _ in 0..5 {
            let job = next_job(&wanted).expect("changed revalidation job");
            assert!(deliver_drawn(
                &wanted,
                &sender,
                Some(&wake),
                Drawn {
                    theme: job.theme,
                    revision: 2,
                    key: job.key,
                    outcome: Outcome::Missing,
                    accent: None,
                },
                true,
            ));
        }
        assert_eq!(
            wakes.load(Ordering::SeqCst),
            2,
            "5 changed icons before take_up must coalesce to a single wake"
        );
        assert_eq!(receiver.try_iter().count(), 5);
    }
}
