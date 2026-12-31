//! What a client's surface shows, taken from its commits, and its
//! elements in the scene.
//!
//! A buffer is let go of, and its release point signaled, only once the
//! GPU is done reading it: a buffer in shared memory as soon as it is
//! copied onto the GPU, a buffer on the GPU once the surface moved on and
//! the last run drawing it was submitted, the run's fence going with it:
//! put on the dmabuf and into the release point. Shared memory is copied only where a
//! commit changed it; a buffer on the GPU is taken in once and kept while
//! its client cycles through it.

mod draw;

use std::{
    cell::RefCell,
    collections::VecDeque,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use meridian_vulkan::{self as vulkan, Encoding, Texture};
use tracing::warn;
use wayland_server::protocol::{wl_buffer::WlBuffer, wl_surface::WlSurface};

#[cfg(test)]
use self::draw::snap_output_overshoot;
pub use self::draw::{ClientBuffer, client_buffer, elements, upload, upload_into};
use super::{History, Id};
use crate::{
    color::representation::{self, encoding_of},
    compositor::{
        BufferAssignment, Damage, Role, SurfaceAttributes, SurfaceData, TraversalAction,
        is_sync_subsurface, with_states, with_surface_tree_downward, with_surface_tree_upward,
    },
    dmabuf::{Dmabuf, WeakDmabuf, dmabuf_of},
    geometry::{Buffer, Logical, Point, Rectangle, Scale, Size, Transform},
    outputs::Output,
    shm,
    single_pixel::pixel_of,
    syncobj::{self, Release},
    user_data::ThreadBound,
    viewporter::{self, viewport_of},
};

/// The most pieces a surface's opaque area is kept in; the rest of its
/// region is drawn as translucent. Every piece is cut out of each frame's
/// damage, and a region may hold any number of rectangles, but it is only
/// a hint: less of it opaque is never drawn wrong.
const MAX_OPAQUE: usize = 32;

#[derive(Debug)]
struct Attached {
    buffer: WlBuffer,
    release: RefCell<Option<Release>>,
    explicit_sync: bool,
}

impl Drop for Attached {
    fn drop(&mut self) {
        if !self.explicit_sync {
            self.buffer.release();
        }
    }
}

#[derive(Debug)]
enum Kind {
    Memory,
    Gpu(Dmabuf),
    Pixel([f32; 4]),
    Canvas,
}

/// How a surface's buffer is shown: the part of it, in surface
/// coordinates, the size it is shown at, and, for a subsurface, where.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct View {
    pub src: Rectangle<f64, Logical>,
    pub dst: Size<i32, Logical>,
    pub offset: Point<i32, Logical>,
}

impl View {
    fn of(states: &SurfaceData, extent: Size<f64, Logical>, client_scale: f64) -> Self {
        let viewport = viewport_of(states);
        let src = viewport.src.unwrap_or_else(|| Rectangle::from_size(extent));
        // An X11 client scaled by Xwayland draws in its own pixels, which
        // its scale turns into the compositor's.
        let dst = viewport.size().unwrap_or_else(|| {
            Size::<f64, Logical>::from((extent.w / client_scale, extent.h / client_scale))
                .to_i32_round()
        });
        let offset = if states.role == Some(Role::Subsurface) {
            states.location
        } else {
            Point::default()
        };
        Self { src, dst, offset }
    }

    fn shown(&self, rect: Rectangle<i32, Logical>) -> Option<Rectangle<f64, Logical>> {
        if self.dst.w <= 0 || self.dst.h <= 0 || self.src.size.w <= 0.0 || self.src.size.h <= 0.0 {
            return None;
        }
        let scale = Scale::from((
            f64::from(self.dst.w) / self.src.size.w,
            f64::from(self.dst.h) / self.src.size.h,
        ));
        let rect = rect.to_f64().downscale(scale);
        Some(Rectangle::new(
            rect.loc + self.src.loc.to_size().to_point(),
            rect.size,
        ))
    }
}

type Kept = ThreadBound<RefCell<State>>;

#[derive(Debug)]
struct State {
    id: Id,
    attached: Option<Rc<Attached>>,
    kind: Option<Kind>,
    size: Size<i32, Buffer>,
    alpha: bool,
    scale: i32,
    transform: Transform,
    view: Option<View>,
    opaque: Vec<Rectangle<i32, Logical>>,
    history: Rc<History>,
    memory: Option<(Texture, u64)>,
    ahead: Option<Arc<shm::Ahead>>,
    drawn: Option<Instant>,
    imported: VecDeque<(WeakDmabuf, Encoding, Texture)>,
    encoding: Encoding,
}

impl State {
    fn new() -> Self {
        Self {
            id: Id::new(),
            attached: None,
            kind: None,
            size: Size::default(),
            alpha: true,
            scale: 1,
            transform: Transform::Normal,
            view: None,
            opaque: Vec::new(),
            history: Rc::new(History::default()),
            memory: None,
            ahead: None,
            drawn: None,
            imported: VecDeque::new(),
            encoding: Encoding::default(),
        }
    }

    fn unmap(&mut self) {
        self.attached = None;
        self.kind = None;
        self.view = None;
        self.opaque.clear();
        self.memory = None;
        self.ahead = None;
        self.imported.clear();
    }

    fn show_canvas(&mut self, states: &SurfaceData, size: Size<i32, Logical>, client_scale: f64) {
        self.attached = None;
        self.memory = None;
        self.ahead = None;
        self.imported.clear();
        self.kind = Some(Kind::Canvas);
        self.size = Size::from((size.w, size.h));
        self.alpha = true;
        self.scale = 1;
        self.transform = Transform::Normal;
        let mut attributes = states.cached_state.get::<SurfaceAttributes>();
        let attributes = attributes.current();
        attributes.damage.clear();
        let view = View::of(states, size.to_f64(), client_scale);
        self.view = Some(view);
        self.opaque = opaque_of(true, attributes, view.dst);
    }

    fn yuv(&self) -> Option<bool> {
        match &self.kind {
            Some(Kind::Gpu(dmabuf)) => {
                Some(vulkan::format_of(dmabuf.format().fourcc).is_some_and(|format| format.yuv))
            }
            Some(Kind::Memory | Kind::Pixel(_)) => Some(false),
            Some(Kind::Canvas) | None => None,
        }
    }

    fn buffer_extent(&self) -> Size<f64, Logical> {
        self.size
            .to_f64()
            .to_logical(f64::from(self.scale), self.transform)
    }

    fn update(&mut self, states: &SurfaceData, client_scale: f64) {
        let mut attributes = states.cached_state.get::<SurfaceAttributes>();
        let attributes = attributes.current();
        let new_buffer = match attributes.buffer.take() {
            Some(BufferAssignment::NewBuffer(buffer)) => {
                let release = syncobj::take_release(states);
                let explicit_sync =
                    std::mem::take(&mut attributes.explicit_sync) || release.is_some();
                self.ahead = shm::take_read_ahead(states);
                let Some((kind, size, alpha)) = kind_of(&buffer) else {
                    warn!("a client attached a buffer that cannot be shown");
                    self.unmap();
                    return;
                };
                self.kind = Some(kind);
                self.size = size;
                self.alpha = alpha;
                self.attached = Some(Rc::new(Attached {
                    buffer,
                    release: RefCell::new(release),
                    explicit_sync,
                }));
                true
            }
            Some(BufferAssignment::Removed) => {
                attributes.explicit_sync = false;
                self.unmap();
                return;
            }
            None => false,
        };
        if self.kind.is_none() {
            return;
        }
        let scale = attributes.buffer_scale.max(1);
        let transform = attributes.buffer_transform;
        let encoding = encoding_of(states);
        let state_changed = !new_buffer
            && (self.scale != scale || self.transform != transform || self.encoding != encoding);
        self.scale = scale;
        self.transform = transform;
        self.encoding = encoding;
        let extent = self.buffer_extent();
        let view = View::of(states, extent, client_scale);
        self.view = Some(view);
        let opaque = opaque_of(self.alpha, attributes, view.dst);
        let opaque_changed = !new_buffer && self.opaque != opaque;
        self.opaque = opaque;
        if state_changed || opaque_changed {
            attributes.damage.clear();
            self.history.changed(vec![Rectangle::from_size(self.size)]);
        } else if new_buffer || !attributes.damage.is_empty() {
            let whole = Rectangle::from_size(self.size);
            let damage = attributes
                .damage
                .drain(..)
                .filter_map(|damage| {
                    damage_to_buffer(&damage, &view, self.scale, self.transform, extent, whole)
                })
                .collect();
            self.history.changed(damage);
        }
    }
}

fn kind_of(buffer: &WlBuffer) -> Option<(Kind, Size<i32, Buffer>, bool)> {
    if let Some(rgba) = pixel_of(buffer) {
        return Some((Kind::Pixel(rgba), Size::from((1, 1)), rgba[3] < 1.0));
    }
    if let Some(dmabuf) = dmabuf_of(buffer) {
        let alpha = vulkan::format_of(dmabuf.format().fourcc).is_none_or(|format| format.alpha);
        let size = dmabuf.size();
        return Some((Kind::Gpu(dmabuf.clone()), size, alpha));
    }
    let shm = shm::buffer_of(buffer)?;
    let alpha = vulkan::format_of(shm.fourcc()).is_none_or(|format| format.alpha);
    Some((Kind::Memory, shm.size(), alpha))
}

fn opaque_of(
    alpha: bool,
    attributes: &SurfaceAttributes,
    dst: Size<i32, Logical>,
) -> Vec<Rectangle<i32, Logical>> {
    let whole = Rectangle::from_size(dst);
    if !alpha {
        return vec![whole];
    }
    let Some(region) = &attributes.opaque_region else {
        return Vec::new();
    };
    region
        .rects()
        .filter_map(|rect| rect.intersection(whole))
        .filter(|rect| !rect.is_empty())
        .take(MAX_OPAQUE)
        .collect()
}

fn state_of(states: &SurfaceData) -> &RefCell<State> {
    states
        .data_map
        .get_or_insert(|| Kept::new(RefCell::new(State::new())))
}

/// Takes in a surface's commit and those of the synced subsurfaces under
/// it, which apply with it; `client_scale` is its client's, as Xwayland
/// scales X11 clients. Canvas animations move as `animations` say.
pub fn committed(
    surface: &WlSurface,
    client_scale: f64,
    animations: crate::settings::Animations,
    renderer: &mut vulkan::Renderer,
) {
    if is_sync_subsurface(surface) {
        return;
    }
    let now = Instant::now();
    with_surface_tree_upward(
        surface,
        &(),
        |_, _, ()| TraversalAction::DoChildren(()),
        |_, states, ()| {
            let content = crate::canvas::committed(states, now, animations, renderer);
            let mut state = state_of(states).borrow_mut();
            match content {
                crate::canvas::Content::None => {
                    // A canvas gone leaves the surface showing nothing,
                    // unless the same commit gives it a buffer.
                    if matches!(state.kind, Some(Kind::Canvas)) {
                        state.unmap();
                    }
                    state.update(states, client_scale);
                }
                crate::canvas::Content::Hidden => state.unmap(),
                crate::canvas::Content::Shown(size) => {
                    state.show_canvas(states, size, client_scale);
                }
            }
            let buffer = state.kind.is_some().then(|| state.buffer_extent());
            viewporter::check(states, buffer);
            let yuv = state.yuv();
            representation::check(states, yuv);
        },
        |_, _, ()| true,
    );
}

/// The id a surface's element is drawn by.
pub fn id(surface: &WlSurface) -> Id {
    with_states(surface, id_of)
}

/// The same, from the surface's states, as a walk of its tree has them.
pub fn id_of(states: &SurfaceData) -> Id {
    state_of(states).borrow().id
}

/// Whether a surface shows a buffer.
pub fn is_mapped(surface: &WlSurface) -> bool {
    with_states(surface, |states| {
        states
            .data_map
            .get::<Kept>()
            .is_some_and(|state| state.borrow().kind.is_some())
    })
}

/// How a surface shows its buffer; none while it shows none.
pub fn view(surface: &WlSurface) -> Option<View> {
    with_states(surface, view_of)
}

/// The same, from the surface's states, as a walk of its tree has them.
pub fn view_of(states: &SurfaceData) -> Option<View> {
    states
        .data_map
        .get::<Kept>()
        .and_then(|state| state.borrow().view)
}

/// What a surface and the subsurfaces it shows cover, its origin at
/// `location`.
pub fn bbox(surface: &WlSurface, location: Point<i32, Logical>) -> Rectangle<i32, Logical> {
    let mut covered = Rectangle::new(location, Size::default());
    with_surface_tree_downward(
        surface,
        &location,
        |_, states, location| match view_of(states) {
            Some(view) => {
                let at = *location + view.offset;
                covered = covered.merge(Rectangle::new(at, view.dst));
                TraversalAction::DoChildren(at)
            }
            None => TraversalAction::SkipChildren,
        },
        |_, _, _| {},
        |_, _, _| true,
    );
    covered
}

/// The topmost surface of a tree, its origin at `location`, whose input
/// region holds `point`, and where that surface's origin is.
pub fn under(
    surface: &WlSurface,
    point: Point<f64, Logical>,
    location: Point<i32, Logical>,
) -> Option<(WlSurface, Point<i32, Logical>)> {
    let found = RefCell::new(None);
    // Topmost first: the walk ends at the first surface holding the point.
    with_surface_tree_downward(
        surface,
        &location,
        |_, states, location| match view_of(states) {
            Some(view) => TraversalAction::DoChildren(*location + view.offset),
            None => TraversalAction::SkipChildren,
        },
        |surface, states, location| {
            let Some(view) = view_of(states) else {
                return;
            };
            let at = *location + view.offset;
            let within = point - at.to_f64();
            if !Rectangle::from_size(view.dst).to_f64().contains(within) {
                return;
            }
            let mut attributes = states.cached_state.get::<SurfaceAttributes>();
            let takes = attributes
                .current()
                .input_region
                .as_ref()
                .is_none_or(|region| region.contains(within.to_i32_floor()));
            if takes {
                *found.borrow_mut() = Some((surface.clone(), at));
            }
        },
        |_, _, _| found.borrow().is_none(),
    );
    found.into_inner()
}

/// Tells the surfaces of a tree whether they show on `output`, of which
/// `overlap` is what shows, from the tree's origin: entered where a
/// surface overlaps it, left where none does or the surface shows nothing.
pub fn shown_on(output: &Output, overlap: Option<Rectangle<i32, Logical>>, surface: &WlSurface) {
    with_surface_tree_downward(
        surface,
        &Some(Point::default()),
        // Surfaces under one that shows nothing show nothing either, but
        // are still walked to be told they left.
        |_, states, location| {
            TraversalAction::DoChildren(
                location.and_then(|location| Some(location + view_of(states)?.offset)),
            )
        },
        |surface, states, location| {
            let shown = location.zip(view_of(states)).zip(overlap).is_some_and(
                |((location, view), overlap)| {
                    overlap.overlaps(Rectangle::new(location + view.offset, view.dst))
                },
            );
            if shown {
                output.enter(surface);
            } else {
                output.leave(surface);
            }
        },
        |_, _, _| true,
    );
}

/// Drops all cached GPU textures and canvas pictures held by `surface` and its
/// subsurface tree so an old logical device can be released cleanly.
pub fn drop_gpu_caches(surface: &WlSurface) {
    with_surface_tree_downward(
        surface,
        &(),
        |_, _, ()| TraversalAction::DoChildren(()),
        |_, states, ()| {
            if let Some(kept) = states.data_map.get::<Kept>() {
                let mut state = kept.borrow_mut();
                if let Some(attached) = &state.attached {
                    drop(crate::dmabuf::take_imported(&attached.buffer));
                }
                state.memory = None;
                state.imported.clear();
                state.ahead = None;
            }
            crate::canvas::drop_gpu_caches(states);
        },
        |_, _, ()| true,
    );
}

/// Lets every surface of a tree draw its next frame: the frame callbacks
/// they committed are done, at `time` as Wayland's wrapping milliseconds.
pub fn frame_done(surface: &WlSurface, time: Duration) {
    let time = time.as_millis() as u32;
    with_surface_tree_downward(
        surface,
        &(),
        |_, _, ()| TraversalAction::DoChildren(()),
        |_, states, ()| {
            let mut attributes = states.cached_state.get::<SurfaceAttributes>();
            for callback in attributes.current().frame_callbacks.drain(..) {
                callback.done(time);
            }
        },
        |_, _, ()| true,
    );
}

/// Whether a frame drew what a surface shows since `since`; from its
/// states.
pub fn drawn_since(states: &SurfaceData, since: Instant) -> bool {
    states
        .data_map
        .get::<Kept>()
        .and_then(|state| state.borrow().drawn)
        .is_some_and(|drawn| drawn >= since)
}

/// Whether what a surface shows hides all of `rect`, in its own
/// coordinates; from its states, as a walk of its tree has them.
pub fn hides(states: &SurfaceData, rect: Rectangle<i32, Logical>) -> bool {
    states.data_map.get::<Kept>().is_some_and(|state| {
        state
            .borrow()
            .opaque
            .iter()
            .any(|opaque| opaque.contains_rect(rect))
    })
}

fn damage_to_buffer(
    damage: &Damage,
    view: &View,
    scale: i32,
    transform: Transform,
    extent: Size<f64, Logical>,
    whole: Rectangle<i32, Buffer>,
) -> Option<Rectangle<i32, Buffer>> {
    let rect = match *damage {
        Damage::Buffer(rect) => rect,
        Damage::Surface(rect) => {
            if rect.size.w <= 0 || rect.size.h <= 0 {
                return None;
            }
            view.shown(rect).map_or(whole, |shown| {
                shown
                    .to_buffer(f64::from(scale), transform, &extent)
                    .to_i32_up()
            })
        }
    };
    rect.intersection(whole)
}

#[cfg(test)]
mod tests;
