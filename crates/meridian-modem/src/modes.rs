//! Which generations of network a modem may use.

/// A generation of mobile network.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Generation {
    Second,
    Third,
    Fourth,
    Fifth,
}

/// `MMModemMode`'s bits, the newest first. Circuit-switched GSM counts as
/// the second generation.
const GENERATIONS: [(u32, Generation); 4] = [
    (1 << 4, Generation::Fifth),
    (1 << 3, Generation::Fourth),
    (1 << 2, Generation::Third),
    (1 << 1 | 1 << 0, Generation::Second),
];
const ANY: u32 = u32::MAX;

/// The generations a modem may use and the one it would rather, as
/// `ModemManager` tells them and takes them back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Modes {
    allowed: u32,
    preferred: u32,
}

impl Modes {
    pub(crate) fn from_raw((allowed, preferred): (u32, u32)) -> Self {
        Self { allowed, preferred }
    }

    pub(crate) fn raw(self) -> (u32, u32) {
        (self.allowed, self.preferred)
    }

    /// The newest generation among them: none for a modem that only says it
    /// may use any.
    pub fn newest(self) -> Option<Generation> {
        if self.allowed == ANY {
            return None;
        }
        GENERATIONS
            .iter()
            .find(|(bits, _)| self.allowed & bits != 0)
            .map(|&(_, generation)| generation)
    }
}

pub(crate) fn up_to(supported: &[(u32, u32)]) -> Vec<Modes> {
    GENERATIONS
        .iter()
        .filter_map(|&(bits, generation)| {
            supported
                .iter()
                .map(|&raw| Modes::from_raw(raw))
                .filter(|modes| modes.newest() == Some(generation))
                .max_by_key(|modes| {
                    (
                        modes.allowed.count_ones(),
                        modes.preferred & bits != 0,
                        modes.preferred == 0,
                    )
                })
        })
        .collect()
}

#[cfg(test)]
mod tests;
