use std::time::Instant;

use calloop::EventLoop;

use crate::{
    config::{BackendKind, Config, SettingsSource},
    geometry::Size,
    state::State,
};

#[test]
fn seamless_discovery_reapplies_refresh_policy() {
    let mut event_loop = EventLoop::try_new().expect("event loop");
    let config = Config {
        backend: BackendKind::Headless { outputs: 1 },
        output_size: Some(Size::from((64, 48))),
        settings: SettingsSource::Fixed,
        ..Config::default()
    };
    let mut state = State::new(&config, &mut event_loop, false).expect("headless state");
    state.shell.desktop.idle_refresh_step_down = false;
    let baseline = state.refresh_policy_checks;

    state.finish_shown_refresh(Instant::now(), false, false);
    assert_eq!(state.refresh_policy_checks, baseline);

    state.finish_shown_refresh(Instant::now(), false, true);
    assert_eq!(state.refresh_policy_checks, baseline + 1);
}
