use calloop::EventLoop;

use super::{Current, Described, describe};
use crate::{
    config::{BackendKind, Config, SettingsSource},
    geometry::{Size, Transform},
    outputs::Mode,
    state::State,
};

#[test]
fn a_display_is_described_by_make_and_model_or_else_its_connector() {
    assert_eq!(describe("Dell", "U2720Q", "DP-1"), "Dell U2720Q (DP-1)");
    assert_eq!(describe("", "Wide 27", "DP-2"), "Wide 27 (DP-2)");
    assert_eq!(describe("", "", "HEADLESS-1"), "HEADLESS-1");
}

#[test]
fn seamless_mode_discovery_advances_output_management_serial() {
    let mut event_loop = EventLoop::try_new().expect("event loop");
    let config = Config {
        backend: BackendKind::Headless { outputs: 1 },
        output_size: Some(Size::from((64, 48))),
        settings: SettingsSource::Fixed,
        ..Config::default()
    };
    let mut state = State::new(&config, &mut event_loop, false).expect("headless state");
    let output = state.shell.outputs[0].clone();
    let mode = Mode {
        size: (64, 48).into(),
        refresh: 120_000,
    };
    let make_described = |seamless_modes: Vec<i32>| Described {
        name: output.name(),
        description: output.name(),
        make: String::new(),
        model: String::new(),
        serial_number: String::new(),
        physical_size: (0, 0),
        modes: vec![mode],
        preferred: Some(mode),
        current: Some(Current {
            mode,
            position: (0, 0).into(),
            transform: Transform::Normal,
            scale: 1.0,
            variable_refresh_rate: false,
        }),
        seamless_modes,
    };

    state
        .output_management
        .publish(vec![(output.clone(), make_described(Vec::new()))]);
    let before = state.output_management.serial;

    state
        .output_management
        .publish(vec![(output.clone(), make_described(Vec::new()))]);
    assert_eq!(state.output_management.serial, before);

    state
        .output_management
        .publish(vec![(output.clone(), make_described(vec![60_000]))]);
    assert_eq!(state.output_management.serial, before.wrapping_add(1));

    state
        .output_management
        .publish(vec![(output.clone(), make_described(vec![60_000]))]);
    assert_eq!(state.output_management.serial, before.wrapping_add(1));
}
