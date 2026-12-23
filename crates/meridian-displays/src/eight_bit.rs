//! The displays held to 8 bits a color channel though they could show 10,
//! by identity, in the displays settings. Kept for a display wherever it
//! is plugged in, apart from the layouts.

use meridian_config::{Store, groups::Displays};

use crate::layouts::Identity;

/// Whether the display is among those held to 8 bits.
pub fn is_held(held: &[Identity], identity: &Identity) -> bool {
    held.iter().any(|kept| kept.same_as(identity))
}

/// Keeps whether each display shows 10 bits. False when it could not be
/// kept.
pub fn save(ten_bit: &[(Identity, bool)]) -> bool {
    let kept = Store::desktop().update::<Displays>(|displays| {
        for (identity, on) in ten_bit {
            displays.eight_bit.retain(|kept| !kept.same_as(identity));
            if !on {
                displays.eight_bit.push(identity.clone());
            }
        }
    });
    kept.inspect_err(|error| tracing::warn!("the displays' bits were not kept: {error}"))
        .is_ok()
}

#[cfg(test)]
mod tests;
