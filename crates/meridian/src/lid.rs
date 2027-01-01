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
            if self.keys.lid.resuming_closed.is_some() {
                self.keys.lid.resuming_closed = Some(true);
                return;
            }
            if !self.in_front() || self.keys.lid.closed {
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
                Ok(token) => self.keys.lid.debounce = Some(token),
                Err(error) => {
                    warn!("lid close debounce timer unavailable, applying immediately: {error}");
                    self.lid_close_settled();
                }
            }
            return;
        }
        self.keys.lid.resuming_closed = None;
        if self.keys.lid.closed {
            self.keys.lid.closed = false;
            self.leave_clamshell();
        }
        self.wake_on_lid_open();
    }

    pub(crate) fn lid_session_paused(&mut self) {
        self.cancel_lid_debounce();
        self.keys.lid.resuming_closed = None;
    }

    pub(crate) fn lid_resume_begin(&mut self) {
        self.cancel_lid_debounce();
        self.keys.lid.resuming_closed = self.keys.lid.closed.then_some(false);
    }

    pub(crate) fn lid_resume_finish(&mut self) {
        // `libinput.resume()` emits `SwitchEvent::Toggle(Lid, On)` only when
        // the lid is still closed, never `Off` when opened while paused.
        if self.keys.lid.resuming_closed.take() == Some(false) && self.keys.lid.closed {
            self.keys.lid.closed = false;
            self.leave_clamshell();
            self.wake_on_lid_open();
        }
    }

    pub(crate) fn apply_clamshell_to_layout(&mut self, settings: &mut [(Output, Setting)]) {
        if !self.keys.lid.closed {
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
                if self.keys.lid.clamshell_disabled.is_none() {
                    self.keys.lid.clamshell_disabled = Some(output.name());
                }
            }
        }
    }

    fn wake_on_lid_open(&mut self) {
        self.keys.waking.clear_wake();
        if self.keys.power_key.is_none() {
            self.runtime.shell_actions.activate("lid-open");
        }
        if self.runtime.stream_session.is_some() {
            self.input_at_pc();
        } else {
            self.wake_unless_near();
        }
    }

    pub(crate) fn lid_close_settled(&mut self) {
        self.keys.lid.debounce = None;
        if !self.in_front() || self.keys.lid.closed {
            return;
        }
        let behaviour = self.shell.desktop.behaviour;
        if behaviour.handheld && !behaviour.sleep_on_cover_close && !self.has_external_output() {
            return;
        }
        self.keys.lid.closed = true;
        self.cancel_touches();
        self.touch.dark_taps = crate::dark_taps::DarkTaps::default();
        self.touch.touch_gesture = None;
        if self.has_external_output() {
            self.enter_clamshell();
        } else {
            self.apply_undocked_lid_close();
        }
    }

    pub(crate) fn lid_outputs_changed(&mut self) {
        if !self.keys.lid.closed {
            return;
        }
        if self.has_external_output() {
            self.enter_clamshell();
        } else if self.keys.lid.clamshell_disabled.is_some() {
            self.leave_clamshell();
            self.apply_undocked_lid_close();
        }
    }

    pub(crate) fn built_in_pen_suppressed(&self, sysname: &str) -> bool {
        self.keys.lid.closed && self.touch.display_pens.contains(sysname)
    }

    fn cancel_lid_debounce(&mut self) {
        if let Some(token) = self.keys.lid.debounce.take() {
            self.loop_handle.remove(token);
        }
    }

    fn apply_undocked_lid_close(&mut self) {
        let behaviour = self.shell.desktop.behaviour;
        if behaviour.handheld {
            if behaviour.sleep_on_cover_close {
                self.darken();
            } else {
                self.keys.lid.closed = false;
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
        self.keys.lid.clamshell_disabled = Some(name.clone());
        if let Err(error) = self.configure_outputs(vec![(built_in, Setting::Disabled)], false) {
            warn!("failed to disable built-in display {name} for clamshell mode: {error}");
            self.keys.lid.clamshell_disabled = None;
        }
    }

    fn leave_clamshell(&mut self) {
        let Some(name) = self.keys.lid.clamshell_disabled.take() else {
            return;
        };
        let Some(built_in) = self
            .protocols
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
        self.protocols
            .heads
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
mod tests;
