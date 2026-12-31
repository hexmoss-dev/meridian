//! A frame drawn into a texture: quads gathered as they come, then
//! recorded in one go when it is finished, every barrier ahead of the
//! drawing.

mod record;

use std::{any::Any, os::fd::OwnedFd};

use ash::vk;

#[cfg(test)]
use self::record::{BoundState, DescriptorDiff};
use self::record::{is_full_covered, pass_area, record};
use crate::{
    Ended, Params, Pass, Shader, VulkanError,
    pipeline::{Fragment, Standard},
    renderer::{Fenced, Recording, Region, Renderer, Texture, Use, after, before},
};

/// Upper bound on retained frame staging bytes to cap transient spikes across passes.
const MAX_SCRATCH_DATA_BYTES: usize = 256 * 1024;
/// Upper bound on retained per-pass scratch vector capacities across frames.
const MAX_SCRATCH_ITEMS: usize = 4096;

/// From a rectangle of the target's pixels to the texture's coordinates,
/// and to clip space: affine, three columns of two.
pub type Affine = [[f32; 2]; 3];

struct Draw {
    fragment: Fragment,
    texture: Option<usize>,
    sampler: vk::Sampler,
    second: Option<usize>,
    standard: Standard,
    first: u32,
    count: u32,
    params: Option<(usize, usize)>,
    blend: bool,
    scissor: Option<Region>,
}

#[derive(Default)]
pub(crate) struct FrameScratch {
    draws: Vec<Draw>,
    /// What goes into the arena: rectangles, then uniform blocks, each
    /// aligned as Vulkan has them read.
    data: Vec<u8>,
    sampled: Vec<Texture>,
    pictured: Vec<(Texture, Texture)>,
    waits: Vec<OwnedFd>,
    /// Kept alive until the run drawing the frame ends.
    kept: Vec<Box<dyn Any>>,
    fenced: Vec<Box<dyn Fenced>>,
    pipelines: Vec<(vk::Pipeline, vk::PipelineLayout)>,
}

impl FrameScratch {
    fn clear(&mut self) {
        self.draws.clear();
        self.data.clear();
        self.sampled.clear();
        self.pictured.clear();
        self.waits.clear();
        self.kept.clear();
        self.fenced.clear();
        self.pipelines.clear();
    }

    pub(crate) fn merge_from(&mut self, incoming: Self) {
        keep_larger(&mut self.draws, incoming.draws, MAX_SCRATCH_ITEMS);
        keep_larger(&mut self.data, incoming.data, MAX_SCRATCH_DATA_BYTES);
        keep_larger(&mut self.sampled, incoming.sampled, MAX_SCRATCH_ITEMS);
        keep_larger(&mut self.pictured, incoming.pictured, MAX_SCRATCH_ITEMS);
        keep_larger(&mut self.waits, incoming.waits, MAX_SCRATCH_ITEMS);
        keep_larger(&mut self.kept, incoming.kept, MAX_SCRATCH_ITEMS);
        keep_larger(&mut self.fenced, incoming.fenced, MAX_SCRATCH_ITEMS);
        keep_larger(&mut self.pipelines, incoming.pipelines, MAX_SCRATCH_ITEMS);
    }
}

fn keep_larger<T>(slot: &mut Vec<T>, mut incoming: Vec<T>, max_capacity: usize) {
    incoming.clear();
    if incoming.capacity() > max_capacity {
        incoming.shrink_to(max_capacity);
    }
    if incoming.capacity() > slot.capacity() {
        *slot = incoming;
    }
}

pub struct Frame<'r> {
    renderer: &'r mut Renderer,
    target: Texture,
    size: (u32, u32),
    area: Option<(Region, bool)>,
    scissor: Option<Region>,
    explicit_target_sync: bool,
    scratch: FrameScratch,
}

impl Drop for Frame<'_> {
    fn drop(&mut self) {
        let mut scratch = std::mem::take(&mut self.scratch);
        scratch.clear();
        self.renderer.frame_scratch.merge_from(scratch);
    }
}

impl Renderer {
    /// Starts drawing into `target`, `size` of it.
    ///
    /// # Errors
    /// When the target cannot be drawn into.
    pub fn frame(&mut self, target: &Texture, size: (u32, u32)) -> Result<Frame<'_>, VulkanError> {
        self.device().ensure_alive("drawing a frame")?;
        if !target.on(self.device()) {
            return Err(VulkanError::Misuse("a target of another GPU"));
        }
        if target.drawn_view() == vk::ImageView::null() {
            return Err(VulkanError::Misuse("a texture that cannot be drawn into"));
        }
        let (width, height) = target.size();
        if size.0 > width || size.1 > height || size.0 == 0 || size.1 == 0 {
            return Err(VulkanError::Misuse("a frame larger than its target"));
        }
        let mut scratch = std::mem::take(&mut self.frame_scratch);
        scratch.clear();
        Ok(Frame {
            renderer: self,
            target: target.clone(),
            size,
            area: None,
            scissor: None,
            explicit_target_sync: false,
            scratch,
        })
    }
}

impl Frame<'_> {
    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    pub fn renderer(&mut self) -> &mut Renderer {
        self.renderer
    }

    /// Clips subsequent draws in this frame to `scissor` intersected with the
    /// pass area; `None` restores the full pass scissor.
    pub fn set_scissor(&mut self, scissor: Option<Region>) {
        self.scissor = scissor.map(|area| area.within(self.size));
    }

    fn instances(&mut self, rects: &[[f32; 4]]) -> (u32, u32) {
        let start = self.scratch.data.len().next_multiple_of(16);
        let needed = (start - self.scratch.data.len())
            .saturating_add(rects.len().saturating_mul(size_of::<[f32; 4]>()));
        self.scratch.data.reserve(needed);
        self.scratch.data.resize(start, 0);
        for rect in rects {
            for value in rect {
                self.scratch.data.extend_from_slice(&value.to_ne_bytes());
            }
        }
        ((start / 16) as u32, rects.len() as u32)
    }

    fn block(
        &mut self,
        shader: &Shader,
        size: usize,
        write: impl FnOnce(&mut [u8]),
    ) -> Result<Option<(usize, usize)>, VulkanError> {
        if shader.params != size {
            return Err(VulkanError::Misuse("parameters of another shader"));
        }
        if size == 0 {
            return Ok(None);
        }
        Ok(Some(self.uniform(size, write)))
    }

    /// Appends `size` bytes `write` fills to the arena, aligned as a
    /// uniform block: where they are, and how many.
    fn uniform(&mut self, size: usize, write: impl FnOnce(&mut [u8])) -> (usize, usize) {
        let start = self
            .scratch
            .data
            .len()
            .next_multiple_of(self.renderer.uniform_align);
        self.scratch.data.resize(start + size, 0);
        write(&mut self.scratch.data[start..start + size]);
        (start, size)
    }

    fn sample(&mut self, texture: &Texture) -> Result<usize, VulkanError> {
        if !texture.on(self.renderer.device()) {
            return Err(VulkanError::Misuse("a texture of another GPU"));
        }
        if texture.sampled_view() == vk::ImageView::null() {
            return Err(VulkanError::Misuse("a texture that cannot be sampled"));
        }
        if texture.same(&self.target) {
            return Err(VulkanError::Misuse("a texture drawn into itself"));
        }
        if let Some(at) = self
            .scratch
            .sampled
            .iter()
            .position(|sampled| sampled.same(texture))
        {
            return Ok(at);
        }
        self.scratch.sampled.push(texture.clone());
        Ok(self.scratch.sampled.len() - 1)
    }

    /// Fills `rects` with `color`, premultiplied, over what is there or in
    /// its place.
    pub fn solid(&mut self, matrix: Affine, rects: &[[f32; 4]], color: [f32; 4], blend: bool) {
        if rects.is_empty() {
            return;
        }
        let (first, count) = self.instances(rects);
        self.scratch.draws.push(Draw {
            fragment: Fragment::Solid,
            texture: None,
            sampler: vk::Sampler::null(),
            second: None,
            standard: Standard {
                matrix,
                color,
                ..Standard::default()
            },
            first,
            count,
            params: None,
            blend,
            scissor: self.scissor,
        });
    }

    /// Draws `texture` over `rects`, as `standard` places it.
    ///
    /// # Errors
    /// When the texture is the target.
    pub fn texture(
        &mut self,
        texture: &Texture,
        standard: Standard,
        rects: &[[f32; 4]],
        blend: bool,
    ) -> Result<(), VulkanError> {
        if rects.is_empty() {
            return Ok(());
        }
        if let Some((luma, chroma, block)) = texture.split() {
            return self.planes(luma, chroma, *block, standard, rects, blend);
        }
        let texture = self.sample(texture)?;
        let (first, count) = self.instances(rects);
        self.scratch.draws.push(Draw {
            fragment: Fragment::Texture,
            texture: Some(texture),
            sampler: self.renderer.sampler(),
            second: None,
            standard,
            first,
            count,
            params: None,
            blend,
            scissor: self.scissor,
        });
        Ok(())
    }

    fn planes(
        &mut self,
        luma: &Texture,
        chroma: &Texture,
        block: [f32; 8],
        standard: Standard,
        rects: &[[f32; 4]],
        blend: bool,
    ) -> Result<(), VulkanError> {
        let (luma, chroma) = (self.sample(luma)?, self.sample(chroma)?);
        let params = self.uniform(size_of_val(&block), |into| {
            for (into, value) in into.as_chunks_mut::<4>().0.iter_mut().zip(block) {
                into.copy_from_slice(&value.to_ne_bytes());
            }
        });
        let (first, count) = self.instances(rects);
        self.scratch.draws.push(Draw {
            fragment: Fragment::Split,
            texture: Some(luma),
            sampler: self.renderer.sampler(),
            second: Some(chroma),
            standard,
            first,
            count,
            params: Some(params),
            blend,
            scissor: self.scissor,
        });
        Ok(())
    }

    fn sampled_by_effects(&mut self, texture: &Texture) -> Result<Texture, VulkanError> {
        if texture.split().is_none() {
            return Ok(texture.clone());
        }
        if let Some((_, picture)) = self
            .scratch
            .pictured
            .iter()
            .find(|(split, _)| split.same(texture))
        {
            return Ok(picture.clone());
        }
        let size = texture.size();
        let picture =
            self.renderer
                .create_texture(u32::from_le_bytes(*b"XB30"), size, "YUV drawn as RGB")?;
        self.scratch
            .pictured
            .push((texture.clone(), picture.clone()));
        Ok(picture)
    }

    /// Draws with `shader`, from `texture` when it samples one, over
    /// `rects`.
    ///
    /// # Errors
    /// When the parameters are another shader's, a texture is missing or
    /// given where none is sampled, or it is the target.
    pub fn effect<P: Params>(
        &mut self,
        shader: &Shader,
        params: &P,
        texture: Option<&Texture>,
        standard: Standard,
        rects: &[[f32; 4]],
        blend: bool,
    ) -> Result<(), VulkanError> {
        self.effect_with(
            shader,
            P::SIZE,
            |block| params.write(block),
            texture,
            None,
            standard,
            rects,
            blend,
        )
    }

    /// The same, the uniform block written already, as `Params::write`
    /// writes it.
    ///
    /// # Errors
    /// As `effect`.
    pub fn effect_block(
        &mut self,
        shader: &Shader,
        block: &[u8],
        texture: Option<&Texture>,
        standard: Standard,
        rects: &[[f32; 4]],
        blend: bool,
    ) -> Result<(), VulkanError> {
        self.effect_with(
            shader,
            block.len(),
            |into| into.copy_from_slice(block),
            texture,
            None,
            standard,
            rects,
            blend,
        )
    }

    /// Draws with a dual-texture `shader`, binding `texture` at slot 0 and
    /// `second` at slot 2, over `rects`.
    ///
    /// # Errors
    /// When the shader does not sample two textures, the parameters are
    /// another shader's, or either texture is invalid or is the target.
    #[expect(
        clippy::too_many_arguments,
        reason = "what a dual-texture quad is drawn with"
    )]
    pub fn effect_dual<P: Params>(
        &mut self,
        shader: &Shader,
        params: &P,
        texture: &Texture,
        second: &Texture,
        standard: Standard,
        rects: &[[f32; 4]],
        blend: bool,
    ) -> Result<(), VulkanError> {
        self.effect_with(
            shader,
            P::SIZE,
            |block| params.write(block),
            Some(texture),
            Some(second),
            standard,
            rects,
            blend,
        )
    }

    /// As [`Self::effect_dual`], with a pre-encoded uniform block.
    ///
    /// # Errors
    /// As `effect_dual`.
    #[expect(
        clippy::too_many_arguments,
        reason = "what a dual-texture quad is drawn with"
    )]
    pub fn effect_dual_block(
        &mut self,
        shader: &Shader,
        block: &[u8],
        texture: &Texture,
        second: &Texture,
        standard: Standard,
        rects: &[[f32; 4]],
        blend: bool,
    ) -> Result<(), VulkanError> {
        self.effect_with(
            shader,
            block.len(),
            |into| into.copy_from_slice(block),
            Some(texture),
            Some(second),
            standard,
            rects,
            blend,
        )
    }

    #[expect(clippy::too_many_arguments, reason = "what a quad is drawn with")]
    fn effect_with(
        &mut self,
        shader: &Shader,
        size: usize,
        write: impl FnOnce(&mut [u8]),
        texture: Option<&Texture>,
        second: Option<&Texture>,
        standard: Standard,
        rects: &[[f32; 4]],
        blend: bool,
    ) -> Result<(), VulkanError> {
        if rects.is_empty() {
            return Ok(());
        }
        if shader.second && !shader.sampled {
            return Err(VulkanError::Misuse(
                "a shader sampling a second texture without a first",
            ));
        }
        if shader.sampled != texture.is_some() {
            return Err(VulkanError::Misuse(
                "a texture for a shader that samples none, or none for one that does",
            ));
        }
        if shader.second != second.is_some() {
            return Err(VulkanError::Misuse(
                "a second texture for a shader that samples none, or none for one that does",
            ));
        }
        let texture = texture
            .map(|texture| self.sampled_by_effects(texture))
            .transpose()?;
        let texture = texture.map(|texture| self.sample(&texture)).transpose()?;
        let second = second
            .map(|second| {
                if second.ycbcr().is_some() {
                    return Err(VulkanError::Misuse(
                        "a YUV texture cannot be sampled as a second effect texture",
                    ));
                }
                let second = self.sampled_by_effects(second)?;
                self.sample(&second)
            })
            .transpose()?;
        let params = self.block(shader, size, write)?;
        let (first, count) = self.instances(rects);
        self.scratch.draws.push(Draw {
            fragment: Fragment::Effect(shader.name),
            texture,
            sampler: self.renderer.sampler(),
            second,
            standard,
            first,
            count,
            params,
            blend,
            scissor: self.scissor,
        });
        Ok(())
    }

    /// Draws only within `area` of the target, every pixel of which the
    /// draws cover when `covered`: a tiling GPU then neither reads what was
    /// there nor writes back what lies outside it.
    pub fn within(&mut self, area: Region, covered: bool) {
        let area = area.within(self.size);
        // Vulkan takes no empty area to render.
        self.area = (area.width > 0 && area.height > 0).then_some((area, covered));
    }

    /// Skips implicit dmabuf fence export/import on the target texture while
    /// still submitting immediately and exporting the run's completion sync
    /// file, for callers synchronizing the target via explicit DRM syncobjs.
    pub fn explicit_target_sync(&mut self) {
        self.explicit_target_sync = true;
    }

    /// Waits for `sync_file` before drawing.
    pub fn wait(&mut self, sync_file: OwnedFd) {
        self.scratch.waits.push(sync_file);
    }

    /// Keeps `value` alive until the GPU is done with the frame: what a
    /// texture drawn in it must outlive, as the buffer it shows.
    pub fn keep(&mut self, value: impl Any) {
        self.scratch.kept.push(Box::new(value));
    }

    /// Gives `value` the sync file of the run drawing the frame once it is
    /// submitted, and lets go of it then; keeps it until the run ends where
    /// the run has none.
    pub fn hand_back(&mut self, value: impl Fenced + 'static) {
        self.scratch.fenced.push(Box::new(value));
    }

    /// Records and submits what was drawn: how the run drawing it ends.
    ///
    /// # Errors
    /// When the GPU fails to record or run it.
    pub fn finish(self) -> Result<Ended, VulkanError> {
        self.finish_inner(true)
    }

    /// Records what was drawn into the open run without submitting it even
    /// when it reads a shared dmabuf, so a caller drawing an offscreen
    /// pass can batch it with the frame that submits next.
    ///
    /// # Errors
    /// When the GPU fails to record it.
    pub fn record(self) -> Result<(), VulkanError> {
        self.finish_inner(false).map(drop)
    }

    fn finish_inner(mut self, submit_shared: bool) -> Result<Ended, VulkanError> {
        let Self {
            renderer,
            target,
            size,
            area,
            scissor: _,
            explicit_target_sync,
            scratch,
        } = &mut self;
        let pictured = std::mem::take(&mut scratch.pictured);
        record_split_conversions(renderer, pictured, &mut scratch.waits)?;
        resolve_pipelines(
            renderer,
            target.format().vk,
            &scratch.draws,
            &scratch.sampled,
            &mut scratch.pipelines,
        )?;
        let wait_semaphores = renderer.import_waits(scratch.waits.drain(..))?;
        let recording = renderer.begin()?;
        let (mut recording, arena) = upload_arena(renderer, recording, &scratch.data)?;
        let buffer = recording.buffer;
        recording.extend_waits(wait_semaphores);

        let target_use = if is_full_covered(target.size(), *area) {
            Use::TargetDiscard
        } else {
            Use::Target
        };
        let target_undefined = transition_frame_inputs(
            renderer,
            &mut recording,
            &scratch.sampled,
            target,
            target_use,
            *explicit_target_sync,
        );
        let pass = pass_area(target.size(), *size, *area, target_undefined);
        record(
            renderer,
            buffer,
            (target, *size, pass),
            &scratch.draws,
            &scratch.pipelines,
            &scratch.sampled,
            arena,
        );
        release_frame_inputs(renderer, buffer, &scratch.sampled, target, target_use);

        renderer.mark_pass(
            &recording,
            Pass {
                size: target.size(),
                what: pass_kind(&scratch.draws),
            },
        );
        recording.keep_textures(scratch.sampled.drain(..));
        recording.keep_texture(target.clone());
        recording.extend_kept(scratch.kept.drain(..));
        recording.hand_back(scratch.fenced.drain(..));
        renderer.end_frame(recording, submit_shared)
    }
}

fn record_split_conversions(
    renderer: &mut Renderer,
    pictured: Vec<(Texture, Texture)>,
    waits: &mut Vec<OwnedFd>,
) -> Result<(), VulkanError> {
    for (split, picture) in pictured {
        let Some((luma, chroma, block)) = split.split() else {
            continue;
        };
        let split_size = split.size();
        let (width, height) = (split_size.0 as f32, split_size.1 as f32);
        let mut frame = renderer.frame(&picture, split_size)?;
        frame.scratch.waits.append(waits);
        let whole = Standard {
            matrix: [[2.0 / width, 0.0], [0.0, 2.0 / height], [-1.0, -1.0]],
            tex_matrix: [[1.0 / width, 0.0], [0.0, 1.0 / height], [0.0, 0.0]],
            alpha: 1.0,
            ..Standard::default()
        };
        frame.planes(
            luma,
            chroma,
            *block,
            whole,
            &[[0.0, 0.0, width, height]],
            false,
        )?;
        frame.record()?;
    }
    Ok(())
}

fn resolve_pipelines(
    renderer: &mut Renderer,
    format: vk::Format,
    draws: &[Draw],
    sampled: &[Texture],
    out: &mut Vec<(vk::Pipeline, vk::PipelineLayout)>,
) -> Result<(), VulkanError> {
    out.clear();
    out.reserve(draws.len());
    for draw in draws {
        let ycbcr = draw.texture.and_then(|at| sampled[at].ycbcr());
        let pipeline = renderer
            .pipelines
            .get(draw.fragment, format, draw.blend, ycbcr)?;
        let layout = renderer.pipelines.layout_for(ycbcr)?;
        out.push((pipeline, layout));
    }
    Ok(())
}

fn upload_arena(
    renderer: &mut Renderer,
    mut recording: Recording,
    data: &[u8],
) -> Result<(Recording, (vk::Buffer, usize)), VulkanError> {
    if data.is_empty() {
        return Ok((recording, (vk::Buffer::null(), 0)));
    }
    match renderer.arena(&mut recording, data) {
        Ok(arena) => Ok((recording, arena)),
        Err(error) => {
            renderer.restore_open(recording);
            Err(error)
        }
    }
}

fn transition_frame_inputs(
    renderer: &Renderer,
    recording: &mut Recording,
    sampled: &[Texture],
    target: &Texture,
    target_use: Use,
    explicit_target_sync: bool,
) -> bool {
    let mut barriers: Vec<_> = sampled
        .iter()
        .filter_map(|texture| before(recording, texture, Use::Sampled))
        .collect();
    let target_barrier = before(recording, target, target_use);
    let target_undefined = target_barrier
        .as_ref()
        .is_some_and(|barrier| barrier.old_layout == vk::ImageLayout::UNDEFINED);
    if let Some(target_barrier) = target_barrier {
        barriers.push(target_barrier);
    }
    renderer.barriers(recording.buffer, &barriers);
    for texture in sampled {
        recording.touch(texture, Use::Sampled);
    }
    if explicit_target_sync && target.is_shared() {
        recording.export_sync = true;
    } else {
        recording.touch(target, target_use);
    }
    target_undefined
}

fn release_frame_inputs(
    renderer: &Renderer,
    buffer: vk::CommandBuffer,
    sampled: &[Texture],
    target: &Texture,
    target_use: Use,
) {
    let releases: Vec<_> = sampled
        .iter()
        .filter_map(|texture| after(texture, Use::Sampled))
        .chain(after(target, target_use))
        .collect();
    renderer.barriers(buffer, &releases);
}

fn pass_kind(draws: &[Draw]) -> &'static str {
    match draws.first() {
        Some(first) if draws.iter().all(|draw| draw.fragment == first.fragment) => {
            first.fragment.name()
        }
        Some(_) => "scene",
        None => "clear",
    }
}

#[cfg(test)]
mod tests;
