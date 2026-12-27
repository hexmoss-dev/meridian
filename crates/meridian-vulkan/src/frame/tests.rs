use super::*;

fn rect(x: i32, y: i32, width: u32, height: u32) -> vk::Rect2D {
    vk::Rect2D {
        offset: vk::Offset2D { x, y },
        extent: vk::Extent2D { width, height },
    }
}

#[test]
fn pass_area_picks_dont_care_for_covered_and_preserves_partial_gaps() {
    let size = (256, 128);
    let full = Region {
        x: 0,
        y: 0,
        width: 256,
        height: 128,
    };
    let sub = Region {
        x: 16,
        y: 24,
        width: 64,
        height: 32,
    };

    for target_undefined in [true, false] {
        let pass = pass_area(size, size, Some((full, true)), target_undefined);
        assert_eq!(pass.load, vk::AttachmentLoadOp::DONT_CARE);
        assert_eq!(pass.render_area, rect(0, 0, 256, 128));
        assert_eq!(pass.scissor, rect(0, 0, 256, 128));
    }

    let partial_reused = pass_area(size, size, Some((sub, true)), false);
    assert_eq!(partial_reused.load, vk::AttachmentLoadOp::DONT_CARE);
    assert_eq!(partial_reused.render_area, rect(16, 24, 64, 32));
    assert_eq!(partial_reused.scissor, rect(16, 24, 64, 32));

    let partial_fresh = pass_area(size, size, Some((sub, true)), true);
    assert_eq!(partial_fresh.load, vk::AttachmentLoadOp::CLEAR);
    assert_eq!(partial_fresh.render_area, rect(0, 0, 256, 128));
    assert_eq!(partial_fresh.scissor, rect(16, 24, 64, 32));

    let disjoint_reused = pass_area(size, size, Some((sub, false)), false);
    assert_eq!(disjoint_reused.load, vk::AttachmentLoadOp::LOAD);
    assert_eq!(disjoint_reused.render_area, rect(16, 24, 64, 32));

    let no_within_reused = pass_area(size, size, None, false);
    assert_eq!(no_within_reused.load, vk::AttachmentLoadOp::LOAD);
    let no_within_fresh = pass_area(size, size, None, true);
    assert_eq!(no_within_fresh.load, vk::AttachmentLoadOp::CLEAR);
}

#[test]
fn frame_scratch_merge_from_keeps_larger_and_caps_spikes() {
    let mut slot = FrameScratch {
        data: Vec::with_capacity(128),
        draws: Vec::with_capacity(16),
        ..FrameScratch::default()
    };
    let smaller = FrameScratch {
        data: Vec::with_capacity(32),
        draws: Vec::with_capacity(4),
        ..FrameScratch::default()
    };
    slot.merge_from(smaller);
    assert!(slot.data.capacity() >= 128);
    assert!(slot.draws.capacity() >= 16);

    let mut spike = FrameScratch {
        data: Vec::with_capacity(MAX_SCRATCH_DATA_BYTES * 2),
        ..FrameScratch::default()
    };
    spike.data.push(7);
    slot.merge_from(spike);
    assert_eq!(slot.data, [] as [u8; 0]);
    assert!(slot.data.capacity() <= MAX_SCRATCH_DATA_BYTES);
}

const TEST_ABGR: u32 = u32::from_le_bytes(*b"AB24");

fn draw_scratch_scene(
    renderer: &mut Renderer,
    target: &Texture,
    source: &Texture,
    tag: u32,
) -> Vec<u8> {
    let ndc = [[2.0 / 16.0, 0.0], [0.0, 2.0 / 16.0], [-1.0, -1.0]];
    let mut frame = renderer.frame(target, (16, 16)).expect("scene frame");
    frame.within(
        Region {
            x: 0,
            y: 0,
            width: 16,
            height: 16,
        },
        true,
    );
    frame.solid(ndc, &[[0.0, 0.0, 16.0, 16.0]], [0.1, 0.2, 0.3, 1.0], false);
    frame
        .texture(
            source,
            Standard {
                matrix: ndc,
                tex_matrix: [[1.0 / 8.0, 0.0], [0.0, 1.0 / 8.0], [-0.25, -0.25]],
                alpha: 1.0,
                ..Standard::default()
            },
            &[[2.0, 2.0, 8.0, 8.0]],
            true,
        )
        .expect("texture draw");
    frame.keep(tag);
    frame.finish().expect("scene finish");
    renderer
        .read(
            target,
            Region {
                x: 0,
                y: 0,
                width: 16,
                height: 16,
            },
        )
        .and_then(|rb| rb.rgba())
        .expect("readback")
}

#[test]
fn frame_scratch_reuses_capacities_and_renders_identically() {
    use std::{cell::Cell, rc::Rc};

    use crate::{Device, Priority};

    struct DropFlag(Rc<Cell<bool>>);
    impl Drop for DropFlag {
        fn drop(&mut self) {
            self.0.set(true);
        }
    }

    let _lock = crate::device::test_lock();
    let device = Device::open(None, Priority::Normal, true).expect("a Vulkan device");
    let mut renderer = Renderer::new(&device).expect("a renderer");
    let source = renderer
        .create_texture(TEST_ABGR, (8, 8), "scratch-source")
        .expect("source texture");
    let target_a = renderer
        .create_texture(TEST_ABGR, (16, 16), "scratch-target-a")
        .expect("target_a");
    let target_b = renderer
        .create_texture(TEST_ABGR, (16, 16), "scratch-target-b")
        .expect("target_b");

    let ndc_8 = [[2.0 / 8.0, 0.0], [0.0, 2.0 / 8.0], [-1.0, -1.0]];
    let mut init = renderer.frame(&source, (8, 8)).expect("init frame");
    init.within(
        Region {
            x: 0,
            y: 0,
            width: 8,
            height: 8,
        },
        true,
    );
    init.solid(ndc_8, &[[0.0, 0.0, 8.0, 8.0]], [0.2, 0.8, 0.4, 1.0], false);
    init.finish().expect("init finish");

    let pixels_a = draw_scratch_scene(&mut renderer, &target_a, &source, 1);
    assert!(renderer.frame_scratch.draws.is_empty());
    assert_eq!(renderer.frame_scratch.data, [] as [u8; 0]);
    assert!(renderer.frame_scratch.sampled.is_empty());
    assert!(renderer.frame_scratch.kept.is_empty());
    assert_eq!(
        renderer.frame_scratch.pipelines,
        [] as [(vk::Pipeline, vk::PipelineLayout); 0]
    );

    let draws_ptr = renderer.frame_scratch.draws.as_ptr();
    let data_ptr = renderer.frame_scratch.data.as_ptr();
    let sampled_ptr = renderer.frame_scratch.sampled.as_ptr();
    let kept_ptr = renderer.frame_scratch.kept.as_ptr();
    let pipelines_ptr = renderer.frame_scratch.pipelines.as_ptr();
    assert!(renderer.frame_scratch.draws.capacity() >= 2);
    assert!(renderer.frame_scratch.data.capacity() >= 32);
    assert!(renderer.frame_scratch.sampled.capacity() >= 1);
    assert!(renderer.frame_scratch.kept.capacity() >= 1);
    assert!(renderer.frame_scratch.pipelines.capacity() >= 2);

    let pixels_b = draw_scratch_scene(&mut renderer, &target_b, &source, 2);
    assert_eq!(pixels_a, pixels_b);
    assert_eq!(renderer.frame_scratch.draws.as_ptr(), draws_ptr);
    assert_eq!(renderer.frame_scratch.data.as_ptr(), data_ptr);
    assert_eq!(renderer.frame_scratch.sampled.as_ptr(), sampled_ptr);
    assert_eq!(renderer.frame_scratch.kept.as_ptr(), kept_ptr);
    assert_eq!(renderer.frame_scratch.pipelines.as_ptr(), pipelines_ptr);

    let ndc_16 = [[2.0 / 16.0, 0.0], [0.0, 2.0 / 16.0], [-1.0, -1.0]];
    let dropped = Rc::new(Cell::new(false));
    {
        let mut abandoned = renderer
            .frame(&target_a, (16, 16))
            .expect("abandoned frame");
        abandoned.solid(ndc_16, &[[0.0, 0.0, 4.0, 4.0]], [1.0; 4], false);
        abandoned.keep(DropFlag(Rc::clone(&dropped)));
    }
    assert!(
        dropped.get(),
        "dropping an unfinished Frame must immediately release kept values"
    );
    assert!(renderer.frame_scratch.draws.is_empty());
    assert!(renderer.frame_scratch.kept.is_empty());
    assert_eq!(renderer.frame_scratch.data.as_ptr(), data_ptr);
}

#[test]
fn instances_pre_reserves_and_packs_aligned_rects() {
    use crate::{Device, Priority};

    let _lock = crate::device::test_lock();
    let device = Device::open(None, Priority::Normal, true).expect("a Vulkan device");
    let mut renderer = Renderer::new(&device).expect("a renderer");
    let target = renderer
        .create_texture(TEST_ABGR, (16, 16), "instances-target")
        .expect("target");
    let mut frame = renderer.frame(&target, (16, 16)).expect("frame");
    frame.scratch.data.push(0xAA);

    let rects: Vec<[f32; 4]> = (0..10)
        .map(|i| {
            let v = i as f32;
            [v, v + 1.0, v + 2.0, v + 3.0]
        })
        .collect();
    let (first, count) = frame.instances(&rects);
    assert_eq!((first, count), (1, 10));
    assert_eq!(frame.scratch.data.len(), 16 + 10 * 16);
    assert!(frame.scratch.data.capacity() >= 16 + 10 * 16);
    assert!(frame.scratch.data[1..16].iter().all(|&byte| byte == 0));

    for (index, expected) in rects.iter().enumerate() {
        let base = 16 + index * 16;
        let unpacked: [u32; 4] = std::array::from_fn(|slot| {
            let start = base + slot * 4;
            let bytes: [u8; 4] = frame.scratch.data[start..start + 4]
                .try_into()
                .expect("four bytes per f32");
            f32::from_ne_bytes(bytes).to_bits()
        });
        assert_eq!(unpacked, expected.map(f32::to_bits));
    }
}

#[test]
fn bound_state_skips_unchanged_descriptors_and_push_constants_and_resets_on_layout_change() {
    use ash::vk::Handle;

    let layout_a = vk::PipelineLayout::from_raw(1);
    let layout_b = vk::PipelineLayout::from_raw(2);
    let tex0 = Some((vk::ImageView::from_raw(10), vk::Sampler::from_raw(20)));
    let params_a = Some((vk::Buffer::from_raw(30), 0_u64, 64_u64));
    let params_b = Some((vk::Buffer::from_raw(30), 64_u64, 64_u64));
    let tex2 = Some((vk::ImageView::from_raw(40), vk::Sampler::from_raw(20)));
    let pc_a = [1_u8; size_of::<Standard>()];
    let pc_b = [2_u8; size_of::<Standard>()];

    let mut state = BoundState::default();
    assert_eq!(
        state.diff_descriptors(layout_a, tex0, params_a, None),
        DescriptorDiff {
            tex0: true,
            params: true,
            tex2: false,
        }
    );
    assert!(state.should_push_constants(layout_a, pc_a));

    assert_eq!(
        state.diff_descriptors(layout_a, tex0, params_a, None),
        DescriptorDiff {
            tex0: false,
            params: false,
            tex2: false,
        }
    );
    assert!(!state.should_push_constants(layout_a, pc_a));

    assert_eq!(
        state.diff_descriptors(layout_a, tex0, params_b, tex2),
        DescriptorDiff {
            tex0: false,
            params: true,
            tex2: true,
        }
    );
    assert!(state.should_push_constants(layout_a, pc_b));

    assert_eq!(
        state.diff_descriptors(layout_a, None, None, None),
        DescriptorDiff {
            tex0: false,
            params: false,
            tex2: false,
        }
    );
    assert_eq!(
        state.diff_descriptors(layout_a, tex0, params_b, tex2),
        DescriptorDiff {
            tex0: false,
            params: false,
            tex2: false,
        }
    );

    assert_eq!(
        state.diff_descriptors(layout_b, tex0, params_b, tex2),
        DescriptorDiff {
            tex0: true,
            params: true,
            tex2: true,
        }
    );
    assert!(state.should_push_constants(layout_b, pc_b));
}
