//! Post-first-frame startup preload gated on local probes and availability,
//! keeping pages warm before the user clicks them without cold-activating
//! idle-exit daemons or starting active radio scans.

use std::{
    collections::{BTreeMap, HashMap},
    path::PathBuf,
    rc::Rc,
};

use meridian_config::groups;
use meridian_pages::{Availability, Probe};
use meridian_services::bluez;
use meridian_themes::Wallpaper;
use meridian_toolkit::Sender;

use super::{Message as Shown, Settings, catalog::index_of};
use crate::{
    about, app_catalog::AppCatalog, appearance, autostart, behaviour, bluetooth, config, keyboard,
    network, notifications, power, privacy, screen_time, sound, streaming,
};

#[derive(Clone)]
pub enum Message {
    ControlBatch {
        priority: Option<(bool, bool)>,
        gpu: Option<String>,
        lid: bool,
    },
    Bluetooth(zbus::Connection, Rc<bluez::Snapshot>),
    Sound(sound::Message),
    SoundSkipped,
    Power(power::Message),
    PowerSkipped,
    Privacy(privacy::Message),
    PrivacySkipped,
    Streaming(Rc<streaming::Initial>),
    Autostart(Rc<[autostart::Entry]>),
    Notifications(Vec<groups::NotifyingApp>, Rc<[notifications::App]>),
    ScreenTime(
        Rc<BTreeMap<String, screen_time::Day>>,
        Rc<[(String, screen_time::AppInfo)]>,
    ),
    KeyboardLayouts(Rc<HashMap<String, String>>),
    AboutDevice(Rc<about::Device>),
    DesktopIcons(bool, bool),
    Nmcli(bool),
    Wallpapers(Rc<[Wallpaper]>, Rc<[(String, PathBuf)]>),
    ActiveThumbnails(Rc<[(String, Option<PathBuf>)]>),
    LocalFsDone,
}

pub(crate) type ScreenTimeData = (
    Rc<BTreeMap<String, screen_time::Day>>,
    Rc<[(String, screen_time::AppInfo)]>,
);
pub(crate) type WallpapersData = (Rc<[Wallpaper]>, Rc<[(String, PathBuf)]>);

/// Cached snapshots populated after first frame and handed to pages when opened.
pub struct Preload {
    enabled: bool,
    apps: Rc<AppCatalog>,
    control_pending: bool,
    local_fs_pending: bool,
    screen_time_pending: bool,
    bluez_following: bool,
    sound_following: bool,
    power_following: bool,
    privacy_following: bool,
    streaming_pending: bool,
    priority: Option<(bool, bool)>,
    desktop_icons: Option<(bool, bool)>,
    gpu: Option<String>,
    about_device: Option<Rc<about::Device>>,
    lid_switch: Option<bool>,
    bluetooth: Option<(zbus::Connection, Rc<bluez::Snapshot>)>,
    sound: Option<Rc<sound::Initial>>,
    power: Option<Rc<power::Snapshot>>,
    privacy: Option<Rc<privacy::Initial>>,
    streaming: Option<Rc<streaming::Initial>>,
    autostart: Option<Rc<[autostart::Entry]>>,
    notifications: Option<(Vec<groups::NotifyingApp>, Rc<[notifications::App]>)>,
    screen_time: Option<ScreenTimeData>,
    keyboard_layouts: Option<Rc<HashMap<String, String>>>,
    wallpapers: Option<WallpapersData>,
    active_thumbnails: HashMap<String, Option<PathBuf>>,
    nmcli: Option<bool>,
}

impl Preload {
    /// Inert preload with no background tasks, used by isolated unit tests.
    pub(super) fn inert() -> Self {
        Self {
            enabled: false,
            apps: AppCatalog::new(),
            control_pending: false,
            local_fs_pending: false,
            screen_time_pending: false,
            bluez_following: false,
            sound_following: false,
            power_following: false,
            privacy_following: false,
            streaming_pending: false,
            priority: None,
            desktop_icons: None,
            gpu: None,
            about_device: None,
            lid_switch: None,
            bluetooth: None,
            sound: None,
            power: None,
            privacy: None,
            streaming: None,
            autostart: None,
            notifications: None,
            screen_time: None,
            keyboard_layouts: None,
            wallpapers: None,
            active_thumbnails: HashMap::new(),
            nmcli: None,
        }
    }

    /// Starts gated startup preloading for available subsystems and cheap local reads.
    pub(super) fn start(
        &mut self,
        sender: &Sender<Shown>,
        local: &Probe,
        availability: Availability,
        start_nm: impl FnOnce(),
    ) {
        self.enabled = true;
        if local.nm_unit {
            start_nm();
        }
        self.start_control_batch(sender);
        self.start_availability_services(sender, availability);
        self.start_owned_daemons(sender);
        self.start_local_fs(sender);
    }

    pub(super) fn on_availability(&mut self, sender: &Sender<Shown>, availability: Availability) {
        if !self.enabled {
            return;
        }
        self.start_availability_services(sender, availability);
    }

    fn start_control_batch(&mut self, sender: &Sender<Shown>) {
        self.control_pending = true;
        let sender = sender.clone();
        meridian_loop::spawn(async move {
            let (priority, gpu, lid) = futures_util::future::join3(
                behaviour::query_priority(),
                about::query_gpu(),
                power::detect_lid_switch_value(),
            )
            .await;
            sender.send(Shown::Preload(Message::ControlBatch { priority, gpu, lid }));
        });
    }

    fn start_availability_services(&mut self, sender: &Sender<Shown>, availability: Availability) {
        if availability.bluetooth && !self.bluez_following {
            self.bluez_following = true;
            bluetooth::follow_passive(sender, |connection, snapshot| {
                Shown::Preload(Message::Bluetooth(connection, snapshot))
            });
        }
        if availability.streaming && !self.streaming_pending && self.streaming.is_none() {
            self.streaming_pending = true;
            let sender = sender.clone();
            meridian_loop::spawn(async move {
                let initial = streaming::read_initial().await;
                sender.send(Shown::Preload(Message::Streaming(Rc::new(initial))));
            });
        }
    }

    fn start_owned_daemons(&mut self, sender: &Sender<Shown>) {
        self.sound_following = true;
        sound::follow_sound(
            sender,
            true,
            |message| Shown::Preload(Message::Sound(message)),
            Some(|| Shown::Preload(Message::SoundSkipped)),
        );
        self.power_following = true;
        power::follow_power(
            sender,
            true,
            None,
            |message| Shown::Preload(Message::Power(message)),
            Some(|| Shown::Preload(Message::PowerSkipped)),
        );
        self.privacy_following = true;
        let told = sender.clone();
        let catalog = Rc::clone(&self.apps);
        meridian_loop::spawn(async move {
            let wrap: fn(privacy::Message) -> Shown =
                |message| Shown::Preload(Message::Privacy(message));
            match privacy::connect_and_read(told.clone(), catalog, true, wrap).await {
                Some(initial) => told.send(wrap(privacy::Message::Loaded(Rc::new(initial)))),
                None => told.send(Shown::Preload(Message::PrivacySkipped)),
            }
        });
    }

    fn start_local_fs(&mut self, sender: &Sender<Shown>) {
        self.local_fs_pending = true;
        self.apps.warm();
        let keep_screen_time = config::get::<groups::Privacy>().screen_time;
        self.screen_time_pending = keep_screen_time;
        let notifying_apps = config::get::<groups::NotifyingApps>().apps;
        let active_wallpapers = active_wallpaper_uris();
        let sender = sender.clone();
        meridian_loop::spawn(async move {
            futures_util::future::join(
                preload_user_files(&sender, notifying_apps, keep_screen_time),
                preload_system_files(&sender, active_wallpapers),
            )
            .await;
            sender.send(Shown::Preload(Message::LocalFsDone));
        });
    }

    /// Applies an incoming preload result to the cache and returns any page
    /// message(s) that should be forwarded if the target page is already open.
    pub(super) fn apply(&mut self, message: &Message) -> Vec<(&'static str, Shown)> {
        let mut forwarded = Vec::new();
        if !self.apply_service(message, &mut forwarded) {
            self.apply_local(message, &mut forwarded);
        }
        forwarded
    }

    fn apply_service(
        &mut self,
        message: &Message,
        forwarded: &mut Vec<(&'static str, Shown)>,
    ) -> bool {
        match message {
            Message::ControlBatch { priority, gpu, lid } => {
                self.control_pending = false;
                self.priority = *priority;
                self.gpu.clone_from(gpu);
                self.lid_switch = Some(*lid);
                if let Some((cpu, vram)) = *priority {
                    forwarded.push((
                        "behaviour",
                        Shown::Behaviour(behaviour::Message::Supported { cpu, vram }),
                    ));
                }
                if let Some(gpu) = gpu {
                    forwarded.push(("about", Shown::About(about::Message::Gpu(gpu.clone()))));
                }
                forwarded.push(("power", Shown::Power(power::Message::LidSwitch(*lid))));
            }
            Message::Bluetooth(connection, snapshot) => {
                self.bluetooth = Some((connection.clone(), Rc::clone(snapshot)));
                forwarded.push((
                    "bluetooth",
                    Shown::Bluetooth(bluetooth::Message::Read(
                        connection.clone(),
                        Rc::clone(snapshot),
                    )),
                ));
            }
            Message::Sound(message) => {
                self.apply_sound_update(message);
                forwarded.push(("sound", Shown::Sound(message.clone())));
            }
            Message::SoundSkipped => self.sound_following = false,
            Message::Power(message) => {
                self.apply_power_update(message);
                forwarded.push(("power", Shown::Power(message.clone())));
            }
            Message::PowerSkipped => self.power_following = false,
            Message::Privacy(message) => {
                self.apply_privacy_update(message);
                forwarded.push(("privacy", Shown::Privacy(message.clone())));
            }
            Message::PrivacySkipped => self.privacy_following = false,
            Message::Streaming(initial) => {
                self.streaming_pending = false;
                self.streaming = Some(Rc::clone(initial));
                forwarded.push((
                    "connectivity",
                    Shown::Streaming(streaming::Message::Ready(Rc::clone(initial))),
                ));
            }
            _ => return false,
        }
        true
    }

    fn apply_sound_update(&mut self, message: &sound::Message) {
        if let sound::Message::Ready(initial) = message {
            self.sound = Some(Rc::clone(initial));
            return;
        }
        let Some(cached) = self.sound.as_mut() else {
            return;
        };
        let initial = Rc::make_mut(cached);
        match message {
            sound::Message::Audio(audio) => initial.audio.clone_from(audio),
            sound::Message::Owner(owner) => initial.owner.clone_from(owner),
            _ => {}
        }
    }

    fn apply_power_update(&mut self, message: &power::Message) {
        if let power::Message::Snapshot(snapshot) = message {
            self.power = Some(Rc::clone(snapshot));
            return;
        }
        let Some(cached) = self.power.as_mut() else {
            return;
        };
        let snapshot = Rc::make_mut(cached);
        match message {
            power::Message::Modes { offered, active } => {
                snapshot.offered.clone_from(offered);
                snapshot.active.clone_from(active);
                snapshot.profiles_watched = true;
            }
            power::Message::Battery(battery) => {
                snapshot.battery.clone_from(battery);
                if battery.is_none() {
                    snapshot.history = None;
                }
                snapshot.upower_watched = true;
            }
            &power::Message::OnBattery(on_battery) => {
                snapshot.on_battery = on_battery;
                snapshot.upower_watched = true;
            }
            power::Message::Device(path, health) => {
                let path_changed = snapshot
                    .device
                    .as_ref()
                    .is_none_or(|(current, _)| current != path);
                snapshot.device = Some((path.clone(), health.clone()));
                if path_changed {
                    snapshot.history = None;
                }
                snapshot.upower_watched = true;
            }
            _ => {}
        }
    }

    fn apply_privacy_update(&mut self, message: &privacy::Message) {
        if let privacy::Message::Loaded(initial) = message {
            self.privacy = Some(Rc::clone(initial));
            return;
        }
        let Some(cached) = self.privacy.as_mut() else {
            return;
        };
        let initial = Rc::make_mut(cached);
        match message {
            privacy::Message::Remembered(granted) => {
                initial.remembered = Rc::clone(granted);
                initial.remembered_loaded = true;
            }
            privacy::Message::Keyrings(read) => {
                initial.keyrings = Rc::clone(read);
                initial.keyrings_loaded = true;
            }
            _ => {}
        }
    }

    fn apply_local(&mut self, message: &Message, forwarded: &mut Vec<(&'static str, Shown)>) {
        match message {
            Message::Autostart(entries) => {
                self.autostart = Some(Rc::clone(entries));
                forwarded.push((
                    "autostart",
                    Shown::Autostart(autostart::Message::Entries(1, Rc::clone(entries))),
                ));
            }
            Message::Notifications(listed, apps) => {
                self.notifications = Some((listed.clone(), Rc::clone(apps)));
                forwarded.push((
                    "notifications",
                    Shown::Notifications(notifications::Message::Preloaded(
                        listed.clone(),
                        Rc::clone(apps),
                    )),
                ));
            }
            Message::ScreenTime(days, apps) => {
                self.screen_time_pending = false;
                self.screen_time = Some((Rc::clone(days), Rc::clone(apps)));
                forwarded.push((
                    "screen-time",
                    Shown::ScreenTime(screen_time::Message::Loaded(
                        1,
                        Rc::clone(days),
                        Rc::clone(apps),
                    )),
                ));
            }
            Message::KeyboardLayouts(layouts) => {
                self.keyboard_layouts = Some(Rc::clone(layouts));
                forwarded.push((
                    "keyboard",
                    Shown::Keyboard(keyboard::Message::Layouts(Rc::clone(layouts))),
                ));
            }
            Message::AboutDevice(device) => {
                self.about_device = Some(Rc::clone(device));
                forwarded.push((
                    "about",
                    Shown::About(about::Message::Device(Rc::clone(device))),
                ));
            }
            &Message::DesktopIcons(available, enabled) => {
                self.desktop_icons = Some((available, enabled));
                forwarded.push((
                    "behaviour",
                    Shown::Behaviour(behaviour::Message::DesktopIconsState { available, enabled }),
                ));
            }
            &Message::Nmcli(available) => {
                self.nmcli = Some(available);
                forwarded.push((
                    "network",
                    Shown::Network(network::Message::CanImport(available)),
                ));
            }
            Message::Wallpapers(listed, thumbnails) => {
                self.wallpapers = Some((Rc::clone(listed), Rc::clone(thumbnails)));
                forwarded.push((
                    "appearance",
                    Shown::Appearance(appearance::Message::Listed {
                        listing: 1,
                        listed: Rc::clone(listed),
                        thumbnails: Rc::clone(thumbnails),
                    }),
                ));
            }
            Message::ActiveThumbnails(batch) => {
                for (uri, path) in batch.iter() {
                    self.active_thumbnails.insert(uri.clone(), path.clone());
                }
                forwarded.push((
                    "appearance",
                    Shown::Appearance(appearance::Message::Thumbnails(Rc::clone(batch))),
                ));
            }
            Message::LocalFsDone => {
                self.local_fs_pending = false;
                self.screen_time_pending = false;
            }
            _ => {}
        }
    }

    pub(crate) fn apps(&self) -> Rc<AppCatalog> {
        Rc::clone(&self.apps)
    }

    pub(crate) fn control_pending(&self) -> bool {
        self.control_pending
    }

    pub(crate) fn local_fs_pending(&self) -> bool {
        self.local_fs_pending
    }

    pub(crate) fn screen_time_pending(&self) -> bool {
        self.screen_time_pending
    }

    pub(crate) fn bluez_following(&self) -> bool {
        self.bluez_following
    }

    pub(crate) fn sound_following(&self) -> bool {
        self.sound_following
    }

    pub(crate) fn power_following(&self) -> bool {
        self.power_following
    }

    pub(crate) fn privacy_following(&self) -> bool {
        self.privacy_following
    }

    pub(crate) fn streaming_pending(&self) -> bool {
        self.streaming_pending
    }

    pub(crate) fn priority(&self) -> Option<(bool, bool)> {
        self.priority
    }

    pub(crate) fn desktop_icons(&self) -> Option<(bool, bool)> {
        self.desktop_icons
    }

    pub(crate) fn gpu(&self) -> Option<String> {
        self.gpu.clone()
    }

    pub(crate) fn about_device(&self) -> Option<Rc<about::Device>> {
        self.about_device.as_ref().map(Rc::clone)
    }

    pub(crate) fn lid_switch(&self) -> Option<bool> {
        self.lid_switch
    }

    pub(crate) fn bluetooth(&self) -> Option<(zbus::Connection, Rc<bluez::Snapshot>)> {
        self.bluetooth
            .as_ref()
            .map(|(conn, snap)| (conn.clone(), Rc::clone(snap)))
    }

    pub(crate) fn sound(&self) -> Option<Rc<sound::Initial>> {
        self.sound.as_ref().map(Rc::clone)
    }

    pub(crate) fn power(&self) -> Option<Rc<power::Snapshot>> {
        self.power.as_ref().map(Rc::clone)
    }

    pub(crate) fn privacy(&self) -> Option<Rc<privacy::Initial>> {
        self.privacy.as_ref().map(Rc::clone)
    }

    pub(crate) fn streaming(&self) -> Option<Rc<streaming::Initial>> {
        self.streaming.as_ref().map(Rc::clone)
    }

    pub(crate) fn autostart(&self) -> Option<Rc<[autostart::Entry]>> {
        self.autostart.as_ref().map(Rc::clone)
    }

    pub(crate) fn notifications(
        &self,
    ) -> Option<(Vec<groups::NotifyingApp>, Rc<[notifications::App]>)> {
        self.notifications
            .as_ref()
            .map(|(listed, apps)| (listed.clone(), Rc::clone(apps)))
    }

    pub(crate) fn screen_time(&self) -> Option<ScreenTimeData> {
        self.screen_time
            .as_ref()
            .map(|(days, apps)| (Rc::clone(days), Rc::clone(apps)))
    }

    pub(crate) fn keyboard_layouts(&self) -> Option<Rc<HashMap<String, String>>> {
        self.keyboard_layouts.as_ref().map(Rc::clone)
    }

    pub(crate) fn wallpapers(&self) -> Option<WallpapersData> {
        self.wallpapers
            .as_ref()
            .map(|(listed, thumbs)| (Rc::clone(listed), Rc::clone(thumbs)))
    }

    pub(crate) fn active_thumbnails(&self) -> HashMap<String, Option<PathBuf>> {
        self.active_thumbnails.clone()
    }

    pub(crate) fn nmcli(&self) -> Option<bool> {
        self.nmcli
    }

    #[cfg(test)]
    pub(crate) fn for_test() -> Self {
        Self::inert()
    }

    #[cfg(test)]
    pub(crate) fn set_local_fs_pending(&mut self, pending: bool) {
        self.local_fs_pending = pending;
    }

    #[cfg(test)]
    pub(crate) fn apply_test(&mut self, message: &Message) {
        let _ = self.apply(message);
    }
}

async fn preload_user_files(
    sender: &Sender<Shown>,
    notifying_apps: Vec<groups::NotifyingApp>,
    keep_screen_time: bool,
) {
    let autostart_fut = async {
        if let Ok(entries) = meridian_loop::off_thread(autostart::entries).await {
            sender.send(Shown::Preload(Message::Autostart(entries.into())));
        }
    };
    let notifications_fut = async {
        if let Ok((listed, apps)) = meridian_loop::off_thread(move || {
            let apps = notifications::resolve_apps_with(&notifying_apps, None);
            (notifying_apps, apps)
        })
        .await
        {
            sender.send(Shown::Preload(Message::Notifications(listed, apps.into())));
        }
    };
    let screen_time_fut = async {
        if !keep_screen_time {
            return;
        }
        let file = screen_time::state_file();
        if let Ok((days, apps)) =
            meridian_loop::off_thread(move || screen_time::read_with_apps(&file, None)).await
        {
            sender.send(Shown::Preload(Message::ScreenTime(
                Rc::new(days),
                Rc::from(apps),
            )));
        }
    };
    let keyboard_fut = async {
        if let Ok(layouts) = meridian_loop::off_thread(keyboard::known_layouts).await {
            sender.send(Shown::Preload(Message::KeyboardLayouts(Rc::new(layouts))));
        }
    };
    let about_fut = async {
        if let Ok(device) = meridian_loop::off_thread(about::read_device).await {
            sender.send(Shown::Preload(Message::AboutDevice(Rc::new(device))));
        }
    };
    futures_util::future::join5(
        autostart_fut,
        notifications_fut,
        screen_time_fut,
        keyboard_fut,
        about_fut,
    )
    .await;
}

async fn preload_system_files(sender: &Sender<Shown>, active_wallpapers: (String, String)) {
    let desktop_icons_fut = async {
        if let Ok((available, enabled)) =
            meridian_loop::off_thread(behaviour::read_desktop_icons).await
        {
            sender.send(Shown::Preload(Message::DesktopIcons(available, enabled)));
        }
    };
    let nmcli_fut = async {
        let available = meridian_loop::off_thread(network::has_nmcli)
            .await
            .unwrap_or(false);
        sender.send(Shown::Preload(Message::Nmcli(available)));
    };
    let active = active_wallpapers.clone();
    let wallpapers_fut = async {
        if let Ok((listed, thumbnails)) =
            meridian_loop::off_thread(move || appearance::list_with_cached_thumbnails(active)).await
        {
            sender.send(Shown::Preload(Message::Wallpapers(
                listed.into(),
                thumbnails.into(),
            )));
        }
    };
    let active_thumbs_fut = async {
        let batch = appearance::warm_active_thumbnails(active_wallpapers).await;
        if !batch.is_empty() {
            sender.send(Shown::Preload(Message::ActiveThumbnails(batch.into())));
        }
    };
    futures_util::future::join4(
        desktop_icons_fut,
        nmcli_fut,
        wallpapers_fut,
        active_thumbs_fut,
    )
    .await;
}

fn active_wallpaper_uris() -> (String, String) {
    let groups::Wallpaper {
        picture: light,
        dark_picture: dark,
        ..
    } = config::get();
    let dark = if dark.is_empty() { light.clone() } else { dark };
    (light, dark)
}

pub(super) fn follow_modems(sender: &Sender<Shown>) {
    let sender = sender.clone();
    // Followed for as long as Settings runs.
    meridian_loop::spawn(async move {
        let modems = match meridian_loop::bus::system().await {
            Ok(connection) => meridian_modem::follow(&connection).await,
            Err(error) => Err(error),
        };
        let mut modems = match modems {
            Ok(modems) => modems,
            Err(error) => {
                tracing::warn!("the modems are not followed: {error}");
                return;
            }
        };
        while let Some(modems) = modems.next().await {
            sender.send(Shown::Modems(modems.into()));
        }
    });
}

pub(super) fn probe_availability(sender: &Sender<Shown>, local: Probe) {
    let initial = Availability::from_probe(&local);
    if !initial.needs_bus_probe() {
        return;
    }
    let sender = sender.clone();
    meridian_loop::spawn(async move {
        let bus = meridian_loop::bus::system().await.ok();
        let detected = Availability::detect_with(local, bus.as_ref()).await;
        if detected != initial {
            sender.send(Shown::Availability(detected));
        }
    });
}

impl Settings {
    pub(super) fn apply_availability(&mut self, availability: Availability) {
        let was_available = self.shown_available();
        self.availability = availability;
        self.ui.availability = availability;
        self.preload.on_availability(&self.sender, availability);
        if self.shown_available() && !was_available {
            self.show(self.shown);
        } else if !self.shown_available()
            && was_available
            && let Some(page) = self.pages[self.shown].as_mut()
        {
            page.showing(false);
        }
        if let Some(sub_id) = self.subpage.active()
            && self
                .active_page_name()
                .is_some_and(|name| self.subpage_available(name, sub_id))
            && let Some(page) = self.pages[self.shown].as_mut()
        {
            page.subpage_changed(&self.ui, Some(sub_id));
        }
    }

    pub(super) fn apply_preload(&mut self, message: &Message) -> bool {
        let forwarded = self.preload.apply(message);
        match message {
            Message::SoundSkipped
                if index_of("sound").is_some_and(|idx| self.pages[idx].is_some()) =>
            {
                sound::follow_sound(&self.sender, false, Shown::Sound, None);
            }
            Message::PowerSkipped
                if index_of("power").is_some_and(|idx| self.pages[idx].is_some()) =>
            {
                power::follow_power(
                    &self.sender,
                    false,
                    self.preload.lid_switch(),
                    Shown::Power,
                    None,
                );
            }
            Message::PrivacySkipped
                if index_of("privacy").is_some_and(|idx| self.pages[idx].is_some()) =>
            {
                let told = self.sender.clone();
                let catalog = self.preload.apps();
                meridian_loop::spawn(async move {
                    if let Some(initial) =
                        privacy::connect_and_read(told.clone(), catalog, false, Shown::Privacy)
                            .await
                    {
                        told.send(Shown::Privacy(privacy::Message::Loaded(Rc::new(initial))));
                    }
                });
            }
            _ => {}
        }
        let mut shown_changed = false;
        for (target, page_message) in forwarded {
            let Some(index) = index_of(target) else {
                continue;
            };
            let Some(page) = self.pages[index].as_mut() else {
                continue;
            };
            let changed = page.update_changed(&self.ui, &page_message);
            if index == self.shown {
                shown_changed |= changed;
            }
        }
        shown_changed
    }
}
