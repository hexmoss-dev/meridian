use std::{fs::File, os::fd::OwnedFd, path::PathBuf};

use super::*;

fn test_device() -> Option<Device> {
    let mut cards: Vec<PathBuf> = std::fs::read_dir("/dev/dri")
        .ok()?
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| {
            path.file_name().is_some_and(|name| {
                let name = name.to_string_lossy();
                name.starts_with("card") && name[4..].chars().all(|c| c.is_ascii_digit())
            })
        })
        .collect();
    cards.sort();
    let path = cards.into_iter().next()?;
    let file = File::options().read(true).write(true).open(path).ok()?;
    Device::new(OwnedFd::from(file)).ok()
}

#[test]
fn partial_gpu_swapchain_failure_destroys_earlier_framebuffers() {
    let Some(device) = test_device() else {
        return;
    };
    let fourcc = DrmFourcc::Xrgb8888 as u32;
    let gbm = device.allocator().expect("card allocator");
    let mut first_fb = None;

    let result = Swapchain::new_gpu_slots(&device, (64, 64), fourcc, |index| {
        if index > 0 {
            return Err(KmsError::Missing("simulated slot allocation failure"));
        }
        let bo = gbm
            .create_buffer_object::<()>(
                64,
                64,
                DrmFourcc::Xrgb8888,
                BufferObjectFlags::SCANOUT | BufferObjectFlags::RENDERING,
            )
            .expect("slot 0 bo");
        let flags = match bo.modifier() {
            DrmModifier::Invalid => FbCmd2Flags::empty(),
            _ if device.caps().modifiers => FbCmd2Flags::MODIFIERS,
            _ => FbCmd2Flags::empty(),
        };
        let framebuffer = device
            .card()
            .add_planar_framebuffer(&bo, flags)
            .expect("slot 0 framebuffer");
        first_fb = Some(framebuffer);
        Ok(Slot {
            memory: Memory::Gpu(bo),
            framebuffer,
            state: State::Free,
            drawn: 0,
        })
    });

    assert!(result.is_err());
    let fb0 = first_fb.expect("slot 0 framebuffer was created");
    let leaked = device.card().get_framebuffer(fb0).is_ok();
    if leaked {
        let _ = device.card().destroy_framebuffer(fb0);
    }
    assert!(
        !leaked,
        "partial Swapchain::new failure leaked slot 0 DRM framebuffer"
    );
}

#[test]
fn write_with_zero_width_returns_ok() {
    let Some(device) = test_device() else {
        return;
    };
    let mut swapchain = Swapchain::in_memory(&device, (64, 64)).expect("in-memory swapchain");
    swapchain
        .write(0, (0, 0), 0, &[])
        .expect("zero-width write is a no-op");
}

#[test]
fn write_past_right_edge_returns_ok() {
    let Some(device) = test_device() else {
        return;
    };
    let mut swapchain = Swapchain::in_memory(&device, (64, 64)).expect("in-memory swapchain");
    swapchain
        .write(0, (10_000, 0), 4, &[0xAA; 16])
        .expect("out-of-bounds x write is a no-op");
}

#[test]
fn copy_rows_handles_empty_out_of_bounds_and_clipped_writes() {
    let mut mapping = vec![0u8; 4 * 16];
    copy_rows(&mut mapping, (4, 4), 16, (0, 0), 0, &[]);
    copy_rows(&mut mapping, (4, 4), 16, (100, 0), 2, &[0xFF; 8]);
    copy_rows(&mut mapping, (4, 4), 16, (4, 3), 2, &[0xFF; 8]);
    copy_rows(&mut mapping, (4, 4), 16, (0, 4), 2, &[0xFF; 8]);
    assert!(mapping.iter().all(|&byte| byte == 0));

    let pixels = [
        1, 2, 3, 4, 5, 6, 7, 8, 9, 9, 9, 9, 11, 12, 13, 14, 15, 16, 17, 18, 9, 9, 9, 9,
    ];
    copy_rows(&mut mapping, (4, 4), 16, (2, 1), 3, &pixels);
    assert_eq!(&mapping[16 + 8..16 + 16], &[1, 2, 3, 4, 5, 6, 7, 8]);
    assert_eq!(&mapping[32 + 8..32 + 16], &[11, 12, 13, 14, 15, 16, 17, 18]);
    assert_eq!(&mapping[0..16], &[0; 16]);
    assert_eq!(&mapping[48..64], &[0; 16]);
}

#[test]
fn plane_count_validation_rejects_zero_and_negative_error_values() {
    assert!(validated_plane_count(0).is_err());
    assert!(validated_plane_count(u32::MAX).is_err());
    assert!(validated_plane_count(i32::MAX as u32 + 1).is_err());
    assert_eq!(validated_plane_count(1).expect("single plane"), 1);
    assert_eq!(validated_plane_count(4).expect("four planes"), 4);
}

#[test]
fn single_plane_export_falls_back_to_bo_fd_when_fd_for_plane_fails() {
    let fallback_fd = OwnedFd::from(File::open("/dev/null").expect("fallback fd"));
    let planes = export_planes(
        1,
        |_| {
            Err(KmsError::Call(
                "exporting a buffer",
                std::io::Error::from_raw_os_error(libc::ENOSYS),
            ))
        },
        || {
            Ok(Plane {
                fd: fallback_fd,
                offset: 0,
                stride: 256,
            })
        },
    )
    .expect("single-plane fallback succeeds");
    assert_eq!(planes.len(), 1);
    assert_eq!(planes[0].offset, 0);
    assert_eq!(planes[0].stride, 256);

    let multi = export_planes(
        2,
        |_| {
            Err(KmsError::Call(
                "exporting a buffer",
                std::io::Error::from_raw_os_error(libc::ENOSYS),
            ))
        },
        || unreachable!("multi-plane buffers must not use single-plane fallback"),
    );
    assert!(multi.is_err());
}
