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
            .runtime
            .stream_session
            .as_ref()
            .expect("stream session")
            .awake(),
        "lid close should not wake PC lock"
    );

    state.switch_input(Some(Switch::Lid), SwitchState::Off);
    assert!(
        state
            .runtime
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
    let truncated_avrcp = format!("{} (AVRCP", "a".repeat(72));
    assert_eq!(truncated_avrcp.len(), 79);
    assert_eq!(keyboard_origin(&truncated_avrcp), KeyOrigin::BluetoothAvrcp);
    let truncated_avrc = format!("{} (AVRC", "a".repeat(73));
    assert_eq!(truncated_avrc.len(), 79);
    assert_eq!(keyboard_origin(&truncated_avrc), KeyOrigin::BluetoothAvrcp);
    let truncated_avr = format!("{} (AVR", "a".repeat(74));
    assert_eq!(truncated_avr.len(), 79);
    assert_eq!(keyboard_origin(&truncated_avr), KeyOrigin::BluetoothAvrcp);
    let ambiguous_truncation = format!("{} (A", "a".repeat(76));
    assert_eq!(ambiguous_truncation.len(), 79);
    assert_eq!(keyboard_origin(&ambiguous_truncation), KeyOrigin::Local);
    assert_eq!(keyboard_origin("Headset (AVRCP"), KeyOrigin::Local);
    assert_eq!(
        keyboard_origin("AT Translated Set 2 keyboard"),
        KeyOrigin::Local
    );
    assert_eq!(keyboard_origin("AVRCP"), KeyOrigin::Local);
}

#[test]
fn rotated_exact_bezel_touches_stay_inside_output_bounds() {
    use crate::geometry::Transform;

    let (_loop, state, output) = headless_state();
    for transform in [Transform::_90, Transform::_180, Transform::_270] {
        output.change_current_state(None, Some(transform), None, None);
        let area = output_area(&output).to_f64();
        for across in [(0.0, 0.5), (0.5, 0.0), (1.0, 0.5), (0.5, 1.0), (0.0, 0.0)] {
            let at = state.touched_at(across).expect("touched point");
            assert!(
                area.contains(at),
                "transform {transform:?} at {across:?} landed outside {area:?}: {at:?}"
            );
        }
    }
}

#[test]
fn output_at_routes_exact_bezel_touches_on_secondary_monitor_to_that_monitor() {
    let mut event_loop = EventLoop::try_new().expect("event loop");
    let config = Config {
        backend: BackendKind::Headless { outputs: 2 },
        output_size: Some(Size::from((800, 600))),
        settings: SettingsSource::Fixed,
        ..Config::default()
    };
    let state = State::new(&config, &mut event_loop, false).expect("headless state");
    let second = state.shell.outputs[1].clone();
    let area = output_area(&second).to_f64();

    let bottom_bezel = Point::from((area.loc.x + area.size.w / 2.0, area.loc.y + area.size.h));
    let right_bezel = Point::from((area.loc.x + area.size.w, area.loc.y + area.size.h / 2.0));
    assert_eq!(state.output_at(bottom_bezel), Some(second.clone()));
    assert_eq!(state.output_at(right_bezel), Some(second));
}
