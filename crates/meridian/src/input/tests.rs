use calloop::EventLoop;

use super::*;
use crate::{
    config::{BackendKind, Config, SettingsSource},
    geometry::Size,
    outputs::Output,
    stream_session::Wanted,
};

fn headless_state() -> (EventLoop<'static, State>, State, Output) {
    let mut event_loop = EventLoop::try_new().expect("event loop");
    let config = Config {
        backend: BackendKind::Headless { outputs: 1 },
        output_size: Some(Size::from((64, 48))),
        settings: SettingsSource::Fixed,
        ..Config::default()
    };
    let state = State::new(&config, &mut event_loop, false).expect("headless state");
    let output = state.shell.outputs[0].clone();
    (event_loop, state, output)
}

#[test]
fn lid_open_wakes_dark_outputs_while_lid_close_leaves_them_dark() {
    let (_loop, mut state, output) = headless_state();
    state.set_lit(&output, false);
    assert!(!state.lit(&output));

    state.switch_input(Some(Switch::Lid), SwitchState::On);
    assert!(
        !state.lit(&output),
        "lid close should leave dark output off"
    );

    state.switch_input(Some(Switch::TabletMode), SwitchState::Off);
    assert!(
        !state.lit(&output),
        "tablet mode switch should leave dark output off"
    );

    state.switch_input(Some(Switch::Lid), SwitchState::Off);
    assert!(state.lit(&output), "lid open should wake dark output");
}

#[test]
fn lid_open_during_stream_wakes_pc_lock_without_lid_close_doing_so() {
    let (_loop, mut state, _output) = headless_state();
    state
        .take_session(Wanted {
            size: (1280, 720).into(),
            millihertz: 60_000,
            scale: 1.0,
        })
        .expect("stream session");

    state.switch_input(Some(Switch::Lid), SwitchState::On);
    assert!(
        !state
            .stream_session
            .as_ref()
            .expect("stream session")
            .awake(),
        "lid close should not wake PC lock"
    );

    state.switch_input(Some(Switch::Lid), SwitchState::Off);
    assert!(
        state
            .stream_session
            .as_ref()
            .expect("stream session")
            .awake(),
        "lid open should wake PC lock during stream"
    );
}

#[test]
fn keyboard_origin_tags_bluez_avrcp_devices() {
    assert_eq!(
        keyboard_origin("Headset (AVRCP)"),
        KeyOrigin::BluetoothAvrcp
    );
    assert_eq!(
        keyboard_origin("AT Translated Set 2 keyboard"),
        KeyOrigin::Local
    );
    assert_eq!(keyboard_origin("AVRCP"), KeyOrigin::Local);
}
