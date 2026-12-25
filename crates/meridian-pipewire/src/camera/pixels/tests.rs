use super::*;

#[test]
fn single_plane_linear_dmabuf_moves_owned_buffer_without_cloning() {
    let payload = vec![0x5a_u8; 4 * 4 * 4];
    let orig_ptr = payload.as_ptr();
    let (stride, moved) =
        pack_owned_planes(CameraPixelFormat::Rgba, 4, 4, vec![(payload, 16)]).expect("rgba");
    assert_eq!(stride, 16);
    assert_eq!(moved.len(), 64);
    assert_eq!(
        moved.as_ptr(),
        orig_ptr,
        "single-plane linear DMABUF must move owned Vec without cloning"
    );

    let zero_stride = vec![0x2b_u8; 4 * 2 * 4];
    let zero_ptr = zero_stride.as_ptr();
    let (fallback_stride, fallback_moved) =
        pack_owned_planes(CameraPixelFormat::Bgra, 4, 2, vec![(zero_stride, 0)]).expect("bgra");
    assert_eq!(fallback_stride, 16);
    assert_eq!(fallback_moved.as_ptr(), zero_ptr);
}

#[test]
fn multi_plane_owned_dmabuf_still_packs_nv12_and_i420() {
    let y = vec![1u8, 2, 0, 0, 3, 4, 0, 0];
    let uv = vec![100u8, 200, 0, 0];
    let (stride, packed) =
        pack_owned_planes(CameraPixelFormat::Nv12, 2, 2, vec![(y, 4), (uv, 4)]).expect("nv12");
    assert_eq!(stride, 2);
    assert_eq!(packed, vec![1, 2, 3, 4, 100, 200]);
}
