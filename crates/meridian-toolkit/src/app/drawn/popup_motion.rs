use meridian_canvas::{Animation, Channel, Curve, Edit, NodeId, Point};
use meridian_motion::{MotionStyle, Spring};

use super::popup::shadow_room;
use crate::{
    draw::Fade,
    surface::{Bounds, Room},
    tree::Node,
    view::{FadePose, Side},
};

#[derive(Debug, Clone, Copy)]
pub(in crate::app) struct ChildClosePose {
    pub(in crate::app) node: NodeId,
    pub(in crate::app) pose: FadePose,
    pub(in crate::app) origin: Point,
    pub(in crate::app) size: (f32, f32),
}

#[derive(Debug, Clone, Copy)]
pub(in crate::app) struct PopupMotion {
    pub(in crate::app) close_pose: FadePose,
    pub(in crate::app) close_spring: Spring,
    pub(in crate::app) child_close: Option<ChildClosePose>,
    pub(in crate::app) root_origin: Point,
    pub(in crate::app) root_size: (f32, f32),
    pub(in crate::app) reduced: bool,
}

impl Default for PopupMotion {
    fn default() -> Self {
        Self {
            close_pose: FadePose::default(),
            close_spring: Spring::QUICK,
            child_close: None,
            root_origin: Point::default(),
            root_size: (0.0, 0.0),
            reduced: false,
        }
    }
}

fn axis_side(
    (p0, p_len): (i32, i32),
    (a0, a_len): (i32, i32),
    (before, after, requested): (Side, Side, Side),
) -> Side {
    if p0 + p_len <= a0 {
        return before;
    }
    if p0 >= a0 + a_len {
        return after;
    }
    let p_mid = p0 as f32 + p_len as f32 * 0.5;
    let a_mid = a0 as f32 + a_len as f32 * 0.5;
    if (p_mid - a_mid).abs() <= 1.0 {
        requested
    } else if p_mid < a_mid {
        before
    } else {
        after
    }
}

pub(super) fn effective_side(requested: Side, anchor: Bounds, placed: Option<Bounds>) -> Side {
    let Some((px, py, pw, ph)) = placed else {
        return requested;
    };
    let (ax, ay, aw, ah) = anchor;
    match requested {
        Side::Bottom | Side::Top => {
            axis_side((py, ph), (ay, ah), (Side::Top, Side::Bottom, requested))
        }
        Side::Left | Side::Right => {
            axis_side((px, pw), (ax, aw), (Side::Left, Side::Right, requested))
        }
    }
}

pub(super) fn popover_fade_pose(side: Side, style: MotionStyle, reduced: bool) -> FadePose {
    if reduced {
        return FadePose::default();
    }
    let (ax, ay) = match side {
        Side::Bottom => (0.0, -1.0),
        Side::Top => (0.0, 1.0),
        Side::Right => (-1.0, 0.0),
        Side::Left => (1.0, 0.0),
    };
    match style {
        MotionStyle::DepthPeel => FadePose {
            scale: Some(0.94),
            offset: Point::default(),
            turn: 0.0,
            lift: 0.0,
        },
        MotionStyle::MagneticFan => FadePose {
            scale: Some(0.90),
            offset: Point {
                x: ax * 8.0,
                y: ay * 8.0,
            },
            turn: 1.5,
            lift: 0.0,
        },
        MotionStyle::StackLift => FadePose {
            scale: None,
            offset: Point {
                x: ax * 10.0,
                y: ay * 10.0,
            },
            turn: 0.0,
            lift: 4.0,
        },
    }
}

pub(super) fn popup_fade_for<M>(
    root: &Node<M>,
    side: Side,
    style: MotionStyle,
    reduced: bool,
) -> (Option<Fade>, FadePose) {
    if let Some(own) = root.look.fade.filter(|fade| !fade.children_only) {
        let pose = if reduced {
            FadePose::default()
        } else {
            own.pose()
        };
        return (Some(Fade::In(own.spring, pose)), pose);
    }
    if !root_paints_surface(root) {
        if let Some((spring, _)) = descendant_fade_spec(root, 4) {
            return (
                Some(Fade::In(spring, FadePose::default())),
                FadePose::default(),
            );
        }
        if descendant_arrival_pose(root, 4).is_some() {
            return (None, FadePose::default());
        }
    }
    let pose = popover_fade_pose(side, style, reduced);
    (Some(Fade::In(Spring::QUICK, pose)), pose)
}

pub(super) fn popup_room<M>(
    root: &Node<M>,
    root_pose: FadePose,
    size: (u32, u32),
    style: MotionStyle,
    reduced: bool,
) -> Room {
    let base = shadow_room(root);
    if reduced {
        return base;
    }
    let pose = if root_pose.is_active() {
        root_pose
    } else if let Some((_, pose)) = descendant_fade_spec(root, 4) {
        pose
    } else if let Some(pose) = descendant_arrival_pose(root, 4) {
        pose
    } else {
        return base;
    };
    let pad = motion_room_pad(pose, size, style);
    let fringe = shadow_fringe_pad(root);
    Room {
        top: base.top.saturating_add(pad.top).saturating_add(fringe),
        right: base.right.saturating_add(pad.right).saturating_add(fringe),
        bottom: base
            .bottom
            .saturating_add(pad.bottom)
            .saturating_add(fringe),
        left: base.left.saturating_add(pad.left).saturating_add(fringe),
    }
}

pub(super) fn find_drawn_descendant_fade<M>(
    node: &Node<M>,
    depth: usize,
) -> Option<ChildClosePose> {
    if depth == 0 {
        return None;
    }
    for child in &node.children {
        if let Some(fade) = child.look.fade
            && !fade.children_only
            && fade.pose().is_active()
            && let Some((id, _)) = child.sent.group
        {
            return Some(ChildClosePose {
                node: id,
                pose: fade.pose(),
                origin: Point {
                    x: child.place.x + child.look.offset.x,
                    y: child.place.y + child.look.offset.y,
                },
                size: (child.place.width, child.place.height),
            });
        }
        if let Some(found) = find_drawn_descendant_fade(child, depth - 1) {
            return Some(found);
        }
    }
    None
}

pub(super) fn retire_popup_edits(root: NodeId, motion: PopupMotion, cookie: u32) -> Vec<Edit> {
    let response = motion.close_spring.response as f32;
    let spring = Curve::Spring { response };
    let mut edits = Vec::with_capacity(4);
    if !motion.reduced {
        if motion.close_pose.is_active() {
            push_pose_edits(
                &mut edits,
                root,
                motion.close_pose,
                motion.root_origin,
                motion.root_size,
                spring,
            );
        } else if let Some(child) = motion.child_close {
            push_pose_edits(
                &mut edits,
                child.node,
                child.pose,
                child.origin,
                child.size,
                spring,
            );
        }
    }
    edits.push(Edit::Animate(Animation {
        node: root,
        channel: Channel::Opacity,
        target: [0.0; 4],
        velocity: None,
        curve: spring,
        cookie,
    }));
    edits
}

fn push_pose_edits(
    edits: &mut Vec<Edit>,
    node: NodeId,
    pose: FadePose,
    origin: Point,
    (w, h): (f32, f32),
    spring: Curve,
) {
    let s = pose.scale.unwrap_or(1.0);
    if pose.scale.is_some() {
        edits.push(Edit::Animate(Animation {
            node,
            channel: Channel::Scale,
            target: [s, s, 0.0, 0.0],
            velocity: None,
            curve: spring,
            cookie: 0,
        }));
    }
    if pose.scale.is_some() || pose.offset != Point::default() {
        let tx = origin.x + pose.offset.x + (1.0 - s) * w / 2.0;
        let ty = origin.y + pose.offset.y + (1.0 - s) * h / 2.0;
        edits.push(Edit::Animate(Animation {
            node,
            channel: Channel::Translation,
            target: [tx, ty, 0.0, 0.0],
            velocity: None,
            curve: spring,
            cookie: 0,
        }));
    }
    if pose.turn != 0.0 {
        edits.push(Edit::Animate(Animation {
            node,
            channel: Channel::Turn,
            target: [pose.turn, 0.0, 0.0, 0.0],
            velocity: None,
            curve: spring,
            cookie: 0,
        }));
    }
}

fn motion_room_pad(pose: FadePose, size: (u32, u32), style: MotionStyle) -> Room {
    let cushion = if style == MotionStyle::MagneticFan {
        6.0
    } else {
        0.0
    };
    let mut left = (-pose.offset.x).max(0.0);
    let mut right = pose.offset.x.max(0.0);
    let mut top = (-pose.offset.y).max(0.0);
    let mut bottom = pose.offset.y.max(0.0);
    if pose.offset.x != 0.0 {
        left += cushion;
        right += cushion;
    }
    if pose.offset.y != 0.0 {
        top += cushion;
        bottom += cushion;
    }
    if pose.turn != 0.0 {
        let w = size.0 as f32;
        let h = size.1 as f32;
        let (sin_t, cos_t) = pose.turn.abs().to_radians().sin_cos();
        let rot_x = ((w * cos_t + h * sin_t - w) / 2.0).clamp(0.0, 48.0);
        let rot_y = ((h * cos_t + w * sin_t - h) / 2.0).clamp(0.0, 48.0);
        left += rot_x;
        right += rot_x;
        top += rot_y;
        bottom += rot_y;
    }
    if pose.lift > 0.0 {
        let pop_scale = (pose.lift * 0.004).clamp(0.0, 0.055);
        let pop_x = (size.0 as f32 * pop_scale / 2.0).clamp(2.0, 24.0);
        let pop_y = (size.1 as f32 * pop_scale / 2.0).clamp(2.0, 24.0);
        top += pose.lift * 1.4 + pop_y;
        left += pop_x;
        right += pop_x;
        bottom += pop_y;
    }
    Room {
        top: top.ceil() as u32,
        right: right.ceil() as u32,
        bottom: bottom.ceil() as u32,
        left: left.ceil() as u32,
    }
}

fn shadow_fringe_pad<M>(node: &Node<M>) -> u32 {
    let shadow = node
        .look
        .box_shadow
        .filter(|shadow| !shadow.inset)
        .or_else(|| {
            (node.children.len() == 1 && node.look.fill.is_none() && node.look.glass.is_none())
                .then(|| {
                    node.children
                        .first()
                        .and_then(|child| child.look.box_shadow.filter(|s| !s.inset))
                })
                .flatten()
        });
    shadow.map_or(0, |s| (s.blur * 0.5).ceil() as u32)
}

fn root_paints_surface<M>(node: &Node<M>) -> bool {
    node.look.fill.is_some()
        || node.look.glass.is_some()
        || node.look.border.is_some()
        || node.look.box_shadow.is_some()
}

fn descendant_fade_spec<M>(node: &Node<M>, depth: usize) -> Option<(Spring, FadePose)> {
    if depth == 0 {
        return None;
    }
    for child in &node.children {
        if let Some(fade) = child.look.fade
            && !fade.children_only
            && fade.pose().is_active()
        {
            return Some((fade.spring, fade.pose()));
        }
        if let Some(found) = descendant_fade_spec(child, depth - 1) {
            return Some(found);
        }
    }
    None
}

fn descendant_arrival_pose<M>(node: &Node<M>, depth: usize) -> Option<FadePose> {
    if depth == 0 {
        return None;
    }
    for child in &node.children {
        if let Some(arrival) = child.look.arrival {
            return Some(FadePose {
                scale: ((arrival.scale - 1.0).abs() > 1e-4).then_some(arrival.scale),
                offset: arrival.from,
                turn: arrival.turn.unwrap_or(0.0),
                lift: arrival.lift,
            });
        }
        if let Some(found) = descendant_arrival_pose(child, depth - 1) {
            return Some(found);
        }
    }
    None
}
