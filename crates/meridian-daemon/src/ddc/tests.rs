use std::{
    collections::VecDeque,
    io,
    os::unix::fs::symlink,
    path::{Path, PathBuf},
};

use super::{
    Channel, Found, HOST_READ, brightness, brightness_once, checksum, find, request,
    set_brightness, set_brightness_once, try_channels,
};

pub(crate) struct Display {
    pub(crate) brightness: u16,
    most: u16,
    busy: usize,
    unsupported: bool,
    garbled: usize,
    reply: VecDeque<u8>,
    sent: Vec<Vec<u8>>,
}

impl Display {
    pub(crate) fn new(brightness: u16) -> Self {
        Self {
            brightness,
            most: 100,
            busy: 0,
            unsupported: false,
            garbled: 0,
            reply: VecDeque::new(),
            sent: Vec::new(),
        }
    }
}

impl Channel for Display {
    fn send(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.sent.push(bytes.to_vec());
        let (body, sum) = bytes.split_at(bytes.len() - 1);
        assert_eq!(checksum(0x6E, body), sum[0], "the request's checksum");
        assert_eq!(usize::from(body[1] & 0x7F), body.len() - 2, "its length");
        match body[2..] {
            [0x01, 0x10] => {
                let busy = self.busy > 0;
                let mut reply = if busy {
                    self.busy -= 1;
                    vec![0x6E, 0x80]
                } else {
                    let [most_high, most_low] = self.most.to_be_bytes();
                    let [high, low] = self.brightness.to_be_bytes();
                    let result = u8::from(self.unsupported);
                    vec![
                        0x6E, 0x88, 0x02, result, 0x10, 0x00, most_high, most_low, high, low,
                    ]
                };
                let mut sum = checksum(HOST_READ, &reply);
                if !busy && self.garbled > 0 {
                    self.garbled -= 1;
                    sum ^= 0xFF;
                }
                reply.push(sum);
                reply.resize(11, 0);
                self.reply = reply.into();
            }
            [0x03, 0x10, high, low] => self.brightness = u16::from_be_bytes([high, low]),
            _ => panic!("an unknown request {body:02x?}"),
        }
        Ok(())
    }

    fn receive(&mut self, bytes: &mut [u8]) -> io::Result<()> {
        for byte in bytes {
            *byte = self.reply.pop_front().unwrap_or(0);
        }
        Ok(())
    }
}

#[test]
fn requests_carry_their_length_and_checksum() {
    // As sent by other tools to ask for brightness.
    assert_eq!(request(&[0x01, 0x10]), [0x51, 0x82, 0x01, 0x10, 0xAC]);
}

#[test]
fn a_display_tells_its_brightness_and_takes_another() {
    let mut display = Display::new(40);
    assert_eq!(brightness(&mut display).unwrap(), (40, 100));
    set_brightness(&mut display, 75).unwrap();
    assert_eq!(display.brightness, 75);
    assert_eq!(brightness(&mut display).unwrap(), (75, 100));
}

#[test]
fn a_display_not_ready_or_misheard_is_asked_again() {
    let mut display = Display::new(40);
    display.busy = 1;
    display.garbled = 1;
    assert_eq!(brightness(&mut display).unwrap(), (40, 100));
    assert_eq!(display.sent.len(), 3);
}

#[test]
fn a_display_too_busy_for_long_is_given_up_on() {
    let mut display = Display::new(40);
    display.busy = 5;
    assert!(brightness(&mut display).is_err());
    assert_eq!(display.sent.len(), 5);
}

#[test]
fn a_display_without_brightness_is_asked_once() {
    let mut display = Display::new(40);
    display.unsupported = true;
    let error = brightness(&mut display).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::Unsupported);
    assert_eq!(display.sent.len(), 1);
}

fn connector(drm: &Path, name: &str, status: &str, bus: Option<&str>) {
    let path = drm.join(name);
    std::fs::create_dir_all(&path).unwrap();
    std::fs::write(path.join("status"), format!("{status}\n")).unwrap();
    if let Some(bus) = bus {
        symlink(format!("../../i2c/{bus}"), path.join("ddc")).unwrap();
    }
}

#[test]
fn displays_plugged_in_are_found_by_their_connectors() {
    let root = tempfile::tempdir().unwrap();
    let drm = root.path().join("drm");
    connector(&drm, "card1-DP-1", "connected", Some("i2c-5"));
    connector(&drm, "card1-HDMI-A-1", "disconnected", Some("i2c-6"));
    connector(&drm, "card1-eDP-1", "connected", Some("i2c-7"));
    connector(&drm, "card1-DP-2", "connected", None);
    std::fs::create_dir_all(drm.join("card1-DP-2/i2c-9")).unwrap();
    connector(&drm, "card1-DP-3", "connected", Some("i2c-3"));
    std::fs::create_dir_all(drm.join("card1-DP-3/i2c-8")).unwrap();
    connector(&drm, "card1-DP-4", "connected", None);
    connector(&drm, "card1-Writeback-1", "connected", None);
    std::fs::create_dir_all(drm.join("card1")).unwrap();
    let dev = PathBuf::from("/dev");
    assert_eq!(
        find(&drm, &dev),
        [
            Found {
                connector: "DP-1".to_owned(),
                status_path: drm.join("card1-DP-1/status"),
                devices: vec![dev.join("i2c-5")],
            },
            Found {
                connector: "DP-2".to_owned(),
                status_path: drm.join("card1-DP-2/status"),
                devices: vec![dev.join("i2c-9")],
            },
            Found {
                connector: "DP-3".to_owned(),
                status_path: drm.join("card1-DP-3/status"),
                devices: vec![dev.join("i2c-3"), dev.join("i2c-8")],
            },
        ]
    );
}

struct DeadBus(std::sync::Arc<std::sync::atomic::AtomicUsize>);

impl Channel for DeadBus {
    fn send(&mut self, _bytes: &[u8]) -> io::Result<()> {
        self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Err(io::Error::other("no device at 0x37"))
    }

    fn receive(&mut self, _bytes: &mut [u8]) -> io::Result<()> {
        Err(io::Error::other("no device at 0x37"))
    }
}

enum MockBus {
    Dead(DeadBus),
    Display(Display),
}

impl Channel for MockBus {
    fn send(&mut self, bytes: &[u8]) -> io::Result<()> {
        match self {
            Self::Dead(bus) => bus.send(bytes),
            Self::Display(display) => display.send(bytes),
        }
    }

    fn receive(&mut self, bytes: &mut [u8]) -> io::Result<()> {
        match self {
            Self::Dead(bus) => bus.receive(bytes),
            Self::Display(display) => display.receive(bytes),
        }
    }
}

#[test]
fn try_channels_moves_past_dead_bus_after_one_attempt() {
    let attempts = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let channels = vec![
        MockBus::Dead(DeadBus(std::sync::Arc::clone(&attempts))),
        MockBus::Display(Display::new(65)),
    ];
    let (winner, value) = try_channels(channels, brightness_once).unwrap();
    assert_eq!(value, (65, 100));
    assert_eq!(attempts.load(std::sync::atomic::Ordering::Relaxed), 1);
    assert!(matches!(winner, MockBus::Display(_)));

    attempts.store(0, std::sync::atomic::Ordering::Relaxed);
    let channels = vec![
        MockBus::Dead(DeadBus(std::sync::Arc::clone(&attempts))),
        MockBus::Display(Display::new(65)),
    ];
    let (mut winner, ()) = try_channels(channels, |bus| set_brightness_once(bus, 80)).unwrap();
    assert_eq!(attempts.load(std::sync::atomic::Ordering::Relaxed), 1);
    assert_eq!(brightness(&mut winner).unwrap(), (80, 100));
}

#[test]
fn try_channels_retries_when_working_bus_is_briefly_busy() {
    let mut display = Display::new(50);
    display.busy = 1;
    let channels = vec![
        MockBus::Dead(DeadBus(std::sync::Arc::new(
            std::sync::atomic::AtomicUsize::new(0),
        ))),
        MockBus::Display(display),
    ];
    let (_, value) = try_channels(channels, brightness_once).unwrap();
    assert_eq!(value, (50, 100));
}

#[test]
fn try_channels_stops_immediately_on_unsupported() {
    let mut unsupported = Display::new(40);
    unsupported.unsupported = true;
    let channels = vec![
        MockBus::Display(unsupported),
        MockBus::Display(Display::new(80)),
    ];
    let error = try_channels(channels, brightness_once).err().unwrap();
    assert_eq!(error.kind(), io::ErrorKind::Unsupported);
}
