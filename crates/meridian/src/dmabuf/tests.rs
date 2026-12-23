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
