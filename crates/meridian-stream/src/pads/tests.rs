use crate::uinput_device::Effect;
use evdev::{AbsoluteAxisCode, KeyCode};

use super::*;

const STICK: [u16; 2] = [AbsoluteAxisCode::ABS_X.0, AbsoluteAxisCode::ABS_Y.0];

#[test]
fn a_keyboard_key_or_mouse_button_is_no_pads_button() {
    assert!(is_a_pads_button(KeyCode::BTN_SOUTH.0));
    assert!(is_a_pads_button(KeyCode::BTN_TRIGGER.0));
    assert!(is_a_pads_button(KeyCode::BTN_DPAD_UP.0));
    assert!(!is_a_pads_button(KeyCode::KEY_A.0));
    assert!(!is_a_pads_button(KeyCode::BTN_LEFT.0));
    assert!(!is_a_pads_button(KeyCode::BTN_TOUCH.0));
}

#[test]
fn a_gamepad_is_one() {
    assert!(is_a_pad(&[KeyCode::BTN_SOUTH.0], &STICK));
}

#[test]
fn a_joystick_is_one() {
    assert!(is_a_pad(&[KeyCode::BTN_TRIGGER.0], &STICK));
}

#[test]
fn a_keyboard_is_none() {
    assert!(!is_a_pad(&[KeyCode::KEY_A.0], &[]));
}

#[test]
fn a_touchscreen_is_none() {
    assert!(!is_a_pad(
        &[KeyCode::BTN_TOUCH.0, KeyCode::BTN_SOUTH.0],
        &STICK
    ));
}

fn pad_with(name: &str, keys: &[KeyCode]) -> PadDescription {
    PadDescription {
        pad: 0,
        name: name.to_owned(),
        ids: (3, 1, 2, 3),
        rumble: true,
        keys: keys.iter().map(|key| key.0).collect(),
        axes: vec![PadAxis {
            code: AbsoluteAxisCode::ABS_X.0,
            value: 0,
            minimum: -1,
            maximum: 1,
            fuzz: 0,
            flat: 0,
            resolution: 0,
        }],
    }
}

#[test]
fn what_says_it_is_a_keyboard_is_not_made() {
    let refused = Mirror::made(&pad_with("keys", &[KeyCode::KEY_A]))
        .err()
        .unwrap();
    assert_eq!(refused.kind(), io::ErrorKind::InvalidInput);
}

#[test]
fn a_mirror_has_only_a_pads_buttons_and_a_name_that_fits() {
    let long = "x".repeat(200);
    let Ok(mut mirror) = Mirror::made(&pad_with(
        &long,
        &[KeyCode::BTN_SOUTH, KeyCode::KEY_A, KeyCode::BTN_LEFT],
    )) else {
        return;
    };
    let node = mirror
        .device
        .direct_mut()
        .enumerate_dev_nodes_blocking()
        .unwrap()
        .next()
        .unwrap()
        .unwrap();
    let seen = evdev::Device::open(node).unwrap();
    assert_eq!(
        seen.name().map(str::len),
        Some(uinput_protocol::MAX_PAD_NAME)
    );
    let keys: Vec<KeyCode> = seen.supported_keys().unwrap().iter().collect();
    assert_eq!(keys, [KeyCode::BTN_SOUTH]);
}

#[test]
fn a_rumble_is_told_again_then_stops_by_itself_when_told_no_more() {
    let Ok(mut mirror) = Mirror::made(&pad_with("rumbling", &[KeyCode::BTN_SOUTH])) else {
        return;
    };
    let node = mirror
        .device
        .direct_mut()
        .enumerate_dev_nodes_blocking()
        .unwrap()
        .next()
        .unwrap()
        .unwrap();
    let mut device = evdev::Device::open(node).unwrap();
    std::thread::sleep(Duration::from_millis(100));
    let client = std::thread::spawn(move || {
        let mut rumbling = Rumbling::default();
        let told = Rumble {
            pad: 0,
            strong: 40_000,
            weak: 1000,
        };
        rumbling.apply(&mut device, told).unwrap();
        let lasts = Duration::from_millis(u64::from(RUMBLE_LASTS));
        std::thread::sleep(lasts + RUMBLE_AGAIN_AFTER * 6);
    });
    let mut said = Vec::new();
    // The client leaving takes its effect away, which it waits to have answered.
    while !client.is_finished() {
        let mut ready = [PollFd::new(&mirror.device, PollFlags::IN)];
        let timeout = rustix::time::Timespec {
            tv_sec: 0,
            tv_nsec: 20_000_000,
        };
        poll(&mut ready, Some(&timeout)).unwrap();
        let readable = !ready[0].revents().is_empty();
        let now = Instant::now();
        if readable {
            mirror.heard(now).unwrap();
        }
        said.extend(mirror.rumble_to_tell(now));
    }
    client.join().unwrap();
    assert_eq!(said.first(), Some(&(40_000, 1000)), "{said:?}");
    let rumbling = said.iter().filter(|told| **told != (0, 0)).count();
    assert!(rumbling > 2, "{said:?}");
    assert_eq!(
        said.iter().filter(|told| **told == (0, 0)).count(),
        3,
        "{said:?}"
    );
    assert_eq!(said.last(), Some(&(0, 0)));
    assert!(!mirror.ff.has_effects(), "the client's effect is erased");
}

#[test]
fn an_effect_waits_rumbles_and_is_over_after_as_many_times_as_asked() {
    let effect = Effect {
        strong: 1,
        weak: 1,
        delay: Duration::from_millis(10),
        length: Duration::from_millis(20),
    };
    let at = Duration::from_millis;
    assert!(!effect.sounding(at(5)));
    assert!(effect.sounding(at(15)));
    assert!(!effect.sounding(at(35)), "waiting again");
    assert!(effect.sounding(at(45)));
    assert!(!effect.over(at(59), 2));
    assert!(effect.over(at(60), 2));
    let until_stopped = Effect {
        length: Duration::ZERO,
        ..effect
    };
    assert!(!until_stopped.sounding(at(5)));
    assert!(until_stopped.sounding(at(100_000)));
    assert!(!until_stopped.over(at(100_000), 1));
}

#[test]
fn what_rumbling_says_comes_back_as_it_went() {
    let rumble = Rumble {
        pad: 2,
        strong: 500,
        weak: 7,
    };
    assert_eq!(Rumble::read(&rumble.to_bytes()), Some(rumble));
    assert_eq!(Rumble::read(&rumble.to_bytes()[..5]), None);
}

#[test]
fn a_mirror_presses_what_it_is_told_and_lets_go() {
    let description = PadDescription {
        pad: 3,
        name: "mirrored pad".to_owned(),
        ids: (3, 0x045e, 0x028e, 0x110),
        rumble: false,
        keys: vec![KeyCode::BTN_SOUTH.0],
        axes: vec![PadAxis {
            code: AbsoluteAxisCode::ABS_X.0,
            value: 0,
            minimum: -32768,
            maximum: 32767,
            fuzz: 16,
            flat: 128,
            resolution: 0,
        }],
    };
    let Ok(mut mirror) = Mirror::made(&description) else {
        return;
    };
    let node = mirror
        .device
        .direct_mut()
        .enumerate_dev_nodes_blocking()
        .unwrap()
        .next()
        .unwrap()
        .unwrap();
    let seen = evdev::Device::open(node).unwrap();
    assert_eq!(seen.name(), Some("mirrored pad"));
    assert_eq!(seen.input_id().vendor(), 0x045e);
    assert!(is_a_pad(
        &seen
            .supported_keys()
            .unwrap()
            .iter()
            .map(|key| key.0)
            .collect::<Vec<_>>(),
        &seen
            .supported_absolute_axes()
            .unwrap()
            .iter()
            .map(|axis| axis.0)
            .collect::<Vec<_>>(),
    ));
    std::thread::sleep(std::time::Duration::from_millis(100));
    mirror.event(KEY, KeyCode::BTN_SOUTH.0, 1).unwrap();
    mirror
        .event(AXIS, AbsoluteAxisCode::ABS_X.0, 12000)
        .unwrap();
    mirror.event(SYNCHRONIZE, 0, 0).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(50));
    assert!(seen.get_key_state().unwrap().contains(KeyCode::BTN_SOUTH));
    let axis = |seen: &evdev::Device| seen.get_abs_state().unwrap()[0].value;
    assert_eq!(axis(&seen), 12000);
    mirror.let_go().unwrap();
    std::thread::sleep(std::time::Duration::from_millis(50));
    assert!(!seen.get_key_state().unwrap().contains(KeyCode::BTN_SOUTH));
    assert_eq!(axis(&seen), 0);
}

#[test]
fn something_with_only_buttons_is_none() {
    assert!(!is_a_pad(&[KeyCode::BTN_SOUTH.0], &[]));
}

fn helper_mirror(stream: UnixStream) -> Mirror {
    stream.set_nonblocking(true).unwrap();
    Mirror {
        device: PadBackend::Helper {
            stream,
            rumble_buf: Vec::new(),
            rumble: (0, 0),
            out_buf: VecDeque::new(),
        },
        waiting: Vec::new(),
        pressed: HashSet::new(),
        resting: HashMap::new(),
        moved: HashSet::new(),
        ff: ForceFeedback::default(),
        told_rumble: (0, 0),
        told_rumble_at: None,
        stops_left: 0,
    }
}

#[test]
fn helper_socket_eof_tears_down_pad_and_unregisters_fd() {
    let (client, helper) = UnixStream::pair().unwrap();
    let mut mirrors = Mirrors::default();
    mirrors.pads.insert(1, helper_mirror(client));
    assert_eq!(mirrors.waiting_on().len(), 1);

    drop(helper);
    assert!(mirrors.heard(1, Instant::now()));
    assert!(mirrors.waiting_on().is_empty());
    assert!(!mirrors.heard(1, Instant::now()));
}

#[test]
fn helper_socket_backpressure_keeps_frames_aligned_and_drains_on_writable() {
    let (client, mut helper) = UnixStream::pair().unwrap();
    let _ = rustix::net::sockopt::set_socket_send_buffer_size(&client, 4096);
    let _ = rustix::net::sockopt::set_socket_recv_buffer_size(&helper, 4096);
    helper.set_nonblocking(true).unwrap();

    let mut mirrors = Mirrors::default();
    mirrors.pads.insert(2, helper_mirror(client));

    // Send complete 2-frame reports until the kernel buffer pushes back.
    let mut sent_reports = 0_i32;
    while !mirrors.wants_write(2) && sent_reports < 50_000 {
        assert!(!mirrors.event(2, KEY, KeyCode::BTN_SOUTH.0, sent_reports));
        assert!(!mirrors.event(2, SYNCHRONIZE, 0, 0));
        sent_reports += 1;
    }
    assert!(mirrors.wants_write(2), "expected socket backpressure");
    // Queue one more report while backpressured so partial writes span frames.
    assert!(!mirrors.event(2, KEY, KeyCode::BTN_SOUTH.0, sent_reports));
    assert!(!mirrors.event(2, SYNCHRONIZE, 0, 0));
    sent_reports += 1;

    let mut received = Vec::new();
    let mut chunk = [0u8; 4096];
    for _ in 0..1000 {
        loop {
            match helper.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => received.extend_from_slice(&chunk[..n]),
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
                Err(error) => panic!("helper read failed: {error}"),
            }
        }
        if mirrors.wants_write(2) {
            assert!(!mirrors.flush_out(2));
        } else if received.len() == (sent_reports as usize) * 2 * uinput_protocol::EVENT_BYTES {
            break;
        }
    }

    assert!(!mirrors.wants_write(2));
    assert_eq!(
        received.len(),
        (sent_reports as usize) * 2 * uinput_protocol::EVENT_BYTES
    );
    for (index, pair) in received
        .as_chunks::<{ 2 * uinput_protocol::EVENT_BYTES }>()
        .0
        .iter()
        .enumerate()
    {
        let first: [u8; uinput_protocol::EVENT_BYTES] =
            pair[..uinput_protocol::EVENT_BYTES].try_into().unwrap();
        let sync: [u8; uinput_protocol::EVENT_BYTES] =
            pair[uinput_protocol::EVENT_BYTES..].try_into().unwrap();
        assert_eq!(
            uinput_protocol::decode_event(first),
            (KEY, KeyCode::BTN_SOUTH.0, i32::try_from(index).unwrap())
        );
        assert_eq!(uinput_protocol::decode_event(sync), (SYNCHRONIZE, 0, 0));
    }
}

#[test]
fn helper_socket_send_overflow_tears_down_pad() {
    let (client, _helper) = UnixStream::pair().unwrap();
    let _ = rustix::net::sockopt::set_socket_send_buffer_size(&client, 4096);
    let mut mirrors = Mirrors::default();
    mirrors.pads.insert(3, helper_mirror(client));

    let mut torn_down = false;
    for i in 0..100_000 {
        let _ = mirrors.event(3, KEY, KeyCode::BTN_SOUTH.0, i);
        if mirrors.event(3, SYNCHRONIZE, 0, 0) {
            torn_down = true;
            break;
        }
    }
    assert!(
        torn_down,
        "wedged helper pad must tear down when queue fills"
    );
    assert!(mirrors.waiting_on().is_empty());
}

#[test]
fn dropping_rumble_told_stops_gamepads_thread() {
    use crate::{
        hands::Way,
        net::secure::{Channel, SESSION, handshake, new_key},
    };
    use std::net::UdpSocket;

    let key_a = new_key().expect("key a");
    let key_b = new_key().expect("key b");
    let mut init = handshake(SESSION, &key_a, None, true).expect("init");
    let mut resp = handshake(SESSION, &key_b, None, false).expect("resp");
    let (mut msg, mut buf) = (vec![0u8; 1024], vec![0u8; 1024]);
    let n = init.write_message(&[], &mut msg).expect("m1");
    resp.read_message(&msg[..n], &mut buf).expect("r1");
    let n = resp.write_message(&[], &mut msg).expect("m2");
    init.read_message(&msg[..n], &mut buf).expect("r2");
    let n = init.write_message(&[], &mut msg).expect("m3");
    resp.read_message(&msg[..n], &mut buf).expect("r3");
    let channel = Arc::new(Channel::new(init).expect("channel"));
    let socket = Arc::new(UdpSocket::bind("127.0.0.1:0").expect("udp"));
    let pc = socket.local_addr().expect("addr");
    let link = Link::new(socket, Way { pc, channel }).expect("link");
    let (tx, _rx) = mpsc::channel();
    let said = ToPc::for_test(tx, link.clone());
    let taken = Arc::new(AtomicBool::new(false));

    let dir = tempfile::tempdir().expect("input dir");
    let told =
        follow_in(dir.path().to_path_buf(), link, Arc::clone(&taken), said).expect("follow starts");
    std::thread::sleep(Duration::from_millis(20));
    assert_eq!(
        Arc::strong_count(&taken),
        2,
        "gamepads thread should stay running while RumbleTold is alive"
    );
    drop(told);
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(
        Arc::strong_count(&taken),
        1,
        "gamepads thread must exit when RumbleTold is dropped"
    );
}

#[test]
fn next_unused_id_skips_active_slots_and_mirrors_respects_cap() {
    let mut open = HashMap::new();
    open.insert(0u8, 0u8);
    open.insert(1u8, 1u8);
    assert_eq!(next_unused_id(&open, 0), Some(2));
    assert_eq!(next_unused_id(&open, 255), Some(255));
    open.insert(255u8, 255u8);
    assert_eq!(next_unused_id(&open, 255), Some(2));

    let mut full = HashMap::new();
    for id in 0..=u8::MAX {
        full.insert(id, id);
    }
    assert_eq!(next_unused_id(&full, 0), None);

    let mut mirrors = Mirrors::default();
    let mut peers = Vec::new();
    for id in 0..MAX_MIRRORS {
        let (client, helper) = UnixStream::pair().expect("socket pair");
        mirrors.pads.insert(id as u8, helper_mirror(client));
        peers.push(helper);
    }
    let mut extra = pad_with("extra", &[KeyCode::BTN_SOUTH]);
    extra.pad = MAX_MIRRORS as u8;
    mirrors.add(&extra);
    assert_eq!(
        mirrors.pads.len(),
        MAX_MIRRORS,
        "Mirrors::add must refuse pads beyond MAX_MIRRORS"
    );
}
