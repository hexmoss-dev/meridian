//! Video/audio decoder initialization, polling, dmabuf/shm slot pushing, and pixel conversion.

use std::{
    collections::HashMap,
    os::fd::AsFd,
    sync::{atomic::Ordering, mpsc::Sender},
    time::Duration,
};

use meridian_media::{
    audio::{AudioDecoder, AudioOutput},
    container::{MediaIndex, VideoCodec},
    decode::{
        DecodeBuffers, Decoder, ShmBuffer, cpu::CpuDecoder, open_vulkan, v4l2::V4l2,
        vaapi::VaapiDecoder,
    },
    gpu::Planes,
    mp4::AudioTrack,
    video_decode::{Output, VideoDecoder},
};
use rustix::event::{PollFd, PollFlags, poll};

use super::{ActiveDecoder, MediaStream, PollOutcome, SharedState};
use crate::{
    error::ArcError,
    image::{ColorEncoding, FramePusher, OwnedDmabuf, OwnedDmabufPlane, YuvMatrix, fd_identity},
    video::VideoError,
};

pub(in crate::video) fn poll_decoder(decoder: &dyn Decoder, timeout: Duration) -> PollOutcome {
    let Some(fd) = decoder.ready_on() else {
        return PollOutcome::NoFd;
    };
    let mut pfd = [PollFd::new(&fd, decoder.ready_for() | PollFlags::ERR)];
    let spec = rustix::time::Timespec {
        tv_sec: i64::try_from(timeout.as_secs()).unwrap_or(0),
        tv_nsec: i64::from(timeout.subsec_nanos()),
    };
    match poll(&mut pfd, Some(&spec)) {
        Ok(ready) if ready > 0 => PollOutcome::Ready(pfd[0].revents()),
        Ok(_) | Err(rustix::io::Errno::INTR) => PollOutcome::Timeout,
        Err(err) => {
            tracing::debug!(%err, "polling video decoder failed");
            PollOutcome::Failed
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::video) enum HardwareDecoderKind {
    V4l2,
    Vulkan,
    Vaapi,
}

pub(in crate::video) const HARDWARE_DECODE_ORDER: [HardwareDecoderKind; 3] = [
    HardwareDecoderKind::V4l2,
    HardwareDecoderKind::Vulkan,
    HardwareDecoderKind::Vaapi,
];

pub(in crate::video) fn select_hardware_first<T, E>(
    mut try_hw: impl FnMut(HardwareDecoderKind) -> Option<T>,
    open_cpu: impl FnOnce() -> Result<T, E>,
) -> Result<T, E> {
    for kind in HARDWARE_DECODE_ORDER {
        if let Some(decoder) = try_hw(kind) {
            return Ok(decoder);
        }
    }
    open_cpu()
}

// Maximum video side allowed when probing hardware decoders (16K), matching
// `CpuDecoder` and GPU texture limits so oversized headers fail immediately.
const MAX_HW_VIDEO_DIM: u32 = 16_384;

pub(in crate::video) fn open_v4l2_decoder(
    codec: VideoCodec,
    size: (u32, u32),
    largest: usize,
    first_keyframe: &[u8],
) -> Option<V4l2> {
    let nal_codec = codec.as_nal_codec()?;
    if size.0 == 0 || size.1 == 0 || size.0 > MAX_HW_VIDEO_DIM || size.1 > MAX_HW_VIDEO_DIM {
        return None;
    }
    let v4l2_compatible =
        meridian_media::nal::annex_b_is_8bit_420(nal_codec, first_keyframe) != Some(false);
    if !v4l2_compatible {
        return None;
    }
    match V4l2::open(nal_codec, size, largest) {
        Ok(v4l2) => Some(v4l2),
        Err(err) => {
            tracing::debug!(%err, "v4l2 video decode unavailable");
            None
        }
    }
}

pub(in crate::video) fn open_vulkan_decoder(
    codec: VideoCodec,
    first_keyframe: &[u8],
    largest: usize,
    output: Output,
    preferred_device: Option<u64>,
) -> Option<VideoDecoder> {
    let nal_codec = codec.as_nal_codec()?;
    match open_vulkan(nal_codec, first_keyframe, largest, output, preferred_device) {
        Ok(decoder) => Some(decoder),
        Err(err) => {
            tracing::debug!(%err, "vulkan video decode unavailable");
            None
        }
    }
}

pub(in crate::video) fn open_vaapi_decoder(
    codec: VideoCodec,
    preferred_device: Option<u64>,
) -> Option<VaapiDecoder> {
    match VaapiDecoder::open_on_device(codec, preferred_device) {
        Ok(vaapi) => Some(vaapi),
        Err(err) => {
            tracing::debug!(%err, "vaapi video decode unavailable");
            None
        }
    }
}

pub(in crate::video) fn open_cpu_decoder(
    codec: VideoCodec,
    size: (u32, u32),
) -> Result<CpuDecoder, VideoError> {
    Ok(CpuDecoder::open(codec, size)
        .map_err(|err| VideoError::Decode(ArcError::new(err)))?
        .with_auto_resize(true))
}

pub(in crate::video) fn open_hardware_first(
    index: &MediaIndex,
    first_keyframe: &[u8],
    preferred_device: Option<u64>,
) -> Result<ActiveDecoder, VideoError> {
    let video = &index.video;
    let size = (video.width, video.height);
    let largest = video.largest_packet_bytes();
    open_decoder_for(video.codec, size, largest, first_keyframe, preferred_device)
}

pub(in crate::video) fn open_decoder_for(
    codec: VideoCodec,
    size: (u32, u32),
    largest: usize,
    first_keyframe: &[u8],
    preferred_device: Option<u64>,
) -> Result<ActiveDecoder, VideoError> {
    if size.0 == 0 || size.1 == 0 || size.0 > MAX_HW_VIDEO_DIM || size.1 > MAX_HW_VIDEO_DIM {
        return open_cpu_decoder(codec, size).map(ActiveDecoder::Cpu);
    }
    select_hardware_first(
        |kind| match kind {
            HardwareDecoderKind::V4l2 => open_v4l2_decoder(codec, size, largest, first_keyframe)
                .map(|v4l2| ActiveDecoder::Hardware(Box::new(v4l2))),
            HardwareDecoderKind::Vulkan => open_vulkan_decoder(
                codec,
                first_keyframe,
                largest,
                Output::Yuv,
                preferred_device,
            )
            .map(|vulkan| ActiveDecoder::Hardware(Box::new(vulkan))),
            HardwareDecoderKind::Vaapi => open_vaapi_decoder(codec, preferred_device)
                .map(|vaapi| ActiveDecoder::Hardware(Box::new(vaapi))),
        },
        || open_cpu_decoder(codec, size).map(ActiveDecoder::Cpu),
    )
}

pub(in crate::video) fn start_audio_output(
    media_name: &str,
    decoder: &AudioDecoder,
    shared: &SharedState,
    initial_pcm: &[f32],
) -> Option<AudioOutput> {
    match AudioOutput::start(media_name, decoder.sample_rate(), decoder.channels(), true) {
        Ok(output) => {
            output.set_muted(shared.muted.load(Ordering::Acquire));
            output.set_volume(shared.volume());
            output.set_rate(shared.rate());
            if !initial_pcm.is_empty() {
                output.push(initial_pcm);
            }
            Some(output)
        }
        Err(error) => {
            tracing::warn!("PipeWire audio sink unavailable, playing silently: {error}");
            None
        }
    }
}

pub(in crate::video) fn open_indexed_audio_track_with(
    tracks: &[AudioTrack],
    track_idx: usize,
    media_name: &str,
    shared: &SharedState,
    read_first: impl FnOnce(&mut Vec<u8>) -> bool,
) -> (
    Option<usize>,
    Option<AudioDecoder>,
    Option<AudioOutput>,
    usize,
) {
    let Some(track) = tracks.get(track_idx) else {
        return (None, None, None, 0);
    };
    let mut decoder = match AudioDecoder::open(track) {
        Ok(decoder) => decoder,
        Err(error) => {
            tracing::warn!("playing video without sound: {error}");
            return (None, None, None, 0);
        }
    };
    let mut initial_pcm = Vec::new();
    let mut cursor = 0usize;
    if !track.samples.is_empty() {
        let mut pkt = Vec::new();
        if read_first(&mut pkt) {
            cursor = 1;
            let _ = decoder.decode(&pkt, &mut initial_pcm);
        }
    }
    match start_audio_output(media_name, &decoder, shared, &initial_pcm) {
        Some(output) => (Some(track_idx), Some(decoder), Some(output), cursor),
        None => (None, None, None, 0),
    }
}

pub(super) fn open_audio_track<R: MediaStream>(
    index: &MediaIndex,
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

pub(in crate::video) struct SlotFingerprint {
    width: u32,
    height: u32,
    fourcc: u32,
    modifier: u64,
    encoding: meridian_media::gpu::ColorEncoding,
    planes: Vec<((u64, u64), u32, u32)>,
}

impl SlotFingerprint {
    pub(super) fn of(planes: &Planes) -> Option<Self> {
        let mut ids = Vec::with_capacity(planes.planes.len());
        for (fd, offset, stride) in &planes.planes {
            ids.push((fd_identity(fd.as_fd())?, *offset, *stride));
        }
        Some(Self {
            width: planes.width,
            height: planes.height,
            fourcc: planes.fourcc,
            modifier: planes.modifier,
            encoding: planes.encoding,
            planes: ids,
        })
    }

    pub(super) fn matches(&self, planes: &Planes) -> bool {
        self.width == planes.width
            && self.height == planes.height
            && self.fourcc == planes.fourcc
            && self.modifier == planes.modifier
            && self.encoding == planes.encoding
            && self.planes.len() == planes.planes.len()
            && self.planes.iter().zip(&planes.planes).all(
                |(&(id, off, stride), (pfd, poff, pstride))| {
                    fd_identity(pfd.as_fd()) == Some(id) && off == *poff && stride == *pstride
                },
            )
    }
}

pub(in crate::video) struct SlotPoolCache<F> {
    decoder_gen: u64,
    last_pool_len: usize,
    slots: HashMap<usize, F>,
}

impl<F> Default for SlotPoolCache<F> {
    fn default() -> Self {
        Self {
            decoder_gen: 0,
            last_pool_len: 0,
            slots: HashMap::new(),
        }
    }
}

impl<F> SlotPoolCache<F> {
    pub(in crate::video) fn clear(&mut self) {
        self.slots.clear();
        self.last_pool_len = 0;
    }

    fn sync_pool<B>(
        &mut self,
        decoder_gen: u64,
        buffers: &[B],
        pusher: &FramePusher,
        matches: impl Fn(&F, &B) -> bool,
    ) {
        let reset = self.decoder_gen != decoder_gen
            || buffers.len() < self.last_pool_len
            || self
                .slots
                .iter()
                .any(|(&idx, fp)| !buffers.get(idx).is_some_and(|buf| matches(fp, buf)));
        if reset && !self.slots.is_empty() {
            pusher.invalidate_slots();
            self.slots.clear();
        }
        self.decoder_gen = decoder_gen;
        self.last_pool_len = buffers.len();
    }

    fn ensure_registered<B>(
        &mut self,
        slot: usize,
        slot_key: u64,
        buffer: &B,
        matches: impl Fn(&F, &B) -> bool,
        register: impl FnOnce(u64, &B) -> Option<F>,
    ) -> bool {
        if self.slots.get(&slot).is_some_and(|fp| matches(fp, buffer)) {
            return true;
        }
        let Some(fingerprint) = register(slot_key, buffer) else {
            return false;
        };
        self.slots.insert(slot, fingerprint);
        true
    }
}

pub(in crate::video) type DmabufSlotCache = SlotPoolCache<SlotFingerprint>;
pub(in crate::video) type ShmSlotCache = SlotPoolCache<ShmSlotFingerprint>;

pub(in crate::video) fn dmabuf_slot_supported(
    decoder: &dyn Decoder,
    slot: usize,
    pusher: &FramePusher,
) -> bool {
    let DecodeBuffers::Dmabuf(planes_list) = decoder.buffers() else {
        return true;
    };
    if pusher.dmabuf_import_failed() {
        return false;
    }
    planes_list
        .get(slot)
        .is_none_or(|planes| pusher.supports_dmabuf(planes.fourcc, planes.modifier))
}

pub(in crate::video) struct ShmSlotFingerprint {
    width: u32,
    height: u32,
    stride: u32,
    fd_id: (u64, u64),
}

impl ShmSlotFingerprint {
    pub(super) fn of(shm: &ShmBuffer) -> Option<Self> {
        Some(Self {
            width: shm.width,
            height: shm.height,
            stride: shm.stride,
            fd_id: fd_identity(shm.fd.as_fd())?,
        })
    }

    pub(super) fn matches(&self, shm: &ShmBuffer) -> bool {
        self.width == shm.width
            && self.height == shm.height
            && self.stride == shm.stride
            && fd_identity(shm.fd.as_fd()) == Some(self.fd_id)
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "registers and presents a pooled video slot across dmabuf and shm paths"
)]
fn push_pool_slot<B, F>(
    buffers: &[B],
    slot: usize,
    decoder_gen: u64,
    pusher: &FramePusher,
    release_tx: &Sender<(u64, usize)>,
    cache: &mut SlotPoolCache<F>,
    matches: impl Fn(&F, &B) -> bool,
    register: impl FnOnce(u64, &B) -> Option<F>,
    present: impl FnOnce(u64, Box<dyn FnOnce() + Send + 'static>) -> bool,
) -> bool {
    let Some(buffer) = buffers.get(slot) else {
        return false;
    };
    cache.sync_pool(decoder_gen, buffers, pusher, &matches);
    let slot_key = (decoder_gen << 16) | (slot as u64 & 0xffff);
    if !cache.ensure_registered(slot, slot_key, buffer, matches, register) {
        return false;
    }
    let tx = release_tx.clone();
    if !present(
        slot_key,
        Box::new(move || {
            let _ = tx.send((decoder_gen, slot));
        }),
    ) {
        // The presenter already ran the release closure on rejection.
        cache.slots.remove(&slot);
    }
    true
}

fn register_dmabuf_entry(
    slot_key: u64,
    planes: &Planes,
    pusher: &FramePusher,
) -> Option<SlotFingerprint> {
    let Some(fingerprint) = SlotFingerprint::of(planes) else {
        tracing::warn!("failed inspecting dmabuf plane identity");
        return None;
    };
    let dmabuf = match clone_owned_dmabuf(planes) {
        Ok(dmabuf) => dmabuf,
        Err(error) => {
            tracing::warn!("failed duplicating dmabuf planes: {error}");
            return None;
        }
    };
    pusher
        .register_dmabuf_slot(slot_key, dmabuf)
        .then_some(fingerprint)
}

fn register_shm_entry(
    slot_key: u64,
    shm: &ShmBuffer,
    pusher: &FramePusher,
) -> Option<ShmSlotFingerprint> {
    let Some(fingerprint) = ShmSlotFingerprint::of(shm) else {
        tracing::warn!("failed inspecting shared video buffer identity");
        return None;
    };
    let fd = match shm.fd.try_clone() {
        Ok(fd) => fd,
        Err(error) => {
            tracing::warn!("failed duplicating shared video buffer fd: {error}");
            return None;
        }
    };
    pusher
        .register_shm_slot(slot_key, fd, shm.width, shm.height, shm.stride)
        .then_some(fingerprint)
}

pub(in crate::video) fn push_decoded_slot(
    decoder: &mut dyn Decoder,
    slot: usize,
    decoder_gen: u64,
    pusher: &FramePusher,
    release_tx: &Sender<(u64, usize)>,
    shm_slots: &mut ShmSlotCache,
    dmabuf_slots: &mut DmabufSlotCache,
) {
    if !pusher.is_connected() {
        let _ = decoder.give_back(slot);
        return;
    }
    let handed = match decoder.buffers() {
        DecodeBuffers::Dmabuf(planes_list) => push_pool_slot(
            planes_list,
            slot,
            decoder_gen,
            pusher,
            release_tx,
            dmabuf_slots,
            SlotFingerprint::matches,
            |key, planes| register_dmabuf_entry(key, planes, pusher),
            |key, cb| pusher.present_dmabuf_slot(key, None, cb),
        ),
        DecodeBuffers::Shm(buffers) => push_pool_slot(
            buffers,
            slot,
            decoder_gen,
            pusher,
            release_tx,
            shm_slots,
            ShmSlotFingerprint::matches,
            |key, shm| register_shm_entry(key, shm, pusher),
            |key, cb| pusher.present_shm_slot(key, cb),
        ),
    };
    if !handed {
        let _ = decoder.give_back(slot);
    }
}

pub(super) fn color_encoding_from_media(
    encoding: meridian_media::gpu::ColorEncoding,
) -> ColorEncoding {
    let matrix = match encoding.matrix {
        meridian_media::gpu::YuvMatrix::Bt601 => YuvMatrix::Bt601,
        meridian_media::gpu::YuvMatrix::Bt2020 => YuvMatrix::Bt2020,
        _ => YuvMatrix::Bt709,
    };
    ColorEncoding::new(matrix, encoding.full_range)
}

pub(super) fn clone_owned_dmabuf(planes: &Planes) -> std::io::Result<OwnedDmabuf> {
    let mut owned = Vec::with_capacity(planes.planes.len());
    for (fd, offset, stride) in &planes.planes {
        owned.push(OwnedDmabufPlane {
            fd: fd.try_clone()?,
            offset: *offset,
            stride: *stride,
        });
    }
    Ok(OwnedDmabuf {
        width: planes.width,
        height: planes.height,
        fourcc: planes.fourcc,
        modifier: planes.modifier,
        planes: owned,
        encoding: color_encoding_from_media(planes.encoding),
    })
}

pub(in crate::video) fn bgrx_to_rgba_in_place(bytes: &mut [u8]) {
    for pixel in bytes.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
        pixel[3] = 0xff;
    }
}
