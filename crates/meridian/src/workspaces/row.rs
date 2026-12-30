use std::time::Instant;

use crate::{
    animation::{Animated, MotionStyle, Spring},
    settings::WorkspaceCount,
};

use super::WorkspaceId;

/// The workspaces of one display.
#[derive(Debug)]
pub struct Row {
    /// The name of the output, or of the one it was on last while no
    /// display is on.
    pub output: String,
    pub(super) order: Vec<WorkspaceId>,
    pub(super) streams: Vec<WorkspaceId>,
    pub(super) active: WorkspaceId,
    pub(super) before: Option<WorkspaceId>,
    pub(super) last_ordinary: Option<WorkspaceId>,
    pub(super) travel: Option<Travel>,
    pub(super) leaving: Option<(WorkspaceId, Animated)>,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct Travel {
    pub(super) away: f64,
    pub(super) settle: Option<Animated>,
    pub(super) lift: Option<Animated>,
    pub(super) direction: f64,
    pub(super) speed: f64,
    // True when `self.active` is the incoming destination; stays false during
    // holds and canceled-swipe returns so the starting workspace does not pop
    // in front of its neighbor on release.
    pub(super) active_incoming: bool,
    pub(super) reduced: bool,
}

/// Horizontal workspace travel state for one visible window at a frame instant.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct WorkspaceTravel {
    pub offset: f64,
    pub apart: f64,
    pub velocity: f64,
    pub travel_factor: f64,
    pub lift: f64,
    pub direction: f64,
    pub speed: f64,
    pub incoming: bool,
    pub reduced: bool,
}

#[derive(Clone, Copy)]
struct TravelKinematics {
    away: f64,
    velocity: f64,
    travel_factor: f64,
    lift: f64,
    direction: f64,
    speed: f64,
    active_incoming: bool,
    reduced: bool,
}

/// How a row goes over to the workspace made active.
#[derive(Debug, Clone, Copy)]
pub struct Going {
    pub spring: Spring,
    pub style: MotionStyle,
    pub speed: f64,
    /// Cross-fades workspaces in place instead of sliding.
    pub reduced: bool,
    pub now: Instant,
}

impl Row {
    pub(super) fn single(output: String, first: WorkspaceId) -> Self {
        Self {
            output,
            order: vec![first],
            streams: Vec::new(),
            active: first,
            before: None,
            last_ordinary: None,
            travel: None,
            leaving: None,
        }
    }

    pub fn active(&self) -> WorkspaceId {
        self.active
    }

    pub fn active_index(&self) -> usize {
        self.index_of(self.active).unwrap_or_default()
    }

    pub fn count(&self) -> usize {
        self.order.len()
    }

    pub fn index_of(&self, id: WorkspaceId) -> Option<usize> {
        self.order.iter().position(|&other| other == id)
    }

    pub fn ids(&self) -> &[WorkspaceId] {
        &self.order
    }

    /// How many of the row are the session's own, ahead of the streams.
    pub fn ordinary(&self) -> usize {
        self.order.len() - self.streams.len()
    }

    /// How many streamed displays are at the end of the row.
    pub fn stream_count(&self) -> usize {
        self.streams.len()
    }

    pub fn is_stream(&self, id: WorkspaceId) -> bool {
        self.streams.contains(&id)
    }

    /// Picks a local session workspace for a window, skipping stream
    /// workspaces: the one shown, or else the last ordinary one shown before
    /// entering streams, or else the first ordinary workspace.
    pub fn ordinary_active(&self) -> WorkspaceId {
        [Some(self.active), self.before, self.last_ordinary]
            .into_iter()
            .flatten()
            .find(|&id| self.order.contains(&id) && !self.is_stream(id))
            .unwrap_or(self.order[0])
    }

    /// Where the workspace active before is, while it is still there.
    pub fn before_index(&self) -> Option<usize> {
        self.index_of(self.before?)
    }

    fn apart(&self, id: WorkspaceId, now: Instant) -> Option<(f64, bool)> {
        let travel = self.travel?;
        let away = travel
            .settle
            .map_or(travel.away, |settle| settle.value(now));
        let index = self.index_of(id)? as f64;
        Some((index - self.active_index() as f64 - away, travel.reduced))
    }

    fn travel_kinematics(&self, now: Instant) -> Option<TravelKinematics> {
        let travel = self.travel?;
        let away = travel
            .settle
            .map_or(travel.away, |settle| settle.value(now));
        let velocity = travel.settle.map_or(0.0, |settle| settle.velocity(now));
        let position = self.active_index() as f64 + away;
        let travel_factor = if travel.reduced {
            0.0
        } else {
            (std::f64::consts::PI * position.rem_euclid(1.0))
                .sin()
                .clamp(0.0, 1.0)
        };
        let lift = if travel.reduced {
            0.0
        } else {
            travel.lift.map_or(0.0, |lift| lift.value(now).max(0.0))
        };
        Some(TravelKinematics {
            away,
            velocity,
            travel_factor,
            lift,
            direction: travel.direction,
            speed: travel.speed,
            active_incoming: travel.active_incoming,
            reduced: travel.reduced,
        })
    }

    pub(super) fn travel_state(
        &self,
        id: WorkspaceId,
        now: Instant,
        width: f64,
    ) -> Option<WorkspaceTravel> {
        if let Some(kin) = self.travel_kinematics(now) {
            let index = self.index_of(id)? as f64;
            let apart = index - self.active_index() as f64 - kin.away;
            let incoming = if kin.active_incoming {
                id == self.active
            } else {
                id != self.active
            };
            return (apart.abs() < 1.0).then_some(WorkspaceTravel {
                offset: if kin.reduced { 0.0 } else { apart * width },
                apart,
                velocity: kin.velocity,
                travel_factor: kin.travel_factor,
                lift: kin.lift,
                direction: kin.direction,
                speed: kin.speed,
                incoming,
                reduced: kin.reduced,
            });
        }
        let leaving = self.leaving.is_some_and(|(leaving, _)| id == leaving);
        (leaving || id == self.active).then_some(WorkspaceTravel {
            incoming: id == self.active,
            ..WorkspaceTravel::default()
        })
    }

    pub(super) fn sticky_travel_state(&self, now: Instant, width: f64) -> Option<WorkspaceTravel> {
        if self.streams.is_empty() {
            return Some(WorkspaceTravel {
                incoming: true,
                ..WorkspaceTravel::default()
            });
        }
        if let Some(kin) = self.travel_kinematics(now) {
            let position = self.active_index() as f64 + kin.away;
            let last_ordinary = (self.ordinary() - 1) as f64;
            if position <= last_ordinary {
                return Some(WorkspaceTravel {
                    incoming: true,
                    ..WorkspaceTravel::default()
                });
            }
            let apart = last_ordinary - position;
            let incoming = if kin.active_incoming {
                !self.is_stream(self.active)
            } else {
                self.is_stream(self.active)
            };
            return (apart.abs() < 1.0).then_some(WorkspaceTravel {
                offset: if kin.reduced { 0.0 } else { apart * width },
                apart,
                velocity: kin.velocity,
                travel_factor: kin.travel_factor,
                lift: kin.lift,
                direction: kin.direction,
                speed: kin.speed,
                incoming,
                reduced: kin.reduced,
            });
        }
        if let Some((leaving, _)) = self.leaving {
            return (!self.is_stream(leaving) || !self.is_stream(self.active)).then_some(
                WorkspaceTravel {
                    incoming: !self.is_stream(self.active),
                    ..WorkspaceTravel::default()
                },
            );
        }
        (!self.is_stream(self.active)).then_some(WorkspaceTravel {
            incoming: true,
            ..WorkspaceTravel::default()
        })
    }

    #[cfg(test)]
    pub(super) fn offset(&self, id: WorkspaceId, now: Instant, width: f64) -> Option<f64> {
        self.travel_state(id, now, width)
            .map(|travel| travel.offset)
    }

    pub(super) fn opacity(&self, id: WorkspaceId, now: Instant) -> f32 {
        if self.travel.is_some_and(|travel| travel.reduced) {
            let apart = self.apart(id, now).map_or(1.0, |(apart, _)| apart);
            return (1.0 - apart.abs()).clamp(0.0, 1.0) as f32;
        }
        match self.leaving {
            Some((leaving, fade)) if id == leaving => 1.0 - fade.value(now) as f32,
            Some((_, fade)) if id == self.active => fade.value(now) as f32,
            _ => 1.0,
        }
    }

    #[cfg(test)]
    pub(super) fn sticky_offset(&self, now: Instant, width: f64) -> Option<f64> {
        self.sticky_travel_state(now, width)
            .map(|travel| travel.offset)
    }

    pub(super) fn sticky_opacity(&self, now: Instant) -> f32 {
        if self.streams.is_empty() {
            return 1.0;
        }
        if let Some(travel) = self.travel {
            let Some(position) = self.position(now) else {
                return 1.0;
            };
            let last_ordinary = (self.ordinary() - 1) as f64;
            if position <= last_ordinary {
                return 1.0;
            }
            let apart = last_ordinary - position;
            return if travel.reduced {
                (1.0 - apart.abs()).clamp(0.0, 1.0) as f32
            } else if apart.abs() < 1.0 {
                1.0
            } else {
                0.0
            };
        }
        match self.leaving {
            Some((leaving, fade)) => match (self.is_stream(leaving), self.is_stream(self.active)) {
                (false, false) => 1.0,
                (false, true) => 1.0 - fade.value(now) as f32,
                (true, false) => fade.value(now) as f32,
                (true, true) => 0.0,
            },
            None => {
                if self.is_stream(self.active) {
                    0.0
                } else {
                    1.0
                }
            }
        }
    }

    /// Fingers take the row to `position`, a place in it.
    pub fn hold(&mut self, position: f64, reduced: bool) {
        self.leaving = None;
        let away = position - self.active_index() as f64;
        let direction = match self.travel {
            Some(prev) if prev.settle.is_none() => {
                let step = away - prev.away;
                if step.abs() > 1e-6 {
                    step.signum()
                } else if prev.direction != 0.0 {
                    prev.direction
                } else if away.abs() > 1e-6 {
                    away.signum()
                } else {
                    0.0
                }
            }
            _ => {
                if away.abs() > 1e-6 {
                    away.signum()
                } else {
                    0.0
                }
            }
        };
        self.travel = Some(Travel {
            away,
            settle: None,
            lift: None,
            direction,
            speed: 1.0,
            active_incoming: false,
            reduced,
        });
    }

    /// Which workspace is in the middle while the row travels, as a place
    /// in the row.
    pub fn position(&self, now: Instant) -> Option<f64> {
        self.apart(self.active, now)
            .map(|(apart, _)| self.active_index() as f64 - apart)
    }

    /// Fingers let go of the row going `velocity` workspaces a second: the
    /// workspace at `index` becomes the one shown, the row settling on it
    /// from that speed, without going past it.
    pub fn let_go(&mut self, index: usize, velocity: f64, spring: Spring, now: Instant) {
        let (Some(travel), Some(position)) = (self.travel, self.position(now)) else {
            return;
        };
        let delta = index as f64 - position;
        let direction = if velocity.abs() > 0.1 {
            velocity.signum()
        } else if delta.abs() > 1e-6 {
            delta.signum()
        } else {
            travel.direction
        };
        let speed = if spring.response.is_finite() && spring.response > 1e-4 {
            (Spring::SMOOTH.response / spring.response).clamp(0.1, 10.0)
        } else {
            1.0
        };
        let before = self.active;
        self.activate(index, None);
        let active_incoming = self.active != before || travel.active_incoming;
        self.travel = Some(Travel {
            settle: Some(Animated::landing(
                position - self.active_index() as f64,
                velocity,
                0.0,
                spring,
                now,
            )),
            direction,
            speed,
            active_incoming,
            ..travel
        });
    }

    pub(super) fn activate(&mut self, index: usize, going: Option<Going>) {
        let Some(&id) = self.order.get(index) else {
            return;
        };
        let was = going.map(|going| {
            let position = self
                .position(going.now)
                .unwrap_or(self.active_index() as f64);
            let velocity = self
                .travel
                .and_then(|travel| travel.settle)
                .map_or(0.0, |settle| settle.velocity(going.now));
            (going, position, velocity)
        });
        let left = std::mem::replace(&mut self.active, id);
        if left != id {
            self.before = Some(left);
            if !self.is_stream(left) {
                self.last_ordinary = Some(left);
            }
        }
        (self.travel, self.leaving) = (None, None);
        match was {
            Some((going, ..)) if going.reduced => {
                self.leaving = (left != id).then(|| {
                    let fade = Animated::at(0.0).toward(1.0, going.spring, going.now);
                    (left, fade)
                });
            }
            Some((going, position, velocity)) => {
                let delta = index as f64 - position;
                let direction = if delta.abs() > 1e-6 {
                    delta.signum()
                } else {
                    0.0
                };
                let speed = if going.speed.is_finite() && going.speed > 0.0 {
                    going.speed.max(0.01)
                } else {
                    1.0
                };
                let impulse = (going.style == MotionStyle::StackLift
                    && left != id
                    && going.speed.is_finite()
                    && going.speed > 0.0)
                    .then(|| {
                        Animated::let_go(
                            0.0,
                            56.9 * speed,
                            0.0,
                            Spring::new(0.30).at_speed(speed),
                            going.now,
                        )
                    });
                self.travel = Some(Travel {
                    away: 0.0,
                    settle: Some(Animated::let_go(
                        position - index as f64,
                        velocity,
                        0.0,
                        going.spring,
                        going.now,
                    )),
                    lift: impulse,
                    direction,
                    speed,
                    active_incoming: true,
                    reduced: false,
                });
            }
            None => {}
        }
    }

    pub(super) fn add(&mut self, next: &mut u64) {
        let at = self.ordinary();
        self.order.insert(at, WorkspaceId(*next));
        *next += 1;
    }

    pub(super) fn add_stream(&mut self, next: &mut u64) -> WorkspaceId {
        let id = WorkspaceId(*next);
        *next += 1;
        self.order.push(id);
        self.streams.push(id);
        id
    }

    pub(super) fn remove_stream(&mut self, id: WorkspaceId) -> WorkspaceId {
        self.order.retain(|&other| other != id);
        self.streams.retain(|&other| other != id);
        self.before.take_if(|before| *before == id);
        let into = self.ordinary_active();
        if self.active == id {
            self.active = into;
        }
        self.travel = None;
        self.leaving.take_if(|(leaving, _)| *leaving == id);
        into
    }

    fn remove(&mut self, index: usize, into: WorkspaceId) -> (WorkspaceId, WorkspaceId) {
        let gone = self.order.remove(index);
        if self.active == gone {
            self.active = into;
        }
        self.before.take_if(|before| *before == gone);
        self.last_ordinary.take_if(|last| *last == gone);
        self.leaving.take_if(|(leaving, _)| *leaving == gone);
        self.travel = None;
        (gone, into)
    }

    fn prune_ordinary(&mut self, index: usize) -> (WorkspaceId, WorkspaceId) {
        let gone = self.order.remove(index);
        self.before.take_if(|before| *before == gone);
        self.last_ordinary.take_if(|last| *last == gone);
        let into = self.ordinary_active();
        if self.active == gone {
            self.active = into;
        }
        self.leaving.take_if(|(leaving, _)| *leaving == gone);
        self.travel = None;
        (gone, into)
    }

    pub(super) fn tidy(
        &mut self,
        next: &mut u64,
        count: WorkspaceCount,
        occupied: &impl Fn(WorkspaceId) -> bool,
    ) -> Vec<(WorkspaceId, WorkspaceId)> {
        let mut removed = Vec::new();
        if let WorkspaceCount::Fixed(wanted) = count {
            let wanted = wanted.clamp(1, super::MAX_WORKSPACES);
            while self.ordinary() < wanted {
                self.add(next);
            }
            while self.ordinary() > wanted {
                let last = self.ordinary() - 1;
                removed.push(self.remove(last, self.order[last - 1]));
            }
            return removed;
        }
        let kept = |row: &Self, index: usize| {
            let id = row.order[index];
            id == row.active
                || row.travel.is_some()
                || row.leaving.is_some_and(|(leaving, _)| leaving == id)
        };
        // Empty ones before the last go once they are left.
        for index in (0..self.ordinary() - 1).rev() {
            if !kept(self, index) && !occupied(self.order[index]) {
                removed.push(self.prune_ordinary(index));
            }
        }
        if occupied(self.order[self.ordinary() - 1]) && self.ordinary() < super::MAX_WORKSPACES {
            self.add(next);
        }
        // Only one empty one after the last with windows, unless it is shown.
        while self.ordinary() > 1 {
            let last = self.ordinary() - 1;
            if kept(self, last) || occupied(self.order[last]) || occupied(self.order[last - 1]) {
                break;
            }
            removed.push(self.prune_ordinary(last));
        }
        removed
    }
}
