//! What an output shows, as a list of plain draw data rebuilt every frame
//! from the shell's state, topmost first, and what changed of it since a
//! frame drawn before.

mod damage;
mod draw;
mod pixels;

use std::{
    any::Any,
    cell::RefCell,
    collections::VecDeque,
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
};

use meridian_vulkan::{Fenced, Params, Shader};

use crate::geometry::{Buffer, Physical, Point, Rectangle, Size, Transform};

pub use damage::{Drawn, Tracker};
pub(crate) use draw::scale_rect;
pub use draw::{View, affine, instances, projection, sampling_matrix, texture_matrix};
pub use draw::{
    draw, draw_into, draw_into_view, draw_view, pass, pass_dual, pass_over, record_into,
};
pub use pixels::Pixels;

/// What an element draws from that its owner keeps until the frames
/// drawing it are fenced, a client's buffer: carried from the element to
/// the frame, and told the frame's fence.
#[derive(Clone)]
pub struct Held(Rc<dyn Holding>);

/// What a [`Held`] holds.
pub trait Holding: Fenced + Any {}

impl<T: Fenced + Any> Holding for T {}

impl Held {
    pub fn new(holding: impl Holding) -> Self {
        Self(Rc::new(holding))
    }

    /// What it holds, when that is a `T`.
    pub fn downcast_ref<T: Any>(&self) -> Option<&T> {
        (&*self.0 as &dyn Any).downcast_ref()
    }
}

impl Fenced for Held {
    fn fenced(&self, sync_file: std::os::fd::BorrowedFd<'_>) -> bool {
        self.0.fenced(sync_file)
    }
}

impl std::fmt::Debug for Held {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("Held")
    }
}

/// Identifies one thing drawn from frame to frame: a surface, a shadow, a
/// titlebar. The same id may be drawn more than once in a frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Id(u64);

impl Id {
    pub fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self(NEXT.fetch_add(1, Ordering::Relaxed))
    }

    pub(crate) const fn raw(self) -> u64 {
        self.0
    }
}

impl Default for Id {
    fn default() -> Self {
        Self::new()
    }
}

/// A picture on the GPU, compared by which picture it is.
pub trait Image: Clone {
    fn same(&self, other: &Self) -> bool;
    fn size(&self) -> Size<i32, Buffer>;
    /// Whether its rows are stored bottom first.
    fn y_inverted(&self) -> bool;
}

/// How many times a picture's content was drawn into, and where each time,
/// the last few kept.
#[derive(Debug, Default)]
pub struct History {
    changes: RefCell<VecDeque<Change>>,
}

type Change = (u64, Vec<Rectangle<i32, Buffer>>);

/// The most changes a history keeps: a frame drawn longer ago than this
/// many changes draws the whole picture again.
const KEPT_CHANGES: usize = 16;

impl History {
    /// Notes that the content changed where `damage` says: the count it is
    /// at now.
    pub fn changed(&self, damage: Vec<Rectangle<i32, Buffer>>) -> u64 {
        let mut changes = self.changes.borrow_mut();
        let count = changes.back().map_or(1, |(count, _)| count + 1);
        changes.push_back((count, damage));
        if changes.len() > KEPT_CHANGES {
            changes.pop_front();
        }
        count
    }

    /// The count of the last change, zero before any.
    pub fn count(&self) -> u64 {
        self.changes.borrow().back().map_or(0, |(count, _)| *count)
    }

    /// Where the content changed after it was at `count`; none when that
    /// is longer ago than the history keeps.
    pub fn since(&self, count: u64) -> Option<Vec<Rectangle<i32, Buffer>>> {
        let changes = self.changes.borrow();
        let now = changes.back().map_or(0, |(count, _)| *count);
        if count >= now {
            return Some(Vec::new());
        }
        let first = changes.front().map_or(now, |(count, _)| *count);
        if count + 1 < first {
            return None;
        }
        Some(
            changes
                .iter()
                .filter(|(at, _)| *at > count)
                .flat_map(|(_, damage)| damage.iter().copied())
                .collect(),
        )
    }
}

/// A picture's content where it changes over time: its history and the
/// count it was at when the element was made.
#[derive(Debug, Clone)]
pub struct Content {
    pub history: Rc<History>,
    pub count: u64,
    /// Whether the history goes on from one texture to the next, as a
    /// surface's does across the buffers its client hands over, each
    /// commit's damage said against what showed before.
    pub across_textures: bool,
}

impl Content {
    pub fn of(history: &Rc<History>) -> Self {
        Self {
            history: Rc::clone(history),
            count: history.count(),
            across_textures: false,
        }
    }

    /// A surface's, whose buffers each change only where it says.
    pub fn of_surface(history: &Rc<History>) -> Self {
        Self {
            across_textures: true,
            ..Self::of(history)
        }
    }

    fn goes_on_from(&self, before: &Self) -> bool {
        self.across_textures && Rc::ptr_eq(&self.history, &before.history)
    }
}

/// A texture drawn over an element's geometry.
#[derive(Debug, Clone)]
pub struct Sampled<T> {
    pub image: T,
    /// The part of it drawn, in its pixels.
    pub src: Rectangle<f64, Buffer>,
    /// How its pixels are turned to be drawn.
    pub transform: Transform,
    /// Its content, where it changes while it stays the same texture: a
    /// client's buffer drawn into again. None when it never changes.
    pub content: Option<Content>,
}

impl<T: Image> Sampled<T> {
    fn same_as(&self, other: &Self) -> bool {
        let same_content = self.image.same(&other.image)
            || matches!(
                (&self.content, &other.content),
                (Some(content), Some(before)) if content.goes_on_from(before)
            );
        same_content && self.src == other.src && self.transform == other.transform
    }
}

/// What an effect shader draws from: one texture, two textures bound at
/// slots 0 and 2, or coordinates across `src` of a space `size` large for a
/// shape drawn from nothing.
#[derive(Debug, Clone)]
pub enum Input<T> {
    Texture(Sampled<T>),
    DualTexture {
        primary: Sampled<T>,
        secondary: Sampled<T>,
    },
    Space {
        src: Rectangle<f64, Buffer>,
        size: Size<i32, Buffer>,
    },
}

/// What an element draws.
#[derive(Debug, Clone)]
pub enum Draw<T> {
    Solid([f32; 4]),
    Texture(Sampled<T>),
    /// A shader with its parameters as its uniform block holds them.
    Effect {
        shader: &'static Shader,
        params: Rc<[u8]>,
        input: Input<T>,
    },
}

impl<T> Draw<T> {
    /// `shader` drawn from `input` with `params`.
    pub fn effect<P: Params>(shader: &'static Shader, params: &P, input: Input<T>) -> Self {
        const STACK_PARAMS: usize = 256;
        let params: Rc<[u8]> = if P::SIZE <= STACK_PARAMS {
            let mut buf = [0u8; STACK_PARAMS];
            params.write(&mut buf[..P::SIZE]);
            Rc::from(&buf[..P::SIZE])
        } else {
            let mut block = vec![0; P::SIZE];
            params.write(&mut block);
            block.into()
        };
        Self::Effect {
            shader,
            params,
            input,
        }
    }
}

impl<T: Image> Draw<T> {
    fn same_as(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Solid(a), Self::Solid(b)) => a.map(f32::to_bits) == b.map(f32::to_bits),
            (Self::Texture(a), Self::Texture(b)) => a.same_as(b),
            (
                Self::Effect {
                    shader: a,
                    params: a_params,
                    input: a_input,
                },
                Self::Effect {
                    shader: b,
                    params: b_params,
                    input: b_input,
                },
            ) => {
                std::ptr::eq(*a, *b)
                    && (Rc::ptr_eq(a_params, b_params) || a_params == b_params)
                    && match (a_input, b_input) {
                        (Input::Texture(a), Input::Texture(b)) => a.same_as(b),
                        (
                            Input::DualTexture {
                                primary: a_primary,
                                secondary: a_secondary,
                            },
                            Input::DualTexture {
                                primary: b_primary,
                                secondary: b_secondary,
                            },
                        ) => a_primary.same_as(b_primary) && a_secondary.same_as(b_secondary),
                        (
                            Input::Space {
                                src: a,
                                size: a_size,
                            },
                            Input::Space {
                                src: b,
                                size: b_size,
                            },
                        ) => a == b && a_size == b_size,
                        _ => false,
                    }
            }
            _ => false,
        }
    }

    pub(crate) fn sampled(&self) -> Option<&Sampled<T>> {
        match self {
            Self::Texture(sampled)
            | Self::Effect {
                input:
                    Input::Texture(sampled)
                    | Input::DualTexture {
                        primary: sampled, ..
                    },
                ..
            } => Some(sampled),
            _ => None,
        }
    }

    pub(crate) fn sampled_mut(&mut self) -> Option<&mut Sampled<T>> {
        match self {
            Self::Texture(sampled)
            | Self::Effect {
                input:
                    Input::Texture(sampled)
                    | Input::DualTexture {
                        primary: sampled, ..
                    },
                ..
            } => Some(sampled),
            _ => None,
        }
    }

    fn secondary_sampled(&self) -> Option<&Sampled<T>> {
        match self {
            Self::Effect {
                input: Input::DualTexture { secondary, .. },
                ..
            } => Some(secondary),
            _ => None,
        }
    }
}

/// 2D in-plane rotation applied to an element's quad about `pivot` in
/// output physical pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rotation {
    /// Clockwise angle in radians in screen coordinates (+x right, +y down).
    pub radians: f32,
    /// Rotation pivot in output physical pixels.
    pub pivot: Point<f64, Physical>,
    /// Optional post-rotation screen-space scissor clip (e.g. a sliding
    /// workspace seam). Pre-rotation local crops stay on [`Element::clip`].
    pub clip: Option<Rectangle<i32, Physical>>,
}

impl Rotation {
    pub const fn new(radians: f32, pivot: Point<f64, Physical>) -> Self {
        Self {
            radians,
            pivot,
            clip: None,
        }
    }

    pub fn matrix(self) -> glam::Mat3 {
        let pivot = glam::Vec2::new(self.pivot.x as f32, self.pivot.y as f32);
        glam::Mat3::from_translation(pivot)
            * glam::Mat3::from_angle(self.radians)
            * glam::Mat3::from_translation(-pivot)
    }

    /// Combines an inner rotation followed by `outer` into a single 2D
    /// rotation (returning `None` only if the angles cancel back to 0).
    pub fn compose(inner: Self, outer: Self) -> Option<Self> {
        let radians = inner.radians + outer.radians;
        let clip = match (inner.clip, outer.clip) {
            (Some(a), Some(b)) => Some(a.intersection(b).unwrap_or_default()),
            (a, b) => a.or(b),
        };
        if radians.abs() <= 1e-4 {
            return None;
        }
        if (inner.pivot.x - outer.pivot.x).abs() <= 1e-4
            && (inner.pivot.y - outer.pivot.y).abs() <= 1e-4
        {
            return Some(Self {
                radians,
                pivot: outer.pivot,
                clip,
            });
        }
        let rot_pt = |x: f64, y: f64, theta: f64, p: Point<f64, Physical>| {
            let (s, c) = theta.sin_cos();
            let (dx, dy) = (x - p.x, y - p.y);
            (p.x + dx * c - dy * s, p.y + dx * s + dy * c)
        };
        let (x1, y1) = rot_pt(0.0, 0.0, f64::from(inner.radians), inner.pivot);
        let (tx, ty) = rot_pt(x1, y1, f64::from(outer.radians), outer.pivot);
        let (sin, cos) = f64::from(radians).sin_cos();
        let denom = 2.0 * (1.0 - cos);
        if denom.abs() <= 1e-9 {
            return Some(Self {
                radians,
                pivot: outer.pivot,
                clip,
            });
        }
        let half_cot = sin / denom;
        let pivot = Point::from((0.5 * tx - half_cot * ty, half_cot * tx + 0.5 * ty));
        Some(Self {
            radians,
            pivot,
            clip,
        })
    }

    /// Axis-aligned bounding box of `rect` after rotation, padded 1 px outward
    /// for anti-aliased edges and linear filter taps.
    pub fn bounds(self, rect: Rectangle<i32, Physical>) -> Rectangle<i32, Physical> {
        if rect.is_empty() {
            return Rectangle::default();
        }
        let (sin, cos) = f64::from(self.radians).sin_cos();
        let (px, py) = (self.pivot.x, self.pivot.y);
        // Rotated rounded-rect quads expand 1 px pre-rotation for edge AA.
        let x0 = f64::from(rect.loc.x) - 1.0;
        let y0 = f64::from(rect.loc.y) - 1.0;
        let x1 = f64::from(rect.loc.x + rect.size.w) + 1.0;
        let y1 = f64::from(rect.loc.y + rect.size.h) + 1.0;
        let corners = [(x0, y0), (x1, y0), (x1, y1), (x0, y1)].map(|(x, y)| {
            let (dx, dy) = (x - px, y - py);
            (px + dx * cos - dy * sin, py + dx * sin + dy * cos)
        });
        let min_x = (corners
            .iter()
            .map(|c| c.0)
            .fold(f64::INFINITY, f64::min)
            .floor() as i32)
            .saturating_sub(1);
        let min_y = (corners
            .iter()
            .map(|c| c.1)
            .fold(f64::INFINITY, f64::min)
            .floor() as i32)
            .saturating_sub(1);
        let max_x = (corners
            .iter()
            .map(|c| c.0)
            .fold(f64::NEG_INFINITY, f64::max)
            .ceil() as i32)
            .saturating_add(1);
        let max_y = (corners
            .iter()
            .map(|c| c.1)
            .fold(f64::NEG_INFINITY, f64::max)
            .ceil() as i32)
            .saturating_add(1);
        Rectangle::new(
            (min_x, min_y).into(),
            ((max_x - min_x).max(0), (max_y - min_y).max(0)).into(),
        )
    }

    /// Conservative axis-aligned opaque rectangle strictly inscribed inside
    /// `rect` after rotation, inset pre-rotation to clear the 1 px AA skirt
    /// and linear filter taps, and clipped to any post-rotation screen clip.
    pub fn inscribe(self, rect: Rectangle<i32, Physical>) -> Option<Rectangle<i32, Physical>> {
        const MARGIN: f64 = 1.5;
        if rect.is_empty() {
            return None;
        }
        let x0 = f64::from(rect.loc.x) + MARGIN;
        let y0 = f64::from(rect.loc.y) + MARGIN;
        let x1 = f64::from(rect.loc.x + rect.size.w) - MARGIN;
        let y1 = f64::from(rect.loc.y + rect.size.h) - MARGIN;
        let hw = 0.5 * (x1 - x0);
        let hh = 0.5 * (y1 - y0);
        if hw <= 1.0 || hh <= 1.0 {
            return None;
        }
        let (sin, cos) = f64::from(self.radians).sin_cos();
        let (c, s) = (cos.abs(), sin.abs());
        if c <= s + 1e-3 {
            return None;
        }
        let denom = c * c - s * s;
        let ax = (hw * c - hh * s) / denom - 1e-3;
        let ay = (hh * c - hw * s) / denom - 1e-3;
        if ax <= 0.5 || ay <= 0.5 {
            return None;
        }
        let (cx, cy) = (f64::midpoint(x0, x1), f64::midpoint(y0, y1));
        let (dx, dy) = (cx - self.pivot.x, cy - self.pivot.y);
        let rcx = self.pivot.x + dx * cos - dy * sin;
        let rcy = self.pivot.y + dx * sin + dy * cos;
        let ix0 = (rcx - ax).ceil() as i32;
        let iy0 = (rcy - ay).ceil() as i32;
        let ix1 = (rcx + ax).floor() as i32;
        let iy1 = (rcy + ay).floor() as i32;
        if ix1 <= ix0 || iy1 <= iy0 {
            return None;
        }
        let inscribed = Rectangle::new((ix0, iy0).into(), (ix1 - ix0, iy1 - iy0).into());
        match self.clip {
            Some(screen_clip) => inscribed.intersection(screen_clip),
            None => Some(inscribed),
        }
    }

    fn same_as(self, other: Self) -> bool {
        self.radians.to_bits() == other.radians.to_bits()
            && self.pivot.x.to_bits() == other.pivot.x.to_bits()
            && self.pivot.y.to_bits() == other.pivot.y.to_bits()
            && self.clip == other.clip
    }
}

/// One thing drawn on an output.
#[derive(Debug, Clone)]
pub struct Element<T> {
    pub id: Id,
    /// Where it is drawn, in output pixels.
    pub geometry: Rectangle<i32, Physical>,
    pub draw: Draw<T>,
    pub alpha: f32,
    /// Where it covers what is under it whole, in output pixels.
    pub opaque: Vec<Rectangle<i32, Physical>>,
    /// The only part of the output it shows on, its draw left as it is: a
    /// window cut to its frame, or kept to its workspace while it slides.
    pub clip: Option<Rectangle<i32, Physical>>,
    /// Where within it it draws nothing, so is not drawn over: the inside
    /// of a rim.
    pub hole: Option<Rectangle<i32, Physical>>,
    /// What must outlive the GPU's drawing of it, as the client buffer its
    /// texture reads.
    pub held: Option<Held>,
    /// How far from where its content changed what it draws changes too,
    /// in output pixels: for a shader reading its texture elsewhere than
    /// where it draws, as glass bending what is behind along its edge.
    pub reach: i32,
    /// Optional 2D quad rotation about a screen pivot; `None` stays on the
    /// axis-aligned fast path.
    pub rotation: Option<Rotation>,
}

impl<T> Element<T> {
    /// Applies a 2D quad rotation, inscribing any opaque cover into rotated
    /// screen coordinates while preserving local pre-rotation `hole` skip.
    pub fn set_rotation(&mut self, rotation: Rotation) {
        if self.rotation.is_some() || self.alpha < 1.0 || self.hole.is_some() {
            self.opaque.clear();
        } else if !self.opaque.is_empty() {
            let local = self
                .clip
                .map_or(Some(self.geometry), |cut| self.geometry.intersection(cut));
            self.opaque = match local {
                Some(local) => std::mem::take(&mut self.opaque)
                    .into_iter()
                    .filter_map(|rect| rect.intersection(local))
                    .filter_map(|rect| rotation.inscribe(rect))
                    .collect(),
                None => Vec::new(),
            };
        }
        self.rotation = Some(rotation);
    }

    /// Composes `outer` on top of any existing rotation, preserving inscribed
    /// occlusion on a first rotation and local pre-rotation `hole` skip.
    pub fn compose_rotation(&mut self, outer: Rotation) {
        match self.rotation {
            None => self.set_rotation(outer),
            Some(inner) => {
                self.rotation = Rotation::compose(inner, outer);
                self.opaque.clear();
            }
        }
    }
    /// Shown only within `clip` too.
    #[must_use]
    pub fn clipped(mut self, clip: Rectangle<i32, Physical>) -> Self {
        self.clip_to(clip);
        self
    }

    /// Shows only within `clip` too. When already rotated, `clip` applies in
    /// post-rotation output coordinates so workspace seams stay axis-aligned.
    pub fn clip_to(&mut self, clip: Rectangle<i32, Physical>) {
        if let Some(rotation) = &mut self.rotation {
            rotation.clip = Some(
                rotation
                    .clip
                    .map_or(clip, |kept| kept.intersection(clip).unwrap_or_default()),
            );
            self.opaque
                .retain_mut(|rect| match rect.intersection(clip) {
                    Some(cut) => {
                        *rect = cut;
                        true
                    }
                    None => false,
                });
            return;
        }
        self.clip = Some(
            self.clip
                .map_or(clip, |kept| kept.intersection(clip).unwrap_or_default()),
        );
    }

    /// Moved by `offset`, with its clip and where it is opaque.
    #[must_use]
    pub fn moved(mut self, offset: Point<i32, Physical>) -> Self {
        self.geometry.loc += offset;
        if let Some(clip) = &mut self.clip {
            clip.loc += offset;
        }
        for rect in &mut self.opaque {
            rect.loc += offset;
        }
        if let Some(hole) = &mut self.hole {
            hole.loc += offset;
        }
        if let Some(rotation) = &mut self.rotation {
            rotation.pivot += offset.to_f64();
            if let Some(clip) = &mut rotation.clip {
                clip.loc += offset;
            }
        }
        self
    }

    /// Where it shows, in output pixels: its geometry within its clip, or
    /// its rotated screen bounding box intersected with any post-rotation clip.
    pub fn area(&self) -> Option<Rectangle<i32, Physical>> {
        let base = match self.clip {
            Some(clip) => self.geometry.intersection(clip),
            None => Some(self.geometry).filter(|geometry| !geometry.is_empty()),
        }?;
        match self.rotation {
            Some(rotation) => {
                let bounds = rotation.bounds(base);
                match rotation.clip {
                    Some(screen_clip) => bounds.intersection(screen_clip),
                    None => (!bounds.is_empty()).then_some(bounds),
                }
            }
            None => Some(base),
        }
    }
}

impl<T: Image> Element<T> {
    pub fn new(id: Id, geometry: Rectangle<i32, Physical>, draw: Draw<T>) -> Self {
        Self {
            id,
            geometry,
            draw,
            alpha: 1.0,
            opaque: Vec::new(),
            clip: None,
            hole: None,
            held: None,
            reach: 0,
            rotation: None,
        }
    }

    /// The same, holding nothing that must outlive drawing it: to compare
    /// a later frame's against without keeping a client's buffer.
    #[must_use]
    pub fn bare(&self) -> Self {
        Self {
            id: self.id,
            geometry: self.geometry,
            draw: self.draw.clone(),
            alpha: self.alpha,
            opaque: Vec::new(),
            clip: self.clip,
            hole: self.hole,
            held: None,
            reach: self.reach,
            rotation: self.rotation,
        }
    }

    /// What it draws, by name: a color, a texture, or the shader's.
    pub fn kind(&self) -> &'static str {
        match &self.draw {
            Draw::Solid(_) => "solid",
            Draw::Texture(_) => "texture",
            Draw::Effect { shader, .. } => shader.name,
        }
    }

    /// The count its changing content was at as it was made.
    pub fn content_count(&self) -> Option<u64> {
        Some(self.draw.sampled()?.content.as_ref()?.count)
    }

    pub(crate) fn content_counts(&self) -> (Option<u64>, Option<u64>) {
        let count_of =
            |sampled: Option<&Sampled<T>>| sampled.and_then(|s| Some(s.content.as_ref()?.count));
        (
            count_of(self.draw.sampled()),
            count_of(self.draw.secondary_sampled()),
        )
    }

    /// Whether both draw the same where they are, but for content.
    pub fn same_as(&self, other: &Self) -> bool {
        let same_rotation = match (self.rotation, other.rotation) {
            (None, None) => true,
            (Some(a), Some(b)) => a.same_as(b),
            _ => false,
        };
        self.geometry == other.geometry
            && self.clip == other.clip
            && self.hole == other.hole
            && self.reach == other.reach
            && self.alpha.to_bits() == other.alpha.to_bits()
            && same_rotation
            && self.draw.same_as(&other.draw)
    }

    fn content_damage_for(
        &self,
        previous: (Option<u64>, Option<u64>),
    ) -> Option<Vec<Rectangle<i32, Physical>>> {
        let area = self.area()?;
        if self.rotation.is_some() {
            return Some(vec![area]);
        }
        let mut rects = Vec::new();
        for (sampled, prev) in [
            (self.draw.sampled(), previous.0),
            (self.draw.secondary_sampled(), previous.1),
        ] {
            let current = sampled.and_then(|s| Some(s.content.as_ref()?.count));
            if current == prev {
                continue;
            }
            let sampled = sampled?;
            let content = sampled.content.as_ref()?;
            let damage = content.history.since(prev?)?;
            rects.extend(
                damage
                    .into_iter()
                    .filter_map(|rect| buffer_to_output(sampled, self.geometry, rect, self.reach))
                    .filter_map(|rect| rect.intersection(area)),
            );
        }
        Some(rects)
    }
}

/// The whole pixels within `rect`, at least `margin` in from its sides
/// across and down: where what is opaque over `rect` is, wherever on a pixel
/// its edges fall.
pub fn opaque_within(
    rect: Rectangle<f64, Physical>,
    margin: (f64, f64),
) -> Option<Rectangle<i32, Physical>> {
    let (left, top) = (
        (rect.loc.x + margin.0).ceil(),
        (rect.loc.y + margin.1).ceil(),
    );
    let right = (rect.loc.x + rect.size.w - margin.0).floor();
    let bottom = (rect.loc.y + rect.size.h - margin.1).floor();
    (right > left && bottom > top).then(|| {
        Rectangle::new(
            (left as i32, top as i32).into(),
            ((right - left) as i32, (bottom - top) as i32).into(),
        )
    })
}

/// How far in from the edges of what is opaque a picture drawn `stretch`
/// times as large as its texels may not be, as the linear filter mixes each
/// texel with those beside it: half a texel, less half a pixel.
pub fn texel_margin(stretch: (f64, f64)) -> (f64, f64) {
    (
        ((stretch.0 - 1.0) / 2.0).max(0.0),
        ((stretch.1 - 1.0) / 2.0).max(0.0),
    )
}

// Maps top-left-origin buffer damage to output pixels via the inverse of
// `texture_matrix` (omitting `y_inverted` V-flip because damage rects stay
// top-left even for bottom-first storage), grown by a texel when scaled for
// linear filtering.
fn buffer_to_output<T: Image>(
    sampled: &Sampled<T>,
    geometry: Rectangle<i32, Physical>,
    rect: Rectangle<i32, Buffer>,
    reach: i32,
) -> Option<Rectangle<i32, Physical>> {
    let turned = sampled.transform.transform_size(sampled.src.size);
    let scaled = (turned.w - f64::from(geometry.size.w)).abs() > f64::EPSILON
        || (turned.h - f64::from(geometry.size.h)).abs() > f64::EPSILON;
    let grow = i32::from(scaled);
    let size = sampled.image.size().to_f64();
    let bounds = if reach > 0 {
        Rectangle::from_size(size)
    } else {
        sampled.src
    };
    let rect = Rectangle::<i32, Buffer>::new(
        Point::from((rect.loc.x - grow, rect.loc.y - grow)),
        Size::from((rect.size.w + 2 * grow, rect.size.h + 2 * grow)),
    )
    .to_f64()
    .intersection(bounds)?;
    let to_texture = draw::texture_matrix(
        sampled.src,
        Rectangle::from_size(geometry.size),
        sampled.image.size(),
        sampled.transform,
    );
    let to_local = to_texture.inverse();
    let corners = [
        (rect.loc.x, rect.loc.y),
        (rect.loc.x + rect.size.w, rect.loc.y),
        (rect.loc.x, rect.loc.y + rect.size.h),
        (rect.loc.x + rect.size.w, rect.loc.y + rect.size.h),
    ]
    .map(|(x, y)| {
        to_local.transform_point2(glam::Vec2::new((x / size.w) as f32, (y / size.h) as f32))
    });
    let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for corner in corners {
        x0 = x0.min(corner.x);
        y0 = y0.min(corner.y);
        x1 = x1.max(corner.x);
        y1 = y1.max(corner.y);
    }
    // A hair inside a pixel edge is that edge, not the next pixel.
    let (x0, y0) = ((x0 + 1e-3).floor() as i32, (y0 + 1e-3).floor() as i32);
    let (x1, y1) = ((x1 - 1e-3).ceil() as i32, (y1 - 1e-3).ceil() as i32);
    Rectangle::new(
        Point::from((geometry.loc.x + x0 - reach, geometry.loc.y + y0 - reach)),
        Size::from((x1 - x0 + 2 * reach, y1 - y0 + 2 * reach)),
    )
    .intersection(geometry)
}

#[cfg(test)]
pub mod tests;
