use std::os::{fd::OwnedFd, unix::net::UnixStream};

use reis::{
    eis::{self, device::DeviceType},
    request::{DeviceCapability as ServerCap, EisRequest, EisRequestConverter, Seat},
};

use super::*;

struct MockEisServer {
    context: eis::Context,
    converter: EisRequestConverter,
    seat: Option<Seat>,
    device: Option<reis::request::Device>,
    touch_motions: Vec<(u32, f32, f32)>,
}

impl MockEisServer {
    fn connect() -> (Sender, Self) {
        let (client_sock, server_sock) = UnixStream::pair().expect("unix socket pair");
        client_sock
            .set_nonblocking(true)
            .expect("client nonblocking");
        server_sock
            .set_nonblocking(true)
            .expect("server nonblocking");
        let context = eis::Context::new(server_sock).expect("eis context");
        let mut sender = Sender::new(OwnedFd::from(client_sock), "test-sender").expect("sender");
        let mut handshaker = reis::handshake::EisHandshaker::new(&context, 1);
        let mut converter = None;
        for _ in 0..32 {
            let _ = sender.dispatch();
            sender.flush();
            let _ = context.read();
            while let Some(PendingRequestResult::Request(request)) = context.pending_request() {
                if let Some(done) = handshaker
                    .handle_request(request)
                    .expect("server handshake")
                {
                    converter = Some(EisRequestConverter::new(&context, done, 1));
                    break;
                }
            }
            let _ = context.flush();
            if converter.is_some() {
                break;
            }
        }
        let converter = converter.expect("handshake completed");
        let mut server = Self {
            context,
            converter,
            seat: None,
            device: None,
            touch_motions: Vec::new(),
        };
        let seat = server
            .converter
            .handle()
            .add_seat(Some("seat0"), ServerCap::Touch.into());
        server.seat = Some(seat);
        let _ = server.context.flush();
        for _ in 0..32 {
            let _ = sender.dispatch();
            sender.flush();
            server.pump();
            if server.device.is_some() && sender.device(DeviceCapability::Touch).is_some() {
                break;
            }
        }
        assert!(sender.device(DeviceCapability::Touch).is_some());
        (sender, server)
    }

    fn pump(&mut self) {
        let _ = self.context.read();
        while let Some(PendingRequestResult::Request(request)) = self.context.pending_request() {
            self.converter
                .handle_request(request)
                .expect("convert request");
        }
        while let Some(request) = self.converter.next_request() {
            match request {
                EisRequest::Bind(bind) => {
                    if self.device.is_none()
                        && let Some(seat) = &self.seat
                    {
                        let device = seat.add_device(
                            Some("touch"),
                            DeviceType::Virtual,
                            bind.capabilities,
                            |device| {
                                device.device().region_mapping_id("screen-1");
                                device.device().region(0, 0, 1920, 1080, 1.0);
                            },
                        );
                        device.resumed();
                        self.device = Some(device);
                    }
                }
                EisRequest::TouchMotion(motion) => {
                    self.touch_motions
                        .push((motion.touch_id, motion.x, motion.y));
                }
                _ => {}
            }
        }
        let _ = self.context.flush();
    }
}

#[test]
fn key_and_button_states_match_pressed_flag() {
    assert_eq!(key_state(true), ei::keyboard::KeyState::Press);
    assert_eq!(key_state(false), ei::keyboard::KeyState::Released);
    assert_eq!(button_state(true), ei::button::ButtonState::Press);
    assert_eq!(button_state(false), ei::button::ButtonState::Released);
}

#[test]
fn touch_down_and_motion_enforce_cap_and_reject_non_finite_coordinates() {
    let (mut sender, mut server) = MockEisServer::connect();

    assert!(
        !sender.touch_down("screen-1", 0, |_| (f32::NAN, 10.0)),
        "NaN x coordinate must be rejected"
    );
    assert!(
        !sender.touch_down("screen-1", 0, |_| (10.0, f32::INFINITY)),
        "infinite y coordinate must be rejected"
    );
    assert!(sender.touches.is_empty());

    for slot in 0..16 {
        assert!(
            sender.touch_down("screen-1", slot, |_| (10.0, 20.0)),
            "slot {slot} within cap must succeed"
        );
    }
    assert!(
        !sender.touch_down("screen-1", 16, |_| (10.0, 20.0)),
        "17th active touch slot must be rejected"
    );
    assert_eq!(sender.touches.len(), 16);

    sender.touch_motion("screen-1", 0, |_| (f32::NAN, 30.0));
    sender.touch_motion("screen-1", 0, |_| (40.0, f32::NEG_INFINITY));
    sender.touch_motion("screen-1", 0, |_| (40.0, 50.0));
    sender.flush();
    server.pump();
    assert_eq!(server.touch_motions, vec![(0, 40.0, 50.0)]);
}

#[test]
fn device_resumed_deduplicates_devices_and_wraps_sequence() {
    let (mut sender, server) = MockEisServer::connect();
    assert_eq!(sender.devices.len(), 1);
    sender.sequence = u32::MAX;
    server.device.as_ref().expect("device").resumed();
    let _ = server.context.flush();
    assert!(sender.dispatch().expect("dispatch succeeds on wrap"));
    assert_eq!(sender.sequence, 0);
    assert_eq!(sender.devices.len(), 1);
}
