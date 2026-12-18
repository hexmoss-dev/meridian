//! Lid and tablet cover switch handling: close debounce, cover-closed input
//! suppression, clamshell mode when an external display is connected, and
//! undocked close/open policy.

use std::time::Duration;

use calloop::{
    RegistrationToken,
    timer::{TimeoutAction, Timer},
};
use tracing::{debug, warn};

use crate::{
    outputs::{Change, Output, Setting},
    state::State,
};

// Filters magnetic folio bounce and brief brushes when a cover folds behind a
// tablet.
pub(crate) const CLOSE_DEBOUNCE: Duration = Duration::from_millis(300);

#[derive(Debug, Default)]
pub struct Lid {
    closed: bool,
    clamshell_disabled: Option<String>,
    debounce: Option<RegistrationToken>,
    /// Tracks whether `libinput.resume()` re-asserted `SW_LID = On` while
    /// reconciling a lid that was closed before seat pause.
    resuming_closed: Option<bool>,
}

impl Lid {
    pub(crate) fn is_closed(&self) -> bool {
        self.closed
    }
}

impl State {
    pub(crate) fn lid_switch(&mut self, closed: bool) {
        self.cancel_lid_debounce();
        if closed {
            if self.lid.resuming_closed.is_some() {
                self.lid.resuming_closed = Some(true);
                return;
            }
            if !self.in_front() || self.lid.closed {
                return;
            }
            let behaviour = self.shell.desktop.behaviour;
            // Escape hatch for third-party cases whose folded-back magnet holds
            // SW_LID asserted: ignore cover-close completely when undocked.
            if behaviour.handheld && !behaviour.sleep_on_cover_close && !self.has_external_output()
            {
                return;
            }
            let token = self.loop_handle.insert_source(
                Timer::from_duration(CLOSE_DEBOUNCE),
                |_, (), state| {
                    state.lid_close_settled();
                    TimeoutAction::Drop
                },
            );
            match token {
                Ok(token) => self.lid.debounce = Some(token),
                Err(error) => {
                    warn!("lid close debounce timer unavailable, applying immediately: {error}");
                    self.lid_close_settled();
                }
            }
            return;
        }
        self.lid.resuming_closed = None;
        if self.lid.closed {
            self.lid.closed = false;
            self.leave_clamshell();
        }
        self.wake_on_lid_open();
    }

    pub(crate) fn lid_session_paused(&mut self) {
        self.cancel_lid_debounce();
        self.lid.resuming_closed = None;
    }

    pub(crate) fn lid_resume_begin(&mut self) {
        self.cancel_lid_debounce();
        self.lid.resuming_closed = self.lid.closed.then_some(false);
    }

    pub(crate) fn lid_resume_finish(&mut self) {
        // `libinput.resume()` emits `SwitchEvent::Toggle(Lid, On)` only when
        // the lid is still closed, never `Off` when opened while paused.
        if self.lid.resuming_closed.take() == Some(false) && self.lid.closed {
            self.lid.closed = false;
            self.leave_clamshell();
            self.wake_on_lid_open();
        }
    }

    pub(crate) fn apply_clamshell_to_layout(&mut self, settings: &mut [(Output, Setting)]) {
        if !self.lid.closed {
            return;
        }
        let has_enabled_external = settings.iter().any(|(output, setting)| {
            matches!(setting, Setting::Enabled(_))
                && !meridian_displays::is_built_in(&output.name())
        });
        if !has_enabled_external {
            return;
        }
        for (output, setting) in settings {
            if meridian_displays::is_built_in(&output.name())
                && matches!(setting, Setting::Enabled(_))
            {
                *setting = Setting::Disabled;
                if self.lid.clamshell_disabled.is_none() {
                    self.lid.clamshell_disabled = Some(output.name());
                }
            }
        }
    }

    fn wake_on_lid_open(&mut self) {
        self.waking.clear_wake();
        if self.power_key.is_none() {
            self.shell_actions.activate("lid-open");
        }
        if self.stream_session.is_some() {
            self.input_at_pc();
        } else {
            self.wake_unless_near();
        }
    }

    pub(crate) fn lid_close_settled(&mut self) {
        self.lid.debounce = None;
        if !self.in_front() || self.lid.closed {
            return;
        }
        let behaviour = self.shell.desktop.behaviour;
        if behaviour.handheld && !behaviour.sleep_on_cover_close && !self.has_external_output() {
            return;
        }
        self.lid.closed = true;
        self.cancel_touches();
        self.dark_taps = crate::dark_taps::DarkTaps::default();
        self.touch_gesture = None;
        if self.has_external_output() {
            self.enter_clamshell();
        } else {
            self.apply_undocked_lid_close();
        }
    }

    pub(crate) fn lid_outputs_changed(&mut self) {
        if !self.lid.closed {
            return;
        }
        if self.has_external_output() {
            self.enter_clamshell();
        } else if self.lid.clamshell_disabled.is_some() {
            self.leave_clamshell();
            self.apply_undocked_lid_close();
        }
    }

    pub(crate) fn built_in_pen_suppressed(&self, sysname: &str) -> bool {
        self.lid.closed && self.display_pens.contains(sysname)
    }

    fn cancel_lid_debounce(&mut self) {
        if let Some(token) = self.lid.debounce.take() {
            self.loop_handle.remove(token);
        }
    }

    fn apply_undocked_lid_close(&mut self) {
        let behaviour = self.shell.desktop.behaviour;
        if behaviour.handheld {
            if behaviour.sleep_on_cover_close {
                self.darken();
            } else {
                self.lid.closed = false;
            }
        } else {
            self.lid_close_action();
        }
    }

    fn enter_clamshell(&mut self) {
        let Some(built_in) = self.built_in_output() else {
            return;
        };
        let name = built_in.name();
        debug!(output = name, "entering clamshell mode");
        self.lid.clamshell_disabled = Some(name.clone());
        if let Err(error) = self.configure_outputs(vec![(built_in, Setting::Disabled)], false) {
            warn!("failed to disable built-in display {name} for clamshell mode: {error}");
            self.lid.clamshell_disabled = None;
        }
    }

    fn leave_clamshell(&mut self) {
        let Some(name) = self.lid.clamshell_disabled.take() else {
            return;
        };
        let Some(built_in) = self
            .heads
            .iter()
            .find(|head| head.output.name() == name)
            .map(|head| head.output.clone())
        else {
            return;
        };
        debug!(output = name, "leaving clamshell mode");
        if !self.enabled(&built_in)
            && let Err(error) =
                self.configure_outputs(vec![(built_in, Setting::Enabled(Change::default()))], false)
        {
            warn!("failed to restore built-in display {name} after clamshell mode: {error}");
        }
        self.restore_layout();
    }

    fn has_external_output(&self) -> bool {
        self.heads
            .iter()
            .any(|head| meridian_displays::is_built_in(&head.output.name()))
            && self
                .shell
                .outputs
                .iter()
                .any(|output| !meridian_displays::is_built_in(&output.name()))
    }
}

#[cfg(test)]
mod tests {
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
        assert!(!state.lid.is_closed());
        assert!(!state.displays_dark());

        state.lid_switch(false);
        pump(&mut event_loop, &mut state, Duration::from_millis(320));
        assert!(!state.lid.is_closed());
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
        assert!(state.lid.is_closed());
        assert!(state.displays_dark());

        state.lid_switch(false);
        assert!(!state.lid.is_closed());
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
        assert!(!state.lid.is_closed());
        assert!(!state.displays_dark());

        let now = InputTime::now();
        state.touch_down(1, (100.0, 100.0).into(), now);
        state.touch_frame();
        pump(&mut event_loop, &mut state, Duration::from_millis(50));
        assert!(state.touches.contains_key(&1));
    }

    #[test]
    fn closed_cover_suppresses_touch_built_in_pen_and_wakeup_key_but_keeps_volume_keys() {
        let (mut event_loop, mut state) = test_state(true);
        state.shell.desktop.behaviour.double_tap_to_wake = true;
        state
            .add_output(None, None, Some("DSI-1"))
            .expect("built-in output");
        state.display_pens.insert("event9".to_owned());

        state.lid_switch(true);
        pump(&mut event_loop, &mut state, Duration::from_millis(360));
        assert!(state.lid.is_closed());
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
        assert!(state.touches.is_empty());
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
        assert!(state.taken_keys.contains(&Keycode::new(VOLUME_UP)));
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
            assert!(state.lid.is_closed());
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
            assert!(!state.lid.is_closed());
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
        assert!(state.lid.is_closed());
        assert!(!state.displays_dark());
    }

    #[test]
    fn cover_open_checks_proximity_before_waking_dark_screen() {
        let (mut event_loop, mut state) = test_state(true);
        state
            .add_output(None, None, Some("DSI-1"))
            .expect("built-in output");
        let (tx, rx) = async_channel::unbounded();
        state.sensors.set_asked_for_test(tx);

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
        assert!(state.lid.is_closed());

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
        assert!(state.lid.is_closed());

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
        assert!(!state.lid.is_closed());

        state.lid_session_paused();
        pump(&mut event_loop, &mut state, Duration::from_millis(360));
        assert!(
            !state.lid.is_closed(),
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
        assert!(state.lid.is_closed());
        assert!(!state.enabled(&built_in));
        assert!(state.enabled(&external));

        // Resume with libinput re-asserting SW_LID = On keeps clamshell intact
        // without re-arming debounce.
        state.lid_session_paused();
        state.lid_resume_begin();
        state.lid_switch(true);
        state.lid_resume_finish();
        assert!(state.lid.is_closed());
        assert!(!state.enabled(&built_in));
        assert!(state.lid.debounce.is_none());

        // Resume without SW_LID = On means the lid opened while paused.
        state.lid_session_paused();
        state.lid_resume_begin();
        state.lid_resume_finish();
        assert!(
            !state.lid.is_closed(),
            "lid.closed must clear when libinput does not re-assert closed on resume"
        );
        assert!(
            state.enabled(&built_in),
            "built-in display must restore when lid opened during VT switch"
        );
    }
}
