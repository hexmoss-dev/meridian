//! The password of the account in use, changed through passwd: the system's
//! password stack checks the current one and has its own rules for the new
//! one, which an administrator's account service would pass over. passwd
//! asks on a terminal, so it is given one, and its prompts are answered as
//! they come, in the C locale.

use std::{
    ffi::{OsStr, OsString},
    io::{self, Read, Write},
    os::{fd::OwnedFd, unix::process::CommandExt},
    process::{Child, Command, ExitStatus, Stdio},
    time::{Duration, Instant},
};

use rustix::{
    event::{PollFd, PollFlags, Timespec, poll},
    fs::{Mode, OFlags},
    pty::{OpenptFlags, grantpt, openpt, ptsname, unlockpt},
    termios::{LocalModes, OptionalActions, tcgetattr, tcsetattr},
};
use zeroize::Zeroizing;

/// Names another program to run in place of passwd, for the tests.
pub const PROGRAM_VARIABLE: &str = "MERIDIAN_PASSWD";
const PATIENCE: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Changed {
    Done,
    WrongPassword,
    /// The new password, refused by the system's rules for this reason.
    Refused(String),
    Failed(String),
}

/// Changes the password from `current` to `new`, waiting for passwd.
pub fn change(current: &str, new: &str) -> Changed {
    match run(current, new) {
        Ok(changed) => changed,
        Err(error) if error.kind() == io::ErrorKind::TimedOut => {
            Changed::Failed(meridian_locale::tr!("password-change-timed-out"))
        }
        Err(error) => Changed::Failed(error.to_string()),
    }
}

fn run(current: &str, new: &str) -> io::Result<Changed> {
    let program = std::env::var_os(PROGRAM_VARIABLE).unwrap_or_else(|| OsString::from("passwd"));
    run_with_killer(&program, &[], current, new, PATIENCE, true)
}

fn has_line_break_or_nul(value: &str) -> bool {
    value
        .bytes()
        .any(|byte| matches!(byte, b'\n' | b'\r' | b'\0'))
}

fn spawn_passwd(program: &OsStr, args: &[&OsStr]) -> io::Result<ChildGuard> {
    let (main, terminal) = terminal()?;
    let child = Command::new(program)
        .args(args)
        .env_clear()
        .env("LC_ALL", "C")
        .env("PATH", "/usr/bin:/bin")
        .stdin(Stdio::from(terminal.try_clone()?))
        .stdout(Stdio::from(terminal.try_clone()?))
        .stderr(Stdio::from(terminal))
        .process_group(0)
        .spawn()?;
    Ok(ChildGuard {
        main: Some(std::fs::File::from(main)),
        child: Some(child),
    })
}

fn run_with_killer(
    program: &OsStr,
    args: &[&OsStr],
    current: &str,
    new: &str,
    patience: Duration,
    kill_on_abort: bool,
) -> io::Result<Changed> {
    if has_line_break_or_nul(current) || has_line_break_or_nul(new) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "password cannot contain line breaks or NUL",
        ));
    }
    let mut child = spawn_passwd(program, args)?;
    let mut said = Said::default();
    let answered = loop {
        let Some(prompt) = said.prompt(child.main(), patience)? else {
            break None;
        };
        let lower = prompt.to_ascii_lowercase();
        let answer = if !said.asked_new {
            if lower.contains("new") {
                said.asked_new = true;
                new
            } else {
                current
            }
        } else if lower.contains("retype") || lower.contains("again") || lower.contains("repeat") {
            new
        } else {
            break Some(prompt);
        };
        let mut line = Zeroizing::new(answer.as_bytes().to_vec());
        line.push(b'\n');
        child.main_mut().write_all(&line)?;
    };
    let status = child.finish(kill_on_abort && answered.is_some())?;
    if status.success() && answered.is_none() {
        return Ok(Changed::Done);
    }
    Ok(if let Some(reason) = said.refusal() {
        Changed::Refused(reason)
    } else if !said.asked_new {
        Changed::WrongPassword
    } else {
        Changed::Failed(said.last_line().unwrap_or_else(|| status.to_string()))
    })
}

struct ChildGuard {
    main: Option<std::fs::File>,
    child: Option<Child>,
}

impl ChildGuard {
    fn main(&self) -> &std::fs::File {
        self.main.as_ref().expect("child guard holds pty")
    }

    fn main_mut(&mut self) -> &mut std::fs::File {
        self.main.as_mut().expect("child guard holds pty")
    }

    fn finish(mut self, kill: bool) -> io::Result<ExitStatus> {
        // Closing the PTY main side first delivers EOF/SIGHUP so a setuid
        // passwd child that refuses SIGKILL with EPERM still exits for wait().
        self.main.take();
        let mut child = self.child.take().expect("child guard holds child");
        if kill {
            let _ = child.kill();
        }
        child.wait()
    }
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        self.main.take();
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// A new terminal: its main side, and the side passwd talks to, which does
/// not echo, so that what is typed never comes back.
fn terminal() -> io::Result<(OwnedFd, OwnedFd)> {
    let main = openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY | OpenptFlags::CLOEXEC)?;
    grantpt(&main)?;
    unlockpt(&main)?;
    let name = ptsname(&main, Vec::new())?;
    let side = rustix::fs::open(
        name.as_c_str(),
        OFlags::RDWR | OFlags::NOCTTY | OFlags::CLOEXEC,
        Mode::empty(),
    )?;
    let mut modes = tcgetattr(&side)?;
    modes.local_modes.remove(LocalModes::ECHO);
    tcsetattr(&side, OptionalActions::Now, &modes)?;
    Ok((main, side))
}

// Caps buffered passwd PTY output so verbose or looping output stays bounded.
const MAX_PTY_OUTPUT_BYTES: usize = 64 * 1024;

#[derive(Default)]
struct Said {
    text: String,
    read: usize,
    asked_new: bool,
}

impl Said {
    fn push(&mut self, chunk: &str) {
        self.text.push_str(chunk);
        if self.text.len() > MAX_PTY_OUTPUT_BYTES {
            let mut drop_len = self.text.len() - MAX_PTY_OUTPUT_BYTES;
            while drop_len < self.text.len() && !self.text.is_char_boundary(drop_len) {
                drop_len += 1;
            }
            self.text.drain(..drop_len);
            self.read = self.read.saturating_sub(drop_len);
        }
    }

    fn prompt(
        &mut self,
        mut main: &std::fs::File,
        patience: Duration,
    ) -> io::Result<Option<String>> {
        let deadline = Instant::now() + patience;
        let mut buffer = [0; 512];
        loop {
            let unread = &self.text[self.read..];
            if unread.trim_end().ends_with(':') {
                let prompt = unread.lines().last().unwrap_or_default().trim().to_owned();
                self.read = self.text.len();
                return Ok(Some(prompt));
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "timed out waiting for passwd",
                ));
            }
            let timeout = Timespec::try_from(left).map_err(io::Error::other)?;
            if poll(&mut [PollFd::new(&main, PollFlags::IN)], Some(&timeout))? == 0 {
                continue;
            }
            // Its side closed: passwd is done.
            let read = match main.read(&mut buffer) {
                Ok(0) => return Ok(None),
                Err(error)
                    if error.raw_os_error() == Some(rustix::io::Errno::IO.raw_os_error()) =>
                {
                    return Ok(None);
                }
                read => read?,
            };
            self.push(&String::from_utf8_lossy(&buffer[..read]));
        }
    }

    fn refusal(&self) -> Option<String> {
        const PREFIX: &str = "bad password:";
        self.text.lines().rev().find_map(|line| {
            let trimmed = line.trim();
            let head = trimmed.get(..PREFIX.len())?;
            head.eq_ignore_ascii_case(PREFIX)
                .then(|| trimmed[PREFIX.len()..].trim().to_owned())
        })
    }

    fn last_line(&self) -> Option<String> {
        self.text
            .lines()
            .rev()
            .map(str::trim)
            .find(|line| line.starts_with("passwd:") && !line.ends_with("unchanged"))
            .map(|line| line.trim_start_matches("passwd:").trim().to_owned())
    }
}

#[cfg(test)]
mod tests;
