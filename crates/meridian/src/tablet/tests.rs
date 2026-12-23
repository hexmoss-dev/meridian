use calloop::EventLoop;

use super::{BTN_STYLUS, made_up};
use crate::{
    config::{BackendKind, Config, SettingsSource},
    geometry::Size,
    pointer::{BTN_LEFT, BTN_RIGHT},
    seat::{
        events::{ButtonState, InputTime},
        tablet::Axes,
    },
    state::State,
};

#[test]
fn dark_screen_pen_away_releases_pointer_buttons_without_waking() {
    let mut event_loop = EventLoop::try_new().expect("event loop");
    let config = Config {
        backend: BackendKind::Headless { outputs: 1 },
        output_size: Some(Size::from((64, 48))),
        settings: SettingsSource::Fixed,
        ..Config::default()
    };
    let mut state = State::new(&config, &mut event_loop, false).expect("headless state");
    state.shell.desktop.behaviour.handheld = true;

    let (tablet, tool) = made_up();
    let time = InputTime::now();
    state.add_tablet(&tablet);
    state.pen_near(&tablet, &tool, (10.0, 10.0).into(), Axes::default(), time);
    state.pen_tip(&tool, true, time);
    state.pen_button(&tool, BTN_STYLUS, ButtonState::Pressed, time);
    assert_eq!(state.seat.pointer.pressed(), &[BTN_LEFT, BTN_RIGHT]);

    let output = state.shell.outputs[0].clone();
    state.set_lit(&output, false);
    assert!(state.displays_dark());
    assert!(state.pen_suppressed_dark());

    state.pen_away(&tool, time);

    assert!(state.displays_dark());
    assert_eq!(state.seat.pointer.pressed().len(), 0);
    assert!(!state.seat.pointer.is_grabbed());
    assert!(state.pen.tip.is_none());
    assert_eq!(state.pen.buttons.len(), 0);
}
