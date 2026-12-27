use ash::vk;

use crate::{Image, color_range, image::ImageState};

use super::{
    recording::Recording,
    texture::{Storage, Texture},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Use {
    Sampled,
    Target,
    TargetDiscard,
    CopySource,
    CopyTarget,
}

impl Use {
    fn state(self) -> ImageState {
        match self {
            Self::Sampled => ImageState::Sampled,
            Self::Target | Self::TargetDiscard => ImageState::Target,
            Self::CopySource => ImageState::CopySource,
            Self::CopyTarget => ImageState::CopyTarget,
        }
    }

    fn layout(self) -> (vk::ImageLayout, vk::PipelineStageFlags2, vk::AccessFlags2) {
        match self {
            Self::Sampled => (
                vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
                vk::PipelineStageFlags2::FRAGMENT_SHADER,
                vk::AccessFlags2::SHADER_SAMPLED_READ,
            ),
            Self::Target => (
                vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL,
                vk::PipelineStageFlags2::COLOR_ATTACHMENT_OUTPUT,
                vk::AccessFlags2::COLOR_ATTACHMENT_READ | vk::AccessFlags2::COLOR_ATTACHMENT_WRITE,
            ),
            Self::TargetDiscard => (
                vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL,
                vk::PipelineStageFlags2::COLOR_ATTACHMENT_OUTPUT,
                vk::AccessFlags2::COLOR_ATTACHMENT_WRITE,
            ),
            Self::CopySource => (
                vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                vk::PipelineStageFlags2::ALL_TRANSFER,
                vk::AccessFlags2::TRANSFER_READ,
            ),
            Self::CopyTarget => (
                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                vk::PipelineStageFlags2::ALL_TRANSFER,
                vk::AccessFlags2::TRANSFER_WRITE,
            ),
        }
    }

    pub(super) fn writes(self) -> bool {
        matches!(self, Self::Target | Self::TargetDiscard | Self::CopyTarget)
    }
}

fn own_barrier(
    image: &Image,
    old: ImageState,
    wanted: Use,
) -> Option<vk::ImageMemoryBarrier2<'static>> {
    if old == wanted.state() && !wanted.writes() {
        return None;
    }
    let (new_layout, dst_stage, dst_access) = wanted.layout();
    let (src_stage, src_access) = old.source_sync();
    let old_layout = if matches!(wanted, Use::TargetDiscard) {
        vk::ImageLayout::UNDEFINED
    } else {
        old.layout()
    };
    Some(
        vk::ImageMemoryBarrier2::default()
            .src_stage_mask(src_stage)
            .src_access_mask(src_access)
            .dst_stage_mask(dst_stage)
            .dst_access_mask(dst_access)
            .old_layout(old_layout)
            .new_layout(new_layout)
            .image(image.image)
            .subresource_range(color_range()),
    )
}

pub(crate) fn before(
    recording: &mut Recording,
    texture: &Texture,
    wanted: Use,
) -> Option<vk::ImageMemoryBarrier2<'static>> {
    let (layout, stage, access) = wanted.layout();
    match &texture.0.storage {
        Storage::Own(image) => {
            let next = wanted.state();
            let old = image.layout.replace(next);
            if old != next {
                recording.save_layout(texture, old);
            }
            own_barrier(image, old, wanted)
        }
        Storage::Shared { image, .. } => {
            let (barrier, was_fresh) = image.acquiring(layout, stage, access);
            if was_fresh {
                recording.save_fresh(texture);
            }
            Some(barrier)
        }
        Storage::Split { luma, .. } => before(recording, luma, wanted),
        Storage::External {
            image,
            layout: ext_layout,
            ..
        } => Some(
            vk::ImageMemoryBarrier2::default()
                .src_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
                .src_access_mask(vk::AccessFlags2::MEMORY_WRITE)
                .dst_stage_mask(stage)
                .dst_access_mask(access)
                .old_layout(*ext_layout)
                .new_layout(layout)
                .image(*image)
                .subresource_range(color_range()),
        ),
    }
}

pub(crate) fn after(texture: &Texture, used: Use) -> Option<vk::ImageMemoryBarrier2<'static>> {
    let (layout, stage, access) = used.layout();
    match &texture.0.storage {
        Storage::Own(_) => None,
        Storage::Shared { image, .. } => Some(image.releasing(layout, stage, access)),
        Storage::Split { luma, .. } => after(luma, used),
        Storage::External {
            image,
            layout: ext_layout,
            ..
        } => (layout != *ext_layout).then(|| {
            vk::ImageMemoryBarrier2::default()
                .src_stage_mask(stage)
                .src_access_mask(access)
                .dst_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
                .dst_access_mask(vk::AccessFlags2::NONE)
                .old_layout(layout)
                .new_layout(*ext_layout)
                .image(*image)
                .subresource_range(color_range())
        }),
    }
}
