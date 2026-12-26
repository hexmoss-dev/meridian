use super::{Mmco, SliceHeader, Sps};

/// One reference currently resident in the H.264 DPB.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeptRef {
    pub slot: u8,
    pub frame_num: u16,
    pub long_term_frame_idx: u16,
    pub poc: i32,
    pub long_term: bool,
}

/// DPB snapshot and assigned slot for decoding the current H.264 picture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PictureReferences {
    pub slot: u8,
    pub poc: i32,
    pub frame_num: u16,
    pub long_term_frame_idx: u16,
    pub is_idr: bool,
    pub is_reference: bool,
    pub is_intra: bool,
    pub long_term: bool,
    pub missing: bool,
    /// References active in the DPB while decoding this picture.
    pub kept: Vec<KeptRef>,
}

/// Tracks H.264 POC state and DPB slots across frames.
#[derive(Default)]
pub struct References {
    kept: Vec<KeptRef>,
    started: bool,
    prev_ref_frame_num: u32,
    prev_poc_msb: i32,
    prev_poc_lsb: i32,
    prev_frame_num: u32,
    prev_frame_num_offset: i32,
    max_long_term_frame_idx: Option<u32>,
}

impl References {
    /// Computes POC, chooses a free DPB slot, snapshots active references for the
    /// current decode command, and applies post-decode DPB marking.
    pub fn picture(
        &mut self,
        header: &SliceHeader,
        sps: &Sps,
        slot_count: usize,
    ) -> Option<PictureReferences> {
        let max_frame_num = 1i32 << (u32::from(sps.log2_max_frame_num_minus4) + 4);
        let expected_frame_num = (self.prev_ref_frame_num + 1) % max_frame_num.cast_unsigned();
        let missing = !header.is_idr
            && !header.is_intra()
            && (self.kept.is_empty()
                || (self.started
                    && !sps.gaps_in_frame_num_allowed
                    && u32::from(header.frame_num) != expected_frame_num));
        if missing {
            return Some(PictureReferences {
                slot: 0,
                poc: self.prev_poc_msb.wrapping_add(self.prev_poc_lsb),
                frame_num: header.frame_num,
                long_term_frame_idx: 0,
                is_idr: false,
                is_reference: header.is_reference(),
                is_intra: false,
                long_term: false,
                missing: true,
                kept: self.kept.clone(),
            });
        }

        let poc = self.compute_poc(header, sps, max_frame_num);

        // An IDR clears prior references before decoding this picture.
        if header.is_idr {
            self.kept.clear();
            self.started = true;
            self.prev_ref_frame_num = 0;
            self.max_long_term_frame_idx = header.long_term_reference_flag.then_some(0);
        }

        // Pick a DPB slot not currently occupied by an active reference; if all
        // slots are occupied, evict before snapshotting `active_refs` so the
        // setup slot never collides with an active reference slot.
        let slot = (0..slot_count)
            .find(|&candidate| {
                !self
                    .kept
                    .iter()
                    .any(|entry| usize::from(entry.slot) == candidate)
            })
            .or_else(|| {
                self.evict_oldest_short_term(i32::from(header.frame_num), max_frame_num)
                    .map(usize::from)
            })? as u8;

        let active_refs = self.kept.clone();
        let (current_long_term, current_lt_idx) = if header.is_reference() {
            let marked = self.mark_reference(header, sps, slot, poc, max_frame_num);
            self.started = true;
            self.prev_ref_frame_num = if header.has_mmco5() {
                0
            } else {
                u32::from(header.frame_num)
            };
            marked
        } else {
            (false, 0)
        };
        self.update_poc_state(header, sps, poc);

        Some(PictureReferences {
            slot,
            poc,
            frame_num: header.frame_num,
            long_term_frame_idx: current_lt_idx,
            is_idr: header.is_idr,
            is_reference: header.is_reference(),
            is_intra: header.is_intra(),
            long_term: current_long_term,
            missing: false,
            kept: active_refs,
        })
    }

    fn mark_reference(
        &mut self,
        header: &SliceHeader,
        sps: &Sps,
        slot: u8,
        poc: i32,
        max_frame_num: i32,
    ) -> (bool, u16) {
        let mut current_long_term = false;
        let mut current_lt_idx = 0u16;
        if header.is_idr {
            current_long_term = header.long_term_reference_flag;
        } else if !header.mmco.is_empty() {
            for &op in &header.mmco {
                self.apply_mmco(
                    op,
                    header.frame_num,
                    max_frame_num,
                    &mut current_long_term,
                    &mut current_lt_idx,
                );
            }
        } else {
            let max_refs = usize::from(sps.max_num_ref_frames).max(1);
            while self.kept.len() >= max_refs
                && self
                    .evict_oldest_short_term(i32::from(header.frame_num), max_frame_num)
                    .is_some()
            {}
        }
        let stored_poc = if header.has_mmco5() { 0 } else { poc };
        let stored_frame_num = if header.has_mmco5() {
            0
        } else {
            header.frame_num
        };
        self.kept.retain(|r| r.slot != slot);
        self.kept.push(KeptRef {
            slot,
            frame_num: stored_frame_num,
            long_term_frame_idx: current_lt_idx,
            poc: stored_poc,
            long_term: current_long_term,
        });
        (current_long_term, current_lt_idx)
    }

    fn drop_long_term(&mut self, index: u32) {
        self.kept
            .retain(|r| !r.long_term || u32::from(r.long_term_frame_idx) != index);
    }

    fn assign_long_term(&mut self, target: u16, long_term_frame_idx: u32) {
        self.drop_long_term(long_term_frame_idx);
        if let Some(entry) = self
            .kept
            .iter_mut()
            .find(|r| !r.long_term && r.frame_num == target)
        {
            entry.long_term = true;
            entry.long_term_frame_idx = long_term_frame_idx as u16;
        }
    }

    fn apply_mmco(
        &mut self,
        op: Mmco,
        frame_num: u16,
        max_frame_num: i32,
        current_long_term: &mut bool,
        current_lt_idx: &mut u16,
    ) {
        let short_term_target = |diff: u32| -> u16 {
            (i64::from(frame_num) - (i64::from(diff) + 1)).rem_euclid(i64::from(max_frame_num))
                as u16
        };
        match op {
            Mmco::UnusedShortTerm {
                difference_of_pic_nums_minus1,
            } => {
                let target = short_term_target(difference_of_pic_nums_minus1);
                self.kept.retain(|r| r.long_term || r.frame_num != target);
            }
            Mmco::UnusedLongTerm { long_term_pic_num } => self.drop_long_term(long_term_pic_num),
            Mmco::AssignLongTerm {
                difference_of_pic_nums_minus1,
                long_term_frame_idx,
            } => self.assign_long_term(
                short_term_target(difference_of_pic_nums_minus1),
                long_term_frame_idx,
            ),
            Mmco::MaxLongTerm {
                max_long_term_frame_idx_plus1,
            } => {
                self.max_long_term_frame_idx = max_long_term_frame_idx_plus1.checked_sub(1);
                self.kept.retain(|r| {
                    !r.long_term
                        || self
                            .max_long_term_frame_idx
                            .is_some_and(|max| u32::from(r.long_term_frame_idx) <= max)
                });
            }
            Mmco::ClearAll => {
                self.kept.clear();
                self.max_long_term_frame_idx = None;
            }
            Mmco::MarkCurrentLongTerm {
                long_term_frame_idx,
            } => {
                self.drop_long_term(long_term_frame_idx);
                *current_long_term = true;
                *current_lt_idx = long_term_frame_idx as u16;
            }
        }
    }

    fn update_poc_state(&mut self, header: &SliceHeader, sps: &Sps, poc: i32) {
        if header.has_mmco5() {
            self.prev_poc_msb = 0;
            self.prev_poc_lsb = 0;
            self.prev_frame_num = 0;
            self.prev_frame_num_offset = 0;
            return;
        }
        if header.is_reference() && sps.pic_order_cnt_type == 0 {
            let max_poc_lsb = 1i32 << (u32::from(sps.log2_max_pic_order_cnt_lsb_minus4) + 4);
            self.prev_poc_lsb = header.pic_order_cnt_lsb.cast_signed() % max_poc_lsb;
            self.prev_poc_msb = poc.wrapping_sub(self.prev_poc_lsb);
        }
        self.prev_frame_num = u32::from(header.frame_num);
    }

    fn next_frame_num_offset(&mut self, frame_num: u16, max_frame_num: i32) -> i32 {
        let offset = if u32::from(frame_num) < self.prev_frame_num {
            self.prev_frame_num_offset.wrapping_add(max_frame_num)
        } else {
            self.prev_frame_num_offset
        };
        self.prev_frame_num_offset = offset;
        offset
    }

    fn compute_poc(&mut self, header: &SliceHeader, sps: &Sps, max_frame_num: i32) -> i32 {
        if header.is_idr {
            self.prev_poc_msb = 0;
            self.prev_poc_lsb = 0;
            self.prev_frame_num = 0;
            self.prev_frame_num_offset = 0;
            return 0;
        }
        match sps.pic_order_cnt_type {
            0 => {
                let max_poc_lsb = 1i32 << (u32::from(sps.log2_max_pic_order_cnt_lsb_minus4) + 4);
                let lsb = header.pic_order_cnt_lsb.cast_signed();
                let msb = if lsb < self.prev_poc_lsb && (self.prev_poc_lsb - lsb) >= max_poc_lsb / 2
                {
                    self.prev_poc_msb.wrapping_add(max_poc_lsb)
                } else if lsb > self.prev_poc_lsb && (lsb - self.prev_poc_lsb) > max_poc_lsb / 2 {
                    self.prev_poc_msb.wrapping_sub(max_poc_lsb)
                } else {
                    self.prev_poc_msb
                };
                msb.wrapping_add(lsb)
            }
            1 => {
                let frame_num_offset = self.next_frame_num_offset(header.frame_num, max_frame_num);
                compute_poc_type1(header, sps, frame_num_offset)
            }
            _ => {
                let frame_num_offset = self.next_frame_num_offset(header.frame_num, max_frame_num);
                let abs_frame_num = frame_num_offset.wrapping_add(i32::from(header.frame_num));
                if header.is_reference() {
                    abs_frame_num.wrapping_mul(2)
                } else {
                    abs_frame_num.wrapping_mul(2).wrapping_sub(1)
                }
            }
        }
    }

    fn evict_oldest_short_term(
        &mut self,
        current_frame_num: i32,
        max_frame_num: i32,
    ) -> Option<u8> {
        let idx = self
            .kept
            .iter()
            .enumerate()
            .filter(|(_, entry)| !entry.long_term)
            .min_by_key(|(_, entry)| {
                let f = i32::from(entry.frame_num);
                if f > current_frame_num {
                    f - max_frame_num
                } else {
                    f
                }
            })
            .map(|(i, _)| i)?;
        Some(self.kept.remove(idx).slot)
    }
}

fn compute_poc_type1(header: &SliceHeader, sps: &Sps, frame_num_offset: i32) -> i32 {
    let abs_frame_num = if sps.offset_for_ref_frame.is_empty() {
        0
    } else {
        let mut n = frame_num_offset.wrapping_add(i32::from(header.frame_num));
        if !header.is_reference() && n > 0 {
            n -= 1;
        }
        n
    };
    let expected = if abs_frame_num > 0 && !sps.offset_for_ref_frame.is_empty() {
        let cycle_len = i32::try_from(sps.offset_for_ref_frame.len()).unwrap_or(1);
        let cycle_sum = sps
            .offset_for_ref_frame
            .iter()
            .fold(0i32, |acc, &v| acc.wrapping_add(v));
        let cycles = (abs_frame_num - 1) / cycle_len;
        let in_cycle = ((abs_frame_num - 1) % cycle_len) as usize;
        let partial = sps.offset_for_ref_frame[..=in_cycle]
            .iter()
            .fold(0i32, |acc, &v| acc.wrapping_add(v));
        cycles.wrapping_mul(cycle_sum).wrapping_add(partial)
    } else {
        0
    };
    let expected = if header.is_reference() {
        expected
    } else {
        expected.wrapping_add(sps.offset_for_non_ref_pic)
    };
    expected.wrapping_add(header.delta_pic_order_cnt[0])
}
