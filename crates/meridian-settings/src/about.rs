//! What the device is and runs: its name, which the hostname service keeps
//! and renames, the system and Meridian's version, and the hardware, all of
//! it copied as text for a bug report.

use meridian_locale::tr;
use std::{
    fmt::Write as _,
    fs,
    path::{Path, PathBuf},
    rc::Rc,
};

use futures_util::StreamExt;
use meridian_toolkit::{
    Align, Sender, View, Widget, WidgetInput, WidgetLayout, WidgetLook, column, icon, label,
    sections,
};
use serde::Deserialize;

use crate::{
    bus::{self, Properties, get},
    rows::{group, property_row, text_row},
    window::{Message as Shown, Page, Preload, Ui},
};

const HOSTNAMED: &str = "org.freedesktop.hostname1";
const HOSTNAMED_PATH: &str = "/org/freedesktop/hostname1";
const NAME: &str = "about:name";
const MARK: f32 = 96.0;
const VERSION: &str = env!("CARGO_PKG_VERSION");

const UNFILLED: [&str; 12] = [
    "",
    "to be filled by o.e.m.",
    "system product name",
    "system manufacturer",
    "system version",
    "default string",
    "not applicable",
    "not specified",
    "none",
    "o.e.m.",
    "oem",
    "type1productconfigid",
];

const ARM_CORES: [(u32, &str); 19] = [
    (0xd03, "Cortex-A53"),
    (0xd04, "Cortex-A35"),
    (0xd05, "Cortex-A55"),
    (0xd07, "Cortex-A57"),
    (0xd08, "Cortex-A72"),
    (0xd09, "Cortex-A73"),
    (0xd0a, "Cortex-A75"),
    (0xd0b, "Cortex-A76"),
    (0xd0d, "Cortex-A77"),
    (0xd41, "Cortex-A78"),
    (0xd44, "Cortex-X1"),
    (0xd46, "Cortex-A510"),
    (0xd47, "Cortex-A710"),
    (0xd48, "Cortex-X2"),
    (0xd4d, "Cortex-A715"),
    (0xd4e, "Cortex-X3"),
    (0xd80, "Cortex-A520"),
    (0xd81, "Cortex-A720"),
    (0xd82, "Cortex-X4"),
];
const ARM: u32 = 0x41;

#[derive(Clone)]
pub enum Message {
    /// Atomic initial snapshot combining off-thread device info, GPU, and hostnamed.
    Ready {
        device: Option<Rc<Device>>,
        gpu: Option<String>,
        hostname: Properties,
    },
    /// What hostnamed tells, none while it is not running.
    Hostname(Properties),
    Device(Rc<Device>),
    Gpu(String),
    Rename(String),
    Copy,
}

#[derive(Deserialize)]
struct Told {
    gpu: String,
}

struct About {
    sender: Sender<Shown>,
    hostname: Properties,
    gpu: Option<String>,
    device: Rc<Device>,
    was_hidden: bool,
}

#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct Device {
    system: Option<String>,
    kernel: Option<String>,
    model: Option<String>,
    processor: Option<String>,
    memory: Option<String>,
    storage: Option<String>,
}

pub(crate) fn read_device() -> Device {
    let mut device = Device::read(Path::new("/"));
    device.system = meridian_desktop::system::os_info("PRETTY_NAME")
        .or_else(|| meridian_desktop::system::os_info("NAME"));
    device
}

pub(crate) async fn query_gpu() -> Option<String> {
    match meridian_control::ask_json::<Told>(&["gpu"]).await {
        Ok(Told { gpu }) => (!gpu.is_empty()).then_some(gpu),
        Err(error) => {
            tracing::warn!("the GPU is not known: {error}");
            None
        }
    }
}

pub fn page(sender: &Sender<Shown>, preload: &Preload) -> Box<dyn Page> {
    let preloaded_device = preload.about_device();
    let preloaded_gpu = preload.gpu();
    let need_device = preloaded_device.is_none() && !preload.local_fs_pending();
    let need_gpu = preloaded_gpu.is_none() && !preload.control_pending();
    let told = sender.clone();
    meridian_loop::spawn(async move {
        let watched_fut = async {
            let connection = meridian_loop::bus::system().await?;
            let mut stream = Box::pin(
                meridian_loop::bus::watch_activatable_properties(
                    &connection,
                    (HOSTNAMED, HOSTNAMED_PATH, HOSTNAMED),
                )
                .await?,
            );
            let initial = stream.next().await.unwrap_or_default();
            zbus::Result::Ok((initial, stream))
        };
        let (watched, device, gpu) = futures_util::future::join3(
            watched_fut,
            async {
                if need_device {
                    meridian_loop::off_thread(read_device)
                        .await
                        .ok()
                        .map(Rc::new)
                } else {
                    None
                }
            },
            async { if need_gpu { query_gpu().await } else { None } },
        )
        .await;
        match watched {
            Ok((hostname, mut stream)) => {
                told.send(Shown::About(Message::Ready {
                    device,
                    gpu,
                    hostname,
                }));
                while let Some(properties) = stream.next().await {
                    told.send(Shown::About(Message::Hostname(properties)));
                }
            }
            Err(error) => {
                tracing::warn!("{HOSTNAMED} is not followed: {error}");
                told.send(Shown::About(Message::Ready {
                    device,
                    gpu,
                    hostname: Properties::new(),
                }));
            }
        }
    });
    Box::new(About {
        sender: sender.clone(),
        hostname: Properties::new(),
        gpu: preloaded_gpu,
        device: preloaded_device.unwrap_or_default(),
        was_hidden: false,
    })
}

impl About {
    fn running(&self) -> bool {
        !self.hostname.is_empty()
    }

    fn name(&self) -> String {
        let property =
            |name: &str| get::<String>(&self.hostname, name).filter(|value| !value.is_empty());
        property("PrettyHostname")
            .or_else(|| property("StaticHostname"))
            .or_else(|| property("Hostname"))
            .unwrap_or_else(meridian_desktop::system::host_name)
    }

    fn software(&self) -> Vec<(String, String)> {
        let device = &self.device;
        [
            (tr!("system"), device.system.clone()),
            (tr!("kernel"), device.kernel.clone()),
            ("Meridian".to_owned(), Some(VERSION.to_owned())),
        ]
        .into_iter()
        .filter_map(|(title, value)| Some((title, value?)))
        .collect()
    }

    fn hardware(&self) -> Vec<(String, String)> {
        let device = &self.device;
        [
            (tr!("model"), device.model.clone()),
            (tr!("processor"), device.processor.clone()),
            (tr!("memory"), device.memory.clone()),
            (tr!("graphics"), self.gpu.clone()),
            (tr!("storage"), device.storage.clone()),
        ]
        .into_iter()
        .filter_map(|(title, value)| Some((title, value?)))
        .collect()
    }

    fn details(&self) -> String {
        std::iter::once((tr!("device-name"), self.name()))
            .chain(self.software())
            .chain(self.hardware())
            .fold(String::new(), |mut details, (title, value)| {
                let _ = writeln!(details, "{title}: {value}");
                details
            })
    }
}

impl Page for About {
    fn showing(&mut self, shown: bool) {
        if !shown {
            self.was_hidden = true;
            return;
        }
        // Skip duplicate hostnamed read on initial visit; only refresh on revisits.
        if !self.was_hidden {
            return;
        }
        let sender = self.sender.clone();
        meridian_loop::spawn(async move {
            let Ok(connection) = meridian_loop::bus::system().await else {
                return;
            };
            let properties =
                bus::properties(&connection, HOSTNAMED, HOSTNAMED_PATH, HOSTNAMED).await;
            if !properties.is_empty() {
                sender.send(Shown::About(Message::Hostname(properties)));
            }
        });
    }

    fn update(&mut self, ui: &Ui, message: &Shown) {
        let Shown::About(message) = message else {
            return;
        };
        match message {
            Message::Ready {
                device,
                gpu,
                hostname,
            } => {
                if let Some(device) = device {
                    self.device = Rc::clone(device);
                }
                if let Some(gpu) = gpu
                    && !gpu.is_empty()
                {
                    self.gpu = Some(gpu.clone());
                }
                if !hostname.is_empty() {
                    self.hostname.clone_from(hostname);
                }
            }
            Message::Device(device) => self.device = Rc::clone(device),
            Message::Hostname(properties) => {
                if !properties.is_empty() {
                    self.hostname.clone_from(properties);
                }
            }
            Message::Gpu(name) => self.gpu = (!name.is_empty()).then(|| name.clone()),
            Message::Rename(name) => {
                let name = name.trim();
                if self.running() && !name.is_empty() && name != self.name() {
                    rename(&self.sender, name.to_owned());
                }
            }
            Message::Copy => {
                if let Some(display) = ui.display() {
                    display.copy(self.details());
                    self.sender.send(Shown::Toast(tr!("details-copied")));
                }
            }
        }
    }

    fn view(&self, ui: &Ui) -> View<Shown> {
        let head = column![
            icon("meridian", MARK).align(Align::Center, Align::Center),
            label("Meridian")
                .font(meridian_toolkit::Font::TITLE)
                .align(Align::Center, Align::Center),
            label(VERSION)
                .opacity(meridian_toolkit::style::DIM)
                .align(Align::Center, Align::Center),
        ]
        .spacing(6.0);
        let name = if self.running() {
            text_row(ui, NAME, tr!("device-name"), &self.name(), |name| {
                Shown::About(Message::Rename(name))
            })
        } else {
            property_row(tr!("device-name"), self.name()).key(NAME)
        };
        let rows = |properties: Vec<(String, String)>| {
            properties
                .into_iter()
                .map(|(title, value)| {
                    let key = title.clone();
                    property_row(title, value).key(key)
                })
                .collect::<Vec<_>>()
        };
        sections([
            head.key("head").into(),
            group("", "", [name]).key("name"),
            group(tr!("software"), "", rows(self.software())).key("software"),
            group(tr!("hardware"), "", rows(self.hardware())).key("hardware"),
            View::from(meridian_toolkit::button(tr!("copy-details")).large())
                .on_press(Shown::About(Message::Copy))
                .align(Align::Center, Align::Center)
                .key("copy"),
        ])
        .into()
    }
}

fn rename(sender: &Sender<Shown>, name: String) {
    let sender = sender.clone();
    meridian_loop::spawn(async move {
        let Ok(connection) = meridian_loop::bus::system().await else {
            sender.send(Shown::Toast(tr!("could-not-rename-device")));
            return;
        };
        // No timeout: the administrator may take a while over the password.
        let call = async |method: &'static str, value: String| {
            let names = (HOSTNAMED, HOSTNAMED_PATH, HOSTNAMED);
            meridian_loop::bus::ask_authorized::<()>(&connection, names, method, &(value, true))
                .await
        };
        if let Err(error) = call("SetPrettyHostname", name.clone()).await {
            tracing::warn!("hostnamed did not rename the device to {name:?}: {error}");
            if !meridian_loop::bus::is_polkit_dismissed(&error) {
                sender.send(Shown::Toast(tr!("could-not-rename-device")));
            }
            return;
        }
        let network = network_name(&name);
        if !network.is_empty()
            && let Err(error) = call("SetStaticHostname", network.clone()).await
        {
            tracing::warn!("hostnamed did not set the hostname {network:?}: {error}");
            if !meridian_loop::bus::is_polkit_dismissed(&error) {
                sender.send(Shown::Toast(tr!("could-not-rename-device")));
            }
        }
        let properties = bus::properties(&connection, HOSTNAMED, HOSTNAMED_PATH, HOSTNAMED).await;
        if !properties.is_empty() {
            sender.send(Shown::About(Message::Hostname(properties)));
        }
    });
}

fn network_name(name: &str) -> String {
    let mut network = String::new();
    for character in name.chars() {
        if character.is_ascii_alphanumeric() {
            network.push(character.to_ascii_lowercase());
        } else if !network.is_empty() && !network.ends_with('-') {
            network.push('-');
        }
    }
    network.truncate(63);
    network.trim_end_matches('-').to_owned()
}

impl Device {
    fn read(root: &Path) -> Self {
        let read = |path: &str| text(&root.join(path));
        let kernel = read("proc/sys/kernel/osrelease").map(|release| {
            let kind = read("proc/sys/kernel/ostype").unwrap_or_else(|| "Linux".to_owned());
            format!("{kind} {release}")
        });
        let soc = read("sys/devices/soc0/family")
            .zip(read("sys/devices/soc0/machine"))
            .map(|(family, machine)| format!("{family} {machine}"));
        Self {
            system: None,
            kernel,
            model: model(root),
            processor: read("proc/cpuinfo").and_then(|cpuinfo| processor(&cpuinfo, soc)),
            memory: read("proc/meminfo").and_then(|meminfo| memory(&meminfo)),
            storage: storage(&root.join("sys/block")),
        }
    }
}

fn text(path: &Path) -> Option<String> {
    let text = fs::read_to_string(path).ok()?;
    let text = text.trim_matches(|c: char| c.is_whitespace() || c == '\0');
    (!text.is_empty()).then(|| text.to_owned())
}

fn model(root: &Path) -> Option<String> {
    if let Some(model) = text(&root.join("sys/firmware/devicetree/base/model")) {
        return Some(model);
    }
    let dmi = root.join("sys/class/dmi/id");
    let read = |name: &str| {
        text(&dmi.join(name)).filter(|value| !UNFILLED.contains(&value.to_lowercase().as_str()))
    };
    let (vendor, product) = match (read("sys_vendor"), read("product_name")) {
        // Its product name is a part number; the version is the model.
        (Some(vendor), product) if vendor == "LENOVO" => {
            (Some(vendor), read("product_version").or(product))
        }
        (vendor, Some(product)) => (vendor, Some(product)),
        _ => (read("board_vendor"), read("board_name")),
    };
    let product = product?;
    match vendor {
        Some(vendor)
            if !product
                .to_lowercase()
                .starts_with(&vendor.split_whitespace().next()?.to_lowercase()) =>
        {
            Some(format!("{vendor} {product}"))
        }
        _ => Some(product),
    }
}

fn processor(cpuinfo: &str, soc: Option<String>) -> Option<String> {
    let field = |line: &str, key: &str| {
        let (name, value) = line.split_once(':')?;
        (name.trim() == key).then(|| value.trim().to_owned())
    };
    let threads = cpuinfo
        .lines()
        .filter(|line| field(line, "processor").is_some())
        .count();
    if threads == 0 {
        return None;
    }
    if let Some(model) = cpuinfo.lines().find_map(|line| field(line, "model name")) {
        let model = model.split_whitespace().collect::<Vec<_>>().join(" ");
        return Some(format!("{model} × {threads}"));
    }
    if let Some(soc) = soc {
        return Some(format!("{soc} × {threads}"));
    }
    let hex = |value: String| u32::from_str_radix(value.trim_start_matches("0x"), 16).ok();
    let mut implementer = None;
    let mut cores: Vec<(&str, usize)> = Vec::new();
    for line in cpuinfo.lines() {
        if let Some(value) = field(line, "CPU implementer") {
            implementer = hex(value);
        } else if let Some(part) = field(line, "CPU part").and_then(hex) {
            let name = ARM_CORES
                .iter()
                .find(|&&(known, _)| implementer == Some(ARM) && known == part)
                .map(|&(_, name)| name);
            let Some(name) = name else {
                return Some(format!("{} × {threads}", std::env::consts::ARCH));
            };
            match cores.iter_mut().find(|(kind, _)| *kind == name) {
                Some((_, count)) => *count += 1,
                None => cores.push((name, 1)),
            }
        }
    }
    if cores.is_empty() {
        return Some(format!("{} × {threads}", std::env::consts::ARCH));
    }
    Some(
        cores
            .iter()
            .map(|(name, count)| format!("{name} × {count}"))
            .collect::<Vec<_>>()
            .join(", "),
    )
}

fn memory(meminfo: &str) -> Option<String> {
    let kilobytes: u64 = meminfo
        .lines()
        .find_map(|line| line.strip_prefix("MemTotal:"))?
        .trim()
        .strip_suffix("kB")?
        .trim()
        .parse()
        .ok()?;
    // Memory comes in powers of two, so it is told in them.
    Some(meridian_files::size::iec(kilobytes * 1024))
}

fn storage(block: &Path) -> Option<String> {
    let mut bytes = 0;
    for entry in fs::read_dir(block).ok()?.flatten() {
        let path: PathBuf = entry.path();
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !path.join("device").exists()
            || name.contains("boot")
            || name.contains("rpmb")
            || text(&path.join("removable")).as_deref() == Some("1")
        {
            continue;
        }
        let sectors: u64 = text(&path.join("size"))
            .and_then(|size| size.parse().ok())
            .unwrap_or(0);
        bytes += sectors * 512;
    }
    (bytes > 0).then(|| meridian_files::size::decimal(bytes))
}

#[cfg(test)]
mod tests;
