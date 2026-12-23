use std::os::fd::AsFd;

use super::{ColorEncoding, Dmabuf, DmabufPlane, validate_dmabuf_planes};

#[test]
fn dmabuf_plane_validation_enforces_bounds_and_accepts_multiplane_nv12() {
    let fd = rustix::fs::memfd_create("nv12-test", rustix::fs::MemfdFlags::CLOEXEC).unwrap();
    let one = DmabufPlane {
        fd: fd.as_fd(),
        offset: 0,
        stride: 64,
    };
    let two = [
        one,
        DmabufPlane {
            fd: fd.as_fd(),
            offset: 64 * 32,
            stride: 64,
        },
    ];
    let five = [one, one, one, one, one];

    let valid = Dmabuf {
        width: 64,
        height: 32,
        fourcc: drm_fourcc::DrmFourcc::Nv12 as u32,
        modifier: 0,
        planes: &two,
        encoding: ColorEncoding::FULL_BT601,
    };
    assert!(validate_dmabuf_planes(valid).is_ok());

    let empty_planes = Dmabuf {
        planes: &[],
        ..valid
    };
    assert!(validate_dmabuf_planes(empty_planes).is_err());

    let too_many_planes = Dmabuf {
        planes: &five,
        ..valid
    };
    assert!(validate_dmabuf_planes(too_many_planes).is_err());

    let zero_size = Dmabuf { width: 0, ..valid };
    assert!(validate_dmabuf_planes(zero_size).is_err());
}
