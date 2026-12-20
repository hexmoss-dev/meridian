//! Free sculpted web browser silhouettes and desktop icon alias groups.

use std::fmt::Write as _;

use super::{AliasGroup, AppIcon, dark_metal, dgrad, silver_metal, vgrad, vgrad3};
use crate::{
    draw::{circ, f2, ground_shadow, inner_top_rim, line, rect, rr, subtle_contour_stroke},
    marks::{on_circle, rounded_poly},
    tones::{Tones, graphite as gr},
};

pub const LINKS: &[AliasGroup] = &[
    (
        "firefox",
        &[
            "org.mozilla.firefox",
            "org.mozilla.Firefox",
            "firefox-esr",
            "firefox-beta",
            "firefox-bin",
            "firefox-icon",
            "firefox-mozilla-build",
        ],
    ),
    ("firefox-developer-edition", &["firefox-devedition"]),
    (
        "chromium-browser",
        &[
            "chromium",
            "org.chromium.Chromium",
            "chromium-freeworld",
            "chromium-browser-privacy",
            "com.github.Eloston.UngoogledChromium",
        ],
    ),
    (
        "google-chrome",
        &[
            "com.google.Chrome",
            "google-chrome2",
            "googlechrome",
            "google-chrome-beta",
            "google-chrome-unstable",
            "com.google.ChromeDev",
        ],
    ),
    (
        "brave",
        &[
            "com.brave.Browser",
            "brave-browser",
            "brave-desktop",
            "brave-browser-dev",
            "brave-browser-beta",
            "brave-browser-nightly",
        ],
    ),
    (
        "vivaldi",
        &[
            "com.vivaldi.Vivaldi",
            "vivaldi-stable",
            "vivaldi-beta",
            "vivaldi-snapshot",
        ],
    ),
    (
        "zen-browser",
        &["app.zen_browser.zen", "io.github.zen_browser.zen"],
    ),
    (
        "librewolf",
        &[
            "io.gitlab.librewolf-community",
            "io.gitlab.LibreWolf",
            "appimagekit-librewolf",
        ],
    ),
    (
        "opera",
        &["com.opera.Opera", "opera-beta", "opera-developer"],
    ),
    (
        "microsoft-edge",
        &[
            "com.microsoft.Edge",
            "microsoft-edge-beta",
            "microsoft-edge-dev",
        ],
    ),
    (
        "tor",
        &[
            "org.torproject.torbrowser-launcher",
            "com.github.micahflee.torbrowser-launcher",
            "tor-browser",
            "torbrowser",
            "browser-tor",
            "tor-browser-en",
            "tor-browser-ru",
        ],
    ),
    ("mullvad-browser", &["net.mullvad.MullvadBrowser"]),
    ("org.gnome.Epiphany", &["epiphany", "web"]),
    ("falkon", &["org.kde.falkon"]),
    (
        "waterfox",
        &[
            "net.waterfox.waterfox",
            "waterfox-classic",
            "waterfox-current",
            "waterfox-icon",
        ],
    ),
    ("qutebrowser", &["org.qutebrowser.qutebrowser"]),
    ("floorp", &["one.ablaze.floorp", "floorp-browser"]),
    ("thorium", &["appimagekit-thorium", "thorium-browser"]),
    ("midori", &["org.midori_browser.Midori"]),
    ("ladybird", &["org.ladybird.Ladybird"]),
    (
        "internet-web-browser",
        &[
            "applications-internet",
            "applications-webbrowsers",
            "browser",
            "web-browser",
            "www-browser",
            "webbrowser-app",
            "org.xfce.webbrowser",
            "gnome-internet",
            "redhat-web-browser",
        ],
    ),
];

pub fn icons() -> Vec<AppIcon> {
    vec![
        ("firefox", firefox()),
        ("firefox-developer-edition", firefox_developer()),
        ("firefox-nightly", firefox_nightly()),
        ("chromium-browser", chromium()),
        ("google-chrome", google_chrome()),
        ("brave", brave()),
        ("vivaldi", vivaldi()),
        ("zen-browser", zen_browser()),
        ("librewolf", librewolf()),
        ("opera", opera()),
        ("microsoft-edge", microsoft_edge()),
        ("tor", tor()),
        ("mullvad-browser", mullvad_browser()),
        ("org.gnome.Epiphany", epiphany()),
        ("falkon", falkon()),
        ("waterfox", waterfox()),
        ("qutebrowser", qutebrowser()),
        ("floorp", floorp()),
        ("thorium", thorium()),
        ("midori", midori()),
        ("ladybird", ladybird()),
        ("internet-web-browser", internet_web_browser()),
    ]
}

fn ground(rx: f64) -> String {
    ground_shadow("s", 32.0, 58.2, rx, 2.0, 0.22)
}

fn globe_grad(id: &str, stops: [&str; 3]) -> String {
    let [c0, c1, c2] = stops;
    format!(
        r#"<defs><radialGradient id="{id}" cx="36%" cy="28%" r="70%"><stop offset="0%" stop-color="{c0}"/><stop offset="56%" stop-color="{c1}"/><stop offset="100%" stop-color="{c2}"/></radialGradient></defs>"#
    )
}

fn globe_grad4(id: &str, stops: [&str; 4]) -> String {
    let [c0, c1, c2, c3] = stops;
    format!(
        r#"<defs><radialGradient id="{id}" cx="35%" cy="27%" r="72%"><stop offset="0%" stop-color="{c0}"/><stop offset="32%" stop-color="{c1}"/><stop offset="68%" stop-color="{c2}"/><stop offset="100%" stop-color="{c3}"/></radialGradient></defs>"#
    )
}

fn clip_def(id: &str, path_d: &str) -> String {
    format!(r#"<defs><clipPath id="{id}"><path d="{path_d}"/></clipPath></defs>"#)
}

fn ellipse_path(cx: f64, cy: f64, rx: f64, ry: f64) -> String {
    format!(
        "M{} {}a{rx_s} {ry_s} 0 1 0 {} 0a{rx_s} {ry_s} 0 1 0 {} 0Z",
        f2(cx - rx),
        f2(cy),
        f2(2.0 * rx),
        f2(-2.0 * rx),
        rx_s = f2(rx),
        ry_s = f2(ry),
    )
}

fn radial_ticks(major_in: f64, minor_in: f64, outer: f64) -> String {
    let mut path = String::new();
    for idx in 0..8 {
        let deg = f64::from(idx) * 45.0;
        let inner = if idx % 2 == 0 { major_in } else { minor_in };
        let p0 = on_circle(32.0, 32.0, inner, deg);
        let p1 = on_circle(32.0, 32.0, outer, deg);
        let _ = write!(path, "M{} {}L{} {}", f2(p0.0), f2(p0.1), f2(p1.0), f2(p1.1));
    }
    path
}

fn sculpted_disc(id: &str, r: f64, stops: [&str; 3], contour: &str) -> String {
    let disc = circ(32.0, 32.0, r);
    globe_grad(id, stops)
        + &format!(r#"<path d="{disc}" fill="url(#{id})"/>"#)
        + &inner_top_rim(id, &disc, "#ffffff", 0.34, 1.5, None)
        + &subtle_contour_stroke(id, &disc, contour, 0.10, 0.28, 0.75, None)
}

struct FoxPalette<'a> {
    globe: [&'a str; 4],
    globe_rim: &'a str,
    crest: [&'a str; 3],
    body: [&'a str; 3],
    ribbon: [&'a str; 2],
    cheek: [&'a str; 2],
    contour: &'a str,
}

const FOX_FLAME_CREST: &str = concat!(
    "M34.0 24.4",
    "C35.2 17.2 38.6 10.6 43.8 6.6",
    "C47.8 11.4 52.4 17.8 54.0 26.6",
    "C55.2 33.2 53.8 41.0 49.0 46.6",
    "C44.2 51.4 37.2 52.4 30.8 50.6",
    "C36.6 48.0 41.8 43.4 44.4 37.2",
    "C46.6 31.8 45.2 26.0 40.0 23.4",
    "C38.0 22.4 35.8 22.8 34.0 24.4Z",
);

const FOX_CREST_INNER: &str = concat!(
    "M39.8 23.4",
    "C46.2 24.4 50.4 30.0 49.8 37.0",
    "C49.2 43.0 44.2 47.6 37.4 49.0",
    "C42.2 46.0 45.6 41.2 46.0 35.2",
    "C46.4 30.0 44.0 25.6 39.8 23.4Z",
);

const FOX_MAIN: &str = concat!(
    "M52.6 15.6",
    "C56.2 21.4 57.5 28.4 56.8 35.4",
    "C55.2 48.2 44.6 57.2 31.6 57.2",
    "C17.8 57.2 6.8 46.6 6.8 32.8",
    "C6.8 25.4 9.6 18.4 15.0 11.8",
    "C16.4 14.2 17.4 16.4 18.0 18.6",
    "C19.6 16.2 21.2 14.6 23.0 13.8",
    "C23.4 16.4 23.8 18.4 24.4 20.0",
    "C27.0 22.6 30.6 24.6 34.4 25.6",
    "C31.4 28.2 27.6 28.8 24.0 28.2",
    "C21.0 30.0 19.4 33.4 20.0 37.6",
    "C21.0 43.8 26.6 47.6 33.6 47.6",
    "C42.2 47.6 49.4 41.6 51.8 32.4",
    "C53.0 27.4 53.4 21.4 52.6 15.6Z",
);

const FOX_RIBBON: &str = concat!(
    "M7.4 37.2",
    "C11.2 47.8 20.8 53.6 32.6 53.4",
    "C44.4 53.2 53.6 44.4 55.4 32.0",
    "C56.0 26.8 55.0 21.2 52.6 15.6",
    "C56.2 21.4 57.5 28.4 56.8 35.4",
    "C55.2 48.2 44.6 57.2 31.6 57.2",
    "C18.0 57.2 8.2 48.0 7.4 37.2Z",
);

const FOX_CHEEK_HI: &str = concat!(
    "M16.2 24.0",
    "C20.0 23.2 24.4 23.8 28.4 24.8",
    "C30.6 25.4 32.4 25.6 34.2 25.6",
    "C31.2 28.2 27.4 28.8 23.8 28.2",
    "C21.2 29.8 19.6 32.8 19.8 36.2",
    "C18.2 33.0 17.8 29.6 18.8 27.2",
    "C17.6 26.2 16.8 25.0 16.2 24.0Z",
);

fn fox_icon(palette: &FoxPalette<'_>) -> String {
    let shadow = ground(18.5);
    let orb_path = circ(32.8, 34.0, 14.0);
    let orb_grad = globe_grad4("gb", palette.globe);
    let orb_clip = clip_def("gbc", &orb_path);
    let orb_rim = inner_top_rim("gb", &orb_path, palette.globe_rim, 0.30, 1.2, None);
    let crest_grad = vgrad3("cr", palette.crest[0], palette.crest[1], palette.crest[2]);
    let crest_clip = clip_def("cp0", FOX_FLAME_CREST);
    let crest_rim = inner_top_rim("cr", FOX_FLAME_CREST, "#ffffff", 0.46, 1.3, None);
    let crest_out = subtle_contour_stroke(
        "cr",
        FOX_FLAME_CREST,
        palette.contour,
        0.08,
        0.24,
        0.7,
        None,
    );
    let body_grad = vgrad3("sw", palette.body[0], palette.body[1], palette.body[2]);
    let ribbon_grad = dgrad("rb", palette.ribbon[0], palette.ribbon[1]);
    let cheek_grad = dgrad("ch", palette.cheek[0], palette.cheek[1]);
    let body_clip = clip_def("cp1", FOX_MAIN);
    let body_rim = inner_top_rim("sw", FOX_MAIN, "#ffffff", 0.40, 1.4, None);
    let body_out = subtle_contour_stroke("sw", FOX_MAIN, palette.contour, 0.10, 0.28, 0.75, None);
    let contour = palette.contour;
    format!(
        r##"{crest_grad}{crest_clip}{orb_grad}{orb_clip}{body_grad}{ribbon_grad}{cheek_grad}{body_clip}{shadow}<path d="{FOX_FLAME_CREST}" fill="url(#cr)"/><g clip-path="url(#cp0)"><path d="{FOX_CREST_INNER}" fill="#ffffff" opacity="0.26"/><path d="{orb_path}" fill="{contour}" opacity="0.18" transform="translate(0.6 0.6)"/><path d="{FOX_MAIN}" fill="{contour}" opacity="0.20" transform="translate(-0.5 -0.4)"/></g>{crest_rim}{crest_out}<path d="{orb_path}" fill="url(#gb)"/>{orb_rim}<g clip-path="url(#gbc)"><path d="{FOX_MAIN}" fill="{contour}" opacity="0.26" transform="translate(0.4 0.7)"/></g><path d="{FOX_MAIN}" fill="url(#sw)"/><g clip-path="url(#cp1)"><path d="{FOX_RIBBON}" fill="url(#rb)" opacity="0.90"/><path d="{FOX_CHEEK_HI}" fill="url(#ch)" opacity="0.90"/></g>{body_rim}{body_out}"##
    )
}

fn firefox() -> String {
    let violet = Tones::app("violet");
    let orange = Tones::app("orange");
    let amber = Tones::app("amber");
    let pink = Tones::app("pink");
    fox_icon(&FoxPalette {
        globe: [&violet.light, &violet.base, &violet.deep, &violet.ink],
        globe_rim: "#ffffff",
        crest: [&amber.pale, &amber.fold, &amber.light],
        body: [&amber.light, &orange.light, &orange.base],
        ribbon: [&pink.light, &pink.base],
        cheek: [&amber.pale, &amber.fold],
        contour: &orange.deep,
    })
}

fn firefox_developer() -> String {
    let blue = Tones::app("blue");
    let teal = Tones::app("teal");
    fox_icon(&FoxPalette {
        globe: [&blue.light, &blue.base, &blue.deep, &blue.ink],
        globe_rim: "#ffffff",
        crest: [&teal.pale, &teal.fold, &teal.light],
        body: [&teal.light, &blue.light, &blue.base],
        ribbon: [&blue.base, &blue.deep],
        cheek: [&teal.pale, &teal.light],
        contour: &blue.ink,
    })
}

fn firefox_nightly() -> String {
    let violet = Tones::app("violet");
    let blue = Tones::app("blue");
    let teal = Tones::app("teal");
    let slate = Tones::app("slate");
    fox_icon(&FoxPalette {
        globe: [&violet.base, &violet.deep, &violet.ink, &slate.ink],
        globe_rim: &violet.pale,
        crest: [&teal.pale, &teal.fold, &teal.light],
        body: [&blue.light, &violet.light, &violet.base],
        ribbon: [&violet.base, &violet.deep],
        cheek: [&teal.pale, &teal.light],
        contour: &violet.ink,
    })
}

fn aperture_ring(sectors: [(&str, &str); 3], core: &Tones, contour: &str) -> String {
    let outer_r = 25.5_f64;
    let ring_r = 12.2_f64;
    let delta = (ring_r / outer_r).acos().to_degrees();
    let starts = [270.0_f64, 30.0, 150.0];
    let outer = circ(32.0, 32.0, outer_r);
    let core_d = circ(32.0, 32.0, 9.4);
    let mut defs = String::new();
    let mut fills = String::new();
    let mut seams = String::new();
    for (idx, (top, bot)) in sectors.iter().enumerate() {
        let a_prev = starts[(idx + 2) % 3];
        let a_curr = starts[idx];
        let p0 = on_circle(32.0, 32.0, ring_r, a_prev);
        let q0 = on_circle(32.0, 32.0, outer_r, a_prev + delta);
        let q1 = on_circle(32.0, 32.0, outer_r, a_curr + delta);
        let p1 = on_circle(32.0, 32.0, ring_r, a_curr);
        let gid = format!("ap{idx}");
        defs.push_str(&vgrad(&gid, top, bot));
        let sector = format!(
            "M{} {}L{} {}A{ro} {ro} 0 0 1 {} {}L{} {}A{ri} {ri} 0 0 0 {} {}Z",
            f2(p0.0),
            f2(p0.1),
            f2(q0.0),
            f2(q0.1),
            f2(q1.0),
            f2(q1.1),
            f2(p1.0),
            f2(p1.1),
            f2(p0.0),
            f2(p0.1),
            ro = f2(outer_r),
            ri = f2(ring_r),
        );
        let _ = write!(fills, r#"<path d="{sector}" fill="url(#{gid})"/>"#);
        let _ = write!(
            seams,
            r#"<path d="M{} {}L{} {}" fill="none" stroke="{contour}" stroke-opacity="0.16" stroke-width="0.8"/>"#,
            f2(p1.0),
            f2(p1.1),
            f2(q1.0),
            f2(q1.1),
        );
    }
    let shadow = ground(18.5);
    let outer_rim = inner_top_rim("ap", &outer, "#ffffff", 0.34, 1.5, None);
    let outer_out = subtle_contour_stroke("ap", &outer, contour, 0.10, 0.28, 0.75, None);
    let silver = silver_metal("sm");
    let core_g = globe_grad("cr", [&core.light, &core.base, &core.deep]);
    let core_rim = inner_top_rim("cr", &core_d, "#ffffff", 0.36, 1.2, None);
    let core_out = subtle_contour_stroke("cr", &core_d, &core.ink, 0.10, 0.26, 0.65, None);
    format!(
        r##"{defs}{silver}{core_g}{shadow}{fills}{seams}{outer_rim}{outer_out}<circle cx="32" cy="32.7" r="12.5" fill="{contour}" opacity="0.16"/><circle cx="32" cy="32" r="12.2" fill="url(#sm)"/><circle cx="32" cy="32" r="11.8" fill="none" stroke="#ffffff" stroke-opacity="0.45" stroke-width="0.7"/><path d="{core_d}" fill="url(#cr)"/>{core_rim}{core_out}"##
    )
}

fn chromium() -> String {
    let blue = Tones::app("blue");
    aperture_ring(
        [
            (&blue.base, &blue.deep),
            (&blue.pale, &blue.light),
            (&blue.light, &blue.base),
        ],
        &blue,
        &blue.ink,
    )
}

fn google_chrome() -> String {
    let pink = Tones::app("pink");
    let amber = Tones::app("amber");
    let green = Tones::app("green");
    let blue = Tones::app("blue");
    aperture_ring(
        [
            (&pink.light, &pink.base),
            (&amber.light, &amber.base),
            (&green.light, &green.base),
        ],
        &blue,
        gr::INK,
    )
}

const BRAVE_MANE: &[(f64, f64)] = &[
    (21.4, 7.0),
    (42.6, 7.0),
    (45.6, 10.8),
    (50.6, 10.2),
    (54.4, 14.4),
    (51.8, 18.6),
    (54.6, 23.0),
    (51.0, 35.8),
    (46.8, 47.4),
    (32.0, 56.8),
    (17.2, 47.4),
    (13.0, 35.8),
    (9.4, 23.0),
    (12.2, 18.6),
    (9.6, 14.4),
    (13.4, 10.2),
    (18.4, 10.8),
];

const BRAVE_FACE: &[(f64, f64)] = &[
    (32.0, 15.0),
    (42.6, 13.6),
    (49.6, 22.4),
    (48.2, 26.2),
    (42.0, 31.6),
    (44.4, 36.8),
    (42.6, 40.4),
    (38.6, 42.8),
    (32.0, 37.8),
    (25.4, 42.8),
    (21.4, 40.4),
    (19.6, 36.8),
    (22.0, 31.6),
    (15.8, 26.2),
    (14.4, 22.4),
    (21.4, 13.6),
];

const BRAVE_CHIN: &[(f64, f64)] = &[(32.0, 40.2), (40.0, 44.6), (32.0, 50.4), (24.0, 44.6)];

const BRAVE_EYE_LEFT: &str =
    "M18.4 20.8L24.4 20.6L29.2 23.0L28.0 32.0L25.4 31.6L27.4 25.4L23.2 23.6Z";
const BRAVE_EYE_RIGHT: &str =
    "M45.6 20.8L39.6 20.6L34.8 23.0L36.0 32.0L38.6 31.6L36.6 25.4L40.8 23.6Z";
const BRAVE_NOSE_LEFT: &str = "M25.4 31.6L32.0 32.4V38.0L27.2 34.8Z";
const BRAVE_NOSE_RIGHT: &str = "M38.6 31.6L32.0 32.4V38.0L36.8 34.8Z";

fn brave() -> String {
    let orange = Tones::app("orange");
    let amber = Tones::app("amber");
    let pink = Tones::app("pink");
    let shadow = ground(15.5);
    let mane = rounded_poly(BRAVE_MANE, 1.4);
    let face = rounded_poly(BRAVE_FACE, 1.7);
    let chin = rounded_poly(BRAVE_CHIN, 1.2);
    let shield_grad = vgrad3("bm", &orange.light, &orange.base, &orange.base);
    let face_grad = vgrad("bf", "#ffffff", &orange.pale);
    let eye_grad = vgrad("be", &orange.deep, &orange.base);
    let nose_grad = vgrad("bn", &orange.base, &orange.deep);
    let shield_clip = clip_def("cp1", &mane);
    let face_clip = clip_def("cp2", &face);
    let chin_clip = clip_def("cp3", &chin);
    let rim = inner_top_rim("bm", &mane, "#ffffff", 0.44, 1.5, None);
    let out = subtle_contour_stroke("bm", &mane, &orange.deep, 0.10, 0.30, 0.75, None);
    let (pale, fold, light, base, deep) = (
        &orange.pale,
        &orange.fold,
        &orange.light,
        &orange.base,
        &orange.deep,
    );
    let sun = &amber.light;
    let rose = &pink.base;
    format!(
        r##"{shield_grad}{face_grad}{eye_grad}{nose_grad}{shield_clip}{face_clip}{chin_clip}{shadow}<path d="{mane}" fill="url(#bm)"/><g clip-path="url(#cp1)"><path d="M9.6 14.4L21.4 7.0H42.6L54.4 14.4L44.8 18.8L32.0 14.8L19.2 18.8Z" fill="{light}" opacity="0.52"/><path d="M21.4 7.0H42.6L45.2 11.4L32.0 13.4L18.8 11.4Z" fill="{pale}" opacity="0.28"/><path d="M9.4 23.0L12.2 18.6L19.0 19.6L17.2 31.8L13.0 35.8Z" fill="{sun}" opacity="0.20"/><path d="M32 7H55V57H32Z" fill="{rose}" opacity="0.14"/><path d="M17.2 47.4L32.0 50.6L46.8 47.4L32.0 56.8Z" fill="{deep}" opacity="0.20"/></g><path d="{face}" fill="{deep}" opacity="0.26" transform="translate(0 1.2)"/><path d="{chin}" fill="{deep}" opacity="0.26" transform="translate(0 1.2)"/><path d="{face}" fill="url(#bf)"/><path d="{chin}" fill="url(#bf)"/><g clip-path="url(#cp2)"><path d="M32 13.2H50V43.5H32Z" fill="{light}" opacity="0.09"/><path d="M21.4 13.6L32.0 15.0L29.2 23.0L18.4 20.8Z" fill="#ffffff" opacity="0.60"/><path d="M14.4 22.4L23.2 23.6L26.8 30.8L15.8 26.2Z" fill="#ffffff" opacity="0.62"/><path d="M15.8 26.2L26.8 30.8L22.0 31.6Z" fill="{fold}" opacity="0.26"/><path d="M48.2 26.2L37.2 30.8L42.0 31.6Z" fill="{light}" opacity="0.24"/><path d="M29.2 23.0L32.0 21.8V32.4L27.8 31.2Z" fill="#ffffff" opacity="0.72"/><path d="M19.6 36.8L25.4 31.6L32.0 37.8L25.4 42.8L21.4 40.4Z" fill="#ffffff" opacity="0.34"/></g><g clip-path="url(#cp3)"><path d="M32 40H40.5V50.6H32Z" fill="{light}" opacity="0.14"/><path d="M24.0 44.6L32.0 40.2V45.4Z" fill="#ffffff" opacity="0.50"/></g><path d="{BRAVE_EYE_LEFT}" fill="url(#be)"/><path d="{BRAVE_EYE_RIGHT}" fill="url(#be)"/><path d="M27.4 25.4L29.2 23.0L28.0 32.0L25.4 31.6Z" fill="{light}" opacity="0.22"/><path d="{BRAVE_NOSE_LEFT}" fill="{base}"/><path d="{BRAVE_NOSE_RIGHT}" fill="url(#bn)"/><path d="M26.2 31.8L32.0 32.5L37.8 31.8L32.0 33.7Z" fill="{pale}" opacity="0.26"/>{rim}{out}"##
    )
}

fn vivaldi() -> String {
    const V_MARK: &str = concat!(
        "M17.74 22.69",
        "L28.94 45.69",
        "A3.42 3.42 0 0 0 35.06 45.69",
        "L45.67 22.74",
        "A3.8 3.8 0 1 0 38.46 21.86",
        "C39.30 26.59 36.8 34.6 32.8 34.6",
        "C31.0 34.6 30.34 33.02 29.46 31.22",
        "L23.86 19.71",
        "A3.42 3.42 0 0 0 17.74 22.69Z",
    );
    let pink = Tones::app("pink");
    let shadow = ground(18.5);
    let disc = sculpted_disc("bg", 25.5, [&pink.light, &pink.base, &pink.deep], &pink.ink);
    let v_grad = vgrad("vm", "#ffffff", &pink.pale);
    let ink = &pink.ink;
    format!(
        r#"{v_grad}{shadow}{disc}<circle cx="32" cy="32" r="21.4" fill="{ink}" opacity="0.10"/><path d="{V_MARK}" fill="{ink}" opacity="0.22" transform="translate(0 1.2)"/><path d="{V_MARK}" fill="url(#vm)"/>"#
    )
}

fn zen_browser() -> String {
    let orange = Tones::app("orange");
    let amber = Tones::app("amber");
    let shadow = ground(18.5);
    let base = sculpted_disc(
        "bg",
        25.5,
        ["#ffffff", &amber.page, &amber.fold],
        &orange.deep,
    );
    let rings = circ(32.0, 32.0, 21.0)
        + &circ(32.0, 32.0, 17.6)
        + &circ(32.0, 32.0, 14.6)
        + &circ(32.0, 32.0, 11.4)
        + &circ(32.0, 32.0, 8.4)
        + &circ(32.0, 32.0, 5.4);
    let ring_g = vgrad("zr", &orange.base, &orange.deep);
    let ink = &orange.ink;
    format!(
        r#"{ring_g}{shadow}{base}<path d="{rings}" fill="{ink}" fill-rule="evenodd" opacity="0.14" transform="translate(0 0.7)"/><path d="{rings}" fill="url(#zr)" fill-rule="evenodd"/>"#
    )
}

fn librewolf() -> String {
    const WOLF: &str = concat!(
        "M15.4 45.2",
        "C19.8 41.2 22.8 36.2 25.0 30.8",
        "C23.4 29.6 22.6 28.0 23.0 26.8",
        "C23.6 25.6 25.8 25.2 28.2 25.6",
        "C29.8 24.0 31.8 23.0 34.0 22.8",
        "C36.6 21.4 39.2 19.6 41.4 17.8",
        "C42.2 17.2 43.2 17.8 43.2 19.0",
        "C43.2 20.6 42.6 22.0 41.8 23.2",
        "L43.2 22.4",
        "C44.4 22.2 45.2 23.2 44.8 24.6",
        "C44.0 26.8 42.2 28.8 40.4 30.8",
        "C37.6 34.4 36.6 39.2 37.8 44.6",
        "C38.4 47.4 39.2 50.2 39.6 52.8",
        "L15.4 52.8Z",
    );
    const EYE: &str = "M31.6 25.6C32.8 24.4 34.4 24.0 35.4 24.4C34.8 25.8 33.4 26.4 31.6 25.6Z";
    let blue = Tones::app("blue");
    let shadow = ground(18.5);
    let disc = sculpted_disc("bg", 25.5, [&blue.light, &blue.base, &blue.deep], &blue.ink);
    let inner_clip = clip_def("cp1", &circ(32.0, 32.0, 20.4));
    let white_g = vgrad("lw", "#ffffff", &blue.pale);
    let ink = &blue.ink;
    let base = &blue.base;
    format!(
        r#"{inner_clip}{white_g}{shadow}{disc}<circle cx="32" cy="33.0" r="20.2" fill="none" stroke="{ink}" stroke-opacity="0.20" stroke-width="2.8"/><g clip-path="url(#cp1)"><path d="{WOLF}" fill="{ink}" opacity="0.20" transform="translate(0 1.2)"/><path d="{WOLF}" fill="url(#lw)"/><path d="{EYE}" fill="{base}"/></g><circle cx="32" cy="32" r="20.2" fill="none" stroke="url(#lw)" stroke-width="2.8"/>"#
    )
}

fn opera() -> String {
    let pink = Tones::app("pink");
    let shadow = ground(18.0);
    let outer = circ(32.0, 32.0, 25.5);
    let hole = ellipse_path(32.0, 32.0, 10.6, 16.2);
    let torus = format!("{outer}{hole}");
    let depth_outer = ellipse_path(36.2, 32.0, 16.2, 21.0);
    let depth_crescent = format!("{depth_outer}{hole}");
    let main_g = vgrad3("bg", &pink.light, &pink.base, &pink.deep);
    let inner_g = vgrad("g1", &pink.deep, &pink.ink);
    let clip = clip_def("cp1", &torus);
    let rim = inner_top_rim("bg", &outer, "#ffffff", 0.36, 1.5, None);
    let out = subtle_contour_stroke("bg", &outer, &pink.ink, 0.10, 0.28, 0.75, None);
    let hole_stroke = subtle_contour_stroke("hl", &hole, &pink.ink, 0.28, 0.12, 0.8, None);
    let pale = &pink.pale;
    format!(
        r#"{main_g}{inner_g}{clip}{shadow}<path d="{torus}" fill="url(#bg)" fill-rule="evenodd"/><g clip-path="url(#cp1)"><path d="{depth_crescent}" fill="url(#g1)" fill-rule="evenodd" opacity="0.62"/><path d="M18.6 18.0C14.2 25.6 14.2 38.4 18.6 46.0" fill="none" stroke="{pale}" stroke-opacity="0.34" stroke-width="2.2" stroke-linecap="round"/></g>{rim}{out}{hole_stroke}"#
    )
}

fn microsoft_edge() -> String {
    const BLUE_SPIRAL: &str = concat!(
        "M10.37 18.49",
        "A25.5 25.5 0 0 0 6.5 32.0",
        "A25.5 25.5 0 0 0 32.0 57.5",
        "A25.5 25.5 0 0 0 50.95 49.06",
        "C45.4 50.2 38.8 49.6 33.4 47.4",
        "C26.4 44.6 23.0 40.2 23.0 34.4",
        "C23.0 27.6 26.8 23.2 32.6 23.2",
        "C25.2 21.0 17.4 18.6 10.37 18.49Z",
    );
    const DEEP_BOWL: &str = concat!(
        "M12.0 42.0",
        "C19.5 46.5 32.0 49.0 51.2 48.4",
        "L50.8 57.5H12.0Z",
    );
    const UPPER_WAVE: &str = concat!(
        "M10.37 18.49",
        "A25.5 25.5 0 0 1 32.0 6.5",
        "A25.5 25.5 0 0 1 57.5 32.0",
        "A25.5 25.5 0 0 1 55.64 41.55",
        "C52.4 43.4 47.0 43.2 42.4 41.2",
        "C40.2 40.2 40.2 38.0 41.6 35.2",
        "C42.6 29.8 38.8 23.2 32.6 23.2",
        "C25.2 23.2 16.0 21.6 10.37 18.49Z",
    );
    const CREST_HI: &str = concat!(
        "M14.0 16.0",
        "C21.2 8.2 34.4 6.0 44.8 11.2",
        "C51.8 14.8 56.4 22.0 57.2 30.2",
        "C53.4 22.8 46.2 17.2 37.2 15.6",
        "C28.4 14.0 20.2 14.6 14.0 16.0Z",
    );
    let teal = Tones::app("teal");
    let blue = Tones::app("blue");
    let green = Tones::app("green");
    let shadow = ground(18.5);
    let blue_grad = dgrad("mb", &blue.light, &blue.deep);
    let bowl_grad = vgrad("md", &blue.deep, &blue.ink);
    let wave_grad = dgrad("mw", &green.light, &teal.base);
    let crest_grad = dgrad("mc", &green.pale, &teal.light);
    let blue_clip = clip_def("cpb", BLUE_SPIRAL);
    let wave_clip = clip_def("cpu", UPPER_WAVE);
    let blue_rim = inner_top_rim("eb", BLUE_SPIRAL, "#ffffff", 0.24, 1.3, None);
    let blue_out = subtle_contour_stroke("eb", BLUE_SPIRAL, &blue.ink, 0.10, 0.28, 0.75, None);
    let wave_rim = inner_top_rim("eu", UPPER_WAVE, "#ffffff", 0.38, 1.5, None);
    let wave_out = subtle_contour_stroke("eu", UPPER_WAVE, &teal.ink, 0.10, 0.26, 0.75, None);
    let ink = &blue.ink;
    format!(
        r#"{blue_grad}{bowl_grad}{wave_grad}{crest_grad}{blue_clip}{wave_clip}{shadow}<path d="{BLUE_SPIRAL}" fill="url(#mb)"/><g clip-path="url(#cpb)"><path d="{DEEP_BOWL}" fill="url(#md)" opacity="0.72"/><path d="{UPPER_WAVE}" fill="{ink}" opacity="0.26" transform="translate(0 1.4)"/></g>{blue_rim}{blue_out}<path d="{UPPER_WAVE}" fill="url(#mw)"/><g clip-path="url(#cpu)"><path d="{CREST_HI}" fill="url(#mc)" opacity="0.58"/></g>{wave_rim}{wave_out}"#
    )
}

fn tor() -> String {
    let violet = Tones::app("violet");
    let shadow = ground(18.5);
    let outer = circ(32.0, 32.0, 25.5);
    let base_g = globe_grad("bg", [&violet.base, &violet.deep, &violet.ink]);
    let half = rect(32.0, 6.0, 26.5, 52.0);
    let clip_half = clip_def("cp1", &half);
    let clip_disc = clip_def("cp2", &outer);
    let pale_g = vgrad("g1", &violet.pale, &violet.light);
    let deep_g = vgrad("g2", &violet.deep, &violet.ink);
    let core_g = vgrad("g3", "#ffffff", &violet.pale);
    let rim = inner_top_rim("bg", &outer, "#ffffff", 0.34, 1.5, None);
    let out = subtle_contour_stroke("bg", &outer, &violet.ink, 0.10, 0.28, 0.75, None);
    let ink = &violet.ink;
    format!(
        r#"{base_g}{clip_half}{clip_disc}{pale_g}{deep_g}{core_g}{shadow}<g clip-path="url(#cp2)"><path d="{outer}" fill="url(#bg)"/><g clip-path="url(#cp1)"><circle cx="32" cy="32" r="25.5" fill="url(#g1)"/><circle cx="32" cy="32" r="20.2" fill="url(#g2)"/><circle cx="32" cy="32" r="15.0" fill="url(#g1)"/><circle cx="32" cy="32" r="9.8" fill="url(#g2)"/><circle cx="32" cy="32" r="5.0" fill="url(#g3)"/></g><path d="M32 6.5V57.5" fill="none" stroke="{ink}" stroke-opacity="0.28" stroke-width="0.9"/></g>{rim}{out}"#
    )
}

fn mullvad_browser() -> String {
    const M_VERTS: &[(f64, f64)] = &[
        (15.0, 17.5),
        (21.6, 17.5),
        (32.0, 29.2),
        (42.4, 17.5),
        (49.0, 17.5),
        (49.0, 46.5),
        (42.4, 46.5),
        (42.4, 27.3),
        (32.0, 39.0),
        (21.6, 27.3),
        (21.6, 46.5),
        (15.0, 46.5),
    ];
    let amber = Tones::app("amber");
    let blue = Tones::app("blue");
    let slate = Tones::app("slate");
    let shadow = ground_shadow("s", 32.0, 58.6, 21.0, 2.0, 0.24);
    let tile = rr(6.0, 6.0, 52.0, 52.0, 12.0);
    let bg = vgrad3("bg", &slate.deep, &blue.ink, gr::INK);
    let rim = inner_top_rim("bg", &tile, &blue.pale, 0.30, 1.5, None);
    let out = subtle_contour_stroke("bg", &tile, gr::INK, 0.14, 0.34, 0.75, None);
    let m_mark = rounded_poly(M_VERTS, 0.8);
    let m_grad = vgrad3("mg", &amber.pale, &amber.light, &amber.base);
    let m_rim = inner_top_rim("mg", &m_mark, "#ffffff", 0.40, 1.2, None);
    let m_out = subtle_contour_stroke("mg", &m_mark, &amber.ink, 0.08, 0.26, 0.65, None);
    let ink = gr::INK;
    format!(
        r#"{bg}{m_grad}{shadow}<path d="{tile}" fill="url(#bg)"/>{rim}{out}<path d="{m_mark}" fill="{ink}" opacity="0.32" transform="translate(0 1.4)"/><path d="{m_mark}" fill="url(#mg)"/>{m_rim}{m_out}"#
    )
}

struct NeedleStyle<'a> {
    reach: f64,
    half_w: f64,
    ne_lit: &'a str,
    ne_shade: &'a str,
    sw_lit: &'a str,
    sw_shade: &'a str,
    shadow: &'a str,
    pin: &'a str,
}

fn diamond_needle(style: &NeedleStyle<'_>) -> String {
    let diag = std::f64::consts::FRAC_1_SQRT_2;
    let ne = (32.0 + style.reach * diag, 32.0 - style.reach * diag);
    let sw = (32.0 - style.reach * diag, 32.0 + style.reach * diag);
    let nw = (32.0 - style.half_w * diag, 32.0 - style.half_w * diag);
    let se = (32.0 + style.half_w * diag, 32.0 + style.half_w * diag);
    let full = format!(
        "M{} {}L{} {}L{} {}L{} {}Z",
        f2(ne.0),
        f2(ne.1),
        f2(se.0),
        f2(se.1),
        f2(sw.0),
        f2(sw.1),
        f2(nw.0),
        f2(nw.1),
    );
    let ne_left = format!(
        "M32 32L{} {}L{} {}Z",
        f2(nw.0),
        f2(nw.1),
        f2(ne.0),
        f2(ne.1)
    );
    let ne_right = format!(
        "M32 32L{} {}L{} {}Z",
        f2(ne.0),
        f2(ne.1),
        f2(se.0),
        f2(se.1)
    );
    let sw_left = format!(
        "M32 32L{} {}L{} {}Z",
        f2(sw.0),
        f2(sw.1),
        f2(nw.0),
        f2(nw.1)
    );
    let sw_right = format!(
        "M32 32L{} {}L{} {}Z",
        f2(se.0),
        f2(se.1),
        f2(sw.0),
        f2(sw.1)
    );
    let pin_g = silver_metal("np");
    let drop_col = style.shadow;
    let north_hi = style.ne_lit;
    let north_lo = style.ne_shade;
    let south_hi = style.sw_lit;
    let south_lo = style.sw_shade;
    let pin = style.pin;
    format!(
        r#"{pin_g}<path d="{full}" fill="{drop_col}" opacity="0.28" transform="translate(0 1.3)"/><path d="{ne_left}" fill="{north_hi}"/><path d="{ne_right}" fill="{north_lo}"/><path d="{sw_left}" fill="{south_hi}"/><path d="{sw_right}" fill="{south_lo}"/><circle cx="32" cy="32" r="2.7" fill="url(#np)"/><circle cx="32" cy="32" r="1.15" fill="{pin}"/>"#
    )
}

fn epiphany() -> String {
    let blue = Tones::app("blue");
    let pink = Tones::app("pink");
    let shadow = ground(18.5);
    let outer = circ(32.0, 32.0, 25.5);
    let bezel = silver_metal("sm")
        + &format!(r#"<path d="{outer}" fill="url(#sm)"/>"#)
        + &inner_top_rim("bg", &outer, "#ffffff", 0.48, 1.5, None)
        + &subtle_contour_stroke("bg", &outer, gr::INK, 0.12, 0.30, 0.75, None);
    let dial_g = globe_grad("dl", [&blue.light, &blue.base, &blue.deep]);
    let ticks = radial_ticks(16.0, 17.2, 19.2);
    let tick_el = line(&ticks, &blue.pale, 1.1, "round");
    let needle = diamond_needle(&NeedleStyle {
        reach: 16.2,
        half_w: 4.5,
        ne_lit: &pink.light,
        ne_shade: &pink.base,
        sw_lit: "#ffffff",
        sw_shade: gr::PAGE,
        shadow: &blue.ink,
        pin: gr::DEEP,
    });
    let ink = &blue.ink;
    format!(
        r#"{dial_g}{shadow}{bezel}<circle cx="32" cy="32" r="20.4" fill="url(#dl)"/><circle cx="32" cy="32" r="20.4" fill="none" stroke="{ink}" stroke-opacity="0.34" stroke-width="1.0"/><g opacity="0.62">{tick_el}</g>{needle}"#
    )
}

fn falkon() -> String {
    const BEAK: &str = "M43.4 20.8C47.6 20.4 51.0 22.6 52.0 26.8C49.6 25.2 46.6 24.8 43.4 25.4Z";
    const WING_BOT: &str =
        "M38.2 27.2C33.4 37.4 24.4 44.6 13.0 46.8C19.8 41.2 25.0 34.8 29.2 27.8Z";
    const WING_MID: &str =
        "M40.0 24.6C32.4 32.8 22.4 38.4 10.6 39.8C17.8 33.8 24.6 27.6 30.8 21.6Z";
    const HEAD_TOP: &str = concat!(
        "M11.6 31.4",
        "C18.6 24.8 26.8 19.6 35.8 17.8",
        "C39.6 17.0 42.6 18.2 44.6 20.8",
        "C44.8 22.6 44.4 24.2 43.6 25.4",
        "C40.4 25.6 37.6 26.8 34.4 28.4",
        "C26.8 31.2 19.0 32.4 11.6 31.4Z",
    );
    let violet = Tones::app("violet");
    let blue = Tones::app("blue");
    let amber = Tones::app("amber");
    let orange = Tones::app("orange");
    let shadow = ground(18.5);
    let outer = circ(32.0, 32.0, 25.5);
    let disc = sculpted_disc(
        "bg",
        25.5,
        [&blue.base, &violet.deep, &violet.ink],
        &violet.ink,
    );
    let clip = clip_def("cp1", &outer);
    let glow_g = dgrad("g1", &amber.light, &orange.base);
    let beak_g = vgrad("bk", &amber.pale, &amber.base);
    let w3_g = dgrad("w3", &amber.light, &amber.base);
    let w2_g = dgrad("w2", "#ffffff", &amber.pale);
    let w1_g = vgrad("w1", "#ffffff", &blue.pale);
    let wing_rim = inner_top_rim("fw", HEAD_TOP, "#ffffff", 0.44, 1.2, None);
    let ink = &violet.ink;
    format!(
        r##"{clip}{glow_g}{beak_g}{w3_g}{w2_g}{w1_g}{shadow}{disc}<g clip-path="url(#cp1)"><path d="M57.5 42.5Q36.0 38.0 15.0 56.5H57.5Z" fill="url(#g1)" opacity="0.28"/><path d="{WING_BOT}" fill="{ink}" opacity="0.26" transform="translate(0 1.4)"/><path d="{WING_BOT}" fill="url(#w3)"/><path d="{WING_MID}" fill="{ink}" opacity="0.24" transform="translate(0 1.4)"/><path d="{WING_MID}" fill="url(#w2)"/><path d="{BEAK}" fill="{ink}" opacity="0.26" transform="translate(0 1.2)"/><path d="{BEAK}" fill="url(#bk)"/><path d="{HEAD_TOP}" fill="{ink}" opacity="0.26" transform="translate(0 1.4)"/><path d="{HEAD_TOP}" fill="url(#w1)"/>{wing_rim}<path d="M37.4 20.8L41.6 21.5" fill="none" stroke="{ink}" stroke-opacity="0.72" stroke-width="0.9" stroke-linecap="round"/><circle cx="39.8" cy="22.0" r="1.45" fill="{ink}"/><circle cx="39.4" cy="21.6" r="0.45" fill="#ffffff"/></g>"##
    )
}

fn waterfox() -> String {
    const W_LEFT: &str = concat!(
        "M6.8 24.0",
        "C9.4 33.4 13.4 45.4 18.6 50.4",
        "C20.4 51.8 22.6 51.8 24.6 49.4",
        "C21.0 43.2 17.6 32.4 15.2 21.2",
        "A4.43 4.43 0 0 0 6.8 24.0Z",
    );
    const W_CENTER: &str = concat!(
        "M17.2 45.2",
        "C21.4 33.0 26.0 22.0 32.0 22.0",
        "C38.0 22.0 42.6 33.0 46.8 45.2",
        "C47.8 48.2 46.0 51.6 43.0 51.6",
        "C40.6 51.6 39.2 50.2 38.4 48.0",
        "C36.0 41.2 34.4 32.2 32.0 32.2",
        "C29.6 32.2 28.0 41.2 25.6 48.0",
        "C24.8 50.2 23.4 51.6 21.0 51.6",
        "C18.0 51.6 16.2 48.2 17.2 45.2Z",
    );
    const W_RIGHT: &str = concat!(
        "M57.2 24.0",
        "A4.43 4.43 0 0 0 48.8 21.2",
        "C46.4 32.4 43.0 43.2 39.4 49.4",
        "C41.4 51.8 43.6 51.8 45.4 50.4",
        "C50.6 45.4 54.6 33.4 57.2 24.0Z",
    );
    const W_DROPS: &str = concat!(
        "M32.0 11.4C34.4 14.4 35.0 16.4 34.4 18.0C33.8 19.2 30.2 19.2 29.6 18.0C29.0 16.4 29.6 14.4 32.0 11.4Z",
        "M22.2 14.4C24.8 15.8 26.2 17.6 25.8 19.2C25.4 20.6 22.8 21.0 21.8 19.8C20.8 18.4 21.0 16.4 22.2 14.4Z",
        "M41.8 14.4C43.0 16.4 43.2 18.4 42.2 19.8C41.2 21.0 38.6 20.6 38.2 19.2C37.8 17.6 39.2 15.8 41.8 14.4Z",
    );
    let teal = Tones::app("teal");
    let blue = Tones::app("blue");
    let violet = Tones::app("violet");
    let shadow = ground_shadow("s", 32.0, 54.4, 21.0, 2.0, 0.20);
    let left_g = dgrad("wl", &teal.light, &blue.base);
    let center_g = vgrad("wc", &blue.base, &blue.deep);
    let right_g = dgrad("wr", &violet.light, &blue.base);
    let drop_g = vgrad("wd", &teal.light, &blue.light);
    let clip_center = clip_def("cp1", W_CENTER);
    let c_rim = inner_top_rim("wc", W_CENTER, "#ffffff", 0.34, 1.3, None);
    let c_out = subtle_contour_stroke("wc", W_CENTER, &blue.ink, 0.10, 0.28, 0.75, None);
    let l_rim = inner_top_rim("wl", W_LEFT, "#ffffff", 0.38, 1.3, None);
    let l_out = subtle_contour_stroke("wl", W_LEFT, &blue.ink, 0.10, 0.28, 0.75, None);
    let r_rim = inner_top_rim("wr", W_RIGHT, "#ffffff", 0.38, 1.3, None);
    let r_out = subtle_contour_stroke("wr", W_RIGHT, &blue.ink, 0.10, 0.28, 0.75, None);
    let d_out = subtle_contour_stroke("wd", W_DROPS, &blue.ink, 0.08, 0.24, 0.65, None);
    let ink = &blue.ink;
    format!(
        r##"{left_g}{center_g}{right_g}{drop_g}{clip_center}{shadow}<path d="{W_CENTER}" fill="url(#wc)"/><g clip-path="url(#cp1)"><path d="{W_LEFT}" fill="{ink}" opacity="0.28" transform="translate(1.2 -0.6)"/><path d="{W_RIGHT}" fill="{ink}" opacity="0.28" transform="translate(-1.2 -0.6)"/></g>{c_rim}{c_out}<path d="{W_LEFT}" fill="url(#wl)"/>{l_rim}{l_out}<path d="{W_RIGHT}" fill="url(#wr)"/>{r_rim}{r_out}<path d="{W_DROPS}" fill="{ink}" opacity="0.16" transform="translate(0 0.8)"/><path d="{W_DROPS}" fill="url(#wd)"/>{d_out}<circle cx="31.5" cy="16.4" r="0.7" fill="#ffffff" opacity="0.72"/><circle cx="23.2" cy="18.2" r="0.65" fill="#ffffff" opacity="0.72"/><circle cx="40.8" cy="18.2" r="0.65" fill="#ffffff" opacity="0.72"/>"##
    )
}

fn qutebrowser() -> String {
    const CONTINENTS: &str = concat!(
        "M10.0 21.0C14.0 15.0 21.0 11.0 27.5 11.5C28.5 14.5 25.5 18.0 22.0 20.5",
        "C19.5 22.5 21.0 26.0 18.0 28.5C14.5 31.0 9.5 27.0 10.0 21.0Z",
        "M37.0 10.5C44.5 11.5 52.5 17.5 54.5 26.5C51.5 29.0 47.0 28.0 44.5 25.0",
        "C42.0 22.0 43.0 18.5 40.0 16.5C37.5 14.8 35.5 12.5 37.0 10.5Z",
        "M39.0 40.0C44.5 37.5 51.5 39.5 53.5 44.5C50.0 51.0 42.5 55.5 35.0 55.8",
        "C33.5 51.5 36.5 47.5 36.5 44.0C36.5 42.0 37.2 40.8 39.0 40.0Z",
    );
    let blue = Tones::app("blue");
    let shadow = ground(18.5);
    let outer = circ(32.0, 32.0, 25.5);
    let clip = clip_def("cp1", &outer);
    let disc = sculpted_disc(
        "bg",
        25.5,
        [&blue.pale, &blue.light, &blue.base],
        &blue.deep,
    );
    let mono_grad = format!(
        r#"<defs><linearGradient id="qb" gradientUnits="userSpaceOnUse" x1="32" y1="15.8" x2="32" y2="48.2"><stop offset="0%" stop-color="{}"/><stop offset="100%" stop-color="{}"/></linearGradient></defs>"#,
        blue.deep, blue.ink,
    );
    let upper_ring = circ(22.0, 26.0, 9.0) + &circ(22.0, 26.0, 4.4);
    let upper_stem = rr(26.4, 17.0, 4.6, 31.2, 2.2);
    let lower_ring = circ(42.0, 38.0, 9.0) + &circ(42.0, 38.0, 4.4);
    let lower_stem = rr(33.0, 15.8, 4.6, 31.2, 2.2);
    let ink = &blue.ink;
    format!(
        r##"{clip}{mono_grad}{shadow}{disc}<g clip-path="url(#cp1)"><path d="{CONTINENTS}" fill="#ffffff" opacity="0.34"/></g><g opacity="0.22" transform="translate(0 1.2)"><path d="{upper_ring}" fill="{ink}" fill-rule="evenodd"/><path d="{upper_stem}" fill="{ink}"/><path d="{lower_ring}" fill="{ink}" fill-rule="evenodd"/><path d="{lower_stem}" fill="{ink}"/></g><path d="{upper_ring}" fill="url(#qb)" fill-rule="evenodd"/><path d="{upper_stem}" fill="url(#qb)"/><path d="{lower_ring}" fill="url(#qb)" fill-rule="evenodd"/><path d="{lower_stem}" fill="url(#qb)"/>"##
    )
}

fn floorp() -> String {
    const F_STEM: &str = "M22.2 19.2Q22.2 17.0 24.4 17.0H29.4V44.0L24.0 47.0Q22.2 47.8 22.2 45.8Z";
    const F_MID: &str = "M22.2 29.0H40.6Q42.2 29.0 41.4 30.4L39.0 34.6Q38.3 35.8 36.8 35.8H22.2Z";
    const F_TOP: &str = "M24.4 17.0H44.6Q46.2 17.0 45.4 18.4L43.0 22.8Q42.3 24.0 40.8 24.0H22.2V19.2Q22.2 17.0 24.4 17.0Z";
    let blue = Tones::app("blue");
    let teal = Tones::app("teal");
    let shadow = ground(18.5);
    let disc = sculpted_disc(
        "bg",
        25.5,
        [&teal.light, &blue.light, &blue.base],
        &blue.ink,
    );
    let stem_g = vgrad("fs", "#ffffff", &blue.pale);
    let bar_g = dgrad("ft", "#ffffff", &teal.pale);
    let ink = &blue.ink;
    format!(
        r#"{stem_g}{bar_g}{shadow}{disc}<g fill="{ink}" opacity="0.22" transform="translate(0 1.3)"><path d="{F_STEM}"/><path d="{F_MID}"/><path d="{F_TOP}"/></g><path d="{F_STEM}" fill="url(#fs)"/><path d="{F_MID}" fill="url(#bar)"/><path d="{F_TOP}" fill="url(#bar)"/>"#
    )
    .replace("url(#bar)", "url(#ft)")
}

fn thorium() -> String {
    let blue = Tones::app("blue");
    let teal = Tones::app("teal");
    let shadow = ground(18.5);
    let outer = circ(32.0, 32.0, 25.5);
    let shell = dark_metal("dm")
        + &format!(r#"<path d="{outer}" fill="url(#dm)"/>"#)
        + &inner_top_rim("bg", &outer, gr::HI, 0.34, 1.5, None)
        + &subtle_contour_stroke("bg", &outer, gr::INK, 0.14, 0.34, 0.75, None);
    let orbit = ellipse_path(32.0, 32.0, 18.4, 7.2);
    let core_g = globe_grad("cr", ["#ffffff", &teal.light, &blue.base]);
    let halo = format!(
        r#"<defs><radialGradient id="hl" cx="50%" cy="50%" r="50%"><stop offset="0%" stop-color="{tl}" stop-opacity="0.46"/><stop offset="100%" stop-color="{tl}" stop-opacity="0"/></radialGradient></defs>"#,
        tl = teal.light,
    );
    let ink = gr::INK;
    let hi = gr::LIGHT;
    let blue_light = &blue.light;
    let teal_light = &teal.light;
    let blue_pale = &blue.pale;
    let teal_pale = &teal.pale;
    format!(
        r#"{core_g}{halo}{shadow}{shell}<circle cx="32" cy="32" r="21.6" fill="{ink}"/><circle cx="32" cy="32" r="21.6" fill="none" stroke="{hi}" stroke-opacity="0.26" stroke-width="0.8"/><path d="{orbit}" fill="none" stroke="{blue_light}" stroke-opacity="0.88" stroke-width="2.0"/><path d="{orbit}" fill="none" stroke="{teal_light}" stroke-opacity="0.88" stroke-width="2.0" transform="rotate(60 32 32)"/><path d="{orbit}" fill="none" stroke="{blue_pale}" stroke-opacity="0.84" stroke-width="2.0" transform="rotate(120 32 32)"/><circle cx="50.4" cy="32" r="2.1" fill="{teal_pale}"/><circle cx="22.8" cy="16.1" r="2.1" fill="{blue_pale}"/><circle cx="22.8" cy="47.9" r="2.1" fill="{teal_pale}"/><circle cx="32" cy="32" r="9.4" fill="url(#hl)"/><circle cx="32" cy="32" r="5.4" fill="url(#cr)"/>"#
    )
}

fn midori() -> String {
    let green = Tones::app("green");
    let orange = Tones::app("orange");
    let pink = Tones::app("pink");
    let shadow = ground(18.5);
    let disc = sculpted_disc(
        "bg",
        25.5,
        [&green.light, &green.base, &green.deep],
        &green.ink,
    );
    let needle = diamond_needle(&NeedleStyle {
        reach: 20.5,
        half_w: 4.6,
        ne_lit: &orange.light,
        ne_shade: &pink.base,
        sw_lit: "#ffffff",
        sw_shade: gr::PAGE,
        shadow: &green.ink,
        pin: gr::DEEP,
    });
    format!("{shadow}{disc}{needle}")
}

fn ladybird() -> String {
    let pink = Tones::app("pink");
    let shadow = ground(18.0);
    let outer = circ(32.0, 32.0, 25.5);
    let clip = clip_def("cp1", &outer);
    let shell_g = globe_grad("bg", [&pink.light, &pink.base, &pink.deep]);
    let head_g = dark_metal("dm");
    let head = "M6 6H58V18.6Q32 23.2 6 18.6Z";
    let rim = inner_top_rim("bg", &outer, "#ffffff", 0.34, 1.5, None);
    let out = subtle_contour_stroke("bg", &outer, gr::INK, 0.12, 0.30, 0.75, None);
    let ink = gr::INK;
    let hi = gr::HI;
    let pale = &pink.pale;
    format!(
        r#"{shell_g}{head_g}{clip}{shadow}<g clip-path="url(#cp1)"><path d="{outer}" fill="url(#bg)"/><path d="{head}" fill="url(#dm)"/><circle cx="24.6" cy="14.0" r="2.0" fill="{hi}" opacity="0.78"/><circle cx="39.4" cy="14.0" r="2.0" fill="{hi}" opacity="0.78"/><path d="M32 20.4V58" fill="none" stroke="{ink}" stroke-width="2.1"/><path d="M33.2 21.0V57" fill="none" stroke="{pale}" stroke-opacity="0.34" stroke-width="0.7"/><circle cx="20.4" cy="29.6" r="4.2" fill="{ink}"/><circle cx="43.6" cy="29.6" r="4.2" fill="{ink}"/><circle cx="15.4" cy="42.2" r="3.8" fill="{ink}"/><circle cx="48.6" cy="42.2" r="3.8" fill="{ink}"/><circle cx="24.8" cy="48.2" r="3.2" fill="{ink}"/><circle cx="39.2" cy="48.2" r="3.2" fill="{ink}"/></g>{rim}{out}"#
    )
}

fn internet_web_browser() -> String {
    let blue = Tones::app("blue");
    let teal = Tones::app("teal");
    let shadow = ground(18.5);
    let outer = circ(32.0, 32.0, 25.5);
    let clip = clip_def("cp1", &outer);
    let disc = sculpted_disc("bg", 25.5, [&teal.light, &blue.base, &blue.deep], &blue.ink);
    let meridian_in = ellipse_path(32.0, 32.0, 11.4, 25.5);
    let meridian_out = ellipse_path(32.0, 32.0, 20.6, 25.5);
    let grid = "M32 6.5V57.5M6.5 32H57.5M10.2 19.6Q32 24.4 53.8 19.6M10.2 44.4Q32 39.6 53.8 44.4";
    let grid_el = line(grid, &teal.pale, 1.0, "round");
    let needle = diamond_needle(&NeedleStyle {
        reach: 18.2,
        half_w: 4.8,
        ne_lit: "#ffffff",
        ne_shade: gr::PAGE,
        sw_lit: gr::LIGHT,
        sw_shade: gr::BASE,
        shadow: &blue.ink,
        pin: &blue.ink,
    });
    let pale = &teal.pale;
    format!(
        r#"{clip}{shadow}{disc}<g clip-path="url(#cp1)" opacity="0.30"><path d="{meridian_in}" fill="none" stroke="{pale}" stroke-width="1.0"/><path d="{meridian_out}" fill="none" stroke="{pale}" stroke-width="1.0"/>{grid_el}</g>{needle}"#
    )
}
