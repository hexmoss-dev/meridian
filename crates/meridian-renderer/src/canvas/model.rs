//! A canvas as it is kept to be drawn: its tree, the animations running on
//! it, and the pictures and coverage kept from drawing it before.

mod resources;

use std::{
    borrow::Cow,
    cell::{Cell, RefCell},
    rc::Rc,
    time::{Duration, Instant},
};

use foldhash::{HashMap, HashMapExt};
use meridian_canvas::{
    Animation, Channel, Curve, Decoder, Edit, Effect, ImageId, Invalid, Malformed, Motion,
    NodeData, NodeId, Rect, Tree,
};

pub use self::resources::{Image, Resources};
use super::{
    GlassPane, Layer, Layers, PendingCorners, Shapes, builder::GroupCache, reach::ReachScratch,
    spinner::SpinnerClock,
};
use crate::{
    OutputElement,
    geometry::{Logical, Physical, Point, Rectangle, Scale, Size},
    scene::Id,
    target::Target,
    text::Hinting,
};

/// How long a picture a canvas was drawn through is kept once it is not,
/// for what draws through it again soon, as a card opened again, to take
/// it up from cache without redrawing the whole group.
pub const PICTURES_KEPT_FOR: Duration = Duration::from_secs(10);

// Full-window fade/stretch pictures and off-display snapshot sights stay warm
// across short spring overshoots without holding large buffers for 10 seconds.
pub(super) const TRANSIENT_KEPT_FOR: Duration = Duration::from_secs(2);

/// How a canvas' animations play.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pace {
    /// How many times faster than usual; infinite, there at once, when
    /// animations are off.
    pub speed: f64,
    /// Asked for less motion: what moves or goes on and on gets there at
    /// once.
    pub reduced: bool,
    /// Active desktop-wide spring preset.
    pub style: meridian_canvas::MotionStyle,
}

impl Default for Pace {
    fn default() -> Self {
        Self {
            speed: 1.0,
            reduced: false,
            style: meridian_canvas::MotionStyle::DepthPeel,
        }
    }
}

/// An edit a canvas did not take.
#[derive(Debug, thiserror::Error)]
pub enum Refused {
    #[error(transparent)]
    Malformed(#[from] Malformed),
    #[error(transparent)]
    Invalid(#[from] Invalid),
}

/// What a surface shows of its canvas once a commit is applied.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Content {
    /// It has none: it shows its buffer, if any.
    None,
    /// It has one, which shows nothing.
    Hidden,
    /// It has one this large.
    Shown(Size<i32, Logical>),
}

/// A rectangle of a canvas whose place is kept as last drawn: in its
/// surface's coordinates, and in its output's pixels.
#[derive(Debug, Clone, Copy)]
pub struct Marked {
    pub rect: Rectangle<f64, Logical>,
    pub placed: Option<Rectangle<f64, Physical>>,
}

impl Marked {
    pub fn new(rect: Rectangle<f64, Logical>) -> Self {
        Self { rect, placed: None }
    }
}

/// What is kept with each node to draw it from frame to frame.
pub(super) type CachedImages = Option<(u64, Option<Rc<[ImageId]>>)>;

#[derive(Debug, Default)]
pub struct Drawn {
    /// Of its elements: the shape, and its border.
    pub ids: [Id; 2],
    /// Of a text's elements, one for each run of glyphs it is drawn in.
    pub runs: RefCell<Vec<Id>>,
    /// What it may draw over, as worked out when the tree had taken that
    /// many edits.
    pub reach: Cell<Option<(u64, Option<Rect>)>>,
    /// Whether it is a sticky group or holds one, as worked out when the
    /// tree had taken that many edits.
    pub sticks: Cell<Option<(u64, bool)>>,
    /// Whether it is a glass node or holds one, as worked out when the tree
    /// had taken that many edits.
    pub has_glass: Cell<Option<(u64, bool)>>,
    /// Whether it is a spinner node or holds one, as worked out when the tree
    /// had taken that many edits.
    pub has_spinner: Cell<Option<(u64, bool)>>,
    /// Sorted, deduplicated image handles referenced by this node or its
    /// descendants, as worked out when the tree had taken that many edits.
    pub images: RefCell<CachedImages>,
}

/// A canvas' tree, the animations running on it, and what is kept from
/// drawing it.
#[derive(Debug)]
pub struct Model {
    pub tree: Tree<Drawn>,
    motions: HashMap<(NodeId, Channel), Motion>,
    /// Pre-edit resting value of active `Scale` and `Translation` motions so
    /// interrupted `Fade::In -> Fade::Out` rasterizes at the resting scale
    /// instead of a transient mid-flight fraction.
    rest_from: HashMap<(NodeId, Channel), [f32; 4]>,
    moving_channels: HashMap<NodeId, u16>,
    /// The pictures it was last drawn through, for `sight`.
    pub pictures: Pictures,
    sight: Option<Sight>,
    apart: Vec<(Sight, Pictures)>,
    /// Its panes of glass as last drawn, and the element under all it
    /// draws, which what is behind it starts under.
    pub glass: Vec<GlassPane>,
    /// Where the window it shows lay when it was last drawn, if it shows
    /// one: its glass blurs only what is within it.
    pub window: Option<Rectangle<f64, Physical>>,
    /// Where what is behind it is measured.
    pub gauge: Option<Marked>,
    /// Where the color of the window shown at it is told.
    pub tint: Option<Marked>,
    pub floor: Id,
    pub content_floor: Id,
    pub ceiling: Id,
    /// Window corners deferred until glass resolution finishes on this frame.
    pub pending_corners: Option<PendingCorners>,
    /// Accumulated progress of each spinner so speed changes do not jump.
    pub spinners: HashMap<NodeId, SpinnerClock>,
    /// Number of spinner nodes currently present in `tree`.
    pub(super) spinner_count: u32,
    /// Whether a visible spinner was drawn last time.
    pub spinning: bool,
    /// Stable stamp of the canvas's non-animating content as last drawn;
    /// `None` while any animation or spinner is active.
    pub content_stamp: Option<u64>,
    /// Whether the canvas was stretched on its last draw (e.g. Overview spread).
    pub stretched: bool,
    /// Uniform surface opacity applied on the last draw (`Spot::alpha`).
    pub surface_alpha: f32,
    /// The pace animations and spinners play at.
    pub pace: Pace,
    pub(super) reach_scratch: ReachScratch,
}

impl Default for Model {
    fn default() -> Self {
        Self {
            tree: Tree::default(),
            motions: HashMap::new(),
            rest_from: HashMap::new(),
            moving_channels: HashMap::new(),
            pictures: Pictures::default(),
            sight: None,
            apart: Vec::new(),
            glass: Vec::new(),
            window: None,
            gauge: None,
            tint: None,
            floor: Id::new(),
            content_floor: Id::new(),
            ceiling: Id::new(),
            pending_corners: None,
            spinners: HashMap::new(),
            spinner_count: 0,
            spinning: false,
            content_stamp: None,
            stretched: false,
            surface_alpha: 1.0,
            pace: Pace::default(),
            reach_scratch: ReachScratch::default(),
        }
    }
}

/// What a canvas is drawn for, which it keeps pictures of its own for: the
/// scale they are drawn at before any stretch, the colors they are drawn
/// in, and whether they go into a display's frame. The GPU draws a
/// display's frame only once all of it is built, so a draw for anything
/// else in between, as a window drawn alone for the color along its
/// edges, would leave what it drew in the pictures that frame shows.
#[derive(Debug, Clone, Copy)]
pub struct Sight {
    pub scale: Scale<f64>,
    pub target: Target,
    pub display: bool,
}

impl Sight {
    fn is(&self, other: &Self) -> bool {
        // A stretched canvas' scale comes back from the stretch a hair off.
        let near = |one: f64, other: f64| (one - other).abs() < 1e-9;
        near(self.scale.x, other.scale.x)
            && near(self.scale.y, other.scale.y)
            && self.target == other.target
            && self.display == other.display
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct ElementsKey {
    pub root: NodeId,
    pub root_changed: u64,
    pub resources: u64,
    pub icons: u64,
    pub glyphs: u64,
    pub hinting: Hinting,
    pub origin_fract: (u64, u64),
    pub scale: (u64, u64),
    pub alpha: u32,
    pub bounds_rel: Rectangle<i32, Physical>,
    pub surface_size: Size<i32, Physical>,
    pub target: Target,
    pub display: bool,
    pub defer_glass_corners: bool,
    pub shape_rel: Option<([i32; 4], [u64; 2], [u64; 4])>,
    pub simple_corners: bool,
    pub floor: Id,
    pub ceiling: Id,
    pub gauge: Option<[u64; 4]>,
    pub tint: Option<[u64; 4]>,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct CachedImage {
    pub index: usize,
    pub image_id: ImageId,
    pub size: (u32, u32),
    pub alpha: bool,
}

#[derive(Debug)]
pub(super) struct CachedElements {
    pub key: ElementsKey,
    pub origin: Point<f64, Physical>,
    pub surface_loc: Point<i32, Physical>,
    pub elements: Vec<OutputElement>,
    pub live_images: Vec<CachedImage>,
    /// Set when a live image slot was baked into an offscreen group, fade, or
    /// immediate rounded corner pass and cannot be refreshed in place.
    pub slot_stamp: Option<u64>,
    pub glass: Vec<GlassPane>,
    pub pending_corners: Option<PendingCorners>,
    pub active_layers: Vec<(NodeId, u64)>,
}

#[derive(Debug)]
pub(super) struct StretchedRun {
    pub elements: Vec<OutputElement>,
    pub opaque: Vec<Rectangle<i32, Physical>>,
    pub marks: Vec<OutputElement>,
}

#[derive(Debug)]
pub(super) struct StretchedCache {
    pub stamp: u64,
    pub runs: Vec<StretchedRun>,
    pub glass: Vec<GlassPane>,
    pub active_layers: Vec<(NodeId, u64)>,
}

/// The pictures and coverage kept from drawing a canvas for one sight.
#[derive(Debug, Default)]
pub struct Pictures {
    /// Of groups drawn on their own.
    pub layers: Layers,
    /// The coverage of its paths, and of glyphs too large for a page.
    pub shapes: Shapes,
    /// What it draws in the window's corners, each corner a picture cut to
    /// the window's rounded shape; or all it draws as the first, when the
    /// shape does not lie on whole pixels. A set for each run between its
    /// panes of glass, as the pictures below.
    pub shaped: Vec<[Layer; 4]>,
    /// All it draws in one picture for each run between its panes of
    /// glass, while it fades as one, and when it last did.
    pub faded: Vec<Layer>,
    pub faded_used: Option<Instant>,
    /// All it draws in one picture at its own scale for each run between
    /// its panes of glass, while it is drawn stretched, and when it last
    /// was.
    pub stretched: Vec<Layer>,
    pub stretched_used: Option<Instant>,
    pub(super) stretched_cache: Option<StretchedCache>,
    /// Cached elements of static non-moving, non-glass, non-sticky groups.
    pub(super) group_cache: GroupCache,
    /// Last resting element list and glass panes built for this sight.
    pub(super) elements: Option<CachedElements>,
    /// Key seen on the previous cacheable frame so caching promotes only on
    /// two consecutive identical frames.
    pub(super) last_elements_key: Option<ElementsKey>,
    /// When it was last drawn through, while they are kept from then.
    pub drawn: Option<Instant>,
}

impl Pictures {
    fn remove_node(&mut self, node: NodeId) {
        self.layers.remove_node(node);
        self.shapes.remove_node(node);
        self.group_cache.remove_node(node);
    }

    fn until(&self, drawn_kept_for: Duration) -> Option<Instant> {
        let transient = [self.faded_used, self.stretched_used]
            .into_iter()
            .flatten()
            .map(|used| used + TRANSIENT_KEPT_FOR);
        self.drawn
            .map(|used| used + drawn_kept_for)
            .into_iter()
            .chain(transient)
            .chain(self.layers.until(PICTURES_KEPT_FOR))
            .min()
    }

    fn let_go(&mut self, now: Instant, drawn_kept_for: Duration) {
        let gone = |used: Option<Instant>, ttl: Duration| {
            used.is_some_and(|used| now.saturating_duration_since(used) >= ttl)
        };
        if gone(self.drawn, drawn_kept_for) {
            self.layers = Layers::default();
            self.shapes = Shapes::default();
            self.shaped = Vec::new();
            self.group_cache.clear();
            self.elements = None;
            self.last_elements_key = None;
            self.drawn = None;
        }
        if self.drawn.is_none() || gone(self.faded_used, TRANSIENT_KEPT_FOR) {
            self.faded = Vec::new();
            self.faded_used = None;
        }
        if self.drawn.is_none() || gone(self.stretched_used, TRANSIENT_KEPT_FOR) {
            self.stretched = Vec::new();
            self.stretched_used = None;
            self.stretched_cache = None;
        }
        self.layers.let_go(now, PICTURES_KEPT_FOR);
    }
}

impl Model {
    /// Whether this canvas deferred rounded window corners past glass
    /// resolution for the last drawn frame.
    pub fn has_pending_corners(&self) -> bool {
        self.pending_corners.is_some()
    }

    /// Window bounding rectangle for deferred rounded corners, if any.
    pub fn pending_corners_area(&self) -> Option<Rectangle<i32, Physical>> {
        self.pending_corners.map(|pending| pending.whole)
    }

    /// Drops all cached GPU pictures kept for this canvas so they are redrawn
    /// on a recreated device.
    pub fn clear_pictures(&mut self) {
        self.pictures = Pictures::default();
        self.pending_corners = None;
        self.sight = None;
        self.apart.clear();
    }

    /// A node's values as shown at `now`, its animations where they are.
    pub fn shown<'a>(&self, id: NodeId, data: &'a NodeData, now: Instant) -> Cow<'a, NodeData> {
        if self.moving_channels.is_empty() {
            return Cow::Borrowed(data);
        }
        let mut shown = Cow::Borrowed(data);
        let Some(&mask) = self.moving_channels.get(&id) else {
            return shown;
        };
        for (bit, channel) in Channel::ALL.into_iter().enumerate() {
            if mask & (1u16 << bit) != 0
                && let Some(motion) = self.motions.get(&(id, channel))
            {
                shown.to_mut().set_channel(channel, motion.value(now));
            }
        }
        shown
    }

    /// A refresh at `shown` drew it, which tells how long before each the
    /// channels a finger moves are drawn where it had them.
    pub fn drawn_at(&mut self, shown: Instant) {
        for motion in self.motions.values_mut() {
            motion.drawn_at(shown);
        }
    }

    /// Whether any channel motion is currently active on the tree.
    pub(super) fn has_moving(&self) -> bool {
        !self.motions.is_empty()
    }

    /// The nodes on their way somewhere.
    pub fn moving(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.motions.keys().map(|&(id, _)| id)
    }

    /// Whether `id` itself has any active channel motion.
    pub(super) fn node_moving(&self, id: NodeId) -> bool {
        self.moving_channels.contains_key(&id)
    }

    /// Whether `id` itself is animating strictly along `Channel::Translation`.
    pub(super) fn moving_only_translation(&self, id: NodeId) -> bool {
        self.moving_channels.get(&id).copied() == Some(channel_bit(Channel::Translation))
    }

    /// Whether `id` itself is animating strictly along `Channel::Radii`.
    pub(super) fn moving_only_radii(&self, id: NodeId) -> bool {
        self.moving_channels.get(&id).copied() == Some(channel_bit(Channel::Radii))
    }

    /// Whether `channel` on `id` is still animating at `now`.
    pub(super) fn channel_moving(&self, id: NodeId, channel: Channel, now: Instant) -> bool {
        !self.moving_channels.is_empty()
            && self
                .moving_channels
                .get(&id)
                .is_some_and(|&mask| mask & channel_bit(channel) != 0)
            && self
                .motions
                .get(&(id, channel))
                .is_some_and(|motion| !motion.done(now))
    }

    /// Where a node's `channel` on its way somewhere started from.
    pub fn started_from(&self, id: NodeId, channel: Channel) -> Option<[f32; 4]> {
        self.motions.get(&(id, channel)).map(Motion::started_from)
    }

    /// Pre-edit resting value of an active `Scale` or `Translation` motion.
    pub(super) fn rest_from(&self, id: NodeId, channel: Channel) -> Option<[f32; 4]> {
        self.rest_from.get(&(id, channel)).copied()
    }

    /// Whether any node is on its way somewhere, or a moving spinner shows.
    pub fn animating(&self) -> bool {
        !self.motions.is_empty() || (self.spinner_count > 0 && super::spinner::moves(self.pace))
    }

    /// Whether any node is on its way to rest; not one going on until its
    /// client ends it, as a caret blinks, nor a spinner.
    pub fn settling(&self) -> bool {
        self.motions.values().any(|motion| motion.ends().is_some())
    }

    /// Ends the animations that have come to rest by `now`, calling
    /// `settled` with the cookie of each the client asked to hear of.
    pub fn settle(&mut self, now: Instant, mut settled: impl FnMut(u32)) {
        let moving_channels = &mut self.moving_channels;
        let rest_from = &mut self.rest_from;
        self.motions.retain(|&(node, channel), motion| {
            if !motion.done(now) {
                return true;
            }
            if motion.cookie() != 0 {
                settled(motion.cookie());
            }
            clear_channel(moving_channels, node, channel);
            rest_from.remove(&(node, channel));
            false
        });
    }

    /// When the first animation the client asked to hear of comes to rest;
    /// none while none will by itself.
    pub fn settles_at(&self) -> Option<Instant> {
        self.motions
            .values()
            .filter(|motion| motion.cookie() != 0)
            .filter_map(Motion::ends)
            .min()
    }

    /// Updates the pace animations and spinners play at, advancing running
    /// spinners to `now` at the previous pace so their arcs do not jump.
    pub fn set_pace(&mut self, pace: Pace, now: Instant) {
        if self.pace == pace {
            return;
        }
        for clock in self.spinners.values_mut() {
            clock.advance(now, self.pace);
        }
        self.pace = pace;
    }

    /// Applies encoded edits at `now`, their animations playing at `pace`:
    /// whether they started one, and the first that cannot be applied, the
    /// rest left as they are.
    pub fn apply(&mut self, bytes: &[u8], now: Instant, pace: Pace) -> (bool, Option<Refused>) {
        self.set_pace(pace, now);
        let mut effects = Vec::new();
        let mut started = false;
        for edit in Decoder::new(bytes) {
            let applied = edit
                .map_err(Refused::from)
                .and_then(|edit| self.apply_single_edit(edit, now, &mut effects));
            if let Err(refused) = applied {
                return (started, Some(refused));
            }
            self.pictures.elements = None;
            self.pictures.last_elements_key = None;
            self.pictures.stretched_cache = None;
            for effect in effects.drain(..) {
                started |= self.take(&effect, now, pace);
            }
        }
        (started, None)
    }

    fn apply_single_edit(
        &mut self,
        edit: Edit,
        now: Instant,
        effects: &mut Vec<Effect>,
    ) -> Result<(), Refused> {
        effects.clear();
        let invalidated = self.collect_invalidated_ancestors(&edit);
        let spinner_change = match &edit {
            Edit::Node { id, node } => Some((
                *id,
                matches!(
                    self.tree.get(*id).map(|n| &n.data),
                    Ok(NodeData::Spinner(_))
                ),
                matches!(node, NodeData::Spinner(_)),
            )),
            _ => None,
        };
        self.tree.apply(edit, effects).map_err(Refused::from)?;
        self.invalidate_group_cache(invalidated);
        if let Some((id, was_spinner, is_spinner)) = spinner_change {
            self.update_spinner_count(id, was_spinner, is_spinner, now);
        }
        Ok(())
    }

    fn collect_invalidated_ancestors(&self, edit: &Edit) -> Option<Vec<NodeId>> {
        let mut at = match edit {
            Edit::Node { id, .. } | Edit::Destroy(id) => Some(*id),
            Edit::Children { group, .. } => Some(*group),
            Edit::Animate(animation) => Some(animation.node),
            Edit::Size { .. } | Edit::Root(_) => return None,
        };
        let mut invalidated = Vec::new();
        while let Some(id) = at {
            invalidated.push(id);
            at = self
                .tree
                .get(id)
                .ok()
                .and_then(meridian_canvas::Node::parent);
        }
        Some(invalidated)
    }

    fn invalidate_group_cache(&mut self, invalidated: Option<Vec<NodeId>>) {
        let all_pictures = std::iter::once(&mut self.pictures)
            .chain(self.apart.iter_mut().map(|(_, pictures)| pictures));
        match invalidated {
            None => {
                for pictures in all_pictures {
                    pictures.group_cache.clear();
                }
            }
            Some(ids) => {
                for pictures in all_pictures {
                    for &id in &ids {
                        pictures.group_cache.remove_node(id);
                    }
                }
            }
        }
    }

    fn update_spinner_count(
        &mut self,
        id: NodeId,
        was_spinner: bool,
        is_spinner: bool,
        now: Instant,
    ) {
        match (was_spinner, is_spinner) {
            (false, true) => {
                self.spinner_count = self.spinner_count.saturating_add(1);
                self.spinners
                    .entry(id)
                    .or_insert_with(|| SpinnerClock::start(now));
            }
            (true, false) => {
                self.spinner_count = self.spinner_count.saturating_sub(1);
                self.spinners.remove(&id);
                if self.spinner_count == 0 {
                    self.spinning = false;
                }
            }
            (true, true) => {
                self.spinners
                    .entry(id)
                    .or_insert_with(|| SpinnerClock::start(now));
            }
            (false, false) => {
                self.spinners.remove(&id);
            }
        }
    }

    fn take(&mut self, effect: &Effect, now: Instant, pace: Pace) -> bool {
        match *effect {
            Effect::Animate { animation, from } => {
                let key = (animation.node, animation.channel);
                if self
                    .motions
                    .get_mut(&key)
                    .is_some_and(|running| running.amend(&animation, now))
                {
                    return true;
                }
                let (value, velocity) =
                    self.motions.get(&key).map_or((from, [0.0; 4]), |running| {
                        (running.value(now), running.velocity(now))
                    });
                let speed = speed(&animation, pace);
                let style = if pace.reduced {
                    meridian_canvas::MotionStyle::DepthPeel
                } else {
                    pace.style
                };
                self.motions.insert(
                    key,
                    Motion::new_with_style(&animation, value, velocity, now, speed, style),
                );
                if matches!(animation.channel, Channel::Scale | Channel::Translation) {
                    self.rest_from.insert(key, from);
                }
                *self.moving_channels.entry(animation.node).or_insert(0) |=
                    channel_bit(animation.channel);
                true
            }
            Effect::Set { node, channel } => {
                if self.motions.remove(&(node, channel)).is_some() {
                    clear_channel(&mut self.moving_channels, node, channel);
                }
                self.rest_from.remove(&(node, channel));
                false
            }
            Effect::Destroyed(node) => {
                if self.moving_channels.remove(&node).is_some() {
                    self.motions.retain(|(of, _), _| *of != node);
                    self.rest_from.retain(|(of, _), _| *of != node);
                }
                if self.spinners.remove(&node).is_some() {
                    self.spinner_count = self.spinner_count.saturating_sub(1);
                    if self.spinner_count == 0 {
                        self.spinning = false;
                    }
                }
                self.pictures.remove_node(node);
                for (_, pictures) in &mut self.apart {
                    pictures.remove_node(node);
                }
                false
            }
        }
    }

    /// What the surface shows of it.
    pub fn content(&self) -> Content {
        let (width, height) = self.tree.size();
        let size = Size::from((
            i32::try_from(width).unwrap_or(i32::MAX),
            i32::try_from(height).unwrap_or(i32::MAX),
        ));
        if self.tree.root().is_some() && size.w > 0 && size.h > 0 {
            Content::Shown(size)
        } else {
            Content::Hidden
        }
    }

    /// Takes up the pictures kept for `sight` to draw through, keeping
    /// those it was drawn through before apart, and returns the canonical
    /// scale stored for that sight so stretched draws keep bit-identical
    /// tile cache keys across frames.
    pub fn draw_for(&mut self, sight: Sight) -> Scale<f64> {
        if let Some(drawn) = self.sight
            && drawn.is(&sight)
        {
            return drawn.scale;
        }
        let kept = (self.apart.iter())
            .position(|(apart, _)| apart.is(&sight))
            .map(|at| self.apart.swap_remove(at));
        let (canonical, pictures) = match kept {
            Some((apart, pictures)) => (apart, pictures),
            None => (sight, Pictures::default()),
        };
        let before = std::mem::replace(&mut self.pictures, pictures);
        if let Some(drawn) = self.sight.replace(canonical)
            && before.drawn.is_some()
        {
            self.apart.push((drawn, before));
        }
        canonical.scale
    }

    /// When the first of its pictures not drawn through lately is let go
    /// of.
    pub fn pictures_until(&self) -> Option<Instant> {
        let primary_ttl = sight_ttl(self.sight);
        std::iter::once((primary_ttl, &self.pictures))
            .chain(
                self.apart
                    .iter()
                    .map(|(sight, pictures)| (sight_ttl(Some(*sight)), pictures)),
            )
            .filter_map(|(ttl, pictures)| pictures.until(ttl))
            .min()
    }

    /// Drops cached rounded window corner layers across every kept sight so
    /// textures held in their damage trackers (such as glass backdrops) are
    /// released immediately.
    pub fn clear_shaped_corners(&mut self) {
        for pictures in std::iter::once(&mut self.pictures)
            .chain(self.apart.iter_mut().map(|(_, pictures)| pictures))
        {
            if !pictures.shaped.is_empty() {
                pictures.shaped.clear();
                pictures.elements = None;
                pictures.last_elements_key = None;
            }
        }
        self.pending_corners = None;
    }

    /// Lets go of the pictures not drawn through for a while: all of those
    /// for what it was not drawn for in that while.
    pub fn let_go_of_pictures(&mut self, now: Instant) {
        self.pictures.let_go(now, sight_ttl(self.sight));
        for (sight, pictures) in &mut self.apart {
            pictures.let_go(now, sight_ttl(Some(*sight)));
        }
        self.apart.retain(|(_, pictures)| pictures.drawn.is_some());
    }
}

fn sight_ttl(sight: Option<Sight>) -> Duration {
    if sight.is_some_and(|sight| !sight.display) {
        TRANSIENT_KEPT_FOR
    } else {
        PICTURES_KEPT_FOR
    }
}

fn channel_bit(channel: Channel) -> u16 {
    let index = Channel::ALL.iter().position(|&c| c == channel).unwrap_or(0);
    1u16 << index
}

fn clear_channel(moving: &mut HashMap<NodeId, u16>, node: NodeId, channel: Channel) {
    if let Some(mask) = moving.get_mut(&node) {
        *mask &= !channel_bit(channel);
        if *mask == 0 {
            moving.remove(&node);
        }
    }
}

fn speed(animation: &Animation, pace: Pace) -> f64 {
    let moves = matches!(
        animation.channel,
        Channel::Translation | Channel::Scale | Channel::Turn | Channel::Bounds
    ) || matches!(
        animation.curve,
        Curve::Leap { .. } | Curve::Sweep { .. } | Curve::Wave { .. }
    );
    if pace.reduced && moves {
        f64::INFINITY
    } else {
        pace.speed
    }
}

#[cfg(test)]
mod tests;
