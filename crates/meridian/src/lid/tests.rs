use std::time::Duration;

use calloop::EventLoop;
use meridian_config::groups::LidClose;

use crate::{
    config::{BackendKind, Config, SettingsSource},
    keyboard::KeyOrigin,
    seat::{
        events::{InputTime, KeyState},
        keyboard::Keycode,
    },
    state::State,
};

const WAKE_UP: u32 = 151;
const VOLUME_UP: u32 = 123;

fn test_state(handheld: bool) -> (EventLoop<'static, State>, State) {
    let mut event_loop = EventLoop::try_new().expect("event loop");
    let config = Config {
        backend: BackendKind::Headless { outputs: 0 },
        output_size: Some((1280, 720).into()),
        settings: SettingsSource::Fixed,
        ..Config::default()
    };
    let mut state = State::new(&config, &mut event_loop, false).expect("state");
    state.shell.desktop.behaviour.handheld = handheld;
    (event_loop, state)
}

fn pump(event_loop: &mut EventLoop<'static, State>, state: &mut State, for_time: Duration) {
    let deadline = std::time::Instant::now() + for_time;
    while std::time::Instant::now() < deadline {
        let remaining = deadline.saturating_duration_since(std::time::Instant::now());
        event_loop
            .dispatch(Some(remaining.min(Duration::from_millis(20))), state)
            .expect("dispatch");
    }
}

#[test]
fn bounce_within_debounce_window_cancels_lid_close() {
    let (mut event_loop, mut state) = test_state(true);
    state
        .add_output(None, None, Some("DSI-1"))
        .expect("built-in output");
    state.lid_switch(true);
    pump(&mut event_loop, &mut state, Duration::from_millis(80));
    assert!(!state.keys.lid.is_closed());
    assert!(!state.displays_dark());

    state.lid_switch(false);
    pump(&mut event_loop, &mut state, Duration::from_millis(320));
    assert!(!state.keys.lid.is_closed());
    assert!(!state.displays_dark());
}

#[test]
fn tablet_cover_close_blanks_after_debounce_and_reopen_wakes() {
    let (mut event_loop, mut state) = test_state(true);
    state
        .add_output(None, None, Some("DSI-1"))
        .expect("built-in output");
    state.lid_switch(true);
    pump(&mut event_loop, &mut state, Duration::from_millis(360));
    assert!(state.keys.lid.is_closed());
    assert!(state.displays_dark());

    state.lid_switch(false);
    assert!(!state.keys.lid.is_closed());
    assert!(!state.displays_dark());
}

#[test]
fn tablet_escape_hatch_ignores_cover_close_and_keeps_touch_active() {
    let (mut event_loop, mut state) = test_state(true);
    state.shell.desktop.behaviour.sleep_on_cover_close = false;
    state
        .add_output(None, None, Some("DSI-1"))
        .expect("built-in output");

    state.lid_switch(true);
    pump(&mut event_loop, &mut state, Duration::from_millis(360));
    assert!(!state.keys.lid.is_closed());
    assert!(!state.displays_dark());

    let now = InputTime::now();
    state.touch_down(1, (100.0, 100.0).into(), now);
    state.touch_frame();
    pump(&mut event_loop, &mut state, Duration::from_millis(50));
    assert!(state.touch.touches.contains_key(&1));
}

#[test]
fn closed_cover_suppresses_touch_built_in_pen_and_wakeup_key_but_keeps_volume_keys() {
    let (mut event_loop, mut state) = test_state(true);
    state.shell.desktop.behaviour.double_tap_to_wake = true;
    state
        .add_output(None, None, Some("DSI-1"))
        .expect("built-in output");
    state.touch.display_pens.insert("event9".to_owned());

    state.lid_switch(true);
    pump(&mut event_loop, &mut state, Duration::from_millis(360));
    assert!(state.keys.lid.is_closed());
    assert!(state.displays_dark());

    let now = InputTime::now();
    state.touch_down(1, (100.0, 100.0).into(), now);
    state.touch_frame();
    state.touch_up(1, now);
    state.touch_frame();
    state.touch_down(2, (100.0, 100.0).into(), now);
    state.touch_frame();
    state.touch_up(2, now);
    state.touch_frame();
    assert!(state.touch.touches.is_empty());
    assert!(
        state.displays_dark(),
        "double tap must not wake closed cover"
    );

    assert!(state.built_in_pen_suppressed("event9"));
    assert!(!state.built_in_pen_suppressed("event12"));

    state.key(
        Keycode::new(WAKE_UP),
        KeyState::Pressed,
        now,
        KeyOrigin::Local,
    );
    state.key(
        Keycode::new(WAKE_UP),
        KeyState::Released,
        now,
        KeyOrigin::Local,
    );
    assert!(
        state.displays_dark(),
        "KEY_WAKEUP must not wake closed cover"
    );

    // Volume keys in the dark remain active without waking the screen.
    state.key(
        Keycode::new(VOLUME_UP),
        KeyState::Pressed,
        now,
        KeyOrigin::Local,
    );
    assert!(state.displays_dark());
    assert!(state.keys.taken_keys.contains(&Keycode::new(VOLUME_UP)));
}

#[test]
fn clamshell_mode_works_on_laptop_and_tablet_and_handles_hotplug() {
    for handheld in [false, true] {
        let (mut event_loop, mut state) = test_state(handheld);
        let built_in_name = if handheld { "DSI-1" } else { "eDP-1" };
        let built_in = state
            .add_output(None, None, Some(built_in_name))
            .expect("built-in output");
        let external = state
            .add_output(None, None, Some("HDMI-A-1"))
            .expect("external output");

        state.lid_switch(true);
        pump(&mut event_loop, &mut state, Duration::from_millis(360));
        assert!(state.keys.lid.is_closed());
        assert!(
            !state.enabled(&built_in),
            "built-in should disable in clamshell"
        );
        assert!(
            state.enabled(&external),
            "external stays enabled in clamshell"
        );
        assert!(!state.displays_dark(), "clamshell must not blank displays");

        state.lid_switch(false);
        assert!(!state.keys.lid.is_closed());
        assert!(
            state.enabled(&built_in),
            "built-in should restore on lid open"
        );
        assert!(state.enabled(&external));

        // Close again in clamshell, then unplug external monitor while closed.
        state.lid_switch(true);
        pump(&mut event_loop, &mut state, Duration::from_millis(360));
        assert!(!state.enabled(&built_in));
        state.shell.desktop.behaviour.lid_close = LidClose::Lock;
        state.remove_output(&external).expect("unplug external");
        assert!(
            state.enabled(&built_in),
            "built-in restores when last external display unplugs"
        );
        if handheld {
            assert!(
                state.displays_dark(),
                "undocked tablet blanks once last external display unplugs"
            );
        }
    }
}

#[test]
fn laptop_lid_close_nothing_leaves_screen_lit() {
    let (mut event_loop, mut state) = test_state(false);
    state.shell.desktop.behaviour.lid_close = LidClose::Nothing;
    state
        .add_output(None, None, Some("eDP-1"))
        .expect("built-in output");

    state.lid_switch(true);
    pump(&mut event_loop, &mut state, Duration::from_millis(360));
    assert!(state.keys.lid.is_closed());
    assert!(!state.displays_dark());
}

#[test]
fn cover_open_checks_proximity_before_waking_dark_screen() {
    let (mut event_loop, mut state) = test_state(true);
    state
        .add_output(None, None, Some("DSI-1"))
        .expect("built-in output");
    let (tx, rx) = async_channel::unbounded();
    state.touch.sensors.set_asked_for_test(tx);

    state.lid_switch(true);
    pump(&mut event_loop, &mut state, Duration::from_millis(360));
    assert!(state.displays_dark());

    // Opening the cover requests a proximity reading; near=true keeps dark.
    state.lid_switch(false);
    assert!(matches!(
        rx.try_recv(),
        Ok(crate::sensors::Asked::ReadProximity)
    ));
    state.proximity_read_for_test(Some(true));
    assert!(state.displays_dark(), "near proximity must suppress wake");

    // Second open with near=false wakes the display.
    state.lid_switch(false);
    assert!(matches!(
        rx.try_recv(),
        Ok(crate::sensors::Asked::ReadProximity)
    ));
    state.proximity_read_for_test(Some(false));
    assert!(!state.displays_dark(), "clear proximity should wake screen");
}

fn kept_display(
    output: &crate::outputs::Output,
    enabled: bool,
    x: i32,
) -> crate::settings::displays::Kept {
    let props = output.physical_properties();
    crate::settings::displays::Kept {
        identity: crate::settings::displays::Identity {
            connector: output.name(),
            make: props.make,
            model: props.model,
            serial: props.serial_number,
        },
        enabled,
        width: 1280,
        height: 720,
        refresh: 60_000,
        x,
        y: 0,
        transform: 0,
        scale: 1.0,
        primary: x == 0,
        variable_refresh_rate: false,
        hdr: false,
    }
}

#[test]
fn restore_layout_while_lid_closed_keeps_built_in_disabled_in_clamshell() {
    let (mut event_loop, mut state) = test_state(false);
    state.shell.desktop.behaviour.lid_close = LidClose::Nothing;
    let built_in = state
        .add_output(None, None, Some("eDP-1"))
        .expect("built-in output");
    let external = state
        .add_output(None, None, Some("HDMI-A-1"))
        .expect("external output");

    // Save a layout with both outputs enabled, then unplug external so we
    // can plug it back in while the lid is closed.
    state.shell.desktop.layouts = vec![vec![
        kept_display(&built_in, true, 0),
        kept_display(&external, true, 1280),
    ]];
    state.remove_output(&external).expect("unplug external");

    state.lid_switch(true);
    pump(&mut event_loop, &mut state, Duration::from_millis(360));
    assert!(state.keys.lid.is_closed());

    // Mirror `tty_scan()`: `output_plugged` enters clamshell, then
    // `restore_layout()` applies the saved `(eDP-1, HDMI-A-1)` layout.
    let external = state
        .add_output(None, None, Some("HDMI-A-1"))
        .expect("replug external");
    assert!(
        !state.enabled(&built_in),
        "plugging external while lid is closed enters clamshell"
    );
    state.restore_layout();
    assert!(
        !state.enabled(&built_in),
        "restore_layout must not re-enable built-in panel while lid is closed"
    );
    assert!(state.enabled(&external));

    // Opening the lid leaves clamshell and restores the built-in panel.
    state.lid_switch(false);
    assert!(state.enabled(&built_in));
    assert!(state.enabled(&external));
}

#[test]
fn restore_layout_with_disabled_external_does_not_leave_all_displays_off() {
    let (mut event_loop, mut state) = test_state(false);
    state.shell.desktop.behaviour.lid_close = LidClose::Nothing;
    let built_in = state
        .add_output(None, None, Some("eDP-1"))
        .expect("built-in output");
    let external = state
        .add_output(None, None, Some("HDMI-A-1"))
        .expect("external output");

    state.shell.desktop.layouts = vec![vec![
        kept_display(&built_in, true, 0),
        kept_display(&external, false, 1280),
    ]];
    state.remove_output(&external).expect("unplug external");

    state.lid_switch(true);
    pump(&mut event_loop, &mut state, Duration::from_millis(360));
    assert!(state.keys.lid.is_closed());

    let external = state
        .add_output(None, None, Some("HDMI-A-1"))
        .expect("replug external");
    state.restore_layout();
    state.lid_outputs_changed();
    assert!(
        state.enabled(&built_in),
        "built-in must stay enabled when saved layout disables external display"
    );
    assert!(!state.enabled(&external));
}

#[test]
fn session_pause_cancels_lid_debounce_timer() {
    let (mut event_loop, mut state) = test_state(true);
    state
        .add_output(None, None, Some("DSI-1"))
        .expect("built-in output");

    state.lid_switch(true);
    pump(&mut event_loop, &mut state, Duration::from_millis(80));
    assert!(!state.keys.lid.is_closed());

    state.lid_session_paused();
    pump(&mut event_loop, &mut state, Duration::from_millis(360));
    assert!(
        !state.keys.lid.is_closed(),
        "paused session must not let lid debounce settle"
    );
    assert!(!state.displays_dark());
}

#[test]
fn session_resume_reconciles_lid_opened_while_paused_and_preserves_closed_lid() {
    let (mut event_loop, mut state) = test_state(false);
    let built_in = state
        .add_output(None, None, Some("eDP-1"))
        .expect("built-in output");
    let external = state
        .add_output(None, None, Some("HDMI-A-1"))
        .expect("external output");

    state.lid_switch(true);
    pump(&mut event_loop, &mut state, Duration::from_millis(360));
    assert!(state.keys.lid.is_closed());
    assert!(!state.enabled(&built_in));
    assert!(state.enabled(&external));

    // Resume with libinput re-asserting SW_LID = On keeps clamshell intact
    // without re-arming debounce.
    state.lid_session_paused();
    state.lid_resume_begin();
    state.lid_switch(true);
    state.lid_resume_finish();
    assert!(state.keys.lid.is_closed());
    assert!(!state.enabled(&built_in));
    assert!(state.keys.lid.debounce.is_none());

    // Resume without SW_LID = On means the lid opened while paused.
    state.lid_session_paused();
    state.lid_resume_begin();
    state.lid_resume_finish();
    assert!(
        !state.keys.lid.is_closed(),
        "lid.closed must clear when libinput does not re-assert closed on resume"
    );
    assert!(
        state.enabled(&built_in),
        "built-in display must restore when lid opened during VT switch"
    );
}
