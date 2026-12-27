//! Messages that must arrive, in order, one at a time: there are few of them
//! and each is short, so one waits for the last to be heard.

use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

use zeroize::Zeroizing;

use super::wire::{self, Message, Reader};

const AGAIN_AFTER: Duration = Duration::from_millis(100);
/// Caps queued urgent control messages when a peer stops acknowledging.
const MAX_WAITING: usize = 64;
/// Caps queued cursor shape chunks and visibility updates when a peer stops
/// acknowledging.
const MAX_BULK: usize = 256;
/// Caps total bytes queued in `waiting` so large control payloads cannot grow
/// memory unboundedly.
const MAX_WAITING_BYTES: usize = 64 * 1024;
/// Caps total bytes queued in `bulk` (~256 MTU-sized cursor shape chunks).
const MAX_BULK_BYTES: usize = 512 * 1024;

#[derive(Default)]
struct BoundedQueue {
    entries: VecDeque<Zeroizing<Vec<u8>>>,
    bytes: usize,
}

impl BoundedQueue {
    fn push_back(&mut self, entry: Zeroizing<Vec<u8>>, max_len: usize, max_bytes: usize) -> bool {
        if self.entries.len() >= max_len {
            return false;
        }
        let Some(next_bytes) = self.bytes.checked_add(entry.len()) else {
            return false;
        };
        if next_bytes > max_bytes {
            return false;
        }
        self.bytes = next_bytes;
        self.entries.push_back(entry);
        true
    }

    fn push_back_all(
        &mut self,
        entries: Vec<Zeroizing<Vec<u8>>>,
        max_len: usize,
        max_bytes: usize,
    ) -> bool {
        let Some(next_len) = self.entries.len().checked_add(entries.len()) else {
            return false;
        };
        if next_len > max_len {
            return false;
        }
        let mut next_bytes = self.bytes;
        for entry in &entries {
            let Some(total) = next_bytes.checked_add(entry.len()) else {
                return false;
            };
            if total > max_bytes {
                return false;
            }
            next_bytes = total;
        }
        self.bytes = next_bytes;
        self.entries.extend(entries);
        true
    }

    fn push_front_evicting(
        &mut self,
        entry: Zeroizing<Vec<u8>>,
        max_len: usize,
        max_bytes: usize,
    ) -> bool {
        if entry.len() > max_bytes {
            return false;
        }
        while self.entries.len() >= max_len
            || self
                .bytes
                .checked_add(entry.len())
                .is_none_or(|total| total > max_bytes)
        {
            let Some(dropped) = self.entries.pop_back() else {
                return false;
            };
            self.bytes = self.bytes.saturating_sub(dropped.len());
        }
        self.bytes += entry.len();
        self.entries.push_front(entry);
        true
    }

    fn pop_front(&mut self) -> Option<Zeroizing<Vec<u8>>> {
        let entry = self.entries.pop_front()?;
        self.bytes = self.bytes.saturating_sub(entry.len());
        Some(entry)
    }

    fn clear(&mut self) {
        self.entries.clear();
        self.bytes = 0;
    }

    fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

#[derive(Default)]
pub struct Control {
    sent: u32,
    heard: u32,
    waiting: BoundedQueue,
    /// Cursor shape transfers, kept ordered with each other without stalling
    /// urgent control messages.
    bulk: BoundedQueue,
    out: Option<(Zeroizing<Vec<u8>>, Option<Instant>)>,
    owe_answer: bool,
}

impl Control {
    pub fn send(&mut self, message: &Message) {
        let bytes = message.to_bytes();
        let queued = match message {
            Message::Shape { .. } | Message::ShowShape(_) | Message::HideShape => {
                self.bulk.push_back(bytes, MAX_BULK, MAX_BULK_BYTES)
            }
            Message::Bye(_) => {
                self.waiting
                    .push_front_evicting(bytes, MAX_WAITING, MAX_WAITING_BYTES)
            }
            _ => self
                .waiting
                .push_back(bytes, MAX_WAITING, MAX_WAITING_BYTES),
        };
        if !queued {
            tracing::debug!("control queue full; dropping {message:?}");
        }
    }

    pub fn close(&mut self, why: String) {
        self.waiting.clear();
        self.bulk.clear();
        self.send(&Message::Bye(why));
    }

    /// Enqueues a bulk batch atomically so multi-part messages either all fit
    /// or leave the bulk queue untouched.
    pub fn send_bulk_all(&mut self, messages: &[Message]) -> bool {
        let encoded: Vec<Zeroizing<Vec<u8>>> = messages.iter().map(Message::to_bytes).collect();
        let queued = self.bulk.push_back_all(encoded, MAX_BULK, MAX_BULK_BYTES);
        if !queued {
            tracing::debug!(
                count = messages.len(),
                "control bulk queue full; dropping message batch"
            );
        }
        queued
    }

    /// Takes in what came in a sealed datagram: a message new to it, if any.
    pub fn heard(&mut self, plain: &[u8]) -> Option<Message> {
        let mut reader = Reader(plain);
        if reader.u8()? != wire::CONTROL {
            return None;
        }
        let sequence = reader.u32()?;
        let answered = reader.u32()?;
        if answered == self.sent && self.out.is_some() {
            self.out = None;
        }
        if sequence == 0 {
            return None;
        }
        self.owe_answer = true;
        if sequence != self.heard + 1 {
            return None;
        }
        self.heard = sequence;
        Message::read(reader.0)
    }

    /// What to send now, if anything is due: a message going or going again,
    /// or word of what was heard.
    pub fn due(&mut self, now: Instant) -> Option<Zeroizing<Vec<u8>>> {
        if self.out.is_none()
            && let Some(next) = self.waiting.pop_front().or_else(|| self.bulk.pop_front())
        {
            self.sent += 1;
            self.out = Some((next, None));
        }
        let mut out = Zeroizing::new(Vec::with_capacity(64));
        out.push(wire::CONTROL);
        match &mut self.out {
            Some((bytes, went)) if went.is_none_or(|went| now - went >= AGAIN_AFTER) => {
                *went = Some(now);
                out.extend_from_slice(&self.sent.to_le_bytes());
                out.extend_from_slice(&self.heard.to_le_bytes());
                out.extend_from_slice(bytes);
            }
            _ if self.owe_answer => {
                out.extend_from_slice(&0_u32.to_le_bytes());
                out.extend_from_slice(&self.heard.to_le_bytes());
            }
            _ => return None,
        }
        self.owe_answer = false;
        Some(out)
    }

    /// When [`Self::due`] has something to send next, if it will have.
    pub fn due_at(&self, now: Instant) -> Option<Instant> {
        match &self.out {
            Some((_, Some(went))) => Some(*went + AGAIN_AFTER),
            Some((_, None)) => Some(now),
            None if self.owe_answer || !self.waiting.is_empty() || !self.bulk.is_empty() => {
                Some(now)
            }
            None => None,
        }
    }

    /// Whether everything said has been heard.
    pub fn is_settled(&self) -> bool {
        self.out.is_none() && self.waiting.is_empty() && self.bulk.is_empty()
    }
}

#[cfg(test)]
mod tests;
