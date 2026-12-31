//! `meridian_canvas_v1`: surfaces whose content is a tree of nodes Meridian
//! keeps and draws, in place of buffers. A commit's edits travel with the
//! rest of the surface's state and are applied to its tree, in order, as
//! the commit is; the renderer draws the tree as the commit left it, with
//! the animations started on it where they have got to.

use std::{cell::RefCell, collections::HashMap, os::fd::BorrowedFd, sync::Arc, time::Instant};

use meridian_vulkan::{Fenced, Renderer};
use wayland_server::{
    Resource,
    protocol::{wl_buffer::WlBuffer, wl_surface::WlSurface},
};

use crate::{
    compositor::{Cacheable, SurfaceData, with_states},
    geometry::{Buffer, Logical, Rectangle, Size},
    protocols::canvas::meridian_canvas_v1::{self, MeridianCanvasV1},
    scene,
    settings::Animations,
    state::State,
    syncobj::{Release, timeline::Point as SyncPoint},
    user_data::ThreadBound,
};

mod icons;
mod protocol;
mod visibility;

pub use self::{icons::Unready, protocol::create_global};
pub use crate::render::canvas::model::{Content, Resources};
pub use crate::render::icon::icon_pixels;
use crate::render::{
    OutputElement,
    canvas::{
        Painting, Spot,
        model::{Marked, Model},
    },
};

/// Cached result of scanning pending canvas bytes for `Edit::Size` during
/// pre-commit validation so resize prediction avoids decoding commit bytes
/// twice.
#[derive(Debug, Default, Clone, Copy)]
enum ScannedSize {
    #[default]
    Unscanned,
    Unchanged,
    Changed((u32, u32)),
}

/// Predicted canvas state of a surface after its current commit applies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IncomingSize {
    NoCanvas,
    Hidden,
    Shown(Size<i32, Logical>),
}

/// What a surface's commits do to its canvas, in the order they were
/// asked for: a canvas made, edits, a canvas destroyed.
#[derive(Debug, Default)]
pub struct Edits(Vec<Step>, ScannedSize);

/// Shared-memory buffer queued for `upload_image_slot`; releases the buffer on
/// drop if the pending step is discarded before commit or fails to upload.
#[derive(Debug)]
struct PendingUploadBuffer(Option<WlBuffer>);

impl PendingUploadBuffer {
    fn new(buffer: WlBuffer) -> Self {
        Self(Some(buffer))
    }

    fn as_ref(&self) -> Option<&WlBuffer> {
        self.0.as_ref()
    }

    fn release_now(&mut self) {
        if let Some(buffer) = self.0.take()
            && buffer.is_alive()
        {
            buffer.release();
        }
    }
}

impl Drop for PendingUploadBuffer {
    fn drop(&mut self) {
        self.release_now();
    }
}

#[derive(Debug)]
enum Step {
    Start {
        object: MeridianCanvasV1,
        resources: Arc<Shared>,
    },
    Bytes(Vec<u8>),
    Round(u32),
    /// What is behind this rectangle of it measured, or nothing.
    Gauge(Option<Rectangle<f64, Logical>>),
    Tint(Option<Rectangle<f64, Logical>>),
    Damage {
        slot: u32,
        rect: Rectangle<i32, Buffer>,
    },
    Present {
        slot: u32,
        source: u32,
        acquire: Option<SyncPoint>,
        release: Option<Release>,
    },
    UploadSlot {
        slot: u32,
        buffer: PendingUploadBuffer,
    },
    TooLarge,
    End,
}

impl Edits {
    fn bytes(&self) -> usize {
        self.0
            .iter()
            .map(|step| match step {
                Step::Bytes(bytes) => bytes.len(),
                _ => 0,
            })
            .sum()
    }

    fn push(&mut self, bytes: Vec<u8>) {
        self.1 = ScannedSize::Unscanned;
        if let Some(Step::Bytes(last)) = self.0.last_mut() {
            last.extend(bytes);
        } else {
            self.0.push(Step::Bytes(bytes));
        }
    }

    /// Whether a commit carries any.
    pub fn any(&self) -> bool {
        !self.0.is_empty()
    }
}

impl Cacheable for Edits {
    fn commit(&mut self) -> Self {
        std::mem::take(self)
    }

    fn merge_into(self, into: &mut Self) {
        let resets = self
            .0
            .iter()
            .any(|step| matches!(step, Step::Start { .. } | Step::End));
        let had_bytes = self.0.iter().any(|step| matches!(step, Step::Bytes(_)));
        let into_had_bytes = into.0.iter().any(|step| matches!(step, Step::Bytes(_)));
        let mut merged_size = if resets {
            ScannedSize::Unscanned
        } else {
            match (into.1, self.1) {
                (_, ScannedSize::Changed(size))
                | (ScannedSize::Changed(size), ScannedSize::Unchanged) => {
                    ScannedSize::Changed(size)
                }
                (ScannedSize::Unscanned, ScannedSize::Unchanged) if into_had_bytes => {
                    ScannedSize::Unscanned
                }
                (_, ScannedSize::Unchanged) => ScannedSize::Unchanged,
                (_, ScannedSize::Unscanned) if had_bytes => ScannedSize::Unscanned,
                (prev, ScannedSize::Unscanned) => prev,
            }
        };
        let mut total_bytes = into.bytes();
        let mut overflowed = into.0.iter().any(|step| matches!(step, Step::TooLarge));
        for step in self.0 {
            if overflowed {
                break;
            }
            match step {
                Step::Bytes(bytes) => {
                    let next_bytes = total_bytes.saturating_add(bytes.len());
                    if next_bytes > meridian_canvas::limits::EDIT_BYTES {
                        into.0.push(Step::TooLarge);
                        merged_size = ScannedSize::Unscanned;
                        overflowed = true;
                    } else {
                        total_bytes = next_bytes;
                        into.push(bytes);
                    }
                }
                Step::TooLarge => {
                    into.0.push(Step::TooLarge);
                    merged_size = ScannedSize::Unscanned;
                    overflowed = true;
                }
                step => into.0.push(step),
            }
        }
        into.1 = merged_size;
    }
}

/// The fonts and images of a manager, for every canvas made from it.
pub struct Shared(ThreadBound<RefCell<Resources>>);

impl Shared {
    fn new() -> Self {
        Self(ThreadBound::new(RefCell::new(Resources::default())))
    }

    pub fn get(&self) -> &RefCell<Resources> {
        &self.0
    }
}

impl std::fmt::Debug for Shared {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Shared")
    }
}

/// Tells the canvas of `surface` the color along the top of the window at
/// its tint, or that none is there, once.
pub fn tell_tint(surface: &WlSurface, tint: Option<[u8; 3]>) {
    with_states(surface, |states| {
        with_canvas(states, |canvas| {
            if canvas.model.tint.is_none() {
                return;
            }
            match tint {
                Some([red, green, blue]) => {
                    canvas.untinted = false;
                    canvas
                        .object
                        .tinted(u32::from(red), u32::from(green), u32::from(blue));
                }
                None if !canvas.untinted => {
                    canvas.untinted = true;
                    canvas.object.untinted();
                }
                None => {}
            }
        });
    });
}

/// Tells the canvas of `surface` how light what is behind its gauge is.
pub fn tell_behind(surface: &WlSurface, light: u8) {
    with_states(surface, |states| {
        with_canvas(states, |canvas| {
            if canvas.object.version() >= 6 {
                canvas.object.behind(u32::from(light));
            }
        });
    });
}

/// A surface's canvas: what is kept to draw it, and what its client was
/// told.
#[derive(Debug)]
pub struct Canvas {
    object: MeridianCanvasV1,
    pub resources: Arc<Shared>,
    pub model: Model,
    /// How round the window it shows is, in logical pixels, when it said.
    pub round: Option<i32>,
    covered: bool,
    untinted: bool,
    occluded: Option<Rectangle<i32, Logical>>,
    /// Whether the canvas last painted an opaque interior covering its window
    /// without behind-window glass holes.
    opaque_interior: bool,
}

impl Canvas {
    fn settle(&mut self, now: Instant) {
        let object = &self.object;
        self.model.settle(now, |cookie| {
            if object.is_alive() {
                object.settled(cookie);
            }
        });
    }

    fn apply(&mut self, bytes: &[u8], now: Instant, animations: Animations) -> bool {
        let (started, refused) = self.model.apply(bytes, now, animations.canvas_pace());
        if let Some(refused) = refused {
            self.object
                .post_error(meridian_canvas_v1::Error::InvalidEdit, refused.to_string());
        }
        started
    }

    /// Its elements, topmost first, as [`crate::render::canvas::elements`]
    /// draws them.
    pub fn elements(
        &mut self,
        renderer: &mut Renderer,
        spot: Spot,
        painting: Painting<'_>,
    ) -> Vec<OutputElement> {
        let resources = self.resources.get().borrow();
        crate::render::canvas::elements(&mut self.model, &resources, renderer, spot, painting)
    }
}

type Kept = ThreadBound<RefCell<Option<Canvas>>>;

fn kept(states: &SurfaceData) -> &Kept {
    states
        .data_map
        .get_or_insert(|| Kept::new(RefCell::new(None)))
}

/// Drops cached GPU pictures and images kept on `states`'s canvas, if any.
pub fn drop_gpu_caches(states: &SurfaceData) {
    with_canvas(states, |canvas| {
        canvas.model.clear_pictures();
        canvas.resources.get().borrow_mut().drop_gpu_images();
    });
}

/// Whether `surface` is a canvas with no child subsurfaces.
pub fn is_canvas_only(surface: &WlSurface) -> bool {
    let mut is_root_canvas = false;
    let mut has_child = false;
    crate::compositor::with_surface_tree_downward(
        surface,
        &(),
        |current, states, ()| {
            if current == surface {
                is_root_canvas = with_canvas(states, |_| true).unwrap_or(false);
                crate::compositor::TraversalAction::DoChildren(())
            } else {
                has_child = true;
                crate::compositor::TraversalAction::SkipChildren
            }
        },
        |_, _, ()| {},
        |_, _, ()| true,
    );
    is_root_canvas && !has_child
}

/// Applies the canvas edits of a surface's commit, at `now`, its
/// animations moving as `animations` say: what it shows of its canvas from
/// then on.
pub fn committed(
    states: &SurfaceData,
    now: Instant,
    animations: Animations,
    renderer: &mut Renderer,
) -> Content {
    let steps = std::mem::take(states.cached_state.get::<Edits>().current()).0;
    let mut canvas = kept(states).borrow_mut();
    let mut started = false;
    let mut damage_by_slot: HashMap<u32, Vec<Rectangle<i32, Buffer>>> = HashMap::new();
    for step in steps {
        match step {
            Step::Start { object, resources } => {
                *canvas = Some(Canvas {
                    object,
                    resources,
                    model: Model::default(),
                    round: None,
                    covered: false,
                    untinted: false,
                    occluded: None,
                    opaque_interior: false,
                });
            }
            Step::Bytes(bytes) => {
                if let Some(canvas) = canvas.as_mut() {
                    started |= canvas.apply(&bytes, now, animations);
                }
            }
            Step::Round(radius) => {
                if let Some(canvas) = canvas.as_mut() {
                    canvas.round = i32::try_from(radius).ok().filter(|&radius| radius > 0);
                }
            }
            Step::Gauge(rect) => {
                if let Some(canvas) = canvas.as_mut() {
                    canvas.model.gauge = rect.map(Marked::new);
                }
            }
            Step::Tint(rect) => {
                if let Some(canvas) = canvas.as_mut() {
                    canvas.model.tint = rect.map(Marked::new);
                    canvas.untinted = false;
                }
            }
            Step::Damage { slot, rect } => {
                damage_by_slot.entry(slot).or_default().push(rect);
            }
            Step::Present {
                slot,
                source,
                acquire: _,
                release,
            } => {
                let damage = damage_by_slot.remove(&slot).unwrap_or_default();
                if let Some(canvas) = canvas.as_mut() {
                    present_slot(canvas, slot, source, release, damage);
                }
            }
            Step::UploadSlot { slot, mut buffer } => {
                let damage = damage_by_slot.remove(&slot).unwrap_or_default();
                if let Some(canvas) = canvas.as_mut()
                    && let Some(wl_buffer) = buffer.as_ref()
                {
                    upload_shm_slot(canvas, slot, wl_buffer, damage, renderer);
                }
                buffer.release_now();
            }
            Step::TooLarge => {
                if let Some(canvas) = canvas.as_ref() {
                    canvas.object.post_error(
                        meridian_canvas_v1::Error::TooLarge,
                        format!(
                            "a commit's edits are longer than {} bytes",
                            meridian_canvas::limits::EDIT_BYTES
                        ),
                    );
                }
                break;
            }
            Step::End => *canvas = None,
        }
    }
    if started && let Some(canvas) = canvas.as_ref() {
        tell_started(&canvas.object, now);
    }
    match canvas.as_mut() {
        None => Content::None,
        Some(canvas) => {
            let content = canvas.model.content();
            if content == Content::Hidden {
                canvas.opaque_interior = false;
            }
            content
        }
    }
}

fn present_slot(
    canvas: &mut Canvas,
    slot: u32,
    source: u32,
    release: Option<Release>,
    damage: Vec<Rectangle<i32, Buffer>>,
) {
    let mut resources = canvas.resources.get().borrow_mut();
    let client_buffer = resources
        .image(meridian_canvas::ImageId(source))
        .and_then(|img| img.held.as_ref())
        .and_then(scene::Held::downcast_ref::<scene::ClientBuffer>)
        .cloned();
    let held = match (client_buffer, release) {
        (Some(cb), Some(rel)) => Some(scene::Held::new(cb.with_release(rel))),
        (Some(cb), None) => Some(scene::Held::new(cb)),
        (None, Some(rel)) => Some(scene::Held::new(SlotRelease(RefCell::new(Some(rel))))),
        (None, None) => None,
    };
    resources.present_slot(slot, source, held, damage);
}

/// Records whether `surface`'s canvas last painted an opaque interior covering
/// its window without behind-window glass holes.
pub fn set_opaque_interior(surface: &WlSurface, opaque: bool) {
    with_states(surface, |states| {
        with_canvas(states, |canvas| canvas.opaque_interior = opaque);
    });
}

/// Whether `states`'s canvas last painted an opaque interior covering its
/// window.
pub fn has_opaque_interior(states: &SurfaceData) -> bool {
    with_canvas(states, |canvas| canvas.opaque_interior).unwrap_or(false)
}

fn upload_shm_slot(
    canvas: &mut Canvas,
    slot: u32,
    buffer: &WlBuffer,
    damage: Vec<Rectangle<i32, Buffer>>,
    renderer: &mut Renderer,
) {
    let mut resources = canvas.resources.get().borrow_mut();
    if !resources.has_slot(slot) {
        return;
    }
    let existing = resources
        .image(meridian_canvas::ImageId(slot))
        .map(|img| img.texture.clone());
    match scene::upload_into(renderer, buffer, existing, damage) {
        Ok(Some((texture, applied))) => {
            if !applied.is_empty() {
                resources.update_slot_texture(slot, texture, None, applied);
            }
        }
        Err(error) if !error.is_device_lost() => {
            tracing::warn!("a canvas slot could not upload shared memory: {error}");
        }
        Ok(None) | Err(_) => {}
    }
}

fn tell_started(object: &MeridianCanvasV1, now: Instant) {
    let clock = rustix::time::clock_gettime(rustix::time::ClockId::Monotonic);
    let since = Instant::now().saturating_duration_since(now);
    let nanos = i128::from(clock.tv_sec) * 1_000_000_000 + i128::from(clock.tv_nsec)
        - i128::try_from(since.as_nanos()).unwrap_or(0);
    let seconds = u64::try_from(nanos / 1_000_000_000).unwrap_or(0);
    let rest = u32::try_from(nanos % 1_000_000_000).unwrap_or(0);
    object.started((seconds >> 32) as u32, seconds as u32, rest);
}

/// Tells a surface's client whether something in front covers it, when
/// that changed since it was last told and its canvas hears of it.
pub fn tell_covered(surface: &WlSurface, covered: bool) {
    with_states(surface, |states| {
        with_canvas(states, |canvas| {
            if canvas.covered != covered
                && canvas.object.version() >= meridian_canvas_v1::EVT_COVERED_SINCE
            {
                canvas.covered = covered;
                canvas.object.covered(u32::from(covered));
            }
        });
    });
}

/// Whether `surface` has a canvas that supports floating keyboard occlusion
/// negotiation (`meridian_canvas_v1` v17+).
pub fn has_occluded_support(surface: &WlSurface) -> bool {
    with_states(surface, |states| {
        with_canvas(states, |canvas| {
            canvas.object.version() >= meridian_canvas_v1::EVT_OCCLUDED_SINCE
        })
        .unwrap_or(false)
    })
}

/// Tells a surface's client the surface-local logical rectangle covered by the
/// floating on-screen keyboard, or clears it when `rect` is `None`.
pub fn tell_occluded(surface: &WlSurface, rect: Option<Rectangle<i32, Logical>>) {
    let normalized = rect.filter(|r| r.size.w > 0 && r.size.h > 0);
    with_states(surface, |states| {
        with_canvas(states, |canvas| {
            if canvas.occluded != normalized
                && canvas.object.version() >= meridian_canvas_v1::EVT_OCCLUDED_SINCE
            {
                canvas.occluded = normalized;
                let (x, y, w, h) = normalized.map_or((0, 0, 0, 0), |r| {
                    (
                        r.loc.x,
                        r.loc.y,
                        u32::try_from(r.size.w).unwrap_or(0),
                        u32::try_from(r.size.h).unwrap_or(0),
                    )
                });
                canvas.object.occluded(x, y, w, h);
            }
        });
    });
}

/// Whether `surface` is a canvas capable of `covered`/`gauge` coordination
/// whose tree currently contains a visible adaptive frosted glass pane.
pub fn has_adaptive_glass(surface: &WlSurface) -> bool {
    let min_version = meridian_canvas_v1::EVT_COVERED_SINCE.max(6);
    with_states(surface, |states| {
        with_canvas(states, |canvas| {
            canvas.object.version() >= min_version
                && canvas.model.tree.nodes().any(|(_, node)| {
                    matches!(
                        node.data,
                        meridian_canvas::NodeData::Glass(glass)
                            if glass.frost > 0
                                && !glass.behind_window
                                && glass.contrast.is_adaptive()
                    )
                })
        })
        .unwrap_or(false)
    })
}

/// Whether `surface` currently has an active canvas backdrop gauge.
pub fn has_gauge(surface: &WlSurface) -> bool {
    with_states(surface, |states| {
        with_canvas(states, |canvas| canvas.model.gauge.is_some()).unwrap_or(false)
    })
}

fn let_go_of_canvas(state: &mut State, surface: &WlSurface) {
    state.clear_text_loupe_for(surface);
    with_states(surface, |states| *kept(states).borrow_mut() = None);
}

/// Calls `f` with a surface's canvas, from its states, if it has one.
pub fn with_canvas<T>(states: &SurfaceData, f: impl FnOnce(&mut Canvas) -> T) -> Option<T> {
    let kept = states.data_map.get::<Kept>()?;
    let mut canvas = kept.borrow_mut();
    canvas.as_mut().map(f)
}

pub fn floor_ids(surface: &WlSurface) -> Option<(crate::scene::Id, crate::scene::Id)> {
    with_states(surface, |states| {
        with_canvas(states, |canvas| {
            (canvas.model.floor, canvas.model.content_floor)
        })
    })
}

/// Marker ids and bounding box of a canvas that deferred rounded window corners
/// past glass resolution for this frame.
pub fn pending_corners_info(
    surface: &WlSurface,
) -> Option<(
    crate::scene::Id,
    crate::scene::Id,
    crate::scene::Id,
    Rectangle<i32, crate::geometry::Physical>,
)> {
    with_states(surface, |states| {
        with_canvas(states, |canvas| {
            let area = canvas.model.pending_corners_area()?;
            Some((
                canvas.model.ceiling,
                canvas.model.content_floor,
                canvas.model.floor,
                area,
            ))
        })
        .flatten()
    })
}

/// Finishes any deferred rounded window corners for `surface`'s canvas once
/// its glass panes have been resolved into `elements`.
pub fn shape_corners(
    surface: &WlSurface,
    renderer: &mut Renderer,
    elements: &mut Vec<OutputElement>,
) -> Option<crate::render::canvas::CornerSplice> {
    with_states(surface, |states| {
        with_canvas(states, |canvas| {
            crate::render::canvas::shape_corners(&mut canvas.model, renderer, elements)
        })
        .flatten()
    })
}

/// Drops cached rounded window corner layers on `surface`'s canvas across all
/// sights so retained glass backdrop textures are released immediately.
pub fn clear_shaped_corners(surface: &WlSurface) {
    with_states(surface, |states| {
        with_canvas(states, |canvas| canvas.model.clear_shaped_corners());
    });
}

/// Whether a surface's pending commit gives its canvas content, edits, or
/// takes it away, the canvas destroyed; none when it does neither. A canvas
/// counts as content from the first commit of edits on, as a buffer does,
/// whatever its tree shows.
pub fn pending_content(states: &SurfaceData) -> Option<bool> {
    states
        .cached_state
        .get::<Edits>()
        .pending()
        .0
        .iter()
        .fold(None, |was, step| match step {
            Step::Bytes(_) => Some(true),
            Step::End => Some(false),
            Step::Start { .. }
            | Step::Round(_)
            | Step::Gauge(_)
            | Step::Tint(_)
            | Step::Damage { .. }
            | Step::Present { .. }
            | Step::UploadSlot { .. }
            | Step::TooLarge => was,
        })
}

/// Whether a surface's commit carries canvas edits, before they are
/// applied.
pub fn brings_edits(states: &SurfaceData) -> bool {
    states.cached_state.get::<Edits>().current().any()
}

/// Whether a surface's pending commit carries canvas edits.
pub fn pending_edits(states: &SurfaceData) -> bool {
    states.cached_state.get::<Edits>().pending().any()
}

/// How round a surface's canvas says the window it shows is.
pub fn round(states: &SurfaceData) -> Option<i32> {
    with_canvas(states, |canvas| canvas.round).flatten()
}

/// The size a surface's canvas shows at, as its applied commits leave it.
pub fn shown_size(states: &SurfaceData) -> Option<Size<i32, Logical>> {
    with_canvas(states, |canvas| match canvas.model.content() {
        Content::Shown(size) => Some(size),
        Content::Hidden | Content::None => None,
    })
    .flatten()
}

/// Whether `surface`'s canvas currently carries any glass panes and whether any
/// of them sample the desktop behind the window.
pub fn glass_presence(surface: &WlSurface) -> (bool, bool) {
    with_states(surface, |states| {
        with_canvas(states, |canvas| {
            let any = !canvas.model.glass.is_empty();
            let behind = canvas.model.glass.iter().any(|pane| pane.behind_window);
            (any, behind)
        })
        .unwrap_or((false, false))
    })
}

/// Size a surface's canvas will show at after its current commit applies.
pub fn incoming_size(states: &SurfaceData) -> IncomingSize {
    let mut edits = states.cached_state.get::<Edits>();
    let current = edits.current();
    let had_canvas = kept(states).borrow().is_some();
    let starts_canvas = current
        .0
        .iter()
        .any(|step| matches!(step, Step::Start { .. }));
    if !had_canvas && !starts_canvas {
        return IncomingSize::NoCanvas;
    }
    let mut ended = false;
    let mut started = false;
    let mut fallback_size = None;
    let need_scan = matches!(current.1, ScannedSize::Unscanned);
    for step in &current.0 {
        match step {
            Step::Start { .. } => {
                started = true;
                ended = false;
                fallback_size = Some((0, 0));
            }
            Step::End => ended = true,
            Step::Bytes(bytes) if need_scan => {
                for edit in meridian_canvas::Decoder::new(bytes).map_while(Result::ok) {
                    if let meridian_canvas::Edit::Size { width, height } = edit {
                        fallback_size = Some((width, height));
                    }
                }
            }
            _ => {}
        }
    }
    if ended {
        return IncomingSize::Hidden;
    }
    let size_override = match current.1 {
        ScannedSize::Unscanned => fallback_size,
        ScannedSize::Unchanged => None,
        ScannedSize::Changed(size) => Some(size),
    };
    if let Some((width, height)) = size_override {
        let Ok(w) = i32::try_from(width) else {
            return IncomingSize::Hidden;
        };
        let Ok(h) = i32::try_from(height) else {
            return IncomingSize::Hidden;
        };
        return if w > 0 && h > 0 {
            IncomingSize::Shown(Size::from((w, h)))
        } else {
            IncomingSize::Hidden
        };
    }
    if started {
        return IncomingSize::Hidden;
    }
    drop(edits);
    shown_size(states).map_or(IncomingSize::Hidden, IncomingSize::Shown)
}

impl State {
    pub(crate) fn settle_canvases(&mut self, now: Instant) {
        let pace = self.shell.desktop.animations.canvas_pace();
        self.shell.canvases.retain(Resource::is_alive);
        for surface in &self.shell.canvases {
            with_states(surface, |states| {
                with_canvas(states, |canvas| {
                    canvas.model.set_pace(pace, now);
                    canvas.settle(now);
                })
            });
        }
    }

    pub(crate) fn set_canvas_pace(&mut self, now: Instant) {
        let pace = self.shell.desktop.animations.canvas_pace();
        self.shell.canvases.retain(Resource::is_alive);
        for surface in &self.shell.canvases {
            with_states(surface, |states| {
                with_canvas(states, |canvas| canvas.model.set_pace(pace, now))
            });
        }
    }
}

impl crate::state::Shell {
    /// When the first canvas lets go of a picture not drawn through lately.
    pub fn canvas_pictures_until(&self) -> Option<Instant> {
        self.canvases
            .iter()
            .filter(|surface| surface.is_alive())
            .filter_map(|surface| {
                with_states(surface, |states| {
                    with_canvas(states, |canvas| canvas.model.pictures_until())
                })
                .flatten()
            })
            .min()
    }

    /// Has the canvases let go of the pictures not drawn through lately.
    pub fn let_go_of_canvas_pictures(&self, now: Instant) {
        for surface in self.canvases.iter().filter(|surface| surface.is_alive()) {
            with_states(surface, |states| {
                with_canvas(states, |canvas| canvas.model.let_go_of_pictures(now))
            });
        }
    }
}

#[derive(Debug)]
struct SlotRelease(RefCell<Option<Release>>);

impl Fenced for SlotRelease {
    fn fenced(&self, sync_file: BorrowedFd<'_>) -> bool {
        let mut release = self.0.borrow_mut();
        let Some(release) = release.as_mut() else {
            return true;
        };
        match sync_file.try_clone_to_owned() {
            Ok(fence) => {
                release.after(fence);
                true
            }
            Err(error) => {
                tracing::warn!("a canvas slot waits for the GPU without its fence: {error}");
                false
            }
        }
    }
}

#[cfg(test)]
pub(crate) fn queue_attach_for_test(
    states: &SurfaceData,
    object: MeridianCanvasV1,
    resources: Arc<Shared>,
    bytes: Vec<u8>,
) {
    *states.cached_state.get::<Edits>().current() = Edits(
        vec![Step::Start { object, resources }, Step::Bytes(bytes)],
        ScannedSize::Unscanned,
    );
}

#[cfg(test)]
pub(crate) fn queue_edits_for_test(states: &SurfaceData, bytes: Vec<u8>) {
    *states.cached_state.get::<Edits>().current() =
        Edits(vec![Step::Bytes(bytes)], ScannedSize::Unscanned);
}

#[cfg(test)]
pub(crate) mod tests;
