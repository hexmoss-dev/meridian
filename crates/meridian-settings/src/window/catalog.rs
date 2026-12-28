//! Settings page catalog, availability rules, and page instantiation.

use meridian_locale::{tr, tr_noop};
use meridian_pages::Needs;
use meridian_toolkit::Sender;
use std::rc::Rc;

use super::{Message, Page, Preload, Settings};
use crate::{
    about, appearance, autostart, behaviour, bluetooth, control_center, date_time, default_apps,
    displays, dock, fonts, keyboard, mobile_network, mouse, multitasking, network, notifications,
    panel, power, privacy, screen_time, search, shortcuts, sound, streaming, themes, users, wifi,
    window_rules,
};

/// Names pages went by before they were merged into others.
pub(super) const FORMER_NAMES: [(&str, &str); 1] = [("passwords", "privacy")];

type Make = fn(&Sender<Message>) -> Box<dyn Page>;
type MakePreloaded = fn(&Sender<Message>, &Preload) -> Box<dyn Page>;
type MakeNetwork = fn(&Sender<Message>, Rc<network::Nm>) -> Box<dyn Page>;
type MakeNetworkPreloaded = fn(&Sender<Message>, Rc<network::Nm>, &Preload) -> Box<dyn Page>;

#[derive(Clone, Copy)]
pub(super) enum Maker {
    Page(Make),
    Preloaded(MakePreloaded),
    Network(MakeNetwork),
    NetworkPreloaded(MakeNetworkPreloaded),
}

pub(super) struct Entry {
    pub(super) name: &'static str,
    pub(super) title: &'static str,
    pub(super) icon: &'static str,
    pub(super) make: Option<Maker>,
}

const fn entry(
    name: &'static str,
    title: &'static str,
    icon: &'static str,
    make: Option<Make>,
) -> Entry {
    Entry {
        name,
        title,
        icon,
        make: match make {
            Some(make) => Some(Maker::Page(make)),
            None => None,
        },
    }
}

const fn preloaded_entry(
    name: &'static str,
    title: &'static str,
    icon: &'static str,
    make: MakePreloaded,
) -> Entry {
    Entry {
        name,
        title,
        icon,
        make: Some(Maker::Preloaded(make)),
    }
}

const fn network_entry(
    name: &'static str,
    title: &'static str,
    icon: &'static str,
    make: MakeNetwork,
) -> Entry {
    Entry {
        name,
        title,
        icon,
        make: Some(Maker::Network(make)),
    }
}

const fn network_preloaded_entry(
    name: &'static str,
    title: &'static str,
    icon: &'static str,
    make: MakeNetworkPreloaded,
) -> Entry {
    Entry {
        name,
        title,
        icon,
        make: Some(Maker::NetworkPreloaded(make)),
    }
}

pub(super) const SECTIONS: [(&str, &[Entry]); 5] = [
    (
        tr_noop!("devices"),
        &[
            entry(
                "displays",
                tr_noop!("displays"),
                "video-display-symbolic",
                Some(displays::page),
            ),
            network_entry(
                "wifi",
                tr_noop!("wi-fi"),
                "network-wireless-symbolic",
                wifi::page,
            ),
            network_entry(
                mobile_network::NAME,
                tr_noop!("mobile-network"),
                "network-cellular-signal-excellent-symbolic",
                mobile_network::page,
            ),
            network_preloaded_entry(
                "network",
                tr_noop!("network"),
                "network-wired-symbolic",
                network::page,
            ),
            preloaded_entry(
                "bluetooth",
                tr_noop!("bluetooth"),
                "bluetooth-symbolic",
                bluetooth::page,
            ),
            preloaded_entry(
                "sound",
                tr_noop!("sound"),
                "audio-speakers-symbolic",
                sound::page,
            ),
            preloaded_entry(
                "power",
                tr_noop!("power"),
                "power-profile-balanced-symbolic",
                power::page,
            ),
            preloaded_entry(
                "keyboard",
                tr_noop!("keyboard"),
                "input-keyboard-symbolic",
                keyboard::page,
            ),
            preloaded_entry(
                "shortcuts",
                tr_noop!("keyboard-shortcuts"),
                "preferences-desktop-keyboard-shortcuts-symbolic",
                shortcuts::page,
            ),
            entry(
                "mouse",
                tr_noop!("mouse-touchpad"),
                "input-mouse-symbolic",
                Some(mouse::page),
            ),
        ],
    ),
    (
        tr_noop!("look"),
        &[
            preloaded_entry(
                "appearance",
                tr_noop!("appearance"),
                "preferences-desktop-appearance-symbolic",
                appearance::page,
            ),
            entry(
                "themes",
                tr_noop!("themes"),
                "applications-graphics-symbolic",
                Some(themes::page),
            ),
            entry(
                "fonts",
                tr_noop!("fonts"),
                "preferences-desktop-font-symbolic",
                Some(fonts::page),
            ),
        ],
    ),
    (
        tr_noop!("desktop"),
        &[
            entry(
                "panel",
                tr_noop!("panel"),
                "go-top-symbolic",
                Some(panel::page),
            ),
            entry(
                "control-center",
                tr_noop!("control-center"),
                "control-center-symbolic",
                Some(control_center::page),
            ),
            entry(
                "dock",
                tr_noop!("dock"),
                "user-bookmarks-symbolic",
                Some(dock::page),
            ),
            preloaded_entry(
                "notifications",
                tr_noop!("notifications"),
                "preferences-system-notifications-symbolic",
                notifications::page,
            ),
            preloaded_entry(
                "behaviour",
                tr_noop!("behaviour"),
                "preferences-system-symbolic",
                behaviour::page,
            ),
            entry(
                "multitasking",
                tr_noop!("multitasking"),
                "preferences-desktop-multitasking-symbolic",
                Some(multitasking::page),
            ),
            entry(
                "window-rules",
                tr_noop!("window-rules"),
                "focus-windows-symbolic",
                Some(window_rules::page),
            ),
        ],
    ),
    (
        tr_noop!("apps"),
        &[
            entry(
                "search",
                tr_noop!("search"),
                "system-search-symbolic",
                Some(search::page),
            ),
            preloaded_entry(
                "default-apps",
                tr_noop!("default-apps"),
                "application-x-addon-symbolic",
                default_apps::page,
            ),
            preloaded_entry(
                "autostart",
                tr_noop!("autostart"),
                "system-run-symbolic",
                autostart::page,
            ),
        ],
    ),
    (
        tr_noop!("system"),
        &[
            preloaded_entry(
                "streaming",
                tr_noop!("streaming"),
                "network-transmit-symbolic",
                streaming::page,
            ),
            entry(
                "date-time",
                tr_noop!("date-time"),
                "preferences-system-time-symbolic",
                Some(date_time::page),
            ),
            preloaded_entry(
                "screen-time",
                tr_noop!("screen-time"),
                "screen-time-symbolic",
                screen_time::page,
            ),
            preloaded_entry(
                "privacy",
                tr_noop!("privacy-security"),
                "preferences-system-privacy-symbolic",
                privacy::page,
            ),
            entry(
                "users",
                tr_noop!("users"),
                "system-users-symbolic",
                Some(users::page),
            ),
            preloaded_entry(
                "about",
                tr_noop!("about"),
                "help-about-symbolic",
                about::page,
            ),
        ],
    ),
];

pub(super) fn in_order() -> impl Iterator<Item = &'static Entry> {
    SECTIONS.iter().flat_map(|(_, pages)| pages.iter())
}

pub(super) fn index_of(name: &str) -> Option<usize> {
    in_order().position(|entry| entry.name == name)
}

pub(super) fn unavailable_copy(needs: Needs) -> Option<(String, String)> {
    match needs {
        Needs::Streaming => Some((
            tr!("streaming-not-installed"),
            tr!("install-streaming-to-use"),
        )),
        Needs::Bluetooth => Some((
            tr!("bluetooth-unavailable"),
            tr!("bluetooth-service-or-adapter-missing"),
        )),
        Needs::Wifi => Some((
            tr!("wifi-unavailable"),
            tr!("wifi-service-or-adapter-missing"),
        )),
        Needs::Nothing | Needs::Modem => None,
    }
}

impl Settings {
    pub(super) fn component_available(&self, name: &str) -> bool {
        match meridian_pages::page(name).map_or(Needs::Nothing, meridian_pages::Page::needs) {
            Needs::Streaming => self.availability.streaming,
            Needs::Bluetooth => self.availability.bluetooth,
            Needs::Wifi => self.availability.wifi,
            Needs::Nothing | Needs::Modem => true,
        }
    }

    pub(super) fn shown_available(&self) -> bool {
        self.active_page_name()
            .is_none_or(|name| self.component_available(name))
    }

    pub(super) fn lists(&self, entry: &Entry, place: usize) -> bool {
        let wanted = self
            .availability
            .lists_name(entry.name, !self.ui.modems.is_empty());
        wanted || place == self.shown
    }

    pub(super) fn shared_nm(&mut self) -> Rc<network::Nm> {
        Rc::clone(
            self.nm
                .get_or_insert_with(|| network::Nm::follow(&self.sender)),
        )
    }

    pub(super) fn show(&mut self, at: usize) {
        if let Some(page) = self.pages[self.shown].as_mut()
            && self.shown != at
        {
            page.showing(false);
        }
        self.shown = at;
        self.ui.open = None;
        if self.pages[at].is_none()
            && let Some(entry) = in_order().nth(at)
            && let Some(make) = entry.make
            && self.component_available(entry.name)
        {
            let page = match make {
                Maker::Page(make) => make(&self.sender),
                Maker::Preloaded(make) => make(&self.sender, &self.preload),
                Maker::Network(make) => {
                    let nm = self.shared_nm();
                    make(&self.sender, nm)
                }
                Maker::NetworkPreloaded(make) => {
                    let nm = self.shared_nm();
                    make(&self.sender, nm, &self.preload)
                }
            };
            self.pages[at] = Some(page);
        }
        if self.shown_available()
            && let Some(page) = self.pages[at].as_mut()
        {
            page.showing(true);
        }
    }

    pub(super) fn show_named(&mut self, name: &str, reveal_sidebar: bool) {
        let name = FORMER_NAMES
            .iter()
            .find_map(|&(former, now)| (former == name).then_some(now))
            .unwrap_or(name);
        if let Some(at) = in_order().position(|entry| entry.name == name) {
            self.show(at);
            if self.narrow.get() {
                self.narrow_sidebar_open.set(false);
                self.search.clear();
            }
            if reveal_sidebar
                && self.search.trim().is_empty()
                && let Some(entry) = in_order().nth(at)
            {
                self.sender.reveal(("sidebar", entry.name));
            }
        } else {
            tracing::warn!("no page {name}");
        }
    }

    pub(super) fn active_page_name(&self) -> Option<&'static str> {
        in_order().nth(self.shown).map(|entry| entry.name)
    }
}
