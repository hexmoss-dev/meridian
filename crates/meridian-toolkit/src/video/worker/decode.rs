//! Video/audio decoder initialization, polling, dmabuf/shm slot pushing, and pixel conversion.

use std::{
    collections::HashMap,
    fs,
    os::{
        fd::{AsRawFd, RawFd},
        unix::fs::MetadataExt,
    },
    sync::{atomic::Ordering, mpsc::Sender},
    time::Duration,
};

use meridian_media::{
    audio::{AudioDecoder, AudioOutput},
    container::MediaIndex,
    decode::{DecodeBuffers, Decoder, cpu::CpuDecoder, v4l2::V4l2},
    gpu::{Gpu, Planes},
    mp4::AudioTrack,
    video_decode::{Output, VideoDecoder},
};
use rustix::event::{PollFd, PollFlags, poll};

use super::{ActiveDecoder, MediaStream, PollOutcome, SharedState};
use crate::{
    error::ArcError,
    image::{ColorEncoding, FramePusher, OwnedDmabuf, OwnedDmabufPlane, PixelBufferPool},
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

pub(in crate::video) fn open_hardware_first(
    index: &MediaIndex,
    first_keyframe: &[u8],
) -> Result<ActiveDecoder, VideoError> {
    let video = &index.video;
    let size = (video.width, video.height);
    let largest = video.largest_packet_bytes();
    open_decoder_for(video.codec, size, largest, first_keyframe)
}

pub(in crate::video) fn open_decoder_for(
    codec: meridian_media::container::VideoCodec,
    size: (u32, u32),
    largest: usize,
    first_keyframe: &[u8],
) -> Result<ActiveDecoder, VideoError> {
    if let Some(nal_codec) = codec.as_nal_codec() {
        let v4l2_compatible =
            meridian_media::nal::annex_b_is_8bit_420(nal_codec, first_keyframe) != Some(false);
        if v4l2_compatible {
            match V4l2::open(nal_codec, size, largest) {
                Ok(v4l2) => return Ok(ActiveDecoder::Hardware(Box::new(v4l2))),
                Err(err) => tracing::debug!(%err, "v4l2 video decode unavailable"),
            }
        }
        if let Some(vulkan) = open_vulkan_decoder(nal_codec, first_keyframe, largest, Output::Yuv) {
            return Ok(ActiveDecoder::Hardware(Box::new(vulkan)));
        }
    }
    let cpu = CpuDecoder::open(codec, size)
        .map_err(|err| VideoError::Decode(ArcError::new(err)))?
        .with_auto_resize(true);
    Ok(ActiveDecoder::Cpu(cpu))
}

pub(in crate::video) fn open_vulkan_decoder(
    codec: meridian_media::nal::Codec,
    first_keyframe: &[u8],
    largest: usize,
    output: Output,
) -> Option<VideoDecoder> {
    let entries = fs::read_dir("/dev/dri").ok()?;
    for entry in entries.flatten() {
        let name = entry.file_name();
        if !name.to_string_lossy().starts_with("renderD") {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        let Ok(gpu) = Gpu::open(meta.rdev()) else {
            continue;
        };
        let Some(decoding) = gpu.decoding.as_ref() else {
            continue;
        };
        let supported = match codec {
            meridian_media::nal::Codec::H265 => decoding.h265,
            meridian_media::nal::Codec::H264 => decoding.h264,
        };
        if !supported {
            continue;
        }
        if let Ok(decoder) = VideoDecoder::new_for(codec, &gpu, first_keyframe, largest, output) {
            return Some(decoder);
        }
    }
    None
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

struct SlotFingerprint {
    width: u32,
    height: u32,
    fourcc: u32,
    modifier: u64,
    planes: Vec<(RawFd, u32, u32)>,
}

impl SlotFingerprint {
    fn of(planes: &Planes) -> Self {
        Self {
            width: planes.width,
            height: planes.height,
            fourcc: planes.fourcc,
            modifier: planes.modifier,
            planes: planes
                .planes
                .iter()
                .map(|(fd, offset, stride)| (fd.as_raw_fd(), *offset, *stride))
                .collect(),
        }
    }

    fn matches(&self, planes: &Planes) -> bool {
        self.width == planes.width
            && self.height == planes.height
            && self.fourcc == planes.fourcc
            && self.modifier == planes.modifier
            && self.planes.len() == planes.planes.len()
            && self.planes.iter().zip(&planes.planes).all(
                |(&(fd, off, stride), (pfd, poff, pstride))| {
                    fd == pfd.as_raw_fd() && off == *poff && stride == *pstride
                },
            )
    }
}

#[derive(Default)]
pub(in crate::video) struct DmabufSlotCache {
    decoder_gen: u64,
    pool_identity: (usize, usize),
    slots: HashMap<usize, SlotFingerprint>,
}

impl DmabufSlotCache {
    pub(in crate::video) fn clear(&mut self) {
        self.slots.clear();
        self.pool_identity = (0, 0);
    }

    fn sync_pool(&mut self, decoder_gen: u64, planes_list: &[Planes], pusher: &FramePusher) {
        let identity = (planes_list.as_ptr().addr(), planes_list.len());
        if self.decoder_gen == decoder_gen && self.pool_identity == identity {
            return;
        }
        if !self.slots.is_empty() {
            pusher.invalidate_slots();
            self.slots.clear();
        }
        self.decoder_gen = decoder_gen;
        self.pool_identity = identity;
    }

    fn ensure_registered(
        &mut self,
        slot: usize,
        slot_key: u64,
        planes: &Planes,
        pusher: &FramePusher,
    ) -> bool {
        if self.slots.get(&slot).is_some_and(|fp| fp.matches(planes)) {
            return true;
        }
        let dmabuf = match clone_owned_dmabuf(planes) {
            Ok(dmabuf) => dmabuf,
            Err(error) => {
                tracing::warn!("failed duplicating dmabuf planes: {error}");
                return false;
            }
        };
        if !pusher.register_dmabuf_slot(slot_key, dmabuf) {
            return false;
        }
        self.slots.insert(slot, SlotFingerprint::of(planes));
        true
    }
}

pub(in crate::video) fn push_decoded_slot(
    decoder: &mut dyn Decoder,
    slot: usize,
    decoder_gen: u64,
    pusher: &FramePusher,
    release_tx: &Sender<(u64, usize)>,
    shm_pool: &PixelBufferPool,
    dmabuf_slots: &mut DmabufSlotCache,
) {
    match decoder.buffers() {
        DecodeBuffers::Dmabuf(planes_list) => {
            if !pusher.is_connected() {
                let _ = decoder.give_back(slot);
                return;
            }
            let Some(planes) = planes_list.get(slot) else {
                let _ = decoder.give_back(slot);
                return;
            };
            dmabuf_slots.sync_pool(decoder_gen, planes_list, pusher);
            let slot_key = (decoder_gen << 16) | (slot as u64 & 0xffff);
            if !dmabuf_slots.ensure_registered(slot, slot_key, planes, pusher) {
                let _ = decoder.give_back(slot);
                return;
            }
            let tx = release_tx.clone();
            if !pusher.present_dmabuf_slot(slot_key, None, move || {
                let _ = tx.send((decoder_gen, slot));
            }) {
                // `present_dmabuf_slot` already ran the release closure on rejection.
                dmabuf_slots.slots.remove(&slot);
            }
        }
        DecodeBuffers::Shm(buffers) => {
            if let Some(shm) = buffers.get(slot) {
                let total = (shm.stride as usize).saturating_mul(shm.height as usize);
                let mut buf = shm_pool.take(total);
                if shm.read_into(&mut buf).is_ok() {
                    pusher.push_pixels_pooled(shm.width, shm.height, shm.stride, buf, shm_pool);
                } else {
                    shm_pool.recycle(buf);
                }
            }
            let _ = decoder.give_back(slot);
        }
    }
}

fn clone_owned_dmabuf(planes: &Planes) -> std::io::Result<OwnedDmabuf> {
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
        encoding: ColorEncoding::LIMITED_BT709,
    })
}

pub(in crate::video) fn bgrx_to_rgba_in_place(bytes: &mut [u8]) {
    for pixel in bytes.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
        pixel[3] = 0xff;
    }
}
