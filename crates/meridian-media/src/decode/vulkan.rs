//! Decoding on the GPU through Vulkan Video, which nearly every desktop GPU
//! offers. Waited for as it is fed, so nothing has to be polled for.

use std::os::fd::BorrowedFd;

use rustix::event::PollFlags;

use crate::{
    gpu::Gpu,
    nal::Codec,
    video_decode::{DecodeStatus, Output, VideoDecoder},
};

use super::{DecodeBuffers, DecodeError, Decoder, Fed, render_nodes};

/// Opens a Vulkan Video decoder for `codec` across `/dev/dri/renderD*`,
/// trying `preferred_device` (`st_rdev`) first when given.
///
/// # Errors
/// When no render node exposes Vulkan Video decode for `codec` or setup fails.
pub fn open_vulkan(
    codec: Codec,
    first: &[u8],
    largest: usize,
    output: Output,
    preferred_device: Option<u64>,
) -> Result<VideoDecoder, DecodeError> {
    for (_, rdev) in render_nodes(preferred_device) {
        let Ok(gpu) = Gpu::open(rdev) else {
            continue;
        };
        let Some(decoding) = gpu.decoding.as_ref() else {
            continue;
        };
        let supported = match codec {
            Codec::H265 => decoding.h265,
            Codec::H264 => decoding.h264,
        };
        if !supported {
            continue;
        }
        if let Ok(decoder) = VideoDecoder::new_for(codec, &gpu, first, largest, output) {
            return Ok(decoder);
        }
    }
    Err(DecodeError::NoDecoder)
}

impl Decoder for VideoDecoder {
    fn ready_on(&self) -> Option<BorrowedFd<'_>> {
        None
    }

    fn ready_for(&self) -> PollFlags {
        PollFlags::empty()
    }

    fn feed(&mut self, number: u64, picture: &[u8]) -> Result<Fed, DecodeError> {
        Ok(match self.decode(number, picture)? {
            DecodeStatus::Accepted => Fed::Accepted,
            DecodeStatus::Skipped => Fed::Skipped,
            DecodeStatus::Full => Fed::Full,
        })
    }

    fn buffers(&self) -> DecodeBuffers<'_> {
        DecodeBuffers::Dmabuf(VideoDecoder::buffers(self))
    }

    fn take(&mut self) -> Result<Option<(usize, u64)>, DecodeError> {
        Ok(VideoDecoder::take(self))
    }

    fn give_back(&mut self, buffer: usize) -> Result<(), DecodeError> {
        VideoDecoder::give_back(self, buffer);
        Ok(())
    }

    fn flush(&mut self) -> Result<(), DecodeError> {
        VideoDecoder::flush(self);
        Ok(())
    }
}
