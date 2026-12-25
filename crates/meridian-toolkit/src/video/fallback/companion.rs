//! Synchronized dual-stream companion audio source for streaming playback.

use std::time::Duration;

use meridian_media::{
    audio::{AudioDecoder, AudioOutput},
    avformat::{AvformatDemuxer, AvformatError, DemuxPacket},
    container::{MediaAudioIndex, MediaError},
};

use super::{describe_avformat_audio_tracks, open_avformat_audio_track};
use crate::video::{
    AudioTrackInfo,
    worker::{
        MediaStream, PlaybackCore, SharedState, describe_audio_tracks,
        open_indexed_audio_track_with,
    },
};

pub(super) const MAX_AUDIO_SKIP_PACKETS: usize = 256;

#[derive(Debug, thiserror::Error)]
pub(super) enum CompanionAudioError {
    #[error(transparent)]
    Media(#[from] MediaError),
    #[error(transparent)]
    Avformat(#[from] AvformatError),
    #[error("companion audio resync exceeded skip budget ({limit} packets)")]
    ResyncBudgetExceeded { limit: usize },
}

pub(super) fn check_resync_skip_budget(skipped: usize) -> Result<(), CompanionAudioError> {
    if skipped >= MAX_AUDIO_SKIP_PACKETS {
        return Err(CompanionAudioError::ResyncBudgetExceeded {
            limit: MAX_AUDIO_SKIP_PACKETS,
        });
    }
    Ok(())
}

/// Combines buffering state from a primary video stream and an optional
/// companion audio stream so stalls or shallow buffers on either stream surface
/// in `VideoState`.
pub(in crate::video) fn combine_buffering(
    primary: Option<(bool, Duration)>,
    companion: Option<(bool, Duration)>,
) -> Option<(bool, Duration)> {
    match (primary, companion) {
        (Some((v_buf, v_dur)), Some((a_buf, a_dur))) => Some((v_buf || a_buf, v_dur.min(a_dur))),
        (Some(v), None) => Some(v),
        (None, Some(a)) => Some(a),
        (None, None) => None,
    }
}

/// Companion audio-only stream paired with a video stream on the same
/// [`meridian_media::clock::PlaybackClock`].
pub(in crate::video) enum CompanionAudio<R: MediaStream> {
    Indexed {
        index: MediaAudioIndex,
        stream: R,
        track: Option<usize>,
        cursor: usize,
        failed: bool,
        packet_buf: Vec<u8>,
    },
    Avformat {
        demuxer: Box<AvformatDemuxer<R>>,
        track: Option<usize>,
        eof: bool,
        failed: bool,
        drop_before: Option<Duration>,
        packet_buf: Vec<u8>,
    },
}

impl<R: MediaStream> CompanionAudio<R> {
    pub(in crate::video) fn from_indexed(index: MediaAudioIndex, stream: R) -> Self {
        Self::Indexed {
            index,
            stream,
            track: None,
            cursor: 0,
            failed: false,
            packet_buf: Vec::new(),
        }
    }

    pub(in crate::video) fn from_avformat(demuxer: Box<AvformatDemuxer<R>>) -> Self {
        Self::Avformat {
            demuxer,
            track: None,
            eof: false,
            failed: false,
            drop_before: None,
            packet_buf: Vec::new(),
        }
    }

    pub(in crate::video) fn describe_tracks(&self) -> Vec<AudioTrackInfo> {
        match self {
            Self::Indexed { index, .. } => describe_audio_tracks(&index.audio),
            Self::Avformat { demuxer, .. } => {
                describe_avformat_audio_tracks(demuxer.audio_tracks())
            }
        }
    }

    pub(in crate::video) fn buffering_snapshot(
        &self,
        video_duration: Duration,
    ) -> Option<(bool, Duration)> {
        match self {
            Self::Indexed { index, stream, .. } => {
                let dur = if index.duration().is_zero() {
                    video_duration
                } else {
                    index.duration()
                };
                stream.buffering_snapshot(dur)
            }
            Self::Avformat { demuxer, .. } => {
                let dur = if demuxer.duration().is_zero() {
                    video_duration
                } else {
                    demuxer.duration()
                };
                demuxer.reader().buffering_snapshot(dur)
            }
        }
    }

    pub(in crate::video) fn open_track(
        &mut self,
        track_idx: usize,
        media_name: &str,
        shared: &SharedState,
    ) -> (Option<usize>, Option<AudioDecoder>, Option<AudioOutput>) {
        match self {
            Self::Indexed {
                index,
                stream,
                track,
                cursor,
                failed,
                ..
            } => {
                *failed = false;
                let (active, dec, out, next_cursor) =
                    open_indexed_audio_track(index, stream, track_idx, media_name, shared);
                *track = active;
                *cursor = next_cursor;
                (active, dec, out)
            }
            Self::Avformat {
                demuxer,
                track,
                eof,
                failed,
                drop_before,
                ..
            } => {
                *eof = false;
                *failed = false;
                *drop_before = None;
                let (active, dec, out) =
                    open_avformat_audio_track(demuxer, track_idx, media_name, shared);
                *track = active;
                (active, dec, out)
            }
        }
    }

    pub(in crate::video) fn audio_at_eof(&self) -> bool {
        match self {
            Self::Indexed {
                index,
                track,
                cursor,
                failed,
                ..
            } => {
                *failed
                    || track
                        .and_then(|idx| index.audio.get(idx))
                        .is_none_or(|t| *cursor >= t.samples.len())
            }
            Self::Avformat {
                track, eof, failed, ..
            } => *failed || track.is_none() || *eof,
        }
    }

    pub(in crate::video) fn seek(&mut self, target: Duration) {
        match self {
            Self::Indexed {
                index,
                track,
                cursor,
                failed,
                ..
            } => {
                *failed = false;
                if let Some(audio) = track.and_then(|idx| index.audio.get(idx)) {
                    *cursor = audio.sample_index_at(target);
                }
            }
            Self::Avformat {
                demuxer,
                eof,
                failed,
                drop_before,
                ..
            } => {
                *eof = false;
                *failed = false;
                *drop_before = Some(target);
                if let Err(err) = demuxer.seek(target) {
                    tracing::debug!(%err, "companion audio seek failed");
                }
            }
        }
    }

    pub(in crate::video) fn resync_to(&mut self, wall: Duration) {
        self.seek(wall);
    }

    pub(in crate::video) fn pump(&mut self, core: &mut PlaybackCore) {
        while core.audio_needs_samples() {
            match self.read_next_packet() {
                Ok(Some(packet)) => core.decode_and_push_audio(packet),
                Ok(None) => break,
                Err(error) => {
                    tracing::warn!(
                        "companion audio stream failed, falling back to video clock: {error}"
                    );
                    break;
                }
            }
        }
    }

    pub(super) fn read_next_packet(&mut self) -> Result<Option<&[u8]>, CompanionAudioError> {
        match self {
            Self::Indexed {
                index,
                stream,
                track,
                cursor,
                failed,
                packet_buf,
            } => read_indexed_companion_packet(index, stream, *track, cursor, failed, packet_buf),
            Self::Avformat {
                demuxer,
                track,
                eof,
                failed,
                drop_before,
                packet_buf,
            } => read_avformat_companion_packet(
                demuxer,
                *track,
                eof,
                failed,
                drop_before,
                packet_buf,
            ),
        }
    }

    pub(in crate::video) fn select_track(
        &mut self,
        core: &mut PlaybackCore,
        track_idx: usize,
        pos: Duration,
    ) {
        let (count, current) = match self {
            Self::Indexed { index, track, .. } => (index.audio.len(), *track),
            Self::Avformat { demuxer, track, .. } => (demuxer.audio_tracks().len(), *track),
        };
        if track_idx >= count || current == Some(track_idx) {
            return;
        }
        core.audio_decoder = None;
        core.audio_output = None;
        let (active, decoder, output) = self.open_track(track_idx, &core.media_name, &core.shared);
        self.seek(pos);
        core.install_audio_track(active, decoder, output, pos);
    }
}

fn read_indexed_companion_packet<'a, R: MediaStream>(
    index: &MediaAudioIndex,
    stream: &mut R,
    track: Option<usize>,
    cursor: &mut usize,
    failed: &mut bool,
    packet_buf: &'a mut Vec<u8>,
) -> Result<Option<&'a [u8]>, CompanionAudioError> {
    if *failed {
        return Ok(None);
    }
    let Some(track_idx) = track else {
        return Ok(None);
    };
    let Some(sample_count) = index.audio.get(track_idx).map(|t| t.samples.len()) else {
        return Ok(None);
    };
    if *cursor >= sample_count {
        return Ok(None);
    }
    if let Err(error) = index.read_audio_packet(stream, track_idx, *cursor, packet_buf) {
        *failed = true;
        return Err(error.into());
    }
    *cursor += 1;
    Ok(Some(packet_buf.as_slice()))
}

fn read_avformat_companion_packet<'a, R: MediaStream>(
    demuxer: &mut AvformatDemuxer<R>,
    track: Option<usize>,
    eof: &mut bool,
    failed: &mut bool,
    drop_before: &mut Option<Duration>,
    packet_buf: &'a mut Vec<u8>,
) -> Result<Option<&'a [u8]>, CompanionAudioError> {
    if *failed {
        return Ok(None);
    }
    let Some(stream_idx) = track
        .and_then(|idx| demuxer.audio_tracks().get(idx))
        .map(|t| t.stream_index)
    else {
        return Ok(None);
    };
    match pull_filtered_audio_packet(demuxer, stream_idx, eof, drop_before) {
        Ok(Some(mut pkt)) => {
            std::mem::swap(packet_buf, &mut pkt.data);
            Ok(Some(packet_buf.as_slice()))
        }
        Ok(None) => Ok(None),
        Err(error) => {
            *failed = true;
            Err(error)
        }
    }
}

fn pull_filtered_audio_packet<R: MediaStream>(
    demuxer: &mut AvformatDemuxer<R>,
    stream_idx: usize,
    eof: &mut bool,
    drop_before: &mut Option<Duration>,
) -> Result<Option<DemuxPacket>, CompanionAudioError> {
    let mut skipped = 0usize;
    while !*eof {
        match demuxer.read_packet() {
            Ok(Some(pkt)) => {
                if pkt.stream_index != stream_idx {
                    continue;
                }
                if drop_before.is_some_and(|floor| pkt.pts < floor) {
                    skipped += 1;
                    if let Err(error) = check_resync_skip_budget(skipped) {
                        *drop_before = None;
                        return Err(error);
                    }
                    continue;
                }
                *drop_before = None;
                return Ok(Some(pkt));
            }
            Ok(None) => {
                *eof = true;
                break;
            }
            Err(error) => return Err(error.into()),
        }
    }
    Ok(None)
}

fn open_indexed_audio_track<R: MediaStream>(
    index: &MediaAudioIndex,
    stream: &mut R,
    track_idx: usize,
    media_name: &str,
    shared: &SharedState,
) -> (
    Option<usize>,
    Option<AudioDecoder>,
    Option<AudioOutput>,
    usize,
) {
    open_indexed_audio_track_with(&index.audio, track_idx, media_name, shared, |pkt| {
        index.read_audio_packet(stream, track_idx, 0, pkt).is_ok()
    })
}
