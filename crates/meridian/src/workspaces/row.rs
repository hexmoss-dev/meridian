use std::time::Instant;

use crate::{
    animation::{Animated, Spring},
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
    pub(super) reduced: bool,
}

/// How a row goes over to the workspace made active.
#[derive(Debug, Clone, Copy)]
pub struct Going {
    pub spring: Spring,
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

    pub(super) fn offset(&self, id: WorkspaceId, now: Instant, width: f64) -> Option<f64> {
        if self.travel.is_some() {
            let (apart, reduced) = self.apart(id, now)?;
            return (apart.abs() < 1.0).then_some(if reduced { 0.0 } else { apart * width });
        }
        let leaving = self.leaving.is_some_and(|(leaving, _)| id == leaving);
        (leaving || id == self.active).then_some(0.0)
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

    pub(super) fn sticky_offset(&self, now: Instant, width: f64) -> Option<f64> {
        if self.streams.is_empty() {
            return Some(0.0);
        }
        if let Some(travel) = self.travel {
            let position = self.position(now)?;
            let last_ordinary = (self.ordinary() - 1) as f64;
            if position <= last_ordinary {
                return Some(0.0);
            }
            let apart = last_ordinary - position;
            return (apart.abs() < 1.0).then_some(if travel.reduced { 0.0 } else { apart * width });
        }
        if let Some((leaving, _)) = self.leaving {
            return (!self.is_stream(leaving) || !self.is_stream(self.active)).then_some(0.0);
        }
        (!self.is_stream(self.active)).then_some(0.0)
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
        self.travel = Some(Travel {
            away: position - self.active_index() as f64,
            settle: None,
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
        self.activate(index, None);
        self.travel = Some(Travel {
            settle: Some(Animated::landing(
                position - self.active_index() as f64,
                velocity,
                0.0,
                spring,
                now,
            )),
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
                self.travel = Some(Travel {
                    away: 0.0,
                    settle: Some(Animated::let_go(
                        position - index as f64,
                        velocity,
                        0.0,
                        going.spring,
                        going.now,
                    )),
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
