use std::{cell::Cell, rc::Rc};

use wayland_server::protocol::wl_buffer::WlBuffer;

use super::*;
use crate::geometry::{Rectangle, Transform};

#[test]
fn recovery_applies_backoff_then_falls_back_to_software_then_stops() {
    let mut recovery = Recovery::default();
    let t0 = Instant::now();

    assert_eq!(
        recovery.on_loss(t0, false),
        LossAction::RecoverNow {
            attempt: 1,
            software_only: false
        }
    );
    recovery.on_recovered();

    let mut now = t0 + Duration::from_secs(1);
    for (attempt, delay) in (2..=MAX_RECOVERIES).zip(&RECOVERY_BACKOFFS[1..]) {
        let expected_wait = now + *delay;
        assert_eq!(
            recovery.on_loss(now, false),
            LossAction::WaitUntil(expected_wait)
        );
        assert_eq!(
            recovery.on_loss(now + Duration::from_millis(1), false),
            LossAction::WaitUntil(expected_wait)
        );
        now = expected_wait;
        assert_eq!(
            recovery.on_loss(now, false),
            LossAction::RecoverNow {
                attempt,
                software_only: false
            }
        );
        recovery.on_recovered();
        now += Duration::from_millis(10);
    }

    assert_eq!(recovery.on_loss(now, false), LossAction::FallbackSoftware);
    recovery.on_recovered();

    now += Duration::from_millis(10);
    assert_eq!(
        recovery.on_loss(now, true),
        LossAction::RecoverNow {
            attempt: 1,
            software_only: true
        }
    );
    for (attempt, delay) in (2..=MAX_RECOVERIES).zip(&RECOVERY_BACKOFFS[1..]) {
        let wait = now + *delay;
        assert_eq!(recovery.on_loss(now, true), LossAction::WaitUntil(wait));
        now = wait;
        assert_eq!(
            recovery.on_loss(now, true),
            LossAction::RecoverNow {
                attempt,
                software_only: true
            }
        );
    }
    assert_eq!(recovery.on_loss(now, true), LossAction::Stop);
}

#[test]
fn recovery_window_expires_old_losses() {
    let mut recovery = Recovery::default();
    let t0 = Instant::now();
    assert_eq!(
        recovery.on_loss(t0, false),
        LossAction::RecoverNow {
            attempt: 1,
            software_only: false
        }
    );
    recovery.on_recovered();

    let later = t0 + RECOVERY_WINDOW + Duration::from_secs(1);
    assert_eq!(
        recovery.on_loss(later, false),
        LossAction::RecoverNow {
            attempt: 1,
            software_only: false
        }
    );
}

#[test]
fn failed_recovery_schedules_backoff_before_retry() {
    let mut recovery = Recovery::default();
    let t0 = Instant::now();
    assert_eq!(
        recovery.on_loss(t0, false),
        LossAction::RecoverNow {
            attempt: 1,
            software_only: false
        }
    );
    recovery.on_failure(t0);
    assert_eq!(recovery.retry_at(), Some(t0 + RECOVERY_BACKOFFS[1]));
    assert_eq!(
        recovery.on_loss(t0 + Duration::from_millis(10), false),
        LossAction::WaitUntil(t0 + RECOVERY_BACKOFFS[1])
    );
    assert_eq!(
        recovery.on_loss(t0 + RECOVERY_BACKOFFS[1], false),
        LossAction::RecoverNow {
            attempt: 2,
            software_only: false
        }
    );
}

fn test_output() -> Output {
    use crate::outputs::{Mode, PhysicalProperties, Subpixel};

    let output = Output::new(
        "HDR-TEST-1".to_owned(),
        PhysicalProperties {
            size: (0, 0).into(),
            subpixel: Subpixel::Unknown,
            make: String::new(),
            model: String::new(),
            serial_number: String::new(),
        },
    );
    let mode = Mode {
        size: (640, 480).into(),
        refresh: 60_000,
    };
    output.change_current_state(Some(mode), Some(Transform::Normal), None, None);
    output
}

fn test_shell_with_glass(now: Instant) -> Shell {
    use crate::{performance::Session, settings::Desktop};

    let mut desktop = Desktop {
        glass: true,
        ..Desktop::default()
    };
    // Full-res Gaussian clarity allocates a dynamic per-pane SDR capture backdrop.
    desktop.shell_optics.clarity = 1.0;
    desktop.look.wallpaper.primary = [1.0, 1.0, 1.0, 1.0];
    let mut shell = Shell::new(desktop);
    shell.performance.shown = true;
    shell
        .performance
        .write(&shell.typesetter, now, true, || Session {
            renderer: "test".to_owned(),
            up: Duration::ZERO,
            windows: 0,
            clients: 0,
        });
    shell
}

fn glass_backdrop_count(gpu: &Gpu) -> usize {
    gpu.renderer
        .gpu_memory()
        .0
        .iter()
        .find(|holding| holding.what == "glass backdrop")
        .map_or(0, |holding| holding.textures)
}

#[test]
fn hdr_capture_reuses_sdr_panes_across_frames_and_clears_on_drop_caches() {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    use crate::color::Description;
    use meridian_kms::drm::buffer::DrmFourcc;

    let mut gpu = Gpu::vulkan(None).expect("software Vulkan GPU");
    let output = test_output();
    let now = Instant::now();
    let mut shell = test_shell_with_glass(now);
    let hdr = Target::of(Description::hdr(0.013, 1000.0, 203.0));
    let empty = Painted::default();
    let completed = Arc::new(AtomicUsize::new(0));

    for frame in 1..=2 {
        let done_count = Arc::clone(&completed);
        let mut captures = vec![Capture {
            cursor: false,
            as_shown: true,
            into: CaptureInto::Memory {
                region: Rectangle::new((0, 0).into(), (4, 4).into()),
                fourcc: DrmFourcc::Abgr8888,
                done: Box::new(move |readback| {
                    let readback = readback.expect("HDR capture frame should submit");
                    assert!(
                        readback.rgba().is_ok(),
                        "HDR capture frame {frame} readback failed"
                    );
                    done_count.fetch_add(1, Ordering::Relaxed);
                }),
            },
        }];
        gpu.hand_out(
            &mut captures,
            &output,
            &hdr,
            &mut shell,
            now,
            &empty,
            Some(frame),
        );
        gpu.cleanup();
        assert_eq!(
            glass_backdrop_count(&gpu),
            1,
            "HDR capture frame {frame} should retain a single persistent SDR glass backdrop"
        );
    }
    assert_eq!(completed.load(Ordering::Relaxed), 2);

    gpu.drop_caches();
    gpu.cleanup();
    assert_eq!(
        glass_backdrop_count(&gpu),
        0,
        "drop_caches must release cached SDR capture panes"
    );
}

#[test]
fn hdr_color_picker_loupe_samples_sdr_and_converts_to_target() {
    use crate::{color::Description, control::Reply, settings::Desktop};

    let mut gpu = Gpu::vulkan(None).expect("software Vulkan GPU");
    let output = test_output();
    let now = Instant::now();
    let mut desktop = Desktop::default();
    desktop.look.wallpaper.primary = [1.0, 0.0, 0.0, 1.0];
    let mut shell = Shell::new(desktop);
    shell.pointer = (100.0, 100.0).into();
    shell.pick = Some((Pick::Color, Some(Reply::new(|_| {}))));

    let hdr = Target::of(Description::hdr(0.013, 1000.0, 203.0));
    let mut panes = Panes::default();
    let painted = gpu.elements_of(
        &output,
        &hdr,
        &mut shell,
        now,
        (false, true),
        None,
        &mut panes,
    );
    let clear = hdr.color(shell.desktop.look.wallpaper.primary);
    let picture = gpu
        .output_texture(&output, &hdr, clear, painted.elements)
        .expect("HDR output texture");

    let read_pixel = |renderer: &mut Renderer, x: u32, y: u32| -> [f32; 4] {
        renderer
            .read_halves(
                &picture,
                meridian_vulkan::Region {
                    x,
                    y,
                    width: 1,
                    height: 1,
                },
            )
            .expect("readback")
            .halves()
            .expect("halves")[0]
    };
    // The color-picker loupe sits at (124, 124) size 132x132: (126, 190) is
    // the white rim, (154, 154) is the middle of magnified cell (2, 2).
    let rim = read_pixel(&mut gpu.renderer, 126, 190);
    let expected_rim = hdr.color([0.95, 0.95, 0.95, 1.0]);
    for ch in 0..3 {
        assert!(
            (rim[ch] - expected_rim[ch]).abs() < 0.03,
            "HDR loupe rim should match SDR white in HDR target, got {rim:?} vs {expected_rim:?}"
        );
    }
    let sample = read_pixel(&mut gpu.renderer, 154, 154);
    let expected_sample = hdr.color([1.0, 0.0, 0.0, 1.0]);
    for ch in 0..3 {
        assert!(
            (sample[ch] - expected_sample[ch]).abs() < 0.03,
            "HDR loupe cell should match SDR-mapped red in HDR target, got {sample:?} vs {expected_sample:?}"
        );
    }
}

#[test]
fn output_texture_matches_rotated_fractional_mode_without_edge_line() {
    use crate::{
        outputs::{Mode, PhysicalProperties, Subpixel},
        settings::Desktop,
    };

    let mut gpu = Gpu::vulkan(None).expect("software Vulkan GPU");
    let output = Output::new(
        "DSI-1".to_owned(),
        PhysicalProperties {
            size: (0, 0).into(),
            subpixel: Subpixel::Unknown,
            make: String::new(),
            model: String::new(),
            serial_number: String::new(),
        },
    );
    let mode = Mode {
        size: (1800, 2880).into(),
        refresh: 120_000,
    };
    output.add_mode(mode);
    output.set_preferred(mode);
    output.change_current_state(Some(mode), Some(Transform::_270), Some(1.75), None);

    let now = Instant::now();
    let mut desktop = Desktop::default();
    desktop.look.wallpaper.primary = [0.0, 0.0, 1.0, 1.0];
    let mut shell = Shell::new(desktop);
    let mut panes = Panes::default();
    let painted = gpu.output_elements(&output, &Target::SDR, &mut shell, now, false, &mut panes);
    let picture = gpu
        .output_texture(
            &output,
            &Target::SDR,
            [1.0, 0.0, 1.0, 1.0],
            painted.elements,
        )
        .expect("fractional output texture");
    assert_eq!(picture.size(), (2880, 1800));
    let right = gpu
        .renderer
        .read(
            &picture,
            meridian_vulkan::Region {
                x: 2879,
                y: 900,
                width: 1,
                height: 1,
            },
        )
        .and_then(|rb| rb.rgba())
        .expect("read right edge");
    assert!(
        right[0] < 10 && right[2] > 240,
        "right edge must stay blue wallpaper without clear-color bleed, got {right:?}"
    );
}

struct TestWaylandDisplay;

impl wayland_server::Dispatch<WlBuffer, ()> for TestWaylandDisplay {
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

fn test_wl_buffer() -> (
    wayland_server::Display<TestWaylandDisplay>,
    std::os::unix::net::UnixStream,
    WlBuffer,
) {
    use std::{os::unix::net::UnixStream, sync::Arc};

    let display = wayland_server::Display::<TestWaylandDisplay>::new().expect("display");
    let mut dh = display.handle();
    let (server_end, client_end) = UnixStream::pair().expect("socket pair");
    let client = dh
        .insert_client(server_end, Arc::new(crate::state::ClientState::default()))
        .expect("insert client");
    let buffer = client
        .create_resource::<WlBuffer, (), TestWaylandDisplay>(&dh, 1, ())
        .expect("wl_buffer");
    (display, client_end, buffer)
}

fn run_hand_out_drawn(
    gpu: &mut Gpu,
    frames: &Frames,
    buffer: &WlBuffer,
    seen: &Rc<Seen>,
) -> (usize, Option<bool>) {
    let outcome = Rc::new(Cell::new(None));
    let slot = Rc::clone(&outcome);
    let mut captures = vec![Capture {
        cursor: true,
        as_shown: false,
        into: CaptureInto::Buffer(BufferCopy {
            buffer: buffer.clone(),
            seen: Rc::clone(seen),
            done: Box::new(move |res| slot.set(Some(res.expect("capture").is_some()))),
        }),
    }];
    gpu.hand_out_drawn(&mut captures, frames, &Target::SDR, false);
    (captures.len(), outcome.get())
}

#[test]
fn idle_hardware_cursor_plane_capture_short_circuits_until_cursor_moves() {
    use crate::{
        cursor::{CursorIcon, CursorImage},
        settings::Desktop,
    };

    let (_display, _client_end, buffer) = test_wl_buffer();
    let mut gpu = Gpu::vulkan(None).expect("software Vulkan GPU");
    let output = test_output();
    let now = Instant::now();
    let mut shell = Shell::new(Desktop::default());
    shell.cursor.set(CursorImage::Named(CursorIcon::Default));
    shell.pointer = (20.0, 20.0).into();
    let mut panes = Panes::default();
    let mut frames = Frames::default();

    let painted_first =
        gpu.output_elements(&output, &Target::SDR, &mut shell, now, true, &mut panes);
    assert!(frames.note_cursor(&painted_first));
    let serial_first = frames.cursor_serial();

    let primary_tex =
        renderer::texture(&mut gpu.renderer, "primary", (640, 480)).expect("primary texture");
    frames.drawn(&primary_tex, now, None, Some(false), Transform::Normal);
    let newest = frames.newest().expect("frame number");

    // Fresh capture must not reuse a cursorless primary texture.
    let fresh_seen = Rc::new(Seen::new((640, 480).into(), Transform::Normal));
    assert_eq!(
        run_hand_out_drawn(&mut gpu, &frames, &buffer, &fresh_seen),
        (1, None)
    );

    // Matching frame and cursor serial short-circuits with Ok(None).
    let seen = Rc::new(Seen::new((640, 480).into(), Transform::Normal));
    seen.frame.set(Some(newest));
    seen.cursor_serial.set(Some(serial_first));
    assert_eq!(
        run_hand_out_drawn(&mut gpu, &frames, &buffer, &seen),
        (0, Some(false))
    );

    // Advancing cursor_serial on the hardware plane wakes the capture.
    shell.pointer = (120.0, 90.0).into();
    let painted_moved =
        gpu.output_elements(&output, &Target::SDR, &mut shell, now, true, &mut panes);
    assert!(frames.note_cursor(&painted_moved));
    let serial_moved = frames.cursor_serial();
    assert_ne!(serial_moved, serial_first);
    assert_eq!(
        run_hand_out_drawn(&mut gpu, &frames, &buffer, &seen),
        (1, None)
    );

    // Direct scanout (`frames.drawn == None`) short-circuits while idle and wakes on move.
    let direct_frame = frames.shown(None);
    seen.frame.set(Some(direct_frame));
    seen.cursor_serial.set(Some(serial_moved));
    assert_eq!(
        run_hand_out_drawn(&mut gpu, &frames, &buffer, &seen),
        (0, Some(false))
    );

    shell.pointer = (220.0, 140.0).into();
    let painted_again =
        gpu.output_elements(&output, &Target::SDR, &mut shell, now, true, &mut panes);
    assert!(frames.note_cursor(&painted_again));
    assert_eq!(
        run_hand_out_drawn(&mut gpu, &frames, &buffer, &seen),
        (1, None)
    );
}

#[test]
fn active_gauge_canvases_skips_during_overview_animation_and_filters_app_windows_when_still() {
    use crate::outputs::tests::{MappedHarness, TestWindowSpec, headless_state_with};

    let (mut event_loop, mut state) = headless_state_with(1, (800, 600), true);
    let (_client, ids) =
        MappedHarness::spawn(&mut state, &mut event_loop, vec![TestWindowSpec::default()]);
    let app_surface = state
        .shell
        .window(ids[0])
        .expect("window")
        .wl_surface()
        .clone();
    state.shell.canvases.push(app_surface.clone());

    let now = Instant::now();
    assert_eq!(super::active_gauge_canvases(&state.shell, now).len(), 1);

    state.open_overview();
    let animating_now = Instant::now();
    assert!(
        super::active_gauge_canvases(&state.shell, animating_now).is_empty(),
        "active overview animation must pause all gauge readbacks"
    );

    let settled_at = animating_now + std::time::Duration::from_secs(5);
    assert!(
        super::active_gauge_canvases(&state.shell, settled_at).is_empty(),
        "settled overview must keep app window canvases excluded from gauge readbacks"
    );

    state.close_overview(None);
    state
        .shell
        .finish_animations(settled_at + std::time::Duration::from_secs(5));
    assert_eq!(
        super::active_gauge_canvases(&state.shell, settled_at + std::time::Duration::from_secs(5))
            .len(),
        1
    );
}

fn capture_target_count(gpu: &Gpu) -> usize {
    gpu.renderer
        .gpu_memory()
        .0
        .iter()
        .find(|holding| holding.what == "capture target")
        .map_or(0, |holding| holding.textures)
}

#[test]
fn capture_target_cache_reuses_argb_target_and_evicts_on_size_idle_budget_and_drop() {
    use super::capture::{CAPTURE_TARGET_IDLE, MAX_CAPTURE_TARGET_BYTES, MAX_CAPTURE_TARGETS};
    use meridian_kms::drm::buffer::DrmFourcc;

    let mut gpu = Gpu::vulkan(None).expect("software Vulkan GPU");
    let first = gpu
        .capture_target(DrmFourcc::Argb8888, (128, 64))
        .expect("first target");
    let second = gpu
        .capture_target(DrmFourcc::Argb8888, (128, 64))
        .expect("cached target");
    assert_eq!(first.size(), second.size());
    assert_eq!(gpu.capture_targets.len(), 1);
    drop((first, second));
    assert_eq!(capture_target_count(&gpu), 1);

    gpu.evict_capture_target((128, 64));
    assert_eq!(gpu.capture_targets.len(), 0);
    assert_eq!(capture_target_count(&gpu), 0);

    for step in 0..(MAX_CAPTURE_TARGETS + 3) {
        let side = 32 + i32::try_from(step).expect("small step");
        let _ = gpu
            .capture_target(DrmFourcc::Argb8888, (side, side))
            .expect("small cached target");
    }
    assert_eq!(gpu.capture_targets.len(), MAX_CAPTURE_TARGETS);

    // Large targets must stay under MAX_CAPTURE_TARGET_BYTES.
    gpu.clear_capture_targets();
    for step in 0..5 {
        let w = 2560 + step;
        let _ = gpu
            .capture_target(DrmFourcc::Argb8888, (w, 1600))
            .expect("large cached target");
    }
    let held_bytes: u64 = gpu
        .renderer
        .gpu_memory()
        .0
        .iter()
        .find(|holding| holding.what == "capture target")
        .map_or(0, |holding| holding.bytes);
    assert!(
        held_bytes <= MAX_CAPTURE_TARGET_BYTES,
        "capture target cache exceeded byte budget: {held_bytes} > {MAX_CAPTURE_TARGET_BYTES}"
    );
    assert!(gpu.capture_targets.len() >= 1);

    gpu.cleanup_at(Instant::now() + CAPTURE_TARGET_IDLE + Duration::from_secs(1));
    assert_eq!(gpu.capture_targets.len(), 0);
    assert_eq!(capture_target_count(&gpu), 0);

    let _ = gpu
        .capture_target(DrmFourcc::Argb8888, (64, 64))
        .expect("recreated target");
    assert_eq!(gpu.capture_targets.len(), 1);
    gpu.drop_caches();
    assert_eq!(gpu.capture_targets.len(), 0);
    assert_eq!(capture_target_count(&gpu), 0);
}

#[test]
fn output_readback_clips_color_pick_to_one_pixel_target() {
    use crate::settings::Desktop;
    use meridian_kms::drm::buffer::DrmFourcc;

    let mut gpu = Gpu::vulkan(None).expect("software Vulkan GPU");
    let mut desktop = Desktop::default();
    desktop.look.wallpaper.primary = [208.0 / 255.0, 80.0 / 255.0, 32.0 / 255.0, 1.0];
    let mut shell = Shell::new(desktop);
    let now = Instant::now();

    let output = test_output();
    let pick_region = Rectangle::new((120, 90).into(), (1, 1).into());
    let mut captures = vec![Capture {
        cursor: false,
        as_shown: false,
        into: CaptureInto::Memory {
            region: pick_region,
            fourcc: DrmFourcc::Abgr8888,
            done: Box::new(|readback| {
                let rgba = readback
                    .expect("color pick readback")
                    .rgba()
                    .expect("color pick bytes");
                assert_eq!(rgba, vec![208, 80, 32, 255]);
            }),
        },
    }];
    let mut panes = Panes::default();
    let painted = gpu.output_elements(&output, &Target::SDR, &mut shell, now, false, &mut panes);
    gpu.hand_out(
        &mut captures,
        &output,
        &Target::SDR,
        &mut shell,
        now,
        &painted,
        Some(1),
    );
    assert_eq!(gpu.capture_targets.len(), 1);
    let target_bytes: u64 = gpu
        .renderer
        .gpu_memory()
        .0
        .iter()
        .find(|holding| holding.what == "capture target")
        .map_or(0, |holding| holding.bytes);
    assert!(
        target_bytes < 640 * 480 * 4,
        "1x1 Pick::Color must not allocate a full-output texture (bytes={target_bytes})"
    );

    // Non-8-bit formats fail fast and never match direct wl_shm readback.
    assert!(
        gpu.output_readback(
            &output,
            [0.0; 4],
            Vec::new(),
            super::capture::ReadbackRequest {
                region: pick_region,
                fourcc: DrmFourcc::Nv12,
                upright: true,
                view: None,
            },
        )
        .is_none()
    );
    let half = renderer::texture_of(
        &mut gpu.renderer,
        "half-direct-check",
        DrmFourcc::Abgr16161616f,
        (4, 4),
    )
    .expect("half texture");
    assert!(!super::capture::can_read_directly(
        &half,
        DrmFourcc::Abgr16161616f as u32
    ));
}

fn rotated_output(size: (i32, i32), transform: Transform) -> Output {
    use crate::outputs::{Mode, PhysicalProperties, Subpixel};

    let output = Output::new(
        "ROT-1".to_owned(),
        PhysicalProperties {
            size: (0, 0).into(),
            subpixel: Subpixel::Unknown,
            make: String::new(),
            model: String::new(),
            serial_number: String::new(),
        },
    );
    output.change_current_state(
        Some(Mode {
            size: size.into(),
            refresh: 60_000,
        }),
        Some(transform),
        None,
        None,
    );
    output
}

#[test]
fn output_readback_subregion_matches_full_frame_across_transforms() {
    use crate::{
        geometry::{Point, Size},
        settings::Desktop,
    };
    use meridian_kms::drm::buffer::DrmFourcc;

    let mut gpu = Gpu::vulkan(None).expect("software Vulkan GPU");
    let mut desktop = Desktop::default();
    desktop.look.wallpaper.primary = [208.0 / 255.0, 80.0 / 255.0, 32.0 / 255.0, 1.0];
    let mut shell = Shell::new(desktop);
    let now = Instant::now();
    let mut panes = Panes::default();
    let sub_size = Size::from((24, 16));
    let sub_loc = Point::from((12, 10));

    for transform in [
        Transform::Normal,
        Transform::_90,
        Transform::_180,
        Transform::_270,
    ] {
        let rotated = rotated_output((96, 64), transform);
        let full_size = transform.transform_size((96, 64).into());
        let painted =
            gpu.output_elements(&rotated, &Target::SDR, &mut shell, now, false, &mut panes);
        let full_bytes = Rc::new(std::cell::RefCell::new(Vec::new()));
        let sub_bytes = Rc::new(std::cell::RefCell::new(Vec::new()));
        let full_out = Rc::clone(&full_bytes);
        let sub_out = Rc::clone(&sub_bytes);
        let mut captures = vec![
            Capture {
                cursor: false,
                as_shown: false,
                into: CaptureInto::Memory {
                    region: Rectangle::from_size(full_size),
                    fourcc: DrmFourcc::Argb8888,
                    done: Box::new(move |rb| {
                        *full_out.borrow_mut() = rb
                            .expect("full readback")
                            .stored()
                            .expect("full stored")
                            .to_vec();
                    }),
                },
            },
            Capture {
                cursor: false,
                as_shown: false,
                into: CaptureInto::Memory {
                    region: Rectangle::new(sub_loc, sub_size),
                    fourcc: DrmFourcc::Argb8888,
                    done: Box::new(move |rb| {
                        *sub_out.borrow_mut() = rb
                            .expect("sub readback")
                            .stored()
                            .expect("sub stored")
                            .to_vec();
                    }),
                },
            },
        ];
        gpu.hand_out(
            &mut captures,
            &rotated,
            &Target::SDR,
            &mut shell,
            now,
            &painted,
            Some(2),
        );
        let full = full_bytes.borrow();
        let sub = sub_bytes.borrow();
        let full_w = usize::try_from(full_size.w).expect("full width");
        let sub_w = usize::try_from(sub_size.w).expect("sub width");
        let sub_h = usize::try_from(sub_size.h).expect("sub height");
        let x0 = usize::try_from(sub_loc.x).expect("x0");
        let y0 = usize::try_from(sub_loc.y).expect("y0");
        for row in 0..sub_h {
            let full_start = ((y0 + row) * full_w + x0) * 4;
            let sub_start = row * sub_w * 4;
            assert_eq!(
                &sub[sub_start..sub_start + sub_w * 4],
                &full[full_start..full_start + sub_w * 4],
                "subregion readback diverged from full-frame capture at row {row} for {transform:?}"
            );
        }
    }
}
