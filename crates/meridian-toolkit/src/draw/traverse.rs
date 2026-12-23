mod children;
mod transitions;

use meridian_canvas::{Channel, Color, Edit, NodeData, NodeId, Rect};
use meridian_motion::Spring;

use self::transitions::{child_parent_fade, child_sticky_top, fade_zoomed, update_settled_cookies};
use super::{
    CHANNELS, Drawing, Fade, ParentFade, SNAP_LAYOUT_CHANNELS, SUNK_CHANNELS, animate,
    look::{DrawnFrom, effective_turn, group_of, posed, steady, touched, transition_settled},
};
use crate::tree::Node;

#[derive(Clone, Copy)]
struct InheritedLook {
    foreground: Color,
    link: Color,
    recolor: Option<Spring>,
    held: bool,
    hover_revealed: bool,
}

struct GroupPose {
    group: NodeId,
    faded: bool,
    opacity: [f32; 4],
}

impl Drawing<'_> {
    fn passed_over<M>(
        &mut self,
        node: &mut Node<M>,
        fade: Option<Fade>,
        sticky_top: f32,
    ) -> Option<NodeId> {
        let snaps_spatial = self.mode.pace.snaps_spatial();
        if snaps_spatial && node.sent.lens_flight != crate::lens::LensFlight::Idle {
            return None;
        }
        let from = node
            .sent
            .drawn_from
            .filter(|_| !self.afresh && fade.is_none() && self.parent_fade.is_none())?;
        let (group, _) = node.sent.group.as_ref()?;
        let current = DrawnFrom::of(
            node,
            self.foreground,
            self.link,
            self.recolor,
            self.held,
            self.hover_revealed,
            snaps_spatial,
        );
        if node.sent.subtree_clean
            && self.transition.is_none()
            && from == current
            && transition_settled(node)
        {
            return Some(*group);
        }
        let listed_as_shown = (node.children.iter())
            .all(|child| node.shown.shows(child) == child.sent.listed && child.leaving.is_none());
        let settled = from == current
            && transition_settled(node)
            && self.transition.is_none()
            && animate::starting_fold_spring(node, true).is_none()
            && node.glide.is_none()
            && node.dropped.is_empty()
            && node.departing.is_empty()
            && listed_as_shown;
        if !settled {
            return None;
        }
        let group = *group;
        let saved = self.push_inherited(node, touched(node));
        let mut children_clean = true;
        let mut children_settled = false;
        let shown = &node.shown;
        for (index, child) in node.children.iter_mut().enumerate() {
            if child.sent.listed {
                let child_sticky = child_sticky_top(shown, index, sticky_top);
                self.node_in(child, None, child_sticky);
                children_clean &= child.sent.subtree_clean;
            }
            children_settled |= child.sent.subtree_settled_now;
        }
        self.pop_inherited(saved);
        node.sent.subtree_clean = steady(node) && children_clean;
        node.sent.subtree_settled_now = node.sent.settled_now || children_settled;
        node.sent.subtree_undrawn_focusable = node.compute_undrawn_focusable();
        node.sent.starting_fold = None;
        Some(group)
    }

    pub(crate) fn node<M>(&mut self, node: &mut Node<M>, fade: Option<Fade>) -> (NodeId, bool) {
        self.node_in(node, fade, 0.0)
    }

    fn node_in<M>(
        &mut self,
        node: &mut Node<M>,
        fade: Option<Fade>,
        sticky_top: f32,
    ) -> (NodeId, bool) {
        if let Some(group) = self.passed_over(node, fade, sticky_top) {
            return (group, false);
        }
        let inherited = InheritedLook {
            foreground: self.foreground,
            link: self.link,
            recolor: self.recolor,
            held: self.held,
            hover_revealed: self.hover_revealed,
        };
        let drawn = self.in_full(node, fade, sticky_top);
        self.record_node_steadiness(node, fade, inherited);
        drawn
    }

    fn record_node_steadiness<M>(
        &self,
        node: &mut Node<M>,
        fade: Option<Fade>,
        inherited: InheritedLook,
    ) {
        let steady_own = fade.is_none()
            && self.parent_fade.is_none()
            && steady(node)
            && node.departing.is_empty();
        node.sent.drawn_from = steady_own.then(|| {
            DrawnFrom::of(
                node,
                inherited.foreground,
                inherited.link,
                inherited.recolor,
                inherited.held,
                inherited.hover_revealed,
                self.mode.pace.snaps_spatial(),
            )
        });
        node.sent.subtree_clean = steady_own
            && self.transition.is_none()
            && transition_settled(node)
            && node.glide.is_none()
            && node.dropped.is_empty()
            && node.children.iter().all(|child| {
                child.leaving.is_none() && (!child.sent.listed || child.sent.subtree_clean)
            });
        node.sent.subtree_settled_now = node.sent.settled_now
            || node
                .children
                .iter()
                .any(|child| child.sent.subtree_settled_now);
        node.sent.subtree_undrawn_focusable = node.compute_undrawn_focusable();
        node.sent.starting_fold = None;
    }

    fn in_full<M>(
        &mut self,
        node: &mut Node<M>,
        fade: Option<Fade>,
        sticky_top: f32,
    ) -> (NodeId, bool) {
        for dropped in std::mem::take(&mut node.dropped) {
            self.forget(dropped);
        }
        let inherited_parent_fade = self.parent_fade;
        let touch = touched(node);
        let saved = self.push_inherited(node, touch);
        let drawn = node.sent.group.is_some();
        let inherited_transition = self.enter_transition(node, drawn);
        let spring = node
            .look
            .spring
            .filter(|_| !(node.look.held_instant && self.held))
            .or(self.transition);
        let whole = Rect {
            x: 0.0,
            y: 0.0,
            width: node.place.width,
            height: node.place.height,
        };
        let hover_shown = !node.look.reveal_on_hover
            || saved.hover_revealed
            || touch.hovered
            || touch.pressed
            || touch.focused;
        // Disarm or cancel lens flight before computing the group's scale and
        // translation so pose_node_group and the debug afresh check agree.
        if node.sent.lens_flight != crate::lens::LensFlight::Idle
            && (self.mode.pace.snaps_spatial()
                || (node.sent.lens_flight == crate::lens::LensFlight::Armed
                    && (node.touched.held
                        || node.touched.lens_drag_x.is_some()
                        || node.look.held_lens.is_none())))
        {
            node.sent.lens_flight = crate::lens::LensFlight::Idle;
        }
        let pose = self.pose_node_group(node, whole, fade, drawn, hover_shown, spring);
        let (children, children_faded) = self.emit_node_children(
            node,
            whole,
            fade,
            drawn,
            pose.opacity,
            inherited_parent_fade,
            sticky_top,
        );
        if node.sent.children != children {
            self.edits.push(Edit::Children {
                group: pose.group,
                children: children.clone(),
            });
            node.sent.children = children;
        }
        self.pop_inherited(saved);
        self.parent_fade = inherited_parent_fade;
        self.transition = inherited_transition;
        (pose.group, pose.faded || children_faded)
    }

    fn pose_node_group<M>(
        &mut self,
        node: &mut Node<M>,
        whole: Rect,
        fade: Option<Fade>,
        drawn: bool,
        hover_shown: bool,
        spring: Option<Spring>,
    ) -> GroupPose {
        let turn = effective_turn(node);
        let keep_pivot = turn != 0.0 || node.sent.turned;
        let mut group = group_of(
            node,
            whole,
            keep_pivot,
            hover_shown,
            self.mode.pace.snaps_spatial(),
        );
        if turn != 0.0 {
            node.sent.turned = true;
        }
        let zoomed = fade_zoomed(fade, &node.look, node.place);
        let faded = fade.is_some_and(|fade| {
            self.fade_group(&mut node.sent.group, &mut group, drawn, fade, zoomed)
        });
        let arrival_cookies = self.apply_group_motion(node, &group, drawn, spring);
        let translation = group.channel(Channel::Translation).unwrap_or_default();
        let opacity = group.channel(Channel::Opacity).unwrap_or_default();
        let moved = node
            .sent
            .group
            .as_ref()
            .and_then(|(_, sent)| sent.channel(Channel::Translation))
            != Some(translation);
        let group = self.send_group_pose(node, group, spring, drawn, hover_shown, arrival_cookies);
        self.go_on(node, translation, moved);
        self.pulse(node, opacity);
        node.sent.leap = node.look.leap;
        node.sent.slide = node.slide;
        GroupPose {
            group,
            faded,
            opacity,
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "internal node child emission passing layout and sticky state"
    )]
    fn emit_node_children<M>(
        &mut self,
        node: &mut Node<M>,
        whole: Rect,
        fade: Option<Fade>,
        drawn: bool,
        opacity: [f32; 4],
        inherited_parent_fade: Option<ParentFade>,
        sticky_top: f32,
    ) -> (Vec<NodeId>, bool) {
        let mut children = Vec::new();
        let cut = self.own_cut(node, drawn, &mut children);
        self.fade_loaded_picture(node, drawn, opacity);
        self.parent_fade = child_parent_fade(fade, inherited_parent_fade);
        let mut children_out = match fade {
            Some(Fade::ChildrenOut(cookie)) => Some(Some(cookie)),
            _ => None,
        };
        self.inside(
            node,
            drawn,
            self.parent_fade,
            children_out.as_mut(),
            cut,
            sticky_top,
            &mut children,
        );
        self.focus_ring(node, whole, drawn, &mut children);
        self.attention(node, whole, drawn, &mut children);
        let band = self.band(node);
        self.send_some(&mut node.sent.band, band, None, &mut children);
        (children, children_out == Some(None))
    }

    fn apply_group_motion<M>(
        &mut self,
        node: &mut Node<M>,
        group: &NodeData,
        drawn: bool,
        spring: Option<Spring>,
    ) -> Vec<(Channel, u32)> {
        if let Some((curve, velocity, cookie)) = node.glide.take()
            && let Some(target) = group.channel(Channel::Translation)
        {
            let slot = &mut node.sent.group;
            self.animate_from(slot, Channel::Translation, target, velocity, curve, cookie);
        }
        if drawn
            && node.look.refusals != 0
            && node.sent.refusals != node.look.refusals
            && let Some(target) = group.channel(Channel::Translation)
        {
            self.shake(&mut node.sent.group, target);
        }
        node.sent.refusals = node.look.refusals;
        if let Some(arrival) = node.look.arrival
            && node.sent.arrival.replace(arrival.key) != Some(arrival.key)
        {
            let grown = posed(&node.look, node.place, arrival.scale);
            let wants_settled = node.handlers.get().is_some_and(|h| h.settled.is_some());
            let cookies = self.arrive(
                &mut node.sent.group,
                group,
                arrival,
                grown,
                spring,
                wants_settled || self.mode.track_arrivals,
            );
            if self.mode.track_arrivals
                && let Some((id, _)) = node.sent.group
            {
                for &(channel, cookie) in &cookies {
                    self.ids.record_arrival(id, channel, cookie);
                }
            }
            return if wants_settled { cookies } else { Vec::new() };
        }
        Vec::new()
    }

    fn send_group_pose<M>(
        &mut self,
        node: &mut Node<M>,
        group: NodeData,
        spring: Option<Spring>,
        drawn: bool,
        hover_shown: bool,
        mut arrival_cookies: Vec<(Channel, u32)>,
    ) -> NodeId {
        // Only sinking and held-scale changes glide, not moving elsewhere.
        let sunk = node.look.sinks && node.touched.pressed;
        let held = node.look.held_scale.is_some() && node.touched.held;
        let insensitive = node.handlers.insensitive();
        let sinking =
            spring.is_none() && drawn && (node.sent.sunk != sunk || node.sent.held != held);
        let toggling_enabled = spring.is_none() && drawn && node.sent.insensitive != insensitive;
        let toggling_hover_reveal =
            spring.is_none() && drawn && node.sent.hover_revealed != hover_shown;
        let ending_phased_pulse = spring.is_none()
            && drawn
            && node.sent.pulse.is_some_and(|(_, phase)| phase.is_some())
            && !node.look.pulse;
        node.sent.sunk = sunk;
        node.sent.held = held;
        node.sent.insensitive = insensitive;
        node.sent.hover_revealed = hover_shown;
        let opacity_glide = ending_phased_pulse || toggling_enabled || toggling_hover_reveal;
        if sinking && opacity_glide {
            let channels: &[Channel] = if self.mode.snap_layout {
                &[Channel::Scale, Channel::Opacity]
            } else {
                &[Channel::Translation, Channel::Scale, Channel::Opacity]
            };
            self.send_gliding(&mut node.sent.group, group, Some(Spring::QUICK), channels)
        } else if sinking {
            let channels: &[Channel] = if self.mode.snap_layout {
                &[Channel::Scale]
            } else {
                &SUNK_CHANNELS
            };
            self.send_gliding(&mut node.sent.group, group, Some(Spring::QUICK), channels)
        } else if opacity_glide {
            self.send_gliding(
                &mut node.sent.group,
                group,
                Some(Spring::QUICK),
                &[Channel::Opacity],
            )
        } else if let (None, Some(cut)) = (spring, node.cut_spring)
            && !self.mode.snap_layout
        {
            self.send_gliding(&mut node.sent.group, group, Some(cut), &[Channel::Bounds])
        } else {
            let velocity = node.look.offset_velocity;
            let wants_settled = node.handlers.get().is_some_and(|h| h.settled.is_some());
            let channels: &[Channel] = if self.mode.snap_layout && self.transition.is_none() {
                &SNAP_LAYOUT_CHANNELS
            } else {
                &CHANNELS
            };
            let (id, cookies) = self.send_gliding_with(
                &mut node.sent.group,
                group,
                spring,
                channels,
                velocity,
                wants_settled,
            );
            arrival_cookies.extend(cookies);
            update_settled_cookies(&mut node.sent, wants_settled, arrival_cookies);
            id
        }
    }
}
