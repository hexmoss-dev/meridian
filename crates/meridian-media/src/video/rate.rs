use ash::vk;

use super::{DeltaMap, Flight, VideoEncoder, capabilities::Capabilities};
use crate::{Quality, gpu::GpuError, nal::Codec, quantization};

/// The finest quantizer rate control may choose. A still picture coded again
/// gets no better below it, as the encoder then skips what is left to add,
/// and a change after a still spell starts from that floor instead of from the
/// finest of all, which only a picture with nothing in it can afford.
pub(super) const FINEST_QP: i32 = 12;

/// High bitrate ceiling (100 Mbps) used when a Vulkan Video driver advertises
/// VBR/CBR without `DISABLED` and the caller asked for `Rate::Constant`.
const CONSTANT_FALLBACK_MAX_BITRATE: u64 = 100_000_000;

/// What the encoder is asked to spend.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rate {
    /// Whatever a constant quantizer comes to.
    Constant,
    /// About so many bits a second.
    Bits(u64),
}

impl VideoEncoder {
    /// How it takes a change of quantizer for each block; none when the GPU
    /// takes no such maps.
    pub fn delta_map(&self) -> Option<DeltaMap> {
        self.maps.map(|maps| DeltaMap {
            blocks: (maps.extent.width, maps.extent.height),
            block: (maps.texel.width, maps.texel.height),
            bytes: maps.bytes,
            range: maps.range,
        })
    }

    /// Records on `commands`, run on the queue the source image is copied
    /// on, copying `deltas`, laid out as `delta_map` says, into the next
    /// picture's map.
    ///
    /// # Safety
    /// `commands` must be a recording command buffer on `gpu`'s graphics/copy
    /// queue family, and `deltas` must be a valid `vk::Buffer` on `gpu.device`
    /// with `TRANSFER_SRC` usage large enough for `delta_map()` and alive until
    /// the submission completes.
    pub unsafe fn record_deltas(&mut self, commands: vk::CommandBuffer, deltas: vk::Buffer) {
        let Some((maps, (map, written))) = self.maps.zip(self.flights[self.next].deltas.as_mut())
        else {
            return;
        };
        let range = crate::gpu::color_range();
        let writable = vk::ImageMemoryBarrier2::default()
            .dst_stage_mask(vk::PipelineStageFlags2::COPY)
            .dst_access_mask(vk::AccessFlags2::TRANSFER_WRITE)
            .old_layout(vk::ImageLayout::UNDEFINED)
            .new_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
            .image(map.image)
            .subresource_range(range);
        let readable = vk::ImageMemoryBarrier2::default()
            .src_stage_mask(vk::PipelineStageFlags2::COPY)
            .src_access_mask(vk::AccessFlags2::TRANSFER_WRITE)
            .old_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
            .new_layout(quantization::MAP_LAYOUT)
            .image(map.image)
            .subresource_range(range);
        let region = vk::BufferImageCopy::default()
            .image_subresource(
                vk::ImageSubresourceLayers::default()
                    .aspect_mask(vk::ImageAspectFlags::COLOR)
                    .layer_count(1),
            )
            .image_extent(vk::Extent3D {
                width: maps.extent.width,
                height: maps.extent.height,
                depth: 1,
            });
        let device = &self.gpu.device;
        // SAFETY: the command buffer is recording on the copying queue, and
        // the map is this flight's, free once its last picture was read.
        unsafe {
            device.cmd_pipeline_barrier2(
                commands,
                &vk::DependencyInfo::default().image_memory_barriers(&[writable]),
            );
            device.cmd_copy_buffer_to_image(
                commands,
                deltas,
                map.image,
                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                &[region],
            );
            device.cmd_pipeline_barrier2(
                commands,
                &vk::DependencyInfo::default().image_memory_barriers(&[readable]),
            );
        }
        *written = true;
    }

    /// How many quality levels the GPU has for the codec, from 0 up.
    pub fn quality_levels(&self) -> u32 {
        self.quality_levels
    }

    /// The quality level it codes at.
    pub fn quality_level(&self) -> u32 {
        self.quality_level
    }

    /// The finest quantizer rate control may choose.
    pub fn finest_qp(&self) -> i32 {
        self.finest_qp
    }

    /// Asks for about `bits` a second from the next picture on.
    pub fn set_rate(&mut self, bits: u64) {
        self.rate = Rate::Bits(bits.min(self.max_bitrate.max(1)));
    }

    pub(super) fn delta_map_info(&self, flight: &Flight) -> Option<quantization::MapInfo> {
        flight
            .deltas
            .as_ref()
            .filter(|(_, written)| *written)
            .zip(self.maps)
            .map(|((map, _), maps)| quantization::MapInfo::new(map.view, maps.extent))
    }

    pub(super) fn spends_bits(&self) -> bool {
        matches!(self.rate, Rate::Bits(_))
            && self.rate_mode != vk::VideoEncodeRateControlModeFlagsKHR::DISABLED
    }

    pub(super) fn h265_floor(&self) -> vk::VideoEncodeH265RateControlLayerInfoKHR<'static> {
        let qp = self.finest_qp;
        vk::VideoEncodeH265RateControlLayerInfoKHR::default()
            .use_min_qp(true)
            .min_qp(vk::VideoEncodeH265QpKHR {
                qp_i: qp,
                qp_p: qp,
                qp_b: qp,
            })
    }

    pub(super) fn h264_floor(&self) -> vk::VideoEncodeH264RateControlLayerInfoKHR<'static> {
        let qp = self.finest_qp;
        vk::VideoEncodeH264RateControlLayerInfoKHR::default()
            .use_min_qp(true)
            .min_qp(vk::VideoEncodeH264QpKHR {
                qp_i: qp,
                qp_p: qp,
                qp_b: qp,
            })
    }

    pub(super) fn layers<'a>(
        &self,
        rate: Rate,
        h265: &'a mut vk::VideoEncodeH265RateControlLayerInfoKHR<'static>,
        h264: &'a mut vk::VideoEncodeH264RateControlLayerInfoKHR<'static>,
    ) -> Vec<vk::VideoEncodeRateControlLayerInfoKHR<'a>> {
        let Rate::Bits(bits) = rate else {
            return Vec::new();
        };
        if self.rate_mode == vk::VideoEncodeRateControlModeFlagsKHR::DISABLED {
            return Vec::new();
        }
        let (average_bitrate, max_bitrate) = rate_bounds(bits, self.rate_mode);
        let layer = vk::VideoEncodeRateControlLayerInfoKHR::default()
            .average_bitrate(average_bitrate)
            .max_bitrate(max_bitrate)
            .frame_rate_numerator(self.pictures.max(1))
            .frame_rate_denominator(1);
        vec![match self.codec {
            Codec::H265 => layer.push_next(h265),
            Codec::H264 => layer.push_next(h264),
        }]
    }

    /// Records video coding rate-control and initial reset commands inside an
    /// active video coding scope.
    ///
    /// # Safety
    /// `commands` must be a recording command buffer on the encode queue inside
    /// an active `vkCmdBeginVideoCodingKHR` scope for `self.session`, `video`
    /// must belong to `self.gpu.device`, and `asked_control` (with its `p_next`
    /// chain) must remain valid for the duration of the command call.
    pub(super) unsafe fn record_coding_control(
        &self,
        video: &ash::khr::video_queue::Device,
        commands: vk::CommandBuffer,
        asked_control: &mut vk::VideoEncodeRateControlInfoKHR<'_>,
    ) {
        let flags = if self.started {
            vk::VideoCodingControlFlagsKHR::ENCODE_RATE_CONTROL
        } else {
            vk::VideoCodingControlFlagsKHR::RESET
                | vk::VideoCodingControlFlagsKHR::ENCODE_RATE_CONTROL
                | vk::VideoCodingControlFlagsKHR::ENCODE_QUALITY_LEVEL
        };
        let mut level =
            vk::VideoEncodeQualityLevelInfoKHR::default().quality_level(self.quality_level);
        let control = vk::VideoCodingControlInfoKHR::default()
            .flags(flags)
            .push_next(asked_control)
            .push_next(&mut level);
        // SAFETY: caller holds an active video coding scope on `commands` and
        // `asked_control` remains valid for the command call.
        unsafe {
            (video.fp().cmd_control_video_coding_khr)(commands, &raw const control);
        }
    }
}

pub(super) fn select_rate_mode(
    capabilities: &Capabilities,
    rate: Rate,
) -> Result<vk::VideoEncodeRateControlModeFlagsKHR, GpuError> {
    // A constant rate can pad each picture out to its share, which is time
    // on the network for nothing and hides that a picture had little to
    // say. The most it may spend stays what is asked, so a variable rate
    // is held to it all the same.
    let preferred = match rate {
        Rate::Constant => [
            vk::VideoEncodeRateControlModeFlagsKHR::DISABLED,
            vk::VideoEncodeRateControlModeFlagsKHR::VBR,
            vk::VideoEncodeRateControlModeFlagsKHR::CBR,
        ],
        Rate::Bits(_) => [
            vk::VideoEncodeRateControlModeFlagsKHR::VBR,
            vk::VideoEncodeRateControlModeFlagsKHR::CBR,
            vk::VideoEncodeRateControlModeFlagsKHR::DISABLED,
        ],
    };
    preferred
        .into_iter()
        .find(|mode| capabilities.rate_control.contains(*mode))
        .ok_or(GpuError::NoEncoder)
}

pub(super) fn effective_rate_and_floor(
    rate: Rate,
    rate_mode: vk::VideoEncodeRateControlModeFlagsKHR,
    qp: i32,
    capabilities: &Capabilities,
) -> (Rate, i32) {
    if matches!(rate, Rate::Constant)
        && rate_mode != vk::VideoEncodeRateControlModeFlagsKHR::DISABLED
    {
        let ceiling = if capabilities.max_bitrate > 0 {
            capabilities
                .max_bitrate
                .clamp(1, CONSTANT_FALLBACK_MAX_BITRATE)
        } else {
            CONSTANT_FALLBACK_MAX_BITRATE
        };
        return (Rate::Bits(ceiling), qp);
    }
    (rate, FINEST_QP.clamp(capabilities.qp.0, capabilities.qp.1))
}

pub(super) fn initial_qp(codec: Codec, quality: Quality, capabilities: &Capabilities) -> i32 {
    match (codec, quality) {
        (Codec::H265, Quality::High) => 22,
        (Codec::H265, Quality::Standard) => 28,
        (Codec::H264, Quality::High) => 20,
        (Codec::H264, Quality::Standard) => 26,
    }
    .clamp(capabilities.qp.0, capabilities.qp.1)
}

pub(super) fn rate_control<'a>(
    mode: vk::VideoEncodeRateControlModeFlagsKHR,
    layers: &'a [vk::VideoEncodeRateControlLayerInfoKHR<'a>],
    buffer_ms: u32,
) -> vk::VideoEncodeRateControlInfoKHR<'a> {
    let info = vk::VideoEncodeRateControlInfoKHR::default();
    if layers.is_empty() {
        return info.rate_control_mode(vk::VideoEncodeRateControlModeFlagsKHR::DISABLED);
    }
    info.rate_control_mode(mode)
        .layers(layers)
        .virtual_buffer_size_in_ms(buffer_ms)
        .initial_virtual_buffer_size_in_ms(buffer_ms * 3 / 4)
}

fn rate_bounds(bits: u64, mode: vk::VideoEncodeRateControlModeFlagsKHR) -> (u64, u64) {
    let max_bitrate = bits.max(1);
    let average_bitrate = if mode == vk::VideoEncodeRateControlModeFlagsKHR::VBR {
        (max_bitrate * 4 / 5).max(1)
    } else {
        max_bitrate
    };
    (average_bitrate, max_bitrate)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn caps_with_rate_modes(modes: vk::VideoEncodeRateControlModeFlagsKHR) -> Capabilities {
        Capabilities {
            alignment: 4096,
            granularity: vk::Extent2D {
                width: 16,
                height: 16,
            },
            smallest: vk::Extent2D {
                width: 16,
                height: 16,
            },
            largest: vk::Extent2D {
                width: 4096,
                height: 4096,
            },
            header_version: vk::ExtensionProperties::default(),
            rate_control: modes,
            quality_levels: 1,
            delta_maps: None,
            max_bitrate: 100_000_000,
            dpb_slots: 4,
            qp: (0, 51),
            ctb: 6,
            transform: (2, 5),
            h264_syntax: vk::VideoEncodeH264StdFlagsKHR::empty(),
            h265_syntax: vk::VideoEncodeH265StdFlagsKHR::empty(),
            level: 0,
        }
    }

    #[test]
    fn vbr_caps_peak_at_asked_rate() {
        let (avg, max) = rate_bounds(70_000_000, vk::VideoEncodeRateControlModeFlagsKHR::VBR);
        assert_eq!(max, 70_000_000);
        assert_eq!(avg, 56_000_000);
        assert!(avg <= max);
    }

    #[test]
    fn cbr_keeps_average_and_peak_equal() {
        let (avg, max) = rate_bounds(35_000_000, vk::VideoEncodeRateControlModeFlagsKHR::CBR);
        assert_eq!((avg, max), (35_000_000, 35_000_000));
    }

    #[test]
    fn select_rate_mode_returns_disabled_for_constant_when_supported() {
        let caps = caps_with_rate_modes(
            vk::VideoEncodeRateControlModeFlagsKHR::VBR
                | vk::VideoEncodeRateControlModeFlagsKHR::CBR
                | vk::VideoEncodeRateControlModeFlagsKHR::DISABLED,
        );
        assert_eq!(
            select_rate_mode(&caps, Rate::Constant).expect("constant mode"),
            vk::VideoEncodeRateControlModeFlagsKHR::DISABLED
        );
    }

    #[test]
    fn select_rate_mode_falls_back_to_vbr_when_disabled_is_absent() {
        let caps = caps_with_rate_modes(
            vk::VideoEncodeRateControlModeFlagsKHR::VBR
                | vk::VideoEncodeRateControlModeFlagsKHR::CBR,
        );
        let mode = select_rate_mode(&caps, Rate::Constant).expect("vbr fallback");
        assert_eq!(mode, vk::VideoEncodeRateControlModeFlagsKHR::VBR);
        let (rate, floor) = effective_rate_and_floor(Rate::Constant, mode, 20, &caps);
        assert_eq!(rate, Rate::Bits(CONSTANT_FALLBACK_MAX_BITRATE));
        assert_eq!(floor, 20);
        assert!(
            select_rate_mode(
                &caps_with_rate_modes(vk::VideoEncodeRateControlModeFlagsKHR::empty()),
                Rate::Constant,
            )
            .is_err()
        );
    }
}
