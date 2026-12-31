//! Runtime `libavformat` fallback backend and synchronized dual-stream companion
//! audio source for [`super::VideoPlayer`] and [`super::extract_poster`].

#[cfg(feature = "streaming")]
mod companion;

#[cfg(feature = "streaming")]
pub(super) use companion::{CompanionAudio, combine_buffering};

use std::{
    collections::VecDeque,
    fs::File,
    io,
    path::Path,
    sync::{Arc, atomic::Ordering, mpsc::Receiver},
    time::{Duration, Instant},
};

use meridian_canvas::Transform;
use meridian_media::{
    audio::{AudioDecoder, AudioOutput},
    avformat::{AvformatAudioInfo, AvformatDemuxer, AvformatVideoInfo, DemuxPacket},
    container::MediaError,
    decode::{DecodeBuffers, Decoder, Fed, cpu::CpuDecoder},
    video_decode::Output,
};

use super::{
    AudioTrackInfo, PosterFrame, VideoError,
    worker::{
        self, ActiveDecoder, Command, FeedOutcome, HardwareDecoderKind, MediaStream,
        PlaybackBackend, PlaybackCore, PlaybackRunner, RunOptions, SharedState,
        format_audio_track_info, open_v4l2_decoder, open_vulkan_decoder, select_hardware_first,
        start_audio_output,
    },
};
use crate::{error::ArcError, image::FramePusher};

const DEFAULT_FALLBACK_SIZE: (u32, u32) = (640, 360);
const HW_FALLBACK_LARGEST_PACKET: usize = 2 << 20;
const MAX_AUDIO_QUEUE_PACKETS: usize = 2048;
const MAX_AUDIO_READAHEAD_VIDEO_PACKETS: usize = 64;
const MAX_HW_REPLAY_PACKETS: usize = 64;
const MAX_SEEK_KEYFRAME_SCAN: usize = 128;
const MAX_POSTER_VIDEO_PACKETS: usize = 64;

/// Whether a native container parse error should fall back to `libavformat`.
/// Non-EOF I/O errors (such as missing files or broken sockets) fail immediately
/// instead of reopening the same failing path.
pub(super) fn should_fallback_to_avformat(error: &MediaError) -> bool {
    match error {
        MediaError::Io(io_err) => io_err.kind() == io::ErrorKind::UnexpectedEof,
        _ => true,
    }
}

pub(super) fn describe_avformat_audio_tracks(tracks: &[AvformatAudioInfo]) -> Vec<AudioTrackInfo> {
    tracks
        .iter()
        .enumerate()
        .map(|(index, track)| {
            format_audio_track_info(
                index,
                track.title.as_deref(),
                track.language.as_deref(),
                display_codec_name(&track.codec_name),
                track.channels,
            )
        })
        .collect()
}

fn display_codec_name(raw: &str) -> String {
    match raw {
        "aac" => "AAC".to_owned(),
        "opus" => "Opus".to_owned(),
        "mp3" => "MP3".to_owned(),
        "mp2" => "MP2".to_owned(),
        "ac3" => "AC-3".to_owned(),
        "eac3" => "E-AC-3".to_owned(),
        "dca" => "DTS".to_owned(),
        "truehd" => "TrueHD".to_owned(),
        "flac" => "FLAC".to_owned(),
        "alac" => "ALAC".to_owned(),
        "vorbis" => "Vorbis".to_owned(),
        other if other.starts_with("pcm_") => "PCM".to_owned(),
        other => other.to_ascii_uppercase(),
    }
}

fn open_avformat_audio_track<R: MediaStream>(
    demuxer: &AvformatDemuxer<R>,
    track_idx: usize,
    media_name: &str,
    shared: &SharedState,
) -> (Option<usize>, Option<AudioDecoder>, Option<AudioOutput>) {
    if track_idx >= demuxer.audio_tracks().len() {
        return (None, None, None);
    }
    let avcodec = match demuxer.open_audio_decoder(track_idx) {
        Ok(dec) => dec,
        Err(error) => {
            tracing::warn!("playing fallback audio silently: {error}");
            return (None, None, None);
        }
    };
    let decoder = AudioDecoder::from_avcodec(avcodec);
    match start_audio_output(media_name, &decoder, shared, &[]) {
        Some(output) => (Some(track_idx), Some(decoder), Some(output)),
        None => (None, None, None),
    }
}

fn hint_size(video: &AvformatVideoInfo) -> (u32, u32) {
    if video.width > 0 && video.height > 0 {
        (video.width, video.height)
    } else {
        DEFAULT_FALLBACK_SIZE
    }
}

fn open_avformat_cpu_decoder<R: MediaStream>(
    demuxer: &AvformatDemuxer<R>,
) -> Result<CpuDecoder, VideoError> {
    let video = demuxer.video().ok_or(VideoError::NoFrames)?;
    let size = hint_size(video);
    let av_video = demuxer
        .open_video_decoder()
        .map_err(|err| VideoError::Decode(ArcError::new(err)))?;
    Ok(CpuDecoder::from_avcodec(av_video, size)
        .map_err(|err| VideoError::Decode(ArcError::new(err)))?
        .with_auto_resize(true))
}

fn open_avformat_video_decoder<R: MediaStream>(
    demuxer: &AvformatDemuxer<R>,
    first_packet: Option<&[u8]>,
    preferred_device: Option<u64>,
) -> Result<(ActiveDecoder, bool), VideoError> {
    let video = demuxer.video().ok_or(VideoError::NoFrames)?;
    let mut annex_b = Vec::new();
    let annex_b_ready = match (video.nal_codec, first_packet) {
        (Some(nal_codec), Some(raw))
            if demuxer
                .video_packet_to_annex_b(raw, true, &mut annex_b)
                .is_ok() =>
        {
            Some((
                meridian_media::container::VideoCodec::from(nal_codec),
                annex_b.len().max(HW_FALLBACK_LARGEST_PACKET),
            ))
        }
        _ => None,
    };
    select_hardware_first(
        |kind| match kind {
            HardwareDecoderKind::V4l2 => {
                let (codec, largest) = annex_b_ready?;
                if !video.hw_nv12_compatible {
                    return None;
                }
                open_v4l2_decoder(codec, (video.width, video.height), largest, &annex_b)
                    .map(|v4l2| (ActiveDecoder::Hardware(Box::new(v4l2)), true))
            }
            HardwareDecoderKind::Vulkan => {
                let (codec, largest) = annex_b_ready?;
                open_vulkan_decoder(codec, &annex_b, largest, Output::Yuv, preferred_device)
                    .map(|vulkan| (ActiveDecoder::Hardware(Box::new(vulkan)), true))
            }
            HardwareDecoderKind::Vaapi => match demuxer.open_vaapi_video_decoder() {
                Ok(vaapi) => Some((ActiveDecoder::Hardware(Box::new(vaapi)), false)),
                Err(err) => {
                    tracing::debug!(%err, "vaapi fallback decode unavailable");
                    None
                }
            },
        },
        || {
            Ok((
                ActiveDecoder::Cpu(open_avformat_cpu_decoder(demuxer)?),
                false,
            ))
        },
    )
}

fn push_bounded_audio(queue: &mut VecDeque<DemuxPacket>, pkt: DemuxPacket) {
    if queue.len() >= MAX_AUDIO_QUEUE_PACKETS {
        queue.pop_front();
    }
    queue.push_back(pkt);
}

struct AvformatBackend<R: MediaStream> {
    demuxer: Box<AvformatDemuxer<R>>,
    video_stream_idx: usize,
    decoder: ActiveDecoder,
    hw_disabled: bool,
    uses_annex_b: bool,
    video_queue: VecDeque<DemuxPacket>,
    audio_queue: VecDeque<DemuxPacket>,
    hw_replay: Vec<DemuxPacket>,
    demux_eof: bool,
    audio_track: Option<usize>,
    audio_drop_before: Option<Duration>,
    #[cfg(feature = "streaming")]
    companion_audio: Option<CompanionAudio<R>>,
    packet_buf: Vec<u8>,
    needs_param_sets: bool,
}

impl<R: MediaStream> AvformatBackend<R> {
    fn active_embedded_audio_stream(&self) -> Option<usize> {
        #[cfg(feature = "streaming")]
        if self.companion_audio.is_some() {
            return None;
        }
        self.audio_track
            .and_then(|idx| self.demuxer.audio_tracks().get(idx))
            .map(|track| track.stream_index)
    }

    fn pull_next_packet(&mut self) -> Result<bool, VideoError> {
        if self.demux_eof {
            return Ok(false);
        }
        match self.demuxer.read_packet() {
            Ok(Some(pkt)) => {
                if pkt.stream_index == self.video_stream_idx {
                    self.video_queue.push_back(pkt);
                } else if self.active_embedded_audio_stream() == Some(pkt.stream_index) {
                    push_bounded_audio(&mut self.audio_queue, pkt);
                }
                Ok(true)
            }
            Ok(None) => {
                self.demux_eof = true;
                Ok(false)
            }
            Err(error) => Err(VideoError::Media(ArcError::new(error))),
        }
    }

    fn peek_next_video_packet(&mut self) -> Result<Option<Vec<u8>>, VideoError> {
        while self.video_queue.is_empty() && !self.demux_eof {
            if !self.pull_next_packet()? {
                break;
            }
        }
        Ok(self.video_queue.front().map(|pkt| pkt.data.clone()))
    }

    fn advance_to_keyframe(&mut self) -> Result<(), VideoError> {
        let mut dropped = 0usize;
        while dropped < MAX_SEEK_KEYFRAME_SCAN {
            while self.video_queue.is_empty() && !self.demux_eof {
                if !self.pull_next_packet()? {
                    return Ok(());
                }
            }
            let Some(front) = self.video_queue.front() else {
                return Ok(());
            };
            if front.keyframe {
                return Ok(());
            }
            self.video_queue.pop_front();
            dropped += 1;
        }
        Ok(())
    }

    fn reset_video_decoder_after_seek(
        &mut self,
        core: &mut PlaybackCore,
    ) -> Result<(), VideoError> {
        if self.decoder.reset_cpu() {
            return Ok(());
        }
        if self.uses_annex_b {
            self.advance_to_keyframe()?;
        }
        let first_video = self.peek_next_video_packet()?;
        let (decoder, uses_annex_b) = if self.hw_disabled {
            (
                ActiveDecoder::Cpu(open_avformat_cpu_decoder(&self.demuxer)?),
                false,
            )
        } else {
            open_avformat_video_decoder(
                &self.demuxer,
                first_video.as_deref(),
                core.pusher.dmabuf_device(),
            )?
        };
        self.hw_disabled |= !decoder.is_hardware();
        self.decoder = decoder;
        self.uses_annex_b = uses_annex_b;
        core.bump_decoder_gen();
        Ok(())
    }

    fn feed_video_packet(&mut self, core: &mut PlaybackCore, packet: DemuxPacket) -> FeedOutcome {
        let payload: &[u8] = if self.uses_annex_b {
            let include_sets = self.needs_param_sets || packet.keyframe;
            if let Err(error) = self.demuxer.video_packet_to_annex_b(
                &packet.data,
                include_sets,
                &mut self.packet_buf,
            ) {
                core.set_error(error.to_string());
                return FeedOutcome::Failed;
            }
            &self.packet_buf
        } else {
            &packet.data
        };
        let pts_us = u64::try_from(packet.pts.as_micros()).unwrap_or(u64::MAX);
        match self.decoder.as_decoder_mut().feed(pts_us, payload) {
            Ok(Fed::Accepted | Fed::Skipped) => {
                self.needs_param_sets = false;
                FeedOutcome::Accepted
            }
            Ok(Fed::Full) => {
                self.video_queue.push_front(packet);
                FeedOutcome::Full
            }
            Err(error) => {
                core.record_decode_error(&error);
                FeedOutcome::Failed
            }
        }
    }

    fn pump_embedded_audio(&mut self, core: &mut PlaybackCore) {
        let Some(audio_stream_idx) = self.active_embedded_audio_stream() else {
            return;
        };
        while core.audio_needs_samples() {
            while self.audio_queue.is_empty()
                && !self.demux_eof
                && self.video_queue.len() < MAX_AUDIO_READAHEAD_VIDEO_PACKETS
            {
                match self.pull_next_packet() {
                    Ok(true) => {}
                    Ok(false) => break,
                    Err(error) => {
                        tracing::debug!(%error, "embedded audio read-ahead failed");
                        break;
                    }
                }
            }
            let Some(pkt) = self.audio_queue.pop_front() else {
                break;
            };
            if pkt.stream_index != audio_stream_idx {
                continue;
            }
            if self.audio_drop_before.is_some_and(|floor| pkt.pts < floor) {
                continue;
            }
            self.audio_drop_before = None;
            core.decode_and_push_audio(&pkt.data);
        }
    }
}

impl<R: MediaStream> PlaybackBackend for AvformatBackend<R> {
    fn duration(&self) -> Duration {
        self.demuxer.duration()
    }

    fn decoder(&self) -> Option<&dyn Decoder> {
        Some(self.decoder.as_decoder())
    }

    fn decoder_mut(&mut self) -> Option<&mut (dyn Decoder + '_)> {
        Some(self.decoder.as_decoder_mut())
    }

    fn has_more_video(&self) -> bool {
        !self.video_queue.is_empty() || !self.demux_eof
    }

    fn audio_at_eof(&self) -> bool {
        #[cfg(feature = "streaming")]
        if let Some(companion) = &self.companion_audio {
            return companion.audio_at_eof();
        }
        self.audio_track.is_none() || (self.demux_eof && self.audio_queue.is_empty())
    }

    fn resync_audio_to(&mut self, wall: Duration) {
        #[cfg(feature = "streaming")]
        if let Some(companion) = &mut self.companion_audio {
            companion.resync_to(wall);
            return;
        }
        while self.audio_queue.front().is_some_and(|pkt| pkt.pts < wall) {
            self.audio_queue.pop_front();
        }
        if self.audio_queue.is_empty() {
            self.audio_drop_before = Some(wall);
        }
    }

    fn is_buffered_stream(&self) -> bool {
        #[cfg(feature = "streaming")]
        if self.companion_audio.is_some() {
            return true;
        }
        self.demuxer
            .reader()
            .buffering_snapshot(Duration::ZERO)
            .is_some()
    }

    fn update_buffering(&mut self, core: &mut PlaybackCore) {
        let dur = self.demuxer.duration();
        let primary = self.demuxer.reader().buffering_snapshot(dur);
        #[cfg(feature = "streaming")]
        let snapshot = combine_buffering(
            primary,
            self.companion_audio
                .as_ref()
                .and_then(|audio| audio.buffering_snapshot(dur)),
        );
        #[cfg(not(feature = "streaming"))]
        let snapshot = primary;
        if let Some((buffering, buffered)) = snapshot {
            core.set_buffering(buffering, buffered);
        }
    }

    fn pump_audio(&mut self, core: &mut PlaybackCore) {
        #[cfg(feature = "streaming")]
        if let Some(companion) = &mut self.companion_audio {
            companion.pump(core);
            return;
        }
        self.pump_embedded_audio(core);
    }

    fn feed_next_video(&mut self, core: &mut PlaybackCore) -> FeedOutcome {
        while self.video_queue.is_empty() && !self.demux_eof {
            if let Err(error) = self.pull_next_packet() {
                tracing::warn!("fallback video packet read failed: {error}");
                core.set_error(error.to_string());
                return FeedOutcome::Failed;
            }
        }
        let Some(packet) = self.video_queue.pop_front() else {
            return FeedOutcome::EndOfInput;
        };
        if !self.hw_disabled && self.decoder.is_hardware() {
            if packet.keyframe {
                self.hw_replay.clear();
            }
            if self.hw_replay.len() < MAX_HW_REPLAY_PACKETS {
                self.hw_replay.push(packet.clone());
            }
        }
        self.feed_video_packet(core, packet)
    }

    fn seek_backend(
        &mut self,
        core: &mut PlaybackCore,
        clamped: Duration,
        scrub_gen: Option<u64>,
    ) -> bool {
        self.video_queue.clear();
        self.audio_queue.clear();
        self.hw_replay.clear();
        self.demux_eof = false;
        self.audio_drop_before = Some(clamped);
        self.needs_param_sets = true;
        core.eof_flushed = false;
        if let Err(error) = self.demuxer.seek(clamped) {
            tracing::warn!("fallback container seek failed: {error}");
            core.playing = false;
            core.finish_scrub(scrub_gen);
            core.set_error(error.to_string());
            return false;
        }
        if let Err(error) = self.reset_video_decoder_after_seek(core) {
            core.playing = false;
            core.stopped = true;
            core.finish_scrub(scrub_gen);
            core.set_error(error.to_string());
            return false;
        }
        #[cfg(feature = "streaming")]
        if let Some(companion) = &mut self.companion_audio {
            companion.seek(clamped);
        }
        if let Some(audio_dec) = &mut core.audio_decoder {
            audio_dec.reset();
        }
        if let Some(audio_out) = &core.audio_output {
            audio_out.reset(clamped);
        }
        core.clock.seek(clamped, Instant::now());
        true
    }

    fn select_audio_track(&mut self, core: &mut PlaybackCore, track_idx: usize, pos: Duration) {
        #[cfg(feature = "streaming")]
        if let Some(companion) = &mut self.companion_audio {
            companion.select_track(core, track_idx, pos);
            return;
        }
        if track_idx >= self.demuxer.audio_tracks().len() || self.audio_track == Some(track_idx) {
            return;
        }
        self.audio_queue.clear();
        self.audio_drop_before = Some(pos);
        core.audio_decoder = None;
        core.audio_output = None;
        let (active, decoder, output) =
            open_avformat_audio_track(&self.demuxer, track_idx, &core.media_name, &core.shared);
        self.audio_track = active;
        if active.is_some() && self.demuxer.seek(pos).is_ok() {
            self.video_queue.clear();
            self.hw_replay.clear();
            self.demux_eof = false;
            self.needs_param_sets = true;
            core.eof_flushed = false;
            if let Err(error) = self.reset_video_decoder_after_seek(core) {
                tracing::debug!(%error, "video reset after audio track switch failed");
            }
        }
        core.install_audio_track(active, decoder, output, pos);
    }

    fn fallback_to_cpu(&mut self, core: &mut PlaybackCore) -> bool {
        if self.hw_disabled || !self.decoder.is_hardware() {
            return false;
        }
        self.hw_disabled = true;
        let cpu = match open_avformat_cpu_decoder(&self.demuxer) {
            Ok(cpu) => cpu,
            Err(error) => {
                tracing::debug!(%error, "libavcodec video fallback unavailable");
                return false;
            }
        };
        tracing::info!("switching fallback video playback from hardware decode to CPU");
        self.decoder = ActiveDecoder::Cpu(cpu);
        self.uses_annex_b = false;
        if self.hw_replay.is_empty() {
            self.video_queue.clear();
            let _ = self.demuxer.seek(core.clock.position(Instant::now()));
        } else {
            for pkt in self.hw_replay.drain(..).rev() {
                self.video_queue.push_front(pkt);
            }
        }
        core.eof_flushed = false;
        core.clear_error();
        core.bump_decoder_gen();
        true
    }

    fn before_push_slot(&mut self, core: &PlaybackCore, slot: usize) {
        core.update_coded_size_for_slot(self.decoder.as_decoder(), slot);
    }
}

fn prime_initial_packets<R: MediaStream>(
    demuxer: &mut AvformatDemuxer<R>,
    video_stream_idx: usize,
    embedded_audio_stream: Option<usize>,
) -> Result<(VecDeque<DemuxPacket>, VecDeque<DemuxPacket>, bool), VideoError> {
    let mut video_queue = VecDeque::new();
    let mut audio_queue = VecDeque::new();
    while video_queue.is_empty() {
        match demuxer.read_packet() {
            Ok(Some(pkt)) => {
                if pkt.stream_index == video_stream_idx {
                    video_queue.push_back(pkt);
                } else if embedded_audio_stream == Some(pkt.stream_index) {
                    push_bounded_audio(&mut audio_queue, pkt);
                }
            }
            Ok(None) => return Ok((video_queue, audio_queue, true)),
            Err(error) => return Err(VideoError::Media(ArcError::new(error))),
        }
    }
    Ok((video_queue, audio_queue, false))
}

fn open_initial_avformat_audio<R: MediaStream>(
    demuxer: &AvformatDemuxer<R>,
    #[cfg(feature = "streaming")] companion_audio: &mut Option<CompanionAudio<R>>,
    media_name: &str,
    shared: &SharedState,
) -> (
    Option<usize>,
    Option<AudioDecoder>,
    Option<AudioOutput>,
    Option<usize>,
) {
    #[cfg(feature = "streaming")]
    if let Some(companion) = companion_audio {
        let (track, dec, out) = companion.open_track(0, media_name, shared);
        return (track, dec, out, None);
    }
    let (track, dec, out) = open_avformat_audio_track(demuxer, 0, media_name, shared);
    let embedded_stream = track
        .and_then(|idx| demuxer.audio_tracks().get(idx))
        .map(|t| t.stream_index);
    (track, dec, out, embedded_stream)
}

fn init_avformat_backend<R: MediaStream>(
    mut demuxer: Box<AvformatDemuxer<R>>,
    #[cfg(feature = "streaming")] mut companion_audio: Option<CompanionAudio<R>>,
    pusher: FramePusher,
    shared: Arc<SharedState>,
    commands: Receiver<Command>,
    options: RunOptions,
) -> Result<(PlaybackCore, AvformatBackend<R>), VideoError> {
    let video_stream_idx = demuxer.video().ok_or(VideoError::NoFrames)?.stream_index;
    let (audio_track, audio_decoder, audio_output, embedded_audio) = open_initial_avformat_audio(
        &demuxer,
        #[cfg(feature = "streaming")]
        &mut companion_audio,
        &options.media_name,
        &shared,
    );
    let (video_queue, audio_queue, demux_eof) =
        prime_initial_packets(&mut demuxer, video_stream_idx, embedded_audio)?;
    let first_video = video_queue.front().map(|p| p.data.as_slice());
    let (decoder, uses_annex_b) =
        open_avformat_video_decoder(&demuxer, first_video, pusher.dmabuf_device())?;
    if shared.is_active_worker(options.worker_gen) {
        shared
            .has_audio
            .store(audio_output.is_some(), Ordering::Release);
        shared.set_active_audio_track(audio_track);
    }
    let mut core = PlaybackCore::new(
        options.media_name,
        pusher,
        shared,
        commands,
        options.worker_gen,
        Duration::ZERO,
    );
    core.audio_decoder = audio_decoder;
    core.audio_output = audio_output;
    let hw_disabled = !decoder.is_hardware();
    let backend = AvformatBackend {
        demuxer,
        video_stream_idx,
        decoder,
        hw_disabled,
        uses_annex_b,
        video_queue,
        audio_queue,
        hw_replay: Vec::new(),
        demux_eof,
        audio_track,
        audio_drop_before: None,
        #[cfg(feature = "streaming")]
        companion_audio,
        packet_buf: Vec::new(),
        needs_param_sets: true,
    };
    Ok((core, backend))
}

pub(super) fn run_avformat<R: MediaStream>(
    demuxer: Box<AvformatDemuxer<R>>,
    #[cfg(feature = "streaming")] companion_audio: Option<CompanionAudio<R>>,
    pusher: FramePusher,
    shared: Arc<SharedState>,
    commands: Receiver<Command>,
    options: RunOptions,
) {
    let worker_gen = options.worker_gen;
    if !shared.is_active_worker(worker_gen) {
        return;
    }
    let start_at = options.start_at;
    let auto_play = options.auto_play;
    let err_shared = Arc::clone(&shared);
    let (core, backend) = match init_avformat_backend(
        demuxer,
        #[cfg(feature = "streaming")]
        companion_audio,
        pusher,
        shared,
        commands,
        options,
    ) {
        Ok(pair) => pair,
        Err(error) => {
            if err_shared.is_active_worker(worker_gen) {
                err_shared.set_error(error.to_string());
            }
            return;
        }
    };
    let mut runner = PlaybackRunner::new(core, backend);
    runner.run_session(start_at, auto_play);
}

/// Decodes the first frame of a container unsupported by the native demuxer
/// via runtime `libavformat` + `libavcodec`.
pub(super) fn extract_avformat_poster(path: &Path) -> Result<PosterFrame, VideoError> {
    let file = File::open(path)?;
    let mut demuxer =
        AvformatDemuxer::open(file).map_err(|err| VideoError::Media(ArcError::new(err)))?;
    let video = demuxer.video().ok_or(VideoError::NoFrames)?.clone();
    let av_video = demuxer
        .open_video_decoder()
        .map_err(|err| VideoError::Decode(ArcError::new(err)))?;
    let mut decoder = CpuDecoder::from_avcodec(av_video, hint_size(&video))
        .map_err(|err| VideoError::Decode(ArcError::new(err)))?
        .with_auto_resize(true);
    let slot = decode_first_avformat_slot(&mut demuxer, video.stream_index, &mut decoder)?;
    let DecodeBuffers::Shm(buffers) = decoder.buffers() else {
        return Err(VideoError::UnsupportedPixelFormat);
    };
    let shm = buffers.get(slot).ok_or(VideoError::NoFrames)?;
    let total = (shm.stride as usize).saturating_mul(shm.height as usize);
    let mut rgba = vec![0u8; total];
    shm.read_into(&mut rgba)?;
    worker::bgrx_to_rgba_in_place(&mut rgba);
    Ok(PosterFrame {
        width: shm.width,
        height: shm.height,
        transform: Transform::from_wire(video.orientation.transform_wire()).unwrap_or_default(),
        duration: demuxer.duration(),
        rgba,
    })
}

fn decode_first_avformat_slot(
    demuxer: &mut AvformatDemuxer<File>,
    video_stream_idx: usize,
    decoder: &mut CpuDecoder,
) -> Result<usize, VideoError> {
    let mut seen_video = 0usize;
    while seen_video < MAX_POSTER_VIDEO_PACKETS {
        let Some(pkt) = demuxer
            .read_packet()
            .map_err(|err| VideoError::Media(ArcError::new(err)))?
        else {
            break;
        };
        if pkt.stream_index != video_stream_idx {
            continue;
        }
        seen_video += 1;
        let pts_us = u64::try_from(pkt.pts.as_micros()).unwrap_or(0);
        let _ = decoder
            .feed(pts_us, &pkt.data)
            .map_err(|err| VideoError::Decode(ArcError::new(err)))?;
        if let Some((slot, _)) = decoder
            .take()
            .map_err(|err| VideoError::Decode(ArcError::new(err)))?
        {
            return Ok(slot);
        }
    }
    decoder
        .flush()
        .map_err(|err| VideoError::Decode(ArcError::new(err)))?;
    decoder
        .take()
        .map_err(|err| VideoError::Decode(ArcError::new(err)))?
        .map(|(slot, _)| slot)
        .ok_or(VideoError::NoFrames)
}

#[cfg(test)]
pub(super) fn ffmpeg_clip(args: &[&str], out: &Path) -> bool {
    std::process::Command::new("ffmpeg")
        .args(["-y", "-hide_banner", "-loglevel", "error", "-threads", "1"])
        .args(args)
        .args(["-threads", "1"])
        .arg(out)
        .status()
        .is_ok_and(|s| s.success())
}

#[cfg(all(test, feature = "streaming"))]
mod tests;
