use std::time::Duration;

use pipewire::spa::{pod::Pod, sys as spa_sys};
use wayland_client::protocol::wl_shm;

use super::{Inner, session::Call};
use crate::{
    gpu,
    params::{self, Modifiers},
};

pub(super) const MOD_INVALID: u64 = 0x00ff_ffff_ffff_ffff;

/// Every format taken is four bytes a pixel in one plane. The alpha byte is
/// never meaningful in a copy of the screen, so formats with one are passed
/// on as the same layout without it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Layout {
    pub(super) shm: wl_shm::Format,
    pub(super) fourcc: u32,
    pub(super) video: u32,
}

const LAYOUTS: [Layout; 4] = [
    Layout {
        shm: wl_shm::Format::Xrgb8888,
        fourcc: u32::from_le_bytes(*b"XR24"),
        video: spa_sys::SPA_VIDEO_FORMAT_BGRx,
    },
    Layout {
        shm: wl_shm::Format::Xbgr8888,
        fourcc: u32::from_le_bytes(*b"XB24"),
        video: spa_sys::SPA_VIDEO_FORMAT_RGBx,
    },
    Layout {
        shm: wl_shm::Format::Argb8888,
        fourcc: u32::from_le_bytes(*b"AR24"),
        video: spa_sys::SPA_VIDEO_FORMAT_BGRx,
    },
    Layout {
        shm: wl_shm::Format::Abgr8888,
        fourcc: u32::from_le_bytes(*b"AB24"),
        video: spa_sys::SPA_VIDEO_FORMAT_RGBx,
    },
];

#[derive(Default)]
pub(super) struct Constraints {
    pub(super) size: (i32, i32),
    pub(super) shm: Vec<wl_shm::Format>,
    pub(super) device: Option<u64>,
    pub(super) dmabuf: Vec<(u32, Vec<u64>)>,
}

#[derive(Clone, Copy)]
pub(super) enum Memory {
    Shared,
    Gpu { modifier: u64 },
}

impl Inner {
    pub(super) fn apply_constraints(&mut self) {
        let offered = std::mem::take(&mut self.offered);
        let shm_layout = LAYOUTS
            .iter()
            .find(|layout| offered.shm.contains(&layout.shm))
            .copied();
        let gpu = offered
            .device
            .filter(|_| self.wayland.globals.dmabuf.is_some())
            .and_then(gpu::gpu);
        let (gpu_layout, modifiers) = gpu
            .as_ref()
            .and_then(|_| {
                LAYOUTS.iter().find_map(|layout| {
                    offered
                        .dmabuf
                        .iter()
                        .find(|(fourcc, modifiers)| {
                            *fourcc == layout.fourcc && !modifiers.is_empty()
                        })
                        .map(|(_, modifiers)| (Some(*layout), modifiers.clone()))
                })
            })
            .unwrap_or((None, Vec::new()));
        let (width, height) = offered.size;
        if (shm_layout.is_none() && gpu_layout.is_none()) || width <= 0 || height <= 0 {
            tracing::warn!("the compositor offers no frame to put in a stream");
            self.end();
            return;
        }
        if self.stream.is_some()
            && shm_layout == self.shm_layout
            && gpu_layout == self.gpu_layout
            && modifiers == self.modifiers
            && offered.size == self.size
        {
            return;
        }
        // A frame in flight was made for the old constraints and can only
        // fail.
        self.drop_frame();
        self.size = offered.size;
        self.shm_layout = shm_layout;
        self.gpu_layout = gpu_layout;
        self.modifiers = modifiers;
        self.gpu = gpu;
        self.announce(None);
        self.capture();
    }

    pub(super) fn device(&self) -> Option<u64> {
        self.gpu.as_ref().map(|gpu| gpu.device)
    }

    pub(super) fn announce(&mut self, modifier: Option<u64>) {
        if self.stream.is_none() {
            self.connect();
            return;
        }
        if !self.capabilities_known {
            return;
        }
        let size = (self.size.0.unsigned_abs(), self.size.1.unsigned_abs());
        let device = self.device().filter(|_| self.negotiates_devices);
        let mut formats = Vec::new();
        if let Some(layout) = self.gpu_layout.filter(|_| !self.gpu_failed) {
            if let Some(modifier) = modifier {
                formats.push(params::format(layout.video, size, &[modifier], device));
            }
            formats.push(params::format(layout.video, size, &self.modifiers, device));
        }
        if let Some(layout) = self.shm_layout {
            formats.push(params::format(layout.video, size, &[], None));
        }
        self.update_params(&formats);
    }

    fn update_params(&mut self, params: &[Vec<u8>]) {
        self.calls.push(Call::UpdateParams(params.to_vec()));
    }

    pub(super) fn peer_capability(&mut self, capability: Option<&Pod>) {
        match update_peer_capability(
            &mut self.capabilities_known,
            &mut self.negotiates_devices,
            capability.is_some_and(params::negotiates_devices),
        ) {
            CapabilityAction::None => {}
            CapabilityAction::Announce => self.announce(None),
            CapabilityAction::AnnounceAndActivate => {
                self.announce(None);
                self.calls.push(Call::Activate);
            }
        }
    }

    pub(super) fn format_chosen(&mut self, format: &Pod) {
        let (modifier, frame_interval) = match parse_chosen_format(self.capabilities_known, format)
        {
            ChosenFormat::Ignore => return,
            ChosenFormat::ChooseModifier(modifiers) => {
                let picked = self.pick_modifier(&modifiers);
                if picked.is_none() {
                    tracing::warn!(
                        "cannot allocate a {}x{} GPU buffer the app can take; using shared memory",
                        self.size.0,
                        self.size.1
                    );
                    self.gpu_failed = true;
                }
                self.announce(picked);
                return;
            }
            ChosenFormat::Settled {
                modifier,
                frame_interval,
            } => (modifier, frame_interval),
        };

        let mut params = Vec::new();
        if let Some(modifier) = modifier {
            let (Some(gpu), Some(layout)) = (&self.gpu, self.gpu_layout) else {
                return;
            };
            self.memory = Memory::Gpu { modifier };
            let planes = if modifier == MOD_INVALID {
                1
            } else {
                gbm::Format::try_from(layout.fourcc)
                    .ok()
                    .and_then(|fourcc| {
                        gpu.gbm
                            .format_modifier_plane_count(fourcc, gbm::Modifier::from(modifier))
                    })
                    .unwrap_or(1)
            };
            let blocks = i32::try_from(planes.max(1)).unwrap_or(1);
            if gpu.timelines {
                params.push(params::meta(
                    spa_sys::SPA_META_SyncTimeline,
                    params::meta_size(size_of::<spa_sys::spa_meta_sync_timeline>()),
                ));
                params.push(params::gpu_buffers(blocks, true));
            }
            params.push(params::gpu_buffers(blocks, false));
        } else {
            self.memory = Memory::Shared;
            let Some((stride, size)) = checked_shm_layout(self.size.0, self.size.1) else {
                tracing::warn!(
                    "shared stream dimensions overflow: {}x{}",
                    self.size.0,
                    self.size.1
                );
                self.end();
                return;
            };
            params.push(params::shared_buffers(stride, size));
        }
        let region = size_of::<spa_sys::spa_meta_region>();
        params.push(params::meta(
            spa_sys::SPA_META_VideoDamage,
            params::meta_size_range(
                region * params::DAMAGE_REGIONS,
                region,
                region * params::DAMAGE_REGIONS,
            ),
        ));
        params.push(params::meta(
            spa_sys::SPA_META_VideoTransform,
            params::meta_size(size_of::<spa_sys::spa_meta_videotransform>()),
        ));
        if self.pointer.is_some() {
            params.push(params::meta(
                spa_sys::SPA_META_Cursor,
                params::meta_size(params::CURSOR_META_SIZE),
            ));
        }
        self.pacer.set_interval(frame_interval);
        self.retry.take();
        self.update_params(&params);
        if self.streaming {
            self.calls.push(Call::Capture);
        }
    }

    pub(super) fn format_cleared(&mut self) {
        self.pacer.clear();
        self.retry.take();
    }

    fn pick_modifier(&self, modifiers: &[u64]) -> Option<u64> {
        let (gpu, layout) = (self.gpu.as_ref()?, self.gpu_layout?);
        let fourcc = gbm::Format::try_from(layout.fourcc).ok()?;
        let (width, height) = (self.size.0.unsigned_abs(), self.size.1.unsigned_abs());
        let explicit: Vec<u64> = modifiers
            .iter()
            .copied()
            .filter(|&modifier| modifier != MOD_INVALID)
            .collect();
        if !explicit.is_empty()
            && let Ok(object) = gpu.gbm.create_buffer_object_with_modifiers2::<()>(
                width,
                height,
                fourcc,
                explicit.into_iter().map(gbm::Modifier::from),
                gbm::BufferObjectFlags::RENDERING,
            )
        {
            return Some(u64::from(object.modifier()));
        }
        (modifiers.contains(&MOD_INVALID)
            && gpu
                .gbm
                .create_buffer_object::<()>(
                    width,
                    height,
                    fourcc,
                    gbm::BufferObjectFlags::RENDERING,
                )
                .is_ok())
        .then_some(MOD_INVALID)
    }
}

#[derive(Debug, PartialEq, Eq)]
enum ChosenFormat {
    Ignore,
    ChooseModifier(Vec<u64>),
    Settled {
        modifier: Option<u64>,
        frame_interval: Option<Duration>,
    },
}

fn parse_chosen_format(capabilities_known: bool, format: &Pod) -> ChosenFormat {
    // Ignore what the minimal format settled on before the real ones were
    // offered.
    if !capabilities_known {
        return ChosenFormat::Ignore;
    }
    let modifier = match params::modifiers(format) {
        Modifiers::Choose(modifiers) => return ChosenFormat::ChooseModifier(modifiers),
        Modifiers::Fixed(modifier) => Some(modifier),
        Modifiers::None => None,
    };
    ChosenFormat::Settled {
        modifier,
        frame_interval: params::frame_interval(format),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CapabilityAction {
    None,
    Announce,
    AnnounceAndActivate,
}

fn update_peer_capability(
    capabilities_known: &mut bool,
    negotiates_devices: &mut bool,
    next_negotiates: bool,
) -> CapabilityAction {
    let was_negotiating = *negotiates_devices;
    *negotiates_devices = next_negotiates;
    if !std::mem::replace(capabilities_known, true) {
        CapabilityAction::AnnounceAndActivate
    } else if *negotiates_devices != was_negotiating {
        CapabilityAction::Announce
    } else {
        CapabilityAction::None
    }
}

pub(super) fn checked_shm_layout(width: i32, height: i32) -> Option<(i32, i32)> {
    if width <= 0 || height <= 0 {
        return None;
    }
    let stride = width.checked_mul(4)?;
    let size = stride.checked_mul(height)?;
    Some((stride, size))
}

#[cfg(test)]
mod tests;
