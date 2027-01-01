use crate::{
    handlers::tests::{headless_state, spawn_shm_window, turn_until},
    outputs::Mode,
};

#[test]
fn gpu_snapshot_uses_window_output_scale_not_largest_scale() {
    let (mut event_loop, mut state) = headless_state(2, (640, 480), false);
    state.shell.outputs[0].change_current_state(
        Some(Mode {
            size: (640, 480).into(),
            refresh: 60_000,
        }),
        None,
        Some(1.0),
        Some((0, 0).into()),
    );
    state.shell.outputs[1].change_current_state(
        Some(Mode {
            size: (1280, 960).into(),
            refresh: 60_000,
        }),
        None,
        Some(2.0),
        Some((640, 0).into()),
    );

    let _client = spawn_shm_window(&mut state, (200, 150), None, 0xFF30_60C0);
    turn_until(&mut state, &mut event_loop, |state| {
        state
            .shell
            .windows
            .first()
            .is_some_and(|window| window.mapped)
    });

    let id = state.shell.windows[0].id;
    state.move_to(id, (100, 100).into());
    let snap_1x = state
        .backend
        .gpu_mut()
        .snapshot(&mut state.shell, id)
        .expect("1x snapshot");
    let expected_1x = (
        snap_1x.area().size.w.cast_unsigned(),
        snap_1x.area().size.h.cast_unsigned(),
    );
    assert_eq!(
        snap_1x.texture().size(),
        expected_1x,
        "snapshot on 1x output must allocate 1x texture, not 2x largest_scale"
    );

    state.move_to(id, (700, 100).into());
    let snap_2x = state
        .backend
        .gpu_mut()
        .snapshot(&mut state.shell, id)
        .expect("2x snapshot");
    assert_eq!(
        snap_2x.texture().size(),
        (expected_1x.0 * 2, expected_1x.1 * 2),
        "snapshot on 2x output must allocate 2x texture"
    );
}

#[test]
fn picture_from_snapshot_crops_shadow_margin_and_keeps_titlebar_and_content() {
    let (mut event_loop, mut state) = headless_state(1, (800, 600), false);
    let _client = spawn_shm_window(&mut state, (300, 200), None, 0xFF30_60C0);
    turn_until(&mut state, &mut event_loop, |state| {
        state
            .shell
            .windows
            .first()
            .is_some_and(|window| window.mapped)
    });

    let id = state.shell.windows[0].id;
    state.shell.window_mut(id).expect("window").decorated = true;
    let snapshot = state
        .backend
        .gpu_mut()
        .glazed_snapshot(&mut state.shell, id)
        .expect("glazed snapshot");
    assert!(
        snapshot.area().loc.x < 0 && snapshot.area().loc.y < 0,
        "floating snapshot should include a shadow margin to crop"
    );
    let readback = state
        .backend
        .gpu_mut()
        .start_picture_from_snapshot(&snapshot, (256, 200).into(), [0.18, 0.20, 0.24, 1.0])
        .expect("downsampled preview readback");
    let preview = crate::backend::Gpu::finish_readback(&readback).expect("downsampled preview");
    assert_eq!((preview.width, preview.height), (256, 200));

    let pixel = |x: u32, y: u32| -> [u8; 4] {
        let idx = ((y * preview.width + x) * 4) as usize;
        preview.pixels[idx..idx + 4].try_into().expect("rgba pixel")
    };
    let mid = pixel(preview.width / 2, preview.height / 2);
    assert_eq!(mid, [0x30, 0x60, 0xC0, 0xFF], "center pixel mismatch");
    let titlebar = pixel(preview.width / 8, 4);
    assert_eq!(
        titlebar[3], 0xFF,
        "titlebar must be opaque, not shadow margin"
    );
    assert_ne!(
        titlebar,
        [0x30, 0x60, 0xC0, 0xFF],
        "top area must show titlebar, not client body"
    );
}

#[test]
fn picture_from_snapshot_composes_behind_window_glass_panes() {
    use meridian_renderer::glass::pane::Contrast;

    use crate::{
        animation::Pose,
        geometry::{Logical, Physical, Rectangle, Size, Transform},
        render::snapshot::{BackdropPane, LampBackdrop, Snapshot},
        renderer,
        scene::{self, Draw, Element, Id},
    };

    let (_event_loop, mut state) = headless_state(1, (800, 600), false);
    let frame_logical = Rectangle::<i32, Logical>::new((100, 80).into(), (300, 200).into());
    let phys_size = Size::<i32, Physical>::from((300, 200));
    let gpu = state.backend.gpu_mut();
    let texture = renderer::texture(&mut gpu.renderer, "lamp-glass-snap", (300, 200))
        .expect("snapshot texture");
    let elements = vec![
        Element::new(
            Id::new(),
            Rectangle::new((0, 0).into(), (150, 200).into()),
            Draw::Solid([0.12 * 0.25, 0.14 * 0.25, 0.18 * 0.25, 0.25]),
        ),
        Element::new(
            Id::new(),
            Rectangle::new((150, 0).into(), (150, 200).into()),
            Draw::Solid([0.10, 0.85, 0.20, 1.0]),
        ),
    ];
    scene::draw_into(
        &mut gpu.renderer,
        &texture,
        elements,
        phys_size,
        Transform::Normal,
        [0.0; 4],
    )
    .expect("draw glass snapshot");
    let snapshot = Snapshot::for_test(
        texture,
        Pose::at(frame_logical, false),
        Rectangle::from_size(frame_logical.size),
        LampBackdrop {
            panes: vec![BackdropPane {
                rect: Rectangle::new((0.0, 0.0).into(), (150.0, 200.0).into()),
                radii: [0.0; 4],
                opacity: 1.0,
                contrast: Contrast::Dark,
                frost: 4,
            }],
            clip: Some((
                Rectangle::new((0.0, 0.0).into(), (300.0, 200.0).into()),
                [0.0; 4],
            )),
        },
    );

    let readback = gpu
        .start_picture_from_snapshot(&snapshot, (150, 100).into(), [0.18, 0.20, 0.24, 1.0])
        .expect("glass Magic Lamp snapshot must downsample without falling back");
    let preview = crate::backend::Gpu::finish_readback(&readback)
        .expect("glass Magic Lamp snapshot readback");
    assert_eq!((preview.width, preview.height), (150, 100));

    let pixel = |x: u32, y: u32| -> [u8; 4] {
        let idx = ((y * preview.width + x) * 4) as usize;
        preview.pixels[idx..idx + 4].try_into().expect("rgba pixel")
    };
    let sidebar = pixel(preview.width / 4, preview.height / 2);
    assert_eq!(
        sidebar[3], 0xFF,
        "behind_window glass pane in preview must composite over an opaque backing, got {sidebar:?}"
    );
    let page = pixel((preview.width * 3) / 4, preview.height / 2);
    assert!(
        page[1] > 180 && page[0] < 60 && page[2] < 80 && page[3] == 0xFF,
        "opaque page beside behind_window pane must stay intact, got {page:?}"
    );
}

#[test]
fn shm_10bit_and_half_float_cpu_conversions_produce_expected_rgba() {
    // A2R10G10B10: A=2 (170), R=1023 (255), G=512 (128), B=0 (0).
    let ar30 = ((2_u32 << 30) | (1023_u32 << 20) | (512_u32 << 10)).to_le_bytes();
    let mut swapped = ar30;
    super::convert_10bit_in_place(&mut swapped, true, false);
    assert_eq!(swapped, [255, 128, 0, 170]);

    // X2B10G10R10: X=0 -> opaque 255, B=1023 (255), G=0 (0), R=512 (128).
    let xb30 = ((1023_u32 << 20) | 512_u32).to_le_bytes();
    let mut opaque = xb30;
    super::convert_10bit_in_place(&mut opaque, false, true);
    assert_eq!(opaque, [128, 0, 255, 255]);

    // IEEE-754 half floats: R=1.0 (0x3c00), G=0.5 (0x3800), B=0.0 (0x0000), A=0.5 (0x3800).
    let mut raw_half = Vec::new();
    for bits in [0x3c00_u16, 0x3800, 0x0000, 0x3800] {
        raw_half.extend_from_slice(&bits.to_le_bytes());
    }
    assert_eq!(
        super::convert_half_rgba(&raw_half, false),
        [255, 128, 0, 128]
    );
    assert_eq!(
        super::convert_half_rgba(&raw_half, true),
        [255, 128, 0, 255]
    );

    // Clamping: NaN -> 0, negative -> 0, >1.0 -> 255.
    let mut clamped = Vec::new();
    for bits in [0x7e00_u16, 0xbc00, 0x4000, 0x3c00] {
        clamped.extend_from_slice(&bits.to_le_bytes());
    }
    assert_eq!(super::convert_half_rgba(&clamped, false), [0, 0, 255, 255]);
}

#[test]
fn half_to_f32_decodes_zero_subnormal_normal_infinity_and_nan() {
    assert_eq!(meridian_vulkan::half_to_f32(0x0000), 0.0);
    assert_eq!(
        meridian_vulkan::half_to_f32(0x8000).to_bits(),
        (-0.0_f32).to_bits()
    );
    assert_eq!(meridian_vulkan::half_to_f32(0x0001), 2_f32.powi(-24));
    assert_eq!(meridian_vulkan::half_to_f32(0x3c00), 1.0);
    assert_eq!(meridian_vulkan::half_to_f32(0xb800), -0.5);
    assert_eq!(meridian_vulkan::half_to_f32(0x7bff), 65504.0);
    assert_eq!(meridian_vulkan::half_to_f32(0x7c00), f32::INFINITY);
    assert_eq!(meridian_vulkan::half_to_f32(0xfc00), f32::NEG_INFINITY);
    assert!(meridian_vulkan::half_to_f32(0x7e00).is_nan());
}

#[test]
fn unpremultiply_rgba_restores_straight_channels_and_clamps_overflow() {
    let premultiplied = vec![
        0, 0, 0, 0, // transparent stays untouched
        20, 40, 60, 255, // opaque stays exact
        64, 32, 0, 128, // half-alpha un-premultiplies to straight RGBA
        200, 50, 10, 100, // channel > alpha clamps to 255
    ];
    assert_eq!(
        crate::backend::Gpu::unpremultiply_rgba(premultiplied),
        vec![
            0, 0, 0, 0, 20, 40, 60, 255, 127, 63, 0, 128, 255, 127, 25, 100,
        ]
    );
}

#[test]
fn window_readback_submits_async_copy_matching_window_frame_and_pixels() {
    let (mut event_loop, mut state) = headless_state(1, (800, 600), false);
    let _client = spawn_shm_window(&mut state, (240, 160), None, 0xFF30_60C0);
    turn_until(&mut state, &mut event_loop, |state| {
        state
            .shell
            .windows
            .first()
            .is_some_and(|window| window.mapped)
    });

    let id = state.shell.windows[0].id;
    let (readback, frame) = state
        .backend
        .gpu_mut()
        .window_readback(&mut state.shell, id)
        .expect("window readback");
    let (width, height) = readback.size();
    assert!(width >= frame.size.w.cast_unsigned());
    assert!(height >= frame.size.h.cast_unsigned());
    assert!(frame.loc.x >= 0 && frame.loc.y >= 0);

    let pixels = crate::backend::Gpu::unpremultiply_rgba(readback.rgba().expect("rgba readback"));
    let cx = (frame.loc.x + frame.size.w / 2).cast_unsigned();
    let cy = (frame.loc.y + frame.size.h / 2).cast_unsigned();
    let idx = ((cy * width + cx) * 4) as usize;
    assert_eq!(&pixels[idx..idx + 4], &[0x30, 0x60, 0xC0, 0xFF]);
}
