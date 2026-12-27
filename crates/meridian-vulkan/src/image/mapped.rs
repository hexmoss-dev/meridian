use std::{ops::Range, sync::Arc};

use ash::vk;

use crate::{Called, Device, VulkanError};

use super::{Spare, Spares};

/// A buffer mapped for the CPU: what the GPU wrote, read back, or what it
/// is to read, written ahead.
pub struct Mapped {
    device: Arc<Device>,
    pub buffer: vk::Buffer,
    memory: vk::DeviceMemory,
    mapped: *mut u8,
    pub size: usize,
    usage: vk::BufferUsageFlags,
    host: Host,
    coherent: bool,
    pub(crate) spares: Option<Arc<Spares<Self>>>,
}

impl Spare for Mapped {
    fn bytes(&self) -> usize {
        self.size
    }
}

/// What a flush of memory that is not coherent is widened to: every
/// device's `nonCoherentAtomSize` is a power of two of 256 at most, so
/// divides it.
const ATOM: usize = 256;

/// Which way data goes through a mapped buffer, which decides the memory
/// that suits it best.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Host {
    /// The CPU reads what the GPU wrote: cached memory.
    Reads,
    /// The CPU writes what the GPU reads: memory the GPU reads fastest,
    /// written through.
    Writes,
}

// SAFETY: the pointer is to memory the buffer owns and keeps mapped; it is
// only reached through `&self` to read and `&mut self` to write, as any
// owned bytes would be.
unsafe impl Send for Mapped {}
// SAFETY: as above, shared references only ever read.
unsafe impl Sync for Mapped {}

impl Mapped {
    /// # Errors
    /// When the GPU has no memory the CPU can see.
    pub fn new(
        device: &Arc<Device>,
        size: usize,
        usage: vk::BufferUsageFlags,
        host: Host,
    ) -> Result<Self, VulkanError> {
        device.ensure_alive("making a buffer")?;
        if size == 0 {
            return Err(VulkanError::Misuse("mapping an empty buffer"));
        }
        let raw = &device.device;
        let info = vk::BufferCreateInfo::default()
            .size(size as u64)
            .usage(usage)
            .sharing_mode(vk::SharingMode::EXCLUSIVE);
        // SAFETY: the info is valid for the call.
        let buffer =
            unsafe { raw.create_buffer(&info, None) }.called_on(device, "making a buffer")?;
        // SAFETY: the buffer was just made.
        let requirements = unsafe { raw.get_buffer_memory_requirements(buffer) };
        let visible = vk::MemoryPropertyFlags::HOST_VISIBLE;
        let preferred = match host {
            Host::Reads => visible | vk::MemoryPropertyFlags::HOST_CACHED,
            Host::Writes => visible | vk::MemoryPropertyFlags::DEVICE_LOCAL,
        };
        let (memory, flags) = match device.allocate(requirements, preferred, "a buffer") {
            Ok(memory) => (memory, preferred),
            Err(error) if error.is_device_lost() => {
                // SAFETY: the buffer is not used.
                unsafe { raw.destroy_buffer(buffer, None) };
                return Err(error);
            }
            Err(_) => device
                .allocate(requirements, visible, "a buffer")
                .map(|memory| (memory, visible))
                .inspect_err(|_| {
                    // SAFETY: the buffer is not used.
                    unsafe { raw.destroy_buffer(buffer, None) };
                })?,
        };
        let coherent = device
            .memory_type(requirements.memory_type_bits, flags)
            .is_some_and(|index| {
                device
                    .memory_flags(index)
                    .contains(vk::MemoryPropertyFlags::HOST_COHERENT)
            });
        let mut readable = Self {
            device: Arc::clone(device),
            buffer,
            memory,
            mapped: std::ptr::null_mut(),
            size,
            usage,
            host,
            coherent,
            spares: None,
        };
        // SAFETY: the memory was allocated for this buffer, and is mapped
        // whole for as long as it lives.
        unsafe {
            raw.bind_buffer_memory(buffer, memory, 0)
                .called_on(device, "making a buffer")?;
            readable.mapped = raw
                .map_memory(memory, 0, vk::WHOLE_SIZE, vk::MemoryMapFlags::empty())
                .called_on(device, "mapping a buffer")?
                .cast();
        }
        Ok(readable)
    }

    /// What the GPU wrote, once it is done writing.
    ///
    /// # Safety
    /// No GPU command may still be writing to `self.buffer` while the returned
    /// slice is read.
    pub unsafe fn bytes(&self) -> &[u8] {
        if !self.coherent {
            let range = vk::MappedMemoryRange::default()
                .memory(self.memory)
                .size(vk::WHOLE_SIZE);
            // SAFETY: the memory is mapped whole and the GPU is done with
            // it; invalidating makes its writes visible.
            let _ = unsafe {
                self.device
                    .device
                    .invalidate_mapped_memory_ranges(std::slice::from_ref(&range))
            };
        }
        // SAFETY: the memory is mapped whole for as long as it lives.
        unsafe { std::slice::from_raw_parts(self.mapped, self.size) }
    }

    /// Room to write what the GPU is to read, while it is not reading.
    ///
    /// # Safety
    /// No GPU command may still be reading or writing `self.buffer` while the
    /// returned slice is mutated.
    pub unsafe fn bytes_mut(&mut self) -> &mut [u8] {
        // SAFETY: the memory is mapped whole, and borrowed mutably here.
        unsafe { std::slice::from_raw_parts_mut(self.mapped, self.size) }
    }

    /// Makes the bytes `written` visible to the GPU, where the memory is
    /// not coherent. Drivers clean the CPU's caches over all they are
    /// handed, coherent memory too, line by line.
    pub fn flush(&self, written: Range<usize>) {
        if self.coherent {
            return;
        }
        let Some((offset, size)) = atoms(written, self.size) else {
            return;
        };
        let range = vk::MappedMemoryRange::default()
            .memory(self.memory)
            .offset(offset)
            .size(size);
        // SAFETY: the memory is mapped whole, and the range lies in it.
        let _ = unsafe {
            self.device
                .device
                .flush_mapped_memory_ranges(std::slice::from_ref(&range))
        };
    }

    pub(crate) fn fits(&self, size: usize, usage: vk::BufferUsageFlags, host: Host) -> bool {
        (self.usage, self.host) == (usage, host) && (size..=size * 2).contains(&self.size)
    }
}

pub(super) fn atoms(bytes: Range<usize>, size: usize) -> Option<(u64, u64)> {
    let start = bytes.start.min(size);
    let end = bytes.end.min(size);
    if start >= end {
        return None;
    }
    let aligned_start = start / ATOM * ATOM;
    let length = match end.checked_next_multiple_of(ATOM) {
        Some(aligned_end) if aligned_end < size => (aligned_end - aligned_start) as u64,
        _ => vk::WHOLE_SIZE,
    };
    Some((aligned_start as u64, length))
}

impl Drop for Mapped {
    fn drop(&mut self) {
        if let Some(spares) = self.spares.take() {
            spares.keep(Self {
                device: Arc::clone(&self.device),
                buffer: std::mem::take(&mut self.buffer),
                memory: std::mem::take(&mut self.memory),
                mapped: std::mem::replace(&mut self.mapped, std::ptr::null_mut()),
                size: self.size,
                usage: self.usage,
                host: self.host,
                coherent: self.coherent,
                spares: None,
            });
            return;
        }
        let device = &self.device.device;
        // SAFETY: the GPU is done with it; unmapped only if it was mapped.
        unsafe {
            if !self.mapped.is_null() {
                device.unmap_memory(self.memory);
            }
            device.destroy_buffer(self.buffer, None);
            device.free_memory(self.memory, None);
        }
    }
}
