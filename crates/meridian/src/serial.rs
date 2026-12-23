//! Serials: the numbers events are sent with, by which clients name the
//! event a request answers.

use std::sync::atomic::{AtomicU32, Ordering};

static NEXT: AtomicU32 = AtomicU32::new(1);

/// A serial, which wraps around after `u32::MAX`, skipping 0.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct Serial(u32);

impl Serial {
    /// A serial no event was sent with before.
    pub fn next() -> Self {
        taken(&NEXT)
    }

    /// Whether it came with `other` or later, for serials less than half
    /// their range apart.
    pub fn is_no_older_than(self, other: Self) -> bool {
        self.0.wrapping_sub(other.0) < 1 << 31
    }
}

fn taken(next: &AtomicU32) -> Serial {
    loop {
        let serial = next.fetch_add(1, Ordering::Relaxed);
        if serial != 0 {
            return Serial(serial);
        }
    }
}

impl From<u32> for Serial {
    fn from(serial: u32) -> Self {
        Self(serial)
    }
}

impl From<Serial> for u32 {
    fn from(serial: Serial) -> Self {
        serial.0
    }
}

#[cfg(test)]
mod tests;
