//! How bright each display in HDR gets at most, set in place of what its
//! EDID says, by identity, in the displays settings.

use meridian_config::{
    Store,
    groups::{Displays, HdrPeak},
};

use crate::layouts::Identity;

/// The peak set for the display, if one is.
pub fn peak_of(peaks: &[HdrPeak], identity: &Identity) -> Option<f64> {
    (peaks.iter())
        .find(|kept| kept.identity.same_as(identity))
        .map(|kept| kept.peak)
}

/// Keeps the display's peak, or none to go back to its EDID's. False when
/// it could not be kept.
pub fn save(identity: &Identity, peak: Option<f64>) -> bool {
    let kept = Store::desktop().update::<Displays>(|displays| {
        displays
            .hdr_peak
            .retain(|kept| !kept.identity.same_as(identity));
        if let Some(peak) = peak {
            displays.hdr_peak.push(HdrPeak {
                identity: identity.clone(),
                peak,
            });
        }
    });
    kept.inspect_err(|error| tracing::warn!("the display's HDR peak was not kept: {error}"))
        .is_ok()
}

#[cfg(test)]
mod tests;
