//! Arrival, fade-pose, lift-impulse, and fold channel animations.

use meridian_canvas::{Animation, Channel, Curve, NodeData, Point};
use meridian_motion::{MotionStyle, Spring};

use super::super::{Drawing, Fade, Pace, Slot, curve, look::shut};
use crate::{tree::Place, view::Arrival};

#[derive(Debug, Clone, Copy)]
pub(in super::super) struct AwayPose {
    pub(in super::super) translation: [f32; 4],
    pub(in super::super) scale: [f32; 4],
    pub(in super::super) turn: Option<[f32; 4]>,
    pub(in super::super) lift: f32,
}

struct ArrivalGoal {
    channel: Channel,
    target: Option<[f32; 4]>,
    velocity: Option<[f32; 4]>,
}

impl Drawing<'_> {
    fn animate_impulse(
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
        if velocity.is_none() && sent.channel(channel) == Some(target) {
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

    #[expect(
        clippy::too_many_arguments,
        reason = "arrival animation takes node slot, resting pose, arrival spec, and layout"
    )]
    pub(in super::super) fn arrive(
        &mut self,
        slot: &mut Slot,
        group: &NodeData,
        arrival: Arrival,
        grown: (Point, Point),
        place: Place,
        spring: Option<Spring>,
        wants_cookies: bool,
    ) -> Vec<(Channel, u32)> {
        if self.mode.snap_layout || !self.mode.pace.effective_speed().is_finite() {
            return Vec::new();
        }
        let snaps_spatial = self.mode.pace.snaps_spatial();
        if snaps_spatial && arrival.opacity.is_none() {
            return Vec::new();
        }
        let (Some(target), Some(scale)) = (
            group.channel(Channel::Translation),
            group.channel(Channel::Scale),
        ) else {
            return Vec::new();
        };
        let start = arrival_start(group, arrival, grown, snaps_spatial);
        let from_trans = start.channel(Channel::Translation).unwrap_or(target);
        let from_scale = start.channel(Channel::Scale).unwrap_or(scale);
        self.send(slot, start);
        let active_spring = spring.unwrap_or(Spring::SWIFT);
        let lift = if snaps_spatial { 0.0 } else { arrival.lift };
        let velocities = lift_velocities(
            lift,
            active_spring,
            self.mode.pace,
            from_scale,
            from_trans,
            target,
            place,
        );
        let goals = arrival_goals(group, arrival, snaps_spatial, (target, scale), velocities);
        self.animate_arrival_goals(slot, goals, curve(active_spring), wants_cookies)
    }

    fn animate_arrival_goals(
        &mut self,
        slot: &mut Slot,
        goals: [ArrivalGoal; 4],
        along: Curve,
        wants_cookies: bool,
    ) -> Vec<(Channel, u32)> {
        let mut cookies = Vec::new();
        for ArrivalGoal {
            channel,
            target,
            velocity,
        } in goals
        {
            let Some(goal) = target else {
                continue;
            };
            if velocity.is_none()
                && slot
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
            self.animate_impulse(slot, channel, goal, velocity, along, cookie);
        }
        cookies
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
        turn: Option<[f32; 4]>,
        spring: Spring,
    ) {
        self.animate(slot, Channel::Scale, scale, curve(spring), 0);
        self.animate(slot, Channel::Translation, translation, curve(spring), 0);
        if let Some(turn) = turn {
            self.animate(slot, Channel::Turn, turn, curve(spring), 0);
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "fade-in helper carries resting channels, lift, and layout bounds"
    )]
    fn animate_pose_in(
        &mut self,
        slot: &mut Slot,
        translation: [f32; 4],
        scale: [f32; 4],
        turn: [f32; 4],
        away: AwayPose,
        place: Place,
        spring: Spring,
    ) {
        let from_trans = slot
            .as_ref()
            .and_then(|(_, s)| s.channel(Channel::Translation))
            .unwrap_or(translation);
        let from_scale = slot
            .as_ref()
            .and_then(|(_, s)| s.channel(Channel::Scale))
            .unwrap_or(scale);
        let (vel_trans, vel_scale) = lift_velocities(
            away.lift,
            spring,
            self.mode.pace,
            from_scale,
            from_trans,
            translation,
            place,
        );
        let along = curve(spring);
        self.animate_impulse(slot, Channel::Scale, scale, vel_scale, along, 0);
        self.animate_impulse(slot, Channel::Translation, translation, vel_trans, along, 0);
        if away.turn.is_some() {
            self.animate(slot, Channel::Turn, turn, along, 0);
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "fade-in helper tracks drawn/hidden state, away pose, and layout bounds"
    )]
    fn fade_in_group(
        &mut self,
        slot: &mut Slot,
        group: &NodeData,
        drawn: bool,
        pose_hidden: &mut bool,
        place: Place,
        spring: Spring,
        away: Option<AwayPose>,
    ) -> bool {
        let target_opacity = group.channel(Channel::Opacity).unwrap_or_default()[0];
        let starting = !drawn
            || *pose_hidden
            || (target_opacity > 0.0
                && slot
                    .as_ref()
                    .is_some_and(|(_, sent)| sent.channel(Channel::Opacity) == Some([0.0; 4])));
        *pose_hidden = false;
        if !drawn {
            let mut hidden = group.clone();
            hidden.set_channel(Channel::Opacity, [0.0; 4]);
            if let Some(away) = away {
                apply_away_pose(&mut hidden, away);
            }
            self.send(slot, hidden);
        }
        if starting && let Some(away) = away {
            let translation = group.channel(Channel::Translation).unwrap_or_default();
            let scale = group.channel(Channel::Scale).unwrap_or_default();
            let turn = group.channel(Channel::Turn).unwrap_or_default();
            self.animate_pose_in(slot, translation, scale, turn, away, place, spring);
        }
        self.fade(slot, target_opacity, spring, 0)
    }

    fn unfold_group(
        &mut self,
        slot: &mut Slot,
        group: &NodeData,
        drawn: bool,
        spring: Spring,
        from: [f32; 4],
    ) -> bool {
        let snaps_spatial = self.mode.pace.snaps_spatial();
        let translation = group.channel(Channel::Translation).unwrap_or_default();
        let clip = group.channel(Channel::Bounds);
        if !drawn {
            let mut hidden = group.clone();
            hidden.set_channel(Channel::Opacity, [0.0; 4]);
            if !snaps_spatial {
                hidden.set_channel(Channel::Translation, from);
                if let Some(clip) = clip {
                    hidden.set_channel(Channel::Bounds, shut(clip));
                }
            }
            self.send(slot, hidden);
        }
        if !snaps_spatial {
            if let Some(clip) = clip {
                self.animate(slot, Channel::Bounds, clip, curve(spring), 0);
            }
            self.animate(slot, Channel::Translation, translation, curve(spring), 0);
        }
        let opacity = group.channel(Channel::Opacity).unwrap_or_default()[0];
        self.fade(slot, opacity, spring, 0)
    }

    fn fade_out_group(
        &mut self,
        slot: &mut Slot,
        group: &mut NodeData,
        pose_hidden: &mut bool,
        spring: Spring,
        cookie: u32,
        away: Option<AwayPose>,
    ) -> bool {
        *pose_hidden = true;
        group.set_channel(Channel::Opacity, [0.0; 4]);
        if let Some(away) = away {
            apply_away_pose(group, away);
            self.animate_pose(slot, away.translation, away.scale, away.turn, spring);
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
        if !self.mode.pace.snaps_spatial() {
            if let Some(clip) = group.channel(Channel::Bounds) {
                group.set_channel(Channel::Bounds, shut(clip));
                self.animate(slot, Channel::Bounds, shut(clip), curve(spring), 0);
            }
            group.set_channel(Channel::Translation, to);
            self.animate(slot, Channel::Translation, to, curve(spring), 0);
        }
        self.fade(slot, 0.0, spring, cookie)
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "pose-in helper tracks drawn/hidden state, away pose, and layout bounds"
    )]
    fn pose_in_group(
        &mut self,
        slot: &mut Slot,
        group: &NodeData,
        drawn: bool,
        pose_hidden: &mut bool,
        place: Place,
        spring: Spring,
        away: Option<AwayPose>,
    ) {
        let starting = !drawn || *pose_hidden;
        *pose_hidden = false;
        let Some(away) = away else {
            return;
        };
        if !drawn {
            let mut hidden = group.clone();
            apply_away_pose(&mut hidden, away);
            self.send(slot, hidden);
        }
        if !starting {
            return;
        }
        let translation = group.channel(Channel::Translation).unwrap_or_default();
        let scale = group.channel(Channel::Scale).unwrap_or_default();
        let turn = group.channel(Channel::Turn).unwrap_or_default();
        self.animate_pose_in(slot, translation, scale, turn, away, place, spring);
    }

    fn pose_out_group(
        &mut self,
        slot: &mut Slot,
        group: &mut NodeData,
        pose_hidden: &mut bool,
        spring: Spring,
        away: Option<AwayPose>,
    ) {
        *pose_hidden = true;
        if let Some(away) = away {
            apply_away_pose(group, away);
            self.animate_pose(slot, away.translation, away.scale, away.turn, spring);
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "fade dispatcher carries group slot, hidden state, layout, fade, and away pose"
    )]
    pub(in super::super) fn fade_group(
        &mut self,
        slot: &mut Slot,
        group: &mut NodeData,
        drawn: bool,
        pose_hidden: &mut bool,
        place: Place,
        fade: Fade,
        away: Option<AwayPose>,
    ) -> bool {
        let translation = group.channel(Channel::Translation).unwrap_or_default();
        let motion_pace = self.mode.pace;
        let away = (!motion_pace.snaps_spatial()).then_some(away).flatten();
        match fade {
            Fade::In(spring, _) => {
                self.fade_in_group(slot, group, drawn, pose_hidden, place, spring, away)
            }
            Fade::Unfold(spring, shift) => {
                let from = shifted_fold(translation, shift, fold_extra_y(motion_pace, true));
                self.unfold_group(slot, group, drawn, spring, from)
            }
            Fade::Out(spring, cookie, _) => {
                self.fade_out_group(slot, group, pose_hidden, spring, cookie, away)
            }
            Fade::PoseIn(spring, _) => {
                self.pose_in_group(slot, group, drawn, pose_hidden, place, spring, away);
                false
            }
            Fade::PoseOut(spring, _) => {
                self.pose_out_group(slot, group, pose_hidden, spring, away);
                false
            }
            Fade::PoseGone(_) => {
                *pose_hidden = true;
                if let Some(away) = away {
                    apply_away_pose(group, away);
                }
                false
            }
            Fade::Fold(spring, cookie, shift) => {
                let to = shifted_fold(translation, shift, fold_extra_y(motion_pace, false));
                self.fold_group(slot, group, spring, cookie, to)
            }
            Fade::ChildrenIn | Fade::ChildrenOut(_) => false,
            Fade::Gone(_) => {
                *pose_hidden = true;
                group.set_channel(Channel::Opacity, [0.0; 4]);
                if let Some(away) = away {
                    apply_away_pose(group, away);
                }
                false
            }
        }
    }
}

fn fold_extra_y(pace: Pace, opening: bool) -> f32 {
    if pace.snaps_spatial() {
        return 0.0;
    }
    match pace.effective_style() {
        MotionStyle::DepthPeel => 0.0,
        MotionStyle::MagneticFan => {
            if opening {
                -6.0
            } else {
                -4.0
            }
        }
        MotionStyle::StackLift => {
            if opening {
                -8.0
            } else {
                -6.0
            }
        }
    }
}

fn shifted_fold(translation: [f32; 4], shift: Point, extra_y: f32) -> [f32; 4] {
    [
        translation[0] + shift.x,
        translation[1] + shift.y + extra_y,
        translation[2],
        translation[3],
    ]
}

fn arrival_goals(
    group: &NodeData,
    arrival: Arrival,
    snaps_spatial: bool,
    (target, scale): ([f32; 4], [f32; 4]),
    (vel_trans, vel_scale): (Option<[f32; 4]>, Option<[f32; 4]>),
) -> [ArrivalGoal; 4] {
    [
        ArrivalGoal {
            channel: Channel::Translation,
            target: (!snaps_spatial).then_some(target),
            velocity: vel_trans,
        },
        ArrivalGoal {
            channel: Channel::Scale,
            target: (!snaps_spatial).then_some(scale),
            velocity: vel_scale,
        },
        ArrivalGoal {
            channel: Channel::Turn,
            target: (!snaps_spatial).then_some(group.channel(Channel::Turn).unwrap_or_default()),
            velocity: None,
        },
        ArrivalGoal {
            channel: Channel::Opacity,
            target: arrival.opacity.and(group.channel(Channel::Opacity)),
            velocity: None,
        },
    ]
}

fn apply_away_pose(group: &mut NodeData, away: AwayPose) {
    group.set_channel(Channel::Translation, away.translation);
    group.set_channel(Channel::Scale, away.scale);
    if let Some(turn) = away.turn {
        group.set_channel(Channel::Turn, turn);
    }
}

fn lift_velocities(
    lift: f32,
    spring: Spring,
    motion_pace: Pace,
    from_scale: [f32; 4],
    from_trans: [f32; 4],
    target_trans: [f32; 4],
    place: Place,
) -> (Option<[f32; 4]>, Option<[f32; 4]>) {
    let speed = motion_pace.spatial_pace();
    if lift <= 0.0 || !speed.is_finite() || speed <= 0.0 {
        return (None, None);
    }
    let eff = spring.for_style(motion_pace.effective_style());
    let omega = std::f32::consts::TAU / (eff.response as f32).max(0.05);
    let e_omega = std::f32::consts::E * omega * (speed as f32);
    let pop_scale = (lift * 0.004).clamp(0.0, 0.055);
    let scale_gap = (1.0 - from_scale[0]).max(0.0);
    let limit = meridian_canvas::limits::VELOCITY;
    let v_scale = ((pop_scale + scale_gap * 0.65) * e_omega).clamp(-limit, limit);
    let away_y = from_trans[1] - target_trans[1];
    let extra_up = if away_y < -0.5 { 0.45 } else { 1.0 };
    let vx = (-v_scale * place.width / 2.0).clamp(-limit, limit);
    let vy = (-v_scale * place.height / 2.0 - lift * extra_up * e_omega).clamp(-limit, limit);
    (Some([vx, vy, 0.0, 0.0]), Some([v_scale, v_scale, 0.0, 0.0]))
}

fn arrival_start(
    group: &NodeData,
    arrival: Arrival,
    (translation, grown): (Point, Point),
    snaps_spatial: bool,
) -> NodeData {
    let mut away = group.clone();
    if !snaps_spatial {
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
        away.set_channel(Channel::Turn, [arrival.turn.unwrap_or(0.0), 0.0, 0.0, 0.0]);
    }
    if let Some(start_opacity) = arrival.opacity {
        away.set_channel(Channel::Opacity, [start_opacity, 0.0, 0.0, 0.0]);
    }
    away
}
