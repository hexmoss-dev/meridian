use std::{cell::Cell, collections::VecDeque, os::fd::OwnedFd, rc::Rc};

use rustix::{fs::OFlags, io::Errno};
use zeroize::Zeroizing;

const CHUNK: usize = 4096;
/// How much of a paste is read per loop wake before yielding back to the
/// loop: one Linux default pipe buffer keeps normal pastes in a single turn
/// while preventing a non-stop sender from starving input.
const MAX_PER_WAKE: usize = 64 * 1024;
// Matches the 64 MiB encoded image limit so clipboard screenshots fit while
// bounding memory against a peer that streams indefinitely.
pub(super) const MAX_RECEIVED_BYTES: usize = 64 * 1024 * 1024;
// Caps simultaneous in-flight clipboard pipe reads so concurrent text/image/file
// queries do not cancel each other while preventing unbounded fd retention.
pub(super) const MAX_CONCURRENT_READS: usize = 16;

pub(super) struct ActiveRead {
    pub(super) done: Rc<Cell<bool>>,
    pub(super) _source: meridian_loop::Source,
}

pub(super) fn push_active_read(
    queue: &mut VecDeque<ActiveRead>,
    reading: Option<ActiveRead>,
) -> Vec<ActiveRead> {
    let mut dropped = Vec::new();
    let mut kept = VecDeque::with_capacity(queue.len() + usize::from(reading.is_some()));
    for active in queue.drain(..) {
        if active.done.get() {
            dropped.push(active);
        } else {
            kept.push_back(active);
        }
    }
    if let Some(reading) = reading {
        while kept.len() >= MAX_CONCURRENT_READS {
            if let Some(oldest) = kept.pop_front() {
                dropped.push(oldest);
            }
        }
        kept.push_back(reading);
    }
    *queue = kept;
    dropped
}

struct PendingRead<F: FnOnce(Option<&[u8]>)> {
    done: Option<F>,
}

impl<F: FnOnce(Option<&[u8]>)> PendingRead<F> {
    fn new(done: F) -> Self {
        Self { done: Some(done) }
    }

    fn finish(&mut self, bytes: Option<&[u8]>) {
        if let Some(done) = self.done.take() {
            done(bytes);
        }
    }
}

impl<F: FnOnce(Option<&[u8]>)> Drop for PendingRead<F> {
    fn drop(&mut self) {
        self.finish(None);
    }
}

pub(super) fn read_pipe(
    read: OwnedFd,
    name: &str,
    max_bytes: usize,
    done: impl FnOnce(Option<&[u8]>) + 'static,
) -> Option<meridian_loop::Source> {
    let mut pending = PendingRead::new(done);
    // Only this end: the other is the app's that offers it.
    if let Err(error) = rustix::fs::fcntl_setfl(&read, OFlags::NONBLOCK) {
        tracing::warn!("cannot read a {name} as it comes: {error}");
        return None;
    }
    let waited = match read.try_clone() {
        Ok(waited) => waited,
        Err(error) => {
            tracing::warn!("cannot read a {name} as it comes: {error}");
            return None;
        }
    };
    let mut taken = Zeroizing::new(Vec::new());
    let name = name.to_owned();
    let source = meridian_loop::readable(waited, move || {
        let mut chunk = Zeroizing::new([0; CHUNK]);
        let mut read_this_wake = 0;
        let read_out = loop {
            match rustix::io::read(&read, &mut chunk[..]) {
                Ok(0) => break true,
                Ok(count) => {
                    if !append_bounded(&mut taken, &chunk[..count], max_bytes) {
                        tracing::warn!("{name} exceeded the {max_bytes}-byte limit");
                        break false;
                    }
                    read_this_wake += count;
                    if read_this_wake >= MAX_PER_WAKE {
                        return true;
                    }
                }
                Err(Errno::AGAIN) => return true,
                Err(Errno::INTR) => {}
                Err(error) => {
                    tracing::warn!("cannot read the {name}: {error}");
                    break false;
                }
            }
        };
        pending.finish(read_out.then_some(&taken[..]));
        false
    });
    source
        .inspect_err(|error| tracing::warn!("cannot read a paste as it comes: {error}"))
        .ok()
}

pub(super) fn append_bounded(pasted: &mut Zeroizing<Vec<u8>>, bytes: &[u8], limit: usize) -> bool {
    let Some(needed) = pasted.len().checked_add(bytes.len()) else {
        return false;
    };
    if needed > limit {
        return false;
    }
    if pasted.capacity() - pasted.len() < bytes.len() {
        let capacity = needed
            .checked_next_power_of_two()
            .map_or(limit, |grown| grown.min(limit));
        let mut grown = Zeroizing::new(Vec::with_capacity(capacity));
        grown.extend_from_slice(pasted);
        *pasted = grown;
    }
    pasted.extend_from_slice(bytes);
    true
}
