use std::{
    env,
    fs::{self, File},
    io::{Read, Seek},
    os::fd::AsFd,
    path::{Path, PathBuf},
    rc::Rc,
};

use meridian_loop::Source;
use rustix::event::epoll;

use super::Shared;

const BUILT_IN: &str = "built-in";

pub(super) fn sysfs() -> PathBuf {
    env::var_os("MERIDIAN_SYSFS").map_or_else(|| PathBuf::from("/sys"), PathBuf::from)
}

pub(super) fn devices() -> PathBuf {
    env::var_os("MERIDIAN_DEV").map_or_else(|| PathBuf::from("/dev"), PathBuf::from)
}

pub(super) struct Backlight {
    pub(super) name: String,
    pub(super) max: u32,
    pub(super) connector: String,
}

impl Backlight {
    pub(super) fn find(sysfs: &Path) -> Option<Self> {
        const TYPES: [&str; 3] = ["firmware", "platform", "raw"];
        let backlights = sysfs.join("class/backlight");
        let name = fs::read_dir(&backlights)
            .ok()?
            .filter_map(Result::ok)
            .filter_map(|entry| {
                let kind = read(&entry.path().join("type"))?;
                let rank = TYPES.iter().position(|known| *known == kind)?;
                Some((rank, entry.file_name().into_string().ok()?))
            })
            .min()?
            .1;
        let max = number(&backlights.join(&name).join("max_brightness"))?;
        (max > 0).then(|| Self {
            name,
            max,
            connector: built_in_connector(sysfs).unwrap_or_else(|| BUILT_IN.to_owned()),
        })
    }

    pub(super) fn actual(&self, sysfs: &Path) -> PathBuf {
        sysfs
            .join("class/backlight")
            .join(&self.name)
            .join("actual_brightness")
    }

    fn bl_power(&self, sysfs: &Path) -> PathBuf {
        sysfs
            .join("class/backlight")
            .join(&self.name)
            .join("bl_power")
    }

    /// Reads `actual_brightness` only while the backlight is powered on,
    /// ignoring blanking transitions that report `0` or non-zero `bl_power`.
    pub(super) fn lit_actual(&self, sysfs: &Path) -> Option<u32> {
        if number(&self.bl_power(sysfs)).is_some_and(|power| power != 0) {
            return None;
        }
        number(&self.actual(sysfs)).filter(|&value| value > 0)
    }
}

fn built_in_connector(sysfs: &Path) -> Option<String> {
    let mut connectors: Vec<String> = fs::read_dir(sysfs.join("class/drm"))
        .ok()?
        .filter_map(Result::ok)
        .filter(|entry| read(&entry.path().join("status")).as_deref() == Some("connected"))
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let (_, connector) = name.split_once('-')?;
            meridian_displays::is_built_in(connector).then(|| connector.to_owned())
        })
        .collect();
    connectors.sort();
    connectors.into_iter().next()
}

fn read(path: &Path) -> Option<String> {
    Some(fs::read_to_string(path).ok()?.trim().to_owned())
}

pub(super) fn number(path: &Path) -> Option<u32> {
    read(path)?.parse().ok()
}

/// Watches `actual_brightness`, whose pollers the kernel wakes with a
/// priority event when the firmware changes it. The loop waits only for
/// files to read, so it waits for this one through an epoll of its own,
/// readable while the event is there.
pub(super) fn watch(shared: &Rc<Shared>) -> Option<Source> {
    let mut file = File::open(shared.backlight.as_ref()?.actual(&shared.sysfs)).ok()?;
    // Read once, so that only a change wakes the watch.
    let mut contents = Vec::new();
    file.read_to_end(&mut contents).ok()?;
    let poller = epoll::create(epoll::CreateFlags::CLOEXEC).ok()?;
    epoll::add(
        &poller,
        &file,
        epoll::EventData::new_u64(0),
        epoll::EventFlags::PRI | epoll::EventFlags::ERR,
    )
    .ok()?;
    let readable = poller.as_fd().try_clone_to_owned().ok()?;
    let shared = Rc::downgrade(shared);
    let watching = meridian_loop::readable(readable, move || {
        let mut events = Vec::with_capacity(1);
        let _ = epoll::wait(
            &poller,
            rustix::buffer::spare_capacity(&mut events),
            Some(&rustix::time::Timespec::default()),
        );
        contents.clear();
        let _ = file.rewind().and_then(|()| file.read_to_end(&mut contents));
        if let Some(shared) = shared.upgrade() {
            // With no level on its way, it was not set from here: the
            // firmware's own keys, or another program.
            let elsewhere = !shared.backlight_queue.is_busy();
            if shared.refresh()
                && elsewhere
                && let Some(backlight) = shared.backlight()
            {
                shared.tell_set_by_hand(shared.backlight_level(backlight));
            }
        }
        true
    });
    watching
        .inspect_err(|error| tracing::warn!("the backlight is not followed: {error}"))
        .ok()
}
