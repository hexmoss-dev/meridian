use super::*;

#[test]
fn surface_feedback_registration_replaces_stale_sampled_preference() {
    let formats = [DmabufFormat {
        fourcc: 0x3432_5258,
        modifier: 0,
        planes: 1,
    }];
    let sampled = Feedback::sampled(1, &formats).expect("sampled feedback");
    let scanout =
        Feedback::scanned_out(1, &formats, 1, &[(0x3432_5258, 0)]).expect("scanout feedback");
    assert_ne!(sampled, scanout);
    let mut asking = Asking {
        told: sampled,
        objects: Vec::new(),
    };
    update_asked(&mut asking, &scanout);
    assert_eq!(asking.told, scanout);
}

#[test]
fn gpu_target_drops_preimported_validation_texture() {
    use std::os::unix::net::UnixStream;

    use calloop::EventLoop;

    use crate::{
        config::{BackendKind, Config, SettingsSource},
        geometry::Size,
        state::ClientState,
    };

    let mut event_loop = EventLoop::try_new().expect("event loop");
    let config = Config {
        backend: BackendKind::Headless { outputs: 1 },
        output_size: Some(Size::from((64, 48))),
        settings: SettingsSource::Fixed,
        ..Config::default()
    };
    let mut state = State::new(&config, &mut event_loop, false).expect("headless state");
    let Some(dmabuf) = state.backend.gpu_mut().picture_buffer(Size::from((32, 32))) else {
        return;
    };
    let texture = state
        .backend
        .gpu_mut()
        .import_dmabuf(&dmabuf)
        .expect("import dmabuf");
    let (server_end, _client_end) = UnixStream::pair().expect("socket pair");
    let client = state
        .display
        .insert_client(server_end, Arc::new(ClientState::default()))
        .expect("insert client");
    let buffer = client
        .create_resource::<WlBuffer, _, State>(
            &state.display,
            1,
            GpuBuffer::new(dmabuf.clone(), texture),
        )
        .expect("create wl_buffer");

    let _target = state
        .backend
        .gpu_mut()
        .target(&dmabuf)
        .expect("capture target");
    assert!(take_imported(&buffer).is_none());
}

fn test_plane(index: u32, modifier: u64) -> Plane {
    let fd =
        rustix::fs::memfd_create(c"dmabuf-test", rustix::fs::MemfdFlags::CLOEXEC).expect("memfd");
    rustix::fs::ftruncate(&fd, 64).expect("truncate");
    Plane {
        fd,
        index,
        offset: 0,
        stride: 16,
        modifier,
    }
}

#[test]
fn mismatched_plane_modifiers_are_rejected_across_versions() {
    const NV12: u32 = u32::from_le_bytes(*b"NV12");
    let formats: Arc<[DmabufFormat]> = Arc::from([
        DmabufFormat {
            fourcc: NV12,
            modifier: 0,
            planes: 2,
        },
        DmabufFormat {
            fourcc: NV12,
            modifier: 1,
            planes: 2,
        },
    ]);

    for version in 1..=4 {
        let params = Params {
            formats: Arc::clone(&formats),
            collected: Mutex::default(),
        };
        params.add(version, test_plane(0, 0)).expect("plane 0");
        params.add(version, test_plane(1, 1)).expect("plane 1");
        let created = params
            .make(version, (4, 4), NV12, WEnum::Value(Flags::empty()))
            .expect("v1-v4 refuses via failed event rather than protocol error");
        assert!(
            created.is_none(),
            "version {version} must refuse mismatched plane modifiers"
        );
    }

    let params_v5 = Params {
        formats: Arc::clone(&formats),
        collected: Mutex::default(),
    };
    params_v5.add(5, test_plane(0, 0)).expect("plane 0");
    let err = params_v5
        .add(5, test_plane(1, 1))
        .expect_err("v5 must reject mismatched modifier on add");
    assert_eq!(err.0, zwp_linux_buffer_params_v1::Error::InvalidFormat);

    let matching = Params {
        formats,
        collected: Mutex::default(),
    };
    matching.add(3, test_plane(0, 0)).expect("plane 0");
    matching.add(3, test_plane(1, 0)).expect("plane 1");
    let created = matching
        .make(3, (4, 4), NV12, WEnum::Value(Flags::empty()))
        .expect("matching planes succeed");
    assert!(created.is_some());
}

struct WireServer;
struct WireClientData;

impl wayland_server::backend::ClientData for WireClientData {}

impl wayland_server::GlobalDispatch<ZwpLinuxDmabufV1, Feedback> for WireServer {
    fn bind(
        _state: &mut Self,
        _handle: &DisplayHandle,
        _client: &Client,
        resource: New<ZwpLinuxDmabufV1>,
        global_data: &Feedback,
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, global_data.clone());
    }
}

impl wayland_server::Dispatch<ZwpLinuxDmabufV1, Feedback> for WireServer {
    fn request(
        _state: &mut Self,
        _client: &Client,
        _resource: &ZwpLinuxDmabufV1,
        request: zwp_linux_dmabuf_v1::Request,
        feedback: &Feedback,
        _dhandle: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        if let zwp_linux_dmabuf_v1::Request::GetDefaultFeedback { id } = request {
            let object = data_init.init(id, ());
            feedback.tell(&object);
        }
    }
}

impl wayland_server::Dispatch<ZwpLinuxDmabufFeedbackV1, ()> for WireServer {
    fn request(
        _state: &mut Self,
        _client: &Client,
        _resource: &ZwpLinuxDmabufFeedbackV1,
        _request: zwp_linux_dmabuf_feedback_v1::Request,
        (): &(),
        _dhandle: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
    }
}

#[derive(Debug, Default)]
struct WireFeedback {
    main_device: Option<Vec<u8>>,
    tranches: Vec<(Vec<u8>, u32)>,
    pending_device: Vec<u8>,
    pending_flags: u32,
    done: bool,
}

impl
    wayland_client::Dispatch<
        wayland_client::protocol::wl_registry::WlRegistry,
        wayland_client::globals::GlobalListContents,
    > for WireFeedback
{
    fn event(
        _: &mut Self,
        _: &wayland_client::protocol::wl_registry::WlRegistry,
        _: wayland_client::protocol::wl_registry::Event,
        _: &wayland_client::globals::GlobalListContents,
        _: &wayland_client::Connection,
        _: &wayland_client::QueueHandle<Self>,
    ) {
    }
}

impl
    wayland_client::Dispatch<
        wayland_protocols::wp::linux_dmabuf::zv1::client::zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1,
        (),
    > for WireFeedback
{
    fn event(
        _: &mut Self,
        _: &wayland_protocols::wp::linux_dmabuf::zv1::client::zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1,
        _: wayland_protocols::wp::linux_dmabuf::zv1::client::zwp_linux_dmabuf_v1::Event,
        (): &(),
        _: &wayland_client::Connection,
        _: &wayland_client::QueueHandle<Self>,
    ) {
    }
}

impl
    wayland_client::Dispatch<
        wayland_protocols::wp::linux_dmabuf::zv1::client::zwp_linux_dmabuf_feedback_v1::ZwpLinuxDmabufFeedbackV1,
        (),
    > for WireFeedback
{
    fn event(
        state: &mut Self,
        _: &wayland_protocols::wp::linux_dmabuf::zv1::client::zwp_linux_dmabuf_feedback_v1::ZwpLinuxDmabufFeedbackV1,
        event: wayland_protocols::wp::linux_dmabuf::zv1::client::zwp_linux_dmabuf_feedback_v1::Event,
        (): &(),
        _: &wayland_client::Connection,
        _: &wayland_client::QueueHandle<Self>,
    ) {
        use wayland_protocols::wp::linux_dmabuf::zv1::client::zwp_linux_dmabuf_feedback_v1::Event;

        match event {
            Event::MainDevice { device } => state.main_device = Some(device),
            Event::TrancheTargetDevice { device } => state.pending_device = device,
            Event::TrancheFlags { flags } => {
                state.pending_flags = match flags {
                    wayland_client::WEnum::Value(bits) => bits.bits(),
                    wayland_client::WEnum::Unknown(bits) => bits,
                };
            }
            Event::TrancheDone => {
                let device = std::mem::take(&mut state.pending_device);
                let flags = std::mem::take(&mut state.pending_flags);
                state.tranches.push((device, flags));
            }
            Event::Done => state.done = true,
            _ => {}
        }
    }
}

fn receive_wire_feedback(feedback: Feedback, version: u32) -> WireFeedback {
    use std::{
        os::unix::net::UnixStream,
        time::{Duration, Instant},
    };

    use rustix::event::{PollFd, PollFlags, Timespec, poll};
    use wayland_client::{Connection, globals::registry_queue_init};
    use wayland_protocols::wp::linux_dmabuf::zv1::client::zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1 as ClientDmabuf;

    let mut display = wayland_server::Display::<WireServer>::new().expect("display");
    let mut handle = display.handle();
    handle.create_global::<WireServer, ZwpLinuxDmabufV1, _>(VERSION, feedback);
    let (server_end, client_end) = UnixStream::pair().expect("socket pair");
    handle
        .insert_client(server_end, Arc::new(WireClientData))
        .expect("insert client");

    let client_thread = std::thread::spawn(move || {
        let conn = Connection::from_socket(client_end).expect("wayland connection");
        let (globals, mut queue) = registry_queue_init::<WireFeedback>(&conn).expect("registry");
        let qh = queue.handle();
        let manager: ClientDmabuf = globals
            .bind(&qh, version..=version, ())
            .expect("bind zwp_linux_dmabuf_v1");
        let _feedback = manager.get_default_feedback(&qh, ());
        let mut received = WireFeedback::default();
        while !received.done {
            queue.blocking_dispatch(&mut received).expect("dispatch");
        }
        received
    });

    let mut server = WireServer;
    let deadline = Instant::now() + Duration::from_secs(5);
    let wait = Timespec {
        tv_sec: 0,
        tv_nsec: 10_000_000,
    };
    while !client_thread.is_finished() {
        assert!(Instant::now() < deadline, "timed out receiving feedback");
        display.dispatch_clients(&mut server).expect("dispatch");
        display.flush_clients().expect("flush");
        let fd = display.backend().poll_fd();
        let mut fds = [PollFd::new(&fd, PollFlags::IN)];
        let _ = poll(&mut fds, Some(&wait));
    }
    client_thread.join().expect("client thread")
}

#[test]
fn scanned_out_tranches_use_v5_flags_and_tell_sends_main_device() {
    let formats = [DmabufFormat {
        fourcc: 0x3432_5258,
        modifier: 0,
        planes: 1,
    }];
    let main_dev: libc::dev_t = 10;
    let display_dev: libc::dev_t = 20;

    let scanout = Feedback::scanned_out(main_dev, &formats, display_dev, &[(0x3432_5258, 0)])
        .expect("scanout feedback");
    assert_eq!(scanout.0.tranches.len(), 2);
    assert_eq!(scanout.0.tranches[0].device, display_dev);
    assert_eq!(scanout.0.tranches[0].flags, TrancheFlags::Scanout);
    assert_eq!(scanout.0.tranches[1].device, main_dev);
    assert_eq!(
        scanout.0.tranches[1].flags,
        TrancheFlags::empty(),
        "v5 fallback tranche must not set v6-only Sampling flag"
    );

    let wire = receive_wire_feedback(scanout, 5);
    assert_eq!(wire.main_device, Some(main_dev.to_ne_bytes().to_vec()));
    assert_eq!(
        wire.tranches,
        vec![
            (
                display_dev.to_ne_bytes().to_vec(),
                TrancheFlags::Scanout.bits(),
            ),
            (main_dev.to_ne_bytes().to_vec(), 0),
        ]
    );
}
