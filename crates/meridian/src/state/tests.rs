mod input;
mod outputs;
mod windows;

use super::*;
use crate::geometry::Size;

fn headless_state_sized(size: (i32, i32)) -> (EventLoop<'static, State>, State, Output) {
    let mut event_loop = EventLoop::try_new().expect("event loop");
    let mut config = Config {
        backend: BackendKind::Headless { outputs: 1 },
        output_size: Some(Size::from(size)),
        settings: SettingsSource::Fixed,
        ..Config::default()
    };
    config.desktop.animations.enabled = false;
    config.desktop.look.wallpaper.primary = [0.2, 0.4, 0.6, 1.0];
    let state = State::new(&config, &mut event_loop, false).expect("headless state");
    let output = state.shell.outputs[0].clone();
    (event_loop, state, output)
}

pub(crate) fn headless_state() -> (EventLoop<'static, State>, State, Output) {
    headless_state_sized((64, 48))
}

fn drawn_image(state: &mut State, output: &Output) -> crate::control::Image {
    match &mut state.backend {
        Backend::Headless(headless) => headless.drawn_image(output).expect("frame drawn"),
        _ => panic!("expected headless backend"),
    }
}
