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
mod tests {
    use super::*;

    fn inputs(now: Instant) -> TargetInputs {
        TargetInputs {
            power_saver: false,
            adaptive_enabled: false,
            following: false,
            animating: false,
            app_cap_hz: None,
            now,
        }
    }

    fn feed_steady_video(
        policy: &mut Policy,
        id: WindowId,
        start: Instant,
        fps_mhz: u64,
        duration: Duration,
        explicit_video: bool,
    ) -> Instant {
        let interval = Duration::from_nanos(1_000_000_000_000 / fps_mhz);
        let mut at = start;
        let mut frame = if policy.video.window == Some(id) {
            policy.video.last_frames + 1
        } else {
            1
        };
        policy.note_video_candidate(id, frame, at, explicit_video);
        while at.saturating_duration_since(start) <= duration {
            at += interval;
            frame += 1;
            policy.note_video_candidate(id, frame, at, explicit_video);
            policy.note_activity();
        }
        at
    }

    #[test]
    fn power_saver_picks_highest_seamless_mode_at_or_below_60hz() {
        let m120 = fake_mode(1800, 2880, 120);
        let m90 = fake_mode(1800, 2880, 90);
        let m60 = fake_mode(1800, 2880, 60);
        let m48 = fake_mode(1800, 2880, 48);
        let m30 = fake_mode(1800, 2880, 30);
        let other_size = fake_mode(1000, 1000, 60);

        let picked = power_saver_candidate(m120, &[m90, m60, m48, m30, other_size]);
        assert_eq!(picked, Some(m60));

        assert_eq!(power_saver_candidate(m60, &[m120, m48]), None);
        assert_eq!(power_saver_candidate(m120, &[]), None);
    }

    #[test]
    fn policy_applies_power_saver_and_opt_in_idle_dwell_with_instant_restore() {
        let m120 = fake_mode(1800, 2880, 120);
        let m60 = fake_mode(1800, 2880, 60);
        let m30 = fake_mode(1800, 2880, 30);
        let m24 = fake_mode(1800, 2880, 24);

        let mut policy = Policy::new(m120);
        policy.seamless = vec![m60, m30, m24];
        policy.probed = true;

        let t0 = Instant::now();
        assert_eq!(policy.target_mode(inputs(t0)), m120);
        assert_eq!(
            policy.target_mode(TargetInputs {
                power_saver: true,
                ..inputs(t0)
            }),
            m60
        );

        assert!(policy.note_idle(t0));
        assert_eq!(
            policy.target_mode(TargetInputs {
                adaptive_enabled: true,
                ..inputs(t0 + Duration::from_secs(1))
            }),
            m120
        );
        assert_eq!(
            policy.target_mode(TargetInputs {
                adaptive_enabled: true,
                ..inputs(t0 + IDLE_DWELL)
            }),
            m30
        );
        policy.note_activity();
        assert_eq!(
            policy.target_mode(TargetInputs {
                adaptive_enabled: true,
                ..inputs(t0 + IDLE_DWELL + Duration::from_secs(1))
            }),
            m120
        );
    }

    #[test]
    fn rejecting_configured_mode_allows_modeset_recovery_and_disables_step_down() {
        let m120 = fake_mode(1800, 2880, 120);
        let m60 = fake_mode(1800, 2880, 60);
        let mut policy = Policy::new(m120);
        policy.seamless = vec![m60];
        policy.probed = true;
        assert!(policy.is_seamless(m120));

        policy.reject(m120);
        assert!(!policy.is_seamless(m120));
        assert!(!policy.is_seamless(m60));
        assert_eq!(
            policy.target_mode(TargetInputs {
                power_saver: true,
                adaptive_enabled: true,
                ..inputs(Instant::now())
            }),
            m120
        );
    }

    #[test]
    fn idle_remaining_tracks_leftover_dwell_for_timer_rearm() {
        let m120 = fake_mode(1800, 2880, 120);
        let mut policy = Policy::new(m120);
        let t0 = Instant::now();
        assert_eq!(policy.idle_remaining(t0), None);
        policy.note_idle(t0);
        assert_eq!(
            policy.idle_remaining(t0 + Duration::from_millis(400)),
            Some(IDLE_DWELL.saturating_sub(Duration::from_millis(400)))
        );
        assert_eq!(policy.idle_remaining(t0 + IDLE_DWELL), None);
    }

    #[test]
    fn seamless_lower_millihertz_filters_same_size_lower_rates_sorted_descending() {
        let m90 = fake_mode(1800, 2880, 90);
        let m120 = fake_mode(1800, 2880, 120);
        let m50 = fake_mode(1800, 2880, 50);
        let m48 = fake_mode(1800, 2880, 48);
        let m30 = fake_mode(1800, 2880, 30);
        let other = fake_mode(1000, 1000, 60);

        let mut policy = Policy::new(m90);
        policy.seamless = vec![m30, m120, m48, m50, m48, other];
        policy.probed = true;

        assert_eq!(
            policy.seamless_lower_millihertz(),
            vec![50_000, 48_000, 30_000]
        );
    }

    #[test]
    fn video_cadence_on_120hz_family_steps_30_and_60_to_60hz_and_keeps_24_at_120hz() {
        let m120 = fake_mode(1800, 2880, 120);
        let m60 = fake_mode(1800, 2880, 60);
        let t0 = Instant::now();

        for (fps_mhz, expected) in [
            (23_976, m120),
            (24_000, m120),
            (25_000, m120),
            (29_970, m60),
            (30_000, m60),
            (50_000, m120),
            (59_940, m60),
            (60_000, m60),
        ] {
            let mut policy = Policy::new(m120);
            policy.seamless = vec![m60];
            policy.probed = true;
            let now = feed_steady_video(
                &mut policy,
                WindowId(1),
                t0,
                fps_mhz,
                IDLE_DWELL + Duration::from_millis(100),
                true,
            );
            assert_eq!(
                policy.target_mode(TargetInputs {
                    adaptive_enabled: true,
                    ..inputs(now)
                }),
                expected,
                "fps_mhz={fps_mhz} on [120, 60]"
            );
        }
    }

    #[test]
    fn video_cadence_on_90hz_family_matches_48_50_and_30hz_exact_multiples() {
        let m90 = fake_mode(1800, 2880, 90);
        let m50 = fake_mode(1800, 2880, 50);
        let m48 = fake_mode(1800, 2880, 48);
        let m30 = fake_mode(1800, 2880, 30);
        let t0 = Instant::now();

        for (fps_mhz, expected) in [
            (23_976, m48),
            (24_000, m48),
            (25_000, m50),
            (29_970, m30),
            (30_000, m30),
            (50_000, m50),
            (59_940, m90),
            (60_000, m90),
        ] {
            let mut policy = Policy::new(m90);
            policy.seamless = vec![m50, m48, m30];
            policy.probed = true;
            let now = feed_steady_video(
                &mut policy,
                WindowId(1),
                t0,
                fps_mhz,
                IDLE_DWELL + Duration::from_millis(100),
                true,
            );
            assert_eq!(
                policy.target_mode(TargetInputs {
                    adaptive_enabled: true,
                    ..inputs(now)
                }),
                expected,
                "fps_mhz={fps_mhz} on [90, 50, 48, 30]"
            );
        }

        // Vblank-quantized 24 fps (3-4-4-4 vblanks at 90 Hz) still averages 24 fps -> 48 Hz.
        let mut policy = Policy::new(m90);
        policy.seamless = vec![m50, m48, m30];
        policy.probed = true;
        let vblank = Duration::from_nanos(11_111_111);
        let mut at = t0;
        let mut frame = 1u64;
        policy.note_video_candidate(WindowId(1), frame, at, false);
        for cycle in 0..16 {
            for steps in [3u32, 4, 4, 4] {
                at += vblank * steps;
                frame += 1;
                policy.note_video_candidate(WindowId(1), frame, at, false);
                policy.note_activity();
            }
            if cycle == 15 {
                assert_eq!(
                    policy.target_mode(TargetInputs {
                        adaptive_enabled: true,
                        ..inputs(at)
                    }),
                    m48
                );
            }
        }
    }

    #[test]
    fn video_cadence_restores_on_input_animation_vrr_stop_or_game_clear() {
        let m120 = fake_mode(1800, 2880, 120);
        let m60 = fake_mode(1800, 2880, 60);
        let mut policy = Policy::new(m120);
        policy.seamless = vec![m60];
        policy.probed = true;

        let t0 = Instant::now();
        let before_dwell = feed_steady_video(
            &mut policy,
            WindowId(7),
            t0,
            30_000,
            Duration::from_secs(1),
            true,
        );
        assert_eq!(
            policy.target_mode(TargetInputs {
                adaptive_enabled: true,
                ..inputs(before_dwell)
            }),
            m120
        );

        let after_dwell = feed_steady_video(
            &mut policy,
            WindowId(7),
            t0,
            30_000,
            IDLE_DWELL + Duration::from_millis(100),
            true,
        );
        // Opt-in disabled -> stays at configured rate.
        assert_eq!(policy.target_mode(inputs(after_dwell)), m120);
        // Active once opted in.
        assert_eq!(
            policy.target_mode(TargetInputs {
                adaptive_enabled: true,
                ..inputs(after_dwell)
            }),
            m60
        );
        // VRR / tearing suppresses automatic video step-down.
        assert_eq!(
            policy.target_mode(TargetInputs {
                adaptive_enabled: true,
                following: true,
                ..inputs(after_dwell)
            }),
            m120
        );
        // Shell animation restores immediately.
        assert_eq!(
            policy.target_mode(TargetInputs {
                adaptive_enabled: true,
                animating: true,
                ..inputs(after_dwell)
            }),
            m120
        );
        // Stopping video playback restores once VIDEO_STOPPED elapses.
        assert_eq!(
            policy.target_mode(TargetInputs {
                adaptive_enabled: true,
                ..inputs(after_dwell + VIDEO_STOPPED)
            }),
            m120
        );
        // Any user input immediately restores and restarts the dwell.
        policy.note_input();
        assert_eq!(
            policy.target_mode(TargetInputs {
                adaptive_enabled: true,
                ..inputs(after_dwell)
            }),
            m120
        );
        // Switching to a Type::Game window clears video cadence.
        let again = feed_steady_video(
            &mut policy,
            WindowId(7),
            after_dwell + Duration::from_millis(33),
            30_000,
            IDLE_DWELL + Duration::from_millis(100),
            true,
        );
        assert_eq!(
            policy.target_mode(TargetInputs {
                adaptive_enabled: true,
                ..inputs(again)
            }),
            m60
        );
        policy.clear_video();
        assert_eq!(
            policy.target_mode(TargetInputs {
                adaptive_enabled: true,
                ..inputs(again)
            }),
            m120
        );
    }

    #[test]
    fn video_cadence_rejects_unsteady_commits_and_non_standard_unmarked_rates() {
        let m120 = fake_mode(1800, 2880, 120);
        let m80 = fake_mode(1800, 2880, 80);
        let m60 = fake_mode(1800, 2880, 60);
        let t0 = Instant::now();

        // Unmarked (Type::None) 40 fps does not match a standard video rate -> stays 120 Hz.
        let mut policy = Policy::new(m120);
        policy.seamless = vec![m80, m60];
        policy.probed = true;
        let now = feed_steady_video(
            &mut policy,
            WindowId(2),
            t0,
            40_000,
            IDLE_DWELL + Duration::from_millis(100),
            false,
        );
        assert_eq!(
            policy.target_mode(TargetInputs {
                adaptive_enabled: true,
                ..inputs(now)
            }),
            m120
        );

        // Unsteady alternating 16 ms / 50 ms commits -> rejected even with Type::Video.
        let mut jittery = Policy::new(m120);
        jittery.seamless = vec![m60];
        jittery.probed = true;
        let mut at = t0;
        let mut frame = 1u64;
        jittery.note_video_candidate(WindowId(3), frame, at, true);
        for step in 0..80 {
            at += if step % 2 == 0 {
                Duration::from_millis(16)
            } else {
                Duration::from_millis(50)
            };
            frame += 1;
            jittery.note_video_candidate(WindowId(3), frame, at, true);
            jittery.note_activity();
        }
        assert_eq!(
            jittery.target_mode(TargetInputs {
                adaptive_enabled: true,
                ..inputs(at)
            }),
            m120
        );
    }

    #[test]
    fn per_app_refresh_cap_applies_without_opt_in_and_stays_strictly_seamless() {
        let m120 = fake_mode(1800, 2880, 120);
        let m60 = fake_mode(1800, 2880, 60);
        let m90 = fake_mode(1800, 2880, 90);
        let m50 = fake_mode(1800, 2880, 50);
        let m48 = fake_mode(1800, 2880, 48);
        let m30 = fake_mode(1800, 2880, 30);
        let t0 = Instant::now();

        let mut p120 = Policy::new(m120);
        p120.seamless = vec![m60];
        p120.probed = true;

        // Works with adaptive_enabled = false.
        assert_eq!(
            p120.target_mode(TargetInputs {
                app_cap_hz: Some(60),
                ..inputs(t0)
            }),
            m60
        );
        // Focus leaves -> restores immediately.
        assert_eq!(p120.target_mode(inputs(t0)), m120);
        // No seamless mode <= 30 Hz exists -> never forces a non-seamless modeset.
        assert_eq!(
            p120.target_mode(TargetInputs {
                app_cap_hz: Some(30),
                ..inputs(t0)
            }),
            m120
        );
        // Empty seamless list -> stays at configured mode.
        let empty = Policy::new(m120);
        assert_eq!(
            empty.target_mode(TargetInputs {
                app_cap_hz: Some(60),
                ..inputs(t0)
            }),
            m120
        );

        let mut p90 = Policy::new(m90);
        p90.seamless = vec![m50, m48, m30];
        p90.probed = true;
        assert_eq!(
            p90.target_mode(TargetInputs {
                app_cap_hz: Some(60),
                ..inputs(t0)
            }),
            m50
        );
        assert_eq!(
            p90.target_mode(TargetInputs {
                app_cap_hz: Some(48),
                ..inputs(t0)
            }),
            m48
        );
        assert_eq!(
            p90.target_mode(TargetInputs {
                app_cap_hz: Some(30),
                ..inputs(t0)
            }),
            m30
        );
    }

    #[test]
    fn per_app_refresh_cap_combines_monotonically_with_power_saver() {
        let m120 = fake_mode(1800, 2880, 120);
        let m90 = fake_mode(1800, 2880, 90);
        let m60 = fake_mode(1800, 2880, 60);
        let m30 = fake_mode(1800, 2880, 30);
        let t0 = Instant::now();

        let mut p_two = Policy::new(m120);
        p_two.seamless = vec![m90, m60];
        p_two.probed = true;
        // Power-saver (60 Hz) wins over higher per-app cap (90 Hz).
        assert_eq!(
            p_two.target_mode(TargetInputs {
                power_saver: true,
                app_cap_hz: Some(90),
                ..inputs(t0)
            }),
            m60
        );
        // Unsatisfiable 30 Hz app cap under power-saver keeps 60 Hz power-saver ceiling.
        assert_eq!(
            p_two.target_mode(TargetInputs {
                power_saver: true,
                app_cap_hz: Some(30),
                ..inputs(t0)
            }),
            m60
        );

        let mut p_three = Policy::new(m120);
        p_three.seamless = vec![m60, m30];
        p_three.probed = true;
        // Lower 30 Hz app cap wins over 60 Hz power-saver ceiling.
        assert_eq!(
            p_three.target_mode(TargetInputs {
                power_saver: true,
                app_cap_hz: Some(30),
                ..inputs(t0)
            }),
            m30
        );
    }

    #[test]
    fn passive_step_down_frame_preserves_idle_dwell_and_target_mode() {
        let m120 = fake_mode(1800, 2880, 120);
        let m60 = fake_mode(1800, 2880, 60);
        let mut policy = Policy::new(m120);
        policy.seamless = vec![m60];
        policy.probed = true;

        let t0 = Instant::now();
        assert!(policy.note_idle(t0));
        let due = t0 + IDLE_DWELL;
        assert_eq!(
            policy.target_mode(TargetInputs {
                adaptive_enabled: true,
                ..inputs(due)
            }),
            m60
        );

        policy.note_frame(FrameActivity::Passive);
        assert_eq!(
            policy.target_mode(TargetInputs {
                adaptive_enabled: true,
                ..inputs(due)
            }),
            m60
        );

        policy.note_frame(FrameActivity::Visual);
        assert_eq!(
            policy.target_mode(TargetInputs {
                adaptive_enabled: true,
                ..inputs(due + Duration::from_millis(16))
            }),
            m120
        );

        let t1 = due + Duration::from_secs(1);
        assert!(policy.note_idle(t1));
        let due1 = t1 + IDLE_DWELL;
        assert_eq!(
            policy.target_mode(TargetInputs {
                adaptive_enabled: true,
                ..inputs(due1)
            }),
            m60
        );
        policy.note_frame(FrameActivity::Input);
        assert_eq!(
            policy.target_mode(TargetInputs {
                adaptive_enabled: true,
                ..inputs(due1)
            }),
            m120
        );
    }

    #[test]
    fn passive_frame_during_video_cadence_preserves_step_down_and_restores_on_input() {
        let m120 = fake_mode(1800, 2880, 120);
        let m60 = fake_mode(1800, 2880, 60);
        let mut policy = Policy::new(m120);
        policy.seamless = vec![m60];
        policy.probed = true;

        let t0 = Instant::now();
        let after_dwell = feed_steady_video(
            &mut policy,
            WindowId(5),
            t0,
            30_000,
            IDLE_DWELL + Duration::from_millis(100),
            true,
        );
        assert_eq!(
            policy.target_mode(TargetInputs {
                adaptive_enabled: true,
                ..inputs(after_dwell)
            }),
            m60
        );

        policy.note_frame(FrameActivity::Passive);
        assert_eq!(
            policy.target_mode(TargetInputs {
                adaptive_enabled: true,
                ..inputs(after_dwell)
            }),
            m60
        );

        policy.note_frame(FrameActivity::Input);
        assert_eq!(
            policy.target_mode(TargetInputs {
                adaptive_enabled: true,
                ..inputs(after_dwell)
            }),
            m120
        );
    }

    #[test]
    fn quiet_video_pause_holds_step_down_until_idle_dwell_without_bounce() {
        let m120 = fake_mode(1800, 2880, 120);
        let m60 = fake_mode(1800, 2880, 60);
        let m30 = fake_mode(1800, 2880, 30);
        let t0 = Instant::now();

        let mut policy = Policy::new(m120);
        policy.seamless = vec![m60, m30];
        policy.probed = true;

        let after_dwell = feed_steady_video(
            &mut policy,
            WindowId(11),
            t0,
            60_000,
            IDLE_DWELL + Duration::from_millis(100),
            true,
        );
        assert!(policy.note_idle(after_dwell));
        // Steady playback does not schedule 300 ms VIDEO_STOPPED timer wakeups.
        assert_eq!(policy.next_deadline(after_dwell), Some(IDLE_DWELL));

        // Pausing quietly holds 60 Hz across VIDEO_STOPPED and transitions straight to 30 Hz at IDLE_DWELL.
        for offset in [
            VIDEO_STOPPED,
            Duration::from_millis(500),
            IDLE_DWELL.saturating_sub(Duration::from_millis(50)),
        ] {
            assert_eq!(
                policy.target_mode(TargetInputs {
                    adaptive_enabled: true,
                    ..inputs(after_dwell + offset)
                }),
                m60,
                "offset={offset:?}"
            );
        }
        assert_eq!(
            policy.target_mode(TargetInputs {
                adaptive_enabled: true,
                ..inputs(after_dwell + IDLE_DWELL)
            }),
            m30
        );

        // Non-video visual activity after VIDEO_STOPPED restores 120 Hz immediately.
        let mut interrupted = policy.clone();
        interrupted.note_activity();
        assert_eq!(
            interrupted.target_mode(TargetInputs {
                adaptive_enabled: true,
                ..inputs(after_dwell + VIDEO_STOPPED + Duration::from_millis(100))
            }),
            m120
        );

        // Video that stopped before reaching IDLE_DWELL never falsely promotes to 60 Hz.
        let mut short = Policy::new(m120);
        short.seamless = vec![m60, m30];
        short.probed = true;
        let stopped_early = feed_steady_video(
            &mut short,
            WindowId(12),
            t0,
            60_000,
            Duration::from_secs(1),
            true,
        );
        assert!(short.note_idle(stopped_early));
        assert_eq!(
            short.target_mode(TargetInputs {
                adaptive_enabled: true,
                ..inputs(t0 + IDLE_DWELL + Duration::from_millis(100))
            }),
            m120
        );

        // Probed display without seamless lower modes schedules no idle timer.
        let mut single = Policy::new(m120);
        single.probed = true;
        assert!(single.note_idle(t0));
        assert_eq!(single.next_deadline(t0), None);
    }
}
