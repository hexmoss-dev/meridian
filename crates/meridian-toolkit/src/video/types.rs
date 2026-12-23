//! Public error, track metadata, event, and state snapshot types for video playback.

use std::{io, sync::Arc, time::Duration};

use meridian_canvas::Transform;

use super::subtitles::SubtitleTrackInfo;
use crate::error::ArcError;

/// Why opening, decoding, or encoding a video frame failed.
#[derive(Debug, Clone, thiserror::Error)]
#[non_exhaustive]
pub enum VideoError {
    #[error("video container error: {0}")]
    Media(#[source] ArcError),
    #[error("video decode error: {0}")]
    Decode(#[source] ArcError),
    #[error("video I/O error: {0}")]
    Io(#[source] Arc<io::Error>),
    #[error("PNG encoding failed: {0}")]
    Png(#[source] ArcError),
    #[error("video track produced no decoded frame")]
    NoFrames,
    #[error("invalid video frame dimensions {width}x{height}")]
    InvalidDimensions { width: u32, height: u32 },
    #[error("timed out waiting for video decoder to produce a frame")]
    Timeout,
    #[error("video decoder produced an unsupported pixel format")]
    UnsupportedPixelFormat,
}

impl From<io::Error> for VideoError {
    fn from(error: io::Error) -> Self {
        Self::Io(Arc::new(error))
    }
}

/// Metadata for an audio track exposed by [`VideoState::audio_tracks`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct AudioTrackInfo {
    pub index: usize,
    pub label: String,
    pub language: Option<String>,
    pub codec: String,
    pub channels: u8,
}

/// Metadata for a selectable quality level exposed by [`VideoState::qualities`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct QualityInfo {
    pub index: usize,
    pub label: String,
    pub resolution: Option<(u32, u32)>,
    pub bandwidth: Option<u64>,
}

/// User actions emitted by [`super::video_player`] and [`super::VideoPlayer::controls`].
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub enum VideoEvent {
    TogglePlay,
    /// Live seek-bar drag preview (updates displayed scrub time without seeking the decoder).
    Scrub(Duration),
    /// Committed seek (emitted on slider click or drag release).
    Seek(Duration),
    ToggleMute,
    /// Sets audio volume in `0.0..=1.0`, independent of mute state.
    SetVolume(f32),
    /// Sets playback rate clamped to [`super::PLAYBACK_RATES`] (`0.5..=2.0`).
    SetRate(f32),
    /// Selects an audio track by its index in [`VideoState::audio_tracks`].
    SelectAudioTrack(usize),
    /// Selects a subtitle track by its index in [`VideoState::subtitle_tracks`], or `None` for off.
    SelectSubtitleTrack(Option<usize>),
    /// Selects a quality level by its index in [`VideoState::qualities`].
    SelectQuality(usize),
}

/// Snapshot of a [`super::VideoPlayer`]'s playback state for rendering UI controls.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct VideoState {
    pub playing: bool,
    pub ended: bool,
    pub buffering: bool,
    pub buffered: Duration,
    pub muted: bool,
    pub volume: f32,
    pub rate: f32,
    pub has_audio: bool,
    pub position: Duration,
    pub duration: Duration,
    pub coded_size: (u32, u32),
    pub transform: Transform,
    pub audio_tracks: Vec<AudioTrackInfo>,
    pub active_audio_track: Option<usize>,
    pub subtitle_tracks: Vec<SubtitleTrackInfo>,
    pub active_subtitle_track: Option<usize>,
    pub subtitle_lines: Vec<String>,
    pub qualities: Vec<QualityInfo>,
    pub active_quality: Option<usize>,
    pub error: Option<String>,
}
