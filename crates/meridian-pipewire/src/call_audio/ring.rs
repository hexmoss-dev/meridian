use std::{
    collections::VecDeque,
    sync::{
        Mutex, PoisonError,
        atomic::{AtomicBool, AtomicU32, Ordering},
    },
};

use super::{CALL_QUANTUM_FRAMES, MAX_CALL_PLAYBACK_MS, MAX_QUANTUM_FRAMES, MIN_QUANTUM_FRAMES};

pub(super) struct SharedCallState {
    pub(super) playback_ring: Mutex<VecDeque<f32>>,
    pub(super) max_playback_samples: usize,
    channels: usize,
    pub(super) mic_muted: AtomicBool,
    pub(super) speaker_muted: AtomicBool,
    pub(super) input_level_bits: AtomicU32,
    pub(super) output_level_bits: AtomicU32,
    pub(super) alive: AtomicBool,
}

impl SharedCallState {
    pub(super) fn new(sample_rate: u32, channels: usize, quantum_frames: u32) -> Self {
        let channels = channels.max(1);
        let quantum = quantum_frames.clamp(MIN_QUANTUM_FRAMES, MAX_QUANTUM_FRAMES) as usize;
        let max_frames = ((sample_rate as usize) * MAX_CALL_PLAYBACK_MS / 1000)
            .max(CALL_QUANTUM_FRAMES as usize)
            .max(quantum * 2);
        Self {
            playback_ring: Mutex::new(VecDeque::new()),
            max_playback_samples: max_frames * channels,
            channels,
            mic_muted: AtomicBool::new(false),
            speaker_muted: AtomicBool::new(false),
            input_level_bits: AtomicU32::new(0),
            output_level_bits: AtomicU32::new(0),
            alive: AtomicBool::new(true),
        }
    }

    pub(super) fn push_playback(&self, samples: &[f32], channels: usize) {
        let frame_channels = channels.max(1);
        let aligned_len = samples.len() - (samples.len() % frame_channels);
        if aligned_len == 0 {
            return;
        }
        let mut ring = self
            .playback_ring
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        ring.extend(samples[..aligned_len].iter().copied());
        if ring.len() > self.max_playback_samples {
            let excess = ring.len() - self.max_playback_samples;
            let drop_count = excess.next_multiple_of(frame_channels).min(ring.len());
            ring.drain(..drop_count);
        }
    }

    pub(super) fn pull_playback(&self, out: &mut [f32]) {
        let muted = self.speaker_muted.load(Ordering::Acquire);
        let mut ring = self
            .playback_ring
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let avail = ring.len().min(out.len());
        let aligned = avail - (avail % self.channels);
        if muted {
            ring.drain(..aligned);
            out.fill(0.0);
            self.output_level_bits.store(0, Ordering::Release);
            return;
        }
        for slot in &mut out[..aligned] {
            *slot = ring.pop_front().unwrap_or(0.0);
        }
        out[aligned..].fill(0.0);
        let rms = compute_rms(&out[..aligned]);
        self.output_level_bits
            .store(rms.to_bits(), Ordering::Release);
    }
}

pub(super) fn decode_capture_chunk(
    slice: &[u8],
    channels: u8,
    muted: bool,
    scratch: &mut Vec<f32>,
) -> Option<f32> {
    let ch = usize::from(channels).max(1);
    let raw_samples = slice.len() / size_of::<f32>();
    let sample_count = raw_samples - (raw_samples % ch);
    if sample_count == 0 {
        return None;
    }
    scratch.clear();
    scratch.reserve(sample_count);
    if muted {
        scratch.resize(sample_count, 0.0);
        Some(0.0)
    } else {
        for chunk in slice
            .as_chunks::<{ size_of::<f32>() }>()
            .0
            .iter()
            .take(sample_count)
        {
            scratch.push(f32::from_le_bytes(*chunk));
        }
        Some(compute_rms(scratch))
    }
}

pub(super) fn compute_rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum_sq: f32 = samples.iter().map(|&s| s * s).sum();
    let rms = (sum_sq / samples.len() as f32).sqrt();
    if rms.is_finite() {
        rms.clamp(0.0, 1.0)
    } else {
        0.0
    }
}
