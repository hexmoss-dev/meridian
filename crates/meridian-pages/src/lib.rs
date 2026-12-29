//! The pages of Settings as searches find them: each page's name, which
//! Settings opens it by, its title and icon, more words it is found by,
//! optional level-2 subpages, and the rows on it, each by its title, optional
//! subpage id, and the key of its view on the page. Search finds pages by
//! them; Settings' own search finds subpages and rows too and opens the target
//! page or subpage scrolled to the matched row.

pub mod availability;

use meridian_locale::{tr, tr_noop};

pub use self::availability::{Availability, Probe, streaming_installed};

/// A page of Settings.
pub struct Page {
    pub name: &'static str,
    pub title: &'static str,
    pub icon: &'static str,
    keywords: &'static str,
    pub subpages: &'static [Subpage],
    pub rows: &'static [Row],
}

/// A level-2 subpage reachable from a Settings landing page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Subpage {
    pub id: &'static str,
    pub title: &'static str,
    keywords: &'static str,
    pub needs: Needs,
}

/// A row or a group of rows on a page or one of its level-2 subpages: its
/// title, optional subpage id, and the key its view is kept by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Row {
    pub title: &'static str,
    pub subpage: Option<&'static str>,
    pub key: &'static str,
}

/// Resolved Settings navigation destination: top-level page, optional level-2
/// subpage, and optional row key to scroll to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Target {
    pub page: &'static str,
    pub subpage: Option<&'static str>,
    pub row: Option<&'static str>,
}

const fn row(title: &'static str, key: &'static str) -> Row {
    Row {
        title,
        subpage: None,
        key,
    }
}

const fn subrow(title: &'static str, subpage: &'static str, key: &'static str) -> Row {
    Row {
        title,
        subpage: Some(subpage),
        key,
    }
}

const fn subpage(id: &'static str, title: &'static str, keywords: &'static str) -> Subpage {
    Subpage {
        id,
        title,
        keywords,
        needs: Needs::Nothing,
    }
}

const fn optional_subpage(
    id: &'static str,
    title: &'static str,
    keywords: &'static str,
    needs: Needs,
) -> Subpage {
    Subpage {
        id,
        title,
        keywords,
        needs,
    }
}

fn keywords_match(keywords: &str, text: &str) -> bool {
    if text.contains(' ') {
        keywords.contains(text)
    } else {
        keywords.split(' ').any(|word| word.starts_with(text))
    }
}

fn title_word_matches(title: &str, text: &str) -> bool {
    let title = tr!(title).to_lowercase();
    title
        .match_indices(text)
        .any(|(at, _)| !title[..at].ends_with(char::is_alphanumeric))
}

impl Page {
    /// Whether `text`, in lower case, finds it: in its title, starting a
    /// word of a subpage's or row's title, or one of its keywords; several
    /// words are found together.
    pub fn matches(&self, text: &str) -> bool {
        self.matches_with(text, Availability::all(), true)
    }

    /// Like [`Page::matches`], skipping subpages and rows whose optional
    /// component requirements are not satisfied by `availability` and
    /// `has_modem`.
    pub fn matches_with(&self, text: &str, availability: Availability, has_modem: bool) -> bool {
        if !availability.lists_page(self, has_modem) {
            return false;
        }
        tr!(self.title).to_lowercase().contains(text)
            || keywords_match(self.keywords, text)
            || self
                .subpages
                .iter()
                .any(|sub| availability.supports(sub.needs, has_modem) && sub.matches(text))
            || self.rows.iter().any(|row| {
                availability.supports(self.row_needs(row), has_modem) && row.matches(text)
            })
    }

    /// The rows `text`, in lower case, finds on it.
    pub fn rows_found<'a>(&'a self, text: &'a str) -> impl Iterator<Item = &'a Row> + 'a {
        self.rows_found_with(text, Availability::all(), true)
    }

    /// The available rows `text`, in lower case, finds on it.
    pub fn rows_found_with<'a>(
        &'a self,
        text: &'a str,
        availability: Availability,
        has_modem: bool,
    ) -> impl Iterator<Item = &'a Row> + 'a {
        self.rows.iter().filter(move |row| {
            availability.supports(self.row_needs(row), has_modem) && row.matches(text)
        })
    }

    /// The available subpages `text`, in lower case, finds on it.
    pub fn subpages_found_with<'a>(
        &'a self,
        text: &'a str,
        availability: Availability,
        has_modem: bool,
    ) -> impl Iterator<Item = &'a Subpage> + 'a {
        self.subpages
            .iter()
            .filter(move |sub| availability.supports(sub.needs, has_modem) && sub.matches(text))
    }

    /// Looks up a level-2 subpage on this page by its id.
    pub fn subpage(&self, id: &str) -> Option<&'static Subpage> {
        self.subpages.iter().find(|sub| sub.id == id)
    }

    /// What this top-level page is listed only with.
    pub fn needs(&self) -> Needs {
        match self.name {
            "mobile-network" => Needs::Modem,
            "bluetooth" => Needs::Bluetooth,
            "wifi" => Needs::Wifi,
            _ => Needs::Nothing,
        }
    }

    /// What subpage `id` on this page is listed only with.
    pub fn subpage_needs(&self, id: &str) -> Needs {
        self.subpage(id)
            .map_or_else(|| self.needs(), |sub| sub.needs)
    }

    /// What `row` on this page is listed only with.
    pub fn row_needs(&self, row: &Row) -> Needs {
        row.subpage
            .map_or_else(|| self.needs(), |id| self.subpage_needs(id))
    }
}

/// What a page or subpage is listed only with: hardware or an optional service.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Needs {
    Nothing,
    Modem,
    Streaming,
    Bluetooth,
    Wifi,
}

impl Subpage {
    /// Whether `text`, in lower case, matches this subpage's title or keywords.
    pub fn matches(&self, text: &str) -> bool {
        title_word_matches(self.title, text) || keywords_match(self.keywords, text)
    }
}

impl Row {
    /// Whether `text`, in lower case, starts a word of its title.
    pub fn matches(&self, text: &str) -> bool {
        title_word_matches(self.title, text)
    }
}

const LEGACY_ALIASES: &[(&str, Target)] = &[
    (
        "streaming",
        Target {
            page: "connectivity",
            subpage: Some("streaming"),
            row: None,
        },
    ),
    (
        "passwords",
        Target {
            page: "privacy",
            subpage: Some("keyrings"),
            row: None,
        },
    ),
];

/// The page named `name`.
pub fn page(name: &str) -> Option<&'static Page> {
    PAGES.iter().find(|page| page.name == name)
}

/// Resolves a CLI page argument, `page/subpage` path, or legacy alias
/// (`streaming`, `passwords`) to its Settings navigation target.
pub fn resolve(name: &str) -> Option<Target> {
    if let Some((_, target)) = LEGACY_ALIASES.iter().find(|&&(alias, _)| alias == name) {
        return Some(*target);
    }
    if let Some((page_name, sub_id)) = name.split_once('/') {
        let found = page(page_name)?;
        let sub = found.subpage(sub_id)?;
        return Some(Target {
            page: found.name,
            subpage: Some(sub.id),
            row: None,
        });
    }
    let found = page(name)?;
    Some(Target {
        page: found.name,
        subpage: None,
        row: None,
    })
}

pub const PAGES: &[Page] = &[
    Page {
        name: "displays",
        title: tr_noop!("displays"),
        icon: "video-display-symbolic",
        keywords: "monitors screens resolution scale refresh rate vrr hdr adaptive seamless brightness arrangement night light warm",
        subpages: &[],
        rows: &[
            row(tr_noop!("arrangement"), "arrangement"),
            row(tr_noop!("variable-refresh-rate"), "variable-refresh-rate"),
            row(tr_noop!("adaptive-refresh-rate"), "adaptive-refresh-rate"),
            row(tr_noop!("hdr"), "hdr"),
            row(tr_noop!("overlay-planes"), "overlay-planes"),
            row(tr_noop!("brightness"), "brightness"),
            row(
                tr_noop!("displays-plugged-in-by-cable"),
                "external-brightness",
            ),
            row(tr_noop!("same-brightness-everywhere"), "same-brightness"),
            row(tr_noop!("night-light"), "night-light"),
        ],
    },
    Page {
        name: "wifi",
        title: tr_noop!("wi-fi"),
        icon: "network-wireless-symbolic",
        keywords: "wifi wi-fi wireless internet connection password hidden network",
        subpages: &[],
        rows: &[row(tr_noop!("known-networks"), "known")],
    },
    Page {
        name: "mobile-network",
        title: tr_noop!("mobile-network"),
        icon: "network-cellular-signal-excellent-symbolic",
        keywords: "cellular mobile data sim pin roaming operator carrier access point apn",
        subpages: &[],
        rows: &[],
    },
    Page {
        name: "network",
        title: tr_noop!("network"),
        icon: "network-wired-symbolic",
        keywords: "ethernet wired internet connection vpn wireguard openvpn tailscale mobile modem tethering",
        subpages: &[],
        rows: &[
            row(tr_noop!("airplane-mode"), "airplane-mode"),
            row(tr_noop!("vpn"), "vpn"),
        ],
    },
    Page {
        name: "bluetooth",
        title: tr_noop!("bluetooth"),
        icon: "bluetooth-symbolic",
        keywords: "bluetooth devices pair headphones speaker keyboard mouse",
        subpages: &[],
        rows: &[row(tr_noop!("nearby-devices"), "nearby")],
    },
    Page {
        name: "sound",
        title: tr_noop!("sound"),
        icon: "audio-speakers-symbolic",
        keywords: "volume audio speakers headphones microphone output input apps alerts bell louder balance profile level test recording",
        subpages: &[],
        rows: &[
            row(tr_noop!("louder-than-100"), "louder"),
            row(tr_noop!("alerts"), "alerts"),
            row(tr_noop!("alert-sounds"), "event-sounds"),
            row(tr_noop!("sound-theme"), "theme-name"),
            row(tr_noop!("app-bells"), "audible-bell"),
            row(tr_noop!("vibration"), "vibration"),
            row(tr_noop!("strength"), "vibration-strength"),
            row(tr_noop!("long-press"), "vibrate-long-press"),
            row(tr_noop!("gestures"), "vibrate-edges"),
            row(tr_noop!("switches-and-sliders"), "vibrate-controls"),
            row(tr_noop!("volume-keys"), "keys"),
            row(tr_noop!("volume-step"), "volume-step"),
        ],
    },
    Page {
        name: "power",
        title: tr_noop!("power"),
        icon: "power-profile-balanced-symbolic",
        keywords: "energy mode performance balanced saver battery percentage screen blank idle suspend",
        subpages: &[
            subpage(
                "screen-sleep",
                tr_noop!("screen-and-sleep"),
                "blank idle suspend sleep timeout screen",
            ),
            subpage(
                "buttons-lid",
                tr_noop!("power-buttons-and-lid"),
                "power button lid close cover wake double tap",
            ),
        ],
        rows: &[
            row(tr_noop!("power-mode"), "mode"),
            row(tr_noop!("battery"), "battery"),
            row(
                tr_noop!("show-battery-percentage"),
                "show-battery-percentage",
            ),
            row(tr_noop!("low-battery"), "low"),
            row(tr_noop!("power-saver-when-low"), "low-battery-power-saver"),
            subrow(tr_noop!("blank-screen-delay"), "screen-sleep", "idle-delay"),
            subrow(tr_noop!("automatic-suspend"), "screen-sleep", "suspend"),
            subrow(tr_noop!("power-button"), "buttons-lid", "power-button"),
            subrow(
                tr_noop!("double-tap-to-wake"),
                "buttons-lid",
                "double-tap-to-wake",
            ),
        ],
    },
    Page {
        name: "keyboard",
        title: tr_noop!("keyboard"),
        icon: "input-keyboard-symbolic",
        keywords: "layouts input sources language repeat compose",
        subpages: &[],
        rows: &[
            row(tr_noop!("input-sources"), "sources"),
            row(tr_noop!("typing"), "typing"),
            row(tr_noop!("on-screen-keyboard"), "on-screen"),
            row(tr_noop!("key-press-sound"), "key-sound"),
            row(tr_noop!("number-row"), "number-row"),
            row(tr_noop!("glide-typing"), "glide"),
            row(tr_noop!("word-suggestions"), "completions"),
            row(tr_noop!("autocorrect"), "autocorrect"),
            row(tr_noop!("your-words"), "words"),
        ],
    },
    Page {
        name: "shortcuts",
        title: tr_noop!("keyboard-shortcuts"),
        icon: "preferences-desktop-keyboard-shortcuts-symbolic",
        keywords: "keys bindings hotkeys",
        subpages: &[],
        rows: &[row(tr_noop!("custom-shortcuts"), "custom")],
    },
    Page {
        name: "mouse",
        title: tr_noop!("mouse-touchpad"),
        icon: "input-mouse-symbolic",
        keywords: "pointer speed scrolling tap click",
        subpages: &[],
        rows: &[
            row(tr_noop!("hide-while-typing"), "pointer-hides-while-typing"),
            row(tr_noop!("hide-when-still"), "pointer-hides-when-still"),
            row(tr_noop!("primary-button"), "left-handed"),
            row(tr_noop!("pointer-speed"), "speed"),
            row(tr_noop!("natural-scrolling"), "natural-scroll"),
            row(tr_noop!("touchpad"), "touchpad"),
            row(tr_noop!("disable-while-typing"), "disable-while-typing"),
            row(tr_noop!("tap-to-click"), "tap-to-click"),
            row(tr_noop!("secondary-click"), "click-method"),
        ],
    },
    Page {
        name: "appearance",
        title: tr_noop!("appearance"),
        icon: "preferences-desktop-appearance-symbolic",
        keywords: "dark light style accent colour color wallpaper background glass translucent titlebar buttons animations overview corners rounded radius shadows flat density compact comfortable submenus",
        subpages: &[
            subpage(
                "glass",
                tr_noop!("glass"),
                "glass translucent clarity blur frosted shell dark",
            ),
            subpage(
                "corners",
                tr_noop!("corners"),
                "corners rounded radius circular",
            ),
            subpage(
                "window-controls",
                tr_noop!("window-controls"),
                "titlebar buttons placement colored close minimize maximize",
            ),
            subpage(
                "window-borders",
                tr_noop!("window-borders"),
                "borders outline gradient width focused",
            ),
            subpage(
                "animations",
                tr_noop!("animations"),
                "animations motion speed style overview minimize scale magic lamp",
            ),
        ],
        rows: &[
            row(tr_noop!("style"), "style"),
            row(tr_noop!("density"), "density"),
            row(tr_noop!("submenus"), "submenus"),
            row(tr_noop!("tint-surfaces"), "surface-tint"),
            row(tr_noop!("surface-tint-strength"), "surface-tint-strength"),
            row(tr_noop!("surface-shadows"), "surface-shadows"),
            row(tr_noop!("background"), "background"),
            row(tr_noop!("picture-position"), "picture-options"),
            subrow(tr_noop!("corner-size"), "corners", "corner-size"),
            subrow(tr_noop!("simple-corners"), "corners", "simple-corners"),
            subrow(tr_noop!("glass"), "glass", "glass"),
            subrow(tr_noop!("app-glass"), "glass", "glass-apps"),
            subrow(tr_noop!("app-clarity"), "glass", "glass-apps-clarity"),
            subrow(
                tr_noop!("app-glass-active-window-only"),
                "glass",
                "glass-apps-active-only",
            ),
            subrow(tr_noop!("clarity"), "glass", "glass-clarity"),
            subrow(tr_noop!("tint-with-accent"), "glass", "glass-tint"),
            subrow(tr_noop!("tint-strength"), "glass", "glass-tint-strength"),
            subrow(tr_noop!("always-dark"), "glass", "shell-dark"),
            subrow(
                tr_noop!("titlebar-buttons"),
                "window-controls",
                "button-set",
            ),
            subrow(
                tr_noop!("button-placement"),
                "window-controls",
                "button-side",
            ),
            subrow(
                tr_noop!("colored-window-buttons"),
                "window-controls",
                "colored-window-buttons",
            ),
            subrow(
                tr_noop!("window-borders"),
                "window-borders",
                "window-borders",
            ),
            subrow(tr_noop!("animations"), "animations", "motion"),
            subrow(tr_noop!("minimize-effect"), "animations", "minimize-effect"),
            subrow(tr_noop!("motion-style"), "animations", "motion-style"),
        ],
    },
    Page {
        name: "themes",
        title: tr_noop!("themes"),
        icon: "applications-graphics-symbolic",
        keywords: "icons cursor pointer size gtk",
        subpages: &[],
        rows: &[
            row(tr_noop!("cursor"), "cursor"),
            row(tr_noop!("cursor-size"), "cursor-size"),
        ],
    },
    Page {
        name: "fonts",
        title: tr_noop!("fonts"),
        icon: "preferences-desktop-font-symbolic",
        keywords: "text typeface monospace titlebar hinting antialiasing scaling size",
        subpages: &[],
        rows: &[
            row(tr_noop!("hinting"), "font-hinting"),
            row(tr_noop!("antialiasing"), "font-antialiasing"),
            row(tr_noop!("scaling-factor"), "text-scaling-factor"),
        ],
    },
    Page {
        name: "panel",
        title: tr_noop!("panel"),
        icon: "go-top-symbolic",
        keywords: "top bar clock date tray",
        subpages: &[
            subpage(
                "clock",
                tr_noop!("clock"),
                "clock date weekday seconds time",
            ),
            subpage(
                "applets",
                tr_noop!("applets"),
                "applets tray widgets indicators sources",
            ),
        ],
        rows: &[
            subrow(tr_noop!("clock"), "clock", "clock"),
            subrow(tr_noop!("show-the-date"), "clock", "clock-show-date"),
            subrow(tr_noop!("show-the-weekday"), "clock", "clock-show-weekday"),
            subrow(tr_noop!("show-seconds"), "clock", "clock-show-seconds"),
            subrow(tr_noop!("applets"), "applets", "applets"),
        ],
    },
    Page {
        name: "control-center",
        title: tr_noop!("control-center"),
        icon: "view-grid-symbolic",
        keywords: "tiles toggles sliders buttons",
        subpages: &[],
        rows: &[
            row(tr_noop!("layout"), "look"),
            row(tr_noop!("tiles-of-your-own"), "tiles"),
        ],
    },
    Page {
        name: "dock",
        title: tr_noop!("dock"),
        icon: "user-bookmarks-symbolic",
        keywords: "icons auto-hide magnification show apps grid downloads trash folders force quit",
        subpages: &[
            subpage(
                "layout",
                tr_noop!("layout"),
                "position landscape portrait edge whole",
            ),
            subpage(
                "applets",
                tr_noop!("applets"),
                "applets show apps grid trash drives force quit",
            ),
            subpage("folders", tr_noop!("folders"), "folders downloads"),
        ],
        rows: &[
            row(tr_noop!("icon-size"), "icon-size"),
            row(tr_noop!("auto-hide"), "visibility"),
            row(tr_noop!("magnification"), "magnification"),
            row(tr_noop!("live-previews"), "live-previews"),
            subrow(
                tr_noop!("position-in-landscape"),
                "layout",
                "edge-landscape",
            ),
            subrow(tr_noop!("position-in-portrait"), "layout", "edge-portrait"),
            subrow(tr_noop!("along-the-whole-edge"), "layout", "whole-edge"),
            subrow(tr_noop!("applets"), "applets", "applets"),
            subrow(tr_noop!("folders"), "folders", "folders"),
        ],
    },
    Page {
        name: "notifications",
        title: tr_noop!("notifications"),
        icon: "preferences-system-notifications-symbolic",
        keywords: "do not disturb banners alerts sounds apps lock screen",
        subpages: &[],
        rows: &[row(tr_noop!("on-the-lock-screen"), "show-in-lock-screen")],
    },
    Page {
        name: "behaviour",
        title: tr_noop!("behaviour"),
        icon: "preferences-system-symbolic",
        keywords: "behaviour windows screenshots performance overlay frame rate desktop icons num lock",
        subpages: &[],
        rows: &[
            row(tr_noop!("cascade-new-windows"), "cascade-windows"),
            row(tr_noop!("screenshots"), "screenshots"),
            row(tr_noop!("screen-recordings"), "recordings"),
            row(tr_noop!("performance"), "performance"),
            row(tr_noop!("performance-overlay"), "performance-overlay"),
            row(tr_noop!("icons-on-the-desktop"), "desktop-icons"),
            row(tr_noop!("num-lock-on-at-start"), "num-lock-at-start"),
        ],
    },
    Page {
        name: "multitasking",
        title: tr_noop!("multitasking"),
        icon: "preferences-desktop-multitasking-symbolic",
        keywords: "workspaces switcher alt tab overview hot corner tiling snap layouts touch gestures home bottom edge",
        subpages: &[],
        rows: &[
            row(tr_noop!("dynamic-workspaces"), "dynamic"),
            row(tr_noop!("number-of-workspaces"), "count"),
            row(tr_noop!("overview"), "overview"),
            row(tr_noop!("hot-corner"), "hot-corner"),
            row(tr_noop!("hide-panel"), "overview-hides-top-bar"),
            row(tr_noop!("hide-dock"), "overview-hides-dock"),
            row(tr_noop!("touch-gestures"), "touch-gestures"),
            row(
                tr_noop!("one-finger-from-the-bottom"),
                "bottom-edge-gestures",
            ),
            row(tr_noop!("window-tiling"), "tiling"),
            row(tr_noop!("tile-at-screen-edges"), "edge-tiling"),
            row(tr_noop!("window-gaps"), "window-gaps"),
            row(tr_noop!("snap-layouts"), "snap-layouts"),
        ],
    },
    Page {
        name: "window-rules",
        title: tr_noop!("window-rules"),
        icon: "focus-windows-symbolic",
        keywords: "apps windows workspace size position opacity always on top refresh rate cap",
        subpages: &[],
        rows: &[],
    },
    Page {
        name: "search",
        title: tr_noop!("search"),
        icon: "system-search-symbolic",
        keywords: "find sums calculator windows settings pages sort most used frequent apps order",
        subpages: &[],
        rows: &[
            row(tr_noop!("sums"), "sums"),
            row(tr_noop!("open-windows"), "open-windows"),
            row(tr_noop!("sort-apps-by-most-used"), "sort-by-most-used"),
        ],
    },
    Page {
        name: "default-apps",
        title: tr_noop!("default-apps"),
        icon: "application-x-addon-symbolic",
        keywords: "browser web mail calendar music video photos files editor terminal open with",
        subpages: &[],
        rows: &[],
    },
    Page {
        name: "autostart",
        title: tr_noop!("autostart"),
        icon: "system-run-symbolic",
        keywords: "startup login start apps programs",
        subpages: &[],
        rows: &[
            row(tr_noop!("added-by-you"), "added"),
            row(tr_noop!("from-installed-apps"), "system"),
        ],
    },
    Page {
        name: "connectivity",
        title: tr_noop!("connectivity"),
        icon: "network-transmit-symbolic",
        keywords: "devices pair nearby file sharing folder transfer clipboard sync shelf tailscale lan",
        subpages: &[
            subpage(
                "file-sharing",
                tr_noop!("connectivity-file-sharing"),
                "file folder sharing transfer downloads destination",
            ),
            subpage(
                "clipboard",
                tr_noop!("clipboard"),
                "clipboard sync copy paste text image",
            ),
            subpage(
                "shelf",
                tr_noop!("connectivity-shelf"),
                "shelf drag drop hover indicator",
            ),
            optional_subpage(
                "streaming",
                tr_noop!("streaming"),
                "remote pc connect pair stream",
                Needs::Streaming,
            ),
        ],
        rows: &[
            row(tr_noop!("enable-connectivity"), "connectivity-enabled"),
            row(tr_noop!("connectivity-paired-devices"), "paired-devices"),
            subrow(
                tr_noop!("connectivity-destination-folder"),
                "file-sharing",
                "file-sharing-destination",
            ),
            subrow(
                tr_noop!("connectivity-clipboard-sync"),
                "clipboard",
                "clipboard-sync",
            ),
            subrow(
                tr_noop!("connectivity-clipboard-text-only"),
                "clipboard",
                "clipboard-text-only",
            ),
            subrow(
                tr_noop!("connectivity-shelf-auto-show"),
                "shelf",
                "shelf-on-receive",
            ),
            subrow(
                tr_noop!("connectivity-shelf-top-hover"),
                "shelf",
                "shelf-on-hover",
            ),
            subrow(
                tr_noop!("connectivity-shelf-dwell"),
                "shelf",
                "shelf-dwell-ms",
            ),
            subrow(tr_noop!("connect-to-this-pc"), "streaming", "allowing"),
            subrow(
                tr_noop!("ask-here-each-time"),
                "streaming",
                "confirm-connections",
            ),
            subrow(tr_noop!("connect-to-another-pc"), "streaming", "from-a-pc"),
        ],
    },
    Page {
        name: "date-time",
        title: tr_noop!("date-time"),
        icon: "preferences-system-time-symbolic",
        keywords: "clock time zone timezone network ntp day",
        subpages: &[],
        rows: &[
            row(tr_noop!("set-automatically"), "automatic"),
            row(tr_noop!("date-time"), "now"),
            row(tr_noop!("time-zone"), "zone"),
            row(tr_noop!("time-format"), "clock-format"),
        ],
    },
    Page {
        name: "screen-time",
        title: tr_noop!("screen-time"),
        icon: "screen-time-symbolic",
        keywords: "usage apps hours week",
        subpages: &[],
        rows: &[row(tr_noop!("last-seven-days"), "week")],
    },
    Page {
        name: "privacy",
        title: tr_noop!("privacy-security"),
        icon: "preferences-system-privacy-symbolic",
        keywords: "screen lock password keyring secrets ssh keys sharing remote control forget",
        subpages: &[
            subpage(
                "screen-lock",
                tr_noop!("screen-lock"),
                "screen lock delay automatic switch",
            ),
            subpage(
                "remembered-sharing",
                tr_noop!("remembered-sharing"),
                "remembered sharing permissions remote control forget",
            ),
            subpage(
                "keyrings",
                tr_noop!("keyrings-and-passwords"),
                "keyrings passwords secrets login",
            ),
            subpage("ssh-keys", tr_noop!("ssh-keys"), "ssh keys agent"),
        ],
        rows: &[
            row(tr_noop!("clipboard-history"), "clipboard-history"),
            subrow(tr_noop!("screen-lock"), "screen-lock", "lock"),
            subrow(
                tr_noop!("automatic-screen-lock"),
                "screen-lock",
                "lock-enabled",
            ),
            subrow(tr_noop!("lock-delay"), "screen-lock", "lock-delay"),
            subrow(
                tr_noop!("lock-when-switching-away"),
                "screen-lock",
                "lock-on-switch-away",
            ),
            subrow(
                tr_noop!("remembered-sharing"),
                "remembered-sharing",
                "remembered",
            ),
            subrow(tr_noop!("keyrings"), "keyrings", "keyrings"),
            subrow(tr_noop!("saved-passwords"), "keyrings", "saved"),
            subrow(tr_noop!("ssh-keys"), "ssh-keys", "keys"),
        ],
    },
    Page {
        name: "users",
        title: tr_noop!("users"),
        icon: "system-users-symbolic",
        keywords: "accounts login password pin",
        subpages: &[],
        rows: &[
            row(tr_noop!("your-account"), "account"),
            row(tr_noop!("pin"), "pin"),
            row(tr_noop!("other-accounts"), "others"),
        ],
    },
    Page {
        name: "about",
        title: tr_noop!("about"),
        icon: "help-about-symbolic",
        keywords: "system version device computer hostname kernel model hardware processor cpu memory ram graphics gpu storage disk",
        subpages: &[],
        rows: &[
            row(tr_noop!("device-name"), "name"),
            row(tr_noop!("software"), "software"),
            row(tr_noop!("hardware"), "hardware"),
        ],
    },
];

#[cfg(test)]
mod tests;
