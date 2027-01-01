use std::{fs::File, rc::Rc};

use wayland_client::protocol::wl_buffer::WlBuffer;

use meridian_media::{
    convert::Converter,
    cpu::CpuEncoder,
    gpu::{Commands, Gpu, Imported, Readable, Timeline},
    video::VideoEncoder,
};

pub(super) struct Buffer {
    pub(super) proxy: WlBuffer,
    pub(super) size: (u32, u32),
    pub(super) memory: Memory,
}

pub(super) enum Memory {
    Gpu(Imported),
    Shared(File),
}

impl Drop for Buffer {
    fn drop(&mut self) {
        self.proxy.destroy();
    }
}

#[expect(
    clippy::large_enum_variant,
    reason = "one is made per recording, and moves no further"
)]
pub(super) enum Encoding {
    Gpu {
        gpu: Rc<Gpu>,
        converter: Converter,
        commands: Commands,
        converted: Timeline,
        frames: u64,
        encoder: VideoEncoder,
    },
    ReadBack {
        gpu: Rc<Gpu>,
        converter: Converter,
        commands: Commands,
        readable: Readable,
        encoder: CpuEncoder,
    },
    Cpu {
        encoder: CpuEncoder,
        nv12: Vec<u8>,
    },
}

impl Encoding {
    pub(super) fn kind(&self) -> EncodingKind {
        match self {
            Self::Gpu { .. } => EncodingKind::Gpu,
            Self::ReadBack { .. } => EncodingKind::ReadBack,
            Self::Cpu { .. } => EncodingKind::Cpu,
        }
    }
}

pub(super) fn buffers_use_gpu(buffers: &[Buffer]) -> bool {
    !buffers.is_empty()
        && buffers
            .iter()
            .all(|buffer| matches!(buffer.memory, Memory::Gpu(_)))
}

pub(super) fn try_modifiers<T>(
    mut remaining: Vec<u64>,
    mut try_allocate: impl FnMut(&[u64]) -> Result<T, Option<u64>>,
) -> Option<T> {
    while !remaining.is_empty() {
        match try_allocate(&remaining) {
            Ok(value) => return Some(value),
            Err(Some(rejected_modifier)) => {
                let before = remaining.len();
                remaining.retain(|&modifier| modifier != rejected_modifier);
                if remaining.len() == before {
                    return None;
                }
            }
            Err(None) => return None,
        }
    }
    None
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum EncodingKind {
    Gpu,
    ReadBack,
    Cpu,
}

impl EncodingKind {
    const fn requires_gpu(self) -> bool {
        matches!(self, Self::Gpu | Self::ReadBack)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ConstraintsAction {
    Keep,
    Reset,
    SwitchReadBackToCpu,
    Finalize,
}

pub(super) fn plan_constraints_action(
    current: Option<EncodingKind>,
    buffers_are_gpu: bool,
    mp4_has_video: bool,
) -> ConstraintsAction {
    let Some(current) = current else {
        return ConstraintsAction::Keep;
    };
    if current.requires_gpu() == buffers_are_gpu {
        return ConstraintsAction::Keep;
    }
    if !mp4_has_video {
        return ConstraintsAction::Reset;
    }
    match current {
        EncodingKind::ReadBack if !buffers_are_gpu => ConstraintsAction::SwitchReadBackToCpu,
        EncodingKind::Gpu | EncodingKind::Cpu | EncodingKind::ReadBack => {
            ConstraintsAction::Finalize
        }
    }
}

pub(super) fn rgba_byte_len(width: u32, height: u32) -> Option<usize> {
    if width == 0 || height == 0 {
        return None;
    }
    usize::try_from(width)
        .ok()?
        .checked_mul(usize::try_from(height).ok()?)?
        .checked_mul(4)
}

pub(super) fn nv12_coded_layout(picture: (u32, u32)) -> Option<((u32, u32), usize)> {
    if picture.0 == 0 || picture.1 == 0 {
        return None;
    }
    let width = picture.0.checked_next_multiple_of(16)?;
    let height = picture.1.checked_next_multiple_of(16)?;
    let pixels = usize::try_from(width)
        .ok()?
        .checked_mul(usize::try_from(height).ok()?)?;
    let bytes = (pixels / 2).checked_mul(3)?;
    Some(((width, height), bytes))
}
