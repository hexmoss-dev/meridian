//! Unencrypted HLS (`.m3u8`, MPEG-TS and fragmented MP4) playback backend.

use std::{
    collections::VecDeque,
    sync::{Arc, PoisonError, atomic::Ordering, mpsc::Receiver},
    time::{Duration, Instant},
};

use meridian_media::{
    audio::{AudioDecoder, AudioOutput},
    container::VideoCodec,
    decode::{Decoder, Fed},
    mp4::AudioTrack,
    stream::hls::{Demuxed, HlsError, HlsStream, MediaPacket, Rendition, RenditionKind},
};

use crate::{
    image::FramePusher,
    video::{
        AudioTrackInfo, VideoError,
        worker::{
            AUDIO_RESYNC_THRESHOLD, ActiveDecoder, Command, FeedOutcome, PlaybackBackend,
            PlaybackCore, PlaybackRunner, SharedState, open_cpu_decoder, open_decoder_for,
        },
    },
};

const HLS_DEFAULT_SIZE: (u32, u32) = (640, 360);
const HLS_DEFAULT_LARGEST_PACKET: usize = 2 << 20;
const MAX_HW_REPLAY_PACKETS: usize = 64;
/// Holds roughly 30 seconds of 48 kHz AAC packets (~47 packets/s) while
/// capping memory when audio output is absent or stalled under wall-clock
/// playback.
pub(super) const MAX_AUDIO_QUEUE_PACKETS: usize = 2048;

pub(super) fn hls_audio_renditions(stream: &HlsStream) -> Vec<(usize, Rendition)> {
    stream
        .renditions()
        .iter()
        .enumerate()
        .filter(|(_, r)| r.kind == RenditionKind::Audio)
        .map(|(idx, r)| (idx, r.clone()))
        .collect()
}

fn audio_tracks_from_renditions(renditions: &[(usize, Rendition)]) -> Vec<AudioTrackInfo> {
    renditions
        .iter()
        .enumerate()
        .map(|(index, (_, r))| {
            let label = match &r.language {
                Some(lang) if !lang.is_empty() && !r.name.contains(lang) => {
                    format!("{} ({lang})", r.name)
                }
                _ => r.name.clone(),
            };
            AudioTrackInfo {
                index,
                label,
                language: r.language.clone(),
                codec: "HLS".to_owned(),
                channels: 2,
            }
        })
        .collect()
}

pub(in crate::video) struct HlsRunOptions {
    pub(in crate::video) media_name: String,
    pub(in crate::video) start_at: Duration,
    pub(in crate::video) auto_play: bool,
    pub(in crate::video) worker_gen: u64,
}

pub(in crate::video) fn run_hls(
    mut stream: HlsStream,
    pusher: FramePusher,
    shared: Arc<SharedState>,
    commands: Receiver<Command>,
    options: HlsRunOptions,
) {
    if !shared.is_active_worker(options.worker_gen) {
        return;
    }
    let renditions = hls_audio_renditions(&stream);
    let initial_rendition = pick_default_rendition(&renditions);
    let mut audio_stream = open_rendition_stream(&stream, &renditions, initial_rendition);
    if !renditions.is_empty() && shared.is_active_worker(options.worker_gen) {
        let mut catalog = shared
            .catalog
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        catalog.audio_tracks = audio_tracks_from_renditions(&renditions);
        catalog.active_audio_track = initial_rendition;
    }
    let start_at = options.start_at;
    let auto_play = options.auto_play;
    if start_at > Duration::ZERO {
        stream.seek(start_at);
        if let Some(audio) = &mut audio_stream {
            audio.seek(start_at);
        }
    }
    let core = PlaybackCore::new(
        options.media_name,
        pusher,
        shared,
        commands,
        options.worker_gen,
        start_at,
    );
    let backend = HlsBackend::new(
        stream,
        audio_stream,
        renditions,
        initial_rendition,
        start_at,
    );
    let mut runner = PlaybackRunner::new(core, backend);
    runner.run_session(start_at, auto_play);
}

fn pick_default_rendition(renditions: &[(usize, Rendition)]) -> Option<usize> {
    if renditions.is_empty() {
        return None;
    }
    renditions
        .iter()
        .position(|(_, r)| r.default)
        .or_else(|| renditions.iter().position(|(_, r)| r.autoselect))
        .or(Some(0))
}

fn open_rendition_stream(
    stream: &HlsStream,
    renditions: &[(usize, Rendition)],
    selected: Option<usize>,
) -> Option<HlsStream> {
    let (rendition_idx, _) = selected.and_then(|idx| renditions.get(idx))?;
    let source = stream.rendition_source(*rendition_idx)?;
    HlsStream::open(source)
        .inspect_err(|err| tracing::warn!("cannot open HLS audio rendition: {err}"))
        .ok()
}

pub(super) struct HlsBackend {
    stream: HlsStream,
    audio_stream: Option<HlsStream>,
    renditions: Vec<(usize, Rendition)>,
    active_rendition: Option<usize>,
    decoder: Option<ActiveDecoder>,
    hw_disabled: bool,
    video_codec: Option<VideoCodec>,
    video_queue: VecDeque<MediaPacket>,
    hw_replay: Vec<MediaPacket>,
    audio_queue: VecDeque<MediaPacket>,
    audio_drop_before: Option<Duration>,
    segments_done: bool,
    buffered_until: Duration,
}

impl HlsBackend {
    pub(super) fn new(
        stream: HlsStream,
        audio_stream: Option<HlsStream>,
        renditions: Vec<(usize, Rendition)>,
        active_rendition: Option<usize>,
        start_at: Duration,
    ) -> Self {
        Self {
            stream,
            audio_stream,
            renditions,
            active_rendition,
            decoder: None,
            hw_disabled: false,
            video_codec: None,
            video_queue: VecDeque::new(),
            hw_replay: Vec::new(),
            audio_queue: VecDeque::new(),
            audio_drop_before: None,
            segments_done: false,
            buffered_until: start_at,
        }
    }

    fn reset_decoder(&mut self, core: &mut PlaybackCore) {
        self.decoder = None;
        self.video_codec = None;
        self.hw_replay.clear();
        core.bump_decoder_gen();
    }

    fn hint_size(&self) -> (u32, u32) {
        self.stream
            .variants()
            .get(self.stream.variant())
            .and_then(|v| v.resolution)
            .unwrap_or(HLS_DEFAULT_SIZE)
    }

    pub(super) fn ensure_decoder_with(
        &mut self,
        core: &mut PlaybackCore,
        codec: VideoCodec,
        first_packet: &[u8],
        open_hw_first: impl FnOnce(
            VideoCodec,
            (u32, u32),
            usize,
            &[u8],
            Option<u64>,
        ) -> Result<ActiveDecoder, VideoError>,
    ) -> bool {
        if self.decoder.is_some() && self.video_codec == Some(codec) {
            return true;
        }
        let hint = self.hint_size();
        let opened = if self.hw_disabled {
            open_cpu_decoder(codec, hint).map(ActiveDecoder::Cpu)
        } else {
            open_hw_first(
                codec,
                hint,
                HLS_DEFAULT_LARGEST_PACKET,
                first_packet,
                core.pusher.dmabuf_device(),
            )
        };
        match opened {
            Ok(dec) => {
                self.hw_disabled |= !dec.is_hardware();
                self.decoder = Some(dec);
                self.video_codec = Some(codec);
                self.hw_replay.clear();
                core.bump_decoder_gen();
                true
            }
            Err(error) => {
                core.set_error(error.to_string());
                false
            }
        }
    }

    fn ensure_decoder(
        &mut self,
        core: &mut PlaybackCore,
        codec: VideoCodec,
        first_packet: &[u8],
    ) -> bool {
        self.ensure_decoder_with(core, codec, first_packet, open_decoder_for)
    }

    fn fetch_next_segment(&mut self, core: &mut PlaybackCore) -> bool {
        if !self.stream.is_next_ready() {
            core.set_buffering(true, self.buffered_until);
        }
        match self.stream.next_segment() {
            Ok(Some(segment)) => {
                let end = segment.start + segment.duration;
                self.buffered_until = self.buffered_until.max(end);
                if let Some(prefetched) = self.stream.buffered_until() {
                    self.buffered_until = self.buffered_until.max(prefetched);
                }
                core.set_buffering(false, self.buffered_until);
                if segment.discontinuity {
                    self.reset_decoder(core);
                }
                match segment.demux() {
                    Ok(demuxed) => {
                        let ok = self.enqueue_demuxed(core, demuxed);
                        if !ok {
                            self.stream.cancel_prefetch();
                        }
                        ok
                    }
                    Err(error) => {
                        self.record_hls_error(core, &error);
                        false
                    }
                }
            }
            Ok(None) => {
                self.segments_done = true;
                core.set_buffering(false, self.stream.duration());
                false
            }
            Err(error) => {
                self.record_hls_error(core, &error);
                false
            }
        }
    }

    fn enqueue_demuxed(&mut self, core: &mut PlaybackCore, demuxed: Demuxed) -> bool {
        if let Some(video) = demuxed.video {
            if self.video_codec.is_some_and(|c| c != video.codec) {
                self.reset_decoder(core);
            }
            if self.video_codec.is_none()
                && let Some(first) = video.packets.first()
                && !self.ensure_decoder(core, video.codec, &first.data)
            {
                return false;
            }
            self.video_queue.extend(video.packets);
        }
        if self.audio_stream.is_none()
            && let Some(audio) = demuxed.audio
        {
            let track = &audio.track;
            enqueue_muxed_audio(&mut self.audio_queue, audio.packets, |first| {
                Self::ensure_audio_output(core, track, first)
            });
        }
        true
    }

    fn ensure_audio_output(
        core: &mut PlaybackCore,
        track: &AudioTrack,
        first_packet: Option<&[u8]>,
    ) -> bool {
        if core.audio_decoder.is_some() || !core.is_active() {
            return false;
        }
        let Ok(mut decoder) = AudioDecoder::open(track) else {
            return false;
        };
        let mut initial_pcm = Vec::new();
        let mut consumed_first = false;
        if let Some(pkt) = first_packet {
            let _ = decoder.decode(pkt, &mut initial_pcm);
            consumed_first = true;
        }
        if let Ok(output) = AudioOutput::start(
            &core.media_name,
            decoder.sample_rate(),
            decoder.channels(),
            !core.playing,
        ) {
            output.set_muted(core.shared.muted.load(Ordering::Acquire));
            output.set_volume(core.shared.volume());
            output.set_rate(core.shared.rate());
            output.reset(core.clock.position(Instant::now()));
            if !initial_pcm.is_empty() {
                output.push(&initial_pcm);
            }
            core.audio_decoder = Some(decoder);
            core.audio_output = Some(output);
            if core.is_active() {
                core.shared.has_audio.store(true, Ordering::Release);
                core.signal();
            }
            return consumed_first;
        }
        false
    }

    #[cfg(test)]
    pub(super) fn queued_video_len(&self) -> usize {
        self.video_queue.len()
    }

    #[cfg(test)]
    pub(super) fn is_audio_next_ready(&self) -> bool {
        self.audio_stream
            .as_ref()
            .is_some_and(HlsStream::is_next_ready)
    }

    fn record_hls_error(&mut self, core: &mut PlaybackCore, error: &HlsError) {
        tracing::warn!("HLS playback error: {error}");
        self.stream.cancel_prefetch();
        core.set_buffering(false, self.buffered_until);
        core.set_error(error.to_string());
    }

    pub(super) fn feed_packet(
        &mut self,
        core: &mut PlaybackCore,
        packet: MediaPacket,
    ) -> FeedOutcome {
        let Some(dec) = &mut self.decoder else {
            return if core.shared.has_error() {
                FeedOutcome::Failed
            } else {
                FeedOutcome::Accepted
            };
        };
        let pts_us = u64::try_from(packet.pts.as_micros()).unwrap_or(u64::MAX);
        match dec.as_decoder_mut().feed(pts_us, &packet.data) {
            Ok(Fed::Accepted | Fed::Skipped) => {
                if !self.hw_disabled && dec.is_hardware() {
                    if packet.keyframe {
                        self.hw_replay.clear();
                    }
                    if self.hw_replay.len() < MAX_HW_REPLAY_PACKETS {
                        self.hw_replay.push(packet);
                    }
                }
                FeedOutcome::Accepted
            }
            Ok(Fed::Full) => {
                self.video_queue.push_front(packet);
                FeedOutcome::Full
            }
            Err(error) => {
                if !self.hw_disabled && dec.is_hardware() {
                    if packet.keyframe {
                        self.hw_replay.clear();
                    }
                    self.video_queue.push_front(packet);
                }
                FeedOutcome::DecodeFailed(error)
            }
        }
    }
}

impl PlaybackBackend for HlsBackend {
    fn duration(&self) -> Duration {
        self.stream.duration()
    }

    fn decoder(&self) -> Option<&dyn Decoder> {
        self.decoder.as_ref().map(ActiveDecoder::as_decoder)
    }

    fn decoder_mut(&mut self) -> Option<&mut (dyn Decoder + '_)> {
        self.decoder.as_mut().map(ActiveDecoder::as_decoder_mut)
    }

    fn has_more_video(&self) -> bool {
        !self.video_queue.is_empty() || !self.segments_done
    }

    fn audio_at_eof(&self) -> bool {
        self.audio_queue.is_empty() && self.segments_done
    }

    fn is_buffered_stream(&self) -> bool {
        true
    }

    fn resync_audio_to(&mut self, wall: Duration) {
        self.audio_drop_before =
            resync_hls_audio_queue(&mut self.audio_queue, self.audio_stream.as_mut(), wall);
    }

    fn update_buffering(&mut self, core: &mut PlaybackCore) {
        if let Some(prefetched) = self.stream.buffered_until()
            && prefetched > self.buffered_until
        {
            self.buffered_until = prefetched;
            let buffering = core.shared.buffering.load(Ordering::Acquire);
            core.set_buffering(buffering, self.buffered_until);
        }
    }

    fn pump_audio(&mut self, core: &mut PlaybackCore) {
        if self.audio_queue.is_empty()
            && let Some(audio_stream) = &mut self.audio_stream
        {
            let waited = !audio_stream.is_next_ready();
            if waited {
                core.set_buffering(true, self.buffered_until);
            }
            let fetched = audio_stream.next_segment();
            if waited {
                core.set_buffering(false, self.buffered_until);
            }
            if let Ok(Some(seg)) = fetched
                && let Ok(demuxed) = seg.demux()
                && let Some(audio) = demuxed.audio
            {
                Self::ensure_audio_output(core, &audio.track, None);
                enqueue_filtered_audio(
                    &mut self.audio_queue,
                    &mut self.audio_drop_before,
                    audio.packets,
                );
            }
        }
        while core.audio_needs_samples() {
            let Some(packet) = self.audio_queue.pop_front() else {
                break;
            };
            core.decode_and_push_audio(&packet.data);
        }
    }

    fn feed_next_video(&mut self, core: &mut PlaybackCore) -> FeedOutcome {
        if let Some(packet) = self.video_queue.pop_front() {
            return self.feed_packet(core, packet);
        }
        if !self.segments_done {
            if !self.fetch_next_segment(core) && core.shared.has_error() {
                return FeedOutcome::Failed;
            }
            return FeedOutcome::Accepted;
        }
        FeedOutcome::EndOfInput
    }

    fn seek_backend(
        &mut self,
        core: &mut PlaybackCore,
        clamped: Duration,
        _scrub_gen: Option<u64>,
    ) -> bool {
        self.reset_decoder(core);
        self.video_queue.clear();
        self.audio_queue.clear();
        self.audio_drop_before = None;
        self.segments_done = false;
        core.eof_flushed = false;
        let seg_start = self.stream.seek(clamped);
        if let Some(audio) = &mut self.audio_stream {
            audio.seek(clamped);
        }
        self.buffered_until = seg_start;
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
        if track_idx >= self.renditions.len() || self.active_rendition == Some(track_idx) {
            return;
        }
        self.active_rendition = Some(track_idx);
        self.audio_queue.clear();
        core.audio_decoder = None;
        core.audio_output = None;
        core.audio_clock_synced = false;
        (self.audio_stream, self.audio_drop_before) =
            open_rendition_at(&self.stream, &self.renditions, track_idx, pos);
        if core.is_active() {
            core.shared.set_active_audio_track(Some(track_idx));
            core.signal();
        }
    }

    fn select_quality(
        &mut self,
        core: &mut PlaybackCore,
        variant_idx: usize,
        pos: Duration,
    ) -> bool {
        if variant_idx >= self.stream.variants().len() || self.stream.variant() == variant_idx {
            return false;
        }
        core.set_buffering(true, pos);
        match self.stream.select_variant(variant_idx) {
            Ok(_) => {
                if core.is_active() {
                    if let Some(size) = self
                        .stream
                        .variants()
                        .get(variant_idx)
                        .and_then(|v| v.resolution)
                    {
                        *core
                            .shared
                            .coded_size
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner) = size;
                    }
                    let duration_ms =
                        u64::try_from(self.stream.duration().as_millis()).unwrap_or(u64::MAX);
                    core.shared
                        .duration_ms
                        .store(duration_ms, Ordering::Release);
                    core.shared
                        .catalog
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .active_quality = Some(variant_idx);
                }
                true
            }
            Err(error) => {
                tracing::warn!("HLS variant switch failed: {error}");
                self.stream.cancel_prefetch();
                core.set_buffering(false, self.buffered_until);
                core.set_error(error.to_string());
                false
            }
        }
    }

    fn fallback_to_cpu(&mut self, core: &mut PlaybackCore) -> bool {
        if self.hw_disabled
            || !self
                .decoder
                .as_ref()
                .is_some_and(ActiveDecoder::is_hardware)
        {
            return false;
        }
        let Some(codec) = self.video_codec else {
            return false;
        };
        self.hw_disabled = true;
        let cpu = match open_cpu_decoder(codec, self.hint_size()) {
            Ok(cpu) => cpu,
            Err(error) => {
                tracing::debug!(%error, "HLS software video fallback unavailable");
                return false;
            }
        };
        tracing::info!("switching HLS video playback from hardware decode to CPU");
        self.decoder = Some(ActiveDecoder::Cpu(cpu));
        for pkt in self.hw_replay.drain(..).rev() {
            self.video_queue.push_front(pkt);
        }
        core.eof_flushed = false;
        core.clear_error();
        core.bump_decoder_gen();
        true
    }

    fn before_push_slot(&mut self, core: &PlaybackCore, slot: usize) {
        if let Some(dec) = &self.decoder {
            core.update_coded_size_for_slot(dec.as_decoder(), slot);
        }
    }
}

pub(super) fn enqueue_audio_packets(
    queue: &mut VecDeque<MediaPacket>,
    packets: impl IntoIterator<Item = MediaPacket>,
) {
    queue.extend(packets);
    if let Some(excess) = queue.len().checked_sub(MAX_AUDIO_QUEUE_PACKETS) {
        queue.drain(..excess);
    }
}

pub(super) fn enqueue_muxed_audio(
    queue: &mut VecDeque<MediaPacket>,
    packets: Vec<MediaPacket>,
    init_output: impl FnOnce(Option<&[u8]>) -> bool,
) {
    let consumed_first = init_output(packets.first().map(|p| p.data.as_slice()));
    enqueue_audio_packets(queue, packets.into_iter().skip(usize::from(consumed_first)));
}

pub(super) fn open_rendition_at(
    stream: &HlsStream,
    renditions: &[(usize, Rendition)],
    track_idx: usize,
    pos: Duration,
) -> (Option<HlsStream>, Option<Duration>) {
    let mut audio_stream = open_rendition_stream(stream, renditions, Some(track_idx));
    let drop_before = if let Some(audio) = &mut audio_stream {
        audio.seek(pos);
        Some(pos)
    } else {
        None
    };
    (audio_stream, drop_before)
}

pub(super) fn enqueue_filtered_audio(
    queue: &mut VecDeque<MediaPacket>,
    drop_before: &mut Option<Duration>,
    packets: impl IntoIterator<Item = MediaPacket>,
) {
    let floor = *drop_before;
    let before = queue.len();
    enqueue_audio_packets(
        queue,
        packets
            .into_iter()
            .filter(|packet| floor.is_none_or(|min| packet.pts >= min)),
    );
    if queue.len() > before {
        *drop_before = None;
    }
}

pub(super) fn resync_hls_audio_queue(
    queue: &mut VecDeque<MediaPacket>,
    audio_stream: Option<&mut HlsStream>,
    wall: Duration,
) -> Option<Duration> {
    while queue.front().is_some_and(|packet| packet.pts < wall) {
        queue.pop_front();
    }
    // For separate audio renditions, dropping buffered packets leaves the
    // rendition cursor on the old segment; seek it when the remaining queue
    // does not cover `wall`.
    if let Some(stream) = audio_stream
        && (queue.is_empty()
            || queue
                .front()
                .is_some_and(|packet| packet.pts > wall.saturating_add(AUDIO_RESYNC_THRESHOLD)))
    {
        queue.clear();
        stream.seek(wall);
        return Some(wall);
    }
    None
}
