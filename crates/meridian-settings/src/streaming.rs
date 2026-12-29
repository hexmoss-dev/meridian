//! Streaming, both ways. This computer's session shown on other devices:
//! whether it waits for them, as `meridian-stream.service`, the devices
//! paired with it, and pairing one more with a code that the program shows,
//! beside the names and addresses the device can reach this computer at.
//! Other computers' sessions shown here: the PCs paired with, pairing with
//! one more by its code, what each is shown at, and connecting to one,
//! which the shell does.

mod service;

use std::rc::Rc;

use meridian_config::groups;
use meridian_locale::tr;
use meridian_paired::{Machine, Quality, Size};
use meridian_toolkit::{
    Align, Font, Sender, View, Widget, WidgetInput, WidgetLayout, WidgetLook, card_list, column,
    combo_row, dialog, entry, entry_row, form_dialog, icon, label, list_row, section, sections,
    style::DIM, switch_row,
};

pub use self::service::Panel;
use self::service::{
    Here, Running, UNIT, allow, allowed, connect, forget_machine_async, pair_with_pc,
    read_machines_async, start_pairing, update_machine_async,
};
pub(crate) use self::service::{Initial, read_initial};
use crate::{
    config,
    rows::row_button,
    window::{Message as Shown, Page, Preload, Ui},
};

const DIALOG_WIDTH: f32 = 420.0;
const USUAL_RATES: [u32; 7] = [120_000, 90_000, 75_000, 60_000, 50_000, 45_000, 30_000];
const SIZE_MENU: &str = "streaming:size";
const RATE_MENU: &str = "streaming:rate";
const QUALITY_MENU: &str = "streaming:quality";
const ADDRESS_FIELD: &str = "streaming:address";
const CODE_FIELD: &str = "streaming:code";
pub(crate) const QUALITIES: [Quality; 3] = [Quality::Automatic, Quality::Sharper, Quality::Faster];

#[derive(Clone, Debug)]
pub enum Message {
    /// Atomic initial snapshot combining unit state, panel geometry, and paired machines.
    Ready(Rc<Initial>),
    /// Paired devices and PCs read off the UI thread.
    Machines {
        devices: Rc<[Machine]>,
        pcs: Rc<[Machine]>,
    },
    /// Whether it waits for devices, as systemd tells it. None when it cannot
    /// say, as when the unit is not installed.
    Allowed(Option<bool>),
    Allow(bool),
    Pair,
    Code(String),
    /// Local host name and IPv4 addresses read off the UI thread.
    LocalHost {
        name: String,
        local: Vec<std::net::Ipv4Addr>,
    },
    /// This computer's address on its tailnet, if it is on one.
    Tailnet(Option<String>),
    PairingOver(bool),
    /// A device that may connect here is forgotten, by its key.
    Forget(String),
    PairPc,
    PcAddress(String),
    PcCode(String),
    PairPcNow,
    PcPairingOver(bool),
    /// A PC's options are shown, by its key.
    Details(String),
    Size(String, usize),
    Rate(String, usize),
    Quality(String, usize),
    Connect(String),
    ForgetPc(String),
    /// Whether someone here allows each connection.
    Confirm(bool),
    LivePreviews(bool),
    Close,
}

enum Pairing {
    Waiting {
        _program: Running,
        code: Option<String>,
        here: Here,
    },
    StartFailed,
    Failed,
}

#[derive(Default)]
struct PcPairing {
    address: String,
    code: String,
    trying: bool,
    wrong: bool,
    task: Option<meridian_loop::Task>,
}

impl PcPairing {
    fn ready(&self) -> bool {
        !self.trying && !self.address.trim().is_empty() && !self.code.trim().is_empty()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ServiceState {
    Checking,
    Available(bool),
    Unavailable,
}

pub(crate) struct Streaming {
    sender: Sender<Shown>,
    allowed: ServiceState,
    devices: Vec<Machine>,
    pairing: Option<Pairing>,
    pcs: Vec<Machine>,
    panel: Option<Panel>,
    pc_pairing: Option<PcPairing>,
    details: Option<String>,
    refresh_on_show: bool,
}

impl Streaming {
    pub(crate) fn new(sender: &Sender<Shown>, preload: &Preload) -> Self {
        if let Some(initial) = preload.streaming() {
            return Self::from_initial(sender, &initial, true);
        }
        if !preload.streaming_pending() {
            return Self::start(sender);
        }
        Self::checking(sender)
    }

    pub(crate) fn start(sender: &Sender<Shown>) -> Self {
        let told = sender.clone();
        meridian_loop::spawn(async move {
            let initial = read_initial().await;
            told.send(Shown::Streaming(Message::Ready(Rc::new(initial))));
        });
        Self::checking(sender)
    }

    fn checking(sender: &Sender<Shown>) -> Self {
        Self {
            sender: sender.clone(),
            allowed: ServiceState::Checking,
            devices: Vec::new(),
            pairing: None,
            pcs: Vec::new(),
            panel: None,
            pc_pairing: None,
            details: None,
            refresh_on_show: false,
        }
    }

    pub(crate) fn from_initial(
        sender: &Sender<Shown>,
        initial: &Initial,
        refresh_on_show: bool,
    ) -> Self {
        Self {
            sender: sender.clone(),
            allowed: service_state(initial.allowed),
            devices: initial.devices.clone(),
            pairing: None,
            pcs: initial.pcs.clone(),
            panel: initial.panel,
            pc_pairing: None,
            details: None,
            refresh_on_show,
        }
    }

    pub(crate) fn allowed_status(&self) -> Option<bool> {
        match self.allowed {
            ServiceState::Available(on) => Some(on),
            ServiceState::Checking | ServiceState::Unavailable => None,
        }
    }

    pub(crate) fn panel(&self) -> Option<Panel> {
        self.panel
    }
}

pub(crate) fn read_panel() -> Option<Panel> {
    service::panel()
}

pub(crate) async fn read_host_addresses() -> (String, Vec<String>, Option<String>) {
    let (here, tailnet) = futures_util::future::join(
        meridian_loop::off_thread(Here::now),
        meridian_tailscale::read(),
    )
    .await;
    let (name, local) = match here {
        Ok(here) => (
            here.name,
            here.local.into_iter().map(|ip| ip.to_string()).collect(),
        ),
        Err(_) => (meridian_desktop::system::host_name(), Vec::new()),
    };
    let tailscale = tailnet
        .filter(meridian_tailscale::Tailnet::running)
        .and_then(|tailnet| {
            tailnet
                .addresses
                .into_iter()
                .find(|address| !address.contains(':'))
        });
    (name, local, tailscale)
}

#[cfg(test)]
pub fn page(sender: &Sender<Shown>, preload: &Preload) -> Box<dyn Page> {
    Box::new(Streaming::new(sender, preload))
}

fn service_state(allowed: Option<bool>) -> ServiceState {
    match allowed {
        Some(on) => ServiceState::Available(on),
        None => ServiceState::Unavailable,
    }
}

pub(crate) fn rates(panel: u32) -> Vec<u32> {
    let mut rates = vec![panel, panel / 2];
    rates.extend(USUAL_RATES.into_iter().filter(|&rate| rate <= panel));
    rates.sort_unstable_by(|left, right| right.cmp(left));
    // Rates within a hertz of each other are one choice.
    rates.dedup_by(|lower, higher| higher.abs_diff(*lower) < 1000);
    rates
}

pub(crate) fn size_name(size: Size, panel: Option<&Panel>) -> String {
    let name = match size {
        Size::Automatic => return tr!("automatic"),
        Size::Native => tr!("native"),
        Size::ThreeQuarters => tr!("three-quarters"),
        Size::Half => tr!("half"),
    };
    let Some(panel) = panel else {
        return name;
    };
    let part = size.parts()[0];
    tr!(
        "size-width-height",
        size = &name,
        width = &meridian_paired::part_of(panel.width, part).to_string(),
        height = &meridian_paired::part_of(panel.height, part).to_string()
    )
}

pub(crate) fn rate_names(offered: &[u32]) -> Vec<String> {
    std::iter::once(tr!("automatic"))
        .chain(
            offered
                .iter()
                .map(|millihertz| tr!("hertz-hz", hertz = &millihertz.div_ceil(1000).to_string())),
        )
        .collect()
}

pub(crate) fn quality_name(quality: Quality) -> String {
    match quality {
        Quality::Automatic => tr!("automatic"),
        Quality::Sharper => tr!("sharper"),
        Quality::Faster => tr!("faster"),
    }
}

pub(crate) fn spaced(code: &str) -> String {
    let half = code.chars().count() / 2;
    let split = code
        .char_indices()
        .nth(half)
        .map_or(code.len(), |(index, _)| index);
    let (start, end) = code.split_at(split);
    format!("{start} {end}")
}

impl Streaming {
    fn check_allowed(&self) {
        let told = self.sender.clone();
        meridian_loop::spawn(async move {
            told.send(Shown::Streaming(Message::Allowed(allowed().await)));
        });
    }

    fn read_machines(&self) {
        read_machines_async(&self.sender);
    }

    fn pc(&self, key: &str) -> Option<&Machine> {
        self.pcs.iter().find(|pc| pc.key() == key)
    }

    fn choose(&mut self, key: &str, choose: impl FnOnce(&mut Machine) + Send + 'static) {
        let Some(file) = self.pc(key).map(|pc| pc.file.clone()) else {
            return;
        };
        update_machine_async(&self.sender, file, choose);
    }

    fn pair_pc_now(&mut self) {
        let Some(pairing) = self.pc_pairing.as_mut().filter(|pairing| pairing.ready()) else {
            return;
        };
        pairing.trying = true;
        pairing.wrong = false;
        let code: String = pairing.code.split_whitespace().collect();
        pairing.task = pair_with_pc(&self.sender, pairing.address.trim(), &code);
    }

    fn update_pcs(&mut self, message: &Message) {
        match message {
            Message::PairPc => self.pc_pairing = Some(PcPairing::default()),
            Message::PcAddress(told) => {
                if let Some(pairing) = &mut self.pc_pairing {
                    pairing.address.clone_from(told);
                }
            }
            Message::PcCode(told) => {
                if let Some(pairing) = &mut self.pc_pairing {
                    pairing.code.clone_from(told);
                }
            }
            Message::PairPcNow => self.pair_pc_now(),
            Message::PcPairingOver(paired) => {
                if *paired {
                    self.pc_pairing = None;
                } else if let Some(pairing) = &mut self.pc_pairing {
                    pairing.trying = false;
                    pairing.wrong = true;
                    pairing.task = None;
                }
                self.read_machines();
            }
            Message::Details(key) => {
                self.read_machines();
                self.details = Some(key.clone());
            }
            Message::Size(key, at) => {
                let size = Size::ALL.get(*at).copied().unwrap_or_default();
                if let Some(pc) = self.pcs.iter_mut().find(|pc| pc.key() == key) {
                    pc.size = size;
                }
                self.choose(key, move |pc| pc.size = size);
            }
            Message::Rate(key, at) => {
                let millihertz = at.checked_sub(1).and_then(|at| {
                    let panel = self.panel.as_ref().map_or(60_000, |panel| panel.millihertz);
                    rates(panel).get(at).copied()
                });
                if let Some(pc) = self.pcs.iter_mut().find(|pc| pc.key() == key) {
                    pc.millihertz = millihertz;
                }
                self.choose(key, move |pc| pc.millihertz = millihertz);
            }
            Message::Quality(key, at) => {
                let quality = QUALITIES.get(*at).copied().unwrap_or_default();
                if let Some(pc) = self.pcs.iter_mut().find(|pc| pc.key() == key) {
                    pc.quality = quality;
                }
                self.choose(key, move |pc| pc.quality = quality);
            }
            Message::Connect(key) => {
                self.details = None;
                connect(&self.sender, key);
            }
            Message::ForgetPc(key) => {
                if let Some(pc) = self.pc(key).cloned() {
                    self.pcs.retain(|kept| kept.key() != key);
                    forget_machine_async(&self.sender, pc);
                }
                self.details = None;
            }
            _ => {}
        }
    }

    fn this_pc_group(&self) -> View<Shown> {
        let mut allowing: Vec<View<_>> = Vec::new();
        match self.allowed {
            ServiceState::Checking => allowing.push(
                list_row(tr!("allow-connections"))
                    .subtitle(tr!("checking-availability"))
                    .into(),
            ),
            ServiceState::Available(allowed) => allowing.push(
                switch_row(
                    tr!("allow-connections"),
                    allowed,
                    Shown::Streaming(Message::Allow(!allowed)),
                )
                .subtitle(tr!("asks-for-your-password-each-time"))
                .into(),
            ),
            ServiceState::Unavailable => allowing.push(
                list_row(tr!("allow-connections"))
                    .subtitle(tr!("not-available-in-this-session"))
                    .into(),
            ),
        }
        let confirm = config::get::<groups::Stream>().confirm_connections;
        allowing.push(
            switch_row(
                tr!("ask-here-each-time"),
                confirm,
                Shown::Streaming(Message::Confirm(!confirm)),
            )
            .subtitle(tr!("someone-at-this-pc-allows-each"))
            .key("confirm-connections")
            .into(),
        );
        let paired: Vec<View<Shown>> = self
            .devices
            .iter()
            .map(|device| {
                list_row(device.name.clone())
                    .suffix(row_button(
                        "user-trash-symbolic",
                        &tr!("forget"),
                        Shown::Streaming(Message::Forget(device.key().to_owned())),
                    ))
                    .key(device.key().to_owned())
            })
            .map(Into::into)
            .collect();
        let mut cards = vec![card_list(allowing).key("allowing")];
        if !paired.is_empty() {
            cards.push(card_list(paired).key("devices"));
        }
        section(tr!("connect-to-this-pc"))
            .description(tr!("paired-devices-can-show-and-control"))
            .suffix(
                row_button(
                    "list-add-symbolic",
                    &tr!("pair-a-device-2"),
                    Shown::Streaming(Message::Pair),
                )
                .key("pair"),
            )
            .contents(cards)
            .key("this-pc")
            .into()
    }

    fn pcs_group(&self) -> View<Shown> {
        let pcs: Vec<View<Shown>> = self
            .pcs
            .iter()
            .map(|pc| {
                list_row(pc.name.clone())
                    .subtitle(pc.address.clone())
                    .prefix(icon("computer-symbolic", 24.0))
                    .suffix(
                        meridian_toolkit::button(tr!("connect"))
                            .on_press(Shown::Streaming(Message::Connect(pc.key().to_owned())))
                            .key("connect"),
                    )
                    .on_press(Shown::Streaming(Message::Details(pc.key().to_owned())))
                    .key(pc.key().to_owned())
            })
            .map(Into::into)
            .collect();
        let live = config::get::<groups::Stream>().live_previews;
        let previews = switch_row(
            tr!("live-previews"),
            live,
            Shown::Streaming(Message::LivePreviews(!live)),
        )
        .subtitle(tr!("streams-not-shown-keep-playing-in"))
        .key("live-previews");
        let mut lists = Vec::new();
        if !pcs.is_empty() {
            lists.push(card_list(pcs).key("pcs"));
        }
        lists.push(card_list([previews]).key("previews"));
        section(tr!("connect-to-another-pc"))
            .description(tr!("its-screen-shows-here-on-a"))
            .suffix(
                row_button(
                    "list-add-symbolic",
                    &tr!("add-a-pc-2"),
                    Shown::Streaming(Message::PairPc),
                )
                .key("pair-pc"),
            )
            .contents(lists)
            .key("from-a-pc")
            .into()
    }

    fn code_dialog(pairing: &Pairing) -> View<Shown> {
        let content = match pairing {
            Pairing::Waiting { code, here, .. } => {
                let value = |title: String, value: String| {
                    list_row(title).suffix(label(value).opacity(DIM))
                };
                let mut rows = vec![value(tr!("name"), here.name.clone()).key("name")];
                rows.extend(here.local.iter().map(|address| {
                    value(tr!("local-network"), address.to_string()).key(address.to_string())
                }));
                if let Some(address) = &here.tailnet {
                    rows.push(value("Tailscale".to_owned(), address.clone()).key("tailnet"));
                }
                column![
                    label(code.as_deref().map_or_else(String::new, spaced))
                        .font(Font::TITLE)
                        .align(Align::Center, Align::Center),
                    label(tr!("on-the-other-device-press-add"))
                        .wrap()
                        .align(Align::Center, Align::Center),
                    card_list(rows),
                ]
            }
            Pairing::StartFailed => column![
                label(tr!("could-not-start-pairing"))
                    .wrap()
                    .align(Align::Center, Align::Center)
            ],
            Pairing::Failed => column![
                label(tr!("no-device-paired-a-code-works"))
                    .wrap()
                    .align(Align::Center, Align::Center)
            ],
        };
        dialog(
            tr!("pair-a-device"),
            Shown::Streaming(Message::Close),
            content
                .spacing(12.0)
                .margin(meridian_toolkit::Insets::all(18.0)),
        )
        .width(DIALOG_WIDTH)
        .into()
    }

    fn field(id: &str, title: String, text: &str) -> View<Shown> {
        let edited = id.to_owned();
        let field = entry(text)
            .on_input(move |text| {
                Shown::Streaming(if edited == ADDRESS_FIELD {
                    Message::PcAddress(text)
                } else {
                    Message::PcCode(text)
                })
            })
            .on_submit(Shown::Streaming(Message::PairPcNow))
            .on_focus({
                let id = id.to_owned();
                move |focus| {
                    if focus {
                        Shown::Draft(id.clone(), String::new())
                    } else {
                        Shown::Undraft(id.clone())
                    }
                }
            })
            .align(Align::Fill, Align::Center);
        let field = if id == ADDRESS_FIELD {
            field.focus_on_show()
        } else {
            field
        };
        entry_row(title, field).key(id.to_owned()).into()
    }

    fn pc_pairing_dialog(ui: &Ui, pairing: &PcPairing) -> View<Shown> {
        let description = if pairing.trying {
            tr!("pairing")
        } else if pairing.wrong {
            tr!("that-did-not-work-check-the")
        } else {
            tr!("on-the-pc-press-pair-a")
        };
        let rows = [
            Self::field(ADDRESS_FIELD, tr!("name-or-address"), &pairing.address),
            Self::field(CODE_FIELD, tr!("code"), &pairing.code),
        ];
        let content = sections([section("").description(description).rows(rows)])
            .scrolled()
            .max_content_size(ui.dialog_room());
        form_dialog(tr!("add-a-pc"), content)
            .width(DIALOG_WIDTH)
            .cancel(tr!("cancel"), Shown::Streaming(Message::Close))
            .confirm(
                tr!("add"),
                pairing
                    .ready()
                    .then_some(Shown::Streaming(Message::PairPcNow)),
            )
            .into()
    }

    fn options(&self, pc: &Machine) -> [View<Shown>; 3] {
        let key = pc.key().to_owned();
        let panel = self.panel.as_ref();
        let menu = |id: &str,
                    title: String,
                    names: &[String],
                    chosen: usize,
                    picked: fn(String, usize) -> Message| {
            let key = key.clone();
            combo_row(title, names, chosen, move |at| {
                Shown::Streaming(picked(key.clone(), at))
            })
            .key(id.to_owned())
            .into()
        };
        let sizes: Vec<String> = Size::ALL
            .iter()
            .map(|&size| size_name(size, panel))
            .collect();
        let size = Size::ALL
            .iter()
            .position(|&size| size == pc.size)
            .unwrap_or(0);
        let offered = rates(panel.map_or(60_000, |panel| panel.millihertz));
        let rate_names = rate_names(&offered);
        let rate = pc
            .millihertz
            .and_then(|asked| offered.iter().position(|&rate| rate == asked))
            .map_or(0, |at| at + 1);
        let quality = match pc.qualities {
            Some(true) => {
                let names: Vec<String> = QUALITIES.into_iter().map(quality_name).collect();
                let chosen = QUALITIES
                    .iter()
                    .position(|&quality| quality == pc.quality)
                    .unwrap_or(0);
                menu(
                    QUALITY_MENU,
                    tr!("quality"),
                    &names,
                    chosen,
                    Message::Quality,
                )
            }
            offered => list_row(tr!("quality"))
                .subtitle(if offered.is_some() {
                    tr!("the-pcs-encoder-has-one-quality")
                } else {
                    tr!("automatic-until-the-pc-tells-what")
                })
                .key(QUALITY_MENU)
                .into(),
        };
        [
            menu(SIZE_MENU, tr!("size"), &sizes, size, Message::Size),
            menu(
                RATE_MENU,
                tr!("refresh-rate"),
                &rate_names,
                rate,
                Message::Rate,
            ),
            quality,
        ]
    }

    fn details_dialog(&self, ui: &Ui, pc: &Machine) -> View<Shown> {
        let key = pc.key().to_owned();
        let content = sections([
            View::from(
                section("")
                    .description(pc.address.clone())
                    .rows(self.options(pc))
                    .key("shown-at"),
            ),
            column![
                meridian_toolkit::button(tr!("connect"))
                    .large()
                    .suggested()
                    .on_press(Shown::Streaming(Message::Connect(key.clone())))
                    .key("connect"),
                View::from(
                    meridian_toolkit::button(tr!("forget-this-pc"))
                        .large()
                        .destructive()
                )
                .on_press(Shown::Streaming(Message::ForgetPc(key.clone())))
                .key("forget"),
            ]
            .spacing(12.0)
            .align(Align::Center, Align::Center)
            .key("buttons")
            .into(),
        ])
        .scrolled()
        .max_content_size(ui.dialog_room());
        dialog(pc.name.clone(), Shown::Streaming(Message::Close), content)
            .width(DIALOG_WIDTH)
            .into()
    }

    fn begin_device_pairing(&mut self) {
        self.pairing = Some(match start_pairing(&self.sender) {
            Ok(running) => {
                let told = self.sender.clone();
                meridian_loop::spawn(async move {
                    let (here, tailnet) = futures_util::future::join(
                        meridian_loop::off_thread(Here::now),
                        meridian_tailscale::read(),
                    )
                    .await;
                    if let Ok(here) = here {
                        told.send(Shown::Streaming(Message::LocalHost {
                            name: here.name,
                            local: here.local,
                        }));
                    }
                    let address = tailnet
                        .filter(meridian_tailscale::Tailnet::running)
                        .and_then(|tailnet| {
                            tailnet
                                .addresses
                                .into_iter()
                                .find(|address| !address.contains(':'))
                        });
                    told.send(Shown::Streaming(Message::Tailnet(address)));
                });
                Pairing::Waiting {
                    _program: running,
                    code: None,
                    here: Here {
                        name: meridian_desktop::system::host_name(),
                        local: Vec::new(),
                        tailnet: None,
                    },
                }
            }
            Err(error) => {
                tracing::warn!("cannot start pairing: {error}");
                Pairing::StartFailed
            }
        });
    }
}

impl Page for Streaming {
    fn update(&mut self, _: &Ui, message: &Shown) {
        let message = match message {
            Shown::Streaming(message) => message,
            Shown::Escape => &Message::Close,
            _ => return,
        };
        match message {
            Message::Ready(initial) => {
                self.allowed = service_state(initial.allowed);
                self.panel = initial.panel;
                self.devices.clone_from(&initial.devices);
                self.pcs.clone_from(&initial.pcs);
            }
            Message::Machines { devices, pcs } => {
                self.devices = devices.to_vec();
                self.pcs = pcs.to_vec();
            }
            Message::Allowed(allowed) => self.allowed = service_state(*allowed),
            &Message::Confirm(confirm) => {
                config::change::<groups::Stream>(move |stream| {
                    stream.confirm_connections = confirm;
                });
            }
            &Message::LivePreviews(live) => {
                config::change::<groups::Stream>(move |stream| stream.live_previews = live);
            }
            Message::Allow(allowing) => {
                let (allowing, told) = (*allowing, self.sender.clone());
                self.allowed = ServiceState::Available(allowing);
                meridian_loop::spawn(async move {
                    if let Err(error) = allow(allowing).await {
                        tracing::warn!("cannot turn {UNIT} on or off: {error}");
                        told.send(Shown::Toast(tr!("could-not-change-streaming")));
                    }
                    told.send(Shown::Streaming(Message::Allowed(allowed().await)));
                });
            }
            Message::Pair => self.begin_device_pairing(),
            Message::Code(told) => {
                if let Some(Pairing::Waiting { code, .. }) = &mut self.pairing {
                    *code = Some(told.trim().to_owned());
                }
            }
            Message::LocalHost { name, local } => {
                if let Some(Pairing::Waiting { here, .. }) = &mut self.pairing {
                    here.name.clone_from(name);
                    here.local.clone_from(local);
                }
            }
            Message::Tailnet(address) => {
                if let Some(Pairing::Waiting { here, .. }) = &mut self.pairing {
                    here.tailnet.clone_from(address);
                }
            }
            Message::PairingOver(paired) => {
                if self.pairing.is_some() {
                    self.pairing = (!paired).then_some(Pairing::Failed);
                }
                self.read_machines();
            }
            Message::Forget(key) => {
                if let Some(device) = self
                    .devices
                    .iter()
                    .find(|device| device.key() == key)
                    .cloned()
                {
                    self.devices.retain(|kept| kept.key() != key);
                    forget_machine_async(&self.sender, device);
                }
            }
            Message::Close => {
                self.pairing = None;
                self.pc_pairing = None;
                self.details = None;
            }
            _ => self.update_pcs(message),
        }
    }

    fn view(&self, _: &Ui) -> View<Shown> {
        sections([self.this_pc_group(), self.pcs_group()]).into()
    }

    fn dialog(&self, ui: &Ui) -> Option<View<Shown>> {
        if let Some(pairing) = &self.pairing {
            return Some(Self::code_dialog(pairing));
        }
        if let Some(pairing) = &self.pc_pairing {
            return Some(Self::pc_pairing_dialog(ui, pairing));
        }
        let pc = self.pc(self.details.as_deref()?)?;
        Some(self.details_dialog(ui, pc))
    }

    fn showing(&mut self, shown: bool) {
        if !shown {
            self.refresh_on_show = true;
            return;
        }
        if !self.refresh_on_show {
            return;
        }
        self.refresh_on_show = false;
        self.read_machines();
        self.check_allowed();
    }
}

#[cfg(test)]
mod tests;
