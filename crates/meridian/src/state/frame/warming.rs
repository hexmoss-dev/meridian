use std::time::{Duration, Instant};

use crate::{outputs::Output, state::State};

// Five 4 MiB shared GPU blocks cover a first toolkit window's tiles, blur,
// shadow, and icons; meridian-vulkan further caps this to 1/128 of device VRAM.
const WARM_HEAP_BYTES: u64 = 20 << 20;
// Waits until the session rests idle and spaces each 4 MiB allocation so
// warming never collides with startup or active input.
pub(super) const WARM_IDLE_STEP: Duration = Duration::from_millis(250);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::state) struct IdleWarming {
    enabled: bool,
    pending: bool,
    due: Option<Instant>,
}

impl IdleWarming {
    pub(in crate::state) fn new(enabled: bool, now: Instant) -> Self {
        Self {
            enabled,
            pending: enabled,
            due: enabled.then_some(now + WARM_IDLE_STEP),
        }
    }

    pub(super) fn enabled(&self) -> bool {
        self.enabled
    }

    pub(in crate::state) fn arm(&mut self, now: Instant) {
        if !self.enabled {
            return;
        }
        self.pending = true;
        self.due = Some(now + WARM_IDLE_STEP);
    }

    pub(super) fn defer(&mut self, now: Instant) {
        if self.enabled && self.pending {
            self.due = Some(now + WARM_IDLE_STEP);
        }
    }

    pub(super) fn due(&self) -> Option<Instant> {
        if self.enabled && self.pending {
            self.due
        } else {
            None
        }
    }

    pub(super) fn ready(&self, now: Instant) -> bool {
        self.due().is_some_and(|at| at <= now)
    }

    pub(super) fn finish(&mut self) {
        self.pending = false;
        self.due = None;
    }
}

pub(super) fn frame_imminent(
    frame_asked: Option<Instant>,
    next_frame: Option<Instant>,
    now: Instant,
) -> bool {
    frame_asked.is_some() || next_frame.is_some_and(|at| at < now + WARM_IDLE_STEP)
}

impl State {
    fn wallpaper_frost(&self) -> Option<[f32; 4]> {
        let dark = self.shell.desktop.look.shell_is_dark();
        self.shell
            .desktop
            .glass
            .then(|| crate::overview::backdrop_color(dark))
    }

    pub(in crate::state) fn warm_due(&self) -> Option<Instant> {
        if !self.backend.showing() || self.backend.gpu().renderer.device_lost() {
            return None;
        }
        self.pacing.idle_warming.due()
    }

    pub(super) fn any_output_needs_frosted(&self) -> bool {
        if !self.pacing.idle_warming.enabled() {
            return false;
        }
        let frost = self.wallpaper_frost();
        let renderer = &self.backend.gpu().renderer;
        self.shell
            .outputs
            .iter()
            .any(|output| crate::render::wallpaper::needs_frosted(renderer, output, frost))
    }

    fn warm_one_wallpaper(&mut self) -> Option<bool> {
        let frost = self.wallpaper_frost();
        let outputs: Vec<Output> = self.shell.outputs.clone();
        let renderer = &mut self.backend.gpu_mut().renderer;
        for output in &outputs {
            match crate::render::wallpaper::warm_frosted(renderer, output, frost) {
                Ok(true) => {
                    if let Err(error) = renderer.flush()
                        && !error.is_device_lost()
                    {
                        tracing::warn!("could not flush warmed wallpaper blur: {error}");
                    }
                    return Some(true);
                }
                Ok(false) => {}
                Err(error) => {
                    if !error.is_device_lost() {
                        tracing::warn!("could not warm wallpaper blur: {error}");
                    }
                    return Some(false);
                }
            }
        }
        None
    }

    pub(in crate::state) fn step_idle_warming(&mut self, now: Instant) {
        if !self.pacing.idle_warming.ready(now)
            || !self.backend.showing()
            || self.backend.gpu().renderer.device_lost()
        {
            return;
        }
        if frame_imminent(self.pacing.frame_asked, self.pacing.next_frame, now) {
            self.pacing.idle_warming.defer(now);
            return;
        }
        self.backend.gpu_mut().renderer.cleanup();
        self.take_gpu_time();
        if self.keeps_moving() {
            self.pacing.idle_warming.defer(now);
            return;
        }
        if let Some(keep_going) = self.warm_one_wallpaper() {
            if keep_going {
                self.pacing.idle_warming.defer(now);
            } else {
                self.pacing.idle_warming.finish();
            }
            return;
        }
        match self
            .backend
            .gpu_mut()
            .renderer
            .warm_shared_block(WARM_HEAP_BYTES)
        {
            Ok(true) => self.pacing.idle_warming.defer(now),
            Ok(false) => self.pacing.idle_warming.finish(),
            Err(error) => {
                if !error.is_device_lost() {
                    tracing::warn!("could not warm GPU image memory: {error}");
                }
                self.pacing.idle_warming.finish();
            }
        }
    }
}
