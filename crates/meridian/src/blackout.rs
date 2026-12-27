//! What captures show black while the display shows it: the lock screen,
//! Meridian's own password prompts, and the windows of apps a rule keeps
//! out of captures.

use wayland_server::Client;

use crate::{
    layers::{LayerSurface, map_of},
    outputs::Output,
    settings::window_rule,
    state::{Shell, State},
    window::WindowId,
};

const PROMPTS: &[&str] = &["meridian-polkit-agent"];

impl State {
    pub(crate) fn is_prompt(&self, client: &Client) -> bool {
        self.is_prompt_with(client, exe_program)
    }

    fn is_prompt_with(&self, client: &Client, exe: impl FnOnce(i32) -> Option<String>) -> bool {
        if !crate::security::unsandboxed(client) {
            return false;
        }
        let Ok(credentials) = client.get_credentials(&self.display) else {
            return false;
        };
        exe(credentials.pid).is_some_and(|program| is_prompt_program(&program))
    }
}

fn exe_program(pid: i32) -> Option<String> {
    std::fs::read_link(format!("/proc/{pid}/exe"))
        .ok()
        .and_then(|exe| {
            let name = exe.file_name()?.to_str()?;
            Some(name.strip_suffix(" (deleted)").unwrap_or(name).to_owned())
        })
}

pub(crate) fn program(pid: i32) -> Option<String> {
    exe_program(pid).or_else(|| {
        std::fs::read_to_string(format!("/proc/{pid}/comm"))
            .ok()
            .map(|name| name.trim_end().to_owned())
    })
}

fn is_prompt_program(program: &str) -> bool {
    PROMPTS.contains(&program)
}

impl Shell {
    /// The windows captures show black.
    pub fn kept_out(&self) -> Vec<WindowId> {
        self.windows
            .iter()
            .filter(|window| {
                window.prompt
                    || window_rule(
                        &self.desktop.window_rules,
                        &window.app_id(),
                        &window.title(),
                        &window.tag(),
                    )
                    .is_some_and(|rule| rule.hidden_from_captures)
            })
            .map(|window| window.id)
            .collect()
    }

    /// Whether what takes the frames of `output` is held back from them for what
    /// they would show. A stream goes on: it is the user at their own PC, who
    /// gave the password. Other captures of its display are like any other.
    pub fn holds_frames_back(&self, output: &Output) -> bool {
        self.stream_display.as_ref() != Some(output) && self.blacks_out(output)
    }

    /// Whether a capture of `output` has anything to show black.
    pub fn blacks_out(&self, output: &Output) -> bool {
        self.locked.is_some()
            || !self.kept_out().is_empty()
            || map_of(output).layers().any(LayerSurface::prompt)
    }
}

#[cfg(test)]
mod tests;
