//! Seamless-only refresh-rate policy for physical displays: caps refresh rate
//! automatically under `power-saver` or per-app window rules, and optionally
//! steps down on static screens or steady video cadence using only modes
//! proven to switch without `DRM_MODE_ATOMIC_ALLOW_MODESET`.

use std::time::{Duration, Instant};

use meridian_kms::{Commit, Crtc, Device, Request, drm::control::Mode};

use crate::window::WindowId;

/// Upper bound for automatic `power-saver` refresh cap (60.5 Hz covers 59.94 / 60.0x modes).
pub(super) const POWER_SAVER_MAX_MILLIHERTZ: i32 = 60_500;
/// Lower bound for opt-in static-screen and video step-down (29.5 Hz covers 29.97 / 30 Hz modes).
pub(super) const IDLE_MIN_MILLIHERTZ: i32 = 29_500;
/// Quiet dwell before stepping refresh rate down when opted in.
pub(super) const IDLE_DWELL: Duration = Duration::from_secs(2);
/// Gap after the last video commit before treating playback as stopped.
pub(super) const VIDEO_STOPPED: Duration = Duration::from_millis(300);

const CAP_TOLERANCE_MILLIHERTZ: i32 = 500;
const VIDEO_SAMPLES: usize = 12;
const VIDEO_MIN_SAMPLES: usize = 8;
const VIDEO_MIN_MILLIHERTZ: i32 = 22_000;
const VIDEO_MAX_MILLIHERTZ: i32 = 61_000;
const STANDARD_VIDEO_MILLIHERTZ: [i32; 8] = [
    23_976, 24_000, 25_000, 29_970, 30_000, 50_000, 59_940, 60_000,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum FrameActivity {
    Passive,
    Visual,
    Input,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct TargetInputs {
    pub power_saver: bool,
    pub adaptive_enabled: bool,
    pub following: bool,
    pub animating: bool,
    pub app_cap_hz: Option<u32>,
    pub now: Instant,
}

pub(super) fn mode_millihertz(mode: Mode) -> i32 {
    crate::outputs::Mode::from(mode).refresh
}

fn cap_millihertz(cap_hz: u32) -> i32 {
    let mhz = u64::from(cap_hz)
        .saturating_mul(1000)
        .saturating_add(u64::from(CAP_TOLERANCE_MILLIHERTZ.cast_unsigned()));
    i32::try_from(mhz).unwrap_or(i32::MAX)
}

fn mode_period(mode: Mode) -> Duration {
    let mhz = mode_millihertz(mode);
    if mhz > 0 {
        Duration::from_nanos(1_000_000_000_000 / u64::from(mhz.cast_unsigned()))
    } else {
        Duration::from_millis(16)
    }
}

/// Highest seamless mode at `ceiling`'s pixel size with refresh `<= max_mhz`
/// and strictly lower than `ceiling`.
pub(super) fn capped_candidate(ceiling: Mode, seamless: &[Mode], max_mhz: i32) -> Option<Mode> {
    let target_size = ceiling.size();
    let ceiling_hz = mode_millihertz(ceiling);
    if ceiling_hz <= max_mhz {
        return None;
    }
    seamless
        .iter()
        .copied()
        .filter(|mode| {
            let hz = mode_millihertz(*mode);
            mode.size() == target_size && hz < ceiling_hz && hz <= max_mhz
        })
        .max_by_key(|mode| mode_millihertz(*mode))
}

/// Highest seamless mode at `configured`'s pixel size with refresh `<= 60 Hz`
/// and strictly lower than `configured`.
pub(super) fn power_saver_candidate(configured: Mode, seamless: &[Mode]) -> Option<Mode> {
    capped_candidate(configured, seamless, POWER_SAVER_MAX_MILLIHERTZ)
}

/// Lowest seamless mode at `ceiling`'s pixel size with refresh `>= 30 Hz` and
/// strictly lower than `ceiling`.
pub(super) fn idle_step_down_candidate(ceiling: Mode, seamless: &[Mode]) -> Option<Mode> {
    let target_size = ceiling.size();
    let ceiling_hz = mode_millihertz(ceiling);
    seamless
        .iter()
        .copied()
        .filter(|mode| {
            let hz = mode_millihertz(*mode);
            mode.size() == target_size && hz < ceiling_hz && hz >= IDLE_MIN_MILLIHERTZ
        })
        .min_by_key(|mode| mode_millihertz(*mode))
}

fn is_exact_multiple(mode_mhz: i32, video_mhz: i32) -> bool {
    if mode_mhz <= 0 || video_mhz <= 0 {
        return false;
    }
    let mode = u64::from(mode_mhz.cast_unsigned());
    let video = u64::from(video_mhz.cast_unsigned());
    let multiple = ((mode + video / 2) / video).max(1);
    let expected = multiple.saturating_mul(video);
    let tolerance = (mode * 15 / 1000).max(500);
    mode.abs_diff(expected) <= tolerance
}

fn is_standard_video_rate(fps_mhz: i32) -> bool {
    STANDARD_VIDEO_MILLIHERTZ.iter().any(|&rate| {
        let tolerance = u64::from((rate * 15 / 1000).max(500).cast_unsigned());
        u64::from(fps_mhz.abs_diff(rate)) <= tolerance
    })
}

/// Lowest seamless mode at `ceiling`'s pixel size with refresh `>= 30 Hz`,
/// strictly lower than `ceiling`, and an exact integer multiple of `video_mhz`.
pub(super) fn video_step_down_candidate(
    ceiling: Mode,
    seamless: &[Mode],
    video_mhz: i32,
) -> Option<Mode> {
    let target_size = ceiling.size();
    let ceiling_hz = mode_millihertz(ceiling);
    seamless
        .iter()
        .copied()
        .filter(|mode| {
            let hz = mode_millihertz(*mode);
            mode.size() == target_size
                && hz < ceiling_hz
                && hz >= IDLE_MIN_MILLIHERTZ
                && is_exact_multiple(hz, video_mhz)
        })
        .min_by_key(|mode| mode_millihertz(*mode))
}

#[derive(Debug, Clone, Default)]
struct VideoCadence {
    window: Option<WindowId>,
    last_frames: u64,
    last_at: Option<Instant>,
    explicit_video: bool,
    intervals: [Duration; VIDEO_SAMPLES],
    commits: [u64; VIDEO_SAMPLES],
    counted: usize,
    quiet_since: Option<Instant>,
}

impl VideoCadence {
    fn clear(&mut self) {
        *self = Self::default();
    }

    fn note_input(&mut self) {
        self.quiet_since = None;
    }

    fn sync_window(
        &mut self,
        id: WindowId,
        frames: u64,
        at: Instant,
        explicit_video: bool,
    ) -> bool {
        if self.window != Some(id) {
            self.clear();
            self.window = Some(id);
            self.last_frames = frames;
            self.last_at = Some(at);
            self.explicit_video = explicit_video;
            self.quiet_since = Some(at);
            return false;
        }
        self.explicit_video = explicit_video;
        if frames <= self.last_frames {
            return false;
        }
        let delta_frames = frames - self.last_frames;
        self.last_frames = frames;
        if self.quiet_since.is_none() {
            self.quiet_since = Some(at);
        }
        if let Some(prev) = self.last_at.filter(|&prev| at > prev) {
            let interval = at - prev;
            if interval >= VIDEO_STOPPED {
                self.counted = 0;
                self.quiet_since = Some(at);
            } else {
                let slot = self.counted % VIDEO_SAMPLES;
                self.intervals[slot] = interval;
                self.commits[slot] = delta_frames;
                self.counted += 1;
            }
        }
        self.last_at = Some(at);
        true
    }

    fn steady_millihertz(
        &self,
        now: Instant,
        configured_period: Duration,
        hold_while_idle: bool,
    ) -> Option<i32> {
        if self.counted < VIDEO_MIN_SAMPLES {
            return None;
        }
        let last = self.last_at?;
        let quiet = self.quiet_since?;
        if now.saturating_duration_since(quiet) < IDLE_DWELL {
            return None;
        }
        if now.saturating_duration_since(last) >= VIDEO_STOPPED
            && !(hold_while_idle && last.saturating_duration_since(quiet) >= IDLE_DWELL)
        {
            return None;
        }
        let samples = self.counted.min(VIDEO_SAMPLES);
        let total_ns: u128 = self.intervals[..samples]
            .iter()
            .map(Duration::as_nanos)
            .sum();
        let total_frames: u128 = self.commits[..samples]
            .iter()
            .map(|&count| u128::from(count.max(1)))
            .sum();
        let mean_ns = total_ns / total_frames.max(1);
        if mean_ns == 0 {
            return None;
        }
        let fps_mhz = i32::try_from((1_000_000_000_000u128 + mean_ns / 2) / mean_ns).ok()?;
        if !(VIDEO_MIN_MILLIHERTZ..=VIDEO_MAX_MILLIHERTZ).contains(&fps_mhz) {
            return None;
        }
        if !self.explicit_video && !is_standard_video_rate(fps_mhz) {
            return None;
        }
        let pct_tol = mean_ns * 12 / 100;
        let grid_tol = configured_period.as_nanos().saturating_mul(115) / 100;
        let tolerance = pct_tol.max(grid_tol);
        let steady = self.intervals[..samples]
            .iter()
            .zip(&self.commits[..samples])
            .all(|(interval, &count)| {
                let per_frame = interval.as_nanos() / u128::from(count.max(1));
                per_frame.abs_diff(mean_ns) <= tolerance
            });
        steady.then_some(fps_mhz)
    }

    fn remaining_deadline(&self, now: Instant) -> Option<Duration> {
        let last = self.last_at?;
        if now.saturating_duration_since(last) >= VIDEO_STOPPED {
            return None;
        }
        let quiet = self.quiet_since?;
        IDLE_DWELL
            .checked_sub(now.saturating_duration_since(quiet))
            .filter(|remaining| !remaining.is_zero())
    }
}

#[derive(Debug, Clone)]
pub(super) struct Policy {
    configured: Mode,
    configured_seamless: bool,
    seamless: Vec<Mode>,
    probed: bool,
    idle_since: Option<Instant>,
    video: VideoCadence,
}

impl Policy {
    pub(super) fn new(configured: Mode) -> Self {
        Self {
            configured,
            configured_seamless: true,
            seamless: Vec::new(),
            probed: false,
            idle_since: None,
            video: VideoCadence::default(),
        }
    }

    pub(super) fn set_configured(&mut self, mode: Mode) {
        if self.configured != mode {
            self.configured = mode;
            self.configured_seamless = true;
            self.seamless.clear();
            self.probed = false;
            self.idle_since = None;
            self.video.clear();
        }
    }

    pub(super) fn configured(&self) -> Mode {
        self.configured
    }

    pub(super) fn invalidate_probe(&mut self) {
        self.configured_seamless = true;
        self.seamless.clear();
        self.probed = false;
        self.idle_since = None;
        self.video.clear();
    }

    pub(super) fn probed(&self) -> bool {
        self.probed
    }

    pub(super) fn has_seamless(&self) -> bool {
        !self.seamless.is_empty()
    }

    #[cfg(test)]
    pub(super) fn set_probed_for_test(&mut self, seamless: Vec<Mode>) {
        self.seamless = seamless;
        self.probed = true;
    }

    pub(super) fn seamless_lower_millihertz(&self) -> Vec<i32> {
        let size = self.configured.size();
        let configured_hz = mode_millihertz(self.configured);
        let mut rates: Vec<i32> = self
            .seamless
            .iter()
            .copied()
            .filter(|mode| mode.size() == size)
            .map(mode_millihertz)
            .filter(|&hz| hz > 0 && hz < configured_hz)
            .collect();
        rates.sort_unstable_by(|a, b| b.cmp(a));
        rates.dedup();
        rates
    }

    pub(super) fn probe(&mut self, device: &Device, crtc: &Crtc, listed: &[Mode]) {
        self.seamless.clear();
        let size = self.configured.size();
        for &candidate in listed {
            if candidate == self.configured || candidate.size() != size {
                continue;
            }
            if test_seamless_mode(device, crtc, candidate) {
                self.seamless.push(candidate);
            }
        }
        self.probed = true;
    }

    pub(super) fn is_seamless(&self, mode: Mode) -> bool {
        (mode == self.configured && self.configured_seamless) || self.seamless.contains(&mode)
    }

    /// Drops `mode` from the seamless list if a kernel check later rejects it.
    /// Rejecting `configured` disables seamless step-down so the next commit
    /// restores the configured mode with `ALLOW_MODESET`.
    pub(super) fn reject(&mut self, mode: Mode) {
        if mode == self.configured {
            self.configured_seamless = false;
            self.seamless.clear();
        } else {
            self.seamless.retain(|&kept| kept != mode);
        }
    }

    pub(super) fn note_activity(&mut self) {
        self.idle_since = None;
    }

    pub(super) fn note_input(&mut self) {
        self.idle_since = None;
        self.video.note_input();
    }

    pub(super) fn note_frame(&mut self, activity: FrameActivity) {
        match activity {
            FrameActivity::Passive => {}
            FrameActivity::Visual => self.note_activity(),
            FrameActivity::Input => self.note_input(),
        }
    }

    pub(super) fn note_video_candidate(
        &mut self,
        id: WindowId,
        frames: u64,
        committed: Instant,
        explicit_video: bool,
    ) -> bool {
        self.video
            .sync_window(id, frames, committed, explicit_video)
    }

    pub(super) fn clear_video(&mut self) {
        self.video.clear();
    }

    pub(super) fn note_idle(&mut self, now: Instant) -> bool {
        if self.idle_since.is_none() {
            self.idle_since = Some(now);
            return true;
        }
        false
    }

    pub(super) fn idle_remaining(&self, now: Instant) -> Option<Duration> {
        let since = self.idle_since?;
        IDLE_DWELL
            .checked_sub(now.saturating_duration_since(since))
            .filter(|remaining| !remaining.is_zero())
    }

    pub(super) fn next_deadline(&self, now: Instant) -> Option<Duration> {
        if self.probed && self.seamless.is_empty() {
            return None;
        }
        match (self.idle_remaining(now), self.video.remaining_deadline(now)) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    fn ceiling_mode(&self, power_saver: bool, app_cap_hz: Option<u32>) -> Mode {
        let power_ceiling = if power_saver {
            power_saver_candidate(self.configured, &self.seamless).unwrap_or(self.configured)
        } else {
            self.configured
        };
        let Some(cap_hz) = app_cap_hz.filter(|&hz| hz > 0) else {
            return power_ceiling;
        };
        let limit_millihertz = cap_millihertz(cap_hz);
        if mode_millihertz(power_ceiling) <= limit_millihertz {
            power_ceiling
        } else {
            capped_candidate(power_ceiling, &self.seamless, limit_millihertz)
                .unwrap_or(power_ceiling)
        }
    }

    pub(super) fn target_mode(&self, inputs: TargetInputs) -> Mode {
        let ceiling = self.ceiling_mode(inputs.power_saver, inputs.app_cap_hz);
        if !inputs.adaptive_enabled || inputs.following || inputs.animating {
            return ceiling;
        }
        if self
            .idle_since
            .is_some_and(|since| inputs.now.saturating_duration_since(since) >= IDLE_DWELL)
        {
            return idle_step_down_candidate(ceiling, &self.seamless).unwrap_or(ceiling);
        }
        if let Some(video_mhz) = self.video.steady_millihertz(
            inputs.now,
            mode_period(self.configured),
            self.idle_since.is_some(),
        ) {
            return video_step_down_candidate(ceiling, &self.seamless, video_mhz)
                .unwrap_or(ceiling);
        }
        ceiling
    }
}

fn test_seamless_mode(device: &Device, crtc: &Crtc, mode: Mode) -> bool {
    let Ok(blob) = device.blob_of(&mode) else {
        return false;
    };
    let mut request = Request::new();
    if request
        .set(crtc.handle, &crtc.props, "MODE_ID", blob.id())
        .is_err()
    {
        return false;
    }
    device.test(&request, Commit::default())
}

#[cfg(test)]
pub(super) fn fake_mode(width: u16, height: u16, hz: u32) -> Mode {
    let clock = (u64::from(width) * u64::from(height) * u64::from(hz) / 1000) as u32;
    let raw = drm_ffi::drm_mode_modeinfo {
        clock,
        hdisplay: width,
        hsync_start: width,
        hsync_end: width,
        htotal: width,
        hskew: 0,
        vdisplay: height,
        vsync_start: height,
        vsync_end: height,
        vtotal: height,
        vscan: 0,
        vrefresh: hz,
        flags: 0,
        type_: 0,
        name: [0; 32],
    };
    Mode::from(raw)
}

#[cfg(test)]
mod tests;
