//! Memory of the GPU's own for its images, in blocks images are bound into
//! at offsets. Memory the kernel hands out it clears first, which on a
//! tablet takes a millisecond for each two megabytes and holds back what the
//! GPU is handed meanwhile, even from another thread: an image bound into a
//! block already made costs microseconds. A block nothing is bound into any
//! more is kept a while for the images after it, as a picture drawn each
//! time a view opens comes again when it next opens, and freed after.

#![expect(unsafe_code, reason = "Vulkan is called through raw function pointers")]

use std::{
    collections::VecDeque,
    sync::{Arc, Mutex, PoisonError},
    time::Instant,
};

use ash::vk;

use crate::{
    Device, VulkanError,
    image::{MAX_RELEASED, SPARE_FOR, freed_now},
};

/// The least a block is made, for small images to share one, and the
/// granularity large non-dedicated blocks round up to so nearby texture sizes
/// reuse warm blocks without allocating giant upfront pools (a 64 MB block took
/// 27 ms to clear on the tablet).
const SMALLEST_BLOCK: u64 = 4 << 20;
// Keep at most 1/128 of device-local memory in reserved spare blocks so
// low-VRAM GPUs stay lean.
const MAX_RESERVE_SHARE: u64 = 128;
// Holds the compositor's 20 MiB warm shared reserve plus two full-window
// maximize snapshot / stretched-run blocks (~20 MiB each) across reshape
// cycles while capping transient emptied VRAM before the 30 s idle TTL.
const MAX_SPARE_HEAP_BYTES: u64 = 64 << 20;

pub(crate) struct Heap {
    device: Arc<Device>,
    blocks: Mutex<Blocks>,
}

#[derive(Default)]
struct Blocks {
    blocks: Vec<Block>,
    pending_free: VecDeque<vk::DeviceMemory>,
    made: u64,
    reserve: Option<(u32, u64)>,
}

impl Blocks {
    fn shared_free_bytes(&self, kind: u32) -> u64 {
        self.blocks
            .iter()
            .filter(|block| !block.dedicated && block.shared && block.kind == kind)
            .map(|block| block.free.total())
            .fold(0u64, u64::saturating_add)
    }
}

struct Block {
    id: u64,
    memory: vk::DeviceMemory,
    size: u64,
    kind: u32,
    dedicated: bool,
    shared: bool,
    free: Ranges,
    emptied: Option<Instant>,
}

pub(crate) struct Bound {
    heap: Arc<Heap>,
    block: u64,
    pub(crate) memory: vk::DeviceMemory,
    pub(crate) offset: u64,
    pub(crate) size: u64,
}

impl Heap {
    pub(crate) fn new(device: &Arc<Device>) -> Self {
        Self {
            device: Arc::clone(device),
            blocks: Mutex::default(),
        }
    }

    /// Room for an image that has `requirements`, in memory of its own when
    /// it is `dedicated`.
    ///
    /// # Errors
    /// When the GPU has no such memory, or no more of it.
    pub(crate) fn bind(
        self: &Arc<Self>,
        requirements: vk::MemoryRequirements,
        dedicated: Option<vk::Image>,
    ) -> Result<Bound, VulkanError> {
        self.device.ensure_alive("allocating image memory")?;
        let flags = vk::MemoryPropertyFlags::DEVICE_LOCAL;
        let kind = self
            .device
            .memory_type(requirements.memory_type_bits, flags)
            .ok_or(VulkanError::NoMemory("an image"))?;
        let mut blocks = self.blocks.lock().unwrap_or_else(PoisonError::into_inner);
        let (size, align) = (requirements.size, requirements.alignment.max(1));
        let shared = size < SMALLEST_BLOCK;
        let found = dedicated.is_none().then(|| {
            blocks
                .blocks
                .iter_mut()
                .filter(|block| block.kind == kind && !block.dedicated && block.shared == shared)
                .filter_map(|block| {
                    let (offset, room) = block.free.fit(size, align)?;
                    if !shared && block.size > size.saturating_mul(2) {
                        return None;
                    }
                    Some(((offset, room), block))
                })
                .min_by_key(|((_, room), block)| {
                    if shared {
                        // Pack shared blocks oldest-live-first so burst blocks drain
                        // empty instead of getting pinned by long-lived textures.
                        (block.emptied.is_some(), block.id, *room)
                    } else {
                        (block.emptied.is_some(), *room, block.id)
                    }
                })
        });
        if let Some(Some(((offset, _), block))) = found {
            block.free.take(offset, size);
            block.emptied = None;
            return Ok(self.bound(block, offset, size));
        }
        let made = match dedicated {
            Some(_) => size,
            None if shared => SMALLEST_BLOCK,
            None => size
                .checked_next_multiple_of(SMALLEST_BLOCK)
                .unwrap_or(size),
        };
        let memory =
            self.allocate_block_memory(made, kind, dedicated, "allocating image memory")?;
        blocks.made += 1;
        let mut block = Block {
            id: blocks.made,
            memory,
            size: made,
            kind,
            dedicated: dedicated.is_some(),
            shared: dedicated.is_none() && shared,
            free: Ranges::new(made),
            emptied: None,
        };
        block.free.take(0, size);
        let bound = self.bound(&block, 0, size);
        blocks.blocks.push(block);
        Ok(bound)
    }

    pub(crate) fn warm_shared_block(
        &self,
        memory_type_bits: u32,
        target_bytes: u64,
    ) -> Result<bool, VulkanError> {
        self.device.ensure_alive("warming image memory")?;
        let kind = self
            .device
            .memory_type(memory_type_bits, vk::MemoryPropertyFlags::DEVICE_LOCAL)
            .ok_or(VulkanError::NoMemory("an image"))?;
        let cap = self.device.device_local_bytes() / MAX_RESERVE_SHARE;
        let effective = target_bytes.min(cap);
        let mut blocks = self.blocks.lock().unwrap_or_else(PoisonError::into_inner);
        if effective < SMALLEST_BLOCK {
            blocks.reserve = None;
            return Ok(false);
        }
        blocks.reserve = Some((kind, effective));
        if blocks.shared_free_bytes(kind) >= effective {
            return Ok(false);
        }
        let memory =
            self.allocate_block_memory(SMALLEST_BLOCK, kind, None, "warming image memory")?;
        blocks.made += 1;
        let id = blocks.made;
        blocks.blocks.push(Block {
            id,
            memory,
            size: SMALLEST_BLOCK,
            kind,
            dedicated: false,
            shared: true,
            free: Ranges::new(SMALLEST_BLOCK),
            emptied: Some(Instant::now()),
        });
        Ok(true)
    }

    fn allocate_block_memory(
        &self,
        size: u64,
        kind: u32,
        dedicated: Option<vk::Image>,
        what: &'static str,
    ) -> Result<vk::DeviceMemory, VulkanError> {
        let mut info = vk::MemoryAllocateInfo::default()
            .allocation_size(size)
            .memory_type_index(kind);
        let mut own =
            dedicated.map(|image| vk::MemoryDedicatedAllocateInfo::default().image(image));
        if let Some(own) = &mut own {
            info = info.push_next(own);
        }
        // SAFETY: the info and any chained dedicated-allocation info live through the call.
        unsafe { self.device.device.allocate_memory(&info, None) }.map_err(|error| {
            if error == vk::Result::ERROR_DEVICE_LOST {
                self.device.mark_lost();
                VulkanError::Call(what, error)
            } else {
                VulkanError::NoMemory("an image")
            }
        })
    }

    fn bound(self: &Arc<Self>, block: &Block, offset: u64, size: u64) -> Bound {
        Bound {
            heap: Arc::clone(self),
            block: block.id,
            memory: block.memory,
            offset,
            size,
        }
    }

    pub(crate) fn unused(&self) -> u64 {
        let blocks = self.blocks.lock().unwrap_or_else(PoisonError::into_inner);
        blocks.blocks.iter().map(|block| block.free.total()).sum()
    }

    pub(crate) fn until(&self) -> Option<Instant> {
        let blocks = self.blocks.lock().unwrap_or_else(PoisonError::into_inner);
        let reserve = blocks
            .reserve
            .map(|(kind, bytes)| (kind, bytes, blocks.shared_free_bytes(kind)));
        blocks
            .blocks
            .iter()
            .filter_map(|block| {
                let emptied = block.emptied?;
                if let Some((kind, bytes, free)) = reserve
                    && !block.dedicated
                    && block.shared
                    && block.kind == kind
                    && free.saturating_sub(block.size) < bytes
                {
                    return None;
                }
                Some(emptied)
            })
            .min()
            .map(|emptied| emptied + SPARE_FOR)
    }

    pub(crate) fn has_pending_free(&self) -> bool {
        !self
            .blocks
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .pending_free
            .is_empty()
    }

    pub(crate) fn drain_pending(&self) {
        let to_free: Vec<vk::DeviceMemory> = self
            .blocks
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .pending_free
            .drain(..)
            .collect();
        self.free_memories(to_free);
    }

    pub(crate) fn drain_excess_pending(&self) {
        let to_free: Vec<vk::DeviceMemory> = {
            let mut blocks = self.blocks.lock().unwrap_or_else(PoisonError::into_inner);
            let excess = blocks.pending_free.len().saturating_sub(MAX_RELEASED);
            blocks.pending_free.drain(..excess).collect()
        };
        self.free_memories(to_free);
    }

    pub(crate) fn free_one(&self, now: Instant) -> bool {
        let to_free: Vec<vk::DeviceMemory> = {
            let mut blocks = self.blocks.lock().unwrap_or_else(PoisonError::into_inner);
            if blocks.pending_free.is_empty() {
                let reserve = blocks
                    .reserve
                    .map(|(kind, bytes)| (kind, bytes, blocks.shared_free_bytes(kind)));
                let oldest = blocks
                    .blocks
                    .iter()
                    .enumerate()
                    .filter_map(|(at, block)| {
                        let emptied = block.emptied?;
                        let mut candidate_reserve = reserve;
                        (now.saturating_duration_since(emptied) >= SPARE_FOR
                            && can_drop_block(block, &mut candidate_reserve))
                        .then_some((at, emptied))
                    })
                    .min_by_key(|&(_, emptied)| emptied);
                oldest
                    .map(|(at, _)| vec![blocks.blocks.remove(at).memory])
                    .unwrap_or_default()
            } else {
                let count = freed_now(blocks.pending_free.len());
                blocks.pending_free.drain(..count).collect()
            }
        };
        let freed = !to_free.is_empty();
        self.free_memories(to_free);
        freed
    }

    pub(crate) fn let_go(&self, now: Instant) {
        let to_free = {
            let mut blocks = self.blocks.lock().unwrap_or_else(PoisonError::into_inner);
            let mut to_free: Vec<vk::DeviceMemory> = blocks.pending_free.drain(..).collect();
            let mut reserve = blocks
                .reserve
                .map(|(kind, bytes)| (kind, bytes, blocks.shared_free_bytes(kind)));
            let mut expired: Vec<(usize, Instant)> = blocks
                .blocks
                .iter()
                .enumerate()
                .filter_map(|(at, block)| {
                    let emptied = block.emptied?;
                    (now.saturating_duration_since(emptied) >= SPARE_FOR).then_some((at, emptied))
                })
                .collect();
            if !expired.is_empty() {
                expired.sort_by_key(|&(_, emptied)| emptied);
                let mut drop_flags = vec![false; blocks.blocks.len()];
                for (at, _) in expired {
                    if can_drop_block(&blocks.blocks[at], &mut reserve) {
                        drop_flags[at] = true;
                    }
                }
                take_flagged_blocks(&mut blocks.blocks, &drop_flags, &mut to_free);
            }
            to_free
        };
        self.free_memories(to_free);
    }

    fn trim_empty(blocks: &mut Blocks) {
        let mut reserve = blocks
            .reserve
            .map(|(kind, bytes)| (kind, bytes, blocks.shared_free_bytes(kind)));
        let cap = reserve.map_or(MAX_SPARE_HEAP_BYTES, |(_, bytes, _)| {
            MAX_SPARE_HEAP_BYTES.max(bytes)
        });
        let mut empty_bytes: u64 = blocks
            .blocks
            .iter()
            .filter(|block| block.emptied.is_some())
            .map(|block| block.size)
            .fold(0, u64::saturating_add);
        if empty_bytes <= cap {
            return;
        }
        let mut emptied: Vec<(usize, bool, Instant)> = blocks
            .blocks
            .iter()
            .enumerate()
            .filter_map(|(at, block)| Some((at, block.shared, block.emptied?)))
            .collect();
        // Free non-shared oversized blocks before warm shared blocks, oldest first.
        emptied.sort_by_key(|&(_, shared, when)| (shared, when));
        let mut drop_flags = vec![false; blocks.blocks.len()];
        for (at, _, _) in emptied {
            if empty_bytes <= cap {
                break;
            }
            if can_drop_block(&blocks.blocks[at], &mut reserve) {
                empty_bytes = empty_bytes.saturating_sub(blocks.blocks[at].size);
                drop_flags[at] = true;
            }
        }
        let mut queued = Vec::new();
        take_flagged_blocks(&mut blocks.blocks, &drop_flags, &mut queued);
        blocks.pending_free.extend(queued);
    }

    fn free_memories(&self, memories: Vec<vk::DeviceMemory>) {
        let device = &self.device.device;
        for memory in memories {
            // SAFETY: nothing is bound into it any more.
            unsafe { device.free_memory(memory, None) };
        }
    }

    pub(crate) fn let_go_of_empty(&self) {
        let to_free = {
            let mut blocks = self.blocks.lock().unwrap_or_else(PoisonError::into_inner);
            let mut to_free: Vec<vk::DeviceMemory> = blocks.pending_free.drain(..).collect();
            blocks.blocks.retain(|block| {
                let empty = block.free.whole(block.size);
                if empty {
                    to_free.push(block.memory);
                }
                !empty
            });
            to_free
        };
        self.free_memories(to_free);
    }

    fn give_back(&self, bound: &Bound) {
        let mut blocks = self.blocks.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(at) = blocks
            .blocks
            .iter()
            .position(|block| block.id == bound.block)
        else {
            return;
        };
        let block = &mut blocks.blocks[at];
        block.free.give(bound.offset, bound.size);
        if !block.free.whole(block.size) {
            return;
        }
        // Defer `vkFreeMemory` past submit so dropping a texture inside
        // pre-frame cleanup never stalls the next draw on `msm-vm-bind`.
        if block.dedicated {
            let block = blocks.blocks.remove(at);
            blocks.pending_free.push_back(block.memory);
        } else {
            block.emptied = Some(Instant::now());
            Self::trim_empty(&mut blocks);
        }
    }
}

fn take_flagged_blocks(
    blocks: &mut Vec<Block>,
    drop_flags: &[bool],
    out: &mut Vec<vk::DeviceMemory>,
) {
    let mut index = 0;
    blocks.retain(|block| {
        let drop_it = drop_flags[index];
        index += 1;
        if drop_it {
            out.push(block.memory);
        }
        !drop_it
    });
}

fn can_drop_block(block: &Block, reserve: &mut Option<(u32, u64, u64)>) -> bool {
    if let Some((kind, bytes, free)) = reserve
        && !block.dedicated
        && block.shared
        && block.kind == *kind
    {
        if free.saturating_sub(block.size) < *bytes {
            return false;
        }
        *free = free.saturating_sub(block.size);
    }
    true
}

impl Drop for Heap {
    fn drop(&mut self) {
        let blocks = self
            .blocks
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner);
        for memory in blocks.pending_free.drain(..) {
            // SAFETY: nothing is bound into it any more.
            unsafe { self.device.device.free_memory(memory, None) };
        }
        for block in &blocks.blocks {
            // SAFETY: every image bound into it went before the heap did,
            // each holding the heap.
            unsafe { self.device.device.free_memory(block.memory, None) };
        }
    }
}

impl Drop for Bound {
    fn drop(&mut self) {
        self.heap.give_back(self);
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Ranges(Vec<(u64, u64)>);

impl Ranges {
    fn new(size: u64) -> Self {
        Self(vec![(0, size)])
    }

    /// Where `size` bytes aligned to `align` go in the free range that
    /// leaves the least room over, and how large that range is.
    fn fit(&self, size: u64, align: u64) -> Option<(u64, u64)> {
        self.0
            .iter()
            .filter_map(|&(start, end)| {
                let at = start.next_multiple_of(align);
                (at.checked_add(size)? <= end).then_some((at, end - start))
            })
            .min_by_key(|&(_, room)| room)
    }

    fn take(&mut self, at: u64, size: u64) {
        let Some(index) = self
            .0
            .iter()
            .position(|&(start, end)| start <= at && at + size <= end)
        else {
            return;
        };
        let (start, end) = self.0.remove(index);
        let rest = [(start, at), (at + size, end)];
        for (offset, piece) in rest.into_iter().filter(|(s, e)| s < e).enumerate() {
            self.0.insert(index + offset, piece);
        }
    }

    fn give(&mut self, at: u64, size: u64) {
        let index = self.0.partition_point(|&(start, _)| start < at);
        self.0.insert(index, (at, at + size));
        if index + 1 < self.0.len() && self.0[index].1 == self.0[index + 1].0 {
            self.0[index].1 = self.0.remove(index + 1).1;
        }
        if index > 0 && self.0[index - 1].1 == self.0[index].0 {
            self.0[index - 1].1 = self.0.remove(index).1;
        }
    }

    fn whole(&self, size: u64) -> bool {
        self.0 == [(0, size)]
    }

    fn total(&self) -> u64 {
        self.0.iter().map(|(start, end)| end - start).sum()
    }
}

#[cfg(test)]
mod tests;
