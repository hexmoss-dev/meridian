use meridian_canvas::{Channel, NodeId, Point};
use meridian_motion::{MotionStyle, Spring};

use super::{
    super::{
        Fade, Pace, ParentFade,
        animate::AwayPose,
        look::{posed, unfolds},
    },
    children::ChildrenPass,
};
use crate::{
    tree::{Departing, Node, Place, Scrolled, Shown},
    view::{Axis, FadePose, FadeTransition, Insets, Look},
};

pub(super) fn scroll_content_bounds<M>(
    scrolled: &Scrolled,
    scroll_place: Place,
    child: &Node<M>,
) -> Insets {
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

pub(super) fn child_sticky_top<M>(shown: &Shown<M>, index: usize, inherited: f32) -> f32 {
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

fn stack_slide_offset(axis: Axis, delta: f32, cross: f32) -> Point {
    match axis {
        Axis::Across => Point { x: delta, y: cross },
        Axis::Down => Point { x: cross, y: delta },
    }
}

pub(super) struct StackTransitions {
    pub(super) enter: Option<(Spring, FadePose)>,
    pub(super) leave: Option<(Spring, FadePose)>,
}

fn stack_slide_poses(axis: Axis, dir: f32, pace: Pace) -> (FadePose, FadePose) {
    if pace.snaps_spatial() {
        return (FadePose::default(), FadePose::default());
    }
    match pace.effective_style() {
        MotionStyle::DepthPeel => (
            FadePose {
                offset: stack_slide_offset(axis, dir * STACK_SLIDE, 0.0),
                ..FadePose::default()
            },
            FadePose {
                offset: stack_slide_offset(axis, -dir * STACK_SLIDE, 0.0),
                scale: Some(0.96),
                ..FadePose::default()
            },
        ),
        MotionStyle::MagneticFan => (
            FadePose {
                offset: stack_slide_offset(axis, dir * STACK_SLIDE, -6.0),
                turn: dir * 1.2,
                ..FadePose::default()
            },
            FadePose {
                offset: stack_slide_offset(axis, -dir * STACK_SLIDE, 0.0),
                ..FadePose::default()
            },
        ),
        MotionStyle::StackLift => (
            FadePose {
                offset: stack_slide_offset(axis, dir * STACK_SLIDE, 0.0),
                lift: 8.0,
                ..FadePose::default()
            },
            FadePose {
                offset: stack_slide_offset(axis, -dir * 16.0, 0.0),
                ..FadePose::default()
            },
        ),
    }
}

pub(super) fn stack_transitions<M>(node: &mut Node<M>, pace: Pace) -> StackTransitions {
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
        let (enter_pose, leave_pose) = stack_slide_poses(axis, dir, pace);
        return StackTransitions {
            enter: Some((spring, enter_pose)),
            leave: Some((spring, leave_pose)),
        };
    }
    let fade = crossfade.map(|spring| (spring, FadePose::default()));
    StackTransitions {
        enter: fade,
        leave: fade,
    }
}

pub(super) fn entering_fade<M>(
    child: &Node<M>,
    attached: bool,
    pass: &ChildrenPass<'_>,
) -> Option<Fade> {
    let stack_unfolding =
        (pass.drawn && pass.is_stack && child.look.folds && (!attached || child.leaving.is_some()))
            .then_some(child.look.spring)
            .flatten()
            .map(|spring| Fade::Unfold(spring, Point::default()));
    let stack_entering = pass
        .stack_in
        .filter(|_| pass.drawn && (!attached || child.leaving.is_some()))
        .map(|(spring, pose)| Fade::In(spring, pose));
    let unfolding = (pass.drawn && unfolds(child))
        .then_some(child.look.spring)
        .flatten()
        .map(|spring| Fade::Unfold(spring, pass.folds.unfolding_from(child.place.y)));
    let fading = child
        .look
        .fade
        .filter(|fade| {
            let entering = child.sent.group.is_none()
                || (child.look.fade_reversible
                    && !fade.children_only
                    && child.sent.pose_hidden
                    && pass.parent_fade.is_none());
            entering
                && (pass.drawn
                    || pass.parent_fade == Some(ParentFade::ChildrenIn)
                    || (child.look.fade_across_remount
                        && !child.sent.skip_remount_fade_in
                        && pass.root_drawn
                        && pass.parent_fade.is_none()))
        })
        .map(|fade| {
            if fade.children_only {
                Fade::ChildrenIn
            } else {
                Fade::In(fade.spring, fade.pose())
            }
        });
    let nested_pose = pass.parent_fade.and_then(|parent_fade| {
        let fade = child
            .look
            .fade
            .filter(|fade| !fade.children_only && fade.pose().is_active())?;
        match parent_fade {
            ParentFade::PoseIn => (child.sent.group.is_none() || child.sent.pose_hidden)
                .then_some(Fade::PoseIn(fade.spring, fade.pose())),
            ParentFade::PoseOut => Some(Fade::PoseOut(fade.spring, fade.pose())),
            ParentFade::PoseGone => Some(Fade::PoseGone(fade.pose())),
            ParentFade::ChildrenIn => None,
        }
    });
    stack_unfolding
        .or(stack_entering)
        .or(unfolding)
        .or(fading)
        .or(nested_pose)
}

#[derive(Default)]
pub(super) struct Folds {
    folding: Vec<(f32, f32)>,
    unfolding: Vec<(f32, f32)>,
}

impl Folds {
    pub(super) fn of<M>(node: &Node<M>, drawn: bool) -> Self {
        let Shown::Boxed {
            axis: Axis::Down,
            spacing,
            ..
        } = node.shown
        else {
            return Self::default();
        };
        let span = |node: &Node<M>| (node.place.y, node.place.height);
        let folding = Self::prefix_sums(
            node.departing
                .iter()
                .filter(|departing| departing.cookie.is_none() && departing.node.look.folds)
                .map(|departing| span(&departing.node)),
            spacing,
        );
        let unfolding = Self::prefix_sums(
            node.children
                .iter()
                .filter(|child| drawn && unfolds(child))
                .map(span),
            spacing,
        );
        Self { folding, unfolding }
    }

    fn prefix_sums(rows: impl Iterator<Item = (f32, f32)>, spacing: f32) -> Vec<(f32, f32)> {
        let mut entries: Vec<(f32, f32)> = rows.collect();
        entries.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut total = 0.0;
        for (_, height) in &mut entries {
            total += *height + spacing;
            *height = total;
        }
        entries
    }

    fn room(rows: &[(f32, f32)], y: f32, at: bool) -> f32 {
        let idx = rows.partition_point(|&(top, _)| if at { top <= y } else { top < y });
        idx.checked_sub(1).map_or(0.0, |last| rows[last].1)
    }

    pub(super) fn unfolding_from(&self, y: f32) -> Point {
        Point {
            x: 0.0,
            y: Self::room(&self.folding, y, true) - Self::room(&self.unfolding, y, false),
        }
    }

    pub(super) fn folding_to(&self, y: f32) -> Point {
        Point {
            x: 0.0,
            y: Self::room(&self.unfolding, y, false) - Self::room(&self.folding, y, false),
        }
    }
}

pub(super) fn update_settled_cookies(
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

pub(super) fn resolve_root_fade(fade: Option<Fade>, own: Option<FadeTransition>) -> Option<Fade> {
    let own = own.filter(|own| !own.children_only && own.pose().is_active());
    match (fade, own) {
        (Some(Fade::In(_, pose)), Some(own)) if !pose.is_active() => {
            Some(Fade::In(own.spring, own.pose()))
        }
        (Some(Fade::Out(_, cookie, pose)), Some(own)) if !pose.is_active() => {
            Some(Fade::Out(own.spring, cookie, own.pose()))
        }
        (Some(Fade::Gone(pose)), Some(own)) if !pose.is_active() => Some(Fade::Gone(own.pose())),
        _ => fade,
    }
}

pub(super) fn fade_away_pose(
    fade: Option<Fade>,
    look: &Look,
    place: Place,
    resting_turn: f32,
) -> Option<AwayPose> {
    let pose = match fade {
        Some(
            Fade::In(_, pose)
            | Fade::Out(_, _, pose)
            | Fade::PoseIn(_, pose)
            | Fade::PoseOut(_, pose)
            | Fade::PoseGone(pose)
            | Fade::Gone(pose),
        ) => pose,
        Some(Fade::Unfold(..) | Fade::Fold(..) | Fade::ChildrenIn | Fade::ChildrenOut(_))
        | None => return None,
    };
    pose.is_active().then(|| {
        let (mut translation, scale) = posed(look, place, pose.scale.unwrap_or(1.0));
        translation.x += pose.offset.x;
        translation.y += pose.offset.y;
        AwayPose {
            translation: [translation.x, translation.y, 0.0, 0.0],
            scale: [scale.x, scale.y, 0.0, 0.0],
            turn: (pose.turn != 0.0).then_some([resting_turn + pose.turn, 0.0, 0.0, 0.0]),
            lift: pose.lift,
        }
    })
}

pub(super) fn child_parent_fade(
    fade: Option<Fade>,
    inherited: Option<ParentFade>,
) -> Option<ParentFade> {
    match fade {
        Some(Fade::In(..)) => Some(ParentFade::PoseIn),
        Some(Fade::Out(..)) => Some(ParentFade::PoseOut),
        Some(Fade::Gone(..)) => Some(ParentFade::PoseGone),
        Some(Fade::ChildrenIn) => Some(ParentFade::ChildrenIn),
        Some(Fade::PoseIn(..) | Fade::PoseOut(..) | Fade::PoseGone(..) | Fade::ChildrenOut(_)) => {
            None
        }
        _ => inherited,
    }
}

pub(super) fn max_fade_response<M>(node: &Node<M>) -> Option<f64> {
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

pub(super) fn departing_fade<M>(departing: &Departing<M>, cookie: u32) -> Fade {
    if departing.node.look.folds {
        Fade::Fold(departing.spring, cookie, departing.shift)
    } else if let Some(fade) = departing.node.look.fade {
        if fade.children_only {
            Fade::ChildrenOut(cookie)
        } else {
            Fade::Out(fade.spring, cookie, fade.pose())
        }
    } else {
        Fade::Out(departing.spring, cookie, FadePose::default())
    }
}

pub(super) fn place_departing_id(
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
