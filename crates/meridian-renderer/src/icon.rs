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

mod raster;
mod watch;
mod worker;

use std::{
    cell::RefCell,
    collections::{HashSet, hash_map::Entry},
    path::PathBuf,
    sync::{
        Arc, Condvar, Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::SystemTime,
};

#[cfg(test)]
use std::path::Path;

use drm_fourcc::DrmFourcc;
use foldhash::{HashMap, HashMapExt};
use meridian_icons::IconTheme;
use meridian_vulkan::{Renderer, Texture};
use resvg::tiny_skia::Pixmap;
#[cfg(test)]
use resvg::{tiny_skia::Transform, usvg};
use tracing::warn;

pub use self::raster::accent_sheet;
use self::worker::{draw_wanted, notify_wake};
#[cfg(test)]
use self::{
    raster::{SYMBOLIC, drawn},
    worker::{deliver_drawn, next_job, resolve_file},
};
use super::{
    color_glyphs::{self, Job, Painted},
    raster::Rasterizer,
    svg,
};
use crate::geometry::{Logical, Physical, Point, Scale, Size};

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
mod tests;
