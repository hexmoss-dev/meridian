//! What each picture is predicted from, so that a picture lost on the way costs
//! a brief recovery instead of a full keyframe. Besides the picture before, the encoder
//! keeps one the client has said it has, and one on its way to becoming that;
//! when a picture goes missing the next is predicted from what is known to be
//! there.

use super::wire::Report;

const MAX_PICTURES_BACK: u32 = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Kept {
    number: u32,
    order: u32,
}

/// What the next picture is to be predicted from and what the encoder is to go
/// on keeping, by their orders.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    pub from: Option<u32>,
    pub keep: Vec<u32>,
}

#[derive(Debug, Default)]
pub struct Recovery {
    next: u32,
    last: Option<Kept>,
    safe: Option<Kept>,
    candidate: Option<Kept>,
    around_loss: bool,
    dealt_with_before: u32,
}

impl Recovery {
    /// A new encoder has nothing kept, while the client goes on expecting the
    /// numbers that follow what it has.
    pub fn start_over(&mut self) {
        *self = Self {
            next: self.next,
            dealt_with_before: self.next,
            ..Self::default()
        };
    }

    /// Whether a picture has to go even if the display has not changed.
    pub fn needs_a_picture(&self) -> bool {
        self.around_loss
    }

    pub fn dealt_with_before(&self) -> u32 {
        self.dealt_with_before
    }

    fn safe_within_reach(&self) -> Option<Kept> {
        self.safe
            .filter(|safe| self.next.saturating_sub(safe.number) < MAX_PICTURES_BACK)
    }

    pub fn plan(&self, supports_refs: bool) -> Plan {
        let (from, keep) = if self.around_loss {
            let safe = supports_refs.then(|| self.safe_within_reach()).flatten();
            (safe, safe.into_iter().collect())
        } else if let Some(last) = self.last {
            let keep = [Some(last), self.safe, self.candidate];
            (Some(last), keep.into_iter().flatten().collect())
        } else {
            (None, Vec::new())
        };
        Plan {
            from: from.map(|kept| kept.order),
            keep: keep.iter().map(|kept: &Kept| kept.order).collect(),
        }
    }

    /// A plan for a picture on its own, whatever the state of the others.
    pub fn plan_on_its_own() -> Plan {
        Plan {
            from: None,
            keep: Vec::new(),
        }
    }

    /// The picture planned was encoded with this order: its number, and the
    /// number of the one it is predicted from. Order 0 is one on its own,
    /// which it can be whatever was planned where the encoder lets go of a
    /// picture for lack of room.
    pub fn encoded(&mut self, plan: &Plan, order: u32) -> (u32, Option<u32>) {
        let number = self.next;
        self.next += 1;
        let on_its_own = order == 0;
        let refers_to = if on_its_own {
            self.safe = None;
            self.candidate = None;
            None
        } else {
            [self.last, self.safe, self.candidate]
                .into_iter()
                .flatten()
                .find(|kept| plan.from == Some(kept.order))
                .map(|kept| kept.number)
        };
        if self.around_loss {
            self.around_loss = false;
            self.dealt_with_before = number;
            self.candidate = None;
        }
        let this = Kept { number, order };
        self.last = Some(this);
        if self.candidate.is_none() {
            self.candidate = Some(this);
        }
        (number, refers_to)
    }

    /// Takes in what the client says: whether it asks for something to go
    /// around a lost picture that was not known of before.
    pub fn report(&mut self, report: &Report) -> bool {
        if let (Some(good), Some(candidate)) = (report.good, self.candidate)
            && good >= candidate.number
        {
            self.safe = Some(candidate);
            self.candidate = None;
        }
        if report
            .lost
            .is_some_and(|lost| lost >= self.dealt_with_before)
        {
            if report.good.is_none() {
                self.safe = None;
                self.candidate = None;
            }
            if !self.around_loss {
                self.around_loss = true;
                return true;
            }
        }
        false
    }
}

#[cfg(test)]
mod tests;
