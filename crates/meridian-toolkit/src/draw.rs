//! Views laid out, sent as canvas nodes: a group each, a rectangle under
//! it when it is painted, a text node a run of its label, sending only
//! what changed since last drawn.

mod animate;
mod content;
mod layer;
mod look;
mod scroll;
#[cfg(test)]
#[expect(clippy::float_cmp, reason = "colors are compared as they were given")]
mod tests;
mod touch;
mod traverse;

pub(crate) use self::{
    content::{
        PaintedRun, PaintedUnderline, prepare_painted_spans, push_bucket as push_spot_bucket,
    },
    look::{DrawnFrom, decoration_lines},
    touch::{TouchBarDraw, TouchOverlay},
};

use std::{
    num::NonZeroU32,
    path::Path,
    time::{Duration, Instant},
};

use meridian_canvas::{
    Animation, Channel, Color, Curve, Edit, FontId, ImageId, NodeData, NodeId, Point, limits,
};
use meridian_motion::Spring;
use meridian_text::{FontData, Typesetter};

use self::look::link_for;
pub(crate) use self::look::on_colored_surface;
use crate::{
    tree::{self, Node, Touched},
    view::FadePose,
};

pub(crate) trait Fonts {
    fn font(
        &mut self,
        typesetter: &mut Typesetter,
        font: &FontData,
        coords: &[i16],
    ) -> Option<FontId>;
}

pub(crate) trait Pictures {
    fn picture(
        &mut self,
        path: &Path,
        room: (f32, f32),
        covering: bool,
    ) -> Option<(ImageId, (u32, u32))>;

    fn thumbnail(&mut self, _path: &Path, _max_side: u32) -> Option<(ImageId, (u32, u32))> {
        None
    }

    fn picture_bytes(
        &mut self,
        _bytes: &std::sync::Arc<[u8]>,
        _room: (f32, f32),
        _covering: bool,
    ) -> Option<(ImageId, (u32, u32))> {
        None
    }
}

#[derive(Debug, Default)]
pub(crate) struct Ids {
    last: u32,
    free: Vec<NodeId>,
    freed: Vec<NodeId>,
    cookie: u32,
    arrivals: Vec<(NodeId, Channel, u32)>,
    full: bool,
    revision: u64,
}

const ROOM: usize = 1024;

impl Ids {
    pub(crate) fn sent(&mut self) {
        self.free.append(&mut self.freed);
    }

    pub(crate) fn take(&mut self) -> NodeId {
        self.revision = self.revision.wrapping_add(1);
        self.free.pop().unwrap_or_else(|| {
            self.last += 1;
            NodeId(NonZeroU32::new(self.last).expect("fewer nodes than ids"))
        })
    }

    pub(crate) fn release(&mut self, id: NodeId) {
        self.freed.push(id);
    }

    fn fit(&mut self) -> bool {
        let live = self.last as usize - self.free.len();
        if live + ROOM <= limits::NODES {
            return true;
        }
        if !std::mem::replace(&mut self.full, true) {
            tracing::warn!("views left out past {} nodes", limits::NODES - ROOM);
        }
        false
    }

    pub(crate) fn cookie(&mut self) -> u32 {
        self.cookie = self.cookie.checked_add(1).unwrap_or(1);
        self.cookie
    }

    #[cfg(test)]
    pub(crate) fn fill_to_limit(&mut self) {
        self.last = (limits::NODES - ROOM + 1) as u32;
    }

    pub(crate) fn record_arrival(&mut self, node: NodeId, channel: Channel, cookie: u32) {
        if cookie != 0 {
            self.cancel_arrival_channel(node, channel);
            self.arrivals.push((node, channel, cookie));
        }
    }

    pub(crate) fn cancel_arrival_channel(&mut self, node: NodeId, channel: Channel) {
        if !self.arrivals.is_empty() {
            self.arrivals
                .retain(|&(id, chan, _)| id != node || chan != channel);
        }
    }

    pub(crate) fn cancel_arrival_node(&mut self, node: NodeId) {
        if !self.arrivals.is_empty() {
            self.arrivals.retain(|&(id, _, _)| id != node);
        }
    }

    pub(crate) fn cancel_changed_arrivals(&mut self, node: NodeId, was: &NodeData, is: &NodeData) {
        if self.arrivals.is_empty() {
            return;
        }
        self.arrivals.retain(|&(id, channel, _)| {
            id != node
                || was.channel(channel).map(|v| v.map(f32::to_bits))
                    == is.channel(channel).map(|v| v.map(f32::to_bits))
        });
    }

    pub(crate) fn settle_arrivals(&mut self, cookies: &[u32]) {
        if !self.arrivals.is_empty() {
            self.arrivals
                .retain(|&(_, _, cookie)| !cookies.contains(&cookie));
        }
    }

    pub(crate) fn has_pending_arrivals(&self) -> bool {
        !self.arrivals.is_empty()
    }

    #[cfg(test)]
    pub(crate) fn arrival_cookies(&self) -> Vec<u32> {
        self.arrivals.iter().map(|&(_, _, cookie)| cookie).collect()
    }
}

const MARQUEE_FADE: f32 = 12.0;

const BAR_FILL: f32 = 0.42;
const SLIDE_WAIT: f32 = 2.0;

const CHANNELS: [Channel; 12] = Channel::ALL;

const SNAP_LAYOUT_CHANNELS: [Channel; 10] = [
    Channel::Scale,
    Channel::Turn,
    Channel::Opacity,
    Channel::Color,
    Channel::Radii,
    Channel::BorderColor,
    Channel::BottomColor,
    Channel::SuccessColor,
    Channel::WarningColor,
    Channel::ErrorColor,
];

fn curve(spring: Spring) -> Curve {
    Curve::Spring {
        response: spring.response as f32,
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum Fade {
    In(Spring, FadePose),
    Out(Spring, u32, FadePose),
    PoseIn(Spring, FadePose),
    PoseOut(Spring, FadePose),
    PoseGone(FadePose),
    ChildrenIn,
    ChildrenOut(u32),
    Gone(FadePose),
    Unfold(Spring, Point),
    Fold(Spring, u32, Point),
}

impl Fade {
    pub(crate) fn turns(self) -> bool {
        match self {
            Self::In(_, pose)
            | Self::Out(_, _, pose)
            | Self::PoseIn(_, pose)
            | Self::PoseOut(_, pose)
            | Self::PoseGone(pose)
            | Self::Gone(pose) => pose.turn != 0.0,
            Self::ChildrenIn | Self::ChildrenOut(_) | Self::Unfold(..) | Self::Fold(..) => false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum FoldBounds {
    Unfold(Spring),
    Fold(Spring),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ParentFade {
    PoseIn,
    PoseOut,
    PoseGone,
    ChildrenIn,
}

pub(crate) type Slot = Option<(NodeId, NodeData)>;

const BAND_FILL: f32 = 0.2;

const CARET: f32 = 1.0;
const BLINK_WAIT: f32 = 0.45;
const BLINK_FADE: f32 = 0.15;
const BLINK_FOR: Duration = Duration::from_secs(10);

const DIMMED: f32 = 0.55;

const SUNK: f32 = 0.95;
const SUNK_CHANNELS: [Channel; 2] = [Channel::Translation, Channel::Scale];

const PULSE_DIMS: f32 = 0.7;
const PULSE_SECONDS: f32 = 1.4;

const INSENSITIVE: f32 = 0.5;
pub(crate) const REVEAL_TOUCH_REST: f32 = 0.55;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum HoverReveal {
    Hidden,
    TouchRest,
    #[default]
    Shown,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Leaving {
    Allowed,
    Resize,
    Canceled,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Pace {
    pub(crate) speed: f64,
    pub(crate) reduced: bool,
    pub(crate) style: meridian_motion::MotionStyle,
}

impl Default for Pace {
    fn default() -> Self {
        Self {
            speed: 1.0,
            reduced: false,
            style: meridian_motion::MotionStyle::DepthPeel,
        }
    }
}

impl Pace {
    pub(crate) fn from_rendering(rendering: &meridian_style::Rendering) -> Self {
        Self {
            speed: if rendering.animations {
                rendering.speed
            } else {
                f64::INFINITY
            },
            reduced: rendering.reduced_motion,
            style: rendering.motion_style,
        }
    }

    pub(crate) fn effective_style(self) -> meridian_motion::MotionStyle {
        if self.reduced {
            meridian_motion::MotionStyle::DepthPeel
        } else {
            self.style
        }
    }

    pub(crate) fn effective_speed(self) -> f64 {
        if self.speed > 0.0 { self.speed } else { 1.0 }
    }

    pub(crate) fn spatial_pace(self) -> f64 {
        if self.reduced {
            f64::INFINITY
        } else {
            self.effective_speed()
        }
    }

    pub(crate) fn snaps_spatial(self) -> bool {
        self.reduced || !self.effective_speed().is_finite()
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct DrawMode {
    pub(crate) pace: Pace,
    pub(crate) track_arrivals: bool,
    pub(crate) snap_layout: bool,
    pub(crate) snap_resize_transitions: bool,
    pub(crate) snap_color: bool,
    pub(crate) recolor_all: bool,
    pub(crate) corner_morph: Option<Spring>,
    pub(crate) touch_reveal: bool,
    pub(crate) root_drawn: bool,
}

pub(crate) struct Drawing<'a> {
    pub(crate) typesetter: &'a mut Typesetter,
    pub(crate) fonts: &'a mut dyn Fonts,
    pub(crate) pictures: &'a mut dyn Pictures,
    pub(crate) ids: &'a mut Ids,
    pub(crate) edits: &'a mut Vec<Edit>,
    pub(crate) signals: [Color; 3],
    pub(crate) foreground: Color,
    pub(crate) ground: Color,
    pub(crate) focus_ring: (Color, f32),
    pub(crate) selection: Color,
    pub(crate) link: Color,
    pub(crate) default_link: Color,
    pub(crate) transition: Option<Spring>,
    pub(crate) recolor: Option<Spring>,
    pub(crate) parent_fade: Option<ParentFade>,
    pub(crate) held: bool,
    pub(crate) hover_revealed: bool,
    pub(crate) afresh: bool,
    pub(crate) leaving: Leaving,
    pub(crate) mode: DrawMode,
    pub(crate) scale: f32,
    pub(crate) now: Instant,
    pub(crate) blinks_until: Option<Instant>,
    pub(crate) surface: Option<wayland_client::backend::ObjectId>,
}

#[derive(Clone, Copy)]
pub(super) struct Inherited {
    pub(super) foreground: Color,
    pub(super) ground: Color,
    link: Color,
    recolor: Option<Spring>,
    held: bool,
    pub(super) hover_revealed: bool,
}

impl Drawing<'_> {
    fn push_inherited<M>(&mut self, node: &Node<M>, touch: Touched) -> Inherited {
        let saved = Inherited {
            foreground: self.foreground,
            ground: self.ground,
            link: self.link,
            recolor: self.recolor,
            held: self.held,
            hover_revealed: self.hover_revealed,
        };
        let (foreground, ground) =
            look::inherited_colors(&node.look, touch, saved.foreground, saved.ground);
        self.foreground = foreground;
        self.ground = ground;
        self.link = link_for(
            &node.look,
            touch,
            self.foreground,
            saved.link,
            self.default_link,
        );
        self.recolor = if self.mode.recolor_all {
            saved.recolor.or(node.look.recolor)
        } else {
            node.look.recolor.or(saved.recolor)
        };
        self.held = saved.held || node.touched.held;
        self.hover_revealed = if node.look.hover_scope {
            node.touched.hovered
        } else {
            saved.hover_revealed
        };
        saved
    }

    fn pop_inherited(&mut self, saved: Inherited) {
        self.foreground = saved.foreground;
        self.ground = saved.ground;
        self.link = saved.link;
        self.recolor = saved.recolor;
        self.held = saved.held;
        self.hover_revealed = saved.hover_revealed;
    }

    pub(super) fn allows_leaving(&self) -> bool {
        self.leaving == Leaving::Allowed
            || (self.leaving == Leaving::Resize && self.transition.is_some())
    }

    pub(crate) fn cancel_layout_transitions<M>(&mut self, node: &mut Node<M>) {
        self.leaving = Leaving::Resize;
        self.cancel_transitions_inner(node, false, false);
    }

    pub(crate) fn cancel_transitions<M>(&mut self, node: &mut Node<M>) {
        self.leaving = Leaving::Canceled;
        self.cancel_transitions_inner(node, true, false);
    }

    fn cancel_transitions_inner<M>(
        &mut self,
        node: &mut Node<M>,
        clear_attention: bool,
        in_resize_transition: bool,
    ) {
        let active_resize = !clear_attention
            && (in_resize_transition
                || animate::active_resize_transition(node, self.now, self.mode.pace));
        if !clear_attention && node.sent.subtree_clean && !active_resize {
            return;
        }
        node.sent.fold_transition = None;
        let keep_resize_transition = !clear_attention && animate::has_resize_transition(node);
        if !keep_resize_transition && let Some((_, began)) = &mut node.sent.transition {
            *began = None;
        }
        if look::effective_turn(node) == 0.0 {
            node.sent.turned = false;
            node.sent.turn_until = None;
        }
        if clear_attention {
            if let tree::Shown::Scroll(scrolled) = &mut node.shown {
                scrolled.cancel_glide();
            }
            node.sent.attention_cookie = None;
            if let Some((id, _)) = node.sent.attention_node.take() {
                self.destroy(id);
            }
            if node.sent.lens_flight != crate::lens::LensFlight::Idle {
                node.sent.lens_flight = crate::lens::LensFlight::Idle;
                node.sent.drawn_from = None;
                node.sent.subtree_clean = false;
            }
        }
        if !active_resize {
            for departing in node.departing.drain(..) {
                self.forget(departing.node);
            }
        }
        for child in &mut node.children {
            if !active_resize && !node.shown.shows(child) {
                child.leaving = None;
            }
            self.cancel_transitions_inner(child, clear_attention, active_resize);
        }
    }

    pub(crate) fn root<M>(&mut self, root: &mut Node<M>, fade: Option<Fade>) -> (NodeId, bool) {
        self.mode.root_drawn = root.sent.group.is_some();
        let rev_before = self.ids.revision;
        animate::mark_starting_folds(root);
        let drawn = self.node(root, fade);
        #[cfg(debug_assertions)]
        {
            let afresh = std::mem::replace(&mut self.afresh, true);
            let mark = self.edits.len();
            animate::mark_starting_folds(root);
            self.node(root, fade);
            assert!(
                self.edits.len() == mark,
                "nodes skipped as drawn changed: {:?}",
                &self.edits[mark..]
            );
            self.afresh = afresh;
        }
        if self.ids.revision != rev_before || root.sent.index.as_ref().is_none_or(|i| !i.valid) {
            root.rebuild_index();
        }
        drawn
    }

    pub(crate) fn send_slot(&mut self, slot: &mut Slot, data: NodeData) -> NodeId {
        self.send(slot, data)
    }

    pub(crate) fn send_optional(
        &mut self,
        slot: &mut Slot,
        data: Option<NodeData>,
    ) -> Option<NodeId> {
        if let Some(data) = data {
            Some(self.send(slot, data))
        } else {
            if let Some((id, _)) = slot.take() {
                self.destroy(id);
            }
            None
        }
    }

    pub(crate) fn destroy_id(&mut self, id: NodeId) {
        self.destroy(id);
    }

    pub(crate) fn set_children(
        &mut self,
        group: NodeId,
        stored: &mut Vec<NodeId>,
        next: Vec<NodeId>,
    ) {
        if *stored != next {
            self.edits.push(Edit::Children {
                group,
                children: next.clone(),
            });
            *stored = next;
        }
    }

    fn send(&mut self, slot: &mut Slot, data: NodeData) -> NodeId {
        if let Some((id, sent)) = slot
            && std::mem::discriminant(sent) != std::mem::discriminant(&data)
        {
            let id = *id;
            *slot = None;
            self.destroy(id);
        }
        if let Some(spring) = self.mode.corner_morph
            && let Some((id, sent)) = slot.as_mut()
            && let (Some(was), Some(is)) =
                (sent.channel(Channel::Radii), data.channel(Channel::Radii))
            && was.map(f32::to_bits) != is.map(f32::to_bits)
            && animatable_radii(was)
            && animatable_radii(is)
        {
            self.push_animate(Animation {
                node: *id,
                channel: Channel::Radii,
                target: is,
                velocity: None,
                curve: curve(spring),
                cookie: 0,
            });
            sent.set_channel(Channel::Radii, is);
        }
        match slot {
            Some((id, sent)) if *sent == data => *id,
            Some((id, sent)) => {
                self.ids.cancel_changed_arrivals(*id, sent, &data);
                self.edits.push(Edit::Node {
                    id: *id,
                    node: data.clone(),
                });
                *sent = data;
                *id
            }
            None => {
                let id = self.ids.take();
                self.edits.push(Edit::Node {
                    id,
                    node: data.clone(),
                });
                *slot = Some((id, data));
                id
            }
        }
    }

    fn send_moving(&mut self, slot: &mut Slot, data: NodeData, spring: Option<Spring>) -> NodeId {
        let channels: &[Channel] = if self.mode.snap_layout && self.transition.is_none() {
            &SNAP_LAYOUT_CHANNELS
        } else {
            &CHANNELS
        };
        self.send_gliding(slot, data, spring, channels)
    }

    fn send_gliding(
        &mut self,
        slot: &mut Slot,
        data: NodeData,
        spring: Option<Spring>,
        channels: &[Channel],
    ) -> NodeId {
        self.send_gliding_with(slot, data, spring, channels, None, false)
            .0
    }

    fn send_gliding_with(
        &mut self,
        slot: &mut Slot,
        data: NodeData,
        spring: Option<Spring>,
        channels: &[Channel],
        velocity: Option<Point>,
        wants_settled: bool,
    ) -> (NodeId, Vec<(Channel, u32)>) {
        let mut cookies = Vec::new();
        if let (Some(spring), Some((id, sent))) = (spring, slot.as_mut())
            && std::mem::discriminant(sent) == std::mem::discriminant(&data)
        {
            for &channel in channels {
                if self.mode.snap_color && Channel::RECOLOR.contains(&channel) {
                    continue;
                }
                let (Some(was), Some(is)) = (sent.channel(channel), data.channel(channel)) else {
                    continue;
                };
                if channel == Channel::Radii && !(animatable_radii(was) && animatable_radii(is)) {
                    continue;
                }
                if was.map(f32::to_bits) != is.map(f32::to_bits) {
                    let initial = if channel == Channel::Translation {
                        velocity.map(|v| [v.x, v.y, 0.0, 0.0])
                    } else {
                        None
                    };
                    let tag = if wants_settled {
                        let next = self.ids.cookie();
                        cookies.push((channel, next));
                        next
                    } else {
                        0
                    };
                    self.push_animate(Animation {
                        node: *id,
                        channel,
                        target: is,
                        velocity: initial,
                        curve: curve(spring),
                        cookie: tag,
                    });
                    // The canvas holds a channel's target, so the node sent
                    // next keeps it moving.
                    sent.set_channel(channel, is);
                }
            }
        }
        (self.send(slot, data), cookies)
    }

    pub(super) fn push_animate(&mut self, animation: Animation) {
        self.ids
            .cancel_arrival_channel(animation.node, animation.channel);
        self.edits.push(Edit::Animate(animation));
    }

    fn destroy(&mut self, id: NodeId) {
        self.ids.cancel_arrival_node(id);
        self.ids.revision = self.ids.revision.wrapping_add(1);
        self.edits.push(Edit::Destroy(id));
        self.ids.freed.push(id);
    }

    fn send_some(
        &mut self,
        slot: &mut Slot,
        data: Option<NodeData>,
        spring: Option<Spring>,
        ids: &mut Vec<NodeId>,
    ) {
        match data {
            Some(data) => ids.push(self.send_moving(slot, data, spring)),
            None => {
                if let Some((id, _)) = slot.take() {
                    self.destroy(id);
                }
            }
        }
    }

    pub(crate) fn forget<M>(&mut self, node: Node<M>) {
        let tree::Sent {
            group,
            shadow,
            outer_rim,
            glass,
            background,
            inner_rim,
            content,
            code_editor,
            ring_group,
            ring,
            band,
            attention_node,
            cut,
            bar,
            caret,
            ..
        } = node.sent;
        let own = group
            .into_iter()
            .chain(shadow)
            .chain(outer_rim)
            .chain(glass)
            .chain(background)
            .chain(inner_rim)
            .chain(ring_group)
            .chain(ring)
            .chain(band)
            .chain(attention_node)
            .chain(cut)
            .chain(bar.group)
            .chain(bar.fill)
            .chain(caret);
        for (id, _) in own.chain(content) {
            self.destroy(id);
        }
        if let Some(editor) = code_editor {
            for id in editor.into_ids() {
                self.destroy(id);
            }
        }
        let departed = node.departing.into_iter().map(|departing| departing.node);
        for child in node
            .children
            .into_iter()
            .chain(departed)
            .chain(node.dropped)
        {
            self.forget(child);
        }
    }
}

fn animatable_radii(values: [f32; 4]) -> bool {
    values.iter().all(|v| v.is_finite() && *v >= 0.0)
}

#[cfg(test)]
pub(crate) fn drawn<M: 'static>(
    view: impl Into<crate::View<M>>,
    width: f32,
    height: f32,
) -> Node<M> {
    let view = view.into();
    sent(view, width, height).0
}

#[cfg(test)]
pub(crate) fn redraw_in_style<M>(
    node: &mut Node<M>,
    style: &meridian_style::Style,
    typesetter: &mut Typesetter,
    ids: &mut Ids,
) -> Vec<Edit> {
    let mut edits = Vec::new();
    Drawing {
        typesetter,
        fonts: &mut Unnamed,
        pictures: &mut Framed,
        ids,
        edits: &mut edits,
        signals: [style.error.color, style.warning.color, style.success.color],
        foreground: style.dialog.foreground,
        ground: style.dialog.background,
        focus_ring: (style.accent.color, 2.0),
        selection: style.accent.soft,
        link: style.accent.color,
        default_link: style.accent.color,
        transition: None,
        recolor: None,
        parent_fade: None,
        held: false,
        hover_revealed: false,
        afresh: false,
        leaving: Leaving::Allowed,
        mode: DrawMode::default(),
        scale: 1.0,
        now: Instant::now(),
        blinks_until: None,
        surface: None,
    }
    .root(node, None);
    edits
}

#[cfg(test)]
fn draw_styled<M: 'static>(
    view: impl Into<crate::View<M>>,
    style: &meridian_style::Style,
    width: f32,
    height: f32,
) -> (Node<M>, Vec<Edit>) {
    let mut view = view.into();
    view.in_style(style);
    let mut node = Node::new(view);
    let mut typesetter = Typesetter::default();
    let place = crate::tree::Place {
        x: 0.0,
        y: 0.0,
        width,
        height,
    };
    node.allocate(place, &mut typesetter);
    let edits = redraw_in_style(&mut node, style, &mut typesetter, &mut Ids::default());
    (node, edits)
}

#[cfg(test)]
pub(crate) fn drawn_in_style<M: 'static>(
    view: impl Into<crate::View<M>>,
    style: &meridian_style::Style,
    width: f32,
    height: f32,
) -> Node<M> {
    draw_styled(view, style, width, height).0
}

#[cfg(test)]
pub(crate) fn drawn_edits_in_style<M: 'static>(
    view: impl Into<crate::View<M>>,
    style: &meridian_style::Style,
    width: f32,
    height: f32,
) -> Vec<Edit> {
    draw_styled(view, style, width, height).1
}

#[cfg(test)]
pub(crate) fn find_scroll<M>(node: &Node<M>) -> Option<&crate::tree::Scrolled> {
    if let crate::tree::Shown::Scroll(scrolled) = &node.shown {
        return Some(scrolled);
    }
    node.children.iter().find_map(find_scroll)
}

#[cfg(test)]
pub(crate) fn drawn_edits<M: 'static>(
    view: impl Into<crate::View<M>>,
    width: f32,
    height: f32,
) -> Vec<Edit> {
    let view = view.into();
    sent(view, width, height).1
}

#[cfg(any(test, feature = "testing"))]
struct Framed;

#[cfg(any(test, feature = "testing"))]
impl Pictures for Framed {
    fn picture(&mut self, _: &Path, _: (f32, f32), _: bool) -> Option<(ImageId, (u32, u32))> {
        Some((ImageId(5), (400, 200)))
    }

    fn picture_bytes(
        &mut self,
        _: &std::sync::Arc<[u8]>,
        _: (f32, f32),
        _: bool,
    ) -> Option<(ImageId, (u32, u32))> {
        Some((ImageId(5), (400, 200)))
    }
}

#[cfg(any(test, feature = "testing"))]
struct Unnamed;

#[cfg(any(test, feature = "testing"))]
impl Fonts for Unnamed {
    fn font(&mut self, _: &mut Typesetter, _: &FontData, _: &[i16]) -> Option<FontId> {
        Some(FontId(0))
    }
}

#[cfg(any(test, feature = "testing"))]
pub(crate) fn unseen<M>(node: &mut Node<M>, typesetter: &mut Typesetter, ids: &mut Ids) {
    drawn_with(node, typesetter, ids, &mut Vec::new());
}

#[cfg(any(test, feature = "testing"))]
pub(crate) fn drawn_with<M>(
    node: &mut Node<M>,
    typesetter: &mut Typesetter,
    ids: &mut Ids,
    edits: &mut Vec<Edit>,
) {
    drawn_with_mode(node, typesetter, ids, edits, DrawMode::default(), false);
}

#[cfg(any(test, feature = "testing"))]
pub(crate) fn drawn_with_mode<M>(
    node: &mut Node<M>,
    typesetter: &mut Typesetter,
    ids: &mut Ids,
    edits: &mut Vec<Edit>,
    mode: DrawMode,
    cancel_resize: bool,
) {
    drawn_with_gone(
        node,
        &mut Vec::new(),
        typesetter,
        ids,
        edits,
        mode,
        cancel_resize,
    );
}

#[cfg(any(test, feature = "testing"))]
pub(crate) fn drawn_with_gone<M>(
    node: &mut Node<M>,
    gone: &mut Vec<Node<M>>,
    typesetter: &mut Typesetter,
    ids: &mut Ids,
    edits: &mut Vec<Edit>,
    mode: DrawMode,
    cancel_resize: bool,
) {
    let mut drawing = Drawing {
        typesetter,
        fonts: &mut Unnamed,
        pictures: &mut Framed,
        ids,
        edits,
        signals: [[0.0; 4]; 3],
        foreground: [0.0, 0.0, 0.0, 1.0],
        ground: [1.0, 1.0, 1.0, 1.0],
        focus_ring: ([0.0, 0.0, 1.0, 0.5], 2.0),
        selection: [0.0, 0.0, 1.0, 0.3],
        link: [0.0, 0.0, 1.0, 1.0],
        default_link: [0.0, 0.0, 1.0, 1.0],
        transition: None,
        recolor: None,
        parent_fade: None,
        held: false,
        hover_revealed: false,
        afresh: false,
        leaving: Leaving::Allowed,
        mode,
        scale: 1.0,
        now: Instant::now(),
        blinks_until: None,
        surface: None,
    };
    for dropped in gone.drain(..) {
        drawing.forget(dropped);
    }
    if cancel_resize {
        drawing.cancel_layout_transitions(node);
    }
    let _ = drawing.root(node, None);
}

#[cfg(test)]
fn sent<M: 'static>(
    view: impl Into<crate::View<M>>,
    width: f32,
    height: f32,
) -> (Node<M>, Vec<Edit>) {
    let mut view = view.into();
    view.in_style(&meridian_style::Style::new(
        meridian_style::Choices::default(),
    ));
    let mut node = Node::new(view);
    let mut typesetter = Typesetter::default();
    let place = crate::tree::Place {
        x: 0.0,
        y: 0.0,
        width,
        height,
    };
    node.allocate(place, &mut typesetter);
    let mut edits = Vec::new();
    drawn_with(&mut node, &mut typesetter, &mut Ids::default(), &mut edits);
    (node, edits)
}
