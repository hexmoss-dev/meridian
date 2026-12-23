//! Recordings, made by meridian-recorder while it runs and stopped by
//! closing its input. A recording is written under a name no one looks at,
//! given its own once the recorder has finished it, and its file is put on
//! the clipboard.

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    ffi::OsString,
    path::{Path, PathBuf},
    rc::{Rc, Weak},
    sync::atomic::{AtomicU64, Ordering},
    time::Instant,
};

use futures_util::{AsyncRead, AsyncReadExt};
use meridian_config::groups;
use meridian_files::user;
use meridian_locale::tr;

use super::{Follower, Screenshots, ShotError, name_new};
use crate::{config, notify};

const BINDIR: &str = match option_env!("BINDIR") {
    Some(directory) => directory,
    None => "/usr/bin",
};

// Keeps captured error text bounded while draining the pipe so a noisy
// recorder never blocks on stderr writes.
const MAX_RECORDER_STDERR_BYTES: usize = 4096;

#[derive(Clone)]
pub(super) enum Source {
    Display {
        connector: String,
        area: Option<[i32; 4]>,
    },
    Window(String),
}

/// Something following recordings, until it is dropped.
pub struct Following {
    screenshots: Weak<Screenshots>,
    id: u64,
}

impl Drop for Following {
    fn drop(&mut self) {
        if let Some(screenshots) = self.screenshots.upgrade() {
            screenshots
                .recording_followers
                .borrow_mut()
                .retain(|(id, _)| *id != self.id);
        }
    }
}

pub(super) enum Recording {
    Starting {
        token: u64,
        stop_requested: Cell<bool>,
    },
    Running {
        token: u64,
        input: RefCell<Option<async_process::ChildStdin>>,
        began: Instant,
    },
}

impl Recording {
    pub(super) fn stop(&self) {
        match self {
            Self::Starting { stop_requested, .. } => stop_requested.set(true),
            Self::Running { input, .. } => {
                input.take();
            }
        }
    }

    fn token(&self) -> u64 {
        match self {
            Self::Starting { token, .. } | Self::Running { token, .. } => *token,
        }
    }

    fn is_running(&self) -> bool {
        matches!(self, Self::Running { .. })
    }

    fn began(&self) -> Option<Instant> {
        match self {
            Self::Starting { .. } => None,
            Self::Running { began, .. } => Some(*began),
        }
    }

    fn stop_requested(&self) -> bool {
        matches!(self, Self::Starting { stop_requested, .. } if stop_requested.get())
    }
}

fn next_recording_token() -> u64 {
    static NEXT_TOKEN: AtomicU64 = AtomicU64::new(1);
    NEXT_TOKEN.fetch_add(1, Ordering::Relaxed)
}

fn clear_recording_slot(
    slot: &RefCell<Option<Recording>>,
    starting: &Cell<bool>,
    token: u64,
) -> bool {
    let matches = slot
        .borrow()
        .as_ref()
        .is_some_and(|recording| recording.token() == token);
    if !matches {
        return false;
    }
    starting.set(false);
    slot.replace(None)
        .is_some_and(|recording| recording.is_running())
}

impl Screenshots {
    fn recordings_folder() -> PathBuf {
        let folder = config::get::<groups::Screenshots>().recording_folder;
        if folder.is_empty() {
            user::folder(user::Folder::Videos)
                .unwrap_or_else(meridian_dirs::home)
                .join("Screencasts")
        } else {
            PathBuf::from(folder)
        }
    }

    fn recorder_options() -> Vec<String> {
        let settings = config::get::<groups::Screenshots>();
        let quality = match settings.recording_quality {
            groups::RecordingQuality::Standard => "standard",
            groups::RecordingQuality::High => "high",
        };
        let mut options = vec!["--quality".to_owned(), quality.to_owned()];
        if settings.recording_system_sound {
            options.push("--system-sound".to_owned());
        }
        if settings.recording_microphone {
            options.push("--microphone".to_owned());
        }
        options
    }

    /// Whether a recording is being made.
    pub fn recording(&self) -> bool {
        self.recording
            .borrow()
            .as_ref()
            .is_some_and(Recording::is_running)
    }

    /// Whether a recording is starting or running.
    pub(super) fn recording_active(&self) -> bool {
        self.recording.borrow().is_some() || self.starting_recording.get()
    }

    fn stop_requested_while_starting(&self, token: u64) -> bool {
        self.recording
            .borrow()
            .as_ref()
            .is_some_and(|recording| recording.token() == token && recording.stop_requested())
    }

    fn clear_recording(&self, token: u64) -> bool {
        clear_recording_slot(&self.recording, &self.starting_recording, token)
    }

    fn cancel_if_stop_requested(&self, token: u64) -> bool {
        if !self.stop_requested_while_starting(token) {
            return false;
        }
        self.clear_recording(token);
        true
    }

    /// How long the recording being made has run, in microseconds.
    pub fn recorded_for(&self) -> Option<i64> {
        self.recording
            .borrow()
            .as_ref()
            .and_then(Recording::began)
            .map(|began| i64::try_from(began.elapsed().as_micros()).unwrap_or(i64::MAX))
    }

    /// Opens the tool set to record, as a click to record asks.
    pub fn open_to_record(self: &Rc<Self>) {
        self.tell(super::tool::Message::Open {
            connector: None,
            video: true,
        });
    }

    /// Calls `changed` whenever a recording starts or ends, until what this
    /// returns is dropped.
    pub fn follow_recording(self: &Rc<Self>, changed: impl Fn(bool) + 'static) -> Following {
        let id = self.next_follower.get();
        self.next_follower.set(id + 1);
        self.recording_followers
            .borrow_mut()
            .push((id, Rc::new(changed)));
        Following {
            screenshots: Rc::downgrade(self),
            id,
        }
    }

    fn tell_followers(&self) {
        let recording = self.recording();
        let followers: Vec<Follower> = self
            .recording_followers
            .borrow()
            .iter()
            .map(|(_, changed)| Rc::clone(changed))
            .collect();
        for changed in followers {
            changed(recording);
        }
    }

    pub fn stop_recording(&self) {
        if let Some(recording) = self.recording.borrow().as_ref() {
            recording.stop();
        }
    }

    pub(super) fn record(
        self: &Rc<Self>,
        source: Source,
        thumbnail: Option<zbus::zvariant::Value<'static>>,
    ) {
        if self.recording_active() || self.starting_recording.replace(true) {
            return;
        }
        let token = next_recording_token();
        self.recording.replace(Some(Recording::Starting {
            token,
            stop_requested: Cell::new(false),
        }));
        // Its name is from the time it starts.
        // Translators: a file name, with the date and time as strftime writes them.
        let name =
            jiff::fmt::strtime::format(tr!("screencast-from-y-m-d-h"), &meridian_time::now())
                .unwrap_or_else(|_| tr!("screencast-mp4"));
        let (weak, folder) = (Rc::downgrade(self), Self::recordings_folder());
        let mut arguments = match source {
            Source::Display { connector, area } => {
                let mut arguments = vec!["--output".to_owned(), connector];
                if let Some([x, y, width, height]) = area {
                    arguments.extend(["--area".to_owned(), format!("{x},{y},{width}x{height}")]);
                }
                arguments
            }
            Source::Window(identifier) => vec!["--window".to_owned(), identifier],
        };
        arguments.extend(Self::recorder_options());
        meridian_loop::spawn(run_recording(
            weak, token, folder, arguments, name, thumbnail,
        ));
    }

    async fn finish_failed_start(&self, token: u64, detail: &str) {
        let stop_requested = self.stop_requested_while_starting(token);
        self.clear_recording(token);
        if stop_requested {
            return;
        }
        tracing::warn!("no recording: {detail}");
        notify_recording_failed(detail).await;
    }

    async fn handle_recording_exit(
        self: &Rc<Self>,
        ended: std::io::Result<std::process::ExitStatus>,
        stderr: &str,
        output: (PathBuf, String, Option<zbus::zvariant::Value<'static>>),
    ) {
        let (part, name, thumbnail) = output;
        match ended {
            Ok(status) if status.success() => {}
            Ok(status) => {
                let detail = failure_detail(stderr, &status.to_string());
                tracing::warn!("the recording failed ({status}): {detail}");
                discard(part);
                notify_recording_failed(&detail).await;
                return;
            }
            Err(error) => {
                let detail = error.to_string();
                tracing::warn!("the recording failed: {detail}");
                discard(part);
                notify_recording_failed(&detail).await;
                return;
            }
        }
        let check = part.clone();
        let part_exists = meridian_loop::off_thread(move || check.exists())
            .await
            .unwrap_or(false);
        if !part_exists {
            return;
        }
        self.keep_recording(part, name, thumbnail).await;
    }

    async fn keep_recording(
        self: &Rc<Self>,
        part: PathBuf,
        name: String,
        thumbnail: Option<zbus::zvariant::Value<'static>>,
    ) {
        let shown = part.display().to_string();
        let named = meridian_loop::off_thread(move || name_new(&part, &name))
            .await
            .map_err(|_| std::io::Error::other("recording rename panicked"))
            .and_then(|res| res)
            .map_err(|source| ShotError::Unsaved { shown, source });
        let path = match named {
            Ok(path) => path,
            Err(error) => {
                tracing::warn!("{error}");
                return;
            }
        };
        self.copy_file(&path);
        let mut hints = Vec::new();
        if let Some(thumbnail) = thumbnail {
            hints.push(("image-data", thumbnail));
        }
        self.notify(
            path,
            "camera-video-symbolic",
            &tr!("screen-recorded"),
            true,
            hints,
        )
        .await;
    }
}

async fn run_recording(
    weak: Weak<Screenshots>,
    token: u64,
    folder: PathBuf,
    arguments: Vec<String>,
    name: String,
    thumbnail: Option<zbus::zvariant::Value<'static>>,
) {
    let part = match super::part_in(&folder, "screencast").await {
        Ok(part) => part,
        Err(error) => {
            if let Some(screenshots) = weak.upgrade() {
                screenshots
                    .finish_failed_start(token, &error.to_string())
                    .await;
            }
            return;
        }
    };
    if weak
        .upgrade()
        .is_none_or(|screenshots| screenshots.cancel_if_stop_requested(token))
    {
        return;
    }
    let program = recorder_binary().await;
    let Some(screenshots) = weak.upgrade() else {
        return;
    };
    if screenshots.cancel_if_stop_requested(token) {
        return;
    }
    let mut recorder = match spawn_recorder(&program, &part, arguments) {
        Ok(recorder) => recorder,
        Err(error) => {
            screenshots
                .finish_failed_start(token, &error.to_string())
                .await;
            return;
        }
    };
    screenshots.starting_recording.set(false);
    let stdin = recorder.stdin.take();
    let stderr = recorder.stderr.take();
    screenshots.recording.replace(Some(Recording::Running {
        token,
        input: RefCell::new(stdin),
        began: Instant::now(),
    }));
    screenshots.tell_followers();
    drop(screenshots);
    let (ended, stderr_text) =
        futures_util::future::join(recorder.status(), read_bounded_stderr(stderr)).await;
    let Some(screenshots) = weak.upgrade() else {
        return;
    };
    if screenshots.clear_recording(token) {
        screenshots.tell_followers();
    }
    screenshots
        .handle_recording_exit(ended, &stderr_text, (part, name, thumbnail))
        .await;
}

async fn resolve_recorder_binary(override_path: Option<OsString>) -> String {
    if let Some(path) = override_path.filter(|path| !path.is_empty()) {
        return path.to_string_lossy().into_owned();
    }
    meridian_loop::off_thread(|| {
        meridian_desktop::system::find_binary("meridian-recorder", BINDIR).map_or_else(
            || "meridian-recorder".to_owned(),
            |path| path.to_string_lossy().into_owned(),
        )
    })
    .await
    .unwrap_or_else(|_| "meridian-recorder".to_owned())
}

async fn recorder_binary() -> String {
    resolve_recorder_binary(std::env::var_os("MERIDIAN_RECORDER")).await
}

fn spawn_recorder(
    program: &str,
    part: &Path,
    mut arguments: Vec<String>,
) -> Result<async_process::Child, ShotError> {
    arguments.push(part.to_string_lossy().into_owned());
    let (mut command, _) = crate::apps::scoped_command(
        program,
        "meridian-recorder",
        "background.slice",
        Some("Meridian screen recording"),
    );
    command
        .args(&arguments)
        .stdin(async_process::Stdio::piped())
        .stderr(async_process::Stdio::piped())
        .spawn()
        .map_err(|error| ShotError::Unrecorded(error.to_string()))
}

async fn read_bounded(mut reader: impl AsyncRead + Unpin) -> String {
    let mut collected = Vec::new();
    let mut chunk = [0_u8; 1024];
    loop {
        match reader.read(&mut chunk).await {
            Ok(0) | Err(_) => break,
            Ok(read) => {
                let room = MAX_RECORDER_STDERR_BYTES.saturating_sub(collected.len());
                if room > 0 {
                    collected.extend_from_slice(&chunk[..read.min(room)]);
                }
            }
        }
    }
    String::from_utf8_lossy(&collected).trim().to_owned()
}

async fn read_bounded_stderr(stderr: Option<async_process::ChildStderr>) -> String {
    match stderr {
        Some(stderr) => read_bounded(stderr).await,
        None => String::new(),
    }
}

fn failure_detail(stderr: &str, fallback: &str) -> String {
    stderr
        .lines()
        .rev()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or(fallback)
        .to_owned()
}

async fn notify_recording_failed(detail: &str) {
    let app = tr!("screenshot");
    let summary = tr!("recording-failed");
    let notice = notify::Notice {
        app: &app,
        replaces: 0,
        icon: "camera-video-symbolic",
        summary: &summary,
        body: detail,
        actions: &[],
        hints: HashMap::new(),
    };
    if let Err(error) = notify::post(notice).await {
        tracing::warn!("a recording failure was not told of: {error}");
    }
}

fn discard(part: PathBuf) {
    meridian_loop::spawn(async move {
        if let Ok(Err(error)) = meridian_loop::off_thread(move || std::fs::remove_file(part)).await
            && error.kind() != std::io::ErrorKind::NotFound
        {
            tracing::warn!("a recording that failed is left: {error}");
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_stderr_reader_caps_output_at_limit() {
        let oversized = vec![b'x'; MAX_RECORDER_STDERR_BYTES + 2048];
        let captured = zbus::block_on(read_bounded(&oversized[..]));
        assert_eq!(captured.len(), MAX_RECORDER_STDERR_BYTES);
    }

    #[test]
    fn failure_detail_prefers_last_non_empty_stderr_line() {
        assert_eq!(
            failure_detail("first line\n  real error  \n\n", "exit status: 1"),
            "real error"
        );
        assert_eq!(failure_detail("   \n", "exit status: 1"), "exit status: 1");
    }

    #[test]
    fn stop_during_starting_marks_stop_requested() {
        let recording = Recording::Starting {
            token: 1,
            stop_requested: Cell::new(false),
        };
        assert!(!recording.is_running());
        assert!(!recording.stop_requested());
        recording.stop();
        assert!(recording.stop_requested());
    }

    #[test]
    fn stale_recording_token_does_not_clear_newer_recording() {
        let first = next_recording_token();
        let second = next_recording_token();
        assert!(second > first);

        let slot = RefCell::new(Some(Recording::Starting {
            token: second,
            stop_requested: Cell::new(false),
        }));
        let starting = Cell::new(true);

        assert!(!clear_recording_slot(&slot, &starting, first));
        assert!(starting.get());
        assert_eq!(slot.borrow().as_ref().map(Recording::token), Some(second));

        assert!(!clear_recording_slot(&slot, &starting, second));
        assert!(!starting.get());
        assert!(slot.borrow().is_none());

        let third = next_recording_token();
        slot.replace(Some(Recording::Running {
            token: third,
            input: RefCell::new(None),
            began: Instant::now(),
        }));
        assert!(!clear_recording_slot(&slot, &starting, second));
        assert_eq!(slot.borrow().as_ref().map(Recording::token), Some(third));
        assert!(clear_recording_slot(&slot, &starting, third));
        assert!(slot.borrow().is_none());
    }

    #[test]
    fn resolve_recorder_binary_honors_override_synchronously_and_probes_off_thread() {
        use std::task::{Context, Poll, Waker};

        let mut context = Context::from_waker(Waker::noop());
        let mut fast = std::pin::pin!(resolve_recorder_binary(Some(OsString::from(
            "/custom/meridian-recorder"
        ))));
        assert_eq!(
            fast.as_mut().poll(&mut context),
            Poll::Ready("/custom/meridian-recorder".to_owned())
        );

        let probed = zbus::block_on(resolve_recorder_binary(Some(OsString::new())));
        assert!(probed.ends_with("meridian-recorder"), "{probed}");
        let probed_none = zbus::block_on(resolve_recorder_binary(None));
        assert!(probed_none.ends_with("meridian-recorder"), "{probed_none}");
    }
}
