use std::{
    cell::RefCell,
    fs::File,
    io,
    os::{fd::AsFd, unix::fs::FileExt},
    rc::Rc,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

use meridian_canvas::{ImageId, Transform};
use wayland_client::{
    Proxy,
    protocol::{wl_buffer::WlBuffer, wl_shm},
};

use super::{
    Handed, Held, Image, Released,
    present::{ensure_compositor_slot, present_compositor},
    sink::{DamageRect, LiveFrame, ReleaseGuard, fire_callbacks},
};
use crate::{
    display::{Canvases, Display},
    protocol::{
        meridian_canvas_image_v1::MeridianCanvasImageV1,
        meridian_canvas_manager_v1::MeridianCanvasManagerV1,
    },
};

// Triple-buffered persistent wl_shm slots let the compositor read one buffer
// while a second waits on a pending commit and the producer writes the third.
pub(super) const MAX_SHM_STAGING_SLOTS: usize = 3;
// Cap on accumulated damage rectangles per idle staging slot before collapsing
// to a full-buffer write.
pub(super) const MAX_PENDING_DAMAGE_RECTS: usize = 64;

struct ShmSlot {
    file: File,
    buffer: WlBuffer,
    busy: Arc<AtomicBool>,
    pending_damage: Option<Vec<DamageRect>>,
}

impl Drop for ShmSlot {
    fn drop(&mut self) {
        self.buffer.destroy();
    }
}

pub(super) struct ShmStaging {
    width: u32,
    height: u32,
    stride: u32,
    slots: Vec<ShmSlot>,
}

pub(super) fn copy_damaged_rows(
    dst: &File,
    src: &[u8],
    (width, height, stride): (u32, u32, u32),
    damage: &[DamageRect],
) -> io::Result<usize> {
    let total_len = usize::try_from(u64::from(stride) * u64::from(height))
        .map_err(|_| io::Error::other("pixel buffer length overflow"))?;
    let available = src.len().min(total_len);
    if damage.is_empty() {
        dst.write_all_at(&src[..available], 0)?;
        return Ok(available);
    }
    let stride_usize = usize::try_from(stride).map_err(|_| io::Error::other("stride overflow"))?;
    let mut written = 0_usize;
    for rect in damage {
        let x0 = rect.x.max(0).min(i32::try_from(width).unwrap_or(i32::MAX)) as u32;
        let y0 = rect.y.max(0).min(i32::try_from(height).unwrap_or(i32::MAX)) as u32;
        let x1 = rect
            .x
            .saturating_add(rect.width)
            .max(0)
            .min(i32::try_from(width).unwrap_or(i32::MAX)) as u32;
        let y1 = rect
            .y
            .saturating_add(rect.height)
            .max(0)
            .min(i32::try_from(height).unwrap_or(i32::MAX)) as u32;
        if x1 <= x0 || y1 <= y0 {
            continue;
        }
        let byte_x0 = (x0 as usize).saturating_mul(4).min(stride_usize);
        let byte_x1 = (x1 as usize).saturating_mul(4).min(stride_usize);
        if byte_x1 <= byte_x0 {
            continue;
        }
        for row in y0..y1 {
            let row_offset = (row as usize).saturating_mul(stride_usize);
            let start = row_offset + byte_x0;
            let end = (row_offset + byte_x1).min(available);
            if start < end {
                dst.write_all_at(&src[start..end], start as u64)?;
                written += end - start;
            }
        }
    }
    Ok(written)
}

pub(crate) fn validate_shm_geometry(
    width: u32,
    height: u32,
    stride: u32,
) -> io::Result<(i32, i32, i32, i32)> {
    if width == 0 || height == 0 || stride == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("empty pixel buffer {width}x{height} stride {stride}"),
        ));
    }
    let min_stride = u64::from(width) * 4;
    if u64::from(stride) < min_stride {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("stride {stride} smaller than row bytes {min_stride}"),
        ));
    }
    let too_large = || io::Error::other(format!("{width}x{height} is too large"));
    let length = i32::try_from(u64::from(stride) * u64::from(height)).map_err(|_| too_large())?;
    let w = i32::try_from(width).map_err(|_| too_large())?;
    let h = i32::try_from(height).map_err(|_| too_large())?;
    let row = i32::try_from(stride).map_err(|_| too_large())?;
    Ok((w, h, row, length))
}

fn allocate_shm_slot(
    display: &Display,
    width: u32,
    height: u32,
    stride: u32,
) -> io::Result<ShmSlot> {
    let (w, h, row, length) = validate_shm_geometry(width, height, stride)?;
    let pictures = display.0.pictures.borrow();
    let shm = pictures
        .shm
        .as_ref()
        .ok_or_else(|| io::Error::other("no wl_shm"))?;
    let file = File::from(rustix::fs::memfd_create(
        "frame-sink",
        rustix::fs::MemfdFlags::CLOEXEC,
    )?);
    file.set_len(u64::from(length.unsigned_abs()))?;
    let busy = Arc::new(AtomicBool::new(false));
    let pool = shm.create_pool(file.as_fd(), length, &pictures.handle, ());
    let buffer = pool.create_buffer(
        0,
        w,
        h,
        row,
        wl_shm::Format::Argb8888,
        &pictures.handle,
        Arc::clone(&busy),
    );
    pool.destroy();
    Ok(ShmSlot {
        file,
        buffer,
        busy,
        pending_damage: None,
    })
}

fn accumulate_slot_damage(slot: &mut ShmSlot, damage: &[DamageRect]) {
    if damage.is_empty() {
        slot.pending_damage = None;
        return;
    }
    if let Some(pending) = &mut slot.pending_damage {
        if pending.len().saturating_add(damage.len()) > MAX_PENDING_DAMAGE_RECTS {
            slot.pending_damage = None;
        } else {
            pending.extend_from_slice(damage);
        }
    }
}

fn pick_and_write_shm_slot(
    display: &Display,
    staging: &mut ShmStaging,
    pixels: &[u8],
    damage: &[DamageRect],
) -> io::Result<(usize, bool)> {
    let geom = (staging.width, staging.height, staging.stride);
    let free = staging
        .slots
        .iter()
        .position(|slot| !slot.busy.load(Ordering::Acquire));
    let slot_idx = match free {
        Some(idx) => idx,
        None if staging.slots.len() < MAX_SHM_STAGING_SLOTS => {
            staging
                .slots
                .push(allocate_shm_slot(display, geom.0, geom.1, geom.2)?);
            staging.slots.len() - 1
        }
        None => return Ok((usize::MAX, false)),
    };
    let slot = &mut staging.slots[slot_idx];
    let full_copy = slot.pending_damage.is_none() || damage.is_empty();
    let mut merged = Vec::new();
    let write_damage: &[DamageRect] = if full_copy {
        &[]
    } else if let Some(pending) = &slot.pending_damage
        && !pending.is_empty()
    {
        merged.reserve(pending.len() + damage.len());
        merged.extend_from_slice(pending);
        merged.extend_from_slice(damage);
        &merged
    } else {
        damage
    };
    copy_damaged_rows(&slot.file, pixels, geom, write_damage)?;
    slot.pending_damage = Some(Vec::new());
    slot.busy.store(true, Ordering::Release);
    for (idx, other) in staging.slots.iter_mut().enumerate() {
        if idx != slot_idx {
            accumulate_slot_damage(other, damage);
        }
    }
    Ok((slot_idx, !full_copy))
}

fn try_upload_v20_shm_slot<'a>(
    cell: &Rc<RefCell<LiveFrame>>,
    mut live: std::cell::RefMut<'a, LiveFrame>,
    display: &Display,
    manager: &MeridianCanvasManagerV1,
    buffer: &WlBuffer,
    size: (u32, u32),
    damage: &[DamageRect],
) -> Result<bool, std::cell::RefMut<'a, LiveFrame>> {
    if manager.version() < 20 {
        return Err(live);
    }
    let target = live
        .surface
        .as_ref()
        .and_then(|id| display.canvas_for(id))
        .or_else(|| display.single_canvas())
        .filter(|(_, canvas)| canvas.version() >= 20);
    let Some((surface, canvas)) = target else {
        return Err(live);
    };
    let first_or_resized = live.compositor_slot.is_none()
        || live.size != Some(size)
        || live.transform != Transform::Normal
        || live.compositor.is_some();
    let Ok(slot_id) = ensure_compositor_slot(&mut live, manager) else {
        drop(live);
        return Ok(false);
    };
    let callbacks = live.cancel_all();
    live.active_pushed_slot = None;
    live.active_pushed_shm_slot = None;
    let prev_compositor = live.compositor.take();
    if let Some(prev) = live.presented_shm_image.take() {
        prev.destroy();
    }
    for rect in damage {
        if rect.width > 0 && rect.height > 0 {
            canvas.damage_image(slot_id.0, rect.x, rect.y, rect.width, rect.height);
        }
    }
    canvas.upload_image_slot(slot_id.0, buffer);
    let commit = !crate::surface::has_pending_commit(&surface);
    if commit {
        surface.commit();
    }
    live.size = Some(size);
    live.transform = Transform::Normal;
    if first_or_resized {
        display.0.heard.borrow_mut().changed = true;
    }
    drop(live);
    drop(prev_compositor);
    fire_callbacks(callbacks);
    cell.borrow_mut().prune_retired_slots();
    if commit {
        display.flush();
    }
    if first_or_resized {
        display.tell();
    }
    Ok(true)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ShmUploadOutcome {
    Committed,
    SentOnly,
    NotSent,
}

pub(super) fn upload_or_commit_shm_buffer(
    cell: &Rc<RefCell<LiveFrame>>,
    live: std::cell::RefMut<'_, LiveFrame>,
    display: &Display,
    manager: &MeridianCanvasManagerV1,
    buffer: &WlBuffer,
    size: (u32, u32),
    damage: &[DamageRect],
) -> ShmUploadOutcome {
    let live = match try_upload_v20_shm_slot(cell, live, display, manager, buffer, size, damage) {
        Ok(true) => return ShmUploadOutcome::Committed,
        Ok(false) => return ShmUploadOutcome::NotSent,
        Err(live) => live,
    };
    // Create the compositor image after pixels are written so synchronous
    // wl_shm uploads read the updated frame on every call.
    let (source_id, image_object) = {
        let mut pictures = display.0.pictures.borrow_mut();
        let Ok(id) = pictures.next_handle() else {
            drop(pictures);
            drop(live);
            return ShmUploadOutcome::NotSent;
        };
        let obj = manager.create_image(id.0, buffer, &pictures.handle, size);
        (id, obj)
    };
    let committed = commit_shm_image(
        cell,
        live,
        display,
        manager,
        source_id,
        image_object,
        size,
        damage,
    );
    display.flush();
    if committed {
        ShmUploadOutcome::Committed
    } else {
        ShmUploadOutcome::SentOnly
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "commits staged wl_shm frame across v9 and legacy compositor paths"
)]
pub(super) fn commit_shm_image(
    cell: &Rc<RefCell<LiveFrame>>,
    mut live: std::cell::RefMut<'_, LiveFrame>,
    display: &Display,
    manager: &MeridianCanvasManagerV1,
    source_id: ImageId,
    image_object: MeridianCanvasImageV1,
    size: (u32, u32),
    damage: &[DamageRect],
) -> bool {
    live.active_pushed_slot = None;
    live.active_pushed_shm_slot = None;
    if manager.version() >= 9 {
        let callbacks = live.cancel_legacy();
        if let Some(prev) = live.presented_shm_image.replace(image_object) {
            prev.destroy();
        }
        let dummy_release = Rc::new(RefCell::new(None));
        let mut no_release = ReleaseGuard::new(None);
        let ok = present_compositor(
            cell,
            live,
            manager,
            source_id,
            size,
            Transform::Normal,
            &dummy_release,
            damage,
            None,
            &mut no_release,
        )
        .is_ok();
        fire_callbacks(callbacks);
        cell.borrow_mut().prune_retired_slots();
        return ok;
    }
    let callbacks = live.cancel_all();
    if let Some(prev) = live.presented_shm_image.take() {
        prev.destroy();
    }
    let next_image = Image(Rc::new(Held {
        id: source_id,
        size,
        object: Handed::Compositor(image_object),
        display: Rc::downgrade(&display.0),
    }));
    if let Some((_, object)) = live.compositor_slot.take() {
        object.destroy();
    }
    live.size = Some(size);
    live.transform = Transform::Normal;
    live.compositor = Some(next_image);
    display.0.heard.borrow_mut().changed = true;
    drop(live);
    fire_callbacks(callbacks);
    cell.borrow_mut().prune_retired_slots();
    display.flush();
    display.tell();
    true
}

fn allocate_oneshot_shm_buffer(
    display: &Display,
    (width, height, stride): (u32, u32, u32),
    pixels: &[u8],
) -> io::Result<WlBuffer> {
    let (w, h, row, length) = validate_shm_geometry(width, height, stride)?;
    let min_bytes = (u64::from(height - 1) * u64::from(stride) + u64::from(width) * 4) as usize;
    if pixels.len() < min_bytes {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "pixel buffer too short: {} bytes for {width}x{height} stride {stride}",
                pixels.len()
            ),
        ));
    }
    let pictures = display.0.pictures.borrow();
    let shm = pictures
        .shm
        .as_ref()
        .ok_or_else(|| io::Error::other("no wl_shm"))?;
    let file = File::from(rustix::fs::memfd_create(
        "frame-sink-overflow",
        rustix::fs::MemfdFlags::CLOEXEC,
    )?);
    file.set_len(u64::from(length.unsigned_abs()))?;
    copy_damaged_rows(&file, pixels, (width, height, stride), &[])?;
    // Destroy the transient wl_buffer on wl_buffer.release so v20 deferred
    // uploads keep the buffer alive until the compositor finishes reading it.
    let released: Released = Arc::new(Mutex::new(None));
    let pool = shm.create_pool(file.as_fd(), length, &pictures.handle, ());
    let buffer = pool.create_buffer(
        0,
        w,
        h,
        row,
        wl_shm::Format::Argb8888,
        &pictures.handle,
        released,
    );
    pool.destroy();
    Ok(buffer)
}

fn upload_overflow_shm_pixels(
    cell: &Rc<RefCell<LiveFrame>>,
    mut live: std::cell::RefMut<'_, LiveFrame>,
    display: &Display,
    manager: &MeridianCanvasManagerV1,
    geom: (u32, u32, u32),
    pixels: &[u8],
    damage: &[DamageRect],
) -> bool {
    let Ok(buffer) = allocate_oneshot_shm_buffer(display, geom, pixels) else {
        return false;
    };
    let (width, height, _) = geom;
    if let Some(staging) = live.shm_staging.as_mut() {
        for slot in &mut staging.slots {
            accumulate_slot_damage(slot, damage);
        }
    }
    let effective_damage = if live.compositor_slot.is_some() && live.size == Some((width, height)) {
        damage
    } else {
        &[]
    };
    match upload_or_commit_shm_buffer(
        cell,
        live,
        display,
        manager,
        &buffer,
        (width, height),
        effective_damage,
    ) {
        ShmUploadOutcome::Committed => true,
        ShmUploadOutcome::SentOnly => false,
        ShmUploadOutcome::NotSent => {
            buffer.destroy();
            display.flush();
            false
        }
    }
}

pub(super) fn update_compositor_pixels_damaged(
    cell: &Rc<RefCell<LiveFrame>>,
    mut live: std::cell::RefMut<'_, LiveFrame>,
    width: u32,
    height: u32,
    stride: u32,
    pixels: &[u8],
    damage: &[DamageRect],
) -> bool {
    if validate_shm_geometry(width, height, stride).is_err() {
        return false;
    }
    let Some(display) = live.display.clone() else {
        return false;
    };
    #[cfg_attr(
        not(feature = "own-drawing"),
        expect(
            irrefutable_let_patterns,
            reason = "only Compositor variant exists without own-drawing"
        )
    )]
    let Canvases::Compositor(manager) = display.0.globals.canvases.clone() else {
        return false;
    };
    let reuse = live
        .shm_staging
        .as_ref()
        .is_some_and(|s| s.width == width && s.height == height && s.stride == stride);
    if !reuse {
        live.shm_staging = Some(ShmStaging {
            width,
            height,
            stride,
            slots: Vec::new(),
        });
    }
    let Ok((slot_idx, partial)) = pick_and_write_shm_slot(
        &display,
        live.shm_staging.as_mut().expect("staging"),
        pixels,
        damage,
    ) else {
        return false;
    };
    let effective_damage = if partial { damage } else { &[] };
    // Every persistent slot is still in flight; upload through a transient
    // wl_buffer into the existing image slot instead of tearing the slot down.
    if slot_idx == usize::MAX {
        return upload_overflow_shm_pixels(
            cell,
            live,
            &display,
            &manager,
            (width, height, stride),
            pixels,
            damage,
        );
    }
    let (slot_buffer, slot_busy) = {
        let slot = &live.shm_staging.as_ref().expect("staging").slots[slot_idx];
        (slot.buffer.clone(), Arc::clone(&slot.busy))
    };
    match upload_or_commit_shm_buffer(
        cell,
        live,
        &display,
        &manager,
        &slot_buffer,
        (width, height),
        effective_damage,
    ) {
        ShmUploadOutcome::Committed => true,
        ShmUploadOutcome::SentOnly => false,
        ShmUploadOutcome::NotSent => {
            slot_busy.store(false, Ordering::Release);
            false
        }
    }
}
