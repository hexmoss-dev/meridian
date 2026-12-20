//! Sculpted Satin icons for core desktop utility hubs.

use std::fmt::Write as _;

use crate::{
    draw::{
        circ, f2, fill, fill_class, folded, ground_shadow, inner_top_rim, line, num,
        optical_play_triangle, rect, rr, stop_color, subtle_contour_stroke,
    },
    marks::{capsule, on_circle, rounded_poly},
    tones::{
        Tones, class,
        graphite::{BASE, DEEP, HI, INK, LIGHT, MID_DARK, PAGE},
    },
};

use super::{AliasGroup, AppIcon, dark_metal, dgrad, satin_shape, silver_metal, vgrad, vgrad3};

const GLASS_BEZEL: &str = "#1d2228";
const LENS_DEEP: &str = "#191d22";
const LENS_PUPIL: &str = "#12161b";

struct Palette {
    teal: Tones,
    blue: Tones,
    violet: Tones,
    pink: Tones,
    orange: Tones,
    amber: Tones,
    green: Tones,
    slate: Tones,
}

impl Palette {
    fn new() -> Self {
        Self {
            teal: Tones::app("teal"),
            blue: Tones::app("blue"),
            violet: Tones::app("violet"),
            pink: Tones::app("pink"),
            orange: Tones::app("orange"),
            amber: Tones::app("amber"),
            green: Tones::app("green"),
            slate: Tones::app("slate"),
        }
    }
}

/// Alias symlinks for core desktop utility hubs.
pub const LINKS: &[AliasGroup] = &[
    (
        "utilities-terminal",
        &[
            "org.gnome.Terminal",
            "gnome-terminal",
            "org.kde.konsole",
            "konsole",
            "org.kde.qmlkonsole",
            "org.xfce.terminal",
            "org.xfce.terminalemulator",
            "xfce-terminal",
            "lxterminal",
            "terminology",
            "tilda",
            "roxterm",
            "terminal",
            "Terminal",
            "bash",
            "xconsole",
            "deepin-terminal",
            "utilities-x-terminal",
            "xterm",
            "urxvt",
            "utilities-terminal_su",
        ],
    ),
    (
        "system-monitor",
        &[
            "utilities-system-monitor",
            "org.gnome.SystemMonitor",
            "gnome-system-monitor",
            "ksysguard",
            "org.xfce.taskmanager",
            "org.kde.resourcesMonitor",
        ],
    ),
    (
        "accessories-calculator",
        &[
            "gnome-calculator",
            "org.gnome.Calculator",
            "org.kde.kcalc",
            "kcalc",
            "org.kde.kalk",
            "calc",
            "xcalc",
        ],
    ),
    (
        "system-file-manager",
        &[
            "org.gnome.Nautilus",
            "nautilus",
            "org.kde.dolphin",
            "dolphin",
            "org.xfce.thunar",
            "thunar",
            "Thunar",
            "org.xfce.filemanager",
            "nemo",
            "pcmanfm-qt",
        ],
    ),
    (
        "software-store",
        &[
            "org.gnome.Software",
            "gnome-software",
            "plasmadiscover",
            "muondiscover",
            "mintinstall",
            "software",
            "software-center",
            "software-manager",
            "system-software-install",
            "system-software-update",
        ],
    ),
    (
        "accessories-text-editor",
        &[
            "org.gnome.TextEditor",
            "gedit",
            "org.gnome.gedit",
            "org.kde.kwrite",
            "kwrite",
            "mousepad",
            "org.xfce.mousepad",
            "featherpad",
            "text-editor",
            "leafpad",
            "xed",
            "notepad",
        ],
    ),
    (
        "office-calendar",
        &[
            "org.gnome.Calendar",
            "gnome-calendar",
            "org.kde.merkuro.calendar",
            "calendar",
            "evolution-calendar",
            "xfcalendar",
            "orage",
            "date",
        ],
    ),
    (
        "preferences-system-time",
        &[
            "org.gnome.clocks",
            "gnome-clocks",
            "org.kde.kclock",
            "accessories-clock",
            "time",
            "xclock",
            "xfce4-clock",
        ],
    ),
    (
        "weather",
        &[
            "org.gnome.Weather",
            "gnome-weather",
            "org.kde.kweather",
            "xfce4-weather",
            "meteo-qt",
        ],
    ),
    (
        "maps",
        &["org.gnome.Maps", "gnome-maps", "marble", "org.kde.marble"],
    ),
    (
        "gnome-contacts",
        &[
            "org.gnome.Contacts",
            "kaddressbook",
            "addressbook",
            "office-addressbook",
            "office-address-book",
            "org.kde.merkuro.contact",
        ],
    ),
    (
        "accessories-camera",
        &[
            "org.gnome.Snapshot",
            "cheese",
            "org.gnome.Cheese",
            "kamoso",
            "org.kde.kamoso",
            "camorama",
            "kamerka",
        ],
    ),
    (
        "skanlite",
        &[
            "org.gnome.SimpleScan",
            "org.kde.skanlite",
            "skanpage",
            "org.kde.skanpage",
        ],
    ),
    (
        "ark",
        &[
            "org.kde.ark",
            "org.gnome.FileRoller",
            "org.gnome.ArchiveManager",
            "file-roller",
            "archive-manager",
            "engrampa",
            "lxqt-archiver",
            "xarchiver",
            "utilities-file-archiver",
        ],
    ),
    (
        "accessories-character-map",
        &[
            "gnome-characters",
            "org.gnome.Characters",
            "gnome-character-map",
            "kcharselect",
        ],
    ),
    (
        "preferences-desktop-font",
        &[
            "org.gnome.FontViewer",
            "org.gnome.font-viewer",
            "org.gnome.FontManager",
            "kfontview",
            "fonts",
            "applications-fonts",
            "gnome-settings-font",
        ],
    ),
    (
        "utilities-log-viewer",
        &[
            "gnome-logs",
            "org.gnome.Logs",
            "qjournalctl",
            "gnome-system-log",
            "logview",
            "logviewer",
        ],
    ),
    (
        "utilities-tweak-tool",
        &[
            "preferences-system",
            "org.gnome.Settings",
            "gnome-control-center",
            "gnome-settings",
            "systemsettings",
            "kcontrol",
            "org.xfce.settings.manager",
        ],
    ),
    (
        "preferences-plugin",
        &[
            "org.gnome.Extensions",
            "org.gnome.Shell.Extensions",
            "gnome-shell-extension-prefs",
        ],
    ),
    (
        "accessories-dictionary",
        &[
            "org.gnome.Dictionary",
            "gnome-dictionary",
            "org.xfce.Dictionary",
            "dictionary",
        ],
    ),
    ("gnome-color-chooser", &["kcolorchooser"]),
    (
        "system-help",
        &["org.gnome.Yelp", "gnome-help", "khelpcenter", "gtk-help"],
    ),
    (
        "applets-screenshooter",
        &[
            "spectacle",
            "org.gnome.Screenshot",
            "gnome-screenshot",
            "org.xfce.screenshooter",
            "accessories-screenshot",
        ],
    ),
    (
        "document-viewer",
        &[
            "evince",
            "org.gnome.Evince",
            "org.gnome.Papers",
            "okular",
            "org.kde.okular",
            "atril",
            "xreader",
        ],
    ),
    (
        "multimedia-photo-viewer",
        &[
            "org.gnome.Loupe",
            "eog",
            "org.gnome.eog",
            "gwenview",
            "org.kde.gwenview",
            "image-viewer",
            "eom",
            "viewnior",
            "gpicview",
            "lximage-qt",
            "xviewer",
            "ristretto",
            "org.xfce.ristretto",
        ],
    ),
    (
        "disk-usage-analyzer",
        &[
            "org.gnome.baobab",
            "baobab",
            "filelight",
            "org.kde.filelight",
        ],
    ),
    ("org.gnome.DiskUtility", &["gnome-disks", "palimpsest"]),
    (
        "usb-creator",
        &[
            "mediawriter",
            "org.fedoraproject.MediaWriter",
            "org.kde.isoimagewriter",
            "org.gnome.MultiWriter",
            "mintstick",
        ],
    ),
    (
        "cups",
        &["system-config-printer", "preferences-devices-printer"],
    ),
    (
        "preferences-system-bluetooth",
        &["blueman", "preferences-bluetooth"],
    ),
    (
        "preferences-system-network",
        &["preferences-system-network-proxy", "knemo"],
    ),
];

/// Returns the 32 core desktop utility hub icons.
pub fn icons() -> Vec<AppIcon> {
    let p = Palette::new();
    vec![
        ("utilities-terminal", utilities_terminal(&p)),
        ("system-monitor", system_monitor(&p)),
        ("accessories-calculator", accessories_calculator(&p)),
        ("system-file-manager", system_file_manager(&p)),
        ("software-store", software_store(&p)),
        ("accessories-text-editor", accessories_text_editor(&p)),
        ("office-calendar", office_calendar(&p)),
        ("preferences-system-time", preferences_system_time(&p)),
        ("weather", weather(&p)),
        ("maps", maps(&p)),
        ("gnome-contacts", gnome_contacts(&p)),
        ("accessories-camera", accessories_camera(&p)),
        ("skanlite", skanlite(&p)),
        ("ark", ark(&p)),
        ("accessories-character-map", accessories_character_map(&p)),
        ("preferences-desktop-font", preferences_desktop_font(&p)),
        ("utilities-log-viewer", utilities_log_viewer(&p)),
        ("utilities-tweak-tool", utilities_tweak_tool(&p)),
        ("preferences-plugin", preferences_plugin(&p)),
        ("accessories-dictionary", accessories_dictionary(&p)),
        ("gnome-color-chooser", gnome_color_chooser(&p)),
        ("org.gnome.SoundRecorder", sound_recorder(&p)),
        ("system-help", system_help(&p)),
        ("applets-screenshooter", applets_screenshooter(&p)),
        ("document-viewer", document_viewer(&p)),
        ("multimedia-photo-viewer", multimedia_photo_viewer(&p)),
        ("disk-usage-analyzer", disk_usage_analyzer(&p)),
        ("org.gnome.DiskUtility", disk_utility(&p)),
        ("usb-creator", usb_creator(&p)),
        ("cups", cups(&p)),
        (
            "preferences-system-bluetooth",
            preferences_system_bluetooth(&p),
        ),
        ("preferences-system-network", preferences_system_network(&p)),
    ]
}

fn pill_lines(lines: &[(f64, f64, f64, f64)], colour: &str) -> String {
    let mut out = String::new();
    for &(x, y, w, h) in lines {
        out.push_str(&fill(&rr(x, y, w, h, h / 2.0), colour));
    }
    out
}

fn optical_lens(
    id: &str,
    cx: f64,
    cy: f64,
    outer_r: f64,
    glass_r: f64,
    pupil_r: f64,
    blue: &Tones,
) -> String {
    let bezel_id = format!("{id}b");
    let glass_id = format!("{id}g");
    let (center_x, center_y) = (f2(cx), f2(cy));
    let glint_x = f2(cx - glass_r * 0.36);
    let glint_y = f2(cy - glass_r * 0.36);
    let glint_r = f2(glass_r * 0.22);
    let ring = silver_metal(&bezel_id) + &dgrad(&glass_id, &blue.light, &blue.deep);
    format!(
        r##"{ring}<circle cx="{center_x}" cy="{center_y}" r="{or}" fill="url(#{bezel_id})" stroke="{INK}" stroke-opacity="0.28" stroke-width="0.75"/><circle cx="{center_x}" cy="{center_y}" r="{br}" fill="{LENS_DEEP}"/><circle cx="{center_x}" cy="{center_y}" r="{gr}" fill="url(#{glass_id})"/><circle cx="{center_x}" cy="{center_y}" r="{pr}" fill="{LENS_PUPIL}"/><circle cx="{glint_x}" cy="{glint_y}" r="{glint_r}" fill="#ffffff" opacity="0.75"/>"##,
        or = f2(outer_r),
        br = f2(outer_r - 1.8),
        gr = f2(glass_r),
        pr = f2(pupil_r),
    )
}

fn annular_wedge(cx: f64, cy: f64, r_inner: f64, r_outer: f64, start: f64, end: f64) -> String {
    let o0 = on_circle(cx, cy, r_outer, start);
    let o1 = on_circle(cx, cy, r_outer, end);
    let i1 = on_circle(cx, cy, r_inner, end);
    let i0 = on_circle(cx, cy, r_inner, start);
    let large = u8::from(end - start > 180.0);
    format!(
        "M{} {}A{} {} 0 {large} 1 {} {}L{} {}A{} {} 0 {large} 0 {} {}Z",
        f2(o0.0),
        f2(o0.1),
        f2(r_outer),
        f2(r_outer),
        f2(o1.0),
        f2(o1.1),
        f2(i1.0),
        f2(i1.1),
        f2(r_inner),
        f2(r_inner),
        f2(i0.0),
        f2(i0.1),
    )
}

fn utilities_terminal(p: &Palette) -> String {
    let tile = rr(6.0, 6.0, 52.0, 52.0, 13.0);
    let cursor = rr(32.25, 37.4, 12.5, 3.6, 1.8);
    let shadow = ground_shadow("trm", 32.0, 58.6, 21.0, 2.0, 0.24);
    let bg = vgrad("trmb", MID_DARK, INK);
    let rim = inner_top_rim("trm", &tile, HI, 0.34, 1.6, None);
    let contour = subtle_contour_stroke("trm", &tile, "#000000", 0.10, 0.32, 0.75, None);
    let prompt = line("M19.25 24L28.25 32L19.25 40", HI, 3.6, "round");
    let caret_bar = fill_class(&cursor, &p.teal.light, class::LIGHT);
    format!(r#"{bg}{shadow}<path d="{tile}" fill="url(#trmb)"/>{rim}{contour}{prompt}{caret_bar}"#)
}

fn system_monitor(p: &Palette) -> String {
    let tile = rr(6.0, 6.0, 52.0, 52.0, 13.0);
    let inner = rr(10.0, 10.0, 44.0, 44.0, 9.5);
    let shadow = ground_shadow("sm", 32.0, 58.6, 21.0, 2.0, 0.24);
    let frame_grad = dark_metal("smf");
    let light_stop = stop_color(&p.teal.light, Some(class::LIGHT));
    let base_stop = stop_color(&p.teal.base, Some(class::BASE));
    let area_defs = format!(
        r#"<defs><linearGradient id="sma" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" {light_stop} stop-opacity="0.34"/><stop offset="100%" {base_stop} stop-opacity="0"/></linearGradient><clipPath id="smc"><path d="{inner}"/></clipPath></defs>"#
    );
    let rim = inner_top_rim("sm", &tile, HI, 0.36, 1.6, None);
    let contour = subtle_contour_stroke("sm", &tile, "#000000", 0.10, 0.30, 0.75, None);
    let stroke_cls = format!("{}-stroke", class::LIGHT);
    format!(
        r#"{frame_grad}{area_defs}{shadow}<path d="{tile}" fill="url(#smf)"/>{rim}{contour}<g clip-path="url(#smc)"><path d="{inner}" fill="{GLASS_BEZEL}"/><path d="M10 24.5H54M10 39.5H54M24.5 10V54M39.5 10V54" stroke="{PAGE}" stroke-opacity="0.08" stroke-width="0.8"/><path d="M10 39L20 39L25.5 23L33 43L39.5 30L45 35H54V54H10Z" fill="url(#sma)"/><path class="{stroke_cls}" d="M10 39H20L25.5 23L33 43L39.5 30L45 35H54" fill="none" stroke="{teal_light}" stroke-width="2.6" stroke-linecap="round" stroke-linejoin="round"/></g>"#,
        teal_light = p.teal.light,
    )
}

fn accessories_calculator(p: &Palette) -> String {
    let box_d = rr(12.0, 6.0, 40.0, 52.0, 8.5);
    let screen = rr(16.5, 11.2, 31.0, 13.2, 3.4);
    let readout = rr(35.0, 16.5, 8.5, 2.6, 1.3);
    let shadow = ground_shadow("ca", 32.0, 58.6, 17.5, 1.8, 0.22);
    let body = dark_metal("cab");
    let rim = inner_top_rim("ca", &box_d, HI, 0.36, 1.5, None);
    let contour = subtle_contour_stroke("ca", &box_d, "#000000", 0.10, 0.30, 0.75, None);
    let keys: [(f64, f64, &str); 8] = [
        (21.0, 31.6, PAGE),
        (32.0, 31.6, PAGE),
        (43.0, 31.6, BASE),
        (21.0, 40.6, PAGE),
        (32.0, 40.6, PAGE),
        (43.0, 40.6, BASE),
        (21.0, 49.6, PAGE),
        (32.0, 49.6, PAGE),
    ];
    let mut buttons = String::new();
    for (cx, cy, col) in keys {
        let _ = write!(
            buttons,
            r#"<circle cx="{}" cy="{}" r="3.2" fill="{col}"/>"#,
            num(cx),
            num(cy)
        );
    }
    let eq = format!(
        r#"<circle class="{}" cx="43" cy="49.6" r="3.2" fill="{}"/>"#,
        class::BASE,
        p.teal.base
    );
    format!(
        r#"{body}{shadow}<path d="{box_d}" fill="url(#cab)"/>{rim}{contour}{scr}{bar}{buttons}{eq}"#,
        scr = fill(&screen, INK),
        bar = fill_class(&readout, &p.teal.light, class::LIGHT),
    )
}

fn system_file_manager(p: &Palette) -> String {
    let blue = &p.blue;
    let green = &p.green;
    let amber = &p.amber;
    let shadow = ground_shadow("fm", 32.0, 57.6, 22.0, 1.9, 0.22);
    let back_tab = rr(16.0, 8.0, 32.0, 15.0, 3.6);
    let mid_tab = rr(13.5, 12.5, 37.0, 14.0, 3.6);
    let front_tab = rr(11.0, 17.0, 42.0, 12.0, 3.6);
    let drawer = rr(6.0, 21.5, 52.0, 34.5, 7.5);
    let slot = rr(22.2, 34.8, 19.6, 6.4, 3.2);
    let handle = rr(23.0, 35.5, 18.0, 5.0, 2.5);
    let clips = format!(
        r#"<defs><clipPath id="fmcb"><path d="{back_tab}"/></clipPath><clipPath id="fmcm"><path d="{mid_tab}"/></clipPath><clipPath id="fmcf"><path d="{front_tab}"/></clipPath></defs>"#
    );
    let back_shape = satin_shape("fmb", &back_tab, &blue.light, &blue.base, &blue.ink);
    let mid_shape = satin_shape("fmm", &mid_tab, &green.light, &green.base, &green.ink);
    let front_shape = satin_shape("fma", &front_tab, &amber.light, &amber.base, &amber.ink);
    let drawer_shape = satin_shape("fmd", &drawer, LIGHT, BASE, DEEP);
    let handle_grad = vgrad("fmh", "#ffffff", HI);
    let handle_rim = subtle_contour_stroke("fmh", &handle, DEEP, 0.14, 0.34, 0.75, None);
    format!(
        r#"{clips}{handle_grad}{shadow}{back_shape}<g clip-path="url(#fmcb)"><path d="{mid_tab}" fill="{blue_ink}" opacity="0.22" transform="translate(0 -0.9)"/></g>{mid_shape}<g clip-path="url(#fmcm)"><path d="{front_tab}" fill="{green_ink}" opacity="0.22" transform="translate(0 -0.9)"/></g>{front_shape}<g clip-path="url(#fmcf)"><path d="{drawer}" fill="{amber_ink}" opacity="0.24" transform="translate(0 -1.0)"/></g>{drawer_shape}<path d="{slot}" fill="{INK}" opacity="0.26"/><path d="{handle}" fill="{INK}" opacity="0.24" transform="translate(0 0.9)"/><path d="{handle}" fill="url(#fmh)"/>{handle_rim}"#,
        blue_ink = blue.ink,
        green_ink = green.ink,
        amber_ink = amber.ink,
    )
}

const SW_PEARL: &str = "#e8ebef";
const SW_MOUTH_BACK: &str = "M13.8 20Q14.4 15 17.8 15L46.2 15Q49.6 15 50.2 20Z";
const SW_MOUTH_INNER: &str = "M15.3 20Q15.7 16.2 18.1 16.2L45.9 16.2Q48.3 16.2 48.7 20Z";
const SW_BAG: &str = "M15.2 17.6L48.8 17.6Q52.4 17.6 52.62 21.19L54.32 48.42Q54.8 56.2 47 56.2L17 56.2Q9.2 56.2 9.68 48.42L11.38 21.19Q11.6 17.6 15.2 17.6Z";
const SW_HANDLE: &str = "M21.1 21L21.1 17.5A10.9 10.9 0 0 1 42.9 17.5L42.9 21A1.7 1.7 0 0 1 39.5 21L39.5 17.5A7.5 7.5 0 0 0 24.5 17.5L24.5 21A1.7 1.7 0 0 1 21.1 21Z";
const SW_DIAMOND: [(f64, f64); 4] = [(25.1, 39.55), (31.3, 45.75), (25.1, 51.95), (18.9, 45.75)];

fn software_store(p: &Palette) -> String {
    let shadow = ground_shadow("sw", 32.0, 57.6, 20.5, 1.9, 0.22);
    let defs = vgrad("swmb", LIGHT, BASE)
        + &vgrad("swmi", &p.slate.deep, &p.slate.ink)
        + &vgrad3("swbd", SW_PEARL, HI, PAGE)
        + &vgrad3("swhd", &p.blue.light, &p.blue.base, &p.blue.deep)
        + &vgrad("swgr", HI, BASE)
        + &format!(
            r##"<defs><radialGradient id="swsh" cx="28%" cy="16%" r="68%"><stop offset="0%" stop-color="#ffffff" stop-opacity="0.48"/><stop offset="56%" stop-color="#ffffff" stop-opacity="0"/></radialGradient><linearGradient id="swsd" x1="0" y1="0" x2="1" y2="0"><stop offset="0%" stop-color="#ffffff" stop-opacity="0.22"/><stop offset="14%" stop-color="#ffffff" stop-opacity="0"/><stop offset="84%" stop-color="{INK}" stop-opacity="0"/><stop offset="100%" stop-color="{INK}" stop-opacity="0.14"/></linearGradient><linearGradient id="swbt" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="{INK}" stop-opacity="0"/><stop offset="78%" stop-color="{INK}" stop-opacity="0"/><stop offset="100%" stop-color="{INK}" stop-opacity="0.15"/></linearGradient></defs>"##
        );
    let mouth_rim = inner_top_rim("swmb", SW_MOUTH_BACK, "#ffffff", 0.34, 1.0, None);
    let mouth_edge = subtle_contour_stroke("swmb", SW_MOUTH_BACK, DEEP, 0.18, 0.28, 0.7, None);
    let bag_rim = inner_top_rim("swb", SW_BAG, "#ffffff", 0.80, 1.6, None);
    let bag_edge = subtle_contour_stroke("swb", SW_BAG, DEEP, 0.22, 0.42, 0.85, None);
    let handle_rim = inner_top_rim("swh", SW_HANDLE, "#ffffff", 0.48, 1.3, None);
    let handle_edge = subtle_contour_stroke("swh", SW_HANDLE, &p.blue.ink, 0.16, 0.34, 0.72, None);

    let tiles = [
        ("swa1", rr(19.95, 27.9, 10.3, 10.3, 2.9), &p.blue),
        ("swa2", circ(38.9, 33.05, 5.4), &p.teal),
        ("swa3", rounded_poly(&SW_DIAMOND, 2.3), &p.pink),
        (
            "swa4",
            optical_play_triangle(38.45, 45.75, 11.4, 2.15),
            &p.amber,
        ),
    ];
    let mut tile_paths = String::new();
    let mut tile_layers = String::new();
    for (id, path_d, tones) in &tiles {
        tile_paths.push_str(path_d);
        let _ = write!(
            tile_layers,
            r#"<defs><linearGradient id="{id}" x1="0.15" y1="0" x2="0.85" y2="1"><stop offset="0%" stop-color="{light}"/><stop offset="62%" stop-color="{base}"/><stop offset="100%" stop-color="{deep}"/></linearGradient></defs><path d="{path_d}" fill="url(#{id})"/>"#,
            light = tones.light,
            base = tones.base,
            deep = tones.deep,
        );
        tile_layers.push_str(&inner_top_rim(id, path_d, "#ffffff", 0.44, 1.3, None));
        tile_layers.push_str(&subtle_contour_stroke(
            id, path_d, &tones.ink, 0.10, 0.30, 0.62, None,
        ));
    }

    format!(
        r##"{defs}{shadow}<path d="{SW_MOUTH_BACK}" fill="url(#swmb)"/>{mouth_rim}{mouth_edge}<path d="{SW_MOUTH_INNER}" fill="url(#swmi)"/><path d="{SW_BAG}" fill="url(#swbd)"/><path d="{SW_BAG}" fill="url(#swsh)"/><path d="{SW_BAG}" fill="url(#swsd)"/><path d="{SW_BAG}" fill="url(#swbt)"/>{bag_rim}{bag_edge}<circle cx="22.8" cy="21.45" r="2.6" fill="{INK}" opacity="0.22"/><circle cx="41.2" cy="21.45" r="2.6" fill="{INK}" opacity="0.22"/><circle cx="22.8" cy="21" r="2.35" fill="url(#swgr)" stroke="{DEEP}" stroke-opacity="0.34" stroke-width="0.65"/><circle cx="41.2" cy="21" r="2.35" fill="url(#swgr)" stroke="{DEEP}" stroke-opacity="0.34" stroke-width="0.65"/><path d="{SW_HANDLE}" fill="{INK}" opacity="0.18" transform="translate(0 0.85)"/><path d="{SW_HANDLE}" fill="url(#swhd)"/>{handle_rim}{handle_edge}<circle cx="22.8" cy="21" r="0.9" fill="#ffffff" opacity="0.86"/><circle cx="41.2" cy="21" r="0.9" fill="#ffffff" opacity="0.86"/><g opacity="0.14" transform="translate(0 0.7)"><path d="{tile_paths}" fill="{INK}"/></g><g opacity="0.08" transform="translate(0 1.4)"><path d="{tile_paths}" fill="{INK}"/></g>{tile_layers}"##
    )
}

fn accessories_text_editor(p: &Palette) -> String {
    let b = &p.blue;
    let s = &p.slate;
    let shadow = ground_shadow("te", 32.0, 58.4, 17.5, 1.8, 0.20);
    let page = rr(12.0, 6.0, 35.0, 50.0, 6.5);
    let header = rect(12.0, 6.0, 35.0, 8.5);
    let body = satin_shape("tep", &page, HI, PAGE, DEEP);
    let defs = vgrad("teh", &b.light, &b.base)
        + &dgrad("ten", &s.light, &s.deep)
        + &format!(r#"<defs><clipPath id="tecl"><path d="{page}"/></clipPath></defs>"#);
    let ruled = pill_lines(
        &[
            (17.5, 20.8, 23.0, 2.2),
            (17.5, 27.0, 21.0, 2.2),
            (17.5, 33.2, 18.0, 2.2),
            (17.5, 39.4, 15.0, 2.2),
            (17.5, 45.6, 11.0, 2.2),
        ],
        LIGHT,
    );
    let pen_shaft = capsule(48.8, 28.0, 37.2, 46.2, 6.4);
    let pen_band = capsule(46.8, 31.1, 44.6, 34.6, 6.6);
    let nib = "M34.6 44.5L39.8 47.9L33.2 53.0Z";
    format!(
        r#"{defs}{shadow}{body}<g clip-path="url(#tecl)"><path d="{header}" fill="url(#teh)"/></g><circle cx="20.5" cy="10.2" r="1.5" fill="{HI}"/><circle cx="29.5" cy="10.2" r="1.5" fill="{HI}"/><circle cx="38.5" cy="10.2" r="1.5" fill="{HI}"/>{ruled}<g opacity="0.22" transform="translate(-0.8 1.2)"><path d="{pen_shaft}{nib}" fill="{INK}"/></g><path d="{nib}" fill="{PAGE}" stroke="{DEEP}" stroke-opacity="0.30" stroke-width="0.6"/><path d="M33.2 53.0L35.4 50.4L36.8 51.3Z" fill="{INK}"/><path d="{pen_shaft}" fill="url(#ten)"/><path d="{pen_band}" fill="{blue_base}"/>"#,
        blue_base = b.base,
    )
}

fn office_calendar(p: &Palette) -> String {
    let o = &p.orange;
    let pk = &p.pink;
    let shadow = ground_shadow("cl", 32.0, 58.4, 21.0, 2.0, 0.20);
    let card = rr(6.0, 10.0, 52.0, 48.0, 9.5);
    let header = rect(6.0, 10.0, 52.0, 14.5);
    let ring_l = rr(17.5, 6.0, 5.2, 11.0, 2.6);
    let ring_r = rr(41.3, 6.0, 5.2, 11.0, 2.6);
    let defs = vgrad("clh", &o.light, &pk.base)
        + &silver_metal("clr")
        + &format!(r#"<defs><clipPath id="clcp"><path d="{card}"/></clipPath></defs>"#);
    let shell = satin_shape("clb", &card, HI, PAGE, BASE);
    let mut grid = String::new();
    for (row, y) in [30.2, 38.6, 47.0].into_iter().enumerate() {
        for (col, x) in [13.5, 23.8, 34.1, 44.4].into_iter().enumerate() {
            let colour = if row == 1 && col == 2 {
                o.base.as_str()
            } else {
                LIGHT
            };
            grid.push_str(&fill(&rr(x, y, 6.1, 5.0, 1.6), colour));
        }
    }
    let rings = format!(
        r#"<circle cx="20.1" cy="17.2" r="3.4" fill="{ink}" opacity="0.28"/><circle cx="43.9" cy="17.2" r="3.4" fill="{ink}" opacity="0.28"/><path d="{ring_l}{ring_r}" fill="url(#clr)"/>{rl_s}{rr_s}"#,
        ink = o.ink,
        rl_s = subtle_contour_stroke("clrl", &ring_l, DEEP, 0.14, 0.34, 0.7, None),
        rr_s = subtle_contour_stroke("clrr", &ring_r, DEEP, 0.14, 0.34, 0.7, None),
    );
    format!(
        r#"{defs}{shadow}{shell}<g clip-path="url(#clcp)"><path d="{header}" fill="url(#clh)"/></g>{grid}{rings}"#
    )
}

fn preferences_system_time(p: &Palette) -> String {
    let s = &p.slate;
    let o = &p.orange;
    let shadow = ground_shadow("tm", 32.0, 58.6, 19.0, 2.0, 0.22);
    let outer = circ(32.0, 32.0, 26.0);
    let dial = circ(32.0, 32.0, 21.6);
    let shell = satin_shape("tmc", &outer, &s.light, &s.deep, &s.ink);
    let dial_grad = vgrad("tmd", HI, PAGE);
    let mut ticks = String::new();
    for i in 0_u8..12 {
        let deg = f64::from(i) * 30.0 - 90.0;
        let cardinal = i % 3 == 0;
        let (p0, p1) = (
            on_circle(32.0, 32.0, if cardinal { 16.0 } else { 17.6 }, deg),
            on_circle(32.0, 32.0, 19.6, deg),
        );
        let d = format!("M{} {}L{} {}", f2(p0.0), f2(p0.1), f2(p1.0), f2(p1.1));
        ticks.push_str(&line(
            &d,
            if cardinal { &s.ink } else { BASE },
            if cardinal { 2.0 } else { 1.2 },
            "round",
        ));
    }
    let hour = line("M32 32L23.4 25.0", &s.ink, 3.2, "round");
    let minute = line("M32 32L42.6 21.8", &s.ink, 2.4, "round");
    let second = line("M29.2 28.4L39.6 42.2", &o.base, 1.6, "round");
    format!(
        r#"{dial_grad}{shadow}{shell}<path d="{dial}" fill="url(#tmd)"/><circle cx="32" cy="32" r="21.6" fill="none" stroke="{ink}" stroke-opacity="0.22" stroke-width="0.9"/>{ticks}{hour}{minute}{second}<circle cx="32" cy="32" r="2.6" fill="{orange}"/><circle cx="32" cy="32" r="1.1" fill="{HI}"/>"#,
        ink = s.ink,
        orange = o.base,
    )
}

fn weather(p: &Palette) -> String {
    let a = &p.amber;
    let o = &p.orange;
    let b = &p.blue;
    let shadow = ground_shadow("we", 32.0, 54.4, 22.0, 2.0, 0.18);
    let sun = circ(40.5, 23.0, 11.6);
    let cloud = "M15 53A10 10 0 0 1 14 33.5A13.2 13.2 0 1 1 40.4 34.0A10.8 10.8 0 1 1 47.6 53Z";
    let sun_shape = satin_shape("wes", &sun, &a.light, &o.base, &a.ink);
    let cloud_shape = satin_shape("wec", cloud, "#ffffff", &b.pale, &b.deep);
    format!(
        r#"<defs><clipPath id="wecl"><path d="{cloud}"/></clipPath></defs>{shadow}{sun_shape}{cloud_shape}<g clip-path="url(#wecl)"><circle cx="40.5" cy="23" r="14.5" fill="{amber}" opacity="0.14"/></g>"#,
        amber = a.light,
    )
}

fn maps(p: &Palette) -> String {
    let g = &p.green;
    let b = &p.blue;
    let a = &p.amber;
    let pk = &p.pink;
    let shadow = ground_shadow("mp", 32.0, 54.8, 22.5, 2.0, 0.20);
    let outer = "M5 18.5C5 16.5 6.4 15.2 8.2 14.8L23 11.8L41 15.5L55.8 12.2C57.6 11.8 59 13.1 59 15.0V47.5C59 49.4 57.6 50.8 55.8 51.2L41 54.0L23 50.2L8.2 53.6C6.4 54.0 5 52.7 5 50.8Z";
    let p_left = "M5 10H23V54H5Z";
    let p_mid = "M23 10H41V54H23Z";
    let p_right = "M41 10H59V54H41Z";
    let pin = "M32 10C25.9 10 21 14.9 21 21C21 28.8 32 37.5 32 37.5C32 37.5 43 28.8 43 21C43 14.9 38.1 10 32 10Z";
    let defs = vgrad("mpl", &g.light, &g.base)
        + &vgrad("mpm", &b.light, &b.base)
        + &vgrad("mpr", &a.page, &a.light)
        + &format!(r#"<defs><clipPath id="mpcl"><path d="{outer}"/></clipPath></defs>"#);
    let rim = inner_top_rim("mp", outer, "#ffffff", 0.34, 1.5, None);
    let contour = subtle_contour_stroke("mp", outer, &g.ink, 0.10, 0.28, 0.75, None);
    let pin_shape = satin_shape("mpp", pin, &pk.light, &pk.base, &pk.ink);
    format!(
        r##"{defs}{shadow}<g clip-path="url(#mpcl)"><path d="{p_left}" fill="url(#mpl)"/><path d="{p_mid}" fill="url(#mpm)"/><path d="{p_right}" fill="url(#mpr)"/><path d="M7 36.3L23 30L41 41L57 32.1" fill="none" stroke="{amber_pale}" stroke-width="4.0" stroke-linecap="round" stroke-linejoin="round"/><path d="M23 11.8V50.2M41 15.5V54" stroke="{INK}" stroke-opacity="0.18" stroke-width="1"/></g>{rim}{contour}<ellipse cx="32" cy="39.2" rx="6.2" ry="1.8" fill="{INK}" opacity="0.22"/>{pin_shape}<circle cx="32" cy="20.8" r="4.2" fill="#ffffff"/>"##,
        amber_pale = a.pale,
    )
}

fn gnome_contacts(p: &Palette) -> String {
    let a = &p.amber;
    let shadow = ground_shadow("ct", 32.0, 58.4, 17.5, 1.8, 0.20);
    let tab1 = rr(44.0, 12.0, 8.0, 10.0, 2.8);
    let tab2 = rr(44.0, 26.0, 8.0, 10.0, 2.8);
    let tab3 = rr(44.0, 40.0, 8.0, 10.0, 2.8);
    let cover = rr(12.0, 6.0, 36.0, 52.0, 6.5);
    let spine = rect(12.0, 6.0, 7.0, 52.0);
    let head = circ(33.0, 25.5, 5.4);
    let shoulders = "M23.5 42.5C23.5 36.6 27.6 33.4 33 33.4C38.4 33.4 42.5 36.6 42.5 42.5C42.5 43.6 41.6 44.4 40.5 44.4H25.5C24.4 44.4 23.5 43.6 23.5 42.5Z";
    let defs = vgrad("cts", &a.base, &a.deep)
        + &format!(r#"<defs><clipPath id="ctcl"><path d="{cover}"/></clipPath></defs>"#);
    let shell = satin_shape("ctb", &cover, &a.light, &a.base, &a.ink);
    format!(
        r#"{defs}{shadow}{t1}{t2}{t3}{shell}<g clip-path="url(#ctcl)"><path d="{spine}" fill="url(#cts)"/><path d="M19.2 6V58" stroke="{ink}" stroke-opacity="0.24" stroke-width="1"/></g><g opacity="0.20" transform="translate(0 0.8)"><path d="{head}{shoulders}" fill="{ink}"/></g><path d="{head}{shoulders}" fill="{pale}"/>"#,
        t1 = fill(&tab1, &p.teal.base),
        t2 = fill(&tab2, &p.blue.base),
        t3 = fill(&tab3, &p.pink.base),
        ink = a.ink,
        pale = a.pale,
    )
}

fn accessories_camera(p: &Palette) -> String {
    let a = &p.amber;
    let shadow = ground_shadow("cm", 32.0, 54.8, 22.5, 2.0, 0.20);
    let shutter = rr(11.5, 10.0, 9.0, 5.0, 2.2);
    let body = rr(5.0, 14.0, 54.0, 40.0, 8.0);
    let top_deck = rect(5.0, 14.0, 54.0, 10.5);
    let lower_grip = rect(5.0, 24.5, 54.0, 29.5);
    let finder = rr(44.5, 17.0, 8.5, 4.6, 1.8);
    let defs = vgrad("cms", &a.light, &a.base)
        + &silver_metal("cmt")
        + &dark_metal("cmb")
        + &format!(r#"<defs><clipPath id="cmcl"><path d="{body}"/></clipPath></defs>"#);
    let rim = inner_top_rim("cm", &body, "#ffffff", 0.42, 1.5, None);
    let contour = subtle_contour_stroke("cm", &body, INK, 0.12, 0.30, 0.75, None);
    let lens = optical_lens("cml", 32.0, 36.5, 13.0, 9.0, 4.2, &p.blue);
    format!(
        r#"{defs}{shadow}<path d="{shutter}" fill="url(#cms)"/>{sh_c}<g clip-path="url(#cmcl)"><path d="{top_deck}" fill="url(#cmt)"/><path d="{lower_grip}" fill="url(#cmb)"/><path d="M5 24.5H59" stroke="{INK}" stroke-opacity="0.34" stroke-width="1"/></g>{rim}{contour}{vf}{lens}"#,
        sh_c = subtle_contour_stroke("cmsh", &shutter, &a.ink, 0.12, 0.28, 0.65, None),
        vf = fill(&finder, GLASS_BEZEL),
    )
}

fn skanlite(p: &Palette) -> String {
    let t = &p.teal;
    let shadow = ground_shadow("sk", 32.0, 54.8, 22.5, 2.0, 0.22);
    let body = rr(5.0, 10.0, 54.0, 44.0, 8.0);
    let platen = rr(9.2, 13.8, 45.6, 33.4, 4.4);
    let sheen = "M9.2 13.8H34.0L18.0 47.2H9.2Z";
    let doc = folded(17.5, 17.6, 29.0, 25.6, 2.2, 5.6);
    let fold_flap = "M40.9 17.6L46.5 23.2H42.1C41.4 23.2 40.9 22.7 40.9 22.0Z";
    let wake = rect(9.2, 19.0, 45.6, 18.8);
    let laser_outer = rr(9.6, 32.1, 44.8, 3.0, 1.5);
    let laser_core = rr(10.6, 32.8, 42.8, 1.6, 0.8);
    let caps = rr(9.2, 31.2, 2.4, 4.8, 1.0) + &rr(52.4, 31.2, 2.4, 4.8, 1.0);
    let ctrl_bar = rr(11.4, 49.8, 7.6, 1.6, 0.8);
    let defs = vgrad3("skb", HI, PAGE, BASE)
        + &vgrad("skp", GLASS_BEZEL, LENS_PUPIL)
        + &vgrad("skd", PAGE, LIGHT)
        + &format!(
            r#"<defs><linearGradient id="skg" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="{tl}" stop-opacity="0"/><stop offset="62%" stop-color="{tb}" stop-opacity="0.26"/><stop offset="78%" stop-color="{tl}" stop-opacity="0.64"/><stop offset="100%" stop-color="{tl}" stop-opacity="0"/></linearGradient><clipPath id="skcl"><path d="{platen}"/></clipPath></defs>"#,
            tl = t.light,
            tb = t.base,
        );
    let rim = inner_top_rim("skb", &body, "#ffffff", 0.55, 1.5, None);
    let contour = subtle_contour_stroke("skb", &body, DEEP, 0.14, 0.36, 0.8, None);
    let doc_lines = pill_lines(
        &[
            (21.4, 22.8, 15.6, 1.8),
            (21.4, 27.0, 20.8, 1.8),
            (21.4, 36.8, 18.2, 1.8),
            (21.4, 40.4, 12.6, 1.8),
        ],
        PAGE,
    );
    format!(
        r##"{defs}{shadow}<path d="{body}" fill="url(#skb)"/>{rim}{contour}<g clip-path="url(#skcl)"><path d="{platen}" fill="url(#skp)"/><path d="{sheen}" fill="#ffffff" opacity="0.04"/><path d="{doc}" fill="url(#skd)" opacity="0.34"/><path d="{fold_flap}" fill="{PAGE}" opacity="0.48"/><g opacity="0.32">{doc_lines}</g><path d="{wake}" fill="url(#skg)"/><path d="{laser_outer}" fill="{tl}"/><path d="{laser_core}" fill="#ffffff" opacity="0.92"/><path d="{caps}" fill="{BASE}"/></g><path d="{platen}" fill="none" stroke="{DEEP}" stroke-opacity="0.55" stroke-width="1.1"/><path d="{ctrl_bar}" fill="{DEEP}" opacity="0.45"/><circle cx="50.4" cy="50.6" r="1.5" fill="{tl}" stroke="{DEEP}" stroke-opacity="0.35" stroke-width="0.6"/>"##,
        tl = t.light,
    )
}

fn ark(p: &Palette) -> String {
    let a = &p.amber;
    let shadow = ground_shadow("ak", 32.0, 58.4, 21.0, 2.0, 0.20);
    let box_d = rr(6.0, 6.0, 52.0, 52.0, 10.0);
    let lid = rect(6.0, 6.0, 52.0, 12.0);
    let track = rect(28.5, 6.0, 7.0, 52.0);
    let clasp = rr(26.5, 25.0, 11.0, 14.0, 3.5);
    let slot = rr(29.8, 32.5, 4.4, 4.0, 1.5);
    let defs = vgrad("akl", &a.page, &a.light)
        + &silver_metal("akz")
        + &format!(r#"<defs><clipPath id="akcl"><path d="{box_d}"/></clipPath></defs>"#);
    let shell = satin_shape("akb", &box_d, &a.light, &a.base, &a.ink);
    let mut teeth = String::new();
    for (idx, y) in [9.0, 14.0, 19.0, 24.0, 41.0, 46.0, 51.0]
        .into_iter()
        .enumerate()
    {
        let x = if idx % 2 == 0 { 29.0 } else { 32.0 };
        teeth.push_str(&fill(&rr(x, y, 3.2, 2.4, 0.8), HI));
    }
    let clasp_stroke = subtle_contour_stroke("akzs", &clasp, DEEP, 0.14, 0.34, 0.7, None);
    format!(
        r#"{defs}{shadow}{shell}<g clip-path="url(#akcl)"><path d="{lid}" fill="url(#akl)" opacity="0.45"/><path d="M6 18H58" stroke="{ink}" stroke-opacity="0.22" stroke-width="1"/><path d="{track}" fill="{ink}" opacity="0.34"/>{teeth}</g><path d="{clasp}" fill="{ink}" opacity="0.24" transform="translate(0 1.0)"/><path d="{clasp}" fill="url(#akz)"/>{clasp_stroke}{slot_el}"#,
        ink = a.ink,
        slot_el = fill(&slot, DEEP),
    )
}

fn accessories_character_map(p: &Palette) -> String {
    let s = &p.slate;
    let shadow = ground_shadow("km", 32.0, 58.4, 21.0, 2.0, 0.20);
    let base = rr(6.0, 6.0, 52.0, 52.0, 11.0);
    let top = rr(11.0, 10.0, 42.0, 41.0, 7.5);
    let omega = "M22.2 39.2H27.8V36.8C24.5 35.2 22.8 32.2 22.8 28.6C22.8 23.8 26.8 20.0 32.0 20.0C37.2 20.0 41.2 23.8 41.2 28.6C41.2 32.2 39.5 35.2 36.2 36.8V39.2H41.8";
    let skirt = satin_shape("kmb", &base, LIGHT, BASE, DEEP);
    let top_grad = vgrad("kmt", "#ffffff", PAGE);
    let top_rim = inner_top_rim("kmt", &top, "#ffffff", 0.55, 1.3, None);
    let top_stroke = subtle_contour_stroke("kmt", &top, DEEP, 0.08, 0.24, 0.7, None);
    format!(
        r#"{top_grad}{shadow}{skirt}<path d="{top}" fill="url(#kmt)"/>{top_rim}{top_stroke}{glyph}"#,
        glyph = line(omega, &s.ink, 3.4, "round"),
    )
}

fn preferences_desktop_font(p: &Palette) -> String {
    let s = &p.slate;
    let b = &p.blue;
    let shadow = ground_shadow("fn", 32.0, 58.4, 17.5, 1.8, 0.20);
    let card = rr(12.0, 6.0, 40.0, 52.0, 7.5);
    let left_leg = "M20.4 44.5L29.6 18.5H34.4L25.2 44.5Z";
    let right_leg = "M29.6 18.5H34.4L43.6 44.5H38.8Z";
    let crossbar = rr(24.0, 34.4, 16.0, 3.4, 1.4);
    let meta = pill_lines(&[(18.0, 49.8, 14.0, 2.2), (35.0, 49.8, 11.0, 2.2)], LIGHT);
    let shell = satin_shape("fnb", &card, "#ffffff", PAGE, BASE);
    let leg_grad = vgrad("fna", &b.light, &b.base);
    format!(
        r#"{leg_grad}{shadow}{shell}<path d="M16 18.5H48M16 44.5H48" stroke="{blue}" stroke-opacity="0.26" stroke-width="0.9"/><path d="{crossbar}" fill="{blue}"/><path d="{left_leg}" fill="{ink}"/><path d="{right_leg}" fill="url(#fna)"/>{meta}"#,
        blue = b.base,
        ink = s.ink,
    )
}

fn utilities_log_viewer(p: &Palette) -> String {
    let s = &p.slate;
    let shadow = ground_shadow("lv", 32.0, 58.4, 17.5, 1.8, 0.20);
    let board = rr(12.0, 9.5, 38.0, 48.5, 7.0);
    let clasp = rr(22.0, 6.0, 18.0, 8.0, 3.2);
    let sheet = rr(16.0, 15.5, 30.0, 38.0, 3.5);
    let defs = silver_metal("lvc") + &vgrad("lvs", "#ffffff", PAGE) + &silver_metal("lvm");
    let backing = satin_shape("lvb", &board, &s.base, &s.deep, &s.ink);
    let rows = [
        (22.0, 16.0, p.green.base.as_str()),
        (28.2, 18.0, p.amber.base.as_str()),
        (34.4, 14.0, p.pink.base.as_str()),
        (40.6, 12.0, p.blue.base.as_str()),
        (46.8, 10.0, LIGHT),
    ];
    let mut entries = String::new();
    for (y, w, dot_col) in rows {
        let _ = write!(
            entries,
            r#"<circle cx="20.2" cy="{}" r="1.8" fill="{dot_col}"/>"#,
            num(y)
        );
        entries.push_str(&fill(&rr(24.0, y - 1.1, w, 2.2, 1.1), LIGHT));
    }
    let handle = capsule(44.2, 46.2, 49.8, 51.8, 3.8);
    let clasp_stroke = subtle_contour_stroke("lvcs", &clasp, DEEP, 0.14, 0.34, 0.7, None);
    format!(
        r##"{defs}{shadow}{backing}<path d="{sheet}" fill="url(#lvs)"/>{entries}<path d="{clasp}" fill="url(#lvc)"/>{clasp_stroke}<circle cx="31" cy="10" r="1.4" fill="{DEEP}"/>{h_el}<circle cx="39.5" cy="41.5" r="7.8" fill="url(#lvm)" stroke="{DEEP}" stroke-opacity="0.34" stroke-width="0.75"/><circle cx="39.5" cy="41.5" r="5.4" fill="{blue_pale}"/><path d="M36.4 39.2A3.6 3.6 0 0 1 40.4 37.8" fill="none" stroke="#ffffff" stroke-width="1.3" stroke-linecap="round"/>"##,
        h_el = fill(&handle, &s.ink),
        blue_pale = p.blue.pale,
    )
}

fn utilities_tweak_tool(p: &Palette) -> String {
    let shadow = ground_shadow("tw", 32.0, 58.4, 21.0, 2.0, 0.22);
    let plate = rr(6.0, 6.0, 52.0, 52.0, 12.0);
    let well = rr(11.0, 11.0, 42.0, 42.0, 8.0);
    let track1 = rr(15.0, 20.5, 34.0, 5.0, 2.5);
    let fill1 = rr(15.0, 20.5, 22.0, 5.0, 2.5);
    let track2 = rr(15.0, 38.5, 34.0, 5.0, 2.5);
    let fill2 = rr(15.0, 38.5, 12.0, 5.0, 2.5);
    let shell = satin_shape("twb", &plate, DEEP, MID_DARK, INK);
    let thumbs = silver_metal("tw1");
    format!(
        r#"{thumbs}{shadow}{shell}<path d="{well}" fill="{INK}" opacity="0.35"/>{t1}{f1}{t2}{f2}<circle cx="37" cy="23.9" r="5.8" fill="{INK}" opacity="0.30"/><circle cx="37" cy="23" r="5.8" fill="url(#tw1)" stroke="{INK}" stroke-opacity="0.25" stroke-width="0.7"/><circle cx="37" cy="23" r="2.0" fill="{BASE}"/><circle cx="27" cy="41.9" r="5.8" fill="{INK}" opacity="0.30"/><circle cx="27" cy="41" r="5.8" fill="url(#tw1)" stroke="{INK}" stroke-opacity="0.25" stroke-width="0.7"/><circle cx="27" cy="41" r="2.0" fill="{BASE}"/>"#,
        t1 = fill(&track1, INK),
        f1 = fill(&fill1, &p.teal.light),
        t2 = fill(&track2, INK),
        f2 = fill(&fill2, &p.blue.light),
    )
}

fn preferences_plugin(p: &Palette) -> String {
    let t = &p.teal;
    let shadow = ground_shadow("pl", 32.0, 58.2, 20.0, 1.9, 0.20);
    let piece = "M13 18H23.5C23.5 16 21.5 15.2 21.5 12.8A5.5 4.8 0 1 1 32.5 12.8C32.5 15.2 30.5 16 30.5 18H41Q46 18 46 23V33.5C48 33.5 48.8 31.5 51.2 31.5A4.8 5.5 0 1 1 51.2 42.5C48.8 42.5 48 40.5 46 40.5V51Q46 56 41 56H30.5C30.5 54 32.5 53.2 32.5 50.8A5.5 4.8 0 1 0 21.5 50.8C21.5 53.2 23.5 54 23.5 56H13Q8 56 8 51V40.5C10 40.5 10.8 42.5 13.2 42.5A4.8 5.5 0 1 0 13.2 31.5C10.8 31.5 10 33.5 8 33.5V23Q8 18 13 18Z";
    let body = satin_shape("plb", piece, &t.light, &t.base, &t.ink);
    let hub = circ(29.0, 35.0, 4.2);
    format!(
        r#"{shadow}{body}<path d="{hub}" fill="{pale}" opacity="0.22"/>"#,
        pale = t.pale,
    )
}

fn accessories_dictionary(p: &Palette) -> String {
    let b = &p.blue;
    let t = &p.teal;
    let a = &p.amber;
    let shadow = ground_shadow("dc", 32.0, 58.4, 17.5, 1.8, 0.20);
    let book = rr(12.0, 6.0, 40.0, 52.0, 6.5);
    let spine = rect(12.0, 6.0, 7.5, 52.0);
    let pages = rr(18.0, 48.8, 32.0, 6.6, 2.5);
    let ribbon = "M38.5 48.8H44.7V57.8L41.6 55.2L38.5 57.8Z";
    let title_bar = rr(24.8, 18.0, 22.0, 5.4, 2.7);
    let defs = vgrad("dcs", &b.deep, &b.ink)
        + &vgrad("dcp", HI, PAGE)
        + &vgrad("dct", "#ffffff", &b.pale)
        + &vgrad("dcr", &a.light, &a.base)
        + &format!(r#"<defs><clipPath id="dccl"><path d="{book}"/></clipPath></defs>"#);
    let shell = satin_shape("dcb", &book, &b.light, &t.base, &b.ink);
    let rules = pill_lines(&[(26.8, 28.0, 18.0, 2.4), (29.8, 33.4, 12.0, 2.4)], &b.pale);
    format!(
        r#"{defs}{shadow}{shell}<g clip-path="url(#dccl)"><path d="{spine}" fill="url(#dcs)"/><path d="M19.8 6V58" stroke="{ink}" stroke-opacity="0.26" stroke-width="1"/><path d="M20.6 6V58" stroke="{pale}" stroke-opacity="0.22" stroke-width="0.8"/></g><path d="{pages}" fill="url(#dcp)"/><path d="M20 52.1H48" stroke="{LIGHT}" stroke-width="0.9"/><path d="{ribbon}" fill="{ink}" opacity="0.22" transform="translate(0 0.8)"/><path d="{ribbon}" fill="url(#dcr)"/><path d="{title_bar}" fill="{ink}" opacity="0.22" transform="translate(0 0.9)"/><path d="{title_bar}" fill="url(#dct)"/><g opacity="0.76">{rules}</g>"#,
        ink = b.ink,
        pale = b.pale,
    )
}

fn gnome_color_chooser(p: &Palette) -> String {
    let shadow = ground_shadow("cc", 32.0, 58.6, 19.0, 2.0, 0.20);
    let outer = circ(32.0, 32.0, 26.0);
    let segments = [
        (-90.0, -30.0, &p.pink.base),
        (-30.0, 30.0, &p.orange.base),
        (30.0, 90.0, &p.amber.base),
        (90.0, 150.0, &p.green.base),
        (150.0, 210.0, &p.blue.base),
        (210.0, 270.0, &p.violet.base),
    ];
    let mut wheel = String::new();
    for (start, end, col) in segments {
        wheel.push_str(&fill(
            &annular_wedge(32.0, 32.0, 12.5, 26.0, start, end),
            col,
        ));
    }
    let rim = inner_top_rim("cc", &outer, "#ffffff", 0.36, 1.6, None);
    let contour = subtle_contour_stroke("cc", &outer, INK, 0.10, 0.28, 0.75, None);
    let hub_grad = silver_metal("ccm");
    let bulb = capsule(34.6, 29.4, 37.6, 26.4, 4.4);
    let tube = capsule(28.0, 36.0, 33.4, 30.6, 3.0);
    let collar = capsule(32.2, 29.4, 34.6, 31.8, 1.8);
    format!(
        r#"{hub_grad}{shadow}{wheel}{rim}{contour}<circle cx="32" cy="32" r="13.0" fill="url(#ccm)" stroke="{INK}" stroke-opacity="0.22" stroke-width="0.8"/>{bulb_el}{tube_el}<path d="M26.2 37.8L28.6 34.4L29.6 35.4Z" fill="{teal}"/>{collar_el}"#,
        bulb_el = fill(&bulb, MID_DARK),
        tube_el = fill(&tube, "#ffffff"),
        teal = p.teal.light,
        collar_el = fill(&collar, DEEP),
    )
}

fn sound_recorder(p: &Palette) -> String {
    let pk = &p.pink;
    let shadow = ground_shadow("sr", 32.0, 58.4, 15.5, 1.8, 0.20);
    let capsule_d = rr(20.0, 6.0, 24.0, 32.0, 12.0);
    let lower = rect(20.0, 23.0, 24.0, 15.0);
    let yoke = "M14.8 23V27A17.2 17.2 0 0 0 49.2 27V23";
    let stem = rr(30.0, 44.0, 4.0, 10.0, 1.5);
    let foot = rr(20.0, 52.8, 24.0, 5.2, 2.6);
    let defs = dark_metal("srb")
        + &dark_metal("srf")
        + &format!(r#"<defs><clipPath id="srcl"><path d="{capsule_d}"/></clipPath></defs>"#);
    let top_shell = satin_shape("src", &capsule_d, HI, LIGHT, DEEP);
    let foot_rim = inner_top_rim("srf", &foot, HI, 0.34, 1.2, None);
    let slots = pill_lines(
        &[
            (25.5, 11.6, 13.0, 1.8),
            (24.0, 15.6, 16.0, 1.8),
            (25.5, 19.6, 13.0, 1.8),
        ],
        DEEP,
    );
    format!(
        r#"{defs}{shadow}{top_shell}<g clip-path="url(#srcl)"><path d="{lower}" fill="url(#srb)"/><path d="M20 23H44" stroke="{INK}" stroke-opacity="0.30" stroke-width="1"/></g><g opacity="0.55">{slots}</g><circle cx="32" cy="30.5" r="4.6" fill="{pk_base}" opacity="0.26"/><circle cx="32" cy="30.5" r="2.7" fill="{pk_light}"/>{yoke_s}{stem_el}<path d="{foot}" fill="url(#srf)"/>{foot_rim}"#,
        pk_base = pk.base,
        pk_light = pk.light,
        yoke_s = line(yoke, MID_DARK, 3.4, "round"),
        stem_el = fill(&stem, MID_DARK),
    )
}

fn system_help(p: &Palette) -> String {
    let b = &p.blue;
    let shadow = ground_shadow("hl", 32.0, 58.6, 19.0, 2.0, 0.20);
    let outer = circ(32.0, 32.0, 26.0);
    let donut = outer.clone() + &circ(32.0, 32.0, 11.5);
    let v_band = rect(26.0, 6.0, 12.0, 52.0);
    let h_band = rect(6.0, 26.0, 52.0, 12.0);
    let defs = vgrad("hlb", &b.light, &b.base)
        + &silver_metal("hls")
        + &format!(
            r#"<defs><clipPath id="hlcl"><path d="{donut}" clip-rule="evenodd"/></clipPath></defs>"#
        );
    let rim = inner_top_rim("hl", &outer, "#ffffff", 0.36, 1.6, None);
    let contour = subtle_contour_stroke("hl", &outer, &b.ink, 0.10, 0.28, 0.75, None);
    format!(
        r#"{defs}{shadow}<path d="{donut}" fill="url(#hlb)" fill-rule="evenodd"/><g clip-path="url(#hlcl)"><path d="{v_band}{h_band}" fill="url(#hls)"/></g>{rim}{contour}<circle cx="32" cy="32" r="11.5" fill="none" stroke="{ink}" stroke-opacity="0.28" stroke-width="0.9"/>"#,
        ink = b.ink,
    )
}

fn applets_screenshooter(p: &Palette) -> String {
    let b = &p.blue;
    let shadow = ground_shadow("ss", 32.0, 54.8, 22.5, 2.0, 0.20);
    let scr = rr(10.0, 15.0, 44.0, 34.0, 6.0);
    let screen = satin_shape("sss", &scr, &b.light, &b.base, &b.ink);
    let brackets = "M6.8 22.5V14.8C6.8 12.8 8.4 11.8 10.4 11.8H18.5\
                    M57.2 22.5V14.8C57.2 12.8 55.6 11.8 53.6 11.8H45.5\
                    M6.8 41.5V49.2C6.8 51.2 8.4 52.2 10.4 52.2H18.5\
                    M57.2 41.5V49.2C57.2 51.2 55.6 52.2 53.6 52.2H45.5";
    let ticks = "M32 22.5V25.5M32 38.5V41.5M22.5 32H25.5M38.5 32H41.5";
    format!(
        r#"{shadow}{screen}<circle cx="32" cy="32" r="6.2" fill="none" stroke="{pale}" stroke-width="1.8"/>{tick_l}<circle cx="32" cy="32" r="1.9" fill="{pale}"/>{br_outer}{br_hi}"#,
        pale = b.pale,
        tick_l = line(ticks, &b.pale, 1.8, "round"),
        br_outer = line(brackets, MID_DARK, 3.6, "round"),
        br_hi = line(brackets, HI, 1.0, "round"),
    )
}

fn document_viewer(p: &Palette) -> String {
    let pk = &p.pink;
    let shadow = ground_shadow("dv", 32.0, 58.4, 17.5, 1.8, 0.20);
    let sheet = folded(12.0, 6.0, 36.0, 50.0, 6.0, 10.0);
    let flap = "M38 6L48 16H40.5C39.1 16 38 14.9 38 13.5Z";
    let accent = rr(17.0, 13.0, 16.0, 4.2, 2.0);
    let lines = pill_lines(
        &[
            (17.0, 22.4, 24.0, 2.2),
            (17.0, 28.0, 22.0, 2.2),
            (17.0, 33.6, 17.0, 2.2),
            (17.0, 39.2, 13.0, 2.2),
            (17.0, 44.8, 12.0, 2.2),
        ],
        LIGHT,
    );
    let handle = capsule(43.2, 46.8, 49.8, 53.4, 4.2);
    let page_shape = satin_shape("dvb", &sheet, "#ffffff", PAGE, BASE);
    let ring_grad = silver_metal("dvm");
    format!(
        r##"{ring_grad}{shadow}{page_shape}<path d="{flap}" fill="{INK}" opacity="0.10" transform="translate(0 1.2)"/><path d="{flap}" fill="{pk_pale}"/>{ac_el}{lines}{h_el}<circle cx="38" cy="41.5" r="9.2" fill="url(#dvm)" stroke="{DEEP}" stroke-opacity="0.34" stroke-width="0.75"/><circle cx="38" cy="41.5" r="6.4" fill="{pk_pale}"/><path d="M34.4 38.8A4.2 4.2 0 0 1 39.0 37.2" fill="none" stroke="#ffffff" stroke-width="1.4" stroke-linecap="round"/>"##,
        pk_pale = pk.pale,
        ac_el = fill(&accent, &pk.base),
        h_el = fill(&handle, MID_DARK),
    )
}

fn multimedia_photo_viewer(p: &Palette) -> String {
    let v = &p.violet;
    let a = &p.amber;
    let shadow = ground_shadow("pv", 32.0, 54.8, 22.5, 2.0, 0.20);
    let border = rr(5.0, 10.0, 54.0, 44.0, 8.0);
    let aperture = rr(9.5, 14.5, 45.0, 35.0, 4.5);
    let back_mtn = "M9.5 49.5V37.5L22 27L34 37.5L42.5 31L54.5 40.5V49.5Z";
    let front_mtn = "M9.5 49.5V41.5L19 33L31.5 44L41 36.5L54.5 46.5V49.5Z";
    let defs = vgrad("pvs", &v.light, &v.deep)
        + &vgrad("pvu", &a.pale, &a.base)
        + &format!(r#"<defs><clipPath id="pvcl"><path d="{aperture}"/></clipPath></defs>"#);
    let frame_shape = satin_shape("pvf", &border, "#ffffff", PAGE, BASE);
    format!(
        r#"{defs}{shadow}{frame_shape}<g clip-path="url(#pvcl)"><path d="{aperture}" fill="url(#pvs)"/><circle cx="42.5" cy="23.5" r="4.8" fill="url(#pvu)"/><path d="{back_mtn}" fill="{v_deep}"/><path d="{front_mtn}" fill="{v_ink}"/></g><path d="{aperture}" fill="none" stroke="{v_ink}" stroke-opacity="0.22" stroke-width="0.75"/>"#,
        v_deep = v.deep,
        v_ink = v.ink,
    )
}

fn disk_usage_analyzer(p: &Palette) -> String {
    let shadow = ground_shadow("du", 32.0, 58.6, 19.0, 2.0, 0.20);
    let outer = circ(32.0, 32.0, 26.0);
    let wedges = [
        (-90.0, 40.0, &p.teal.base, &p.teal.light),
        (40.0, 145.0, &p.blue.base, &p.blue.light),
        (145.0, 220.0, &p.amber.base, &p.amber.light),
        (220.0, 270.0, &p.pink.base, &p.pink.light),
    ];
    let mut rings = String::new();
    for (start, end, inner_col, outer_col) in wedges {
        rings.push_str(&fill(
            &annular_wedge(32.0, 32.0, 11.5, 19.2, start, end),
            inner_col,
        ));
        rings.push_str(&fill(
            &annular_wedge(32.0, 32.0, 19.2, 26.0, start, end),
            outer_col,
        ));
    }
    let rim = inner_top_rim("du", &outer, "#ffffff", 0.36, 1.6, None);
    let contour = subtle_contour_stroke("du", &outer, INK, 0.10, 0.28, 0.75, None);
    let hub = silver_metal("duh");
    format!(
        r#"{hub}{shadow}{rings}<circle cx="32" cy="32" r="19.2" fill="none" stroke="{INK}" stroke-opacity="0.16" stroke-width="0.7"/>{rim}{contour}<circle cx="32" cy="32" r="11.2" fill="url(#duh)" stroke="{INK}" stroke-opacity="0.22" stroke-width="0.8"/><circle cx="32" cy="32" r="5.0" fill="none" stroke="{DEEP}" stroke-opacity="0.35" stroke-width="1.2"/>"#
    )
}

fn disk_utility(p: &Palette) -> String {
    let shadow = ground_shadow("dk", 32.0, 58.4, 17.5, 1.8, 0.22);
    let body = rr(12.0, 6.0, 40.0, 52.0, 7.5);
    let arm = "M18.0 46.2L29.6 34.4L32.2 36.2L22.2 49.4Z";
    let shell = satin_shape("dkb", &body, DEEP, MID_DARK, INK);
    let platter = silver_metal("dkp");
    let mut screws = String::new();
    for (x, y) in [(16.5, 10.5), (47.5, 10.5), (16.5, 53.5), (47.5, 53.5)] {
        let _ = write!(
            screws,
            r#"<circle cx="{}" cy="{}" r="1.5" fill="{LIGHT}"/>"#,
            num(x),
            num(y)
        );
    }
    format!(
        r#"{platter}{shadow}{shell}{screws}<circle cx="32" cy="25" r="14.5" fill="url(#dkp)" stroke="{INK}" stroke-opacity="0.28" stroke-width="0.8"/><circle cx="32" cy="25" r="9.6" fill="none" stroke="{BASE}" stroke-opacity="0.32" stroke-width="0.9"/><circle cx="32" cy="25" r="4.6" fill="{MID_DARK}"/><circle cx="32" cy="25" r="1.8" fill="{HI}"/><path d="{arm}" fill="{INK}" opacity="0.28" transform="translate(0 1.0)"/><path d="{arm}" fill="{PAGE}"/><circle cx="19.5" cy="48" r="4.0" fill="{LIGHT}" stroke="{INK}" stroke-opacity="0.28" stroke-width="0.8"/><circle cx="19.5" cy="48" r="1.7" fill="{MID_DARK}"/><circle cx="43.5" cy="48.5" r="1.8" fill="{teal}"/>"#,
        teal = p.teal.light,
    )
}

fn usb_creator(p: &Palette) -> String {
    let b = &p.blue;
    let shadow = ground_shadow("us", 32.0, 58.4, 15.0, 1.8, 0.20);
    let plug = rr(20.0, 6.0, 24.0, 14.0, 3.0);
    let win_l = rr(24.0, 9.8, 5.0, 4.5, 1.0);
    let win_r = rr(35.0, 9.8, 5.0, 4.5, 1.0);
    let body = rr(14.0, 18.0, 36.0, 40.0, 8.5);
    let badge = circ(32.0, 38.0, 11.2);
    let arrow = "M32 32.4V42.4M27.6 38.4L32 42.8L36.4 38.4";
    let plug_grad = silver_metal("usp");
    let plug_rim = inner_top_rim("usp", &plug, "#ffffff", 0.45, 1.3, None);
    let plug_stroke = subtle_contour_stroke("usp", &plug, DEEP, 0.14, 0.34, 0.7, None);
    let shell = satin_shape("usb", &body, DEEP, MID_DARK, INK);
    let badge_shape = satin_shape("usm", &badge, &b.light, &b.base, &b.ink);
    format!(
        r#"{plug_grad}{shadow}<path d="{plug}" fill="url(#usp)"/>{plug_rim}{plug_stroke}{wl}{wr}{shell}{badge_shape}{arr}"#,
        wl = fill(&win_l, INK),
        wr = fill(&win_r, INK),
        arr = line(arrow, "#ffffff", 2.8, "round"),
    )
}

fn cups(p: &Palette) -> String {
    let g = &p.green;
    let shadow = ground_shadow("cp", 32.0, 54.8, 22.5, 2.0, 0.20);
    let paper_in = rr(16.0, 10.0, 32.0, 14.0, 3.0);
    let body = rr(5.0, 19.0, 54.0, 27.0, 7.5);
    let lower = rect(5.0, 35.0, 54.0, 11.0);
    let slot = rr(13.0, 37.5, 38.0, 4.0, 1.8);
    let paper_out = rr(16.0, 39.0, 32.0, 15.0, 2.8);
    let defs = vgrad("cpi", "#ffffff", PAGE)
        + &dark_metal("cpd")
        + &format!(r#"<defs><clipPath id="cpcl"><path d="{body}"/></clipPath></defs>"#);
    let in_stroke = subtle_contour_stroke("cpis", &paper_in, DEEP, 0.10, 0.24, 0.7, None);
    let shell = satin_shape("cpb", &body, HI, LIGHT, DEEP);
    let out_stroke = subtle_contour_stroke("cpos", &paper_out, DEEP, 0.10, 0.26, 0.7, None);
    let print_lines = pill_lines(&[(21.0, 44.0, 22.0, 2.0), (21.0, 48.2, 15.0, 2.0)], BASE);
    format!(
        r#"{defs}{shadow}<path d="{paper_in}" fill="url(#cpi)"/>{in_stroke}{shell}<g clip-path="url(#cpcl)"><path d="{lower}" fill="url(#cpd)"/></g>{slot_el}<path d="{paper_out}" fill="url(#cpi)"/>{out_stroke}{print_lines}<circle cx="51.5" cy="26" r="2.2" fill="{g_light}" stroke="{g_deep}" stroke-opacity="0.35" stroke-width="0.7"/>"#,
        slot_el = fill(&slot, INK),
        g_light = g.light,
        g_deep = g.deep,
    )
}

fn preferences_system_bluetooth(p: &Palette) -> String {
    let b = &p.blue;
    let shadow = ground_shadow("bt", 32.0, 58.4, 15.5, 1.8, 0.20);
    let pill = rr(12.0, 6.0, 40.0, 52.0, 20.0);
    let rune = "M23.5 23.2L40.5 39.2L32 46.8V17.2L40.5 24.8L23.5 40.8";
    let shell = satin_shape("btb", &pill, &b.light, &b.base, &b.ink);
    format!(
        r#"{shadow}{shell}<g opacity="0.24" transform="translate(0 0.9)">{r_sh}</g>{r_fg}"#,
        r_sh = line(rune, &b.ink, 3.4, "round"),
        r_fg = line(rune, "#ffffff", 3.4, "round"),
    )
}

fn preferences_system_network(p: &Palette) -> String {
    let b = &p.blue;
    let shadow = ground_shadow("nw", 32.0, 58.6, 19.0, 2.0, 0.20);
    let globe = circ(32.0, 32.0, 22.0);
    let ring_back = "M7.4 32A24.6 8.2 0 0 1 56.6 32";
    let ring_front = "M56.6 32A24.6 8.2 0 0 1 7.4 32";
    let grid = "M10 32H54M32 10V54M13 22.5Q32 26 51 22.5M13 41.5Q32 38 51 41.5";
    let shell = satin_shape("nwg", &globe, &b.light, &b.deep, &b.ink);
    let defs = silver_metal("nwr")
        + &format!(r#"<defs><clipPath id="nwcl"><path d="{globe}"/></clipPath></defs>"#);
    format!(
        r##"{defs}{shadow}<g transform="rotate(-25 32 32)"><path d="{ring_back}" fill="none" stroke="{LIGHT}" stroke-width="2.2" stroke-linecap="round"/></g>{shell}<g clip-path="url(#nwcl)" opacity="0.46">{grid_l}<ellipse cx="32" cy="32" rx="10.5" ry="22" fill="none" stroke="{pale}" stroke-width="1.4"/></g><g transform="rotate(-25 32 32)"><path d="{ring_front}" fill="none" stroke="url(#nwr)" stroke-width="2.4" stroke-linecap="round"/><circle cx="48.0" cy="38.2" r="2.6" fill="#ffffff" stroke="{ink}" stroke-opacity="0.24" stroke-width="0.7"/></g>"##,
        grid_l = line(grid, &b.pale, 1.4, "round"),
        pale = b.pale,
        ink = b.ink,
    )
}
