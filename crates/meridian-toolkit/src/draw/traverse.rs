use meridian_canvas::{Channel, Color, Edit, NodeData, NodeId, Point, Rect};
use meridian_motion::Spring;

use super::{
    CHANNELS, Drawing, Fade, ParentFade, SNAP_LAYOUT_CHANNELS, SUNK_CHANNELS, animate,
    look::{
        DrawnFrom, cuts, effective_turn, group_of, posed, steady, touched, transition_settled,
        unfolds,
    },
};
use crate::{
    tree::{Departing, Node, Place, Scrolled, Shown},
    view::{Axis, Insets, Look},
};

fn scroll_content_bounds<M>(scrolled: &Scrolled, scroll_place: Place, child: &Node<M>) -> Insets {
    if scrolled.paged.is_some() {
        return Insets::default();
    }
    match scrolled.axis {
        Axis::Down => Insets {
            top: if scrolled.clip_top || scrolled.pinned_height > 0.0 {
                (child.layout.margin.top - scrolled.base_covered).max(0.0)
            } else {
                child.layout.margin.top.max(0.0)
            },
            bottom: child.layout.margin.bottom.max(0.0),
            left: (child.place.x + scrolled.cross_bleed.0).max(0.0),
            right: (scroll_place.width + scrolled.cross_bleed.1
                - (child.place.x + child.place.width))
                .max(0.0),
        },
        Axis::Across => Insets {
            left: child.layout.margin.left.max(0.0),
            right: child.layout.margin.right.max(0.0),
            top: (child.place.y + scrolled.cross_bleed.0).max(0.0),
            bottom: (scroll_place.height + scrolled.cross_bleed.1
                - (child.place.y + child.place.height))
                .max(0.0),
        },
    }
}

fn child_sticky_top<M>(shown: &Shown<M>, index: usize, inherited: f32) -> f32 {
    match shown {
        Shown::Scroll(scrolled) if index == 0 => {
            if !scrolled.clip_top && scrolled.pinned_height == 0.0 {
                scrolled.covered
            } else {
                0.0
            }
        }
        Shown::Scroll(_) => 0.0,
        _ => inherited,
    }
}

const STACK_SLIDE: f32 = 24.0;

fn stack_slide_offset(axis: Axis, dir: f32) -> Point {
    match axis {
        Axis::Across => Point {
            x: dir * STACK_SLIDE,
            y: 0.0,
        },
        Axis::Down => Point {
            x: 0.0,
            y: dir * STACK_SLIDE,
        },
    }
}

struct StackTransitions {
    enter: Option<(Spring, Point)>,
    leave: Option<(Spring, Point)>,
}

fn stack_transitions<M>(node: &mut Node<M>) -> StackTransitions {
    let Shown::Stack {
        crossfade,
        slide: slide_cfg,
        ..
    } = node.shown
    else {
        return StackTransitions {
            enter: None,
            leave: None,
        };
    };
    if let Some((spring, axis)) = slide_cfg {
        let active_idx = node
            .children
            .iter()
            .position(|child| node.shown.shows(child));
        if let Some(next) = active_idx {
            if let Some(prev) = node.sent.stack_shown
                && prev != next
            {
                node.sent.stack_slide_dir = if next > prev { 1.0 } else { -1.0 };
            } else if node.sent.stack_slide_dir == 0.0 {
                node.sent.stack_slide_dir = 1.0;
            }
            node.sent.stack_shown = Some(next);
        }
        let dir = if node.sent.stack_slide_dir == 0.0 {
            1.0
        } else {
            node.sent.stack_slide_dir
        };
        return StackTransitions {
            enter: Some((spring, stack_slide_offset(axis, dir))),
            leave: Some((spring, stack_slide_offset(axis, -dir))),
        };
    }
    let fade = crossfade.map(|spring| (spring, Point::default()));
    StackTransitions {
        enter: fade,
        leave: fade,
    }
}

fn entering_fade<M>(
    child: &Node<M>,
    drawn: bool,
    attached: bool,
    is_stack: bool,
    stack_in: Option<(Spring, Point)>,
    parent_fade: Option<ParentFade>,
    folds: &Folds,
) -> Option<Fade> {
    let stack_unfolding =
        (drawn && is_stack && child.look.folds && (!attached || child.leaving.is_some()))
            .then_some(child.look.spring)
            .flatten()
            .map(|spring| Fade::Unfold(spring, Point::default()));
    let stack_entering = stack_in
        .filter(|_| drawn && (!attached || child.leaving.is_some()))
        .map(|(spring, offset)| Fade::In(spring, None, offset));
    let unfolding = (drawn && unfolds(child))
        .then_some(child.look.spring)
        .flatten()
        .map(|spring| Fade::Unfold(spring, folds.unfolding_from(child.place.y)));
    let fading = ((drawn || parent_fade == Some(ParentFade::ChildrenIn))
        && child.sent.group.is_none())
    .then_some(child.look.fade)
    .flatten()
    .map(|fade| {
        if fade.children_only {
            Fade::ChildrenIn
        } else {
            Fade::In(fade.spring, fade.scale, fade.offset)
        }
    });
    let nested_pose = match parent_fade {
        Some(ParentFade::PoseIn) => Some(true),
        Some(ParentFade::PoseOut) => Some(false),
        _ => None,
    }
    .and_then(|entering| {
        let fade = child.look.fade.filter(|fade| {
            !fade.children_only && (fade.scale.is_some() || fade.offset != Point::default())
        })?;
        if entering {
            child
                .sent
                .group
                .is_none()
                .then_some(Fade::PoseIn(fade.spring, fade.scale, fade.offset))
        } else {
            Some(Fade::PoseOut(fade.spring, fade.scale, fade.offset))
        }
    });
    stack_unfolding
        .or(stack_entering)
        .or(unfolding)
        .or(fading)
        .or(nested_pose)
}

#[derive(Default)]
struct Folds {
    spacing: f32,
    folding: Vec<(f32, f32)>,
    unfolding: Vec<(f32, f32)>,
}

impl Folds {
    fn of<M>(node: &Node<M>, drawn: bool) -> Self {
        let Shown::Boxed {
            axis: Axis::Down,
            spacing,
            ..
        } = node.shown
        else {
            return Self::default();
        };
        let span = |node: &Node<M>| (node.place.y, node.place.height);
        let folding = (node.departing.iter())
            .filter(|departing| departing.cookie.is_none() && departing.node.look.folds)
            .map(|departing| span(&departing.node))
            .collect();
        let unfolding = (node.children.iter())
            .filter(|child| drawn && unfolds(child))
            .map(span)
            .collect();
        Self {
            spacing,
            folding,
            unfolding,
        }
    }

    fn room(&self, rows: &[(f32, f32)], y: f32, at: bool) -> f32 {
        (rows.iter())
            .filter(|&&(top, _)| if at { top <= y } else { top < y })
            .map(|(_, height)| height + self.spacing)
            .sum()
    }

    fn unfolding_from(&self, y: f32) -> Point {
        Point {
            x: 0.0,
            y: self.room(&self.folding, y, true) - self.room(&self.unfolding, y, false),
        }
    }

    fn folding_to(&self, y: f32) -> Point {
        Point {
            x: 0.0,
            y: self.room(&self.unfolding, y, false) - self.room(&self.folding, y, false),
        }
    }
}

fn update_settled_cookies(
    sent: &mut crate::tree::Sent,
    wants_settled: bool,
    cookies: Vec<(Channel, u32)>,
) {
    if !wants_settled {
        sent.settled_cookies.clear();
        sent.settled_armed = false;
        sent.settled_now = false;
        return;
    }
    for (channel, cookie) in cookies {
        if let Some(existing) = sent
            .settled_cookies
            .iter_mut()
            .find(|(ch, _)| *ch == channel)
        {
            existing.1 = cookie;
        } else {
            sent.settled_cookies.push((channel, cookie));
        }
    }
    if !sent.settled_cookies.is_empty() {
        sent.settled_armed = true;
        sent.settled_now = false;
    } else if !sent.settled_armed {
        sent.settled_armed = true;
        sent.settled_now = true;
    }
}

fn fade_zoomed(fade: Option<Fade>, look: &Look, place: Place) -> Option<(Point, Point)> {
    match fade {
        Some(
            Fade::In(_, zoom, offset)
            | Fade::Out(_, _, zoom, offset)
            | Fade::PoseIn(_, zoom, offset)
            | Fade::PoseOut(_, zoom, offset),
        ) => (zoom.is_some() || offset != Point::default()).then(|| {
            let (mut translation, scale) = posed(look, place, zoom.unwrap_or(1.0));
            translation.x += offset.x;
            translation.y += offset.y;
            (translation, scale)
        }),
        Some(Fade::Gone(zoom)) => zoom.map(|zoom| posed(look, place, zoom)),
        Some(Fade::Unfold(..) | Fade::Fold(..) | Fade::ChildrenIn | Fade::ChildrenOut(_))
        | None => None,
    }
}

fn child_parent_fade(fade: Option<Fade>, inherited: Option<ParentFade>) -> Option<ParentFade> {
    match fade {
        Some(Fade::In(..)) => Some(ParentFade::PoseIn),
        Some(Fade::Out(..)) => Some(ParentFade::PoseOut),
        Some(Fade::ChildrenIn) => Some(ParentFade::ChildrenIn),
        Some(Fade::PoseIn(..) | Fade::PoseOut(..) | Fade::ChildrenOut(_)) => None,
        _ => inherited,
    }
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

    #[expect(
        clippy::too_many_arguments,
        reason = "internal traversal helper passing cut and sticky offset"
    )]
    fn inside<M>(
        &mut self,
        node: &mut Node<M>,
        drawn: bool,
        parent_fade: Option<ParentFade>,
        children_out: Option<&mut Option<u32>>,
        mut cut: Vec<NodeId>,
        sticky_top: f32,
        children: &mut Vec<NodeId>,
    ) {
        let folds = Folds::of(node, drawn);
        let glided = self.scroll(node);
        if cuts(node) {
            let own = cut.len();
            self.children(
                node,
                drawn,
                parent_fade,
                children_out,
                &folds,
                sticky_top,
                &mut cut,
            );
            let is_scroll = matches!(node.shown, Shown::Scroll(_));
            let content_count = usize::from(node.children.first().is_some_and(|c| c.sent.listed));
            let mut pinned_ids = if is_scroll && cut.len() > own + content_count {
                cut.split_off(own + content_count)
            } else {
                Vec::new()
            };
            self.departing(
                node,
                own,
                &folds,
                &mut cut,
                is_scroll.then_some(&mut pinned_ids),
            );
            if !is_scroll && cut.is_empty() {
                if let Some((id, _)) = node.sent.cut.take() {
                    node.sent.cut_children.clear();
                    self.destroy(id);
                }
            } else {
                // What its own group held goes into the cut one: a node is in
                // one group at a time.
                if node.sent.cut.is_none()
                    && !node.sent.children.is_empty()
                    && let Some((group, _)) = node.sent.group
                {
                    self.edits.push(Edit::Children {
                        group,
                        children: Vec::new(),
                    });
                    node.sent.children.clear();
                }
                children.push(self.cut(node, cut));
            }
            children.extend(pinned_ids);
            self.bar(node, glided, children);
        } else {
            if let Some((id, _)) = node.sent.cut.take() {
                node.sent.cut_children.clear();
                self.destroy(id);
            }
            let own = children.len();
            self.children(
                node,
                drawn,
                parent_fade,
                children_out,
                &folds,
                sticky_top,
                children,
            );
            self.departing(node, own, &folds, children, None);
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "internal traversal helper passing fold and sticky offset"
    )]
    fn children<M>(
        &mut self,
        node: &mut Node<M>,
        drawn: bool,
        parent_fade: Option<ParentFade>,
        mut children_out: Option<&mut Option<u32>>,
        folds: &Folds,
        sticky_top: f32,
        ids: &mut Vec<NodeId>,
    ) {
        let transitions = stack_transitions(node);
        // A scroll view's content is cut to its room, which glides as the
        // view does, for what folds or glides in it not to be cut short.
        let cut_spring = node
            .look
            .spring
            .or(self.transition)
            .filter(|_| matches!(node.shown, Shown::Scroll(_)));
        let pass = ChildrenPass {
            drawn,
            is_stack: matches!(node.shown, Shown::Stack { .. }),
            room: node.place.height,
            cut_spring,
            stack_in: transitions.enter,
            stack_out: transitions.leave,
            parent_fade,
            folds,
        };
        let Node {
            shown,
            place,
            children,
            sent,
            ..
        } = node;
        let slowest_fade_child = if children_out
            .as_ref()
            .is_some_and(|pending| pending.is_some())
        {
            children
                .iter()
                .enumerate()
                .filter(|(_, child)| shown.shows(child))
                .filter_map(|(index, child)| max_fade_response(child).map(|resp| (index, resp)))
                .max_by(|(a_idx, a_resp), (b_idx, b_resp)| {
                    a_resp.total_cmp(b_resp).then_with(|| b_idx.cmp(a_idx))
                })
                .map(|(index, _)| index)
        } else {
            None
        };
        for (index, child) in children.iter_mut().enumerate() {
            child.cut_spring = if index == 0 { pass.cut_spring } else { None };
            child.scroll_bounds = match shown {
                Shown::Scroll(scrolled) if index == 0 => {
                    Some(scroll_content_bounds(scrolled, *place, child))
                }
                _ => None,
            };
            let child_sticky = child_sticky_top(shown, index, sticky_top);
            // A sticky view goes down no further than the bottom of what
            // it is in.
            child.stuck = child.look.sticky.then_some(meridian_canvas::Sticky {
                top: sticky_top,
                until: pass.room - child.place.height,
            });
            let attached = child.sent.group.as_ref().is_some_and(|(id, _)| {
                sent.children.contains(id) || sent.cut_children.contains(id)
            });
            child.sent.listed = false;
            if shown.shows(child) {
                let takes_cookie = slowest_fade_child.is_none_or(|slowest| slowest == index);
                self.draw_shown_child(
                    child,
                    attached,
                    &pass,
                    child_sticky,
                    children_out.as_deref_mut(),
                    takes_cookie,
                    ids,
                );
            } else {
                self.draw_hidden_child(child, attached, pass.stack_out, ids);
            }
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "internal traversal helper carrying parent fade and settle-cookie ownership"
    )]
    fn draw_shown_child<M>(
        &mut self,
        child: &mut Node<M>,
        attached: bool,
        pass: &ChildrenPass<'_>,
        sticky_top: f32,
        children_out: Option<&mut Option<u32>>,
        takes_cookie: bool,
        ids: &mut Vec<NodeId>,
    ) {
        if child.sent.group.is_none() && !self.ids.fit() {
            child.sent.budget_skipped = true;
            child.sent.subtree_undrawn_focusable = false;
            return;
        }
        child.sent.budget_skipped = false;
        if let Some(pending) = children_out
            && let Some(cf) = child.look.fade
        {
            let cookie = if takes_cookie {
                pending.unwrap_or(0)
            } else {
                0
            };
            let fade = if cf.children_only {
                Fade::ChildrenOut(cookie)
            } else {
                Fade::Out(cf.spring, cookie, cf.scale, cf.offset)
            };
            child.leaving = None;
            let (id, faded) = self.node_in(child, Some(fade), sticky_top);
            if takes_cookie && faded {
                *pending = None;
            }
            ids.push(id);
            child.sent.listed = true;
            return;
        }
        // Only a stack drawn before crossfades, and only a view
        // drawn before has what folds come into it: what first
        // shows is there at once.
        let fade = if self.mode.snap_layout && self.transition.is_none() {
            None
        } else {
            entering_fade(
                child,
                pass.drawn,
                attached,
                pass.is_stack,
                pass.stack_in,
                pass.parent_fade,
                pass.folds,
            )
        };
        child.leaving = None;
        ids.push(self.node_in(child, fade, sticky_top).0);
        child.sent.listed = true;
    }

    fn draw_hidden_child<M>(
        &mut self,
        child: &mut Node<M>,
        attached: bool,
        stack_out: Option<(Spring, Point)>,
        ids: &mut Vec<NodeId>,
    ) {
        if self.allows_leaving()
            && attached
            && let Some(spring) = child.look.folds.then_some(child.look.spring).flatten()
        {
            self.leave_child(
                child,
                |cookie| Fade::Fold(spring, cookie, Point::default()),
                ids,
            );
        } else if self.allows_leaving()
            && let Some((spring, leave_offset)) = stack_out.filter(|_| attached)
        {
            self.leave_child(
                child,
                |cookie| Fade::Out(spring, cookie, None, leave_offset),
                ids,
            );
        } else {
            child.sent.budget_skipped = false;
            child.leaving = None;
        }
    }

    fn leave_child<M>(
        &mut self,
        child: &mut Node<M>,
        fade: impl FnOnce(u32) -> Fade,
        ids: &mut Vec<NodeId>,
    ) {
        let starting = child.leaving.is_none();
        let cookie = *child.leaving.get_or_insert_with(|| self.ids.cookie());
        let (id, faded) = self.node(child, Some(fade(cookie)));
        if starting && !faded {
            child.leaving = None;
        } else {
            ids.push(id);
            child.sent.listed = true;
        }
    }

    fn departing<M>(
        &mut self,
        node: &mut Node<M>,
        own: usize,
        folds: &Folds,
        ids: &mut Vec<NodeId>,
        mut outside: Option<&mut Vec<NodeId>>,
    ) {
        let mut at = 0;
        while at < node.departing.len() {
            let departing = &mut node.departing[at];
            let goes_outside = outside.is_some() && departing.at > 0;
            if departing.slide_out {
                if departing.cookie.is_none() {
                    let gone = node.departing.remove(at);
                    self.forget(gone.node);
                    continue;
                }
                let (id, _) = self.node(&mut departing.node, None);
                place_departing_id(
                    id,
                    own + departing.at,
                    goes_outside,
                    outside.as_deref_mut(),
                    ids,
                );
                at += 1;
                continue;
            }
            let starting = departing.cookie.is_none();
            if starting {
                departing.shift = folds.folding_to(departing.node.place.y);
            }
            let cookie = *departing.cookie.get_or_insert_with(|| self.ids.cookie());
            let fade = departing_fade(departing, cookie);
            let (id, faded) = self.node(&mut departing.node, Some(fade));
            if starting && !faded {
                let gone = node.departing.remove(at);
                self.forget(gone.node);
                continue;
            }
            place_departing_id(
                id,
                own + departing.at,
                goes_outside,
                outside.as_deref_mut(),
                ids,
            );
            at += 1;
        }
    }
}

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

struct ChildrenPass<'a> {
    drawn: bool,
    is_stack: bool,
    room: f32,
    cut_spring: Option<Spring>,
    stack_in: Option<(Spring, Point)>,
    stack_out: Option<(Spring, Point)>,
    parent_fade: Option<ParentFade>,
    folds: &'a Folds,
}

fn max_fade_response<M>(node: &Node<M>) -> Option<f64> {
    let fade = node.look.fade?;
    if fade.children_only {
        node.children
            .iter()
            .filter(|child| node.shown.shows(child))
            .filter_map(max_fade_response)
            .reduce(f64::max)
    } else {
        let visible = node
            .sent
            .group
            .as_ref()
            .is_some_and(|(_, sent)| sent.channel(Channel::Opacity) != Some([0.0; 4]));
        visible.then_some(fade.spring.response)
    }
}

fn departing_fade<M>(departing: &Departing<M>, cookie: u32) -> Fade {
    if departing.node.look.folds {
        Fade::Fold(departing.spring, cookie, departing.shift)
    } else if let Some(fade) = departing.node.look.fade {
        if fade.children_only {
            Fade::ChildrenOut(cookie)
        } else {
            Fade::Out(fade.spring, cookie, fade.scale, fade.offset)
        }
    } else {
        Fade::Out(departing.spring, cookie, None, Point::default())
    }
}

fn place_departing_id(
    id: NodeId,
    index: usize,
    goes_outside: bool,
    outside: Option<&mut Vec<NodeId>>,
    ids: &mut Vec<NodeId>,
) {
    if let (true, Some(out)) = (goes_outside, outside) {
        out.push(id);
    } else {
        ids.insert(index.min(ids.len()), id);
    }
}
