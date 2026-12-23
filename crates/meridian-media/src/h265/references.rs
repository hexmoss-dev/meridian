use super::{LongTerm, SliceHeader};

/// Keeps track of the pictures a stream refers to, as 8.3.1 and 8.3.2 say: each
/// picture's POC, and which slot holds each picture it may refer to.
#[derive(Debug, Default)]
pub struct References {
    pub(super) previous_poc: i32,
    pub(super) kept: Vec<Kept>,
    pub(super) started: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Kept {
    pub slot: u8,
    pub poc: i32,
    pub long_term: bool,
}

/// Where a picture's references are, and where it goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PictureReferences {
    pub poc: i32,
    pub slot: u8,
    /// Slots of those before it, after it and kept for long, that it may refer
    /// to; none for a picture lost.
    pub before: Vec<Option<u8>>,
    pub after: Vec<Option<u8>>,
    pub long_term: Vec<Option<u8>>,
    /// All it keeps, those it may refer to first.
    pub kept: Vec<Kept>,
    /// Whether a picture it needs is not there.
    pub missing: bool,
}

fn decode_poc(starts: bool, previous_poc: i32, lsb: i32, max_lsb: i32) -> Option<i32> {
    if starts {
        return Some(lsb);
    }
    let low = previous_poc & (max_lsb - 1);
    let high = previous_poc.checked_sub(low)?;
    let msb = if lsb < low && low.checked_sub(lsb)? >= max_lsb / 2 {
        high.checked_add(max_lsb)?
    } else if lsb > low && lsb.checked_sub(low)? > max_lsb / 2 {
        high.checked_sub(max_lsb)?
    } else {
        high
    };
    msb.checked_add(lsb)
}

fn long_term_poc(poc: i32, max_lsb: i32, term: &LongTerm) -> Option<i32> {
    match term.msb_cycle {
        Some(cycle) => i32::try_from(cycle)
            .ok()
            .and_then(|c| c.checked_mul(max_lsb))
            .and_then(|shift| poc.checked_sub(shift))
            .and_then(|base| base.checked_sub(poc & (max_lsb - 1)))
            .and_then(|base| base.checked_add(term.poc_lsb.cast_signed())),
        None => Some(term.poc_lsb.cast_signed()),
    }
}

impl References {
    /// Takes in a picture's first slice, with `slots` of them to keep pictures
    /// in. None when no slot is free, which a stream within its sequence's own
    /// limits never does.
    pub fn picture(
        &mut self,
        header: &SliceHeader,
        log2_max_poc_lsb: u32,
        slots: usize,
    ) -> Option<PictureReferences> {
        if !(4..=16).contains(&log2_max_poc_lsb) {
            return None;
        }
        let starts = header.starts_sequence(!self.started);
        self.started = true;
        let max_lsb = 1_i32 << log2_max_poc_lsb;
        let poc = decode_poc(
            starts,
            self.previous_poc,
            header.poc_lsb.cast_signed(),
            max_lsb,
        )?;
        if starts {
            self.kept.clear();
        }
        let mut still = Vec::new();
        let mut missing = false;
        let mut find = |wanted: i32, long_term: bool, whole: bool, kept: &[Kept]| {
            kept.iter()
                .find(|picture| {
                    if whole {
                        picture.poc == wanted
                    } else {
                        picture.poc & (max_lsb - 1) == wanted
                    }
                })
                .map(|picture| {
                    still.push(Kept {
                        long_term,
                        ..*picture
                    });
                    picture.slot
                })
        };
        let mut long_term = Vec::new();
        for term in &header.long_term {
            let whole = term.msb_cycle.is_some();
            let slot = long_term_poc(poc, max_lsb, term)
                .and_then(|target| find(target, true, whole, &self.kept));
            if term.used {
                missing |= slot.is_none();
                long_term.push(slot);
            }
        }
        let mut side = |deltas: &[(i32, bool)], missing: &mut bool| {
            let mut slots = Vec::new();
            for (delta, used) in deltas {
                let slot = poc
                    .checked_add(*delta)
                    .and_then(|target| find(target, false, true, &self.kept));
                if *used {
                    *missing |= slot.is_none();
                    slots.push(slot);
                }
            }
            slots
        };
        let before = side(&header.set.before, &mut missing);
        let after = side(&header.set.after, &mut missing);
        let slot = (0..u8::try_from(slots).unwrap_or(u8::MAX))
            .find(|slot| !still.iter().any(|kept| kept.slot == *slot))?;
        let references = PictureReferences {
            poc,
            slot,
            before,
            after,
            long_term,
            kept: still.clone(),
            missing,
        };
        if !missing {
            self.kept = still;
            self.kept.push(Kept {
                slot,
                poc,
                long_term: false,
            });
            // RASL, RADL and sub-layer non-reference pictures do not set the base.
            let leading = (6..=9).contains(&header.nal_type);
            if header.temporal_id == 0 && header.is_reference() && !leading {
                self.previous_poc = poc;
            }
        }
        Some(references)
    }
}
