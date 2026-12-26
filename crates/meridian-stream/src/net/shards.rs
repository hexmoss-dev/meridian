//! A picture cut into shards that each fit a datagram, with enough recovery
//! shards that a few lost on the way can be worked out again.

use std::{
    collections::{BTreeMap, BTreeSet},
    time::Instant,
};

use reed_solomon_simd::{ReedSolomonDecoder, ReedSolomonEncoder};

use super::{
    DATAGRAM,
    wire::{Repair, ShardHeader},
};

const SEALING: usize = 1 + 8 + super::secure::TAG;
/// A picture's bytes in one shard of a datagram `datagram` long: even, as the
/// coding needs.
pub const fn shard_bytes(datagram: usize) -> usize {
    (datagram - SEALING - ShardHeader::SIZE) & !1
}

/// The most of a picture's bytes in one shard.
pub const SHARD_BYTES: usize = shard_bytes(DATAGRAM);
const MAX_SHARDS: usize = 32_000;
/// Pictures still coming at once: past this the oldest is hopeless anyway, and
/// memory is not the PC's to fill.
const MAX_COMING: usize = 64;
/// Aggregate shard payload bytes held across incomplete pictures.
const MAX_COMING_BYTES: usize = 64 * 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum ShardError {
    #[error("a picture of {0} bytes is too large to send")]
    TooLarge(usize),
    #[error("the coding failed: {0}")]
    Coding(#[from] reed_solomon_simd::Error),
}

/// The recovery shards that go with a picture's own: a `share` of them more,
/// and at least `least`, enough for a run of lost ones on a small picture.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Recovery {
    pub share: f32,
    pub least: usize,
}

/// How many shards a picture of `bytes` takes, and how many recovery shards
/// go with them.
pub fn counts(bytes: usize, recovery: Recovery, shard: usize) -> (usize, usize) {
    let originals = bytes.div_ceil(shard).max(1);
    let recovering = ((originals as f32 * recovery.share).ceil() as usize).max(recovery.least);
    (originals, recovering)
}

/// How long each of a picture's shards is, of `bytes` cut in as few shards
/// of at most `most` as hold it: as long as those few need, so that a small
/// picture and its recovery shards go in small datagrams, not each in one
/// as long as any.
fn fitted(bytes: usize, most: usize) -> usize {
    let originals = bytes.div_ceil(most).max(1);
    bytes.div_ceil(originals).next_multiple_of(2).clamp(2, most)
}

/// The bytes a picture of `bytes` goes in, with its `recovery` shards, each
/// shard at most `most` long in a datagram of its own.
pub fn sent_bytes(bytes: usize, recovery: Recovery, most: usize) -> usize {
    let (originals, recovering) = counts(bytes, recovery, most);
    originals
        .saturating_add(recovering)
        .saturating_mul(fitted(bytes, most).saturating_add(SEALING + ShardHeader::SIZE))
}

/// The bytes of a picture of `bytes` that got through, of which `came` of
/// its shards came: all it went in once enough came to make it whole, its
/// recovery shards coming after those, and only those that came of one
/// left short.
pub fn bytes_through(bytes: usize, came: u16, recovery: Recovery, most: usize) -> usize {
    let (originals, _) = counts(bytes, recovery, most);
    if usize::from(came) >= originals {
        sent_bytes(bytes, recovery, most)
    } else {
        usize::from(came)
            .saturating_mul(fitted(bytes, most).saturating_add(SEALING + ShardHeader::SIZE))
    }
}

/// The most bytes a picture can have and go, as [`sent_bytes`] counts, in
/// `budget`. One just over a whole number of shards can take less than one
/// just under, its shards each shorter, so every count of them is tried.
pub fn fitting(budget: usize, recovery: Recovery, most: usize) -> usize {
    if most == 0 {
        return 0;
    }
    let around = SEALING + ShardHeader::SIZE;
    let max_originals = (budget / most).saturating_add(1).min(MAX_SHARDS);
    (1..=max_originals)
        .filter_map(|originals| {
            let full = originals.checked_mul(most)?;
            let (_, recovering) = counts(full, recovery, most);
            let total = originals.checked_add(recovering)?;
            if total > MAX_SHARDS {
                return None;
            }
            let shard = (budget / total).saturating_sub(around) & !1;
            let bytes = originals.checked_mul(shard.min(most))?;
            // Fewer bytes go in fewer shards, as counted for another count.
            (originals == 1 || bytes > (originals - 1).checked_mul(most)?).then_some(bytes)
        })
        .max()
        .unwrap_or(0)
}

/// The shards of a picture, each at most `most` long: its own, then those
/// to recover them from.
///
/// # Errors
/// When it is too large to send.
pub fn cut(picture: &[u8], recovery: Recovery, most: usize) -> Result<Vec<Vec<u8>>, ShardError> {
    let (originals, recovering) = counts(picture.len(), recovery, most);
    let shard = fitted(picture.len(), most);
    if originals + recovering > MAX_SHARDS {
        return Err(ShardError::TooLarge(picture.len()));
    }
    let mut shards: Vec<Vec<u8>> = picture
        .chunks(shard)
        .map(|chunk| {
            let mut whole = vec![0; shard];
            whole[..chunk.len()].copy_from_slice(chunk);
            whole
        })
        .collect();
    if shards.is_empty() {
        shards.push(vec![0; shard]);
    }
    let mut encoder = ReedSolomonEncoder::new(originals, recovering, shard)?;
    for shard in &shards {
        encoder.add_original_shard(shard)?;
    }
    let result = encoder.encode()?;
    shards.extend(result.recovery_iter().map(<[u8]>::to_vec));
    Ok(shards)
}

struct Coming {
    refers_to: Option<u32>,
    refines: bool,
    bytes: usize,
    originals: usize,
    recovery: usize,
    shard: usize,
    told_us: u64,
    after_input: u32,
    first_sent_us: u64,
    shards: BTreeMap<u16, Vec<u8>>,
    first: Instant,
    last: Instant,
}

impl Coming {
    fn held_bytes(&self) -> usize {
        self.shards.len().saturating_mul(self.shard)
    }
}

/// A picture whole again.
#[derive(Debug)]
pub struct Whole {
    pub number: u32,
    pub refers_to: Option<u32>,
    pub refines: bool,
    pub bytes: Vec<u8>,
    pub told_us: u64,
    pub after_input: u32,
    pub first_sent_us: u64,
    pub first: Instant,
    pub last: Instant,
    /// How many of its shards came by the time it was whole.
    pub shards: u16,
}

/// How a picture still coming came so far.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Came {
    pub bytes: usize,
    pub first_sent_us: u64,
    pub first: Instant,
    pub last: Instant,
    pub shards: u16,
}

#[derive(Clone, Copy)]
struct Tally {
    sent: u16,
    came: u16,
}

/// Puts pictures together from the shards that arrive, in their order. What
/// has passed a picture lost is given up on by the caller, through `give_up`.
///
/// Shards are counted three ways: those lost on the way, the picture's own
/// among them that its recovery shards made up for, and those of pictures
/// given up on. A picture's shards keep their order nearly always, so how
/// many of them were lost is known once a picture two after it has started:
/// its last ones may have been lost too.
#[derive(Default)]
pub struct Assembler {
    coming: BTreeMap<u32, Coming>,
    coming_bytes: usize,
    finished: BTreeSet<u32>,
    tallies: BTreeMap<u32, Tally>,
    tallied_before: Option<u32>,
    next: Option<u32>,
    pub got: u64,
    pub lost: u64,
    pub repaired: u64,
    pub given_up: u64,
    /// Shards that came again, asked for.
    pub came_again: u64,
}

pub(crate) fn seq_before(a: u32, b: u32) -> bool {
    a.wrapping_sub(b).cast_signed() < 0
}

pub(crate) fn seq_after(a: u32, b: u32) -> bool {
    seq_before(b, a)
}

pub(crate) fn seq_cmp(a: u32, b: u32) -> std::cmp::Ordering {
    a.wrapping_sub(b).cast_signed().cmp(&0)
}

impl Assembler {
    /// Takes in a shard. A picture is whole once as many shards have come as it
    /// has of its own, whichever they are.
    ///
    /// # Errors
    /// When the coding fails on what came, which a genuine sender never causes.
    pub fn take(
        &mut self,
        header: &ShardHeader,
        bytes: &[u8],
        now: Instant,
    ) -> Result<Option<Whole>, ShardError> {
        let originals = usize::from(header.originals);
        let recovery = usize::from(header.recovery);
        let shard = bytes.len();
        let shape_is_sound = (2..=SHARD_BYTES).contains(&shard)
            && shard.is_multiple_of(2)
            && originals >= 1
            && originals + recovery <= MAX_SHARDS
            && usize::from(header.index) < originals + recovery
            && header.bytes as usize <= originals * shard
            && self.coming.get(&header.number).is_none_or(|coming| {
                coming.shard == shard
                    && coming.originals == originals
                    && coming.recovery == recovery
                    && coming.bytes == header.bytes as usize
            });
        if !shape_is_sound {
            return Ok(None);
        }
        self.got += 1;
        // Shards sent again would hide what was lost of the first sending,
        // and stretch how long the picture took to arrive.
        if header.again {
            self.came_again += 1;
        } else {
            self.tally(header.number, header.originals + header.recovery);
        }
        if self
            .next
            .is_some_and(|next| seq_before(header.number, next))
            || self.finished.contains(&header.number)
        {
            return Ok(None);
        }
        if !self.make_room(header.number, header.index, shard) {
            return Ok(None);
        }
        let coming = self.coming.entry(header.number).or_insert_with(|| Coming {
            refers_to: header.refers_to,
            refines: header.refines,
            bytes: header.bytes as usize,
            originals,
            recovery,
            shard,
            told_us: header.told_us,
            after_input: header.after_input,
            first_sent_us: header.sent_us,
            shards: BTreeMap::new(),
            first: now,
            last: now,
        });
        if !header.again {
            coming.last = now;
        }
        if let std::collections::btree_map::Entry::Vacant(slot) = coming.shards.entry(header.index)
        {
            slot.insert(bytes.to_vec());
            self.coming_bytes = self.coming_bytes.saturating_add(shard);
        }
        if coming.shards.len() < coming.originals {
            return Ok(None);
        }
        let Some(coming) = self.coming.remove(&header.number) else {
            return Ok(None);
        };
        self.coming_bytes = self.coming_bytes.saturating_sub(coming.held_bytes());
        let own = coming.shards.range(..header.originals).count();
        self.repaired += (coming.originals - own) as u64;
        self.finished.insert(header.number);
        while self.finished.len() > MAX_COMING {
            if let Some(oldest) = self.finished.iter().copied().min_by(|&a, &b| seq_cmp(a, b)) {
                self.finished.remove(&oldest);
            }
        }
        Ok(Some(Whole {
            number: header.number,
            refers_to: coming.refers_to,
            refines: coming.refines,
            told_us: coming.told_us,
            after_input: coming.after_input,
            first_sent_us: coming.first_sent_us,
            first: coming.first,
            last: coming.last,
            shards: u16::try_from(coming.shards.len()).unwrap_or(u16::MAX),
            bytes: restored(&coming)?,
        }))
    }

    fn make_room(&mut self, number: u32, index: u16, shard: usize) -> bool {
        let already_have = self
            .coming
            .get(&number)
            .is_some_and(|coming| coming.shards.contains_key(&index));
        if already_have {
            return true;
        }
        if !self.coming.contains_key(&number) && self.coming.len() >= MAX_COMING {
            self.pop_oldest_coming();
        }
        while self.coming_bytes.saturating_add(shard) > MAX_COMING_BYTES {
            if self
                .coming
                .keys()
                .copied()
                .min_by(|&a, &b| seq_cmp(a, b))
                .is_some_and(|oldest| seq_before(oldest, number))
            {
                self.pop_oldest_coming();
            } else {
                return false;
            }
        }
        true
    }

    fn pop_oldest_coming(&mut self) {
        if let Some(oldest) = self.coming.keys().copied().min_by(|&a, &b| seq_cmp(a, b))
            && let Some(dropped) = self.coming.remove(&oldest)
        {
            self.coming_bytes = self.coming_bytes.saturating_sub(dropped.held_bytes());
        }
    }

    fn tally(&mut self, number: u32, sent: u16) {
        if self
            .tallied_before
            .is_some_and(|before| seq_before(number, before))
        {
            return;
        }
        let tally = self
            .tallies
            .entry(number)
            .or_insert(Tally { sent, came: 0 });
        tally.came = tally.came.saturating_add(1).min(tally.sent);
        let cutoff = number.wrapping_sub(1);
        let before = match self.tallied_before {
            Some(prev) if seq_after(cutoff, prev) => cutoff,
            Some(prev) => prev,
            None => number,
        };
        self.tallied_before = Some(before);
        self.tallies.retain(|&n, tally| {
            if seq_before(n, before) {
                self.lost += u64::from(tally.sent - tally.came);
                false
            } else {
                true
            }
        });
    }

    /// As many of picture `number`'s shards as it is short of, of those not
    /// come, its own first: none when it is not coming, or it is short of
    /// more than can be asked for at once.
    pub fn missing(&self, number: u32) -> Option<Vec<u16>> {
        let coming = self.coming.get(&number)?;
        let short = coming.originals.checked_sub(coming.shards.len())?;
        if short == 0 || short > Repair::MOST {
            return None;
        }
        let all = u16::try_from(coming.originals + coming.recovery).ok()?;
        Some(
            (0..all)
                .filter(|index| !coming.shards.contains_key(index))
                .take(short)
                .collect(),
        )
    }

    /// When the newest shard of the oldest picture still coming arrived.
    pub fn oldest(&self) -> Option<(u32, Instant)> {
        self.coming
            .iter()
            .min_by(|(a, _), (b, _)| seq_cmp(**a, **b))
            .map(|(&number, coming)| (number, coming.last))
    }

    /// Stops waiting for pictures before `number`, counting what they were
    /// short of.
    pub fn give_up_before(&mut self, number: u32) {
        self.coming.retain(|&n, coming| {
            if seq_before(n, number) {
                self.given_up += (coming.originals - coming.shards.len()) as u64;
                false
            } else {
                true
            }
        });
        self.finished.retain(|&n| !seq_before(n, number));
        if self.next.is_none_or(|next| seq_after(number, next)) {
            self.next = Some(number);
        }
        self.coming_bytes = self.coming.values().map(Coming::held_bytes).sum();
    }

    /// Marks everything up to and including `number` as dealt with.
    /// How picture `number`, still coming, came so far.
    pub fn came(&self, number: u32) -> Option<Came> {
        let coming = self.coming.get(&number)?;
        Some(Came {
            bytes: coming.bytes,
            first_sent_us: coming.first_sent_us,
            first: coming.first,
            last: coming.last,
            shards: u16::try_from(coming.shards.len()).unwrap_or(u16::MAX),
        })
    }

    pub fn done_with(&mut self, number: u32) {
        self.give_up_before(number.wrapping_add(1));
    }
}

fn restored(coming: &Coming) -> Result<Vec<u8>, ShardError> {
    let originals = u16::try_from(coming.originals).unwrap_or(u16::MAX);
    let shard_bytes = coming.shard;
    let mut bytes = vec![0; coming.originals * shard_bytes];
    let mut lost = false;
    for index in 0..originals {
        match coming.shards.get(&index) {
            Some(shard) => {
                let at = usize::from(index) * shard_bytes;
                bytes[at..at + shard_bytes].copy_from_slice(shard);
            }
            None => lost = true,
        }
    }
    if lost {
        let mut decoder = ReedSolomonDecoder::new(coming.originals, coming.recovery, shard_bytes)?;
        for (index, shard) in &coming.shards {
            let index = usize::from(*index);
            if index < coming.originals {
                decoder.add_original_shard(index, shard)?;
            } else {
                decoder.add_recovery_shard(index - coming.originals, shard)?;
            }
        }
        let result = decoder.decode()?;
        for (index, shard) in result.restored_original_iter() {
            let at = index * shard_bytes;
            bytes[at..at + shard_bytes].copy_from_slice(shard);
        }
    }
    bytes.truncate(coming.bytes);
    Ok(bytes)
}

/// The header of each shard of a picture.
pub fn headers(
    number: u32,
    refers_to: Option<u32>,
    refines: bool,
    bytes: usize,
    told_us: u64,
    after_input: u32,
    (originals, recovery): (usize, usize),
) -> impl Iterator<Item = ShardHeader> {
    (0..originals + recovery).map(move |index| ShardHeader {
        number,
        refers_to,
        refines,
        again: false,
        bytes: bytes as u32,
        index: index as u16,
        originals: originals as u16,
        recovery: recovery as u16,
        told_us,
        sent_us: 0,
        after_input,
    })
}

#[cfg(test)]
mod tests;
