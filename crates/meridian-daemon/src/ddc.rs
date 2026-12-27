//! DDC/CI: asking a display for its brightness, and setting it, over the
//! I²C bus its cable carries. Displays answer slowly and not always, so
//! every exchange waits as long as the standard asks, and one that goes
//! wrong is tried again. All of it blocks: it runs off the main loop.

use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    os::fd::AsFd,
    path::{Path, PathBuf},
    thread,
    time::Duration,
};

const DISPLAY: usize = 0x37;
/// The display's address as the first byte of what it is sent is checked
/// against.
const DISPLAY_WRITE: u8 = 0x6E;
const HOST: u8 = 0x51;
const HOST_READ: u8 = 0x50;
const LUMINANCE: u8 = 0x10;
const GET_VCP: u8 = 0x01;
const VCP_REPLY: u8 = 0x02;
const SET_VCP: u8 = 0x03;
const I2C_SLAVE: rustix::ioctl::Opcode = 0x0703;
/// How long a display may take to have its reply ready.
const REPLY_WAIT: Duration = Duration::from_millis(40);
/// How long a display may take to act on a setting before it is asked
/// anything more.
const SET_WAIT: Duration = Duration::from_millis(50);
const TRIES: usize = 5;
/// How long a display is left alone after an exchange that went wrong.
const RETRY_WAIT: Duration = Duration::from_millis(50);

/// Where a display's bytes go and come from.
pub trait Channel {
    fn send(&mut self, bytes: &[u8]) -> io::Result<()>;
    fn receive(&mut self, bytes: &mut [u8]) -> io::Result<()>;
}

/// A display plugged in by cable, and the I²C devices of its connector.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    /// The connector's name, as the compositor names outputs: DP-1.
    pub connector: String,
    /// The sysfs `status` path paired with this exact `cardN-<connector>` entry.
    pub status_path: PathBuf,
    /// To be tried in turn: which one reaches the display depends on the
    /// driver and the cable.
    pub devices: Vec<PathBuf>,
}

fn card_index(prefix: &str) -> u32 {
    prefix
        .strip_prefix("card")
        .and_then(|digits| digits.parse::<u32>().ok())
        .unwrap_or(u32::MAX)
}

/// The displays plugged into connectors under `drm` (/sys/class/drm) that
/// are not built in, with their devices under `dev` (/dev).
pub fn find(drm: &Path, dev: &Path) -> Vec<Found> {
    let Ok(entries) = fs::read_dir(drm) else {
        return Vec::new();
    };
    let mut found: Vec<(u32, String, Found)> = entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let (card, connector) = name.split_once('-')?;
            if connector.starts_with("Writeback") || meridian_displays::is_built_in(connector) {
                return None;
            }
            let path = entry.path();
            let devices: Vec<PathBuf> = buses_of(&path)
                .into_iter()
                .map(|bus| dev.join(bus))
                .collect();
            if devices.is_empty() {
                return None;
            }
            let candidate = Found {
                connector: connector.to_owned(),
                status_path: path.join("status"),
                devices,
            };
            let status = fs::read_to_string(&candidate.status_path).ok()?;
            (status.trim() == "connected").then_some((card_index(card), name, candidate))
        })
        .collect();
    found.sort_by(|a, b| {
        a.2.connector
            .cmp(&b.2.connector)
            .then_with(|| a.0.cmp(&b.0))
            .then_with(|| a.1.cmp(&b.1))
    });
    let mut unique: Vec<Found> = found.into_iter().map(|(_, _, entry)| entry).collect();
    unique.dedup_by(|a, b| a.connector == b.connector);
    unique
}

fn buses_of(connector: &Path) -> Vec<String> {
    let linked = fs::read_link(connector.join("ddc"))
        .ok()
        .and_then(|target| target.file_name()?.to_str().map(str::to_owned));
    let mut beside: Vec<String> = fs::read_dir(connector)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| {
            name.strip_prefix("i2c-")
                .is_some_and(|number| number.parse::<u32>().is_ok())
        })
        .collect();
    beside.sort();
    linked
        .into_iter()
        .chain(beside)
        .fold(Vec::new(), |mut buses, bus| {
            if !buses.contains(&bus) {
                buses.push(bus);
            }
            buses
        })
}

/// A display's I²C device, opened for DDC/CI.
pub struct Device(File);

impl Device {
    #[expect(
        unsafe_code,
        reason = "choosing the display's address on the bus is an ioctl"
    )]
    pub fn open(path: &Path) -> io::Result<Self> {
        let file = OpenOptions::new().read(true).write(true).open(path)?;
        // SAFETY: I2C_SLAVE takes the address as an integer argument, and
        // 0x37 is a valid 7-bit address.
        unsafe {
            rustix::ioctl::ioctl(
                file.as_fd(),
                rustix::ioctl::IntegerSetter::<I2C_SLAVE>::new_usize(DISPLAY),
            )?;
        }
        Ok(Self(file))
    }
}

impl Channel for Device {
    fn send(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.0.write_all(bytes)
    }

    fn receive(&mut self, bytes: &mut [u8]) -> io::Result<()> {
        self.0.read_exact(bytes)
    }
}

/// Opens every accessible I²C device in `paths`, preserving the last open error
/// if none can be opened.
pub fn open_devices(paths: &[PathBuf]) -> io::Result<Vec<(PathBuf, Device)>> {
    let mut opened = Vec::with_capacity(paths.len());
    let mut last = io::Error::new(io::ErrorKind::NotFound, "no I2C bus");
    for path in paths {
        match Device::open(path) {
            Ok(device) => opened.push((path.clone(), device)),
            Err(error) => {
                last = io::Error::new(error.kind(), format!("{}: {error}", path.display()));
            }
        }
    }
    if opened.is_empty() {
        return Err(last);
    }
    Ok(opened)
}

/// The brightness a display has, and the most it can have.
pub fn brightness(channel: &mut impl Channel) -> io::Result<(u16, u16)> {
    tried(|| brightness_once(channel))
}

/// Single-attempt brightness read without retries.
pub fn brightness_once(channel: &mut impl Channel) -> io::Result<(u16, u16)> {
    channel.send(&request(&[GET_VCP, LUMINANCE]))?;
    thread::sleep(REPLY_WAIT);
    let mut reply = [0; 11];
    channel.receive(&mut reply)?;
    read_reply(&reply)
}

/// Sets a display's brightness, out of the most it said it can have.
pub fn set_brightness(channel: &mut impl Channel, value: u16) -> io::Result<()> {
    tried(|| set_brightness_once(channel, value))
}

/// Single-attempt brightness write without retries.
pub fn set_brightness_once(channel: &mut impl Channel, value: u16) -> io::Result<()> {
    let [high, low] = value.to_be_bytes();
    channel.send(&request(&[SET_VCP, LUMINANCE, high, low]))?;
    thread::sleep(SET_WAIT);
    Ok(())
}

/// Runs a single-attempt `exchange` round-robin across `channels` so a dead
/// candidate bus fails once instead of exhausting all retries before a working
/// bus is tried, returning the winning channel and its answer.
pub fn try_channels<C, T>(
    mut channels: Vec<C>,
    mut exchange: impl FnMut(&mut C) -> io::Result<T>,
) -> io::Result<(C, T)> {
    if channels.is_empty() {
        return Err(io::Error::new(io::ErrorKind::NotFound, "no I2C bus"));
    }
    let mut last = None;
    for attempt in 0..TRIES {
        if attempt > 0 {
            thread::sleep(RETRY_WAIT);
        }
        for index in 0..channels.len() {
            match exchange(&mut channels[index]) {
                Ok(answer) => return Ok((channels.swap_remove(index), answer)),
                // A display that has no brightness to give says so each time.
                Err(error) if error.kind() == io::ErrorKind::Unsupported => return Err(error),
                Err(error) => last = Some(error),
            }
        }
    }
    Err(last.unwrap_or_else(|| io::Error::other("no tries")))
}

fn tried<T>(mut exchange: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    let mut last = None;
    for attempt in 0..TRIES {
        if attempt > 0 {
            thread::sleep(RETRY_WAIT);
        }
        match exchange() {
            Ok(answer) => return Ok(answer),
            // A display that has no brightness to give says so each time.
            Err(error) if error.kind() == io::ErrorKind::Unsupported => return Err(error),
            Err(error) => last = Some(error),
        }
    }
    Err(last.unwrap_or_else(|| io::Error::other("no tries")))
}

fn request(payload: &[u8]) -> Vec<u8> {
    let length = 0x80 | u8::try_from(payload.len()).expect("a short payload");
    let mut bytes = vec![HOST, length];
    bytes.extend_from_slice(payload);
    bytes.push(checksum(DISPLAY_WRITE, &bytes));
    bytes
}

fn checksum(from: u8, bytes: &[u8]) -> u8 {
    bytes.iter().fold(from, |sum, byte| sum ^ byte)
}

fn read_reply(reply: &[u8; 11]) -> io::Result<(u16, u16)> {
    let invalid = |what: &str| io::Error::new(io::ErrorKind::InvalidData, what.to_owned());
    // A display not ready yet sends an empty message.
    if reply[1] == 0x80 {
        return Err(invalid("the display was not ready"));
    }
    if reply[1] != 0x88 || reply[2] != VCP_REPLY || reply[4] != LUMINANCE {
        return Err(invalid("not a reply about brightness"));
    }
    if checksum(HOST_READ, &reply[..10]) != reply[10] {
        return Err(invalid("the reply's checksum is wrong"));
    }
    if reply[3] != 0 {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "the display has no brightness to set",
        ));
    }
    let most = u16::from_be_bytes([reply[6], reply[7]]);
    let current = u16::from_be_bytes([reply[8], reply[9]]);
    if most == 0 {
        return Err(invalid("the display says its brightness goes up to 0"));
    }
    Ok((current, most))
}

#[cfg(test)]
pub(crate) mod tests;
