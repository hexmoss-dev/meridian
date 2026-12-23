//! The row of workspaces the overview shows on an output: a card each, side
//! by side a gap apart, the one at the row's offset where the shown card is
//! and its neighbors peeking in at the sides.

use std::time::Instant;

use crate::{
    animation::{Animated, Spring},
    geometry::{Logical, Rectangle},
    outputs::Output,
    shell::output_area,
    workspaces::WorkspaceId,
};

use super::layout::{CARD_GAP, CARD_RADIUS};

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
    /// Where the shown card goes, and where it came from while it moves.
    pub frame: Rectangle<f64, Logical>,
    from: Rectangle<f64, Logical>,
    glide: Animated,
    /// Which place of the row is in the middle.
    pub offset: Animated,
    /// Where fingers hold the row instead, while they do.
    pub held: Option<f64>,
}

/// A card as it is drawn.
#[derive(Debug, Clone, Copy)]
pub struct CardShown {
    pub index: usize,
    pub workspace: WorkspaceId,
    pub frame: Rectangle<f64, Logical>,
    pub radius: f64,
    pub alpha: f32,
}

impl View {
    pub fn new(
        output: Output,
        ids: Vec<WorkspaceId>,
        ordinary: usize,
        active: WorkspaceId,
        frame: Rectangle<f64, Logical>,
    ) -> Self {
        let index = ids.iter().position(|&id| id == active).unwrap_or_default();
        Self {
            area: output_area(&output),
            output,
            ids,
            ordinary,
            active,
            frame,
            from: frame,
            glide: Animated::at(1.0),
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

    /// The workspace whose card is at `place`.
    pub fn at_place(&self, place: usize) -> Option<WorkspaceId> {
        self.ids.get(place).copied()
    }

    /// Takes over from the view this one replaces: its offset carried over
    /// to where the workspaces are now, and going on to the one shown, and
    /// its card gliding to where this one has it. Returns the index shift
    /// applied to carry offsets into this view's coordinates.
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
        let shown = old.card(now);
        if old.frame == self.frame {
            self.from = old.from;
            self.glide = old.glide;
        } else {
            self.from = shown;
            self.glide = Animated::at(0.0).toward(1.0, Spring::SMOOTH.at_speed(speed), now);
        }
        shift
    }

    /// The last place in the row the middle rests on: the last card's.
    pub fn last(&self) -> usize {
        self.ids.len().saturating_sub(1)
    }

    /// Which workspace is in the middle at `now`, as a place in the row.
    pub fn offset_at(&self, now: Instant) -> f64 {
        self.held.unwrap_or_else(|| self.offset.value(now))
    }

    pub fn moving(&self, now: Instant) -> bool {
        self.held.is_some() || !self.offset.done(now) || !self.glide.done(now)
    }

    /// How far across one workspace is from the next.
    pub fn pitch(&self, now: Instant) -> f64 {
        self.card(now).size.w + CARD_GAP
    }

    /// The card in the middle at `now`.
    pub fn card(&self, now: Instant) -> Rectangle<f64, Logical> {
        let along = self.glide.value(now);
        let mix = |from: f64, to: f64| from + (to - from) * along;
        Rectangle::new(
            (
                mix(self.from.loc.x, self.frame.loc.x),
                mix(self.from.loc.y, self.frame.loc.y),
            )
                .into(),
            (
                mix(self.from.size.w, self.frame.size.w),
                mix(self.from.size.h, self.frame.size.h),
            )
                .into(),
        )
    }

    fn opened(&self, progress: f64, reduced: bool, now: Instant) -> Rectangle<f64, Logical> {
        let card = self.card(now);
        if reduced {
            return card;
        }
        let area = output_area(&self.output).to_f64();
        let mix = |from: f64, to: f64| from + (to - from) * progress;
        Rectangle::new(
            (mix(area.loc.x, card.loc.x), mix(area.loc.y, card.loc.y)).into(),
            (mix(area.size.w, card.size.w), mix(area.size.h, card.size.h)).into(),
        )
    }

    /// How far across the card of `workspace` is from the middle one, the
    /// row `progress` of the way from the desktop, its workspaces side by
    /// side as they slide, to the overview, so that every card grows out
    /// of where its workspace is, and shrinks back there, whichever is the
    /// one shown.
    pub fn shift(&self, workspace: WorkspaceId, progress: f64, reduced: bool, now: Instant) -> f64 {
        self.index(workspace)
            .map_or(0.0, |index| self.shift_at(index, progress, reduced, now))
    }

    fn shift_at(&self, place: usize, progress: f64, reduced: bool, now: Instant) -> f64 {
        let pitch = if reduced {
            self.pitch(now)
        } else {
            self.opened(progress, false, now).size.w + CARD_GAP * progress
        };
        (place as f64 - self.offset_at(now)) * pitch
    }

    /// The cards the output shows.
    pub fn cards(&self, progress: f64, reduced: bool, now: Instant) -> Vec<CardShown> {
        let area = output_area(&self.output).to_f64();
        let card = self.opened(progress, reduced, now);
        self.ids
            .iter()
            .enumerate()
            .filter_map(|(index, &workspace)| {
                let mut frame = card;
                frame.loc.x += self.shift(workspace, progress, reduced, now);
                frame.overlaps(area).then_some(CardShown {
                    index,
                    workspace,
                    frame,
                    radius: if reduced {
                        CARD_RADIUS
                    } else {
                        CARD_RADIUS * progress
                    },
                    alpha: if reduced { progress as f32 } else { 1.0 },
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests;
