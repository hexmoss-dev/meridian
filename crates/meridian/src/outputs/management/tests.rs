use calloop::EventLoop;

use super::{Current, Described, describe};
use crate::{
    config::{BackendKind, Config, SettingsSource},
    geometry::{Size, Transform},
    outputs::Mode,
    state::State,
};

#[test]
fn a_display_is_described_by_make_and_model_or_else_its_connector() {
    assert_eq!(describe("Dell", "U2720Q", "DP-1"), "Dell U2720Q (DP-1)");
    assert_eq!(describe("", "Wide 27", "DP-2"), "Wide 27 (DP-2)");
    assert_eq!(describe("", "", "HEADLESS-1"), "HEADLESS-1");
}

#[test]
fn seamless_mode_discovery_advances_output_management_serial() {
    let mut event_loop = EventLoop::try_new().expect("event loop");
    let config = Config {
        backend: BackendKind::Headless { outputs: 1 },
        output_size: Some(Size::from((64, 48))),
        settings: SettingsSource::Fixed,
        ..Config::default()
    };
    let mut state = State::new(&config, &mut event_loop, false).expect("headless state");
    let output = state.shell.outputs[0].clone();
    let mode = Mode {
        size: (64, 48).into(),
        refresh: 120_000,
    };
    let make_described = |seamless_modes: Vec<i32>| Described {
        name: output.name(),
        description: output.name(),
        make: String::new(),
        model: String::new(),
        serial_number: String::new(),
        physical_size: (0, 0),
        modes: vec![mode],
        preferred: Some(mode),
        current: Some(Current {
            mode,
            position: (0, 0).into(),
            transform: Transform::Normal,
            scale: 1.0,
            variable_refresh_rate: false,
        }),
        seamless_modes,
    };

    state
        .protocols
        .output_management
        .publish(vec![(output.clone(), make_described(Vec::new()))]);
    let before = state.protocols.output_management.serial;

    state
        .protocols
        .output_management
        .publish(vec![(output.clone(), make_described(Vec::new()))]);
    assert_eq!(state.protocols.output_management.serial, before);

    state
        .protocols
        .output_management
        .publish(vec![(output.clone(), make_described(vec![60_000]))]);
    assert_eq!(
        state.protocols.output_management.serial,
        before.wrapping_add(1)
    );

    state
        .protocols
        .output_management
        .publish(vec![(output.clone(), make_described(vec![60_000]))]);
    assert_eq!(
        state.protocols.output_management.serial,
        before.wrapping_add(1)
    );
}

#[derive(Default)]
struct ManagementPeer {
    heads: Vec<
        wayland_protocols_wlr::output_management::v1::client::zwlr_output_head_v1::ZwlrOutputHeadV1,
    >,
    modes: Vec<(
        usize,
        wayland_protocols_wlr::output_management::v1::client::zwlr_output_mode_v1::ZwlrOutputModeV1,
    )>,
    serial: Option<u32>,
}

impl
    wayland_client::Dispatch<
        wayland_client::protocol::wl_registry::WlRegistry,
        wayland_client::globals::GlobalListContents,
    > for ManagementPeer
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
        wayland_protocols_wlr::output_management::v1::client::zwlr_output_manager_v1::ZwlrOutputManagerV1,
        (),
    > for ManagementPeer
{
    fn event(
        peer: &mut Self,
        _: &wayland_protocols_wlr::output_management::v1::client::zwlr_output_manager_v1::ZwlrOutputManagerV1,
        event: wayland_protocols_wlr::output_management::v1::client::zwlr_output_manager_v1::Event,
        (): &(),
        _: &wayland_client::Connection,
        _: &wayland_client::QueueHandle<Self>,
    ) {
        use wayland_protocols_wlr::output_management::v1::client::zwlr_output_manager_v1::Event;
        match event {
            Event::Head { head } => peer.heads.push(head),
            Event::Done { serial } => peer.serial = Some(serial),
            _ => {}
        }
    }

    wayland_client::event_created_child!(ManagementPeer, wayland_protocols_wlr::output_management::v1::client::zwlr_output_manager_v1::ZwlrOutputManagerV1, [
        wayland_protocols_wlr::output_management::v1::client::zwlr_output_manager_v1::EVT_HEAD_OPCODE => (wayland_protocols_wlr::output_management::v1::client::zwlr_output_head_v1::ZwlrOutputHeadV1, ()),
    ]);
}

impl
    wayland_client::Dispatch<
        wayland_protocols_wlr::output_management::v1::client::zwlr_output_head_v1::ZwlrOutputHeadV1,
        (),
    > for ManagementPeer
{
    fn event(
        peer: &mut Self,
        resource: &wayland_protocols_wlr::output_management::v1::client::zwlr_output_head_v1::ZwlrOutputHeadV1,
        event: wayland_protocols_wlr::output_management::v1::client::zwlr_output_head_v1::Event,
        (): &(),
        _: &wayland_client::Connection,
        _: &wayland_client::QueueHandle<Self>,
    ) {
        use wayland_protocols_wlr::output_management::v1::client::zwlr_output_head_v1::Event;
        if let Event::Mode { mode } = event
            && let Some(index) = peer.heads.iter().position(|head| head == resource)
        {
            peer.modes.push((index, mode));
        }
    }

    wayland_client::event_created_child!(ManagementPeer, wayland_protocols_wlr::output_management::v1::client::zwlr_output_head_v1::ZwlrOutputHeadV1, [
        wayland_protocols_wlr::output_management::v1::client::zwlr_output_head_v1::EVT_MODE_OPCODE => (wayland_protocols_wlr::output_management::v1::client::zwlr_output_mode_v1::ZwlrOutputModeV1, ()),
    ]);
}

impl
    wayland_client::Dispatch<
        wayland_protocols_wlr::output_management::v1::client::zwlr_output_mode_v1::ZwlrOutputModeV1,
        (),
    > for ManagementPeer
{
    fn event(
        _: &mut Self,
        _: &wayland_protocols_wlr::output_management::v1::client::zwlr_output_mode_v1::ZwlrOutputModeV1,
        _: wayland_protocols_wlr::output_management::v1::client::zwlr_output_mode_v1::Event,
        (): &(),
        _: &wayland_client::Connection,
        _: &wayland_client::QueueHandle<Self>,
    ) {
    }
}

impl
    wayland_client::Dispatch<
        wayland_protocols_wlr::output_management::v1::client::zwlr_output_configuration_v1::ZwlrOutputConfigurationV1,
        (),
    > for ManagementPeer
{
    fn event(
        _: &mut Self,
        _: &wayland_protocols_wlr::output_management::v1::client::zwlr_output_configuration_v1::ZwlrOutputConfigurationV1,
        _: wayland_protocols_wlr::output_management::v1::client::zwlr_output_configuration_v1::Event,
        (): &(),
        _: &wayland_client::Connection,
        _: &wayland_client::QueueHandle<Self>,
    ) {
    }
}

impl
    wayland_client::Dispatch<
        wayland_protocols_wlr::output_management::v1::client::zwlr_output_configuration_head_v1::ZwlrOutputConfigurationHeadV1,
        (),
    > for ManagementPeer
{
    fn event(
        _: &mut Self,
        _: &wayland_protocols_wlr::output_management::v1::client::zwlr_output_configuration_head_v1::ZwlrOutputConfigurationHeadV1,
        _: wayland_protocols_wlr::output_management::v1::client::zwlr_output_configuration_head_v1::Event,
        (): &(),
        _: &wayland_client::Connection,
        _: &wayland_client::QueueHandle<Self>,
    ) {
    }
}

fn send_raw_int(proxy: &impl wayland_client::Proxy, opcode: u16, value: i32) {
    proxy
        .backend()
        .upgrade()
        .expect("backend")
        .send_request(
            wayland_client::backend::protocol::Message {
                sender_id: proxy.id(),
                opcode,
                args: [wayland_client::backend::protocol::Argument::Int(value)]
                    .into_iter()
                    .collect(),
            },
            None,
            None,
        )
        .expect("send raw int");
}

fn send_raw_uint(proxy: &impl wayland_client::Proxy, opcode: u16, value: u32) {
    proxy
        .backend()
        .upgrade()
        .expect("backend")
        .send_request(
            wayland_client::backend::protocol::Message {
                sender_id: proxy.id(),
                opcode,
                args: [wayland_client::backend::protocol::Argument::Uint(value)]
                    .into_iter()
                    .collect(),
            },
            None,
            None,
        )
        .expect("send raw uint");
}

fn run_head_protocol_case(
    state: &mut State,
    event_loop: &mut EventLoop<'static, State>,
    act: impl FnOnce(
        &mut wayland_client::EventQueue<ManagementPeer>,
        &mut ManagementPeer,
        &wayland_protocols_wlr::output_management::v1::client::zwlr_output_configuration_v1::ZwlrOutputConfigurationV1,
        &wayland_protocols_wlr::output_management::v1::client::zwlr_output_configuration_head_v1::ZwlrOutputConfigurationHeadV1,
    ) + Send
    + 'static,
) -> Option<(String, u32)> {
    use std::{
        os::unix::net::UnixStream,
        sync::mpsc,
        thread,
        time::{Duration, Instant},
    };
    use wayland_client::{
        Connection, DispatchError, backend::WaylandError, globals::registry_queue_init,
    };
    use wayland_protocols_wlr::output_management::v1::client::zwlr_output_manager_v1::ZwlrOutputManagerV1;

    let (server_end, client_end) = UnixStream::pair().expect("socket pair");
    state.add_client(server_end);
    let (done_tx, done_rx) = mpsc::channel();
    let worker = thread::spawn(move || {
        let conn = Connection::from_socket(client_end).expect("connection");
        let (globals, mut queue) = registry_queue_init::<ManagementPeer>(&conn).expect("registry");
        let qh = queue.handle();
        let manager: ZwlrOutputManagerV1 = globals.bind(&qh, 1..=4, ()).expect("manager");
        let mut peer = ManagementPeer::default();
        while peer.serial.is_none() {
            queue.blocking_dispatch(&mut peer).expect("listed");
        }
        let config = manager.create_configuration(peer.serial.expect("serial"), &qh, ());
        let head0 = config.enable_head(&peer.heads[0], &qh, ());
        act(&mut queue, &mut peer, &config, &head0);
        let outcome = match queue.roundtrip(&mut peer) {
            Err(DispatchError::Backend(WaylandError::Protocol(error))) => {
                Some((error.object_interface, error.code))
            }
            _ => None,
        };
        let _ = done_tx.send(outcome);
    });
    let deadline = Instant::now() + Duration::from_secs(5);
    let outcome = loop {
        if let Ok(outcome) = done_rx.try_recv() {
            break outcome;
        }
        assert!(Instant::now() < deadline, "timed out waiting on case");
        state
            .turn(event_loop, Some(Duration::from_millis(5)))
            .expect("turn");
    };
    worker.join().expect("worker");
    outcome
}

#[test]
fn configuration_head_rejects_duplicate_properties_and_post_use_mutations() {
    use wayland_client::protocol::wl_output::Transform as WlTransform;
    use wayland_protocols_wlr::output_management::v1::client::{
        zwlr_output_configuration_head_v1 as cfg_head, zwlr_output_configuration_v1 as cfg,
        zwlr_output_head_v1::AdaptiveSyncState as ClientSync,
    };

    let (mut event_loop, mut state) =
        crate::outputs::tests::headless_state_with(2, (640, 480), false);
    let head_iface = "zwlr_output_configuration_head_v1";

    assert_eq!(
        run_head_protocol_case(&mut state, &mut event_loop, |_, peer, _, head0| {
            let mode0 = peer
                .modes
                .iter()
                .find(|(i, _)| *i == 0)
                .expect("mode0")
                .1
                .clone();
            head0.set_mode(&mode0);
            head0.set_custom_mode(800, 600, 0);
        }),
        Some((head_iface.to_owned(), cfg_head::Error::AlreadySet as u32))
    );
    assert_eq!(
        run_head_protocol_case(&mut state, &mut event_loop, |_, _, _, head0| {
            head0.set_scale(1.0);
            head0.set_scale(2.0);
        }),
        Some((head_iface.to_owned(), cfg_head::Error::AlreadySet as u32))
    );
    assert_eq!(
        run_head_protocol_case(&mut state, &mut event_loop, |_, _, _, head0| {
            head0.set_position(0, 0);
            head0.set_position(10, 0);
        }),
        Some((head_iface.to_owned(), cfg_head::Error::AlreadySet as u32))
    );
    assert_eq!(
        run_head_protocol_case(&mut state, &mut event_loop, |_, _, _, head0| {
            head0.set_transform(WlTransform::Normal);
            head0.set_transform(WlTransform::_90);
        }),
        Some((head_iface.to_owned(), cfg_head::Error::AlreadySet as u32))
    );
    assert_eq!(
        run_head_protocol_case(&mut state, &mut event_loop, |_, _, _, head0| {
            head0.set_adaptive_sync(ClientSync::Disabled);
            head0.set_adaptive_sync(ClientSync::Enabled);
        }),
        Some((head_iface.to_owned(), cfg_head::Error::AlreadySet as u32))
    );
    assert_eq!(
        run_head_protocol_case(&mut state, &mut event_loop, |queue, peer, config, head0| {
            config.disable_head(&peer.heads[1]);
            config.test();
            queue.roundtrip(peer).expect("tested");
            head0.set_scale(2.0);
        }),
        Some((
            "zwlr_output_configuration_v1".to_owned(),
            cfg::Error::AlreadyUsed as u32
        ))
    );
}

#[test]
fn configuration_head_rejects_invalid_mode_custom_mode_transform_scale_and_sync() {
    use wayland_protocols_wlr::output_management::v1::client::zwlr_output_configuration_head_v1 as cfg_head;

    let (mut event_loop, mut state) =
        crate::outputs::tests::headless_state_with(2, (640, 480), false);
    let head_iface = "zwlr_output_configuration_head_v1";

    assert_eq!(
        run_head_protocol_case(&mut state, &mut event_loop, |_, peer, _, head0| {
            let mode1 = peer
                .modes
                .iter()
                .find(|(i, _)| *i == 1)
                .expect("mode1")
                .1
                .clone();
            head0.set_mode(&mode1);
        }),
        Some((head_iface.to_owned(), cfg_head::Error::InvalidMode as u32))
    );
    assert_eq!(
        run_head_protocol_case(&mut state, &mut event_loop, |_, _, _, head0| {
            head0.set_custom_mode(0, 480, 60_000);
        }),
        Some((
            head_iface.to_owned(),
            cfg_head::Error::InvalidCustomMode as u32
        ))
    );
    assert_eq!(
        run_head_protocol_case(&mut state, &mut event_loop, |_, _, _, head0| {
            head0.set_custom_mode(640, 480, -1);
        }),
        Some((
            head_iface.to_owned(),
            cfg_head::Error::InvalidCustomMode as u32
        ))
    );
    assert_eq!(
        run_head_protocol_case(&mut state, &mut event_loop, |_, _, _, head0| {
            send_raw_int(head0, cfg_head::REQ_SET_TRANSFORM_OPCODE, 99);
        }),
        Some((
            head_iface.to_owned(),
            cfg_head::Error::InvalidTransform as u32
        ))
    );
    assert_eq!(
        run_head_protocol_case(&mut state, &mut event_loop, |_, _, _, head0| {
            head0.set_scale(0.0);
        }),
        Some((head_iface.to_owned(), cfg_head::Error::InvalidScale as u32))
    );
    assert_eq!(
        run_head_protocol_case(&mut state, &mut event_loop, |_, _, _, head0| {
            head0.set_scale(-1.0);
        }),
        Some((head_iface.to_owned(), cfg_head::Error::InvalidScale as u32))
    );
    assert_eq!(
        run_head_protocol_case(&mut state, &mut event_loop, |_, _, _, head0| {
            send_raw_uint(head0, cfg_head::REQ_SET_ADAPTIVE_SYNC_OPCODE, 99);
        }),
        Some((
            head_iface.to_owned(),
            cfg_head::Error::InvalidAdaptiveSyncState as u32
        ))
    );
}
