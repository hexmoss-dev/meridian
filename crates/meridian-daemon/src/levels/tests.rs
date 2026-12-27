use pipewire::keys;

use super::{accumulate_chunk, level, meter_properties};

#[test]
fn meter_properties_marks_streams_as_monitors() {
    let output = meter_properties(true);
    assert_eq!(output.get(*keys::STREAM_MONITOR), Some("true"));
    assert_eq!(output.get(*keys::NODE_PASSIVE), Some("true"));

    let input = meter_properties(false);
    assert_eq!(input.get(*keys::STREAM_MONITOR), Some("true"));
    assert_eq!(input.get(*keys::NODE_PASSIVE), None);
}

#[test]
fn levels_go_by_decibels() {
    assert!(level((0.0, 0)).abs() < 1e-9);
    assert!(level((0.0, 480)).abs() < 1e-9);
    assert!((level((480.0, 480)) - 1.0).abs() < 1e-9);
    // 30 dB down, half way.
    assert!((level((0.001 * 480.0, 480)) - 0.5).abs() < 1e-9);
    assert!(level((1e-9 * 480.0, 480)).abs() < 1e-9);
}

#[test]
fn accumulate_chunk_respects_offset_and_bounds() {
    let mut bytes = Vec::new();
    for sample in [0.0f32, 0.0, 1.0, 1.0] {
        bytes.extend_from_slice(&sample.to_le_bytes());
    }
    let heard = accumulate_chunk((0.0, 0), &bytes, 8, 8);
    assert_eq!(heard.1, 2);
    assert!((level(heard) - 1.0).abs() < 1e-9);

    assert_eq!(accumulate_chunk((0.0, 0), &bytes, 64, 8), (0.0, 0));
    assert_eq!(accumulate_chunk((0.0, 0), &bytes, u32::MAX, 16), (0.0, 0));
    let tail = accumulate_chunk((0.0, 0), &bytes, 12, 64);
    assert_eq!(tail.1, 1);
    assert!((level(tail) - 1.0).abs() < 1e-9);
}

#[test]
fn accumulate_chunk_and_level_ignore_non_finite_samples() {
    let mut bytes = Vec::new();
    for sample in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 0.5_f32] {
        bytes.extend_from_slice(&sample.to_le_bytes());
    }
    let heard = accumulate_chunk((0.0, 0), &bytes, 0, bytes.len() as u32);
    assert_eq!(heard.1, 1);
    let value = level(heard);
    assert!(
        value.is_finite() && (0.0..=1.0).contains(&value) && value > 0.5,
        "expected finite audible level from 0.5 sample, got {value}"
    );
    assert_eq!(level((f64::NAN, 1)), 0.0);
    assert_eq!(level((f64::INFINITY, 1)), 0.0);
}
