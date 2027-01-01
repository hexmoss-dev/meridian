use calloop::EventLoop;

use super::*;
use crate::config::{BackendKind, Config, SettingsSource};

#[test]
fn take_session_rolls_back_when_configure_outputs_fails() {
    let mut event_loop = EventLoop::try_new().expect("event loop");
    let config = Config {
        backend: BackendKind::Headless { outputs: 1 },
        output_size: Some(Size::from((64, 48))),
        settings: SettingsSource::Fixed,
        ..Config::default()
    };
    let mut state = State::new(&config, &mut event_loop, false).expect("headless state");
    let monitor = state.shell.outputs[0].clone();

    let result = state.take_session(Wanted {
        size: (1280, 720).into(),
        millihertz: 60_000,
        scale: 0.0,
    });
    assert!(result.is_err());
    assert!(state.runtime.stream_session.is_none());
    assert!(state.shell.stream_display.is_none());
    assert!(state.enabled(&monitor));
    assert!(
        state
            .protocols
            .heads
            .iter()
            .all(|head| head.output.name() != DISPLAY_NAME)
    );
}

#[test]
fn cursor_is_painted_on_lit_host_monitor_during_active_stream() {
    let mut event_loop = EventLoop::try_new().expect("event loop");
    let config = Config {
        backend: BackendKind::Headless { outputs: 1 },
        output_size: Some(Size::from((320, 240))),
        settings: SettingsSource::Fixed,
        ..Config::default()
    };
    let mut state = State::new(&config, &mut event_loop, false).expect("headless state");
    let monitor = state.shell.outputs[0].clone();

    state
        .take_session(Wanted {
            size: (640, 480).into(),
            millihertz: 60_000,
            scale: 1.0,
        })
        .expect("take session");
    state.light_monitors();

    let now = Instant::now();
    let mut panes = crate::render::glass::Panes::default();
    let painted = state.backend.gpu_mut().output_elements(
        &monitor,
        &crate::render::target::Target::SDR,
        &mut state.shell,
        now,
        true,
        &mut panes,
    );
    let monitor_rect = Rectangle::from_size((320, 240).into());
    let cursor_on_monitor = painted.elements[painted.cursor.clone()]
        .iter()
        .any(|element| element.geometry.overlaps(monitor_rect));
    assert!(
        cursor_on_monitor,
        "host monitor must paint a pointer cursor inside its bounds while lit during a stream"
    );
}

#[test]
fn unplugging_monitor_during_stream_preserves_surviving_monitors_on_light_and_hand_back() {
    let mut event_loop = EventLoop::try_new().expect("event loop");
    let config = Config {
        backend: BackendKind::Headless { outputs: 2 },
        output_size: Some(Size::from((320, 240))),
        settings: SettingsSource::Fixed,
        ..Config::default()
    };
    let mut state = State::new(&config, &mut event_loop, false).expect("headless state");
    let monitor1 = state.shell.outputs[0].clone();
    let monitor2 = state.shell.outputs[1].clone();

    state
        .take_session(Wanted {
            size: (640, 480).into(),
            millihertz: 60_000,
            scale: 1.0,
        })
        .expect("take session");
    assert!(!state.enabled(&monitor1));
    assert!(!state.enabled(&monitor2));

    state.remove_output(&monitor2).expect("unplug monitor 2");

    state.light_monitors();
    assert!(
        state.enabled(&monitor1),
        "surviving monitor must light after another monitor unplugs during stream"
    );

    state.pc_rests();
    assert!(!state.enabled(&monitor1));

    state.hand_session_back();
    assert!(state.runtime.stream_session.is_none());
    assert!(
        state.enabled(&monitor1),
        "surviving monitor must re-enable when stream session ends after unplug"
    );
}
