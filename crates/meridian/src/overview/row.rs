//! The row of workspaces the overview shows on an output: anchored full-bleed
//! over the output, sliding horizontally by full output width between
//! workspaces while windows spread over the spacious stage area.

use std::time::Instant;

use crate::{
    animation::{Animated, Spring},
    geometry::{Logical, Rectangle},
    outputs::Output,
    shell::output_area,
    workspaces::WorkspaceId,
};

#[derive(Debug)]
pub(super) struct View {
    pub output: Output,
    /// Where the output was as the row was laid out: turned, or given
    /// another mode or scale, it is laid out again.
    pub area: Rectangle<i32, Logical>,
    pub ids: Vec<WorkspaceId>,
    pub ordinary: usize,
    /// The workspace the output shows.
    pub active: WorkspaceId,
    /// The spacious anchored stage area where windows spread out.
    pub frame: Rectangle<f64, Logical>,
    /// Centered aspect-fitted stage rectangle for a remote stream workspace.
    pub stream_frame: Rectangle<f64, Logical>,
    /// Which place of the row is in the middle.
    pub offset: Animated,
    /// Where fingers hold the row instead, while they do.
    pub held: Option<f64>,
}

impl View {
    pub fn new(
        output: Output,
        ids: Vec<WorkspaceId>,
        ordinary: usize,
        active: WorkspaceId,
        frame: Rectangle<f64, Logical>,
        stream_frame: Rectangle<f64, Logical>,
    ) -> Self {
        let index = ids.iter().position(|&id| id == active).unwrap_or_default();
        Self {
            area: output_area(&output),
            output,
            ids,
            ordinary,
            active,
            frame,
            stream_frame,
            offset: Animated::at(index as f64),
            held: None,
        }
    }

    pub fn index(&self, workspace: WorkspaceId) -> Option<usize> {
        self.ids.iter().position(|&id| id == workspace)
    }

    pub fn active_index(&self) -> usize {
        self.index(self.active).unwrap_or_default()
    }

    /// The workspace at `place` in the row.
    pub fn at_place(&self, place: usize) -> Option<WorkspaceId> {
        self.ids.get(place).copied()
    }

    /// Takes over from the view this one replaces: its offset carried over
    /// to where the workspaces are now, gliding to the active one. Returns
    /// the index shift applied to carry offsets into this view's coordinates.
    pub fn follows(&mut self, old: &View, now: Instant, speed: f64) -> f64 {
        let target = self.active_index() as f64;
        let mut current = old.offset_at(now);
        let anchor = [old.active, self.active]
            .into_iter()
            .find_map(|id| Some((old.index(id)?, self.index(id)?)))
            .or_else(|| {
                old.ids
                    .iter()
                    .enumerate()
                    .filter_map(|(was, &id)| Some((was, self.index(id)?)))
                    .min_by(|&(a, _), &(b, _)| {
                        (a as f64 - current)
                            .abs()
                            .total_cmp(&(b as f64 - current).abs())
                    })
            });
        let shift = anchor.map_or(0.0, |(was, is)| is as f64 - was as f64);
        current += shift;
        self.offset = if (current - target).abs() < 1e-6 {
            Animated::at(target)
        } else {
            Animated::at(current).toward(target, Spring::SMOOTH.at_speed(speed), now)
        };
        self.held = old.held.map(|_| current);
        shift
    }

    /// The last place in the row the middle rests on.
    pub fn last(&self) -> usize {
        self.ids.len().saturating_sub(1)
    }

    /// Which workspace is in the middle at `now`, as a place in the row.
    pub fn offset_at(&self, now: Instant) -> f64 {
        self.held.unwrap_or_else(|| self.offset.value(now))
    }

    pub fn moving(&self, now: Instant) -> bool {
        self.held.is_some() || !self.offset.done(now)
    }

    /// Horizontal stride between adjacent workspaces in the anchored row.
    pub fn pitch(&self) -> f64 {
        f64::from(self.area.size.w.max(1))
    }

    /// Horizontal shift of `workspace` relative to the centered workspace.
    pub fn shift(&self, workspace: WorkspaceId, now: Instant) -> f64 {
        self.index(workspace).map_or(0.0, |index| {
            (index as f64 - self.offset_at(now)) * self.pitch()
        })
    }

    /// Shifted stream stage rectangle for `workspace` at `now`.
    pub fn stream_rect(
        &self,
        workspace: WorkspaceId,
        now: Instant,
    ) -> Option<Rectangle<f64, Logical>> {
        let _ = self.index(workspace)?;
        let mut rect = self.stream_frame;
        rect.loc.x += self.shift(workspace, now);
        Some(rect)
    }

    /// Whether `workspace`'s stage currently overlaps this output.
    pub fn shows(&self, workspace: WorkspaceId, now: Instant) -> bool {
        let Some(index) = self.index(workspace) else {
            return false;
        };
        (index as f64 - self.offset_at(now)).abs() < 1.0
    }
}

#[cfg(test)]
mod tests;
