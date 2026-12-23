use meridian_canvas::{Channel, NodeId, Point};
use meridian_motion::Spring;

use super::super::{
    Fade, ParentFade,
    look::{posed, unfolds},
};
use crate::{
    tree::{Departing, Node, Place, Scrolled, Shown},
    view::{Axis, Insets, Look},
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

pub(super) struct StackTransitions {
    pub(super) enter: Option<(Spring, Point)>,
    pub(super) leave: Option<(Spring, Point)>,
}

pub(super) fn stack_transitions<M>(node: &mut Node<M>) -> StackTransitions {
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

pub(super) fn entering_fade<M>(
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
pub(super) struct Folds {
    spacing: f32,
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

    pub(super) fn unfolding_from(&self, y: f32) -> Point {
        Point {
            x: 0.0,
            y: self.room(&self.folding, y, true) - self.room(&self.unfolding, y, false),
        }
    }

    pub(super) fn folding_to(&self, y: f32) -> Point {
        Point {
            x: 0.0,
            y: self.room(&self.unfolding, y, false) - self.room(&self.folding, y, false),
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

pub(super) fn fade_zoomed(fade: Option<Fade>, look: &Look, place: Place) -> Option<(Point, Point)> {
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

pub(super) fn child_parent_fade(
    fade: Option<Fade>,
    inherited: Option<ParentFade>,
) -> Option<ParentFade> {
    match fade {
        Some(Fade::In(..)) => Some(ParentFade::PoseIn),
        Some(Fade::Out(..)) => Some(ParentFade::PoseOut),
        Some(Fade::ChildrenIn) => Some(ParentFade::ChildrenIn),
        Some(Fade::PoseIn(..) | Fade::PoseOut(..) | Fade::ChildrenOut(_)) => None,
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
            Fade::Out(fade.spring, cookie, fade.scale, fade.offset)
        }
    } else {
        Fade::Out(departing.spring, cookie, None, Point::default())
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
