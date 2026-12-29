use std::{os::unix::net::UnixStream, sync::Arc};

use meridian_kms::{
    MOD_LINEAR, Prop, Props,
    drm::control::{PlaneType, from_u32, property},
};
use meridian_vulkan::{Encoding, Matrix};
use wayland_server::protocol::wl_buffer::WlBuffer;

use super::*;
use crate::{
    backend::tty::overlay::AssignedZpos,
    dmabuf::{Dmabuf, DmabufPlane},
    geometry::{Buffer, Size},
};

const XR24: u32 = u32::from_le_bytes(*b"XR24");
const NV12: u32 = u32::from_le_bytes(*b"NV12");
const COMPRESSED_MOD: u64 = 0x0200_0000_0096_bb02;

struct TestDisplay;

impl wayland_server::Dispatch<WlBuffer, ()> for TestDisplay {
    fn request(
        _: &mut Self,
        _: &wayland_server::Client,
        _: &WlBuffer,
        _: wayland_server::protocol::wl_buffer::Request,
        (): &(),
        _: &wayland_server::DisplayHandle,
        _: &mut wayland_server::DataInit<'_, Self>,
    ) {
    }
}

fn test_client_buffer(
    format: Format,
    encoding: Encoding,
) -> (
    wayland_server::Display<TestDisplay>,
    UnixStream,
    ClientBuffer,
) {
    let display = wayland_server::Display::<TestDisplay>::new().expect("display");
    let mut handle = display.handle();
    let (server_end, client_end) = UnixStream::pair().expect("socket pair");
    let client = handle
        .insert_client(server_end, Arc::new(crate::state::ClientState::default()))
        .expect("insert client");
    let buffer = client
        .create_resource::<WlBuffer, (), TestDisplay>(&handle, 1, ())
        .expect("wl_buffer");
    let fd =
        rustix::fs::memfd_create(c"overlay-test", rustix::fs::MemfdFlags::CLOEXEC).expect("memfd");
    let dmabuf = Dmabuf::new(
        Size::<i32, Buffer>::from((64, 64)),
        format,
        false,
        vec![DmabufPlane {
            fd,
            offset: 0,
            stride: 256,
        }],
    )
    .expect("dmabuf");
    let mut held = ClientBuffer::of(buffer, dmabuf);
    held.encoding = encoding;
    (display, client_end, held)
}

fn overlay_plane(handle: u32, mut formats: Vec<Format>, props: Props) -> Overlay {
    formats.sort_unstable();
    let plane = Plane {
        handle: from_u32(handle).expect("plane handle"),
        kind: PlaneType::Overlay,
        possible_crtcs: 1,
        crtc: None,
        framebuffer: None,
        formats,
        async_formats: None,
        props,
    };
    Overlay::new(plane, AssignedZpos::Inherited)
}

fn unsupported_yuv_props() -> Props {
    Props::from(vec![
        Prop {
            name: "COLOR_ENCODING".to_owned(),
            handle: from_u32(10).expect("prop handle"),
            value: 0,
            kind: property::ValueType::Unknown,
            mutable: true,
        },
        Prop {
            name: "COLOR_RANGE".to_owned(),
            handle: from_u32(11).expect("prop handle"),
            value: 0,
            kind: property::ValueType::Unknown,
            mutable: true,
        },
    ])
}

#[test]
fn fits_rejects_buffer_with_modifier_no_overlay_plane_takes() {
    let linear_xr24 = Format {
        fourcc: XR24,
        modifier: MOD_LINEAR,
    };
    let compressed_xr24 = Format {
        fourcc: XR24,
        modifier: COMPRESSED_MOD,
    };
    let overlays = [overlay_plane(1, vec![linear_xr24], Props::default())];
    let (_display, _client, held) = test_client_buffer(compressed_xr24, Encoding::default());

    assert!(
        !any_overlay_fits(&overlays, compressed_xr24, false, &held),
        "buffer with unsupported modifier must be rejected before framebuffer creation"
    );
}

#[test]
fn fits_accepts_yuv_buffer_when_any_heterogeneous_overlay_plane_supports_it() {
    let linear_xr24 = Format {
        fourcc: XR24,
        modifier: MOD_LINEAR,
    };
    let linear_nv12 = Format {
        fourcc: NV12,
        modifier: MOD_LINEAR,
    };
    let bt601_limited = Encoding {
        matrix: Matrix::Bt601,
        full_range: false,
    };
    let overlays = [
        overlay_plane(1, vec![linear_xr24], unsupported_yuv_props()),
        overlay_plane(2, vec![linear_nv12], Props::default()),
    ];
    let (_display, _client, held) = test_client_buffer(linear_nv12, bt601_limited);

    assert!(
        any_overlay_fits(&overlays, linear_nv12, true, &held),
        "heterogeneous overlay set with one YUV-capable plane must accept YUV candidate"
    );
}

#[test]
fn choose_overlay_routes_yuv_buffer_only_to_yuv_capable_plane() {
    let linear_nv12 = Format {
        fourcc: NV12,
        modifier: MOD_LINEAR,
    };
    let bt601_limited = Encoding {
        matrix: Matrix::Bt601,
        full_range: false,
    };
    let overlays = [
        overlay_plane(1, vec![linear_nv12], unsupported_yuv_props()),
        overlay_plane(2, vec![linear_nv12], Props::default()),
    ];
    let (_display, _client, held) = test_client_buffer(linear_nv12, bt601_limited);
    let id = Id::new();

    assert_eq!(
        choose_overlay(&overlays, id, &[id], linear_nv12, true, &held),
        Some(1),
        "YUV buffer must bind only to a plane whose color encoding matches"
    );
}

#[test]
fn hollow_inner_rim_does_not_block_interior_overlay_promotion() {
    use meridian_renderer::rounded::{Radii, RoundedRect};

    let frame = Rectangle::new((100.0, 100.0).into(), (600.0, 400.0).into());
    let inner_rim = RoundedRect::new(Id::new(), frame, [1.0; 4], Radii::all(15.0), 1.0)
        .hollowed([1.0; 4])
        .element(crate::geometry::Scale::from(1.0));
    assert!(inner_rim.hole.is_some());

    // Video subsurface strictly inside the floating window's hollow interior
    // is not occluded by `inner_rim`.
    let interior_video = Rectangle::new((140, 140).into(), (500, 300).into());
    assert!(!element_overlaps_overlay(&inner_rim, interior_video));

    // A subsurface extending to the rounded window edge overlaps the rim.
    let edge_video = Rectangle::new((100, 100).into(), (600, 400).into());
    assert!(element_overlaps_overlay(&inner_rim, edge_video));

    // A non-hollow element covering the same area still blocks promotion.
    let solid = crate::scene::Element::new(
        Id::new(),
        Rectangle::new((100, 100).into(), (600, 400).into()),
        Draw::Solid([0.0, 0.0, 0.0, 0.5]),
    );
    assert!(element_overlaps_overlay(&solid, interior_video));
}

#[test]
fn rotated_opaque_element_is_rejected_for_overlay_and_direct_scanout() {
    use crate::{
        backend::gpu::Gpu,
        geometry::{Point, Transform},
        renderer,
        scene::{Element, Held, Rotation},
    };

    let linear_xr24 = Format {
        fourcc: XR24,
        modifier: MOD_LINEAR,
    };
    let (_display, _client, held) = test_client_buffer(linear_xr24, Encoding::default());
    let mut gpu = Gpu::any().expect("GPU");
    let texture = renderer::texture(&mut gpu.renderer, "rotated-overlay", (64, 64)).expect("tex");
    let whole = Rectangle::from_size(Size::from((64, 64)));
    let mut element = Element::new(
        Id::new(),
        whole,
        Draw::Texture(Sampled {
            image: texture,
            src: Rectangle::from_size((64.0, 64.0).into()),
            transform: Transform::Normal,
            content: None,
        }),
    );
    element.held = Some(Held::new(held));

    assert!(
        overlay_element_eligible(&element, whole, Transform::Normal).is_some(),
        "upright opaque XR24 client buffer must be eligible for overlay plane"
    );
    assert!(
        super::super::direct::direct_element_eligible(&element, whole, Transform::Normal).is_some(),
        "upright opaque XR24 client buffer must be eligible for direct scanout"
    );

    element.set_rotation(Rotation::new(
        2.0_f32.to_radians(),
        Point::from((32.0, 32.0)),
    ));
    assert!(
        overlay_element_eligible(&element, whole, Transform::Normal).is_none(),
        "rotated opaque element must never promote to an upright KMS overlay plane"
    );
    assert!(
        super::super::direct::direct_element_eligible(&element, whole, Transform::Normal).is_none(),
        "rotated opaque element must never promote to direct scanout"
    );
}
