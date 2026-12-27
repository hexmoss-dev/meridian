use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::sync::Arc;

use wayland_client::Proxy;

use super::*;
use crate::surface::Shared as SurfaceShared;

fn write_wl_string(buf: &mut Vec<u8>, text: &str) {
    let len = text.len() + 1;
    let padded = (len + 3) & !3;
    buf.extend_from_slice(&u32::try_from(len).expect("str len").to_ne_bytes());
    buf.extend_from_slice(text.as_bytes());
    buf.resize(buf.len() + (padded - text.len()), 0);
}

fn write_wl_global(
    stream: &mut UnixStream,
    registry: u32,
    name: u32,
    interface: &str,
    version: u32,
) {
    let mut payload = Vec::new();
    payload.extend_from_slice(&name.to_ne_bytes());
    write_wl_string(&mut payload, interface);
    payload.extend_from_slice(&version.to_ne_bytes());
    let size = u32::try_from(8 + payload.len()).expect("msg size");
    let mut msg = Vec::with_capacity(size as usize);
    msg.extend_from_slice(&registry.to_ne_bytes());
    msg.extend_from_slice(&(size << 16).to_ne_bytes());
    msg.extend_from_slice(&payload);
    let _ = stream.write_all(&msg);
}

fn send_dnd_enter(stream: &mut UnixStream, dd_id: u32, offer_id: u32, surface_id: u32) {
    // wl_data_device.data_offer(offer_id)
    let mut msg = Vec::with_capacity(64);
    msg.extend_from_slice(&dd_id.to_ne_bytes());
    msg.extend_from_slice(&(12_u32 << 16).to_ne_bytes());
    msg.extend_from_slice(&offer_id.to_ne_bytes());
    // wl_data_offer.offer("text/plain")
    let mut offer_payload = Vec::new();
    write_wl_string(&mut offer_payload, "text/plain");
    let offer_size = u32::try_from(8 + offer_payload.len()).expect("offer size");
    msg.extend_from_slice(&offer_id.to_ne_bytes());
    msg.extend_from_slice(&(offer_size << 16).to_ne_bytes());
    msg.extend_from_slice(&offer_payload);
    // wl_data_device.enter(serial=1, surface=surface_id, x=0, y=0, id=offer_id)
    msg.extend_from_slice(&dd_id.to_ne_bytes());
    msg.extend_from_slice(&((28_u32 << 16) | 1).to_ne_bytes());
    msg.extend_from_slice(&1_u32.to_ne_bytes());
    msg.extend_from_slice(&surface_id.to_ne_bytes());
    msg.extend_from_slice(&0_u32.to_ne_bytes());
    msg.extend_from_slice(&0_u32.to_ne_bytes());
    msg.extend_from_slice(&offer_id.to_ne_bytes());
    let _ = stream.write_all(&msg);
}

fn run_carry_stub_server(mut stream: UnixStream, drag_serials: &std::sync::Mutex<Vec<u32>>) {
    let mut header = [0_u8; 8];
    let mut payload = Vec::new();
    let (mut reg_id, mut comp_id, mut manager_id, mut device_id) = (None, None, None, None);
    let mut next_offer = 0xFF00_0000_u32;
    while stream.read_exact(&mut header).is_ok() {
        let object = u32::from_ne_bytes([header[0], header[1], header[2], header[3]]);
        let word = u32::from_ne_bytes([header[4], header[5], header[6], header[7]]);
        let size = (word >> 16) as usize;
        let opcode = word & 0xFFFF;
        if size < 8 {
            break;
        }
        payload.resize(size - 8, 0);
        if stream.read_exact(&mut payload).is_err() {
            break;
        }
        if object == 1 && opcode == 1 && payload.len() >= 4 {
            let reg = u32::from_ne_bytes([payload[0], payload[1], payload[2], payload[3]]);
            reg_id = Some(reg);
            write_wl_global(&mut stream, reg, 1, "wl_compositor", 4);
            write_wl_global(&mut stream, reg, 2, "xdg_wm_base", 3);
            write_wl_global(&mut stream, reg, 3, "meridian_canvas_manager_v1", 1);
            write_wl_global(&mut stream, reg, 4, "wl_seat", 5);
            write_wl_global(&mut stream, reg, 5, "wl_data_device_manager", 3);
        } else if object == 1 && opcode == 0 && payload.len() >= 4 {
            let cb = u32::from_ne_bytes([payload[0], payload[1], payload[2], payload[3]]);
            let mut reply = Vec::with_capacity(24);
            reply.extend_from_slice(&cb.to_ne_bytes());
            reply.extend_from_slice(&(12_u32 << 16).to_ne_bytes());
            reply.extend_from_slice(&0_u32.to_ne_bytes());
            reply.extend_from_slice(&1_u32.to_ne_bytes());
            reply.extend_from_slice(&((12_u32 << 16) | 1).to_ne_bytes());
            reply.extend_from_slice(&cb.to_ne_bytes());
            let _ = stream.write_all(&reply);
        } else if Some(object) == reg_id && opcode == 0 && payload.len() >= 8 {
            let name = u32::from_ne_bytes([payload[0], payload[1], payload[2], payload[3]]);
            let tail = payload.len() - 4;
            let new_id = u32::from_ne_bytes([
                payload[tail],
                payload[tail + 1],
                payload[tail + 2],
                payload[tail + 3],
            ]);
            if name == 1 {
                comp_id = Some(new_id);
            } else if name == 5 {
                manager_id = Some(new_id);
            }
        } else if Some(object) == manager_id && opcode == 1 && payload.len() >= 4 {
            device_id = Some(u32::from_ne_bytes([
                payload[0], payload[1], payload[2], payload[3],
            ]));
        } else if Some(object) == device_id && opcode == 0 && payload.len() >= 16 {
            let serial = u32::from_ne_bytes([payload[12], payload[13], payload[14], payload[15]]);
            drag_serials.lock().expect("drag serials").push(serial);
        } else if Some(object) == comp_id
            && opcode == 0
            && payload.len() >= 4
            && let Some(device) = device_id
        {
            let surf = u32::from_ne_bytes([payload[0], payload[1], payload[2], payload[3]]);
            send_dnd_enter(&mut stream, device, next_offer, surf);
            next_offer += 1;
        }
    }
}

struct JoinOnDrop(Option<std::thread::JoinHandle<()>>);

impl Drop for JoinOnDrop {
    fn drop(&mut self) {
        if let Some(handle) = self.0.take() {
            let _ = handle.join();
        }
    }
}

struct CarryHarness {
    display: Display,
    drag_serials: Arc<std::sync::Mutex<Vec<u32>>>,
    _loop: meridian_loop::Loop,
    _server: JoinOnDrop,
}

impl CarryHarness {
    fn new() -> Self {
        let looping = meridian_loop::Loop::new().expect("loop");
        let (client, server_sock) = UnixStream::pair().expect("socket pair");
        let drag_serials = Arc::new(std::sync::Mutex::new(Vec::new()));
        let recorded = Arc::clone(&drag_serials);
        let server = std::thread::spawn(move || run_carry_stub_server(server_sock, &recorded));
        let display = Display::from_socket(client).expect("display");
        Self {
            display,
            drag_serials,
            _loop: looping,
            _server: JoinOnDrop(Some(server)),
        }
    }

    fn roundtrip(&self) {
        self.display.roundtrip();
    }

    fn create_surface(&self) -> (WlSurface, SurfaceShared) {
        let shared = self.display.shared();
        let told = SurfaceShared::default();
        let surface = shared
            .globals
            .compositor
            .create_surface(&shared.handle, Arc::clone(&told));
        (surface, told)
    }

    fn drain_drag_phases(told: &SurfaceShared) -> Vec<DropPhase> {
        told.lock()
            .expect("surface told")
            .input
            .drain(..)
            .filter_map(|(input, _)| match input {
                Input::DragData(carry) => Some(carry.phase),
                _ => None,
            })
            .collect()
    }
}

#[test]
fn a_uri_list_is_read_a_line_each_but_for_comments() {
    let list = "# from a file manager\r\nfile:///a\r\nfile:///b%20c\r\n";
    assert_eq!(super::uris(list), ["file:///a", "file:///b%20c"]);
}

#[test]
fn text_carried_internally_is_offered_as_its_own_type_alone() {
    use crate::view::DropData;
    let internal = super::offered(&DropData::Internal("place".to_owned()));
    assert_eq!(internal, [super::INTERNAL]);
    let files = super::offered(&DropData::Files(Vec::new()));
    assert!(files.contains(&super::FILES) && files.contains(&"text/plain"));
}

#[test]
fn overlapping_drop_read_destroys_prior_offer_and_emits_left() {
    let harness = CarryHarness::new();
    let (_surface_one, told_one) = harness.create_surface();
    harness.roundtrip();
    let offer_one = harness
        .display
        .shared()
        .heard
        .borrow()
        .taking
        .over
        .as_ref()
        .expect("first offer over")
        .offer
        .clone();
    let _ = CarryHarness::drain_drag_phases(&told_one);

    harness.display.take_carried(Taken {
        taken: true,
        prefers: Some(DropAction::Copy),
    });
    heard(
        &mut harness.display.shared().heard.borrow_mut(),
        wl_data_device::Event::Drop,
    );
    harness.display.read_dropped();
    assert!(
        offer_one.is_alive(),
        "first offer stays alive while reading"
    );

    let (_surface_two, told_two) = harness.create_surface();
    harness.roundtrip();
    let offer_two = harness
        .display
        .shared()
        .heard
        .borrow()
        .taking
        .over
        .as_ref()
        .expect("second offer over")
        .offer
        .clone();
    let _ = CarryHarness::drain_drag_phases(&told_two);

    harness.display.take_carried(Taken {
        taken: true,
        prefers: Some(DropAction::Copy),
    });
    heard(
        &mut harness.display.shared().heard.borrow_mut(),
        wl_data_device::Event::Drop,
    );
    harness.display.read_dropped();

    assert!(
        !offer_one.is_alive(),
        "superseded in-flight drop offer must be destroyed"
    );
    let phases_one = CarryHarness::drain_drag_phases(&told_one);
    assert!(
        phases_one.iter().any(|p| matches!(p, DropPhase::Left)),
        "superseded drop target must receive DropPhase::Left, got {phases_one:?}"
    );
    assert!(
        offer_two.is_alive(),
        "replacement drop offer must remain alive"
    );
}

#[test]
fn stale_source_events_and_cancel_do_not_clobber_newer_own_drag() {
    let harness = CarryHarness::new();
    let (surface, _) = harness.create_surface();
    let (icon, _) = harness.create_surface();
    {
        let shared = harness.display.shared();
        let mut heard = shared.heard.borrow_mut();
        let seat = heard.seats[0].clone();
        heard.pressed = Some((seat, 1));
    }

    let first = harness
        .display
        .lift(
            Finger::Pointer,
            DropData::Text("first".into()),
            false,
            false,
            &surface,
            &icon,
        )
        .expect("first drag");
    let second = harness
        .display
        .lift(
            Finger::Pointer,
            DropData::Text("second".into()),
            false,
            false,
            &surface,
            &icon,
        )
        .expect("second drag");

    {
        let shared = harness.display.shared();
        let mut heard = shared.heard.borrow_mut();
        <Heard as Dispatch<WlDataSource, Arc<Load>>>::event(
            &mut heard,
            &first.source,
            wl_data_source::Event::Cancelled,
            &first.load,
            &shared.connection,
            &shared.handle,
        );
        let active = heard
            .taking
            .own
            .as_ref()
            .expect("stale Cancelled must not clear newer own drag");
        assert!(Arc::ptr_eq(active, &second.load));
    }

    harness.display.cancel(first);
    {
        let shared = harness.display.shared();
        let heard = shared.heard.borrow();
        let active = heard
            .taking
            .own
            .as_ref()
            .expect("stale Display::cancel must not clear newer own drag");
        assert!(Arc::ptr_eq(active, &second.load));
    }

    harness.display.cancel(second);
    assert!(
        harness.display.shared().heard.borrow().taking.own.is_none(),
        "canceling the active drag must clear taking.own"
    );
}

#[test]
fn source_action_events_update_lifted_action_and_clear_when_unaccepted() {
    use wayland_client::WEnum;

    let harness = CarryHarness::new();
    let (surface, _) = harness.create_surface();
    let (icon, _) = harness.create_surface();
    {
        let shared = harness.display.shared();
        let mut heard = shared.heard.borrow_mut();
        let seat = heard.seats[0].clone();
        heard.pressed = Some((seat, 1));
    }
    let lifted = harness
        .display
        .lift(
            Finger::Pointer,
            DropData::Files(vec!["file:///tmp/a".into()]),
            false,
            false,
            &surface,
            &icon,
        )
        .expect("lifted drag");
    assert_eq!(lifted.action(), None);

    let send_event = |event: wl_data_source::Event| {
        let shared = harness.display.shared();
        let mut heard = shared.heard.borrow_mut();
        heard.changed = false;
        <Heard as Dispatch<WlDataSource, Arc<Load>>>::event(
            &mut heard,
            &lifted.source,
            event,
            &lifted.load,
            &shared.connection,
            &shared.handle,
        );
        heard.changed
    };

    assert!(send_event(wl_data_source::Event::Target {
        mime_type: Some("text/uri-list".to_owned()),
    }));
    assert!(send_event(wl_data_source::Event::Action {
        dnd_action: WEnum::Value(DndAction::Copy),
    }));
    assert_eq!(lifted.action(), Some(DropAction::Copy));

    assert!(send_event(wl_data_source::Event::Action {
        dnd_action: WEnum::Value(DndAction::Move),
    }));
    assert_eq!(lifted.action(), Some(DropAction::Move));

    assert!(send_event(wl_data_source::Event::Action {
        dnd_action: WEnum::Value(DndAction::Ask),
    }));
    assert_eq!(lifted.action(), Some(DropAction::Ask));

    assert!(send_event(wl_data_source::Event::Target {
        mime_type: None
    }));
    assert_eq!(
        lifted.action(),
        None,
        "leaving an accepting target clears negotiated action"
    );

    assert!(send_event(wl_data_source::Event::Target {
        mime_type: Some("text/uri-list".to_owned()),
    }));
    assert!(send_event(wl_data_source::Event::Action {
        dnd_action: WEnum::Value(DndAction::empty()),
    }));
    assert_eq!(lifted.action(), None);

    harness.display.cancel(lifted);
}

fn dispatch_touch_event(
    display: &Display,
    touch: &wayland_client::protocol::wl_touch::WlTouch,
    event: wayland_client::protocol::wl_touch::Event,
) {
    use std::sync::Mutex;
    use wayland_client::protocol::wl_touch::WlTouch;

    let shared = display.shared();
    let mut heard = shared.heard.borrow_mut();
    let touching = touch.data::<Mutex<seat::Touching>>().expect("touching");
    <Heard as Dispatch<WlTouch, Mutex<seat::Touching>>>::event(
        &mut heard,
        touch,
        event,
        touching,
        &shared.connection,
        &shared.handle,
    );
}

fn enable_seat_touch(display: &Display) -> wayland_client::protocol::wl_touch::WlTouch {
    use std::sync::Mutex;
    use wayland_client::{
        WEnum,
        protocol::wl_seat::{self, Capability, WlSeat},
    };

    let shared = display.shared();
    let mut heard = shared.heard.borrow_mut();
    let seat = heard.seats[0].clone();
    let devices = seat.data::<Mutex<seat::Devices>>().expect("seat devices");
    <Heard as Dispatch<WlSeat, Mutex<seat::Devices>>>::event(
        &mut heard,
        &seat,
        wl_seat::Event::Capabilities {
            capabilities: WEnum::Value(Capability::Touch),
        },
        devices,
        &shared.connection,
        &shared.handle,
    );
    devices.lock().expect("devices").touch().expect("touch")
}

#[test]
fn multitouch_drag_uses_dragging_fingers_own_serial_and_clears_on_up() {
    use wayland_client::protocol::wl_touch;

    let harness = CarryHarness::new();
    let (surface, _) = harness.create_surface();
    let (icon, _) = harness.create_surface();
    let touch = enable_seat_touch(&harness.display);

    dispatch_touch_event(
        &harness.display,
        &touch,
        wl_touch::Event::Down {
            serial: 101,
            time: 10,
            surface: surface.clone(),
            id: 1,
            x: 20.0,
            y: 20.0,
        },
    );
    // Second finger taps with a newer serial, overwriting heard.pressed.
    dispatch_touch_event(
        &harness.display,
        &touch,
        wl_touch::Event::Down {
            serial: 202,
            time: 20,
            surface: surface.clone(),
            id: 2,
            x: 60.0,
            y: 20.0,
        },
    );
    assert_eq!(
        harness
            .display
            .shared()
            .heard
            .borrow()
            .pressed
            .as_ref()
            .map(|(_, s)| *s),
        Some(202)
    );

    let lift_text = |finger: Finger, label: &str| {
        harness.display.lift(
            finger,
            DropData::Text(label.into()),
            false,
            false,
            &surface,
            &icon,
        )
    };
    let lifted = lift_text(Finger::Touch(1), "finger-one").expect("finger 1 drag");
    harness.roundtrip();
    assert_eq!(
        *harness.drag_serials.lock().expect("drag serials"),
        vec![101],
        "start_drag must send finger 1's own touch-down serial, not finger 2's"
    );
    harness.display.cancel(lifted);

    // Lifting finger 1 clears its serial while leaving finger 2 intact.
    dispatch_touch_event(
        &harness.display,
        &touch,
        wl_touch::Event::Up {
            serial: 203,
            time: 30,
            id: 1,
        },
    );
    assert!(
        lift_text(Finger::Touch(1), "gone").is_none(),
        "lifted finger must not reuse another finger's serial"
    );
    let lifted_two = lift_text(Finger::Touch(2), "finger-two").expect("finger 2 drag");
    harness.roundtrip();
    assert_eq!(
        *harness.drag_serials.lock().expect("drag serials"),
        vec![101, 202]
    );
    harness.display.cancel(lifted_two);
}

#[test]
fn ask_drop_resolves_to_move_when_source_lacks_copy_and_cancels_when_empty() {
    assert_eq!(
        resolve_ask_action(DndAction::Move | DndAction::Ask),
        Some(DndAction::Move)
    );
    assert_eq!(
        resolve_ask_action(DndAction::Copy | DndAction::Move | DndAction::Ask),
        Some(DndAction::Copy)
    );
    assert_eq!(resolve_ask_action(DndAction::Ask), None);
    assert_eq!(resolve_ask_action(DndAction::empty()), None);
}
