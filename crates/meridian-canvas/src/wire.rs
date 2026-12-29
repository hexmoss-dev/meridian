//! Edits written as bytes and read back, as the crate's documentation
//! spells them. Reading checks every value against [`crate::limits`], and
//! never allocates more than the bytes it reads could fill.

mod decode;
mod encode;

use crate::{Channel, limits};

pub use self::decode::Decoder;

/// Minimum `meridian_canvas_manager_v1` protocol version whose edit decoder
/// accepts every opcode this crate writes.
///
/// Existing opcode layouts stay backward-compatible so older clients keep
/// rendering on newer compositors. Add new visual features as new opcodes and
/// bump this constant so newer toolkits fall back to client-side drawing on
/// older compositors instead of sending unrecognized edits.
pub const WIRE_PROTOCOL_VERSION: u32 = 19;

const SIZE: u8 = 1;
const ROOT: u8 = 2;
const DESTROY: u8 = 3;
const CHILDREN: u8 = 4;
const ANIMATE: u8 = 5;
const GROUP: u8 = 16;
const RECTANGLE: u8 = 17;
const SHADOW: u8 = 18;
const GLASS: u8 = 19;
const TEXT: u8 = 20;
const ICON: u8 = 21;
const IMAGE: u8 = 22;
const PATH: u8 = 23;
const SPINNER: u8 = 24;
const SYNTHESIZED_TEXT: u8 = 25;
const GLASS_PANE: u8 = 26;
const RIM: u8 = 27;
const TINTED_IMAGE: u8 = 28;

const GLASS_AT_EDGE_BITS: [u8; 4] = [1 << 0, 1 << 1, 1 << 2, 1 << 3];
const GLASS_BEHIND_WINDOW_BIT: u8 = 1 << 4;
const GLASS_KNOWN_FLAGS: u8 = 0x1f;

/// Bytes that are not edits, or edits with values out of their bounds.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("at byte {offset}: {what}")]
pub struct Malformed {
    pub offset: usize,
    pub what: &'static str,
}

fn byte_of(channel: Channel) -> u8 {
    match channel {
        Channel::Translation => 0,
        Channel::Scale => 1,
        Channel::Opacity => 2,
        Channel::Bounds => 3,
        Channel::Color => 4,
        Channel::Turn => 5,
        Channel::Radii => 6,
        Channel::BorderColor => 7,
        Channel::BottomColor => 8,
        Channel::SuccessColor => 9,
        Channel::WarningColor => 10,
        Channel::ErrorColor => 11,
    }
}

fn bounds(channel: Channel, index: usize) -> (f32, f32, &'static str) {
    const COORDINATE: (f32, f32, &str) = (
        -limits::COORDINATE,
        limits::COORDINATE,
        "a coordinate is out of bounds",
    );
    match channel {
        Channel::Translation => COORDINATE,
        Channel::Scale => (0.0, limits::SCALE, "a scale is out of bounds"),
        Channel::Turn => (-limits::TURN, limits::TURN, "a turn is out of bounds"),
        Channel::Opacity
        | Channel::Color
        | Channel::BorderColor
        | Channel::BottomColor
        | Channel::SuccessColor
        | Channel::WarningColor
        | Channel::ErrorColor => (0.0, 1.0, "a share is not from 0 to 1"),
        Channel::Bounds if index < 2 => COORDINATE,
        Channel::Bounds => (0.0, limits::COORDINATE, "a length is out of bounds"),
        Channel::Radii => (0.0, limits::COORDINATE, "a radius is out of bounds"),
    }
}
