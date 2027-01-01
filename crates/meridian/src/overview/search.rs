//! Typing or pressing Super+X in the overview closes it and opens the
//! floating Search card over the desktop, forwarding any keys pressed
//! during the brief handoff before the card's exclusive layer surface maps.

use std::time::{Duration, Instant};

use crate::{seat::keyboard::Keysym, state::State};

// Bounds key forwarding while waiting for the Search layer surface to commit.
const SEARCH_HANDOFF_TIMEOUT: Duration = Duration::from_millis(500);

fn named(keysym: Keysym) -> Option<&'static str> {
    Some(match keysym {
        Keysym::Escape => "Escape",
        Keysym::Return | Keysym::KP_Enter => "Return",
        Keysym::BackSpace => "BackSpace",
        Keysym::Delete => "Delete",
        Keysym::Up => "Up",
        Keysym::Down => "Down",
        Keysym::Left => "Left",
        Keysym::Right => "Right",
        Keysym::Tab => "Tab",
        Keysym::ISO_Left_Tab => "ISO_Left_Tab",
        _ => return None,
    })
}

fn handoff_key(keysym: Keysym, typed: Option<char>) -> Option<String> {
    named(keysym)
        .map(str::to_owned)
        .or_else(|| typed.filter(|c| !c.is_control()).map(String::from))
}

impl State {
    pub(crate) fn open_search_from_overview(&mut self, initial: Option<char>) {
        let output = self
            .current_output()
            .map(|output| output.name())
            .unwrap_or_default();
        self.close_overview(None);
        self.runtime.shell_actions.search_handoff = Some(Instant::now());
        let text = initial.map(String::from).unwrap_or_default();
        self.runtime.shell_actions.activate_with(
            "search-open",
            Some(meridian_loop::bus::owned((output, text))),
        );
    }

    pub(crate) fn search_handoff_active(&mut self) -> bool {
        let Some(since) = self.runtime.shell_actions.search_handoff else {
            return false;
        };
        if since.elapsed() < SEARCH_HANDOFF_TIMEOUT {
            true
        } else {
            self.runtime.shell_actions.search_handoff = None;
            false
        }
    }

    pub(crate) fn search_handoff_takes(keysym: Keysym, typed: Option<char>) -> bool {
        handoff_key(keysym, typed).is_some()
    }

    pub(crate) fn search_handoff_key(
        &mut self,
        keysym: Keysym,
        typed: Option<char>,
        repeat: bool,
    ) -> bool {
        if !self.search_handoff_active() {
            return false;
        }
        let Some(key) = handoff_key(keysym, typed) else {
            return false;
        };
        let key_variant = meridian_loop::bus::owned(key.as_str());
        self.runtime
            .shell_actions
            .activate_with("search-key", Some(key_variant.clone()));
        match key.as_str() {
            "Escape" | "Return" => self.clear_search_handoff(),
            _ if repeat => self.repeat_action("search-key", Some(key_variant)),
            _ => {}
        }
        true
    }

    pub(crate) fn clear_search_handoff(&mut self) {
        if self.runtime.shell_actions.search_handoff.take().is_some()
            && let Some(repeat) = self.runtime.shell_actions.repeat.take()
        {
            self.loop_handle.remove(repeat);
        }
    }
}
