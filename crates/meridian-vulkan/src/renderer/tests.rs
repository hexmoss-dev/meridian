use std::{
    cell::Cell,
    rc::Rc,
    sync::{Arc, Weak},
};

use super::{Device, Released, Renderer};
use crate::Priority;

const ABGR: u32 = u32::from_le_bytes(*b"AB24");

struct DropProbe {
    device: Weak<Device>,
    released: Weak<Released>,
    seen: Rc<Cell<Option<(usize, usize)>>>,
}

impl Drop for DropProbe {
    fn drop(&mut self) {
        self.seen.set(Some((
            self.device.strong_count(),
            self.released.strong_count(),
        )));
    }
}

fn drop_counts(device: &Arc<Device>, submit: bool) -> (usize, usize, usize) {
    let seen = Rc::new(Cell::new(None));
    let mut renderer = Renderer::new(device).expect("a renderer");
    let released = Arc::clone(&renderer.released);
    let target = renderer
        .create_texture(ABGR, (8, 8), "drop-order")
        .expect("a target");
    let mut frame = renderer.frame(&target, (8, 8)).expect("a frame");
    frame.solid(
        [[1.0, 0.0], [0.0, 1.0], [0.0, 0.0]],
        &[[0.0, 0.0, 8.0, 8.0]],
        [1.0; 4],
        false,
    );
    frame.keep(DropProbe {
        device: Arc::downgrade(device),
        released: Arc::downgrade(&released),
        seen: Rc::clone(&seen),
    });
    if submit {
        frame.finish().expect("frame submitted");
        renderer.flush().expect("frame flushed");
    } else {
        frame.record().expect("frame recorded");
    }
    let before = Arc::strong_count(device);
    drop(renderer);
    let (device_count, released_count) = seen.get().expect("probe dropped");
    (before, device_count, released_count)
}

#[test]
fn renderer_drops_open_and_runs_before_pipelines_and_released() {
    let _lock = crate::device::test_lock();
    let device = Device::open(None, Priority::Normal, true).expect("a Vulkan device");
    for (label, submit) in [("runs", true), ("open", false)] {
        let (before, device_count, released_count) = drop_counts(&device, submit);
        assert!(
            released_count >= 2,
            "renderer.released dropped before renderer.{label} (strong_count={released_count})"
        );
        assert!(
            device_count >= before - 1,
            "pipelines/device dropped before renderer.{label} ({device_count} vs before {before})"
        );
    }
}

#[test]
fn ycbcr_conversion_outlives_pipelines_while_held() {
    let _lock = crate::device::test_lock();
    let device = Device::open(None, Priority::Normal, true).expect("a Vulkan device");
    if !device.ycbcr {
        return;
    }
    let renderer = Renderer::new(&device).expect("a renderer");
    let ycbcr = crate::image::Ycbcr {
        format: ash::vk::Format::G8_B8R8_2PLANE_420_UNORM,
        encoding: crate::Encoding::default(),
        linear: false,
        midpoint: false,
    };
    let conversion = renderer
        .pipelines
        .conversion(ycbcr)
        .expect("a YCbCr conversion");
    let weak = Arc::downgrade(&conversion);
    drop(renderer);
    assert!(
        weak.upgrade().is_some(),
        "conversion must stay alive while held outside Pipelines"
    );
    drop(conversion);
    assert!(
        weak.upgrade().is_none(),
        "conversion must drop once the last reference is released"
    );
    assert_eq!(device.validation_errors(), 0);
}

#[test]
fn abandon_rolls_back_own_layouts_and_resets_command_buffer() {
    let _lock = crate::device::test_lock();
    let device = Device::open(None, Priority::Normal, true).expect("a Vulkan device");
    let mut renderer = Renderer::new(&device).expect("a renderer");
    let target = renderer
        .create_texture(ABGR, (8, 8), "abandon-target")
        .expect("a target");

    let mut frame = renderer.frame(&target, (8, 8)).expect("a frame");
    frame.solid(
        [[1.0, 0.0], [0.0, 1.0], [0.0, 0.0]],
        &[[0.0, 0.0, 8.0, 8.0]],
        [1.0, 0.0, 0.0, 1.0],
        false,
    );
    frame.record().expect("frame recorded");

    let super::Storage::Own(image) = &target.0.storage else {
        panic!("expected owned image");
    };
    assert_eq!(
        image.layout.get(),
        ash::vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL
    );

    let recording = renderer.open.take().expect("open recording");
    renderer.abandon(recording);
    assert_eq!(image.layout.get(), ash::vk::ImageLayout::UNDEFINED);

    let mut next = renderer.frame(&target, (8, 8)).expect("next frame");
    next.solid(
        [[1.0, 0.0], [0.0, 1.0], [0.0, 0.0]],
        &[[0.0, 0.0, 8.0, 8.0]],
        [0.0, 0.0, 1.0, 1.0],
        false,
    );
    next.finish().expect("next frame finished");
    renderer.flush().expect("flushed cleanly");
    assert_eq!(device.validation_errors(), 0);
}

fn shared_texture_with_fd(renderer: &mut Renderer, flags: rustix::fs::OFlags) -> super::Texture {
    // SAFETY: no texture is reused.
    let (mut shared, _exported) = unsafe {
        renderer
            .export_dmabuf(ABGR, (8, 8), &[super::LINEAR], None)
            .expect("exported dmabuf")
    };
    let fd = rustix::fs::open("/dev/null", flags, rustix::fs::Mode::empty()).expect("open fd");
    let super::Storage::Shared { image } =
        &mut Arc::get_mut(&mut shared.0).expect("unique texture").storage
    else {
        panic!("expected shared storage");
    };
    image.files = vec![fd];
    shared
}

#[test]
fn transient_export_sync_file_error_keeps_implicit_sync_enabled() {
    let Some(device) = crate::commands::open_gpu_device() else {
        return;
    };
    let mut renderer = Renderer::new(&device).expect("a renderer");
    assert!(renderer.implicit_sync);

    let shared_bad = shared_texture_with_fd(
        &mut renderer,
        rustix::fs::OFlags::PATH | rustix::fs::OFlags::CLOEXEC,
    );
    let mut recording = renderer.begin().expect("begin");
    recording.shared.push((shared_bad, super::Access::Read));
    let ended = renderer.submit(recording, false).expect("submit");
    assert!(
        renderer.implicit_sync,
        "EBADF on a single fd must not permanently disable implicit_sync"
    );
    ended.wait(None).expect("wait");

    let shared_enotty = shared_texture_with_fd(
        &mut renderer,
        rustix::fs::OFlags::RDONLY | rustix::fs::OFlags::CLOEXEC,
    );
    let mut recording = renderer.begin().expect("begin");
    recording.shared.push((shared_enotty, super::Access::Read));
    let ended = renderer.submit(recording, false).expect("submit");
    assert!(!renderer.implicit_sync, "ENOTTY must disable implicit_sync");
    ended.wait(None).expect("wait");
    drop(renderer);
    assert_eq!(device.validation_errors(), 0);
}

#[test]
fn failed_export_retires_signaled_done_semaphore() {
    let _lock = crate::device::test_lock();
    let device = Device::open(None, Priority::Normal, true).expect("a Vulkan device");
    let mut renderer = Renderer::new(&device).expect("a renderer");
    let recording = renderer.begin().expect("begin");
    let slot = recording.run;
    let before = renderer.runs[slot]
        .done
        .as_ref()
        .expect("done semaphore")
        .semaphore;
    let signal = [renderer.runs[slot]
        .done
        .as_ref()
        .expect("done semaphore")
        .wait_info(ash::vk::PipelineStageFlags2::ALL_COMMANDS)];
    renderer.runs[slot]
        .commands
        .submit(&[], &signal)
        .expect("submit");
    let failed = renderer.runs[slot].finish_export(
        &device,
        Err(crate::VulkanError::Call(
            "handing out a sync file",
            ash::vk::Result::ERROR_TOO_MANY_OBJECTS,
        )),
    );
    assert!(failed.is_err());
    let after = renderer.runs[slot]
        .done
        .as_ref()
        .expect("replacement done semaphore")
        .semaphore;
    assert_ne!(
        after, before,
        "failed export must retire the signaled done semaphore"
    );
    renderer.runs[slot].commands.wait(None).expect("first wait");

    let reused = renderer.begin().expect("reused begin");
    assert_eq!(reused.run, slot);
    let ended = renderer.submit(reused, true).expect("reused submit");
    ended.wait(None).expect("reused wait");
    drop(renderer);
    assert_eq!(device.validation_errors(), 0);
}

#[test]
fn implicit_sync_unsupported_error_classification() {
    use rustix::io::Errno;

    assert!(super::is_implicit_sync_unsupported(&Errno::NOTTY.into()));
    assert!(super::is_implicit_sync_unsupported(
        &Errno::OPNOTSUPP.into()
    ));
    assert!(!super::is_implicit_sync_unsupported(&Errno::MFILE.into()));
    assert!(!super::is_implicit_sync_unsupported(&Errno::NOMEM.into()));
    assert!(!super::is_implicit_sync_unsupported(&Errno::BADF.into()));
}

#[test]
fn flush_idle_drains_released_dmabufs_without_another_frame() {
    use std::{io::Read, os::fd::OwnedFd, os::unix::net::UnixStream, time::Duration};

    let _lock = crate::device::test_lock();
    let device = Device::open(None, Priority::Normal, true).expect("a Vulkan device");
    let mut renderer = Renderer::new(&device).expect("a renderer");
    assert!(!renderer.has_released());

    let target = renderer
        .create_texture(ABGR, (8, 8), "idle-drain")
        .expect("a target");
    let mut frame = renderer.frame(&target, (8, 8)).expect("a frame");
    frame.solid(
        [[1.0, 0.0], [0.0, 1.0], [0.0, 0.0]],
        &[[0.0, 0.0, 8.0, 8.0]],
        [1.0; 4],
        false,
    );
    let ended = frame.finish().expect("frame submitted");

    let mut readers = Vec::new();
    for _ in 0..4 {
        let (reader, writer) = UnixStream::pair().expect("socket pair");
        reader
            .set_read_timeout(Some(Duration::from_secs(2)))
            .expect("read timeout");
        readers.push(reader);
        drop(crate::image::test_released_placeholder(
            &device,
            &renderer.released,
            OwnedFd::from(writer),
        ));
    }

    renderer.flush().expect("active flush");
    assert!(renderer.has_released());

    ended.wait(None).expect("frame finished");
    renderer.flush_idle();
    assert!(!renderer.has_released());
    assert!(!renderer.running());

    for mut reader in readers {
        let mut buf = [0u8; 1];
        assert_eq!(reader.read(&mut buf).expect("read eof"), 0);
    }
    drop(renderer);
    assert_eq!(device.validation_errors(), 0);
}

#[test]
fn own_render_and_sample_barriers_use_narrow_stages_and_skip_redundant_reads() {
    use ash::vk;

    let _lock = crate::device::test_lock();
    let device = Device::open(None, Priority::Normal, true).expect("a Vulkan device");
    let mut renderer = Renderer::new(&device).expect("a renderer");
    let texture = renderer
        .create_texture(ABGR, (16, 16), "narrow-barrier")
        .expect("a texture");
    let mut recording = renderer.begin().expect("recording");

    let to_target = super::before(&mut recording, &texture, super::Use::Target)
        .expect("undefined -> target barrier");
    assert_eq!(to_target.old_layout, vk::ImageLayout::UNDEFINED);
    assert_eq!(
        to_target.new_layout,
        vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL
    );
    assert_eq!(to_target.src_stage_mask, vk::PipelineStageFlags2::NONE);
    assert_eq!(to_target.src_access_mask, vk::AccessFlags2::NONE);
    assert_eq!(
        to_target.dst_stage_mask,
        vk::PipelineStageFlags2::COLOR_ATTACHMENT_OUTPUT
    );
    assert_eq!(
        to_target.dst_access_mask,
        vk::AccessFlags2::COLOR_ATTACHMENT_READ | vk::AccessFlags2::COLOR_ATTACHMENT_WRITE
    );

    let to_sampled = super::before(&mut recording, &texture, super::Use::Sampled)
        .expect("target -> sampled barrier");
    assert_eq!(
        to_sampled.old_layout,
        vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL
    );
    assert_eq!(
        to_sampled.new_layout,
        vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL
    );
    assert_eq!(
        to_sampled.src_stage_mask,
        vk::PipelineStageFlags2::COLOR_ATTACHMENT_OUTPUT
    );
    assert_eq!(
        to_sampled.src_access_mask,
        vk::AccessFlags2::COLOR_ATTACHMENT_WRITE
    );
    assert_eq!(
        to_sampled.dst_stage_mask,
        vk::PipelineStageFlags2::FRAGMENT_SHADER
    );
    assert_eq!(
        to_sampled.dst_access_mask,
        vk::AccessFlags2::SHADER_SAMPLED_READ
    );

    assert!(
        super::before(&mut recording, &texture, super::Use::Sampled).is_none(),
        "Sampled -> Sampled must not emit a redundant barrier"
    );

    let war_target = super::before(&mut recording, &texture, super::Use::Target)
        .expect("sampled -> target barrier");
    assert_eq!(
        war_target.old_layout,
        vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL
    );
    assert_eq!(
        war_target.src_stage_mask,
        vk::PipelineStageFlags2::FRAGMENT_SHADER
    );
    assert_eq!(war_target.src_access_mask, vk::AccessFlags2::NONE);

    let _ = super::before(&mut recording, &texture, super::Use::Sampled);
    let discard = super::before(&mut recording, &texture, super::Use::TargetDiscard)
        .expect("sampled -> target discard barrier");
    assert_eq!(discard.old_layout, vk::ImageLayout::UNDEFINED);
    assert_eq!(
        discard.src_stage_mask,
        vk::PipelineStageFlags2::FRAGMENT_SHADER
    );
    assert_eq!(discard.src_access_mask, vk::AccessFlags2::NONE);
    assert_eq!(
        discard.dst_access_mask,
        vk::AccessFlags2::COLOR_ATTACHMENT_WRITE
    );

    renderer.abandon(recording);
    let super::Storage::Own(image) = &texture.0.storage else {
        panic!("expected owned image");
    };
    assert_eq!(image.layout.state(), super::ImageState::Undefined);
    drop(renderer);
    assert_eq!(device.validation_errors(), 0);
}

#[test]
fn own_transfer_barriers_use_narrow_stages_and_skip_redundant_reads() {
    use ash::vk;

    let _lock = crate::device::test_lock();
    let device = Device::open(None, Priority::Normal, true).expect("a Vulkan device");
    let mut renderer = Renderer::new(&device).expect("a renderer");
    let texture = renderer
        .create_texture(ABGR, (16, 16), "narrow-transfer")
        .expect("a texture");
    let mut recording = renderer.begin().expect("recording");

    let _ = super::before(&mut recording, &texture, super::Use::Target);
    let to_src = super::before(&mut recording, &texture, super::Use::CopySource)
        .expect("target -> copy source barrier");
    assert_eq!(
        to_src.src_stage_mask,
        vk::PipelineStageFlags2::COLOR_ATTACHMENT_OUTPUT
    );
    assert_eq!(
        to_src.src_access_mask,
        vk::AccessFlags2::COLOR_ATTACHMENT_WRITE
    );
    assert_eq!(to_src.dst_stage_mask, vk::PipelineStageFlags2::ALL_TRANSFER);
    assert_eq!(to_src.dst_access_mask, vk::AccessFlags2::TRANSFER_READ);
    assert!(
        super::before(&mut recording, &texture, super::Use::CopySource).is_none(),
        "CopySource -> CopySource must not emit a redundant barrier"
    );

    let to_dst = super::before(&mut recording, &texture, super::Use::CopyTarget)
        .expect("copy source -> copy target barrier");
    assert_eq!(to_dst.src_stage_mask, vk::PipelineStageFlags2::ALL_TRANSFER);
    assert_eq!(to_dst.src_access_mask, vk::AccessFlags2::NONE);
    assert_eq!(to_dst.dst_access_mask, vk::AccessFlags2::TRANSFER_WRITE);

    let dst_waw = super::before(&mut recording, &texture, super::Use::CopyTarget)
        .expect("copy target -> copy target WAW barrier");
    assert_eq!(dst_waw.src_access_mask, vk::AccessFlags2::TRANSFER_WRITE);
    assert_eq!(dst_waw.dst_access_mask, vk::AccessFlags2::TRANSFER_WRITE);

    let upload_to_sampled = super::before(&mut recording, &texture, super::Use::Sampled)
        .expect("copy target -> sampled barrier");
    assert_eq!(
        upload_to_sampled.src_stage_mask,
        vk::PipelineStageFlags2::ALL_TRANSFER
    );
    assert_eq!(
        upload_to_sampled.src_access_mask,
        vk::AccessFlags2::TRANSFER_WRITE
    );
    assert_eq!(
        upload_to_sampled.dst_stage_mask,
        vk::PipelineStageFlags2::FRAGMENT_SHADER
    );

    renderer.abandon(recording);
    drop(renderer);
    assert_eq!(device.validation_errors(), 0);
}

#[test]
fn shared_dmabuf_always_emits_acquire_and_release_barriers() {
    use std::{os::fd::OwnedFd, os::unix::net::UnixStream};

    use ash::vk;

    let _lock = crate::device::test_lock();
    let device = Device::open(None, Priority::Normal, true).expect("a Vulkan device");
    let mut renderer = Renderer::new(&device).expect("a renderer");
    let (_reader, writer) = UnixStream::pair().expect("socket pair");
    let image =
        crate::image::test_released_placeholder(&device, &renderer.released, OwnedFd::from(writer));
    let shared = super::Texture(Arc::new(super::TextureInner {
        counted: renderer.held.count("shared test", 0),
        storage: super::Storage::Shared { image },
        y_inverted: false,
    }));
    let mut recording = renderer.begin().expect("recording");

    let first =
        super::before(&mut recording, &shared, super::Use::Sampled).expect("first shared acquire");
    assert_eq!(first.src_stage_mask, vk::PipelineStageFlags2::ALL_COMMANDS);
    assert_eq!(
        first.dst_stage_mask,
        vk::PipelineStageFlags2::FRAGMENT_SHADER
    );
    assert_eq!(first.old_layout, vk::ImageLayout::GENERAL);
    assert_eq!(first.src_queue_family_index, vk::QUEUE_FAMILY_FOREIGN_EXT);

    let second = super::before(&mut recording, &shared, super::Use::Sampled)
        .expect("subsequent shared acquire must not be skipped");
    assert_eq!(second.old_layout, vk::ImageLayout::GENERAL);
    assert_eq!(second.src_queue_family_index, vk::QUEUE_FAMILY_FOREIGN_EXT);

    let release = super::after(&shared, super::Use::Sampled).expect("shared release");
    assert_eq!(release.new_layout, vk::ImageLayout::GENERAL);
    assert_eq!(release.dst_queue_family_index, vk::QUEUE_FAMILY_FOREIGN_EXT);

    renderer.abandon(recording);
    drop(shared);
    renderer.flush_idle();
    drop(renderer);
    assert_eq!(device.validation_errors(), 0);
}

#[test]
fn upload_batches_groups_distinct_textures_and_splits_repeat_targets() {
    use super::recording::upload_batches;

    assert_eq!(upload_batches::<u32>(&[], |a, b| a == b), Vec::new());
    assert_eq!(upload_batches(&[1_u32, 2, 3], |a, b| a == b), vec![0..3]);
    assert_eq!(
        upload_batches(&[1_u32, 2, 1, 3], |a, b| a == b),
        vec![0..2, 2..4]
    );
    assert_eq!(
        upload_batches(&[1_u32, 1, 1], |a, b| a == b),
        vec![0..1, 1..2, 2..3]
    );
    assert_eq!(
        upload_batches(&[1_u32, 2, 3, 2, 1], |a, b| a == b),
        vec![0..3, 3..5]
    );
}

#[test]
fn renderer_drop_does_not_race_concurrent_queue_submits() {
    use std::sync::atomic::{AtomicBool, Ordering};

    let _lock = crate::device::test_lock();
    let device = Device::open(None, Priority::Normal, true).expect("a Vulkan device");
    let stop = Arc::new(AtomicBool::new(false));
    let worker_stop = Arc::clone(&stop);
    let worker_device = Arc::clone(&device);
    let worker = std::thread::spawn(move || {
        let timeline = crate::Timeline::new(&worker_device).expect("worker timeline");
        let commands =
            crate::Commands::new(&worker_device, worker_device.graphics, &timeline).expect("cmds");
        while !worker_stop.load(Ordering::Relaxed) {
            commands.begin().expect("begin");
            commands.submit(&[], &[]).expect("submit");
            commands.wait(None).expect("wait");
        }
    });

    for _ in 0..24 {
        let mut renderer = Renderer::new(&device).expect("a renderer");
        let target = renderer
            .create_texture(ABGR, (8, 8), "drop-race")
            .expect("a target");
        let mut frame = renderer.frame(&target, (8, 8)).expect("a frame");
        frame.solid(
            [[1.0, 0.0], [0.0, 1.0], [0.0, 0.0]],
            &[[0.0, 0.0, 8.0, 8.0]],
            [0.5; 4],
            false,
        );
        frame.finish().expect("finish");
        renderer.flush().expect("flush");
        drop(renderer);
    }

    stop.store(true, Ordering::Relaxed);
    worker.join().expect("worker joined");
    assert_eq!(device.validation_errors(), 0);
}

#[test]
fn split_effect_defers_conversion_until_finish() {
    const R8: u32 = u32::from_le_bytes(*b"R8  ");
    const GR88: u32 = u32::from_le_bytes(*b"GR88");
    const NV12: u32 = u32::from_le_bytes(*b"NV12");
    const TEST_TEX: crate::Shader = crate::Shader {
        name: "test-split-effect",
        spirv: include_bytes!("../../shaders/texture.frag.spv"),
        sampled: true,
        second: false,
        params: 0,
    };

    let _lock = crate::device::test_lock();
    let device = Device::open(None, Priority::Normal, true).expect("a Vulkan device");
    let mut renderer = Renderer::new(&device).expect("a renderer");
    renderer.register(&TEST_TEX).expect("register shader");
    let luma = renderer
        .create_texture(R8, (8, 8), "split-luma")
        .expect("luma");
    let chroma = renderer
        .create_texture(GR88, (4, 4), "split-chroma")
        .expect("chroma");
    let split = super::Texture(Arc::new(super::TextureInner {
        counted: renderer.held.count("split test", 0),
        storage: super::Storage::Split {
            format: crate::format_of(NV12).expect("NV12 format"),
            luma,
            chroma,
            block: [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0],
        },
        y_inverted: false,
    }));
    let target = renderer
        .create_texture(ABGR, (8, 8), "split-target")
        .expect("target");
    let standard = crate::Standard {
        matrix: [[2.0 / 8.0, 0.0], [0.0, 2.0 / 8.0], [-1.0, -1.0]],
        tex_matrix: [[1.0 / 8.0, 0.0], [0.0, 1.0 / 8.0], [0.0, 0.0]],
        alpha: 1.0,
        ..crate::Standard::default()
    };

    // Recording an effect on a split YUV texture and dropping Frame without
    // finishing must not record or submit any GPU work.
    {
        let mut frame = renderer.frame(&target, (8, 8)).expect("dropped frame");
        frame
            .effect(
                &TEST_TEX,
                &(),
                Some(&split),
                standard,
                &[[0.0, 0.0, 8.0, 8.0]],
                false,
            )
            .expect("effect recorded");
    }
    assert!(
        renderer.open.is_none(),
        "dropping an unfinished Frame must not leave a recorded split pass open"
    );
    assert_eq!(
        renderer.timeline.last(),
        0,
        "dropping an unfinished Frame must not submit GPU work"
    );

    // Finishing the frame executes the deferred split conversion and effect cleanly.
    let mut frame = renderer.frame(&target, (8, 8)).expect("finished frame");
    frame
        .effect(
            &TEST_TEX,
            &(),
            Some(&split),
            standard,
            &[[0.0, 0.0, 8.0, 8.0]],
            false,
        )
        .expect("effect recorded");
    frame.finish().expect("finish");
    renderer.flush().expect("flush");
    drop(renderer);
    assert_eq!(device.validation_errors(), 0);
}

#[test]
fn stager_rejects_yuv_undersized_stride_and_overflow() {
    let _lock = crate::device::test_lock();
    let device = Device::open(None, Priority::Normal, true).expect("a Vulkan device");
    let renderer = Renderer::new(&device).expect("a renderer");
    let stager = renderer.stager();
    let whole = super::Region {
        x: 0,
        y: 0,
        width: 16,
        height: 16,
    };
    let buf = vec![0_u8; 16 * 16 * 4];

    let mut yuv_slice = buf.as_slice();
    let yuv = stager.stage(
        &mut yuv_slice,
        u32::from_le_bytes(*b"NV12"),
        (16, 16),
        32,
        &[whole],
    );
    assert!(
        matches!(yuv, Err(crate::VulkanError::Format(_))),
        "staging multi-planar YUV must fail with Format error, got {yuv:?}"
    );

    let mut short_stride = buf.as_slice();
    let narrow = stager.stage(&mut short_stride, ABGR, (16, 16), 4, &[whole]);
    assert!(
        matches!(narrow, Err(crate::VulkanError::Misuse(_))),
        "staging stride narrower than width*bpp must fail with Misuse, got {narrow:?}"
    );

    let mut huge_slice = buf.as_slice();
    let huge = stager.stage(
        &mut huge_slice,
        ABGR,
        (u32::MAX, u32::MAX),
        usize::MAX,
        &[super::Region {
            x: 0,
            y: 0,
            width: u32::MAX,
            height: u32::MAX,
        }],
    );
    assert!(
        matches!(huge, Err(crate::VulkanError::Misuse(_))),
        "overflowing staging dimensions/stride must fail cleanly, got {huge:?}"
    );
    assert_eq!(device.validation_errors(), 0);
}

#[test]
fn import_dmabuf_rejects_zero_and_undersized_linear_stride() {
    use std::os::fd::AsFd;

    let Some(device) = crate::commands::open_gpu_device() else {
        return;
    };
    let mut renderer = Renderer::new(&device).expect("a renderer");
    // SAFETY: no texture is reused.
    let (_tex, exported) = unsafe {
        renderer
            .export_dmabuf(ABGR, (16, 16), &[super::LINEAR], None)
            .expect("exported linear dmabuf")
    };

    for bad_stride in [0_u32, 1_u32, 16 * 4 - 1] {
        let plane = crate::Plane {
            fd: exported.file.as_fd(),
            offset: 0,
            stride: bad_stride,
        };
        let dmabuf = crate::Dmabuf {
            width: 16,
            height: 16,
            fourcc: ABGR,
            modifier: super::LINEAR,
            planes: &[plane],
            encoding: crate::Encoding::default(),
        };
        let imported = renderer.import_dmabuf(&dmabuf, false, false);
        assert!(
            matches!(imported, Err(crate::VulkanError::Misuse(_))),
            "linear dmabuf with stride={bad_stride} must be rejected with Misuse, got {imported:?}"
        );
    }
    drop(renderer);
    assert_eq!(device.validation_errors(), 0);
}

#[test]
fn abandon_restores_fresh_on_exported_shared_texture() {
    use ash::vk;

    let Some(device) = crate::commands::open_gpu_device() else {
        return;
    };
    let mut renderer = Renderer::new(&device).expect("a renderer");
    // SAFETY: no texture is reused.
    let (shared, _exported) = unsafe {
        renderer
            .export_dmabuf(ABGR, (8, 8), &[super::LINEAR], None)
            .expect("exported dmabuf")
    };

    let mut rec1 = renderer.begin().expect("first recording");
    let first = super::before(&mut rec1, &shared, super::Use::Target).expect("first acquire");
    assert_eq!(first.old_layout, vk::ImageLayout::UNDEFINED);
    renderer.abandon(rec1);

    let mut rec2 = renderer.begin().expect("second recording");
    let after_abandon =
        super::before(&mut rec2, &shared, super::Use::Target).expect("acquire after abandon");
    assert_eq!(
        after_abandon.old_layout,
        vk::ImageLayout::UNDEFINED,
        "abandon() must restore Imported::fresh so retry starts from UNDEFINED"
    );
    renderer.abandon(rec2);
    drop(shared);
    renderer.flush_idle();
    drop(renderer);
    assert_eq!(device.validation_errors(), 0);
}

#[test]
fn pipelines_get_populates_ycbcr_conversion_layout() {
    use ash::vk;

    let _lock = crate::device::test_lock();
    let device = Device::open(None, Priority::Normal, true).expect("a Vulkan device");
    if !device.ycbcr {
        return;
    }
    let renderer = Renderer::new(&device).expect("a renderer");
    let ycbcr = crate::image::Ycbcr {
        format: vk::Format::G8_B8R8_2PLANE_420_UNORM,
        encoding: crate::Encoding::default(),
        linear: false,
        midpoint: false,
    };

    renderer
        .pipelines
        .get(
            crate::pipeline::Fragment::Texture,
            vk::Format::R8G8B8A8_UNORM,
            false,
            Some(ycbcr),
        )
        .expect("pipeline with uncached ycbcr");
    assert!(
        renderer.pipelines.has_conversion(ycbcr),
        "Pipelines::get must create the YCbCr conversion instead of falling back to self.layout"
    );
    assert_ne!(
        renderer
            .pipelines
            .layout_for(Some(ycbcr))
            .expect("ycbcr layout"),
        renderer.pipelines.layout_for(None).expect("base layout"),
    );
    assert_eq!(device.validation_errors(), 0);
}

#[test]
fn disabling_gpu_timing_skips_query_pools_and_never_accumulates_finished() {
    let _lock = crate::device::test_lock();
    let device = Device::open(None, Priority::Normal, true).expect("a Vulkan device");
    let mut renderer = Renderer::new(&device).expect("a renderer");
    renderer.time_gpu(false);
    let target = renderer
        .create_texture(ABGR, (8, 8), "untimed-target")
        .expect("a target");

    for _ in 0..8 {
        let mut frame = renderer.frame(&target, (8, 8)).expect("a frame");
        frame.solid(
            [[1.0, 0.0], [0.0, 1.0], [0.0, 0.0]],
            &[[0.0, 0.0, 8.0, 8.0]],
            [0.25, 0.5, 0.75, 1.0],
            false,
        );
        let ended = frame.finish().expect("finish");
        renderer.flush().expect("flush");
        ended.wait(None).expect("wait");
    }

    assert!(
        renderer.runs.iter().all(|run| !run.commands.has_timer()),
        "untimed runs must not allocate timestamp query pools"
    );
    assert!(renderer.finished.is_empty());
    assert!(renderer.take_gpu_runs().is_none());
    assert!(renderer.take_gpu_time().is_none());

    // Re-enabling GPU timing lazily creates query pools and bounds `finished`.
    renderer.time_gpu(true);
    let cap = super::recording::MAX_FINISHED_RUNS;
    for _ in 0..(cap + 12) {
        let mut frame = renderer.frame(&target, (8, 8)).expect("a frame");
        frame.solid(
            [[1.0, 0.0], [0.0, 1.0], [0.0, 0.0]],
            &[[0.0, 0.0, 8.0, 8.0]],
            [0.5; 4],
            false,
        );
        let ended = frame.finish().expect("finish");
        renderer.flush().expect("flush");
        ended.wait(None).expect("wait");
    }
    assert!(renderer.finished.len() <= cap);
    if device.timestamp_period.is_some() {
        let drained = renderer.take_gpu_runs().expect("timed runs");
        assert!(!drained.is_empty());
        assert!(drained.len() <= cap);
        assert!(renderer.finished.is_empty());
    }
    drop(renderer);
    assert_eq!(device.validation_errors(), 0);
}

#[test]
fn explicit_target_sync_skips_implicit_dmabuf_ioctls_and_exports_sync_file() {
    let Some(device) = crate::commands::open_gpu_device() else {
        return;
    };
    let mut renderer = Renderer::new(&device).expect("a renderer");
    assert!(renderer.implicit_sync);

    // Replace the exported dmabuf fd with `/dev/null` (ENOTTY on implicit sync);
    // explicit_target_sync must skip implicit ioctls on the target so implicit_sync
    // remains enabled while still submitting immediately and returning a sync file.
    let target = shared_texture_with_fd(
        &mut renderer,
        rustix::fs::OFlags::RDONLY | rustix::fs::OFlags::CLOEXEC,
    );
    let mut frame = renderer.frame(&target, (8, 8)).expect("a frame");
    frame.explicit_target_sync();
    frame.solid(
        [[1.0, 0.0], [0.0, 1.0], [0.0, 0.0]],
        &[[0.0, 0.0, 8.0, 8.0]],
        [0.0, 1.0, 0.0, 1.0],
        false,
    );
    let ended = frame.finish().expect("explicitly synced frame submits");
    assert!(
        renderer.implicit_sync,
        "explicit_target_sync must not issue implicit dmabuf sync ioctls on the target"
    );
    assert!(
        ended.sync_file().is_some(),
        "explicit_target_sync must still export a completion sync file"
    );
    ended.wait(None).expect("wait");
    drop(target);
    renderer.flush_idle();
    drop(renderer);
    assert_eq!(device.validation_errors(), 0);
}

#[test]
fn heap_defers_trim_frees_past_begin_and_paces_one_per_flush() {
    let _lock = crate::device::test_lock();
    let device = Device::open(None, Priority::Normal, true).expect("a Vulkan device");
    let mut renderer = Renderer::new(&device).expect("a renderer");

    // Exceed the 64 MiB spare heap cap with >4 MiB textures (16 MiB blocks each)
    // so trim_empty queues at least 2 blocks into pending_free instead of freeing
    // inside Drop.
    let burst: Vec<_> = (0..6)
        .map(|_| {
            renderer
                .create_texture(ABGR, (2560, 1440), "deferred-trim")
                .expect("large texture")
        })
        .collect();
    drop(burst);

    assert!(
        renderer.has_released(),
        "trimmed heap blocks must queue for post-submit free instead of freeing in Drop"
    );

    // Recording a frame (begin) must not drain pending frees before submit.
    let target = renderer
        .create_texture(ABGR, (8, 8), "deferred-target")
        .expect("target");
    let recording = renderer.begin().expect("begin");
    assert!(
        renderer.has_released(),
        "begin() must not free deferred heap blocks before submit"
    );
    renderer.abandon(recording);

    // Active flush frees one pending block per frame, leaving the rest queued.
    renderer.flush().expect("first post-submit flush");
    assert!(
        renderer.has_released(),
        "a single active flush must free at most one pending heap block"
    );

    // Idle flush drains all remaining deferred heap frees at once.
    renderer.flush_idle();
    assert!(
        !renderer.has_released(),
        "flush_idle() must drain remaining pending heap frees"
    );
    drop(target);
    drop(renderer);
    assert_eq!(device.validation_errors(), 0);
}

#[test]
fn heap_free_one_skips_reserved_shared_block_to_reclaim_newer_expired_large_block() {
    use std::time::{Duration, Instant};

    let _lock = crate::device::test_lock();
    let device = Device::open(None, Priority::Normal, true).expect("a Vulkan device");
    let mut renderer = Renderer::new(&device).expect("a renderer");
    let reserve = 4 << 20;
    assert!(renderer.warm_shared_block(reserve).expect("warm reserve"));
    let large = renderer
        .create_texture(ABGR, (2560, 1440), "expired-large")
        .expect("large texture");
    drop(large);

    let after_ttl = Instant::now() + Duration::from_secs(60);
    assert!(
        renderer.heap.free_one(after_ttl),
        "free_one must skip the older reserved shared block and reclaim the expired large block"
    );
    assert_eq!(renderer.gpu_memory().1, reserve);
    drop(renderer);
    assert_eq!(device.validation_errors(), 0);
}
