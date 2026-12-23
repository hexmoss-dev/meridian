//! Channels of a node animated and faded.

use std::time::Duration;

use meridian_canvas::{Animation, Channel, Curve, NodeData, NodeId, Point, Rect, Rectangle, Sine};
use meridian_motion::Spring;

use super::{
    Drawing, Fade, PULSE_DIMS, PULSE_SECONDS, SLIDE_WAIT, Slot, curve,
    look::{shut, unfolds},
};
use crate::{
    tree::{Node, Shown},
    view::Arrival,
};

const ATTENTION_ALPHA: f32 = 0.28;
const ATTENTION_PERIOD: f32 = 0.75;

impl Drawing<'_> {
    pub(super) fn animate(
        &mut self,
        slot: &mut Slot,
        channel: Channel,
        target: [f32; 4],
        curve: Curve,
        cookie: u32,
    ) -> bool {
        self.animate_from(slot, channel, target, None, curve, cookie)
    }

    pub(super) fn animate_from(
        &mut self,
        slot: &mut Slot,
        channel: Channel,
        target: [f32; 4],
        velocity: Option<[f32; 4]>,
        curve: Curve,
        cookie: u32,
    ) -> bool {
        let Some((id, sent)) = slot.as_mut() else {
            return false;
        };
        if sent.channel(channel) == Some(target) {
            return false;
        }
        self.push_animate(Animation {
            node: *id,
            channel,
            target,
            velocity,
            curve,
            cookie,
        });
        sent.set_channel(channel, target);
        true
    }

    pub(super) fn arrive(
        &mut self,
        slot: &mut Slot,
        group: &NodeData,
        arrival: Arrival,
        grown: (Point, Point),
        spring: Option<Spring>,
        wants_cookies: bool,
    ) -> Vec<(Channel, u32)> {
        if self.mode.snap_layout || !self.mode.pace.effective_speed().is_finite() {
            return Vec::new();
        }
        let reduced = self.mode.pace.reduced;
        if reduced && arrival.opacity.is_none() {
            return Vec::new();
        }
        let (Some(target), Some(scale)) = (
            group.channel(Channel::Translation),
            group.channel(Channel::Scale),
        ) else {
            return Vec::new();
        };
        let turn = group.channel(Channel::Turn).unwrap_or_default();
        let target_opacity = group.channel(Channel::Opacity);
        self.send(slot, arrival_start(group, arrival, grown, reduced));
        let along = curve(spring.unwrap_or(Spring::SWIFT));
        let mut cookies = Vec::new();
        let goals = [
            (Channel::Translation, (!reduced).then_some(target)),
            (Channel::Scale, (!reduced).then_some(scale)),
            (Channel::Turn, (!reduced).then_some(turn)),
            (Channel::Opacity, arrival.opacity.and(target_opacity)),
        ];
        for (channel, goal) in goals {
            let Some(goal) = goal else {
                continue;
            };
            if slot
                .as_ref()
                .is_none_or(|(_, sent)| sent.channel(channel) == Some(goal))
            {
                continue;
            }
            let cookie = if wants_cookies {
                let next = self.ids.cookie();
                cookies.push((channel, next));
                next
            } else {
                0
            };
            self.animate(slot, channel, goal, along, cookie);
        }
        cookies
    }

    pub(super) fn shake(&mut self, slot: &mut Slot, target: [f32; 4]) {
        let Some((id, sent)) = slot.as_mut() else {
            return;
        };
        let swing = [meridian_motion::SWING as f32, 0.0, 0.0, 0.0];
        self.push_animate(Animation {
            node: *id,
            channel: Channel::Translation,
            target,
            velocity: None,
            curve: Curve::Shake { swing },
            cookie: 0,
        });
        sent.set_channel(Channel::Translation, target);
    }

    pub(super) fn go_along(
        &mut self,
        slot: &mut Slot,
        channel: Channel,
        target: [f32; 4],
        curve: Curve,
    ) {
        let Some((id, sent)) = slot.as_mut() else {
            return;
        };
        self.push_animate(Animation {
            node: *id,
            channel,
            target,
            velocity: None,
            curve,
            cookie: 0,
        });
        sent.set_channel(channel, target);
    }

    fn fade(&mut self, slot: &mut Slot, opacity: f32, spring: Spring, cookie: u32) -> bool {
        let target = [opacity, 0.0, 0.0, 0.0];
        self.animate(slot, Channel::Opacity, target, curve(spring), cookie)
    }

    fn animate_pose(
        &mut self,
        slot: &mut Slot,
        translation: [f32; 4],
        scale: [f32; 4],
        spring: Spring,
    ) {
        self.animate(slot, Channel::Scale, scale, curve(spring), 0);
        self.animate(slot, Channel::Translation, translation, curve(spring), 0);
    }

    fn fade_in_group(
        &mut self,
        slot: &mut Slot,
        group: &NodeData,
        drawn: bool,
        spring: Spring,
        zoomed: Option<([f32; 4], [f32; 4])>,
    ) -> bool {
        if !drawn {
            let mut hidden = group.clone();
            hidden.set_channel(Channel::Opacity, [0.0; 4]);
            if let Some((translation, scale)) = zoomed {
                hidden.set_channel(Channel::Translation, translation);
                hidden.set_channel(Channel::Scale, scale);
            }
            self.send(slot, hidden);
        }
        if zoomed.is_some() {
            let translation = group.channel(Channel::Translation).unwrap_or_default();
            let scale = group.channel(Channel::Scale).unwrap_or_default();
            self.animate_pose(slot, translation, scale, spring);
        }
        let opacity = group.channel(Channel::Opacity).unwrap_or_default()[0];
        self.fade(slot, opacity, spring, 0)
    }

    fn unfold_group(
        &mut self,
        slot: &mut Slot,
        group: &NodeData,
        drawn: bool,
        spring: Spring,
        from: [f32; 4],
    ) -> bool {
        let translation = group.channel(Channel::Translation).unwrap_or_default();
        let clip = group.channel(Channel::Bounds);
        if !drawn {
            let mut hidden = group.clone();
            hidden.set_channel(Channel::Opacity, [0.0; 4]);
            hidden.set_channel(Channel::Translation, from);
            if let Some(clip) = clip {
                hidden.set_channel(Channel::Bounds, shut(clip));
            }
            self.send(slot, hidden);
        }
        if let Some(clip) = clip {
            self.animate(slot, Channel::Bounds, clip, curve(spring), 0);
        }
        self.animate(slot, Channel::Translation, translation, curve(spring), 0);
        let opacity = group.channel(Channel::Opacity).unwrap_or_default()[0];
        self.fade(slot, opacity, spring, 0)
    }

    fn fade_out_group(
        &mut self,
        slot: &mut Slot,
        group: &mut NodeData,
        spring: Spring,
        cookie: u32,
        zoomed: Option<([f32; 4], [f32; 4])>,
    ) -> bool {
        group.set_channel(Channel::Opacity, [0.0; 4]);
        if let Some((translation, scale)) = zoomed {
            group.set_channel(Channel::Translation, translation);
            group.set_channel(Channel::Scale, scale);
            self.animate_pose(slot, translation, scale, spring);
        }
        self.fade(slot, 0.0, spring, cookie)
    }

    fn fold_group(
        &mut self,
        slot: &mut Slot,
        group: &mut NodeData,
        spring: Spring,
        cookie: u32,
        to: [f32; 4],
    ) -> bool {
        group.set_channel(Channel::Opacity, [0.0; 4]);
        if let Some(clip) = group.channel(Channel::Bounds) {
            group.set_channel(Channel::Bounds, shut(clip));
            self.animate(slot, Channel::Bounds, shut(clip), curve(spring), 0);
        }
        group.set_channel(Channel::Translation, to);
        self.animate(slot, Channel::Translation, to, curve(spring), 0);
        self.fade(slot, 0.0, spring, cookie)
    }

    pub(super) fn fade_group(
        &mut self,
        slot: &mut Slot,
        group: &mut NodeData,
        drawn: bool,
        fade: Fade,
        zoomed: Option<(Point, Point)>,
    ) -> bool {
        let translation = group.channel(Channel::Translation).unwrap_or_default();
        let scale = group.channel(Channel::Scale).unwrap_or_default();
        let off = |shift: Point| {
            [
                translation[0] + shift.x,
                translation[1] + shift.y,
                translation[2],
                translation[3],
            ]
        };
        let zoomed = if self.mode.pace.reduced {
            None
        } else {
            zoomed.map(|(translation, scale)| {
                (
                    [translation.x, translation.y, 0.0, 0.0],
                    [scale.x, scale.y, 0.0, 0.0],
                )
            })
        };
        match fade {
            Fade::In(spring, _, _) => self.fade_in_group(slot, group, drawn, spring, zoomed),
            Fade::Unfold(spring, shift) => {
                self.unfold_group(slot, group, drawn, spring, off(shift))
            }
            Fade::Out(spring, cookie, _, _) => {
                self.fade_out_group(slot, group, spring, cookie, zoomed)
            }
            Fade::PoseIn(spring, _, _) => {
                if !drawn && let Some((from_translation, from_scale)) = zoomed {
                    let mut hidden = group.clone();
                    hidden.set_channel(Channel::Translation, from_translation);
                    hidden.set_channel(Channel::Scale, from_scale);
                    self.send(slot, hidden);
                }
                if zoomed.is_some() {
                    self.animate_pose(slot, translation, scale, spring);
                }
                false
            }
            Fade::PoseOut(spring, _, _) => {
                if let Some((to_translation, to_scale)) = zoomed {
                    group.set_channel(Channel::Translation, to_translation);
                    group.set_channel(Channel::Scale, to_scale);
                    self.animate_pose(slot, to_translation, to_scale, spring);
                }
                false
            }
            Fade::Fold(spring, cookie, shift) => {
                self.fold_group(slot, group, spring, cookie, off(shift))
            }
            Fade::ChildrenIn | Fade::ChildrenOut(_) => false,
            Fade::Gone(_) => {
                group.set_channel(Channel::Opacity, [0.0; 4]);
                if let Some((to_translation, to_scale)) = zoomed {
                    group.set_channel(Channel::Translation, to_translation);
                    group.set_channel(Channel::Scale, to_scale);
                }
                false
            }
        }
    }

    pub(super) fn enter_transition<M>(
        &mut self,
        node: &mut Node<M>,
        drawn: bool,
    ) -> Option<Spring> {
        let inherited = self.transition;
        let spec = node
            .look
            .transition
            .or_else(|| implicit_resize_transition(node))
            .or_else(|| implicit_panel_transition(node));
        if self.mode.snap_layout
            && (self.mode.snap_resize_transitions || resize_transition_spec(node).is_none())
        {
            node.sent.transition = spec.map(|(_, key)| (key, None));
            node.sent.fold_transition = None;
            return inherited;
        }
        let pace = self.mode.pace.spatial_pace();
        if let Some((spring, key)) = spec {
            let settling = Duration::from_millis(spring.at_speed(pace).settled_millis());
            let active = if settling.is_zero() {
                None
            } else {
                let now = self.now;
                let began = match node.sent.transition {
                    Some((was, began)) if was == key => began,
                    _ => drawn.then_some(now),
                };
                began.filter(|began| now.duration_since(*began) < settling)
            };
            node.sent.transition = Some((key, active));
            if active.is_some() {
                self.transition = Some(spring);
            }
        } else {
            node.sent.transition = None;
        }
        if self.mode.snap_layout {
            node.sent.fold_transition = None;
            return inherited;
        }
        if self.allows_leaving() && self.transition.is_none() && pace.is_finite() {
            let now = self.now;
            let active = if let Some(spring) = starting_fold_spring(node, drawn) {
                Some((spring, now))
            } else {
                node.sent.fold_transition.filter(|&(spring, began)| {
                    let settling = Duration::from_millis(spring.at_speed(pace).settled_millis());
                    now.duration_since(began) < settling
                })
            };
            node.sent.fold_transition = active;
            if let Some((spring, _)) = active {
                self.transition = Some(spring);
            }
        } else {
            node.sent.fold_transition = None;
        }
        inherited
    }

    pub(super) fn go_on<M>(&mut self, node: &mut Node<M>, target: [f32; 4], moved: bool) {
        let slot = &mut node.sent.group;
        if node.sent.leap != node.look.leap {
            match node.look.leap {
                Some(leap) => self.go_along(slot, Channel::Translation, target, leap.curve()),
                None if node.sent.leap.is_some_and(|leap| leap.leaps == 0) => {
                    self.go_along(slot, Channel::Translation, target, curve(Spring::QUICK));
                }
                None => {}
            }
        }
        if node.sent.slide != node.slide || node.slide.is_some() && moved {
            match node.slide {
                Some(slide) => {
                    self.go_along(slot, Channel::Translation, target, slide.curve(SLIDE_WAIT));
                }
                None if !self.mode.snap_layout => {
                    self.go_along(slot, Channel::Translation, target, curve(Spring::QUICK));
                }
                None => {}
            }
        }
    }

    pub(super) fn pulse<M>(&mut self, node: &mut Node<M>, opacity: [f32; 4]) {
        let phase = node.look.pulse_phase;
        let about = node
            .look
            .pulse
            .then_some((opacity, phase.map(f32::to_bits)));
        if node.sent.pulse == about {
            return;
        }
        let was = std::mem::replace(&mut node.sent.pulse, about);
        let along = match about {
            Some((target, Some(_))) => {
                let phase = phase.unwrap_or(0.0);
                // `group_of` placed `target[0]` at the midpoint `base * (1 - PULSE_DIMS / 2)`.
                let base = target[0] / (1.0 - PULSE_DIMS / 2.0);
                let swing = (base * PULSE_DIMS / 2.0)
                    .min(target[0])
                    .min(1.0 - target[0]);
                let zero = Sine {
                    frequency: 0.0,
                    amplitude: 0.0,
                    phase: 0.0,
                };
                Curve::Wave {
                    swing: [swing, 0.0, 0.0, 0.0],
                    sines: [
                        Sine {
                            frequency: std::f32::consts::TAU / PULSE_SECONDS,
                            amplitude: 1.0,
                            phase,
                        },
                        zero,
                        zero,
                    ],
                }
            }
            Some((target, None)) => Curve::Sweep {
                span: [-PULSE_DIMS * target[0], 0.0, 0.0, 0.0],
                travel: PULSE_SECONDS / 2.0,
                wait: 0.0,
            },
            None if was.is_some_and(|(_, p)| p.is_none()) => curve(Spring::QUICK),
            None => return,
        };
        self.go_along(&mut node.sent.group, Channel::Opacity, opacity, along);
    }

    /// Briefly overlays an accent highlight over `node` when its `attention`
    /// counter changes after it is first drawn, tearing it down once settled.
    pub(super) fn attention<M>(
        &mut self,
        node: &mut Node<M>,
        whole: Rect,
        drawn: bool,
        children: &mut Vec<NodeId>,
    ) {
        let triggered =
            drawn && node.look.attention != 0 && node.sent.attention != node.look.attention;
        node.sent.attention = node.look.attention;
        if triggered {
            let [r, g, b, _] = self.default_link;
            let base = NodeData::Rectangle(Rectangle {
                rect: whole,
                radii: node.look.drawn_radii(whole.width, whole.height),
                color: [r, g, b, 0.0],
                bottom: None,
                border: None,
            });
            let id = self.send(&mut node.sent.attention_node, base);
            let cookie = self.ids.cookie();
            node.sent.attention_cookie = Some(cookie);
            self.push_animate(Animation {
                node: id,
                channel: Channel::Color,
                target: [r, g, b, 0.0],
                velocity: None,
                curve: Curve::Leap {
                    height: [0.0, 0.0, 0.0, ATTENTION_ALPHA],
                    period: ATTENTION_PERIOD,
                    leaps: 1,
                },
                cookie,
            });
            children.push(id);
            return;
        }
        if node.sent.attention_cookie.is_some()
            && let Some((id, _)) = node.sent.attention_node
        {
            children.push(id);
        } else if let Some((id, _)) = node.sent.attention_node.take() {
            self.destroy(id);
        }
    }
}

pub(super) fn starting_fold_spring<M>(node: &Node<M>, drawn: bool) -> Option<Spring> {
    drawn.then_some(node.sent.starting_fold).flatten()
}

pub(super) fn mark_starting_folds<M>(node: &mut Node<M>) -> Option<Spring> {
    if (!node.holds.folds && node.departing.is_empty()) || node.sent.subtree_clean {
        node.sent.starting_fold = None;
        return None;
    }
    let own = direct_starting_fold(node);
    let mut from_children = None;
    let mut pinned_fold = None;
    let is_scroll = matches!(node.shown, Shown::Scroll(_));
    let Node {
        shown, children, ..
    } = node;
    for (idx, child) in children.iter_mut().enumerate() {
        let shown_child = shown.shows(child);
        let child_fold = mark_starting_folds(child);
        if is_scroll && idx == 1 {
            pinned_fold = child_fold;
        }
        if !shown_child
            || matches!(&child.shown, Shown::Scroll(scrolled) if scrolled.grows.is_none())
        {
            continue;
        }
        if from_children.is_none() {
            from_children = child_fold;
        }
    }
    let reachable = own.or(from_children);
    node.sent.starting_fold = if is_scroll {
        pinned_fold
    } else if matches!(
        node.shown,
        Shown::Boxed { .. }
            | Shown::Overlay
            | Shown::SidePanel(_)
            | Shown::Centred(_)
            | Shown::Stack { .. }
            | Shown::Grid { .. }
    ) {
        reachable
    } else {
        None
    };
    reachable
}

pub(super) fn implicit_resize_transition<M>(node: &Node<M>) -> Option<(Spring, crate::view::Key)> {
    match &node.shown {
        Shown::LazyGrid(lazy) if lazy.fit.is_some() => Some((
            Spring::QUICK,
            crate::view::Key::of(("lazy-grid-cols", lazy.laid_columns)),
        )),
        Shown::Form(crate::tree::Fitted::Form { rows_key, .. }) => Some((
            Spring::QUICK,
            crate::view::Key::of(("form-rows", *rows_key)),
        )),
        _ => None,
    }
}

fn implicit_panel_transition<M>(node: &Node<M>) -> Option<(Spring, crate::view::Key)> {
    match &node.shown {
        Shown::SidePanel(panel) if panel.fit_content => Some((
            Spring::SWIFT,
            crate::view::Key::of(("sidebar-spring-back", panel.spring_back_gen)),
        )),
        _ => None,
    }
}

fn resize_transition_spec<M>(node: &Node<M>) -> Option<(Spring, crate::view::Key)> {
    match node.look.transition {
        Some(spec) => node.look.transition_on_resize.then_some(spec),
        None => implicit_resize_transition(node),
    }
}

pub(super) fn has_resize_transition<M>(node: &Node<M>) -> bool {
    resize_transition_spec(node).is_some()
}

pub(super) fn active_resize_transition<M>(
    node: &Node<M>,
    now: std::time::Instant,
    pace: f64,
) -> bool {
    if !pace.is_finite() {
        return false;
    }
    let Some((spring, key)) = resize_transition_spec(node) else {
        return false;
    };
    let settling = Duration::from_millis(spring.at_speed(pace).settled_millis());
    if settling.is_zero() {
        return false;
    }
    match node.sent.transition {
        Some((was, Some(began))) if was == key => now.duration_since(began) < settling,
        Some((was, _)) if was != key => node.sent.group.is_some(),
        _ => false,
    }
}

fn direct_starting_fold<M>(node: &Node<M>) -> Option<Spring> {
    if let Some(departing) = node
        .departing
        .iter()
        .find(|d| d.cookie.is_none() && d.node.look.folds)
    {
        return Some(departing.spring);
    }
    node.sent.group.as_ref()?;
    let is_stack = matches!(node.shown, Shown::Stack { .. });
    for child in &node.children {
        if !child.look.folds {
            continue;
        }
        let Some(spring) = child.look.spring else {
            continue;
        };
        if node.shown.shows(child) && unfolds(child) {
            return Some(spring);
        }
        if !is_stack {
            continue;
        }
        let attached = child.sent.group.as_ref().is_some_and(|(id, _)| {
            node.sent.children.contains(id) || node.sent.cut_children.contains(id)
        });
        let stack_enter = node.shown.shows(child) && (!attached || child.leaving.is_some());
        let stack_leave = !node.shown.shows(child) && attached && child.leaving.is_none();
        if stack_enter || stack_leave {
            return Some(spring);
        }
    }
    None
}

fn arrival_start(
    group: &NodeData,
    arrival: Arrival,
    (translation, grown): (Point, Point),
    reduced: bool,
) -> NodeData {
    let mut away = group.clone();
    if !reduced {
        away.set_channel(
            Channel::Translation,
            [
                translation.x + arrival.from.x,
                translation.y + arrival.from.y,
                0.0,
                0.0,
            ],
        );
        away.set_channel(Channel::Scale, [grown.x, grown.y, 0.0, 0.0]);
        away.set_channel(Channel::Turn, [0.0; 4]);
    }
    if let Some(start_opacity) = arrival.opacity {
        away.set_channel(Channel::Opacity, [start_opacity, 0.0, 0.0, 0.0]);
    }
    away
}
