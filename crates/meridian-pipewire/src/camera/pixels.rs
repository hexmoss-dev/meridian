use std::{
    io,
    os::fd::{AsFd, BorrowedFd},
    ptr,
};

use super::{CameraPixelFormat, CameraPlane};

/// Maximum bytes mapped from a single DMABUF camera plane (128 MiB, enough for
/// 4K RGBA/YUV planes while bounding untrusted sizes before `mmap`).
const MAX_DMABUF_PLANE_BYTES: usize = 128 << 20;
const DMA_BUF_SYNC_READ: u64 = 1 << 0;
const DMA_BUF_SYNC_START: u64 = 0 << 2;
const DMA_BUF_SYNC_END: u64 = 1 << 2;
const DMA_BUF_IOCTL_SYNC: rustix::ioctl::Opcode = rustix::ioctl::opcode::write::<u64>(b'b', 0);

#[expect(
    unsafe_code,
    reason = "issues Linux DMA_BUF_IOCTL_SYNC to synchronize CPU read access"
)]
fn dmabuf_sync(fd: BorrowedFd<'_>, flags: u64) -> io::Result<bool> {
    loop {
        // SAFETY: `DMA_BUF_IOCTL_SYNC` takes a `struct dma_buf_sync { __u64 flags; }`.
        let result = unsafe {
            rustix::ioctl::ioctl(
                fd,
                rustix::ioctl::Setter::<DMA_BUF_IOCTL_SYNC, u64>::new(flags),
            )
        };
        match result {
            Ok(()) => return Ok(true),
            // Non-dmabuf fds (such as regular files or memfds) do not implement DMA_BUF_IOCTL_SYNC.
            Err(rustix::io::Errno::NOTTY | rustix::io::Errno::INVAL) => return Ok(false),
            // Retry when interrupted waiting on an active GPU/ISP fence.
            Err(rustix::io::Errno::INTR) => {}
            Err(err) => return Err(io::Error::from(err)),
        }
    }
}

struct DmabufMap<'a> {
    ptr: *mut core::ffi::c_void,
    len: usize,
    fd: BorrowedFd<'a>,
}

impl<'a> DmabufMap<'a> {
    #[expect(
        unsafe_code,
        reason = "maps a synchronized linear DMABUF fd read-only for volatile CPU copy"
    )]
    fn map_synced(fd: BorrowedFd<'a>, len: usize) -> io::Result<Self> {
        // SAFETY: `fd` is an open dmabuf whose sync bracket started above, and
        // `len` is bounded by `fstat` size.
        let ptr = unsafe {
            rustix::mm::mmap(
                ptr::null_mut(),
                len,
                rustix::mm::ProtFlags::READ,
                rustix::mm::MapFlags::SHARED,
                fd,
                0,
            )
        }
        .map_err(|err| {
            let _ = dmabuf_sync(fd, DMA_BUF_SYNC_END | DMA_BUF_SYNC_READ);
            io::Error::from(err)
        })?;
        Ok(Self { ptr, len, fd })
    }

    #[expect(
        unsafe_code,
        reason = "reads mapped DMABUF memory through raw pointers without creating &[u8]"
    )]
    fn copy_range(&self, offset: usize) -> Vec<u8> {
        let len = self.len.saturating_sub(offset);
        // SAFETY: `self.ptr..self.ptr + self.len` is a valid read-only mapping
        // held inside an active `DMA_BUF_SYNC_START..DMA_BUF_SYNC_END` bracket.
        unsafe { copy_from_volatile(self.ptr.cast::<u8>().add(offset), len) }
    }
}

impl Drop for DmabufMap<'_> {
    #[expect(
        unsafe_code,
        reason = "ends CPU read sync and unmaps the DMABUF mapping"
    )]
    fn drop(&mut self) {
        let _ = dmabuf_sync(self.fd, DMA_BUF_SYNC_END | DMA_BUF_SYNC_READ);
        // SAFETY: `self.ptr` and `self.len` came from `rustix::mm::mmap`.
        let _ = unsafe { rustix::mm::munmap(self.ptr, self.len) };
    }
}

/// Copies `len` bytes from `src` using volatile reads without forming a shared
/// Rust slice over memory that an external producer or device may alias.
///
/// # Safety
/// `src` must be valid for reads of `len` contiguous bytes for the duration of
/// this call.
#[expect(
    unsafe_code,
    reason = "performs volatile reads over mapped DMABUF memory without &[u8] aliasing"
)]
pub(super) unsafe fn copy_from_volatile(src: *const u8, len: usize) -> Vec<u8> {
    let mut dst = vec![0u8; len];
    let mut i = 0;
    // SAFETY: caller guarantees `src..src + len` is readable; word reads are
    // gated on `align_of::<u64>()` and `i + size_of::<u64>() <= len`.
    unsafe {
        while i < len && !(src.add(i) as usize).is_multiple_of(align_of::<u64>()) {
            dst[i] = ptr::read_volatile(src.add(i));
            i += 1;
        }
        while i + size_of::<u64>() <= len {
            #[expect(
                clippy::cast_ptr_alignment,
                reason = "prefix loop advances src.add(i) to align_of::<u64>()"
            )]
            let word = ptr::read_volatile(src.add(i).cast::<u64>());
            dst[i..i + size_of::<u64>()].copy_from_slice(&word.to_ne_bytes());
            i += size_of::<u64>();
        }
        while i < len {
            dst[i] = ptr::read_volatile(src.add(i));
            i += 1;
        }
    }
    dst
}

pub(super) fn pread_plane_bytes(
    fd: BorrowedFd<'_>,
    offset: usize,
    len: usize,
) -> io::Result<Vec<u8>> {
    let mut buf = vec![0u8; len];
    let mut done = 0;
    while done < len {
        let at = u64::try_from(offset + done)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "plane offset overflow"))?;
        match rustix::io::pread(fd, &mut buf[done..], at) {
            Ok(0) => {
                buf.truncate(done);
                break;
            }
            Ok(read) => done += read,
            Err(rustix::io::Errno::INTR) => {}
            Err(err) => return Err(io::Error::from(err)),
        }
    }
    Ok(buf)
}

fn read_plane_bytes(fd: BorrowedFd<'_>, offset: usize, file_len: usize) -> io::Result<Vec<u8>> {
    if dmabuf_sync(fd, DMA_BUF_SYNC_START | DMA_BUF_SYNC_READ)? {
        let map = DmabufMap::map_synced(fd, file_len)?;
        return Ok(map.copy_range(offset));
    }
    pread_plane_bytes(fd, offset, file_len - offset)
}

pub(super) fn read_linear_dmabuf_planes(
    format: CameraPixelFormat,
    width: u32,
    height: u32,
    planes: &[CameraPlane],
) -> io::Result<Option<(u32, Vec<u8>)>> {
    let mut owned = Vec::with_capacity(planes.len());
    for plane in planes {
        let stat = rustix::fs::fstat(&plane.fd).map_err(io::Error::from)?;
        let file_len = usize::try_from(stat.st_size).unwrap_or(0);
        if file_len == 0 || file_len > MAX_DMABUF_PLANE_BYTES {
            return Ok(None);
        }
        let offset = plane.offset as usize;
        if offset >= file_len {
            return Ok(None);
        }
        owned.push((
            read_plane_bytes(plane.fd.as_fd(), offset, file_len)?,
            plane.stride,
        ));
    }
    Ok(pack_owned_planes(format, width, height, owned))
}

fn pack_owned_planes(
    format: CameraPixelFormat,
    width: u32,
    height: u32,
    mut owned: Vec<(Vec<u8>, u32)>,
) -> Option<(u32, Vec<u8>)> {
    if owned.is_empty() {
        return None;
    }
    let needs_repack = matches!(
        (format, owned.len()),
        (CameraPixelFormat::Nv12, 2..) | (CameraPixelFormat::I420, 3..)
    );
    if !needs_repack {
        let (bytes, first_stride) = owned.swap_remove(0);
        let stride = if first_stride > 0 {
            first_stride
        } else {
            default_stride(format, width)
        };
        return Some((stride, bytes));
    }
    let raw_planes: Vec<(&[u8], u32)> = owned
        .iter()
        .map(|(bytes, stride)| (bytes.as_slice(), *stride))
        .collect();
    pack_cpu_planes(format, width, height, &raw_planes)
}

pub(super) fn pack_cpu_planes(
    format: CameraPixelFormat,
    width: u32,
    height: u32,
    planes: &[(&[u8], u32)],
) -> Option<(u32, Vec<u8>)> {
    let (first_bytes, first_stride) = *planes.first()?;
    let y_stride = if first_stride > 0 {
        first_stride
    } else {
        default_stride(format, width)
    };
    if planes.len() == 1 {
        return Some((y_stride, first_bytes.to_vec()));
    }
    let w = width as usize;
    let h = height as usize;
    match format {
        CameraPixelFormat::Nv12 if planes.len() >= 2 => {
            let (uv_bytes, raw_uv_stride) = planes[1];
            let uv_rows = h.div_ceil(2);
            let uv_row_bytes = w.div_ceil(2).checked_mul(2)?;
            let uv_stride = if raw_uv_stride > 0 {
                raw_uv_stride as usize
            } else {
                uv_row_bytes
            };
            let y_stride_usize = y_stride as usize;
            let out_stride = u32::try_from(w.max(uv_row_bytes)).ok()?;
            let out_stride_usize = out_stride as usize;
            if y_stride_usize < w
                || uv_stride < uv_row_bytes
                || first_bytes.len() < y_stride_usize.checked_mul(h)?
                || uv_bytes.len() < uv_stride.checked_mul(uv_rows)?
            {
                return None;
            }
            let y_out_len = out_stride_usize.checked_mul(h)?;
            let uv_out_len = out_stride_usize.checked_mul(uv_rows)?;
            let mut out = vec![0u8; y_out_len.checked_add(uv_out_len)?];
            for row in 0..h {
                out[row * out_stride_usize..row * out_stride_usize + w]
                    .copy_from_slice(&first_bytes[row * y_stride_usize..row * y_stride_usize + w]);
            }
            let uv_dst = &mut out[y_out_len..];
            for row in 0..uv_rows {
                uv_dst[row * out_stride_usize..row * out_stride_usize + uv_row_bytes]
                    .copy_from_slice(&uv_bytes[row * uv_stride..row * uv_stride + uv_row_bytes]);
            }
            Some((out_stride, out))
        }
        CameraPixelFormat::I420 if planes.len() >= 3 => {
            let (blue_bytes, blue_raw_stride) = planes[1];
            let (red_bytes, red_raw_stride) = planes[2];
            let uv_w = w.div_ceil(2);
            let uv_h = h.div_ceil(2);
            let y_stride_usize = y_stride as usize;
            let blue_stride = if blue_raw_stride > 0 {
                blue_raw_stride as usize
            } else {
                uv_w
            };
            let red_stride = if red_raw_stride > 0 {
                red_raw_stride as usize
            } else {
                uv_w
            };
            if y_stride_usize < w
                || blue_stride < uv_w
                || red_stride < uv_w
                || first_bytes.len() < y_stride_usize.checked_mul(h)?
                || blue_bytes.len() < blue_stride.checked_mul(uv_h)?
                || red_bytes.len() < red_stride.checked_mul(uv_h)?
            {
                return None;
            }
            let y_out_len = w.checked_mul(h)?;
            let uv_out_len = uv_w.checked_mul(uv_h)?;
            let mut out = vec![0u8; y_out_len.checked_add(uv_out_len.checked_mul(2)?)?];
            for row in 0..h {
                out[row * w..(row + 1) * w]
                    .copy_from_slice(&first_bytes[row * y_stride_usize..row * y_stride_usize + w]);
            }
            let blue_dst = &mut out[y_out_len..y_out_len + uv_out_len];
            for row in 0..uv_h {
                blue_dst[row * uv_w..(row + 1) * uv_w]
                    .copy_from_slice(&blue_bytes[row * blue_stride..row * blue_stride + uv_w]);
            }
            let red_dst = &mut out[y_out_len + uv_out_len..];
            for row in 0..uv_h {
                red_dst[row * uv_w..(row + 1) * uv_w]
                    .copy_from_slice(&red_bytes[row * red_stride..row * red_stride + uv_w]);
            }
            Some((width, out))
        }
        _ => Some((y_stride, first_bytes.to_vec())),
    }
}

fn default_stride(format: CameraPixelFormat, width: u32) -> u32 {
    match format {
        CameraPixelFormat::Nv12 | CameraPixelFormat::I420 => width,
        CameraPixelFormat::Yuy2 => width.saturating_mul(2),
        CameraPixelFormat::Bgra
        | CameraPixelFormat::Rgba
        | CameraPixelFormat::Bgrx
        | CameraPixelFormat::Rgbx => width.saturating_mul(4),
    }
}

#[cfg(test)]
mod tests;
