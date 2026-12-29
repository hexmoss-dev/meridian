//! Channels of a node animated and faded.

mod pose;

pub(super) use self::pose::AwayPose;

use std::{collections::HashSet, time::Duration};

use meridian_canvas::{Animation, Channel, Curve, NodeData, NodeId, Rect, Rectangle, Sine};
use meridian_motion::Spring;

use super::{Drawing, PULSE_DIMS, PULSE_SECONDS, SLIDE_WAIT, Slot, curve, look::unfolds};
use crate::tree::{Node, Shown};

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
        let style = self.mode.pace.effective_style();
        if let Some((spring, key)) = spec {
            let settling =
                Duration::from_millis(spring.for_style(style).at_speed(pace).settled_millis());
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
                    let settling = Duration::from_millis(
                        spring.for_style(style).at_speed(pace).settled_millis(),
                    );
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

pub(super) enum AttachedSet<'a> {
    Small(&'a [NodeId], &'a [NodeId]),
    Large(HashSet<NodeId>),
}

impl<'a> AttachedSet<'a> {
    pub(super) fn of(children: &'a [NodeId], cut_children: &'a [NodeId]) -> Self {
        let total = children.len() + cut_children.len();
        if total <= 16 {
            Self::Small(children, cut_children)
        } else {
            let mut ids = HashSet::with_capacity(total);
            ids.extend(children.iter().copied());
            ids.extend(cut_children.iter().copied());
            Self::Large(ids)
        }
    }

    pub(super) fn contains(&self, id: NodeId) -> bool {
        match self {
            Self::Small(children, cut_children) => {
                children.contains(&id) || cut_children.contains(&id)
            }
            Self::Large(ids) => ids.contains(&id),
        }
    }
}

pub(super) fn implicit_panel_transition<M>(node: &Node<M>) -> Option<(Spring, crate::view::Key)> {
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
    pace: super::Pace,
) -> bool {
    let spatial = pace.spatial_pace();
    if !spatial.is_finite() {
        return false;
    }
    let Some((spring, key)) = resize_transition_spec(node) else {
        return false;
    };
    let settling = Duration::from_millis(
        spring
            .for_style(pace.effective_style())
            .at_speed(spatial)
            .settled_millis(),
    );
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
    let attached_ids =
        is_stack.then(|| AttachedSet::of(&node.sent.children, &node.sent.cut_children));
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
        let Some(attached_ids) = attached_ids.as_ref() else {
            continue;
        };
        let attached = child
            .sent
            .group
            .as_ref()
            .is_some_and(|&(id, _)| attached_ids.contains(id));
        let stack_enter = node.shown.shows(child) && (!attached || child.leaving.is_some());
        let stack_leave = !node.shown.shows(child) && attached && child.leaving.is_none();
        if stack_enter || stack_leave {
            return Some(spring);
        }
    }
    None
}
