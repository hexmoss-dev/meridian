//! Pass area setup, descriptor/push-constant state diffing, and Vulkan command
//! recording for a finished [`super::Frame`].

#![expect(unsafe_code, reason = "Vulkan is called through raw function pointers")]

use ash::vk;

use super::Draw;
use crate::{
    pipeline::{PARAMS, SECOND, Standard, TEXTURE},
    renderer::{Region, Renderer, Texture, push_standard_bytes, standard_push_bytes},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct DescriptorDiff {
    pub(super) tex0: bool,
    pub(super) params: bool,
    pub(super) tex2: bool,
}

#[derive(Default)]
pub(super) struct BoundState {
    desc_layout: vk::PipelineLayout,
    tex0: Option<(vk::ImageView, vk::Sampler)>,
    params: Option<(vk::Buffer, u64, u64)>,
    tex2: Option<(vk::ImageView, vk::Sampler)>,
    pc_layout: vk::PipelineLayout,
    pc_bytes: Option<[u8; size_of::<Standard>()]>,
}

impl BoundState {
    pub(super) fn diff_descriptors(
        &mut self,
        layout: vk::PipelineLayout,
        tex0: Option<(vk::ImageView, vk::Sampler)>,
        params: Option<(vk::Buffer, u64, u64)>,
        tex2: Option<(vk::ImageView, vk::Sampler)>,
    ) -> DescriptorDiff {
        if self.desc_layout != layout {
            self.desc_layout = layout;
            self.tex0 = None;
            self.params = None;
            self.tex2 = None;
        }
        let push_tex0 = tex0.is_some() && self.tex0 != tex0;
        if push_tex0 {
            self.tex0 = tex0;
        }
        let push_params = params.is_some() && self.params != params;
        if push_params {
            self.params = params;
        }
        let push_tex2 = tex2.is_some() && self.tex2 != tex2;
        if push_tex2 {
            self.tex2 = tex2;
        }
        DescriptorDiff {
            tex0: push_tex0,
            params: push_params,
            tex2: push_tex2,
        }
    }

    pub(super) fn should_push_constants(
        &mut self,
        layout: vk::PipelineLayout,
        bytes: [u8; size_of::<Standard>()],
    ) -> bool {
        if self.pc_layout == layout && self.pc_bytes == Some(bytes) {
            return false;
        }
        self.pc_layout = layout;
        self.pc_bytes = Some(bytes);
        true
    }
}

/// Pushes what `draw` samples and reads, under the layout it is drawn with.
///
/// # Safety
/// `buffer` is recording, and the arena holds the draw's uniforms at `base`.
unsafe fn push_sets(
    renderer: &Renderer,
    buffer: vk::CommandBuffer,
    draw: &Draw,
    sampled: &[Texture],
    (arena, base): (vk::Buffer, u64),
    layout: vk::PipelineLayout,
    bound: &mut BoundState,
) {
    let tex0 = draw
        .texture
        .map(|at| (sampled[at].sampled_view(), draw.sampler));
    let params = draw
        .params
        .map(|(offset, range)| (arena, base + offset as u64, range as u64));
    let tex2 = draw
        .second
        .map(|at| (sampled[at].sampled_view(), renderer.linear_sampler()));
    let diff = bound.diff_descriptors(layout, tex0, params, tex2);
    let images = diff.tex0.then(|| {
        let (image_view, filter) = tex0.expect("tex0 set when diff.tex0 is true");
        [vk::DescriptorImageInfo::default()
            .sampler(filter)
            .image_view(image_view)
            .image_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)]
    });
    let seconds = diff.tex2.then(|| {
        let (image_view, filter) = tex2.expect("tex2 set when diff.tex2 is true");
        [vk::DescriptorImageInfo::default()
            .sampler(filter)
            .image_view(image_view)
            .image_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)]
    });
    let buffers = diff.params.then(|| {
        let (buffer, offset, range) = params.expect("params set when diff.params is true");
        [vk::DescriptorBufferInfo::default()
            .buffer(buffer)
            .offset(offset)
            .range(range)]
    });
    let mut writes = [vk::WriteDescriptorSet::default(); 3];
    let mut count = 0;
    if let Some(images) = &images {
        writes[count] = vk::WriteDescriptorSet::default()
            .dst_binding(TEXTURE)
            .descriptor_type(vk::DescriptorType::COMBINED_IMAGE_SAMPLER)
            .image_info(images);
        count += 1;
    }
    if let Some(buffers) = &buffers {
        writes[count] = vk::WriteDescriptorSet::default()
            .dst_binding(PARAMS)
            .descriptor_type(vk::DescriptorType::UNIFORM_BUFFER)
            .buffer_info(buffers);
        count += 1;
    }
    if let Some(seconds) = &seconds {
        writes[count] = vk::WriteDescriptorSet::default()
            .dst_binding(SECOND)
            .descriptor_type(vk::DescriptorType::COMBINED_IMAGE_SAMPLER)
            .image_info(seconds);
        count += 1;
    }
    if count > 0 {
        // SAFETY: as the caller promises; the writes live through the call.
        unsafe {
            renderer.push.cmd_push_descriptor_set(
                buffer,
                vk::PipelineBindPoint::GRAPHICS,
                layout,
                0,
                &writes[..count],
            );
        }
    }
}

pub(super) struct PassArea {
    pub(super) load: vk::AttachmentLoadOp,
    pub(super) render_area: vk::Rect2D,
    pub(super) scissor: vk::Rect2D,
}

pub(super) fn is_full_covered(target_size: (u32, u32), within: Option<(Region, bool)>) -> bool {
    let (target_width, target_height) = target_size;
    within.is_some_and(|(area, covered)| {
        covered
            && area.x == 0
            && area.y == 0
            && area.width == target_width
            && area.height == target_height
    })
}

pub(super) fn pass_area(
    target_size: (u32, u32),
    size: (u32, u32),
    within: Option<(Region, bool)>,
    target_undefined: bool,
) -> PassArea {
    let (width, height) = size;
    let (target_width, target_height) = target_size;
    let scissor = within.map_or_else(
        || vk::Rect2D::default().extent(vk::Extent2D { width, height }),
        |(within, _)| {
            vk::Rect2D::default()
                .offset(vk::Offset2D {
                    x: within.x.cast_signed(),
                    y: within.y.cast_signed(),
                })
                .extent(vk::Extent2D {
                    width: within.width,
                    height: within.height,
                })
        },
    );
    let full_covered = is_full_covered(target_size, within);
    // Loading an UNDEFINED target reads uninitialized memory or compression
    // metadata; clear the full image once on first partial use while keeping
    // the caller's scissor bounds.
    let (load, render_area) = if target_undefined && !full_covered {
        (
            vk::AttachmentLoadOp::CLEAR,
            vk::Rect2D::default().extent(vk::Extent2D {
                width: target_width,
                height: target_height,
            }),
        )
    } else if within.is_some_and(|(_, covered)| covered) {
        (vk::AttachmentLoadOp::DONT_CARE, scissor)
    } else {
        (vk::AttachmentLoadOp::LOAD, scissor)
    };
    PassArea {
        load,
        render_area,
        scissor,
    }
}

pub(super) fn record(
    renderer: &Renderer,
    buffer: vk::CommandBuffer,
    (target, size, pass): (&Texture, (u32, u32), PassArea),
    draws: &[Draw],
    pipelines: &[(vk::Pipeline, vk::PipelineLayout)],
    sampled: &[Texture],
    (arena, base): (vk::Buffer, usize),
) {
    let raw = &renderer.device().device;
    let (width, height) = size;
    let attachments = [vk::RenderingAttachmentInfo::default()
        .image_view(target.drawn_view())
        .image_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
        .load_op(pass.load)
        .store_op(vk::AttachmentStoreOp::STORE)
        .clear_value(vk::ClearValue {
            color: vk::ClearColorValue { float32: [0.0; 4] },
        })];
    let rendering = vk::RenderingInfo::default()
        .render_area(pass.render_area)
        .layer_count(1)
        .color_attachments(&attachments);
    let format = target.format().vk;
    let mut bound = vk::Pipeline::null();
    let mut bound_state = BoundState::default();
    // SAFETY: the buffer is recording; the target is in the attachment
    // layout and every sampled texture in the sampled one, by the
    // barriers above; each draw's instances and uniforms are in the
    // arena, which the run keeps.
    unsafe {
        raw.cmd_begin_rendering(buffer, &rendering);
        raw.cmd_set_viewport(
            buffer,
            0,
            &[vk::Viewport {
                x: 0.0,
                y: 0.0,
                width: width as f32,
                height: height as f32,
                min_depth: 0.0,
                max_depth: 1.0,
            }],
        );
        raw.cmd_set_scissor(buffer, 0, &[pass.scissor]);
        let mut current_scissor = pass.scissor;
        if arena != vk::Buffer::null() {
            raw.cmd_bind_vertex_buffers(buffer, 0, &[arena], &[base as u64]);
        }
        for (draw, &(pipeline, layout)) in draws.iter().zip(pipelines) {
            let wanted = draw
                .scissor
                .map_or(pass.scissor, |area| intersect_scissor(pass.scissor, area));
            if wanted.extent.width == 0 || wanted.extent.height == 0 {
                continue;
            }
            if wanted != current_scissor {
                raw.cmd_set_scissor(buffer, 0, &[wanted]);
                current_scissor = wanted;
            }
            if pipeline != bound {
                raw.cmd_bind_pipeline(buffer, vk::PipelineBindPoint::GRAPHICS, pipeline);
                bound = pipeline;
            }
            push_sets(
                renderer,
                buffer,
                draw,
                sampled,
                (arena, base as u64),
                layout,
                &mut bound_state,
            );
            let standard_bytes = standard_push_bytes(renderer, &draw.standard, format);
            if bound_state.should_push_constants(layout, standard_bytes) {
                push_standard_bytes(renderer, buffer, layout, &standard_bytes);
            }
            raw.cmd_draw(buffer, 4, draw.count, 0, draw.first);
        }
        raw.cmd_end_rendering(buffer);
    }
}

fn intersect_scissor(pass: vk::Rect2D, area: Region) -> vk::Rect2D {
    let left = pass.offset.x.max(area.x.cast_signed());
    let top = pass.offset.y.max(area.y.cast_signed());
    let pass_right = pass
        .offset
        .x
        .saturating_add(pass.extent.width.cast_signed());
    let pass_bottom = pass
        .offset
        .y
        .saturating_add(pass.extent.height.cast_signed());
    let area_right = area
        .x
        .cast_signed()
        .saturating_add(area.width.cast_signed());
    let area_bottom = area
        .y
        .cast_signed()
        .saturating_add(area.height.cast_signed());
    let right = pass_right.min(area_right);
    let bottom = pass_bottom.min(area_bottom);
    vk::Rect2D {
        offset: vk::Offset2D { x: left, y: top },
        extent: vk::Extent2D {
            width: (right - left).max(0).cast_unsigned(),
            height: (bottom - top).max(0).cast_unsigned(),
        },
    }
}
