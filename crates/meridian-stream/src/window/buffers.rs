use meridian_media::{
    decode::{DecodeBuffers, ShmBuffer},
    gpu::Planes,
};
use rustix::fs::fstat;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum BufferFingerprint {
    Dmabuf {
        width: u32,
        height: u32,
        fourcc: u32,
        modifier: u64,
        planes: Vec<(u64, u64, u32, u32)>,
    },
    Shm {
        width: u32,
        height: u32,
        stride: u32,
        file_id: (u64, u64),
    },
}

impl BufferFingerprint {
    fn from_dmabuf(planes: &Planes) -> Option<Self> {
        let mut ids = Vec::with_capacity(planes.planes.len());
        for (fd, offset, stride) in &planes.planes {
            let stat = fstat(fd).ok()?;
            ids.push((stat.st_dev, stat.st_ino, *offset, *stride));
        }
        Some(Self::Dmabuf {
            width: planes.width,
            height: planes.height,
            fourcc: planes.fourcc,
            modifier: planes.modifier,
            planes: ids,
        })
    }

    fn from_shm(buf: &ShmBuffer) -> Option<Self> {
        let stat = fstat(&buf.fd).ok()?;
        Some(Self::Shm {
            width: buf.width,
            height: buf.height,
            stride: buf.stride,
            file_id: (stat.st_dev, stat.st_ino),
        })
    }

    pub(super) fn list(buffers: DecodeBuffers<'_>) -> Vec<Option<Self>> {
        match buffers {
            DecodeBuffers::Dmabuf(list) => list.iter().map(Self::from_dmabuf).collect(),
            DecodeBuffers::Shm(list) => list.iter().map(Self::from_shm).collect(),
        }
    }
}

pub(super) fn needs_buffer_reset(
    existing: &[BufferFingerprint],
    incoming: &[Option<BufferFingerprint>],
) -> bool {
    if incoming.len() < existing.len() {
        return true;
    }
    existing
        .iter()
        .zip(incoming)
        .any(|(prev, next)| next.as_ref() != Some(prev))
}
