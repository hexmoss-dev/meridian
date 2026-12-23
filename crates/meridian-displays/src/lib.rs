//! How Meridian's displays are laid out and kept: the layouts kept for each
//! set of displays, how a new setup of them is worked out, a client that
//! sets them up, and the command that drives it.

pub mod arrangement;
pub mod client;
pub mod command;
pub mod eight_bit;
pub mod hdr_peak;
pub mod layouts;
mod protocols;

const BUILT_IN: [&str; 3] = ["eDP", "LVDS", "DSI"];

/// Whether the display on `connector`, as `eDP-1`, is built into the
/// computer.
pub fn is_built_in(connector: &str) -> bool {
    BUILT_IN.iter().any(|kind| connector.starts_with(kind))
}

/// Of the displays on `connectors`, the one that turns with the device and
/// is laid out as the device is: the built-in one, else the only one.
pub fn turning<'a>(connectors: &[&'a str]) -> Option<&'a str> {
    connectors
        .iter()
        .copied()
        .find(|connector| is_built_in(connector))
        .or(match connectors {
            [only] => Some(*only),
            _ => None,
        })
}

#[cfg(test)]
mod tests;
