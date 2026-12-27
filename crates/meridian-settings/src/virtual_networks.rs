//! Virtual networks on the Network page: libvirt's, with whether they run,
//! their address and bridge, and the virtual machines on them, so that a
//! bridge that is up has its reason shown. Read only, from libvirt's
//! read-only connection, which asks for no password, each time the page is
//! shown.

use meridian_locale::tr;
use meridian_toolkit::Widget;
use std::{rc::Rc, time::Duration};

use meridian_toolkit::{Sender, View, expander_row, icon, list_row};

use crate::{
    network::Message as Network,
    rows::group,
    window::{Message as Shown, Ui},
};

/// A network libvirt keeps.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct VirtualNetwork {
    name: String,
    active: bool,
    bridge: String,
    address: Option<String>,
    machines: Vec<String>,
}

#[derive(Clone)]
pub enum Message {
    Read(Rc<[VirtualNetwork]>),
}

#[derive(Default)]
pub struct VirtualNetworks {
    networks: Rc<[VirtualNetwork]>,
    reading: Option<meridian_loop::Task>,
}

impl VirtualNetworks {
    pub fn read(&mut self, sender: &Sender<Shown>) {
        let sender = sender.clone();
        let reading = meridian_loop::Task::start(async move {
            let has_virsh = meridian_loop::off_thread(|| {
                meridian_desktop::entry::find_program("virsh").is_some()
            })
            .await
            .unwrap_or(false);
            if !has_virsh {
                return;
            }
            let networks = read().await;
            sender.send(Shown::Network(Network::VirtualNetworks(Message::Read(
                networks.into(),
            ))));
        });
        self.reading = Some(reading);
    }

    pub fn update(&mut self, message: &Message) {
        match message {
            Message::Read(networks) => {
                self.reading = None;
                self.networks = Rc::clone(networks);
            }
        }
    }

    pub fn group(&self, ui: &Ui) -> Option<View<Shown>> {
        if self.networks.is_empty() {
            return None;
        }
        let rows = self.networks.iter().map(|network| {
            let subtitle = match (&network.address, network.active) {
                (_, false) => tr!("not-running"),
                (Some(address), true) => tr!(
                    "address-on-bridge",
                    address = address,
                    bridge = &network.bridge
                ),
                (None, true) => network.bridge.clone(),
            };
            let subtitle = match network.machines.len() {
                0 => subtitle,
                count => tr!("network-count-machine", network = &subtitle, count = count),
            };
            let prefix = icon("network-workgroup-symbolic", 16.0);
            if network.machines.is_empty() {
                return View::from(
                    list_row(network.name.clone())
                        .subtitle(subtitle)
                        .prefix(prefix)
                        .key(network.name.clone()),
                );
            }
            let id = format!("virtual-network:{}", network.name);
            let expanded = ui.is_expanded(&id);
            expander_row(
                network.name.clone(),
                network.machines.iter().map(|machine| {
                    list_row(machine.clone())
                        .prefix(icon("computer-symbolic", 16.0))
                        .key(machine.clone())
                }),
            )
            .on_expand(expanded, Shown::Expand(id, !expanded))
            .subtitle(subtitle)
            .prefix(prefix)
            .key(network.name.clone())
            .into()
        });
        Some(
            group(
                tr!("virtual-networks"),
                tr!("kept-by-libvirt-for-virtual-machines"),
                rows,
            )
            .key("virtual-networks"),
        )
    }
}

// Caps each virsh query so an unresponsive libvirtd does not wedge the page.
const VIRSH_TIMEOUT: Duration = Duration::from_secs(5);
// Caps stdout buffered from a single virsh query so oversized output cannot OOM Settings.
const MAX_VIRSH_OUTPUT_BYTES: usize = 1024 * 1024;
// Caps concurrent virsh subprocesses fanned out across networks and running VMs.
const MAX_CONCURRENT_VIRSH: usize = 4;

async fn virsh(arguments: &[&str]) -> Option<String> {
    let mut args = vec!["-r", "-c", "qemu:///system"];
    args.extend_from_slice(arguments);
    run_command_within("virsh", &args, VIRSH_TIMEOUT).await
}

async fn run_command_within(program: &str, args: &[&str], timeout: Duration) -> Option<String> {
    use futures_util::AsyncReadExt as _;

    let mut child = async_process::Command::new(program)
        .args(args)
        .stdout(async_process::Stdio::piped())
        .stderr(async_process::Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .ok()?;
    let stdout = child.stdout.take()?;
    let work = async {
        let mut buf = Vec::new();
        stdout
            .take((MAX_VIRSH_OUTPUT_BYTES + 1) as u64)
            .read_to_end(&mut buf)
            .await
            .ok()?;
        if buf.len() > MAX_VIRSH_OUTPUT_BYTES {
            return None;
        }
        let status = child.status().await.ok()?;
        status.success().then(|| String::from_utf8(buf).ok())?
    };
    meridian_loop::within(timeout, work).await?
}

struct Permit(async_channel::Sender<()>);

impl Drop for Permit {
    fn drop(&mut self) {
        let _ = self.0.try_send(());
    }
}

async fn virsh_limited(
    permits: &async_channel::Receiver<()>,
    release: &async_channel::Sender<()>,
    arguments: &[&str],
) -> Option<String> {
    permits.recv().await.ok()?;
    let _guard = Permit(release.clone());
    virsh(arguments).await
}

async fn read() -> Vec<VirtualNetwork> {
    let (names, running) = futures_util::future::join(
        virsh(&["net-list", "--all", "--name"]),
        virsh(&["list", "--name"]),
    )
    .await;
    let Some(names) = names else {
        return Vec::new();
    };
    let net_names: Vec<&str> = names
        .lines()
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .collect();
    let running_text = running.unwrap_or_default();
    let machine_names: Vec<&str> = running_text
        .lines()
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .collect();
    let (release, permits) = async_channel::bounded(MAX_CONCURRENT_VIRSH);
    for _ in 0..MAX_CONCURRENT_VIRSH {
        let _ = release.try_send(());
    }
    let (mut networks, machine_interfaces) = futures_util::future::join(
        futures_util::future::join_all(net_names.into_iter().map(|name| {
            let permits = permits.clone();
            let release = release.clone();
            async move {
                let info = virsh_limited(&permits, &release, &["net-info", name])
                    .await
                    .unwrap_or_default();
                let definition = virsh_limited(&permits, &release, &["net-dumpxml", name])
                    .await
                    .unwrap_or_default();
                VirtualNetwork {
                    name: name.to_owned(),
                    active: field(&info, "Active") == Some("yes"),
                    bridge: field(&info, "Bridge").unwrap_or_default().to_owned(),
                    address: address(&definition),
                    machines: Vec::new(),
                }
            }
        })),
        futures_util::future::join_all(machine_names.into_iter().map(|machine| {
            let permits = permits.clone();
            let release = release.clone();
            async move {
                let interfaces = virsh_limited(&permits, &release, &["domiflist", machine])
                    .await
                    .unwrap_or_default();
                (machine, interfaces)
            }
        })),
    )
    .await;
    for (machine, interfaces) in machine_interfaces {
        for (kind, source) in sources(&interfaces) {
            let on = networks.iter_mut().find(|network| match kind {
                "network" => network.name == source,
                _ => network.bridge == source,
            });
            if let Some(network) = on
                && !network.machines.iter().any(|known| known == machine)
            {
                network.machines.push(machine.to_owned());
            }
        }
    }
    networks
}

fn field<'a>(info: &'a str, key: &str) -> Option<&'a str> {
    info.lines().find_map(|line| {
        let (name, value) = line.split_once(':')?;
        (name.trim() == key).then(|| value.trim())
    })
}

fn address(definition: &str) -> Option<String> {
    let start = definition.find("<ip ")?;
    let tag = &definition[start..start + definition[start..].find('>')?];
    let attribute = |name: &str| {
        let at = tag.find(&format!(" {name}="))? + name.len() + 2;
        let quote = tag[at..]
            .chars()
            .next()
            .filter(|&quote| quote == '\'' || quote == '"')?;
        let value = &tag[at + 1..];
        Some(value[..value.find(quote)?].to_owned())
    };
    let host = attribute("address")?;
    let prefix = attribute("prefix").or_else(|| {
        let mask: std::net::Ipv4Addr = attribute("netmask")?.parse().ok()?;
        Some(u32::from(mask).count_ones().to_string())
    });
    Some(prefix.map_or_else(|| host.clone(), |prefix| format!("{host}/{prefix}")))
}

fn sources(table: &str) -> Vec<(&str, &str)> {
    table
        .lines()
        .skip_while(|line| !line.trim_start().starts_with('-'))
        .skip(1)
        .filter_map(|line| {
            let mut columns = line.split_whitespace();
            let (_, kind, source) = (columns.next()?, columns.next()?, columns.next()?);
            Some((kind, source))
        })
        .collect()
}

#[cfg(test)]
mod tests;
