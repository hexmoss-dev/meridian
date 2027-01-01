//! Applets: what can be placed on the panel and in the dock, and where each
//! placed one is. The shell draws them and Settings arranges them, both
//! from what is kept here.

pub mod check;
pub mod folders;
pub mod program;
pub mod secrets;
pub mod settings;
pub mod sources;

use meridian_locale::tr;
use std::{
    collections::{BTreeMap, HashMap},
    hash::BuildHasher,
};

use meridian_config::{
    Group,
    groups::{Dock, Panel},
};

/// The layout of every display without one of its own.
pub const EVERY_DISPLAY: &str = Panel::EVERY_DISPLAY;

/// A third of the panel or the dock: its start, its middle or its end.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Lane {
    Start,
    Center,
    End,
}

impl Lane {
    pub const ALL: [Self; 3] = [Self::Start, Self::Center, Self::End];

    pub fn name(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::Center => "center",
            Self::End => "end",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|lane| lane.name() == name)
    }

    /// Where it is in [`Lane::ALL`].
    pub fn index(self) -> usize {
        self as usize
    }
}

/// An applet placed in a lane. One kind can be placed more than once, each
/// an instance with settings of its own: "clock", then "clock#2".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Placement {
    pub lane: Lane,
    pub instance: String,
}

impl Placement {
    pub fn new(lane: Lane, instance: &str) -> Self {
        Self {
            lane,
            instance: instance.to_owned(),
        }
    }

    pub fn kind(&self) -> &str {
        kind(&self.instance)
    }
}

/// The kind of applet `instance` is an instance of.
pub fn kind(instance: &str) -> &str {
    instance.split_once('#').map_or(instance, |(kind, _)| kind)
}

/// A name for another instance of `kind` that none of `taken` has.
pub fn new_instance<'a>(kind: &str, taken: impl IntoIterator<Item = &'a str>) -> String {
    let taken: Vec<&str> = taken.into_iter().collect();
    // One of as many names as are taken, and one more, is free.
    std::iter::once(kind.to_owned())
        .chain((2..=taken.len() + 1).map(|number| format!("{kind}#{number}")))
        .find(|name| !taken.contains(&name.as_str()))
        .unwrap_or_else(|| kind.to_owned())
}

/// The layouts of `panel`, by display; placements in a lane that is not
/// one left out.
pub fn layouts(panel: &Panel) -> HashMap<String, Vec<Placement>> {
    panel
        .layouts
        .iter()
        .map(|(display, placements)| (display.clone(), placements_from(placements)))
        .collect()
}

fn placements_from(placed: &[(String, String)]) -> Vec<Placement> {
    placed
        .iter()
        .filter_map(|(lane, instance)| {
            Lane::from_name(lane).map(|lane| Placement::new(lane, instance))
        })
        .collect()
}

/// `layouts` as the panel's settings keep them.
pub fn layouts_to<S: BuildHasher>(
    layouts: &HashMap<String, Vec<Placement>, S>,
) -> BTreeMap<String, Vec<(String, String)>> {
    layouts
        .iter()
        .map(|(display, placements)| (display.clone(), dock_layout_to(placements)))
        .collect()
}

/// The applets of `dock`, lane by lane.
pub fn dock_layout(dock: &Dock) -> Vec<Placement> {
    let mut placements = placements_from(&dock.applets);
    placements.sort_by_key(|placement| placement.lane.index());
    placements
}

/// The applets of `dock`, lane by lane.
pub fn dock_applets(dock: &Dock) -> Vec<String> {
    dock_layout(dock)
        .into_iter()
        .map(|placement| placement.instance)
        .collect()
}

/// `placements` as the panel's and the dock's settings keep them.
pub fn dock_layout_to(placements: &[Placement]) -> Vec<(String, String)> {
    placements
        .iter()
        .map(|placement| (placement.lane.name().to_owned(), placement.instance.clone()))
        .collect()
}

/// The layout of the display plugged in at `connector`: its own, or else
/// that of every display.
pub fn layout(panel: &Panel, connector: &str) -> Vec<Placement> {
    let mut layouts = layouts(panel);
    layouts
        .remove(connector)
        .or_else(|| layouts.remove(EVERY_DISPLAY))
        .unwrap_or_default()
}

/// The layout of every display out of the box on this device.
pub fn default_layout() -> Vec<Placement> {
    layout(
        &Panel::default_on(meridian_device::current()),
        EVERY_DISPLAY,
    )
}

/// Keeps `placements` as the layout of the display at `connector`, or of
/// every display for [`EVERY_DISPLAY`].
pub fn set_layout(panel: &mut Panel, connector: &str, placements: &[Placement]) {
    panel
        .layouts
        .insert(connector.to_owned(), dock_layout_to(placements));
}

/// Whether an instance that `picked` says of is placed: on the panel of any
/// display, or in the dock.
pub fn placed_anywhere(panel: &Panel, dock: &Dock, picked: impl Fn(&str) -> bool) -> bool {
    instances_anywhere(panel, dock)
        .iter()
        .any(|instance| picked(instance))
}

/// Every instance placed: on the panel of each display, then in the dock.
pub fn instances_anywhere(panel: &Panel, dock: &Dock) -> Vec<String> {
    let mut instances: Vec<String> = layouts(panel)
        .into_values()
        .flatten()
        .map(|placement| placement.instance)
        .collect();
    instances.extend(dock_applets(dock));
    instances
}

/// Takes every instance of `kind_of` off the panel of each display and
/// returns them.
pub fn take_off_panel(panel: &mut Panel, kind_of: &str) -> Vec<String> {
    let mut taken = Vec::new();
    for placed in panel.layouts.values_mut() {
        placed.retain(|(_, instance)| {
            let keep = kind(instance) != kind_of;
            if !keep {
                taken.push(instance.clone());
            }
            keep
        });
    }
    taken.sort();
    taken.dedup();
    taken
}

/// Takes every instance of `kind_of` out of `dock` and returns them.
pub fn take_off_dock(dock: &mut Dock, kind_of: &str) -> Vec<String> {
    let mut taken = Vec::new();
    dock.applets.retain(|(_, instance)| {
        let keep = kind(instance) != kind_of;
        if !keep {
            taken.push(instance.clone());
        }
        keep
    });
    taken.sort();
    taken.dedup();
    taken
}

/// Takes every instance of `kind_of` off the panel of each display and out of
/// the dock, and returns them.
pub fn take_off_everywhere(panel: &mut Panel, dock: &mut Dock, kind_of: &str) -> Vec<String> {
    let mut taken = take_off_panel(panel, kind_of);
    taken.extend(take_off_dock(dock, kind_of));
    taken.sort();
    taken.dedup();
    taken
}

const STATUS_APPLETS: &[&str] = &["network", "bluetooth", "volume", "battery"];

fn normalize_clock_placements(
    placements: &mut Vec<(String, String)>,
    removed_clocks: &mut Vec<String>,
) -> bool {
    let mut changed = false;
    let mut kept_clock = placements.iter().any(|(_, instance)| instance == "clock");
    placements.retain_mut(|(_, instance)| {
        if kind(instance) != "clock" || instance == "clock" {
            return true;
        }
        removed_clocks.push(instance.clone());
        changed = true;
        if !kept_clock {
            "clock".clone_into(instance);
            kept_clock = true;
            return true;
        }
        false
    });
    changed
}

/// Splices the standalone status applets ahead of `"control-center"` on saved
/// custom layouts that do not yet carry any of them, normalizes a sole
/// numbered clock instance (`"clock#2"`) to `"clock"`, removes extra clock
/// duplicates, and clears stale `"timezone"` settings. Runs once per
/// configuration via [`Panel::status_applets_placed`].
pub fn migrate_status_applets(panel: &mut Panel) -> bool {
    if panel.status_applets_placed {
        return false;
    }
    let mut changed = false;
    let mut removed_clocks = Vec::new();
    for placements in panel.layouts.values_mut() {
        changed |= normalize_clock_placements(placements, &mut removed_clocks);
        let has_status = placements
            .iter()
            .any(|(_, instance)| STATUS_APPLETS.contains(&kind(instance)));
        if !has_status
            && let Some(at) = placements
                .iter()
                .position(|(_, instance)| kind(instance) == "control-center")
        {
            let lane = placements[at].0.clone();
            let spliced = STATUS_APPLETS
                .iter()
                .map(|&id| (lane.clone(), id.to_owned()));
            placements.splice(at..at, spliced);
            changed = true;
        }
    }
    for instance in removed_clocks {
        panel.applet_settings.remove(&instance);
    }
    if let Some(clock_settings) = panel.applet_settings.get_mut("clock")
        && clock_settings.remove("timezone").is_some()
    {
        changed = true;
        if clock_settings.is_empty() {
            panel.applet_settings.remove("clock");
        }
    }
    if changed {
        panel.status_applets_placed = true;
    }
    changed
}

/// Where an applet can be placed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    Panel,
    Dock,
}

/// An applet that comes with the shell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BuiltIn {
    pub id: &'static str,
    pub icon: &'static str,
    pub places: &'static [Place],
    /// Placed at most once per display.
    pub once: bool,
}

pub const BUILT_INS: &[BuiltIn] = &[
    BuiltIn {
        id: "search",
        icon: "system-search-symbolic",
        places: &[Place::Panel],
        once: false,
    },
    BuiltIn {
        id: "workspaces",
        icon: "view-grid-symbolic",
        places: &[Place::Panel],
        once: false,
    },
    BuiltIn {
        id: "workspace-squares",
        icon: "view-grid-symbolic",
        places: &[Place::Panel],
        once: false,
    },
    BuiltIn {
        id: "workspace-bars",
        icon: "view-grid-symbolic",
        places: &[Place::Panel],
        once: false,
    },
    BuiltIn {
        id: "workspace-dots",
        icon: "view-grid-symbolic",
        places: &[Place::Panel],
        once: false,
    },
    BuiltIn {
        id: "global-menu",
        icon: "open-menu-symbolic",
        places: &[Place::Panel],
        once: false,
    },
    BuiltIn {
        id: "window",
        icon: "focus-windows-symbolic",
        places: &[Place::Panel],
        once: false,
    },
    BuiltIn {
        id: "clock",
        icon: "preferences-system-time-symbolic",
        places: &[Place::Panel],
        once: true,
    },
    BuiltIn {
        id: "privacy",
        icon: "security-high-symbolic",
        places: &[Place::Panel],
        once: false,
    },
    BuiltIn {
        id: "tray",
        icon: "view-more-horizontal-symbolic",
        places: &[Place::Panel],
        once: true,
    },
    BuiltIn {
        id: "keyboard-layout",
        icon: "input-keyboard-symbolic",
        places: &[Place::Panel],
        once: false,
    },
    BuiltIn {
        id: "on-screen-keyboard",
        icon: "input-keyboard-symbolic",
        places: &[Place::Panel],
        once: true,
    },
    BuiltIn {
        id: "network",
        icon: "network-wireless-symbolic",
        places: &[Place::Panel],
        once: true,
    },
    BuiltIn {
        id: "bluetooth",
        icon: "bluetooth-symbolic",
        places: &[Place::Panel],
        once: true,
    },
    BuiltIn {
        id: "volume",
        icon: "audio-volume-high-symbolic",
        places: &[Place::Panel],
        once: true,
    },
    BuiltIn {
        id: "battery",
        icon: "battery-good-symbolic",
        places: &[Place::Panel],
        once: true,
    },
    BuiltIn {
        id: "control-center",
        icon: "control-center-symbolic",
        places: &[Place::Panel],
        once: true,
    },
    BuiltIn {
        id: "show-apps",
        icon: "view-app-grid-symbolic",
        places: &[Place::Dock],
        once: true,
    },
    BuiltIn {
        id: "apps",
        icon: "view-pin-symbolic",
        places: &[Place::Dock],
        once: true,
    },
    BuiltIn {
        id: "separator",
        icon: "view-dual-symbolic",
        places: &[Place::Dock],
        once: false,
    },
    BuiltIn {
        id: "space",
        icon: "format-indent-more-symbolic",
        places: &[Place::Panel, Place::Dock],
        once: false,
    },
    BuiltIn {
        id: "minimized",
        icon: "window-minimize-symbolic",
        places: &[Place::Dock],
        once: true,
    },
    BuiltIn {
        id: "transfers",
        icon: "file-transfer-symbolic",
        places: &[Place::Dock],
        once: true,
    },
    BuiltIn {
        id: "folders",
        icon: "folder-symbolic",
        places: &[Place::Dock],
        once: true,
    },
    BuiltIn {
        id: "drives",
        icon: "drive-harddisk-symbolic",
        places: &[Place::Dock],
        once: true,
    },
    BuiltIn {
        id: "trash",
        icon: "user-trash-symbolic",
        places: &[Place::Dock],
        once: true,
    },
    BuiltIn {
        id: "system-monitor",
        icon: "system-monitor-symbolic",
        places: &[Place::Panel, Place::Dock],
        once: false,
    },
    BuiltIn {
        id: "now-playing",
        icon: "audio-x-generic-symbolic",
        places: &[Place::Panel, Place::Dock],
        once: true,
    },
    BuiltIn {
        id: "record",
        icon: "media-record-symbolic",
        places: &[Place::Panel],
        once: true,
    },
    BuiltIn {
        id: "clipboard",
        icon: "edit-paste-symbolic",
        places: &[Place::Panel],
        once: true,
    },
    BuiltIn {
        id: "keep-awake",
        icon: "preferences-desktop-screensaver-symbolic",
        places: &[Place::Panel],
        once: true,
    },
    BuiltIn {
        id: "do-not-disturb",
        icon: "notifications-disabled-symbolic",
        places: &[Place::Panel],
        once: true,
    },
];

impl BuiltIn {
    pub fn find(id: &str) -> Option<&'static Self> {
        BUILT_INS.iter().find(|built_in| built_in.id == id)
    }

    pub fn name(&self) -> String {
        match self.id {
            "search" => tr!("search"),
            "workspaces" => tr!("workspaces"),
            "workspace-squares" => tr!("workspace-squares"),
            "workspace-bars" => tr!("workspace-bars"),
            "workspace-dots" => tr!("workspace-dots"),
            "global-menu" => tr!("global-menu"),
            "window" => tr!("focused-window"),
            "clock" => tr!("notification-center"),
            "privacy" => tr!("privacy-indicators"),
            "tray" => tr!("tray"),
            "keyboard-layout" => tr!("keyboard-layout"),
            "on-screen-keyboard" => tr!("on-screen-keyboard"),
            "network" => tr!("network"),
            "bluetooth" => tr!("bluetooth"),
            "volume" => tr!("volume"),
            "battery" => tr!("battery"),
            "control-center" => tr!("control-center"),
            "system-monitor" => tr!("system-monitor"),
            "now-playing" => tr!("now-playing"),
            "record" => tr!("record"),
            "clipboard" => tr!("clipboard"),
            "keep-awake" => tr!("keep-awake"),
            "do-not-disturb" => tr!("do-not-disturb"),
            "show-apps" => tr!("show-apps"),
            "apps" => tr!("apps"),
            "separator" => tr!("separator"),
            "space" => tr!("space"),
            "minimized" => tr!("minimized-windows"),
            "transfers" => tr!("transfers"),
            "folders" => tr!("folders"),
            "drives" => tr!("drives"),
            "trash" => tr!("trash"),
            id => id.to_owned(),
        }
    }

    pub fn description(&self) -> String {
        match self.id {
            "search" => tr!("a-magnifier-that-opens-search"),
            "workspaces" => tr!("the-shown-workspaces-apps-dots-for"),
            "workspace-squares" => tr!("rounded-squares-for-each-workspace"),
            "workspace-bars" => tr!("a-bar-for-each-workspace-which"),
            "workspace-dots" => tr!("a-dot-for-each-workspace-which"),
            "global-menu" => tr!("the-focused-apps-menu-bar"),
            "window" => tr!("the-focused-windows-app-and-its"),
            "clock" => tr!("the-time-and-notifications"),
            "privacy" => tr!("shows-while-apps-record-film-or"),
            "tray" => tr!("the-icons-apps-keep-running-in"),
            "keyboard-layout" => tr!("the-layout-in-use-while-there"),
            "on-screen-keyboard" => tr!("brings-the-on-screen-keyboard-up"),
            "network" => tr!("wi-fi-wired-and-mobile"),
            "bluetooth" => tr!("bluetooth-power-and-paired-devices"),
            "volume" => tr!("sound-volume-output-devices-and-apps"),
            "battery" => tr!("battery-charge-and-power-mode"),
            "control-center" => tr!("quick-settings-sound-brightness-and-power"),
            "system-monitor" => tr!("how-busy-the-processor-memory-and"),
            "now-playing" => tr!("the-song-playing-with-its-cover"),
            "record" => tr!("records-the-screen-and-the-time"),
            "clipboard" => tr!("what-was-copied-to-paste-again"),
            "keep-awake" => tr!("keeps-the-screen-from-going-dark"),
            "do-not-disturb" => tr!("mutes-notifications-and-shows-while-they"),
            "show-apps" => tr!("every-app-in-pages-of-icons"),
            "apps" => tr!("the-apps-pinned-then-those-with"),
            "separator" => tr!("a-line-between-what-is-on"),
            "space" => tr!("keeps-applets-off-a-camera-or"),
            "minimized" => tr!("a-picture-of-each-window-minimized"),
            "transfers" => tr!("file-copies-moves-and-archives"),
            "folders" => tr!("downloads-and-the-folders-added-each"),
            "drives" => tr!("the-drives-plugged-in-ejected-from"),
            "trash" => tr!("what-was-thrown-away-to-open"),
            _ => String::new(),
        }
    }
}

#[cfg(test)]
mod tests;
