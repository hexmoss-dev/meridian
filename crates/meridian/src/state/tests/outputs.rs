use super::super::*;
use super::{drawn_image, headless_state, headless_state_sized};
use crate::geometry::Size;

struct DmabufClient;

impl
    wayland_client::Dispatch<
        wayland_client::protocol::wl_registry::WlRegistry,
        wayland_client::globals::GlobalListContents,
    > for DmabufClient
{
    fn event(
        _state: &mut Self,
        _proxy: &wayland_client::protocol::wl_registry::WlRegistry,
        _event: wayland_client::protocol::wl_registry::Event,
        _data: &wayland_client::globals::GlobalListContents,
        _conn: &wayland_client::Connection,
        _qh: &wayland_client::QueueHandle<Self>,
    ) {
    }
}

impl
    wayland_client::Dispatch<
        wayland_protocols::wp::linux_dmabuf::zv1::client::zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1,
        (),
    > for DmabufClient
{
    fn event(
        _state: &mut Self,
        _proxy: &wayland_protocols::wp::linux_dmabuf::zv1::client::zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1,
        _event: wayland_protocols::wp::linux_dmabuf::zv1::client::zwp_linux_dmabuf_v1::Event,
        _data: &(),
        _conn: &wayland_client::Connection,
        _qh: &wayland_client::QueueHandle<Self>,
    ) {
    }
}

impl
    wayland_client::Dispatch<
        wayland_protocols::wp::linux_dmabuf::zv1::client::zwp_linux_buffer_params_v1::ZwpLinuxBufferParamsV1,
        (),
    > for DmabufClient
{
    fn event(
        _state: &mut Self,
        _proxy: &wayland_protocols::wp::linux_dmabuf::zv1::client::zwp_linux_buffer_params_v1::ZwpLinuxBufferParamsV1,
        _event: wayland_protocols::wp::linux_dmabuf::zv1::client::zwp_linux_buffer_params_v1::Event,
        _data: &(),
        _conn: &wayland_client::Connection,
        _qh: &wayland_client::QueueHandle<Self>,
    ) {
    }
}

impl wayland_client::Dispatch<wayland_client::protocol::wl_buffer::WlBuffer, ()> for DmabufClient {
    fn event(
        _state: &mut Self,
        _proxy: &wayland_client::protocol::wl_buffer::WlBuffer,
        _event: wayland_client::protocol::wl_buffer::Event,
        _data: &(),
        _conn: &wayland_client::Connection,
        _qh: &wayland_client::QueueHandle<Self>,
    ) {
    }
}

#[test]
fn a_lost_vulkan_device_releases_preimported_textures_on_live_dmabuf_buffers() {
    use std::{os::fd::AsFd, sync::mpsc};

    use wayland_client::{Connection, globals::registry_queue_init};
    use wayland_protocols::wp::linux_dmabuf::zv1::client::{
        zwp_linux_buffer_params_v1::Flags, zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1,
    };

    let (mut event_loop, mut state, _output) = headless_state();
    let Some(dmabuf) = state.backend.gpu_mut().picture_buffer(Size::from((32, 32))) else {
        return;
    };
    let (server_end, client_end) = UnixStream::pair().expect("socket pair");
    state.add_client(server_end);

    let (ready_tx, ready_rx) = mpsc::channel();
    let (done_tx, done_rx) = mpsc::channel();
    let client_thread = std::thread::spawn(move || {
        let conn = Connection::from_socket(client_end).expect("wayland connection");
        let (globals, mut queue) =
            registry_queue_init::<DmabufClient>(&conn).expect("registry init");
        let qh = queue.handle();
        let manager: ZwpLinuxDmabufV1 = globals.bind(&qh, 3..=4, ()).expect("bind linux-dmabuf");
        let params = manager.create_params(&qh, ());
        let format = dmabuf.format();
        for (index, plane) in dmabuf.planes().iter().enumerate() {
            params.add(
                plane.fd.as_fd(),
                index as u32,
                plane.offset,
                plane.stride,
                (format.modifier >> 32) as u32,
                format.modifier as u32,
            );
        }
        let size = dmabuf.size();
        let _buffer = params.create_immed(size.w, size.h, format.fourcc, Flags::empty(), &qh, ());
        let mut client = DmabufClient;
        queue.roundtrip(&mut client).expect("dmabuf roundtrip");
        ready_tx.send(()).expect("signal ready");
        done_rx.recv().expect("wait done");
    });

    let deadline = Instant::now() + Duration::from_secs(5);
    while ready_rx.try_recv().is_err() {
        assert!(
            Instant::now() < deadline,
            "timed out waiting for dmabuf create_immed"
        );
        state
            .turn(&mut event_loop, Some(Duration::from_millis(5)))
            .expect("turn");
    }

    let old_weak = Arc::downgrade(state.backend.gpu().renderer.device());
    state.backend.gpu().renderer.device().mark_lost();
    state.frame();

    let leaked = old_weak.upgrade().is_some();
    done_tx.send(()).expect("signal done");
    client_thread.join().expect("client thread");

    assert!(
        !leaked,
        "live unsampled dmabuf buffers must not keep the lost Vulkan device alive"
    );
}

#[derive(Default)]
struct CaptureClient {
    done_count: usize,
    dmabuf_in_batch: bool,
    dmabuf_batches: Vec<bool>,
    failed: Option<
        wayland_protocols::ext::image_copy_capture::v1::client::ext_image_copy_capture_frame_v1::FailureReason,
    >,
}

impl
    wayland_client::Dispatch<
        wayland_client::protocol::wl_registry::WlRegistry,
        wayland_client::globals::GlobalListContents,
    > for CaptureClient
{
    fn event(
        _state: &mut Self,
        _proxy: &wayland_client::protocol::wl_registry::WlRegistry,
        _event: wayland_client::protocol::wl_registry::Event,
        _data: &wayland_client::globals::GlobalListContents,
        _conn: &wayland_client::Connection,
        _qh: &wayland_client::QueueHandle<Self>,
    ) {
    }
}

impl wayland_client::Dispatch<wayland_client::protocol::wl_output::WlOutput, ()> for CaptureClient {
    fn event(
        _state: &mut Self,
        _proxy: &wayland_client::protocol::wl_output::WlOutput,
        _event: wayland_client::protocol::wl_output::Event,
        _data: &(),
        _conn: &wayland_client::Connection,
        _qh: &wayland_client::QueueHandle<Self>,
    ) {
    }
}

impl
    wayland_client::Dispatch<
        wayland_protocols::wp::linux_dmabuf::zv1::client::zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1,
        (),
    > for CaptureClient
{
    fn event(
        _state: &mut Self,
        _proxy: &wayland_protocols::wp::linux_dmabuf::zv1::client::zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1,
        _event: wayland_protocols::wp::linux_dmabuf::zv1::client::zwp_linux_dmabuf_v1::Event,
        _data: &(),
        _conn: &wayland_client::Connection,
        _qh: &wayland_client::QueueHandle<Self>,
    ) {
    }
}

impl
    wayland_client::Dispatch<
        wayland_protocols::wp::linux_dmabuf::zv1::client::zwp_linux_buffer_params_v1::ZwpLinuxBufferParamsV1,
        (),
    > for CaptureClient
{
    fn event(
        _state: &mut Self,
        _proxy: &wayland_protocols::wp::linux_dmabuf::zv1::client::zwp_linux_buffer_params_v1::ZwpLinuxBufferParamsV1,
        _event: wayland_protocols::wp::linux_dmabuf::zv1::client::zwp_linux_buffer_params_v1::Event,
        _data: &(),
        _conn: &wayland_client::Connection,
        _qh: &wayland_client::QueueHandle<Self>,
    ) {
    }
}

impl wayland_client::Dispatch<wayland_client::protocol::wl_buffer::WlBuffer, ()> for CaptureClient {
    fn event(
        _state: &mut Self,
        _proxy: &wayland_client::protocol::wl_buffer::WlBuffer,
        _event: wayland_client::protocol::wl_buffer::Event,
        _data: &(),
        _conn: &wayland_client::Connection,
        _qh: &wayland_client::QueueHandle<Self>,
    ) {
    }
}

impl
    wayland_client::Dispatch<
        wayland_protocols::ext::image_capture_source::v1::client::ext_output_image_capture_source_manager_v1::ExtOutputImageCaptureSourceManagerV1,
        (),
    > for CaptureClient
{
    fn event(
        _state: &mut Self,
        _proxy: &wayland_protocols::ext::image_capture_source::v1::client::ext_output_image_capture_source_manager_v1::ExtOutputImageCaptureSourceManagerV1,
        _event: wayland_protocols::ext::image_capture_source::v1::client::ext_output_image_capture_source_manager_v1::Event,
        _data: &(),
        _conn: &wayland_client::Connection,
        _qh: &wayland_client::QueueHandle<Self>,
    ) {
    }
}

impl
    wayland_client::Dispatch<
        wayland_protocols::ext::image_capture_source::v1::client::ext_image_capture_source_v1::ExtImageCaptureSourceV1,
        (),
    > for CaptureClient
{
    fn event(
        _state: &mut Self,
        _proxy: &wayland_protocols::ext::image_capture_source::v1::client::ext_image_capture_source_v1::ExtImageCaptureSourceV1,
        _event: wayland_protocols::ext::image_capture_source::v1::client::ext_image_capture_source_v1::Event,
        _data: &(),
        _conn: &wayland_client::Connection,
        _qh: &wayland_client::QueueHandle<Self>,
    ) {
    }
}

impl
    wayland_client::Dispatch<
        wayland_protocols::ext::image_copy_capture::v1::client::ext_image_copy_capture_manager_v1::ExtImageCopyCaptureManagerV1,
        (),
    > for CaptureClient
{
    fn event(
        _state: &mut Self,
        _proxy: &wayland_protocols::ext::image_copy_capture::v1::client::ext_image_copy_capture_manager_v1::ExtImageCopyCaptureManagerV1,
        _event: wayland_protocols::ext::image_copy_capture::v1::client::ext_image_copy_capture_manager_v1::Event,
        _data: &(),
        _conn: &wayland_client::Connection,
        _qh: &wayland_client::QueueHandle<Self>,
    ) {
    }
}

impl
    wayland_client::Dispatch<
        wayland_protocols::ext::image_copy_capture::v1::client::ext_image_copy_capture_session_v1::ExtImageCopyCaptureSessionV1,
        (),
    > for CaptureClient
{
    fn event(
        state: &mut Self,
        _proxy: &wayland_protocols::ext::image_copy_capture::v1::client::ext_image_copy_capture_session_v1::ExtImageCopyCaptureSessionV1,
        event: wayland_protocols::ext::image_copy_capture::v1::client::ext_image_copy_capture_session_v1::Event,
        _data: &(),
        _conn: &wayland_client::Connection,
        _qh: &wayland_client::QueueHandle<Self>,
    ) {
        use wayland_protocols::ext::image_copy_capture::v1::client::ext_image_copy_capture_session_v1::Event;
        match event {
            Event::DmabufDevice { .. } | Event::DmabufFormat { .. } => {
                state.dmabuf_in_batch = true;
            }
            Event::Done => {
                state.done_count += 1;
                state.dmabuf_batches.push(state.dmabuf_in_batch);
                state.dmabuf_in_batch = false;
            }
            _ => {}
        }
    }
}

impl
    wayland_client::Dispatch<
        wayland_protocols::ext::image_copy_capture::v1::client::ext_image_copy_capture_frame_v1::ExtImageCopyCaptureFrameV1,
        (),
    > for CaptureClient
{
    fn event(
        state: &mut Self,
        _proxy: &wayland_protocols::ext::image_copy_capture::v1::client::ext_image_copy_capture_frame_v1::ExtImageCopyCaptureFrameV1,
        event: wayland_protocols::ext::image_copy_capture::v1::client::ext_image_copy_capture_frame_v1::Event,
        _data: &(),
        _conn: &wayland_client::Connection,
        _qh: &wayland_client::QueueHandle<Self>,
    ) {
        use wayland_client::WEnum;
        use wayland_protocols::ext::image_copy_capture::v1::client::ext_image_copy_capture_frame_v1::Event;
        if let Event::Failed {
            reason: WEnum::Value(reason),
        } = event
        {
            state.failed = Some(reason);
        }
    }
}

type CaptureResult = (
    usize,
    Vec<bool>,
    Option<
        wayland_protocols::ext::image_copy_capture::v1::client::ext_image_copy_capture_frame_v1::FailureReason,
    >,
);

fn run_capture_client(
    client_end: UnixStream,
    dmabuf: &crate::dmabuf::Dmabuf,
    started_tx: &std::sync::mpsc::Sender<Vec<bool>>,
    recovered_rx: &std::sync::mpsc::Receiver<()>,
    result_tx: &std::sync::mpsc::Sender<CaptureResult>,
) {
    use std::os::fd::AsFd;

    use wayland_client::{Connection, globals::registry_queue_init, protocol::wl_output::WlOutput};
    use wayland_protocols::{
        ext::{
            image_capture_source::v1::client::ext_output_image_capture_source_manager_v1::ExtOutputImageCaptureSourceManagerV1,
            image_copy_capture::v1::client::ext_image_copy_capture_manager_v1::{
                ExtImageCopyCaptureManagerV1, Options,
            },
        },
        wp::linux_dmabuf::zv1::client::{
            zwp_linux_buffer_params_v1::Flags, zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1,
        },
    };

    let conn = Connection::from_socket(client_end).expect("wayland connection");
    let (globals, mut queue) = registry_queue_init::<CaptureClient>(&conn).expect("registry init");
    let qh = queue.handle();
    let output: WlOutput = globals.bind(&qh, 1..=4, ()).expect("bind wl_output");
    let sources: ExtOutputImageCaptureSourceManagerV1 = globals
        .bind(&qh, 1..=1, ())
        .expect("bind output capture source manager");
    let manager: ExtImageCopyCaptureManagerV1 = globals
        .bind(&qh, 1..=1, ())
        .expect("bind copy capture manager");
    let dmabuf_global: ZwpLinuxDmabufV1 = globals.bind(&qh, 3..=4, ()).expect("bind linux-dmabuf");

    let params = dmabuf_global.create_params(&qh, ());
    let format = dmabuf.format();
    for (index, plane) in dmabuf.planes().iter().enumerate() {
        params.add(
            plane.fd.as_fd(),
            index as u32,
            plane.offset,
            plane.stride,
            (format.modifier >> 32) as u32,
            format.modifier as u32,
        );
    }
    let size = dmabuf.size();
    let buffer = params.create_immed(size.w, size.h, format.fourcc, Flags::empty(), &qh, ());
    let source = sources.create_source(&output, &qh, ());
    let session = manager.create_session(&source, Options::empty(), &qh, ());
    let mut client = CaptureClient::default();
    queue.roundtrip(&mut client).expect("initial roundtrip");
    started_tx
        .send(client.dmabuf_batches.clone())
        .expect("send started");

    recovered_rx.recv().expect("wait software recovery");
    queue
        .roundtrip(&mut client)
        .expect("post-recovery roundtrip");

    let frame = session.create_frame(&qh, ());
    frame.attach_buffer(&buffer);
    frame.capture();
    conn.flush().expect("flush capture");
    while client.failed.is_none() {
        queue
            .blocking_dispatch(&mut client)
            .expect("dispatch failed");
    }
    result_tx
        .send((client.done_count, client.dmabuf_batches, client.failed))
        .expect("send result");
}

#[test]
fn software_gpu_fallback_refreshes_capture_constraints_and_rejects_stale_dmabuf() {
    use std::sync::mpsc;

    use wayland_protocols::ext::image_copy_capture::v1::client::ext_image_copy_capture_frame_v1::FailureReason;

    let (mut event_loop, mut state, _output) = headless_state();
    if state.backend.gpu().node().is_none() {
        return;
    }
    let Some(dmabuf) = state.backend.gpu_mut().picture_buffer(Size::from((64, 48))) else {
        return;
    };
    let (server_end, client_end) = UnixStream::pair().expect("socket pair");
    state.add_client(server_end);

    let (started_tx, started_rx) = mpsc::channel();
    let (recovered_tx, recovered_rx) = mpsc::channel();
    let (result_tx, result_rx) = mpsc::channel();

    let client_thread = std::thread::spawn(move || {
        run_capture_client(client_end, &dmabuf, &started_tx, &recovered_rx, &result_tx);
    });

    let deadline = Instant::now() + Duration::from_secs(5);
    let initial_batches = loop {
        if let Ok(batches) = started_rx.try_recv() {
            break batches;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for capture session"
        );
        state
            .turn(&mut event_loop, Some(Duration::from_millis(5)))
            .expect("turn");
    };
    assert_eq!(initial_batches, vec![true]);

    assert!(state.try_recreate_gpu(true, Instant::now()));
    recovered_tx.send(()).expect("signal recovered");

    let (done_count, batches, failed) = loop {
        if let Ok(outcome) = result_rx.try_recv() {
            break outcome;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for capture failure"
        );
        state
            .turn(&mut event_loop, Some(Duration::from_millis(5)))
            .expect("turn");
        state.frame();
    };
    client_thread.join().expect("client thread");

    assert_eq!(
        done_count, 2,
        "software fallback must resend capture constraints"
    );
    assert_eq!(batches, vec![true, false]);
    assert_eq!(failed, Some(FailureReason::BufferConstraints));
}

#[test]
fn a_lost_vulkan_device_recovers_without_leaking_and_redraws() {
    let (_loop, mut state, output) = headless_state();
    state.frame();
    let before = drawn_image(&mut state, &output);
    assert_eq!((before.width, before.height), (64, 48));

    let old_weak = Arc::downgrade(state.backend.gpu().renderer.device());
    let old_ptr = Arc::as_ptr(state.backend.gpu().renderer.device());

    state.backend.gpu().renderer.device().mark_lost();
    assert!(state.backend.gpu().renderer.device_lost());

    // First frame detects the loss, recreates the GPU renderer, and draws
    // the output again with fresh targets.
    state.frame();
    assert!(!state.stopped.get());
    assert!(!state.backend.gpu().renderer.device_lost());
    assert_ne!(
        Arc::as_ptr(state.backend.gpu().renderer.device()),
        old_ptr,
        "recovery must build a new logical device"
    );
    assert!(
        old_weak.upgrade().is_none(),
        "all caches tied to the lost device must be dropped"
    );

    let after = drawn_image(&mut state, &output);
    assert_eq!((after.width, after.height), (64, 48));
    assert_eq!(after.pixels, before.pixels);
}

#[test]
fn backoff_and_permanent_device_loss_prevent_spin_and_stop_cleanly() {
    let (_loop, mut state, _output) = headless_state();
    state.frame();

    // First loss recovers immediately (zero backoff).
    state.backend.gpu().renderer.device().mark_lost();
    state.frame();
    assert!(!state.backend.gpu().renderer.device_lost());
    assert!(!state.stopped.get());

    // Second loss within the window enters backoff to avoid spinning.
    state.backend.gpu().renderer.device().mark_lost();
    state.frame();
    assert!(state.backend.gpu().renderer.device_lost());
    assert!(state.pacing.gpu_recovery.retry_at().is_some());
    assert!(state.pacing.next_frame.is_none());
    assert!(!state.stopped.get());

    // Exhausting all recovery budgets stops the compositor cleanly.
    let mut now = Instant::now();
    let mut software = state.backend.gpu().node().is_none();
    loop {
        match state.pacing.gpu_recovery.on_loss(now, software) {
            LossAction::WaitUntil(at) => now = at,
            LossAction::RecoverNow { software_only, .. } => {
                software = software_only;
                state.pacing.gpu_recovery.on_recovered();
            }
            LossAction::FallbackSoftware => {
                software = true;
                state.pacing.gpu_recovery.on_recovered();
            }
            LossAction::Stop => break,
        }
    }
    state.backend.gpu().renderer.device().mark_lost();
    state.frame();
    assert!(state.stopped.get());
}

#[test]
fn go_under_curtain_draws_to_black_after_stop() {
    let (mut event_loop, mut state, output) = headless_state();
    state.shell.desktop.animations.enabled = true;
    state.shell.desktop.animations.speed = 4.0;
    state.frame();

    let before = drawn_image(&mut state, &output);
    assert_ne!(
        before.pixel(0, 0),
        [0, 0, 0],
        "initial desktop frame must show non-black wallpaper"
    );

    state.stop();
    state.go_under_curtain(&mut event_loop);

    let after = drawn_image(&mut state, &output);
    assert_eq!(
        after.pixel(0, 0),
        [0, 0, 0],
        "curtain must fade the output all the way to black after stop()"
    );
    assert!(state.stopped.get());
}

#[test]
fn go_under_curtain_returns_immediately_when_gpu_is_lost() {
    let (mut event_loop, mut state, _output) = headless_state();
    state.shell.desktop.animations.enabled = true;
    state.frame();

    state.backend.gpu().renderer.device().mark_lost();
    state.stop();

    let started = Instant::now();
    state.go_under_curtain(&mut event_loop);
    assert!(
        started.elapsed() < Duration::from_millis(100),
        "go_under_curtain must not stall on a lost GPU device"
    );
    assert!(state.shell.curtain.is_none());
}

fn populate_sdr_capture_pane(state: &mut State, output: &Output, now: Instant) {
    use crate::{
        backend::gpu::{Capture, CaptureInto},
        color::Description,
        geometry::Rectangle,
        render::{Painted, target::Target},
    };

    state.shell.desktop.glass = true;
    // Full-res Gaussian clarity allocates a dynamic per-pane SDR capture backdrop.
    state.shell.desktop.shell_optics.clarity = 1.0;
    state.shell.performance.shown = true;
    state
        .shell
        .performance
        .write(&state.shell.typesetter, now, true, || {
            crate::performance::Session {
                renderer: "test".to_owned(),
                up: Duration::ZERO,
                windows: 0,
                clients: 0,
            }
        });
    let hdr = Target::of(Description::hdr(0.013, 1000.0, 203.0));
    let empty = Painted::default();
    let mut captures = vec![Capture {
        cursor: false,
        as_shown: true,
        into: CaptureInto::Memory {
            region: Rectangle::new((0, 0).into(), (4, 4).into()),
            fourcc: meridian_kms::drm::buffer::DrmFourcc::Abgr8888,
            done: Box::new(|readback| {
                let readback = readback.expect("HDR capture failed");
                assert!(readback.rgba().is_ok(), "HDR capture readback failed");
            }),
        },
    }];
    state.backend.gpu_mut().hand_out(
        &mut captures,
        output,
        &hdr,
        &mut state.shell,
        now,
        &empty,
        Some(1),
    );
}

fn gpu_bucket_textures(state: &State, what: &str) -> usize {
    state
        .backend
        .gpu()
        .renderer
        .gpu_memory()
        .0
        .iter()
        .find(|holding| holding.what == what)
        .map_or(0, |holding| holding.textures)
}

#[test]
fn backend_idle_cleanup_drains_released_dmabufs_and_expired_sdr_capture_panes() {
    let (_event_loop, mut state, output) = headless_state_sized((128, 96));
    let t0 = Instant::now();
    populate_sdr_capture_pane(&mut state, &output, t0);
    assert_eq!(gpu_bucket_textures(&state, "glass backdrop"), 1);

    let due = state
        .backend
        .kept_until_at(t0)
        .expect("sdr_capture_panes must schedule an idle cleanup deadline");
    assert!(due <= t0 + Duration::from_secs(30));

    // Simulate an active frame with a released dmabuf when hardware allocation exists.
    state.backend.gpu_mut().note_frame(t0);
    let dropped_dmabuf = state
        .backend
        .gpu_mut()
        .shared_target((32, 32))
        .map(|(dmabuf, texture)| {
            drop(texture);
            drop(dmabuf);
        })
        .is_ok();
    if dropped_dmabuf {
        assert!(state.backend.gpu().renderer.has_released());
        let idle_due = state
            .backend
            .kept_until_at(t0)
            .expect("released dmabuf must schedule short idle drain deadline");
        assert!(idle_due <= t0 + Duration::from_millis(50));

        // Inside the 50 ms active window, let_go_of_kept preserves active pacing.
        state.backend.let_go_of_kept(t0 + Duration::from_millis(10));
        assert!(state.backend.gpu().renderer.has_released());
    }

    // Past both the 50 ms idle drain window and 30 s SDR capture TTL, everything drains.
    state.backend.let_go_of_kept(t0 + Duration::from_secs(31));
    assert!(!state.backend.gpu().renderer.has_released());
    assert_eq!(
        gpu_bucket_textures(&state, "glass backdrop"),
        0,
        "expired sdr_capture_panes must be released at idle"
    );

    // Expired GPU spares during active rendering wait for the 50 ms idle boundary
    // instead of freeing synchronously before the next frame or returning a past timer.
    let active_t = t0 + Duration::from_secs(40);
    let spare_baseline = state.backend.gpu().renderer.gpu_memory().1;
    let large = state
        .backend
        .gpu_mut()
        .renderer
        .create_texture(
            u32::from_le_bytes(*b"AB24"),
            (1024, 1024),
            "active-spare-test",
        )
        .expect("large texture");
    drop(large);
    let spare_before = state.backend.gpu().renderer.gpu_memory().1;
    assert!(spare_before > spare_baseline);
    let expired_t = active_t + Duration::from_secs(40);
    state.backend.gpu_mut().note_frame(expired_t);
    let active_due = state
        .backend
        .kept_until_at(expired_t + Duration::from_millis(10))
        .expect("active spare deadline");
    assert!(
        active_due >= expired_t + Duration::from_millis(50),
        "expired spare during active frames must clamp idle wakeup to 50 ms boundary"
    );
    state
        .backend
        .let_go_of_kept(expired_t + Duration::from_millis(10));
    assert_eq!(
        state.backend.gpu().renderer.gpu_memory().1,
        spare_before,
        "let_go_of_kept must not synchronously free expired spares during active pacing"
    );
    state
        .backend
        .let_go_of_kept(expired_t + Duration::from_millis(60));
    assert_eq!(
        state.backend.gpu().renderer.gpu_memory().1,
        spare_baseline,
        "let_go_of_kept must free expired spares once the 50 ms idle window elapses"
    );
}

#[test]
fn output_unplugged_forgets_wallpaper_textures_and_sdr_capture_panes() {
    let (_event_loop, mut state, primary) = headless_state_sized((128, 96));
    state.shell.desktop.glass = true;
    state.frame();
    let baseline_wallpapers = gpu_bucket_textures(&state, "wallpaper");

    let extra = state
        .add_output(Some((128, 96).into()), None, Some("EXTRA-1"))
        .expect("add second output");
    // Keep a clone simulating a client wl_output surviving unplug.
    let held_extra = extra.clone();
    state.frame();
    let now = Instant::now();
    populate_sdr_capture_pane(&mut state, &extra, now);
    let primary_ws = state
        .shell
        .workspaces
        .row(&primary.name())
        .expect("primary row")
        .active();
    let extra_ws = state
        .shell
        .workspaces
        .row(&extra.name())
        .expect("extra row")
        .active();
    state
        .shell
        .overview_strip_cache
        .push(crate::overview::WorkspaceThumbnail::for_test(
            primary.clone(),
            primary_ws,
        ));
    state
        .shell
        .overview_strip_cache
        .push(crate::overview::WorkspaceThumbnail::for_test(
            extra.clone(),
            extra_ws,
        ));
    assert!(
        gpu_bucket_textures(&state, "wallpaper") > baseline_wallpapers,
        "second output should hold a cached wallpaper texture before unplug"
    );
    assert_eq!(gpu_bucket_textures(&state, "glass backdrop"), 1);

    state.remove_output(&extra).expect("remove second output");
    state.backend.gpu_mut().cleanup();
    assert_eq!(
        gpu_bucket_textures(&state, "wallpaper"),
        baseline_wallpapers,
        "unplugging output must release wallpaper textures even while Output clone lives"
    );
    assert_eq!(
        gpu_bucket_textures(&state, "glass backdrop"),
        0,
        "unplugging output must drop its sdr_capture_panes entry"
    );
    assert_eq!(
        state.shell.overview_strip_cache.len(),
        1,
        "unplugging output must prune its overview_strip_cache entries"
    );
    assert_eq!(state.shell.overview_strip_cache[0].output, primary);
    drop((held_extra, primary));
}

fn write_solid_png(path: &std::path::Path, width: u32, height: u32, rgba: [u8; 4]) {
    let file = std::fs::File::create(path).expect("png file");
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().expect("png header");
    let data = rgba.repeat((width * height) as usize);
    writer.write_image_data(&data).expect("png data");
}

fn pump_until_picture_changes(
    event_loop: &mut EventLoop<'static, State>,
    state: &mut State,
    previous: Option<&Arc<crate::wallpaper::Picture>>,
) -> Arc<crate::wallpaper::Picture> {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(current) = &state.shell.wallpaper.picture
            && previous.is_none_or(|prev| !Arc::ptr_eq(prev, current))
        {
            return Arc::clone(current);
        }
        assert!(Instant::now() < deadline, "wallpaper load timed out");
        event_loop
            .dispatch(Some(Duration::from_millis(20)), state)
            .expect("dispatch wallpaper channel");
    }
}

#[test]
fn file_backed_wallpaper_releases_pixels_and_vram_after_paint_and_reloads() {
    let (mut event_loop, mut state, _primary) = headless_state_sized((128, 96));
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("red.png");
    write_solid_png(&path, 32, 32, [0xFF, 0, 0, 0xFF]);
    state.runtime.wallpaper_copies = Some(dir.path().join("copies"));

    state.shell.desktop.look.wallpaper.picture = meridian_desktop::exec::uri_of_path(&path);
    state.shell.desktop.look.wallpaper.placement = crate::settings::Placement::Zoomed;
    state.load_wallpaper();
    let first = pump_until_picture_changes(&mut event_loop, &mut state, None);
    assert!(first.has_pixels());

    state.frame();
    assert!(
        !first.has_pixels(),
        "file-backed wallpaper CPU pixels must be released once all active outputs paint"
    );
    assert!(
        !state.backend.gpu().assets.wallpaper.has_texture(),
        "Uploaded raw wallpaper texture must be cleared once all active outputs paint"
    );

    // Changing placement when cover is unchanged triggers async reload on released pixels.
    state.shell.desktop.look.wallpaper.placement = crate::settings::Placement::Scaled;
    state.load_wallpaper();
    let reloaded = pump_until_picture_changes(&mut event_loop, &mut state, Some(&first));
    assert!(reloaded.has_pixels());
    state.frame();
    assert!(!reloaded.has_pixels());
    assert!(!state.backend.gpu().assets.wallpaper.has_texture());
}

#[test]
fn synthetic_in_memory_wallpaper_retains_pixels_after_paint() {
    let (_event_loop, mut state, _primary) = headless_state_sized((128, 96));
    let picture = Arc::new(crate::wallpaper::Picture::new(4, 4, vec![0xFF; 64]));
    state.shell.wallpaper.uri = None;
    state.shell.wallpaper.picture = Some(Arc::clone(&picture));
    state.frame();
    assert!(
        picture.has_pixels(),
        "synthetic wallpaper without URI must keep its CPU pixels"
    );
}
