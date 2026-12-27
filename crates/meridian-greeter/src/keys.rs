//! The on-screen keys, started once the seat has a touchscreen to type the
//! password with, and ended with the login screen.

use std::path::PathBuf;

const LIBEXECDIR: &str = match option_env!("LIBEXECDIR") {
    Some(directory) => directory,
    None => "/usr/libexec",
};

fn keyboard_program(fallback_dir: &str) -> PathBuf {
    meridian_desktop::system::find_binary("meridian-keyboard", fallback_dir)
        .unwrap_or_else(|| PathBuf::from(fallback_dir).join("meridian-keyboard"))
}

#[derive(Default)]
pub struct Keys(Option<async_process::Child>);

impl Keys {
    /// Starts the keys, unless they run already.
    pub fn start(&mut self) {
        if self.0.is_some() {
            return;
        }
        let program = keyboard_program(LIBEXECDIR);
        let started = async_process::Command::new(&program)
            .arg("--login-screen")
            .kill_on_drop(true)
            .spawn();
        match started {
            Ok(running) => self.0 = Some(running),
            Err(error) => tracing::warn!("no on-screen keys at {}: {error}", program.display()),
        }
    }
}

#[cfg(test)]
mod tests;
