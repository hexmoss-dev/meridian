//! Free sculpted security, password manager, VPN, virtualization, remote
//! desktop, transfer, and system utility silhouettes with Linux desktop,
//! Flatpak, RPM, Arch, and `AppImage` symlink aliases.

use std::fmt::Write as _;

use super::{AliasGroup, AppIcon, dark_metal, dgrad, satin_shape, silver_metal, vgrad, vgrad3};
use crate::{
    draw::{
        circ, f2, ground_shadow, inner_top_rim, involute_gear, line, rect, rr,
        subtle_contour_stroke,
    },
    marks::{arc_band, capsule, on_circle, rounded_poly},
    tones::{Tones, graphite as gr},
};

/// Symlink aliases mapping desktop, Flatpak, RPM, Arch, and `AppImage` icon
/// names to canonical security and system tool icons.
pub const LINKS: &[AliasGroup] = &[
    (
        "bitwarden",
        &["com.bitwarden.desktop", "appimagekit-bitwarden"],
    ),
    (
        "keepassxc",
        &[
            "org.keepassxc.KeePassXC",
            "appimagekit-org.keepassxc.KeePassXC",
        ],
    ),
    ("org.gnome.PasswordSafe", &["org.gnome.World.Secrets"]),
    ("1password", &["appimagekit-1password"]),
    ("gnome-twofactorauth", &["com.belmoussaoui.Authenticator"]),
    ("proton-vpn-logo", &["com.protonvpn.www", "protonvpn-logo"]),
    ("mullvad-vpn", &["mullvad-vpn-app"]),
    ("tailscale", &["tailscale-systray"]),
    ("kleopatra", &["org.kde.kleopatra"]),
    ("veracrypt", &["veracrypt.xpm"]),
    ("yubioath", &["com.yubico.yubioath"]),
    (
        "firewall-config",
        &["network-firewall", "preferences-system-firewall"],
    ),
    ("clamav", &["com.gitlab.davem.ClamTk", "clamtk"]),
    (
        "virtualbox",
        &["VBox", "virtualbox-ose", "indicator-virtual-box"],
    ),
    ("virt-manager", &["org.virt_manager.virt-manager"]),
    ("gnome-boxes", &["org.gnome.Boxes"]),
    (
        "qemu",
        &[
            "qemu-system-x86_64",
            "qemu-system-aarch64",
            "qemu-system-arm",
            "qemu-system-i386",
        ],
    ),
    ("remmina", &["org.remmina.Remmina"]),
    ("rustdesk", &["com.rustdesk.RustDesk"]),
    ("anydesk", &["com.anydesk.Anydesk", "AnyDesk"]),
    ("deskflow", &["org.deskflow.deskflow"]),
    ("qbittorrent", &["org.qbittorrent.qBittorrent"]),
    (
        "transmission",
        &[
            "com.transmissionbt.Transmission",
            "transmission-gtk",
            "transmission-qt",
        ],
    ),
    ("deluge", &["org.deluge_torrent.deluge"]),
    ("filezilla", &["org.filezillaproject.Filezilla"]),
    ("localsend_app", &["org.localsend.localsend_app"]),
    (
        "kdeconnect",
        &[
            "org.gnome.Shell.Extensions.GSConnect",
            "com.github.bajoja.indicator-kdeconnect",
            "preferences-kde-connect",
        ],
    ),
    ("cpu-x", &["io.github.thetumultuousunicornofdarkness.cpu-x"]),
    ("lact", &["io.github.ilya_zlobintsev.LACT", "LACT"]),
    ("peazip", &["io.github.peazip.PeaZip", "PeaZip"]),
];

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
    fn load() -> Self {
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

/// Returns the 37 canonical security, VPN, virtualization, remote desktop,
/// transfer, and system utility icons.
pub fn icons() -> Vec<AppIcon> {
    let p = Palette::load();
    vec![
        ("bitwarden", bitwarden(&p)),
        ("keepassxc", keepassxc(&p)),
        ("org.gnome.PasswordSafe", password_safe(&p)),
        ("1password", one_password(&p)),
        ("gnome-twofactorauth", two_factor_auth(&p)),
        ("proton-vpn-logo", proton_vpn(&p)),
        ("mullvad-vpn", mullvad_vpn(&p)),
        ("tailscale", tailscale()),
        ("wireguard", wireguard(&p)),
        ("kleopatra", kleopatra(&p)),
        ("veracrypt", veracrypt(&p)),
        ("yubioath", yubioath(&p)),
        ("firewall-config", firewall_config(&p)),
        ("clamav", clamav(&p)),
        ("com.github.tchx84.Flatseal", flatseal(&p)),
        ("io.github.flattool.Warehouse", warehouse(&p)),
        ("timeshift", timeshift(&p)),
        ("virtualbox", virtualbox(&p)),
        ("virt-manager", virt_manager(&p)),
        ("gnome-boxes", gnome_boxes(&p)),
        ("qemu", qemu(&p)),
        ("waydroid", waydroid(&p)),
        ("remmina", remmina(&p)),
        ("rustdesk", rustdesk(&p)),
        ("anydesk", anydesk(&p)),
        ("deskflow", deskflow(&p)),
        ("qbittorrent", qbittorrent(&p)),
        ("transmission", transmission(&p)),
        ("deluge", deluge(&p)),
        ("filezilla", filezilla(&p)),
        ("localsend_app", localsend(&p)),
        ("kdeconnect", kdeconnect(&p)),
        ("it.mijorus.gearlever", gearlever(&p)),
        ("cpu-x", cpu_x(&p)),
        ("computerjanitor", computer_janitor(&p)),
        ("lact", lact(&p)),
        ("peazip", peazip(&p)),
    ]
}

fn ground(cy: f64, rx: f64) -> String {
    ground_shadow("s", 32.0, cy, rx, 2.0, 0.22)
}

fn clip_def(id: &str, path_d: &str) -> String {
    format!(r#"<defs><clipPath id="{id}"><path d="{path_d}"/></clipPath></defs>"#)
}

fn radial_grad(id: &str, stops: [&str; 3]) -> String {
    let [c0, c1, c2] = stops;
    format!(
        r#"<defs><radialGradient id="{id}" cx="36%" cy="28%" r="70%"><stop offset="0%" stop-color="{c0}"/><stop offset="56%" stop-color="{c1}"/><stop offset="100%" stop-color="{c2}"/></radialGradient></defs>"#
    )
}

fn sculpted_disc(id: &str, r: f64, stops: [&str; 3], contour: &str) -> String {
    let disc = circ(32.0, 32.0, r);
    radial_grad(id, stops)
        + &format!(r#"<path d="{disc}" fill="url(#{id})"/>"#)
        + &inner_top_rim(id, &disc, "#ffffff", 0.34, 1.5, None)
        + &subtle_contour_stroke(id, &disc, contour, 0.10, 0.28, 0.75, None)
}

fn sculpted_metal(id: &str, path_d: &str, dark: bool) -> String {
    let grad = if dark {
        dark_metal(id)
    } else {
        silver_metal(id)
    };
    let rim_col = if dark { gr::HI } else { "#ffffff" };
    let rim_op = if dark { 0.34 } else { 0.46 };
    grad + &format!(r#"<path d="{path_d}" fill="url(#{id})"/>"#)
        + &inner_top_rim(id, path_d, rim_col, rim_op, 1.5, None)
        + &subtle_contour_stroke(id, path_d, gr::INK, 0.12, 0.30, 0.75, None)
}

fn heater_shield(left: f64, right: f64, top: f64, shoulder_y: f64, bottom: f64) -> String {
    let cx = f64::midpoint(left, right);
    let half_w = (right - left) * 0.5;
    let cr = (half_w * 0.24).min(4.2);
    let curve_y = shoulder_y + (bottom - shoulder_y) * 0.52;
    let ctrl_in = half_w * 0.36;
    format!(
        "M{} {}H{}Q{} {} {} {}V{}C{} {} {} {} {} {}C{} {} {} {} {} {}V{}Q{} {} {} {}Z",
        f2(left + cr),
        f2(top),
        f2(right - cr),
        f2(right),
        f2(top),
        f2(right),
        f2(top + cr),
        f2(shoulder_y),
        f2(right),
        f2(curve_y),
        f2(cx + ctrl_in),
        f2(bottom - 3.0),
        f2(cx),
        f2(bottom),
        f2(cx - ctrl_in),
        f2(bottom - 3.0),
        f2(left),
        f2(curve_y),
        f2(left),
        f2(shoulder_y),
        f2(top + cr),
        f2(left),
        f2(top),
        f2(left + cr),
        f2(top),
    )
}

fn iso_cube_faces(cx: f64, cy: f64, radius: f64) -> (String, String, String, String) {
    let pts: Vec<(f64, f64)> = (0..6)
        .map(|idx| on_circle(cx, cy, radius, -90.0 + f64::from(idx) * 60.0))
        .collect();
    let outline = rounded_poly(&pts, 1.2);
    let face = |a: (f64, f64), b: (f64, f64), c: (f64, f64)| {
        format!(
            "M{} {}L{} {}L{} {}L{} {}Z",
            f2(cx),
            f2(cy),
            f2(a.0),
            f2(a.1),
            f2(b.0),
            f2(b.1),
            f2(c.0),
            f2(c.1),
        )
    };
    let top = face(pts[5], pts[0], pts[1]);
    let left = face(pts[3], pts[4], pts[5]);
    let right = face(pts[1], pts[2], pts[3]);
    (outline, top, left, right)
}

fn radial_ticks(cx: f64, cy: f64, inner: f64, outer: f64, count: u32) -> String {
    let step = 360.0 / f64::from(count);
    let mut path = String::new();
    for idx in 0..count {
        let deg = f64::from(idx) * step;
        let start = on_circle(cx, cy, inner, deg);
        let end = on_circle(cx, cy, outer, deg);
        let _ = write!(
            path,
            "M{} {}L{} {}",
            f2(start.0),
            f2(start.1),
            f2(end.0),
            f2(end.1)
        );
    }
    path
}

fn vertical_key(cx: f64, bow_y: f64, bow_r: f64, tip_y: f64) -> String {
    let hole_r = bow_r * 0.44;
    let bow = circ(cx, bow_y, bow_r) + &circ(cx, bow_y, hole_r);
    let shaft_w = (bow_r * 0.56).max(3.6);
    let shaft_top = bow_y + bow_r - 1.4;
    let shaft = rr(
        cx - shaft_w * 0.5,
        shaft_top,
        shaft_w,
        tip_y - shaft_top,
        shaft_w * 0.45,
    );
    let upper_tooth = rr(cx + shaft_w * 0.2, tip_y - 10.2, bow_r * 0.72, 3.0, 1.2);
    let lower_tooth = rr(cx + shaft_w * 0.2, tip_y - 5.2, bow_r * 0.54, 3.0, 1.2);
    format!("{bow}{shaft}{upper_tooth}{lower_tooth}")
}

fn bitwarden(p: &Palette) -> String {
    let b = &p.blue;
    let shadow = ground(58.2, 13.5);
    let outer = heater_shield(12.6, 51.4, 6.6, 29.0, 57.4);
    let border = heater_shield(16.0, 48.0, 10.2, 29.0, 53.2);
    let cavity = heater_shield(19.0, 45.0, 13.2, 29.0, 49.6);
    let left_half = rect(12.0, 6.0, 20.0, 52.0);
    let right_half = rect(32.0, 6.0, 20.0, 52.0);
    let shell = satin_shape("bw", &outer, &b.light, &b.deep, &b.ink);
    let defs = silver_metal("sm")
        + &vgrad("bwl", "#ffffff", &b.pale)
        + &vgrad("bwr", &b.base, &b.deep)
        + &clip_def("bwc", &cavity);
    let ink = &b.ink;
    format!(
        r#"{defs}{shadow}{shell}<path d="{border}" fill="{ink}" opacity="0.20" transform="translate(0 0.8)"/><path d="{border}" fill="url(#sm)"/><g clip-path="url(#bwc)"><path d="{left_half}" fill="url(#bwl)"/><path d="{right_half}" fill="url(#bwr)"/><path d="M32 12V51" fill="none" stroke="{ink}" stroke-opacity="0.22" stroke-width="0.9"/></g>"#
    )
}

fn keepassxc(p: &Palette) -> String {
    let g = &p.green;
    let shadow = ground(58.2, 18.5);
    let disc = sculpted_disc("kp", 25.5, [&g.light, &g.base, &g.deep], &g.ink);
    let key = vertical_key(32.0, 22.2, 8.2, 48.6);
    let defs = vgrad("kpr", &g.deep, &g.ink) + &silver_metal("sm");
    let ink = &g.ink;
    let pale = &g.pale;
    format!(
        r#"{defs}{shadow}{disc}<circle cx="32" cy="32" r="20.6" fill="url(#kpr)" opacity="0.52"/><circle cx="32" cy="32" r="20.6" fill="none" stroke="{pale}" stroke-opacity="0.28" stroke-width="0.9"/><path d="{key}" fill="{ink}" fill-rule="evenodd" opacity="0.26" transform="translate(0 1.2)"/><path d="{key}" fill="url(#sm)" fill-rule="evenodd"/><path d="M32 31.6V45.4" fill="none" stroke="{gr_deep}" stroke-opacity="0.45" stroke-width="1.0" stroke-linecap="round"/>"#,
        gr_deep = gr::DEEP,
    )
}

fn password_safe(p: &Palette) -> String {
    let g = &p.green;
    let shadow = ground(58.2, 20.0);
    let top_hinge = rr(6.5, 14.8, 5.2, 8.8, 2.2);
    let bot_hinge = rr(6.5, 40.4, 5.2, 8.8, 2.2);
    let latch = rr(52.4, 27.4, 5.1, 9.2, 2.2);
    let door = rr(8.8, 6.5, 46.4, 51.0, 9.2);
    let inset = rr(13.4, 11.2, 37.2, 41.6, 5.8);
    let ticks = radial_ticks(32.0, 32.0, 8.6, 11.2, 12);
    let spokes = radial_ticks(32.0, 32.0, 2.2, 5.8, 3);
    let defs = dark_metal("dm") + &silver_metal("kb") + &vgrad("led", &g.light, &g.base);
    let shell = sculpted_metal("ps", &door, false);
    let tick_el = line(&ticks, gr::PAGE, 1.0, "round");
    let spoke_el = line(&spokes, gr::DEEP, 1.4, "round");
    let ink = gr::INK;
    format!(
        r##"{defs}{shadow}<path d="{top_hinge}{bot_hinge}{latch}" fill="url(#dm)"/>{shell}<path d="{inset}" fill="url(#dm)" opacity="0.88"/><path d="{inset}" fill="none" stroke="#ffffff" stroke-opacity="0.25" stroke-width="0.8"/><circle cx="32" cy="32.8" r="14.2" fill="{ink}" opacity="0.28"/><circle cx="32" cy="32" r="14.2" fill="url(#kb)"/><circle cx="32" cy="32" r="11.8" fill="{ink}"/><g opacity="0.72">{tick_el}</g><circle cx="32" cy="32" r="6.8" fill="url(#kb)"/>{spoke_el}<circle cx="32" cy="32" r="2.2" fill="{ink}"/><circle cx="44.8" cy="16.6" r="3.2" fill="{ink}" opacity="0.35"/><circle cx="44.8" cy="16.6" r="2.4" fill="url(#led)"/><circle cx="44.0" cy="15.8" r="0.8" fill="#ffffff" opacity="0.82"/>"##
    )
}

fn one_password(p: &Palette) -> String {
    let b = &p.blue;
    let shadow = ground(58.2, 18.5);
    let outer = circ(32.0, 32.0, 25.5);
    let ring = circ(32.0, 32.0, 19.8) + &circ(32.0, 32.0, 13.4);
    let ticks = radial_ticks(32.0, 32.0, 15.2, 18.4, 4);
    let keyhole = concat!(
        "M29.0 24.5A3.0 3.0 0 0 1 35.0 24.5V28.6L33.4 30.0V34.0",
        "L35.0 35.4V39.5A3.0 3.0 0 0 1 29.0 39.5Z",
    );
    let defs = vgrad("opw", "#ffffff", gr::PAGE)
        + &vgrad("opb", &b.light, &b.base)
        + &vgrad("opi", "#ffffff", gr::HI)
        + &vgrad("opk", gr::MID_DARK, gr::INK);
    let rim = inner_top_rim("op", &outer, "#ffffff", 0.50, 1.5, None);
    let contour = subtle_contour_stroke("op", &outer, gr::DEEP, 0.10, 0.28, 0.75, None);
    let tick_el = line(&ticks, "#ffffff", 1.4, "round");
    let b_ink = &b.ink;
    let gr_ink = gr::INK;
    let hi = gr::HI;
    format!(
        r#"{defs}{shadow}<path d="{outer}" fill="url(#opw)"/>{rim}{contour}<path d="{ring}" fill="url(#opb)" fill-rule="evenodd"/><circle cx="32" cy="32" r="19.8" fill="none" stroke="{b_ink}" stroke-opacity="0.16" stroke-width="0.7"/><g opacity="0.45">{tick_el}</g><circle cx="32" cy="32" r="13.4" fill="url(#opi)" stroke="{b_ink}" stroke-opacity="0.14" stroke-width="0.7"/><path d="{keyhole}" fill="{gr_ink}" opacity="0.18" transform="translate(0 0.8)"/><path d="{keyhole}" fill="url(#opk)"/><path d="M30.4 23.2A2.2 2.2 0 0 1 33.6 23.2" fill="none" stroke="{hi}" stroke-opacity="0.38" stroke-width="0.9" stroke-linecap="round"/>"#
    )
}

fn two_factor_auth(p: &Palette) -> String {
    let t = &p.teal;
    let shadow = ground(58.2, 13.5);
    let outer = heater_shield(12.6, 51.4, 6.6, 30.0, 57.4);
    let inner = heater_shield(16.0, 48.0, 10.2, 30.0, 53.2);
    let screen = rr(20.0, 16.4, 24.0, 13.4, 3.6);
    let arc = arc_band(32.0, 40.6, 6.6, 2.6, -90.0, 165.0);
    let shell = sculpted_metal("tf", &outer, false);
    let defs = vgrad("tfi", &t.light, &t.deep) + &dark_metal("dm");
    let mut dots = String::new();
    for cy in [20.4, 25.8] {
        for cx in [24.8, 32.0, 39.2] {
            let _ = write!(
                dots,
                r#"<circle cx="{}" cy="{}" r="1.85" fill="{}"/>"#,
                f2(cx),
                f2(cy),
                t.pale
            );
        }
    }
    let ink = &t.ink;
    let pale = &t.pale;
    format!(
        r#"{defs}{shadow}{shell}<path d="{inner}" fill="url(#tfi)"/><path d="{screen}" fill="url(#dm)"/>{dots}<circle cx="32" cy="40.6" r="6.6" fill="none" stroke="{ink}" stroke-opacity="0.28" stroke-width="2.6"/><path d="{arc}" fill="{pale}"/><path d="M32 36.8V40.6L35.2 42.4" fill="none" stroke="{pale}" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"/>"#
    )
}

fn proton_vpn(p: &Palette) -> String {
    let t = &p.teal;
    let b = &p.blue;
    let v = &p.violet;
    let shadow = ground(57.2, 13.5);
    let outer = rounded_poly(&[(7.6, 11.4), (56.4, 15.6), (30.2, 55.6)], 6.4);
    let top_bar = "M7.6 11.4L56.4 15.6L43.2 22.8L7.6 16.8Z";
    let inner = "M7.6 16.4L42.2 22.2Q45.0 22.7 43.4 25.4L27.8 53.0L7.6 16.4Z";
    let defs = vgrad3("pvb", &t.pale, &t.light, &t.base)
        + &dgrad("pvw", &b.light, &v.base)
        + &vgrad("pvf", &v.pale, &v.light)
        + &clip_def("pvc", &outer);
    let rim = inner_top_rim("pvr", &outer, "#ffffff", 0.42, 1.5, None);
    let contour = subtle_contour_stroke("pvk", &outer, &b.ink, 0.10, 0.28, 0.75, None);
    let b_ink = &b.ink;
    format!(
        r#"{defs}{shadow}<g clip-path="url(#pvc)"><path d="{outer}" fill="url(#pvb)"/><path d="{inner}" fill="{b_ink}" opacity="0.18" transform="translate(2.0 1.2)"/><path d="{top_bar}" fill="url(#pvf)"/><path d="{inner}" fill="url(#pvw)"/></g>{rim}{contour}"#
    )
}

fn mullvad_vpn(p: &Palette) -> String {
    let b = &p.blue;
    let a = &p.amber;
    let o = &p.orange;
    let shadow = ground(58.2, 18.5);
    let disc = circ(32.0, 32.0, 25.5);
    let medallion = sculpted_disc("mv", 25.5, [&b.deep, &b.ink, gr::INK], &b.ink);
    let clip = clip_def("mvc", &disc);
    let mole = concat!(
        "M11.8 33.2C14.4 30.8 19.6 29.0 26.8 27.6L42.4 28.4",
        "C45.6 33.6 47.4 41.6 47.6 50.8",
        "C43.4 55.0 38.0 56.8 32.0 56.8",
        "C26.4 56.8 22.0 55.2 18.8 52.4",
        "C19.4 47.4 21.0 43.6 23.4 40.8",
        "C18.0 39.8 13.8 37.2 11.8 33.2Z",
    );
    let hat = concat!(
        "M23.4 25.0C24.4 16.4 31.2 12.6 38.6 14.2",
        "C44.6 15.6 48.2 20.6 48.0 27.2L49.4 28.4",
        "C49.8 29.4 48.8 30.6 47.0 30.4L21.6 27.6",
        "C19.8 27.4 19.4 26.0 20.6 25.2Z",
    );
    let defs = dgrad("mvm", &a.base, &a.deep)
        + &vgrad3("mvh", &a.pale, &a.light, &o.base)
        + &radial_grad("mvl", ["#ffffff", "#ffffff", &a.pale])
        + &silver_metal("sm")
        + &clip;
    let hat_rim = inner_top_rim("mvh", hat, "#ffffff", 0.46, 1.4, None);
    let hat_contour = subtle_contour_stroke("mvh", hat, &o.ink, 0.12, 0.30, 0.75, None);
    let jaw_line = line("M23.4 40.8Q30.6 41.2 35.8 38.0", &a.ink, 1.0, "round");
    let whiskers = line(
        "M17.8 35.6L21.2 35.2M18.4 37.6L21.6 37.4",
        &a.ink,
        0.85,
        "round",
    );
    let brim_shadow = line("M21.4 27.8L47.4 30.6", &a.ink, 1.3, "round");
    let hat_ridge = line(
        "M33.2 14.0C36.0 15.8 38.2 20.0 39.0 26.8",
        "#ffffff",
        1.2,
        "round",
    );
    let gr_ink = gr::INK;
    let blue_ink = &b.ink;
    format!(
        r##"{defs}{shadow}{medallion}<g clip-path="url(#mvc)"><path d="{mole}" fill="{blue_ink}" opacity="0.28" transform="translate(0 1.2)"/><path d="{mole}" fill="url(#mvm)"/><g opacity="0.44">{jaw_line}</g><g opacity="0.38">{whiskers}</g><ellipse cx="12.6" cy="33.3" rx="2.0" ry="1.6" fill="{gr_ink}"/><circle cx="12.2" cy="32.7" r="0.5" fill="#ffffff" opacity="0.72"/><circle cx="24.6" cy="32.6" r="1.65" fill="{gr_ink}"/><circle cx="24.2" cy="32.0" r="0.55" fill="#ffffff"/></g><g opacity="0.38">{brim_shadow}</g><path d="{hat}" fill="{blue_ink}" opacity="0.26" transform="translate(0 1.0)"/><path d="{hat}" fill="url(#mvh)"/><g opacity="0.34">{hat_ridge}</g>{hat_rim}{hat_contour}<circle cx="25.6" cy="19.6" r="4.3" fill="url(#sm)" stroke="{gr_ink}" stroke-opacity="0.32" stroke-width="0.7"/><circle cx="25.6" cy="19.6" r="3.4" fill="url(#mvl)"/>"##
    )
}

fn tailscale() -> String {
    let shadow = ground(58.2, 19.5);
    let coords = [13.0, 32.0, 51.0];
    let struts = capsule(13.0, 32.0, 51.0, 32.0, 2.8) + &capsule(32.0, 32.0, 32.0, 51.0, 2.8);
    let defs = radial_grad("tsd", [gr::DEEP, gr::MID_DARK, gr::INK])
        + &radial_grad("tsl", ["#ffffff", gr::HI, gr::LIGHT])
        + &silver_metal("sm");
    let mut nodes = String::new();
    for (row, &cy) in coords.iter().enumerate() {
        for (col, &cx) in coords.iter().enumerate() {
            let lit = row == 1 || (row == 2 && col == 1);
            let dot = circ(cx, cy, 6.5);
            let grad_id = if lit { "tsl" } else { "tsd" };
            let rim_op = if lit { 0.45 } else { 0.28 };
            let node_id = format!("ts{row}{col}");
            let rim = inner_top_rim(&node_id, &dot, "#ffffff", rim_op, 1.3, None);
            let contour = subtle_contour_stroke(&node_id, &dot, gr::INK, 0.10, 0.28, 0.7, None);
            let _ = write!(
                nodes,
                r#"<path d="{dot}" fill="url(#{grad_id})"/>{rim}{contour}"#
            );
        }
    }
    format!(r#"{defs}{shadow}<path d="{struts}" fill="url(#sm)" opacity="0.58"/>{nodes}"#)
}

fn wireguard(p: &Palette) -> String {
    let pk = &p.pink;
    let s = &p.slate;
    let shadow = ground(58.2, 18.5);
    let disc = sculpted_disc("wg", 25.5, [&pk.light, &pk.base, &pk.deep], &pk.ink);
    let crest = concat!(
        "M23.8 17.8L17.4 18.2L20.4 21.8",
        "L14.4 24.4L17.0 28.4L13.2 32.8L16.4 36.2",
        "L15.4 40.8L21.0 42.6L18.6 32.0L21.4 21.8Z",
    );
    let dragon = concat!(
        "M20.2 15.8L27.2 14.4C32.0 13.8 37.2 15.0 41.6 17.8",
        "L35.4 19.6L39.2 21.6C36.4 22.8 33.6 22.8 31.2 22.2",
        "C25.6 22.8 21.4 26.8 21.4 32.2",
        "C21.4 38.4 26.2 42.2 32.4 42.2",
        "C38.4 42.2 42.4 38.2 42.2 32.8",
        "C42.0 29.8 39.6 28.4 36.2 28.6",
        "C32.8 28.8 31.2 30.8 31.2 33.2",
        "C31.2 35.0 33.2 36.6 36.4 37.6",
        "C31.2 38.2 27.0 36.0 27.2 32.0",
        "C27.4 27.6 31.6 24.4 37.4 24.2",
        "C44.2 24.0 48.6 28.2 48.4 34.6",
        "C48.2 42.2 41.6 48.0 32.2 47.8",
        "C22.4 47.6 15.4 41.4 15.4 32.0",
        "C15.4 25.4 18.8 20.6 23.6 18.2Z",
    );
    let spine = concat!(
        "M25.0 20.8C20.2 23.4 18.2 27.4 18.4 32.4",
        "C18.6 40.0 24.4 45.0 32.4 45.0",
        "C40.4 45.0 45.4 40.4 45.4 34.0",
        "C45.4 28.8 41.8 26.2 36.6 26.4",
    );
    let defs = silver_metal("sm") + &vgrad("wgd", &s.deep, &s.ink);
    let ink = &pk.ink;
    let pale = &pk.pale;
    let slate_ink = &s.ink;
    format!(
        r#"{defs}{shadow}{disc}<circle cx="32" cy="32" r="21.4" fill="{ink}" fill-opacity="0.16" stroke="{pale}" stroke-opacity="0.30" stroke-width="0.9"/><g fill="{ink}" opacity="0.28" transform="translate(0 1.2)"><path d="{crest}"/><path d="{dragon}"/></g><path d="{crest}" fill="url(#wgd)"/><path d="{dragon}" fill="url(#sm)" stroke="{slate_ink}" stroke-opacity="0.30" stroke-width="0.7"/><path d="{spine}" fill="none" stroke="url(#wgd)" stroke-width="1.5" stroke-linecap="round"/><path d="M31.0 17.0L33.4 16.4L34.6 17.6L32.2 18.2Z" fill="{slate_ink}"/>"#
    )
}

fn kleopatra(p: &Palette) -> String {
    let b = &p.blue;
    let a = &p.amber;
    let shadow = ground(58.2, 14.0);
    let left_tail = "M18.8 35.4H30.8V57.4L24.8 52.4L18.8 57.4Z";
    let right_tail = "M33.2 35.4H45.2V57.4L39.2 52.4L33.2 57.4Z";
    let medal = circ(32.0, 25.0, 18.4);
    let core = circ(32.0, 25.0, 13.8);
    let bow = circ(32.0, 19.4, 4.5) + &circ(32.0, 19.4, 2.0);
    let finial = circ(32.0, 14.4, 1.2);
    let collar = rr(28.4, 24.2, 7.2, 2.0, 0.9);
    let shaft = rr(30.4, 23.0, 3.2, 12.4, 1.5);
    let upper_bit = rr(32.6, 28.6, 4.2, 2.2, 0.9);
    let lower_bit = rr(32.6, 32.0, 3.4, 2.2, 0.9);
    let key_parts = format!("{finial}{shaft}{collar}{upper_bit}{lower_bit}");
    let tails = satin_shape(
        "klt",
        &format!("{left_tail}{right_tail}"),
        &b.base,
        &b.deep,
        &b.ink,
    );
    let seal_rim = inner_top_rim("klg", &medal, "#ffffff", 0.42, 1.5, None);
    let seal_contour = subtle_contour_stroke("klg", &medal, &a.ink, 0.12, 0.30, 0.75, None);
    let defs = radial_grad("klg", [&a.pale, &a.light, &a.base])
        + &vgrad("klc", &b.deep, &b.ink)
        + &vgrad("kls", "#ffffff", gr::PAGE);
    let trim = line("M21.0 39.2V53.0M43.0 39.2V53.0", &a.light, 1.1, "round");
    let gold_ink = &a.ink;
    let gold_light = &a.light;
    let blue_ink = &b.ink;
    format!(
        r#"{defs}{shadow}{tails}<g opacity="0.48">{trim}</g><path d="{medal}" fill="{blue_ink}" opacity="0.24" transform="translate(0 1.1)"/><path d="{medal}" fill="url(#klg)"/>{seal_rim}{seal_contour}<circle cx="32" cy="25" r="15.8" fill="none" stroke="{gold_ink}" stroke-opacity="0.22" stroke-width="0.9"/><path d="{core}" fill="url(#klc)"/><circle cx="32" cy="25" r="13.8" fill="none" stroke="{gold_light}" stroke-opacity="0.62" stroke-width="1.1"/><g fill="{blue_ink}" opacity="0.46" transform="translate(0 1.0)"><path d="{bow}" fill-rule="evenodd"/><path d="{key_parts}"/></g><path d="{bow}" fill="url(#kls)" fill-rule="evenodd"/><path d="{key_parts}" fill="url(#kls)"/>"#
    )
}

fn veracrypt(p: &Palette) -> String {
    let t = &p.teal;
    let b = &p.blue;
    let shadow = ground(54.6, 22.0);
    let base = rr(5.6, 39.0, 52.8, 14.4, 4.2);
    let left_arm = rounded_poly(
        &[(7.6, 10.6), (19.6, 10.6), (31.0, 47.4), (19.6, 47.4)],
        2.2,
    );
    let right_arm = rounded_poly(
        &[(36.6, 10.6), (48.4, 10.6), (31.0, 47.4), (19.6, 47.4)],
        2.2,
    );
    let wing = rounded_poly(
        &[(41.8, 10.6), (56.8, 10.6), (51.0, 25.0), (36.8, 25.0)],
        2.2,
    );
    let plinth = sculpted_metal("vcb", &base, true);
    let blue_arm = satin_shape("vcl", &left_arm, &b.light, &b.deep, &b.ink);
    let teal_arm = satin_shape("vcr", &right_arm, &t.light, &t.base, &t.ink);
    let wing_el = satin_shape("vcw", &wing, &t.pale, &t.light, &t.ink);
    let ink = &b.ink;
    format!(
        r#"{shadow}{plinth}<path d="{left_arm}" fill="{ink}" opacity="0.24" transform="translate(0 1.0)"/>{blue_arm}<path d="{wing}" fill="{ink}" opacity="0.20" transform="translate(0 1.0)"/>{wing_el}<path d="{right_arm}" fill="{ink}" opacity="0.24" transform="translate(0 1.0)"/>{teal_arm}"#
    )
}

fn yubioath(p: &Palette) -> String {
    let g = &p.green;
    let s = &p.slate;
    let shadow = ground(58.2, 18.5);
    let disc = sculpted_disc("yo", 25.5, [&g.light, &g.base, &g.deep], &g.ink);
    let y_mark = rounded_poly(
        &[
            (22.44, 19.76),
            (32.0, 29.32),
            (41.56, 19.76),
            (45.24, 23.44),
            (34.6, 34.08),
            (34.6, 47.0),
            (29.4, 47.0),
            (29.4, 34.08),
            (18.76, 23.44),
        ],
        0.85,
    );
    let badge = circ(46.0, 46.0, 9.5);
    let badge_rim = inner_top_rim("yob", &badge, gr::HI, 0.34, 1.2, None);
    let badge_contour = subtle_contour_stroke("yob", &badge, gr::INK, 0.16, 0.38, 0.75, None);
    let key_bow = circ(42.8, 46.0, 3.2) + &circ(42.8, 46.0, 1.35);
    let key_shaft = rr(45.2, 44.9, 6.8, 2.2, 1.0)
        + &rr(47.4, 46.6, 1.7, 2.3, 0.6)
        + &rr(50.0, 46.6, 1.8, 2.7, 0.6);
    let defs = vgrad("yom", "#ffffff", &g.pale)
        + &vgrad("yob", &s.deep, gr::INK)
        + &vgrad("yok", "#ffffff", gr::LIGHT);
    let ink = &g.ink;
    let pale = &g.pale;
    let gr_ink = gr::INK;
    format!(
        r#"{defs}{shadow}{disc}<circle cx="32" cy="32" r="21.0" fill="none" stroke="{pale}" stroke-opacity="0.34" stroke-width="1.2"/><circle cx="32" cy="32" r="19.6" fill="none" stroke="{ink}" stroke-opacity="0.16" stroke-width="0.8"/><path d="{y_mark}" fill="{ink}" opacity="0.24" transform="translate(0 1.2)"/><path d="{y_mark}" fill="url(#yom)"/><circle cx="46" cy="47" r="9.6" fill="{ink}" opacity="0.30"/><path d="{badge}" fill="url(#yob)"/>{badge_rim}{badge_contour}<g fill="{gr_ink}" opacity="0.45" transform="translate(0 0.8)"><path d="{key_bow}" fill-rule="evenodd"/><path d="{key_shaft}"/></g><path d="{key_bow}" fill="url(#yok)" fill-rule="evenodd"/><path d="{key_shaft}" fill="url(#yok)"/>"#
    )
}

fn firewall_config(p: &Palette) -> String {
    let o = &p.orange;
    let pk = &p.pink;
    let shadow = ground(58.3, 20.5);
    let base = rr(6.0, 6.0, 52.0, 52.0, 10.5);
    let frame = satin_shape("fw", &base, gr::MID_DARK, gr::INK, gr::INK);
    let bricks = [
        rr(10.5, 10.5, 19.8, 12.2, 3.0),
        rr(33.7, 10.5, 19.8, 12.2, 3.0),
        rr(10.5, 25.9, 10.4, 12.2, 3.0),
        rr(24.1, 25.9, 15.8, 12.2, 3.0),
        rr(43.1, 25.9, 10.4, 12.2, 3.0),
        rr(10.5, 41.3, 19.8, 12.2, 3.0),
        rr(33.7, 41.3, 19.8, 12.2, 3.0),
    ];
    let g_brick = vgrad3("fwb", &o.light, &o.base, &pk.base);
    let mut body = String::new();
    for (idx, b_path) in bricks.iter().enumerate() {
        let rim = inner_top_rim(&format!("fwr{idx}"), b_path, "#ffffff", 0.34, 1.1, None);
        let _ = write!(body, r#"<path d="{b_path}" fill="url(#fwb)"/>{rim}"#);
    }
    format!("{g_brick}{shadow}{frame}{body}")
}

fn clamav(p: &Palette) -> String {
    let t = &p.teal;
    let b = &p.blue;
    let shadow = ground(58.2, 13.5);
    let shell_d = concat!(
        "M32.0 6.6C37.4 6.6 41.6 9.0 43.4 12.6C48.2 13.4 51.4 17.6 51.4 23.2",
        "V30.4C51.4 42.6 42.2 52.8 32.0 57.4",
        "C21.8 52.8 12.6 42.6 12.6 30.4V23.2",
        "C12.6 17.6 15.8 13.4 20.6 12.6C22.4 9.0 26.6 6.6 32.0 6.6Z",
    );
    let ribs = "M32 54.6L21.0 15.2M32 54.6L32.0 10.0M32 54.6L43.0 15.2";
    let check = "M23.6 32.0L29.4 37.8L40.4 26.2";
    let body = satin_shape("cl", shell_d, &t.light, &b.base, &b.ink);
    let defs = clip_def("clc", shell_d);
    let rib_el = line(ribs, &t.pale, 1.1, "round");
    let check_sh = line(check, &b.ink, 3.8, "round");
    let check_fg = line(check, "#ffffff", 3.8, "round");
    format!(
        r#"{defs}{shadow}{body}<g clip-path="url(#clc)" opacity="0.22">{rib_el}</g><g opacity="0.24" transform="translate(0 1.1)">{check_sh}</g>{check_fg}"#
    )
}

fn flatseal(p: &Palette) -> String {
    let t = &p.teal;
    let b = &p.blue;
    let shadow = ground(58.2, 17.5);
    let (outline, top, left, right) = iso_cube_faces(32.0, 32.0, 25.8);
    let shackle = "M28.6 34.4V31.4A3.4 3.4 0 0 1 35.4 31.4V34.4";
    let lock_body = rr(26.6, 34.2, 10.8, 8.6, 2.2);
    let defs = vgrad("fst", &t.pale, &t.light)
        + &vgrad("fsl", &t.light, &t.base)
        + &vgrad("fsr", &b.base, &b.deep)
        + &silver_metal("sm")
        + &clip_def("fsc", &outline);
    let rim = inner_top_rim("fs", &outline, "#ffffff", 0.36, 1.5, None);
    let contour = subtle_contour_stroke("fs", &outline, &b.ink, 0.10, 0.28, 0.75, None);
    let shackle_el = line(shackle, gr::INK, 2.3, "round");
    let cube_ink = &b.ink;
    let metal_ink = gr::INK;
    format!(
        r#"{defs}{shadow}<g clip-path="url(#fsc)"><path d="{top}" fill="url(#fst)"/><path d="{left}" fill="url(#fsl)"/><path d="{right}" fill="url(#fsr)"/></g>{rim}{contour}<circle cx="32" cy="36.2" r="11.6" fill="{cube_ink}" opacity="0.24"/><circle cx="32" cy="35.2" r="11.6" fill="url(#sm)"/><circle cx="32" cy="35.2" r="9.6" fill="none" stroke="{metal_ink}" stroke-opacity="0.20" stroke-width="0.9"/>{shackle_el}<path d="{lock_body}" fill="{metal_ink}"/><circle cx="32" cy="38.2" r="1.4" fill="{hi}"/>"#,
        hi = gr::HI,
    )
}

fn warehouse(p: &Palette) -> String {
    let s = &p.slate;
    let a = &p.amber;
    let shadow = ground(54.6, 22.0);
    let building = concat!(
        "M32.0 10.6L58.4 24.4V28.2H54.2V50.0A3.4 3.4 0 0 1 50.8 53.4H13.2",
        "A3.4 3.4 0 0 1 9.8 50.0V28.2H5.6V24.4Z",
    );
    let roof = "M5.6 24.4L32.0 10.6L58.4 24.4V28.2L32.0 15.0L5.6 28.2Z";
    let bay = rr(15.6, 26.8, 32.8, 26.6, 2.8);
    let top_box = rr(26.2, 29.6, 11.6, 9.8, 2.0);
    let left_box = rr(18.6, 41.2, 12.2, 10.2, 2.0);
    let right_box = rr(33.2, 41.2, 12.2, 10.2, 2.0);
    let walls = satin_shape("wh", building, &s.light, &s.deep, &s.ink);
    let defs = dark_metal("dm") + &vgrad("whc", &a.light, &a.base) + &vgrad("whb", &s.deep, &s.ink);
    let pale = &a.pale;
    let ink = &a.ink;
    format!(
        r#"{defs}{shadow}{walls}<path d="{roof}" fill="url(#dm)"/><path d="{bay}" fill="url(#whb)"/><path d="{top_box}{left_box}{right_box}" fill="url(#whc)"/><path d="{top_box}{left_box}{right_box}" fill="none" stroke="{ink}" stroke-opacity="0.28" stroke-width="0.75"/><path d="M30.6 29.6H33.4V33.0H30.6ZM23.3 41.2H26.1V44.6H23.3ZM37.9 41.2H40.7V44.6H37.9Z" fill="{pale}" opacity="0.78"/>"#
    )
}

fn timeshift(p: &Palette) -> String {
    let pk = &p.pink;
    let shadow = ground(58.2, 18.5);
    let disc = sculpted_disc("ts", 25.5, [&pk.light, &pk.base, &pk.deep], &pk.ink);
    let ring = arc_band(32.0, 32.0, 15.8, 3.8, -135.0, 145.0);
    let head = rounded_poly(&[(16.4, 25.2), (17.4, 16.4), (25.4, 24.4)], 1.0);
    let hands = "M32 22.0V32.0L38.8 36.2";
    let defs = vgrad("tsf", "#ffffff", &pk.pale);
    let hand_sh = line(hands, &pk.ink, 3.4, "round");
    let hand_fg = line(hands, "#ffffff", 3.4, "round");
    let ink = &pk.ink;
    format!(
        r##"{defs}{shadow}{disc}<path d="{ring}{head}" fill="{ink}" opacity="0.22" transform="translate(0 1.1)"/><path d="{ring}{head}" fill="url(#tsf)"/><g opacity="0.22" transform="translate(0 1.0)">{hand_sh}</g>{hand_fg}<circle cx="32" cy="32" r="2.6" fill="#ffffff"/>"##
    )
}

fn virtualbox(p: &Palette) -> String {
    let b = &p.blue;
    let shadow = ground(58.2, 17.5);
    let (outline, top, left, right) = iso_cube_faces(32.0, 32.0, 25.8);
    let inner_pts: Vec<(f64, f64)> = (0..6)
        .map(|idx| on_circle(32.0, 32.0, 19.2, -90.0 + f64::from(idx) * 60.0))
        .collect();
    let frame = rounded_poly(&inner_pts, 1.8);
    let trace = "M13.8 33.4H19.4L23.8 43.2L29.6 20.4L34.4 39.2L38.8 27.0L43.6 33.4H50.2";
    let defs = vgrad("vbt", &b.pale, &b.light)
        + &vgrad("vbl", &b.light, &b.base)
        + &vgrad("vbr", &b.base, &b.deep)
        + &clip_def("vbc", &outline);
    let rim = inner_top_rim("vb", &outline, "#ffffff", 0.36, 1.5, None);
    let contour = subtle_contour_stroke("vb", &outline, &b.ink, 0.10, 0.28, 0.75, None);
    let trace_sh = line(trace, &b.ink, 3.4, "round");
    let trace_fg = line(trace, "#ffffff", 3.2, "round");
    let pale = &b.pale;
    format!(
        r#"{defs}{shadow}<g clip-path="url(#vbc)"><path d="{top}" fill="url(#vbt)"/><path d="{left}" fill="url(#vbl)"/><path d="{right}" fill="url(#vbr)"/></g>{rim}{contour}<path d="{frame}" fill="none" stroke="{pale}" stroke-opacity="0.44" stroke-width="1.4"/><g opacity="0.26" transform="translate(0 1.0)">{trace_sh}</g>{trace_fg}"#
    )
}

fn virt_manager(p: &Palette) -> String {
    let pk = &p.pink;
    let g = &p.green;
    let shadow = ground(54.8, 22.0);
    let bezel = rr(5.6, 10.4, 52.8, 43.2, 7.6);
    let screen = rr(9.2, 13.8, 45.6, 33.4, 4.2);
    let chin_pill = rr(28.0, 49.6, 8.0, 1.8, 0.9);
    let v_mark = "M14.5 21.2L22.0 40.6L29.5 21.2";
    let m_mark = "M31.5 40.6L36.0 21.2L40.5 33.8L45.0 21.2L49.5 40.6";
    let body = sculpted_metal("vm", &bezel, false);
    let defs = vgrad("vmd", gr::MID_DARK, gr::INK)
        + &clip_def("vmc", &screen)
        + &vgrad("vmp", &pk.light, &pk.base)
        + &vgrad("vmm", "#ffffff", gr::HI);
    let v_shadow = line(v_mark, gr::INK, 4.2, "round");
    let m_shadow = line(m_mark, gr::INK, 4.2, "round");
    let v_stroke = format!(
        r#"<path d="{v_mark}" fill="none" stroke="url(#vmp)" stroke-width="4.2" stroke-linecap="round" stroke-linejoin="round"/>"#
    );
    let m_stroke = format!(
        r#"<path d="{m_mark}" fill="none" stroke="url(#vmm)" stroke-width="4.2" stroke-linecap="round" stroke-linejoin="round"/>"#
    );
    let deep = gr::DEEP;
    let led = &g.light;
    format!(
        r##"{defs}{shadow}{body}<path d="{screen}" fill="url(#vmd)"/><g clip-path="url(#vmc)"><path d="M9.2 13.8H33.0L21.0 47.2H9.2Z" fill="#ffffff" opacity="0.06"/></g><path d="{screen}" fill="none" stroke="{deep}" stroke-opacity="0.45" stroke-width="0.9"/><path d="{chin_pill}" fill="{deep}" opacity="0.65"/><circle cx="49.8" cy="50.5" r="1.2" fill="{led}"/><g opacity="0.45" transform="translate(0 1.2)">{v_shadow}{m_shadow}</g>{m_stroke}{v_stroke}"##
    )
}

fn gnome_boxes(p: &Palette) -> String {
    let s = &p.slate;
    let t = &p.teal;
    let shadow = ground(58.2, 19.5);
    let outer = rr(11.0, 11.0, 42.0, 42.0, 2.0);
    let inner = rr(21.4, 21.4, 21.2, 21.2, 3.4);
    let struts = "M11 11L21.4 21.4M53 11L42.6 21.4M53 53L42.6 42.6M11 53L21.4 42.6";
    let core = satin_shape("gb", &inner, &s.light, &s.deep, &s.ink);
    let defs = silver_metal("sm") + &radial_grad("gbn", ["#ffffff", &t.pale, gr::LIGHT]);
    let frame = format!(
        r#"<path d="{outer}" fill="none" stroke="url(#sm)" stroke-width="3.2" stroke-linejoin="round"/>"#
    );
    let strut_el = line(struts, gr::LIGHT, 2.4, "round");
    let mut nodes = String::new();
    for cy in [11.0, 53.0] {
        for cx in [11.0, 53.0] {
            let dot = circ(cx, cy, 4.4);
            let _ = write!(
                nodes,
                r#"<path d="{dot}" fill="url(#gbn)" stroke="{}" stroke-opacity="0.30" stroke-width="0.75"/>"#,
                gr::INK
            );
        }
    }
    format!(r"{defs}{shadow}{strut_el}{frame}{core}{nodes}")
}

fn qemu(p: &Palette) -> String {
    let o = &p.orange;
    let a = &p.amber;
    let shadow = ground(58.2, 18.0);
    let spur_start = on_circle(31.2, 31.2, 23.2, 32.0);
    let spur_end = on_circle(31.2, 31.2, 23.2, 66.0);
    let q_badge = format!(
        "M{} {}L55.2 51.6C56.2 53.4 54.8 55.4 52.8 55.2L{} {}A23.2 23.2 0 1 1 {} {}Z",
        f2(spur_start.0),
        f2(spur_start.1),
        f2(spur_end.0),
        f2(spur_end.1),
        f2(spur_start.0),
        f2(spur_start.1),
    );
    let emu = concat!(
        "M33.2 53.2C25.8 47.4 20.6 40.4 20.8 32.8",
        "C21.0 28.4 23.2 26.2 23.4 22.8",
        "C23.6 18.0 26.4 15.0 30.6 15.0",
        "C33.8 15.0 35.8 16.8 37.0 19.0",
        "L47.2 21.2C47.8 21.4 47.7 22.3 47.0 22.5",
        "L36.2 23.8C32.4 25.0 30.6 28.2 30.8 33.8",
        "C31.0 40.2 32.6 46.6 34.4 52.8",
        "C34.2 53.4 33.7 53.6 33.2 53.2Z",
    );
    let defs = vgrad("qmb", gr::MID_DARK, gr::INK) + &vgrad3("qme", &a.light, &o.light, &o.base);
    let badge_rim = inner_top_rim("qmb", &q_badge, gr::HI, 0.30, 1.5, None);
    let badge_contour = subtle_contour_stroke("qmb", &q_badge, gr::INK, 0.14, 0.36, 0.75, None);
    let emu_rim = inner_top_rim("qme", emu, "#ffffff", 0.36, 1.2, None);
    let beak_line = line("M36.8 21.4L46.4 22.0", gr::INK, 1.0, "round");
    let gr_ink = gr::INK;
    format!(
        r##"{defs}{shadow}<path d="{q_badge}" fill="url(#qmb)"/>{badge_rim}{badge_contour}<path d="{emu}" fill="{gr_ink}" opacity="0.34" transform="translate(0 1.2)"/><path d="{emu}" fill="url(#qme)"/>{emu_rim}<g opacity="0.72">{beak_line}</g><circle cx="32.6" cy="19.2" r="2.0" fill="{gr_ink}"/><circle cx="33.2" cy="18.6" r="0.7" fill="#ffffff"/>"##
    )
}

fn waydroid(p: &Palette) -> String {
    let g = &p.green;
    let t = &p.teal;
    let shadow = ground(57.6, 17.0);
    let left_ant = capsule(24.0, 21.4, 19.6, 11.4, 3.4);
    let right_ant = capsule(40.0, 21.4, 44.4, 11.4, 3.4);
    let dome = concat!(
        "M6.8 35.4C6.8 21.2 18.0 15.2 32.0 15.2",
        "C46.0 15.2 57.2 21.2 57.2 35.4",
        "C57.2 46.8 46.8 54.4 32.0 54.4",
        "C17.2 54.4 6.8 46.8 6.8 35.4Z",
    );
    let head = satin_shape("wd", dome, &g.light, &t.deep, &t.ink);
    let defs = vgrad("wda", &g.light, &t.base);
    let smile = line("M23.4 42.6Q32.0 47.4 40.6 42.6", &t.pale, 2.2, "round");
    let ink = &t.ink;
    format!(
        r##"{defs}{shadow}<path d="{left_ant}{right_ant}" fill="url(#wda)"/>{head}<circle cx="22.8" cy="32.4" r="3.6" fill="{ink}" opacity="0.22" transform="translate(0 0.8)"/><circle cx="41.2" cy="32.4" r="3.6" fill="{ink}" opacity="0.22" transform="translate(0 0.8)"/><circle cx="22.8" cy="32.4" r="3.5" fill="#ffffff"/><circle cx="41.2" cy="32.4" r="3.5" fill="#ffffff"/><g opacity="0.72">{smile}</g>"##
    )
}

fn remmina(p: &Palette) -> String {
    let b = &p.blue;
    let g = &p.green;
    let t = &p.teal;
    let shadow = ground(58.2, 18.5);
    let medallion = sculpted_disc("rm", 25.5, ["#ffffff", gr::HI, gr::PAGE], gr::DEEP);
    let blue_ring = arc_band(32.0, 32.0, 21.6, 4.6, -120.0, 30.0);
    let green_ring = arc_band(32.0, 32.0, 21.6, 4.6, 60.0, 210.0);
    let upper_chevron = rounded_poly(
        &[
            (21.4, 20.6),
            (33.6, 28.0),
            (21.4, 35.4),
            (21.4, 30.8),
            (26.2, 28.0),
            (21.4, 25.2),
        ],
        0.6,
    );
    let lower_chevron = rounded_poly(
        &[
            (42.6, 43.4),
            (30.4, 36.0),
            (42.6, 28.6),
            (42.6, 33.2),
            (37.8, 36.0),
            (42.6, 38.8),
        ],
        0.6,
    );
    let defs = dgrad("rmb", &b.light, &b.base) + &dgrad("rmg", &g.light, &t.base);
    let gr_deep = gr::DEEP;
    format!(
        r#"{defs}{shadow}{medallion}<g fill="{gr_deep}" opacity="0.16" transform="translate(0 0.9)"><path d="{blue_ring}"/><path d="{green_ring}"/><path d="{upper_chevron}"/><path d="{lower_chevron}"/></g><path d="{blue_ring}" fill="url(#rmb)"/><path d="{green_ring}" fill="url(#rmg)"/><path d="{upper_chevron}" fill="url(#rmg)"/><path d="{lower_chevron}" fill="url(#rmb)"/>"#
    )
}

fn rustdesk(p: &Palette) -> String {
    let b = &p.blue;
    let shadow = ground(58.4, 20.0);
    let tile = rr(6.0, 6.0, 52.0, 52.0, 11.0);
    let defs = vgrad3("rdb", &b.light, &b.base, &b.deep) + &clip_def("rdc", &tile);
    let tile_rim = inner_top_rim("rdb", &tile, "#ffffff", 0.40, 1.5, None);
    let tile_contour = subtle_contour_stroke("rdb", &tile, &b.ink, 0.12, 0.30, 0.75, None);
    let east_top = on_circle(32.0, 32.0, 14.8, -80.0);
    let east_bot = on_circle(32.0, 32.0, 14.8, 80.0);
    let west_bot = on_circle(32.0, 32.0, 14.8, 100.0);
    let west_top = on_circle(32.0, 32.0, 14.8, 260.0);
    let brackets = format!(
        "M{} {}A14.8 14.8 0 0 1 {} {}M{} {}A14.8 14.8 0 0 1 {} {}",
        f2(east_top.0),
        f2(east_top.1),
        f2(east_bot.0),
        f2(east_bot.1),
        f2(west_bot.0),
        f2(west_bot.1),
        f2(west_top.0),
        f2(west_top.1),
    );
    let brackets_sh = line(&brackets, &b.ink, 6.2, "butt");
    let brackets_fg = line(&brackets, "#ffffff", 6.2, "butt");
    format!(
        r##"{defs}{shadow}<path d="{tile}" fill="url(#rdb)"/><g clip-path="url(#rdc)"><path d="M6 16L46 6L58 16L10 28Z" fill="#ffffff" opacity="0.12"/></g>{tile_rim}{tile_contour}<g opacity="0.24" transform="translate(0 1.2)">{brackets_sh}</g>{brackets_fg}"##
    )
}

fn deskflow(p: &Palette) -> String {
    let b = &p.blue;
    let t = &p.teal;
    let shadow = ground(54.2, 22.0);
    let left_bezel = rr(5.6, 11.4, 24.4, 31.2, 4.2);
    let right_bezel = rr(34.0, 11.4, 24.4, 31.2, 4.2);
    let left_screen = rr(8.2, 14.2, 19.2, 24.6, 2.2);
    let right_screen = rr(36.6, 14.2, 19.2, 24.6, 2.2);
    let stands = rect(15.2, 42.2, 5.2, 7.2)
        + &rr(10.6, 48.6, 14.4, 4.0, 2.0)
        + &rect(43.6, 42.2, 5.2, 7.2)
        + &rr(39.0, 48.6, 14.4, 4.0, 2.0);
    let flow = "M13.6 31.2C21.6 18.8 39.2 18.8 49.4 28.4";
    let pointer = rounded_poly(
        &[(29.8, 20.6), (38.8, 25.4), (33.8, 27.6), (31.6, 32.6)],
        0.9,
    );
    let left_mon = sculpted_metal("dfl", &left_bezel, true);
    let right_mon = sculpted_metal("dfr", &right_bezel, true);
    let defs =
        silver_metal("sm") + &vgrad("dfs1", &b.deep, gr::INK) + &vgrad("dfs2", &t.deep, gr::INK);
    let flow_el = line(flow, &b.light, 3.0, "round");
    let ink = gr::INK;
    format!(
        r##"{defs}{shadow}<path d="{stands}" fill="url(#sm)"/>{left_mon}{right_mon}<path d="{left_screen}" fill="url(#dfs1)"/><path d="{right_screen}" fill="url(#dfs2)"/>{flow_el}<path d="{pointer}" fill="{ink}" opacity="0.34" transform="translate(0 1.2)"/><path d="{pointer}" fill="#ffffff"/>"##
    )
}

fn qbittorrent(p: &Palette) -> String {
    let b = &p.blue;
    let s = &p.slate;
    let shadow = ground(58.2, 18.5);
    let outer = circ(32.0, 32.0, 25.5);
    let disc = sculpted_disc("qb", 25.5, [&b.light, &b.base, &b.deep], &b.ink);
    let q_ring = circ(22.5, 31.5, 7.5) + &circ(22.5, 31.5, 4.0);
    let q_stem = rr(26.5, 24.0, 3.6, 22.0, 1.8);
    let b_stem = rr(33.9, 17.0, 3.6, 22.0, 1.8);
    let b_ring = circ(41.5, 31.5, 7.5) + &circ(41.5, 31.5, 4.0);
    let defs = vgrad("qbl", "#ffffff", &b.pale)
        + &vgrad("qbd", &s.deep, &b.ink)
        + &clip_def("qbc", &outer);
    let ink = &b.ink;
    let deep = &b.deep;
    let pale = &b.pale;
    format!(
        r#"{defs}{shadow}{disc}<g clip-path="url(#qbc)"><path d="M58 26Q40 44 10 58H58Z" fill="{deep}" opacity="0.22"/></g><circle cx="32" cy="32" r="21.8" fill="none" stroke="{pale}" stroke-opacity="0.22" stroke-width="0.9"/><g fill="{ink}" opacity="0.22" transform="translate(0 1.1)"><path d="{q_ring}" fill-rule="evenodd"/><path d="{q_stem}"/></g><path d="{q_ring}" fill="url(#qbl)" fill-rule="evenodd"/><path d="{q_stem}" fill="url(#qbl)"/><g fill="{ink}" opacity="0.24" transform="translate(0 1.1)"><path d="{b_ring}" fill-rule="evenodd"/><path d="{b_stem}"/></g><g fill="none" stroke="{pale}" stroke-opacity="0.44" stroke-width="1.3"><path d="{b_ring}"/><path d="{b_stem}"/></g><path d="{b_ring}" fill="url(#qbd)" fill-rule="evenodd"/><path d="{b_stem}" fill="url(#qbd)"/>"#
    )
}

fn transmission(p: &Palette) -> String {
    let pk = &p.pink;
    let shadow = ground(58.0, 21.0);
    let base = rounded_poly(
        &[(11.4, 24.0), (52.6, 24.0), (55.0, 57.0), (9.0, 57.0)],
        4.8,
    );
    let face = rr(14.0, 28.0, 36.0, 24.0, 3.5);
    let arrow = rounded_poly(
        &[
            (27.5, 32.0),
            (36.5, 32.0),
            (36.5, 41.2),
            (42.0, 41.2),
            (32.0, 50.0),
            (22.0, 41.2),
            (27.5, 41.2),
        ],
        1.4,
    );
    let shaft = rr(26.5, 19.0, 11.0, 12.2, 2.2);
    let handle = rr(8.0, 7.0, 48.0, 13.0, 6.5);
    let handle_glint = rr(11.5, 9.0, 41.0, 2.2, 1.1);
    let collar = rr(25.0, 6.8, 14.0, 13.4, 2.4);
    let base_body = sculpted_metal("trb", &base, false);
    let collar_body = sculpted_metal("trc", &collar, false);
    let handle_grad = vgrad3("trh", &pk.light, &pk.base, &pk.deep);
    let handle_rim = inner_top_rim("trh", &handle, "#ffffff", 0.42, 1.6, None);
    let handle_contour = subtle_contour_stroke("trh", &handle, &pk.ink, 0.12, 0.30, 0.75, None);
    let shaft_grad = format!(
        r##"<defs><linearGradient id="trsh" x1="0" y1="0" x2="1" y2="0"><stop offset="0%" stop-color="{light}"/><stop offset="35%" stop-color="#ffffff"/><stop offset="68%" stop-color="{page}"/><stop offset="100%" stop-color="{deep}"/></linearGradient></defs>"##,
        light = gr::LIGHT,
        page = gr::PAGE,
        deep = gr::DEEP,
    );
    let defs = vgrad("trv", "#ffffff", gr::PAGE)
        + &vgrad("tra", gr::MID_DARK, gr::INK)
        + &clip_def("trbc", &base)
        + &clip_def("trvc", &face)
        + &shaft_grad
        + &handle_grad;
    let collar_grooves = line("M27.2 8.2V18.8M36.8 8.2V18.8", gr::DEEP, 0.9, "round");
    let gr_base = gr::BASE;
    let gr_deep = gr::DEEP;
    let gr_mid = gr::MID_DARK;
    let gr_ink = gr::INK;
    format!(
        r##"{defs}{shadow}{base_body}<g clip-path="url(#trbc)"><path d="M8 53H56V58H8Z" fill="{gr_base}" opacity="0.34"/></g><path d="{face}" fill="url(#trv)"/><g clip-path="url(#trvc)"><path d="M13 27H51V30.4H13Z" fill="{gr_mid}" opacity="0.18"/></g><path d="{face}" fill="none" stroke="{gr_deep}" stroke-opacity="0.46" stroke-width="1.3"/><path d="{arrow}" fill="{gr_ink}" opacity="0.16" transform="translate(0 0.9)"/><path d="{arrow}" fill="url(#tra)"/><path d="{shaft}" fill="{gr_ink}" opacity="0.22" transform="translate(0 1.2)"/><path d="{shaft}" fill="url(#trsh)" stroke="{gr_ink}" stroke-opacity="0.28" stroke-width="0.75"/><path d="M26.5 19.6H37.5V22.4H26.5Z" fill="{gr_ink}" opacity="0.26"/><path d="{handle}" fill="{gr_ink}" opacity="0.22" transform="translate(0 1.2)"/><path d="{handle}" fill="url(#trh)"/><path d="{handle_glint}" fill="#ffffff" opacity="0.28"/>{handle_rim}{handle_contour}{collar_body}<g opacity="0.34">{collar_grooves}</g>"##
    )
}

fn deluge(p: &Palette) -> String {
    let b = &p.blue;
    let t = &p.teal;
    let shadow = ground(58.2, 13.5);
    let drop_d = concat!(
        "M32.0 6.8C36.6 14.8 51.4 28.4 51.4 39.2",
        "C51.4 49.4 42.8 57.4 32.0 57.4",
        "C21.2 57.4 12.6 49.4 12.6 39.2",
        "C12.6 28.4 27.4 14.8 32.0 6.8Z",
    );
    let wave = "M12.6 39.8Q22.0 33.8 32.0 39.8T51.4 39.8V57.4H12.6Z";
    let body = satin_shape("dl", drop_d, &b.light, &b.deep, &b.ink);
    let defs = vgrad("dlw", &t.light, &b.deep) + &clip_def("dlc", drop_d);
    let glint = "M23.4 29.4C20.2 34.4 19.6 41.2 22.8 46.2";
    let glint_el = line(glint, "#ffffff", 2.8, "round");
    let pale = &b.pale;
    format!(
        r#"{defs}{shadow}{body}<g clip-path="url(#dlc)"><path d="{wave}" fill="url(#dlw)" opacity="0.48"/><path d="M12.6 39.8Q22.0 34.2 32.0 39.8T51.4 39.8" fill="none" stroke="{pale}" stroke-opacity="0.46" stroke-width="1.3"/></g><g opacity="0.54">{glint_el}</g>"#
    )
}

fn filezilla(p: &Palette) -> String {
    let pk = &p.pink;
    let shadow = ground(58.2, 20.0);
    let tile = rr(6.4, 6.4, 51.2, 51.2, 11.0);
    let tile_grad = vgrad3("fzb", &pk.light, &pk.base, &pk.deep);
    let tile_rim = inner_top_rim("fzb", &tile, "#ffffff", 0.38, 1.5, None);
    let tile_contour = subtle_contour_stroke("fzb", &tile, &pk.ink, 0.12, 0.30, 0.75, None);
    let letter_f = rounded_poly(
        &[
            (19.9, 15.7),
            (37.1, 15.7),
            (36.4, 20.3),
            (23.8, 20.3),
            (23.1, 25.1),
            (33.3, 25.1),
            (32.6, 29.7),
            (22.4, 29.7),
            (20.45, 42.7),
            (15.85, 42.7),
        ],
        0.85,
    );
    let letter_z = rounded_poly(
        &[
            (32.1, 32.1),
            (48.1, 32.1),
            (47.76, 36.3),
            (36.76, 44.1),
            (46.1, 44.1),
            (45.5, 48.3),
            (29.1, 48.3),
            (29.5, 44.1),
            (40.5, 36.3),
            (31.5, 36.3),
        ],
        0.8,
    );
    let defs = tile_grad + &clip_def("fzc", &tile) + &vgrad("fzm", "#ffffff", &pk.pale);
    let ink = &pk.ink;
    format!(
        r##"{defs}{shadow}<path d="{tile}" fill="url(#fzb)"/><g clip-path="url(#fzc)"><path d="M6 16L48 6L58 18L10 30Z" fill="#ffffff" opacity="0.12"/></g>{tile_rim}{tile_contour}<g fill="{ink}" opacity="0.24" transform="translate(0 1.2)"><path d="{letter_f}"/><path d="{letter_z}"/></g><path d="{letter_f}" fill="url(#fzm)"/><path d="{letter_z}" fill="url(#fzm)"/>"##
    )
}

fn localsend(p: &Palette) -> String {
    let t = &p.teal;
    let g = &p.green;
    let shadow = ground(58.2, 17.0);
    let mut petals = String::new();
    for idx in 0..6 {
        let deg = -90.0 + f64::from(idx) * 60.0;
        let tip = on_circle(32.0, 32.0, 25.4, deg);
        let left = on_circle(32.0, 32.0, 15.0, deg - 24.0);
        let right = on_circle(32.0, 32.0, 15.0, deg + 24.0);
        let base = on_circle(32.0, 32.0, 7.6, deg);
        let path = format!(
            "M{} {}Q{} {} {} {}Q{} {} {} {}Z",
            f2(base.0),
            f2(base.1),
            f2(left.0),
            f2(left.1),
            f2(tip.0),
            f2(tip.1),
            f2(right.0),
            f2(right.1),
            f2(base.0),
            f2(base.1),
        );
        let pid = format!("ls{idx}");
        let (light_stop, dark_stop) = if idx % 2 == 0 {
            (&t.light, &t.deep)
        } else {
            (&g.light, &t.base)
        };
        petals.push_str(&satin_shape(&pid, &path, light_stop, dark_stop, &t.ink));
    }
    let defs = radial_grad("lsc", ["#ffffff", &t.pale, &t.light]);
    let pale = &t.pale;
    let ink = &t.ink;
    format!(
        r#"{defs}{shadow}{petals}<circle cx="32" cy="32" r="16.4" fill="none" stroke="{pale}" stroke-opacity="0.34" stroke-width="1.1"/><circle cx="32" cy="32" r="6.2" fill="url(#lsc)" stroke="{ink}" stroke-opacity="0.24" stroke-width="0.75"/>"#
    )
}

fn kdeconnect(p: &Palette) -> String {
    let b = &p.blue;
    let shadow = ground(58.2, 13.5);
    let phone = rr(18.0, 6.6, 28.0, 50.8, 5.8);
    let screen = rr(20.6, 11.4, 22.8, 39.2, 2.8);
    let speaker = rr(28.2, 8.6, 7.6, 1.6, 0.8);
    let home = rr(27.2, 53.2, 9.6, 1.8, 0.9);
    let left_arc = arc_band(18.0, 31.0, 4.4, 2.0, 130.0, 230.0);
    let right_arc = arc_band(46.0, 31.0, 4.4, 2.0, -50.0, 50.0);
    let chassis = sculpted_metal("kc", &phone, true);
    let defs = vgrad("kcs", &b.light, &b.deep) + &vgrad("kca", &b.light, &b.base);
    let links = line("M35.6 25.0L27.6 31.0L35.6 37.0", "#ffffff", 2.2, "round");
    let pale = &b.pale;
    format!(
        r##"{defs}{shadow}<path d="{left_arc}{right_arc}" fill="url(#kca)"/>{chassis}<path d="{screen}" fill="url(#kcs)"/><path d="{speaker}{home}" fill="{light}" opacity="0.65"/>{links}<circle cx="27.6" cy="31.0" r="2.6" fill="#ffffff"/><circle cx="35.6" cy="25.0" r="2.4" fill="{pale}"/><circle cx="35.6" cy="37.0" r="2.4" fill="{pale}"/>"##,
        light = gr::LIGHT,
    )
}

fn gearlever(p: &Palette) -> String {
    let a = &p.amber;
    let o = &p.orange;
    let shadow = ground(58.2, 17.5);
    let gear_outer = involute_gear(28.5, 35.5, 16.2, 21.8, 8);
    let gear_d = gear_outer.clone() + &circ(28.5, 35.5, 8.2);
    let shaft = capsule(28.5, 35.5, 49.4, 14.6, 5.2);
    let knob = circ(51.0, 13.0, 6.3);
    let defs =
        silver_metal("sm") + &dark_metal("dm") + &radial_grad("glk", [&a.pale, &a.light, &o.base]);
    let gear_rim = inner_top_rim("glg", &gear_outer, "#ffffff", 0.44, 1.4, None);
    let gear_out = subtle_contour_stroke("glg", &gear_outer, gr::INK, 0.12, 0.30, 0.75, None);
    let knob_rim = inner_top_rim("glk", &knob, "#ffffff", 0.44, 1.2, None);
    let knob_out = subtle_contour_stroke("glk", &knob, &o.ink, 0.10, 0.28, 0.7, None);
    let ink = gr::INK;
    format!(
        r#"{defs}{shadow}<path d="{gear_d}" fill="url(#sm)" fill-rule="evenodd"/>{gear_rim}{gear_out}<circle cx="28.5" cy="35.5" r="8.2" fill="none" stroke="{ink}" stroke-opacity="0.30" stroke-width="0.9"/><path d="{shaft}" fill="{ink}" opacity="0.24" transform="translate(0 1.4)"/><path d="{shaft}" fill="url(#dm)"/><circle cx="28.5" cy="35.5" r="4.6" fill="url(#sm)"/><path d="{knob}" fill="{ink}" opacity="0.22" transform="translate(0 1.2)"/><path d="{knob}" fill="url(#glk)"/>{knob_rim}{knob_out}"#
    )
}

fn cpu_x(p: &Palette) -> String {
    let a = &p.amber;
    let b = &p.blue;
    let shadow = ground(58.2, 19.5);
    let mut pins = String::new();
    for pos in [18.0, 26.2, 34.4, 42.6] {
        pins.push_str(&rr(pos, 6.6, 3.4, 50.8, 1.5));
        pins.push_str(&rr(6.6, pos, 50.8, 3.4, 1.5));
    }
    let body = rr(11.6, 11.6, 40.8, 40.8, 6.2);
    let die = rr(18.0, 18.0, 28.0, 28.0, 4.2);
    let cross = "M24.4 24.4L39.6 39.6M39.6 24.4L24.4 39.6";
    let pkg = sculpted_metal("cp", &body, true);
    let silicon = satin_shape("cpd", &die, &b.light, &b.deep, &b.ink);
    let defs = vgrad("cpp", &a.light, &a.deep);
    let cross_sh = line(cross, &b.ink, 4.0, "round");
    let cross_fg = line(cross, "#ffffff", 3.8, "round");
    let a_light = &a.light;
    format!(
        r#"{defs}{shadow}<path d="{pins}" fill="url(#cpp)"/>{pkg}{silicon}<path d="M15.4 45.2L15.4 48.6L18.8 48.6Z" fill="{a_light}"/><g opacity="0.26" transform="translate(0 1.0)">{cross_sh}</g>{cross_fg}"#
    )
}

fn computer_janitor(p: &Palette) -> String {
    let a = &p.amber;
    let o = &p.orange;
    let t = &p.teal;
    let shadow = ground(58.2, 15.0);
    let handle = capsule(41.2, 9.2, 33.4, 29.2, 5.2);
    let ferrule = rounded_poly(
        &[(26.0, 26.0), (39.4, 31.2), (36.8, 37.8), (23.4, 32.6)],
        1.8,
    );
    let bristles = "M24.0 32.8L36.2 37.6L42.6 57.2Q29.6 57.8 13.2 50.6Z";
    let grooves = "M26.8 39.6L21.0 52.8M30.8 41.2L27.4 55.2M34.6 42.6L34.4 56.4";
    let sparkle = "M46.8 22.5Q46.8 26.5 50.8 26.5Q46.8 26.5 46.8 30.5Q46.8 26.5 42.8 26.5Q46.8 26.5 46.8 22.5Z";
    let head = satin_shape("cj", bristles, &a.pale, &o.base, &o.ink);
    let band = sculpted_metal("cjf", &ferrule, false);
    let stick = sculpted_metal("cjh", &handle, true);
    let groove_el = line(grooves, &o.ink, 1.4, "round");
    let sparkle_col = &t.light;
    let dot_col = &t.pale;
    format!(
        r#"{shadow}{stick}{head}<g opacity="0.34">{groove_el}</g>{band}<path d="{sparkle}" fill="{sparkle_col}"/><circle cx="17.8" cy="18.8" r="2.2" fill="{dot_col}"/><circle cx="46.2" cy="40.8" r="1.9" fill="{sparkle_col}"/>"#
    )
}

fn gpu_fan_blades(cx: f64, cy: f64, hub_r: f64, well_r: f64, count: u32) -> (String, String) {
    let step = std::f64::consts::TAU / f64::from(count);
    let mid_r = hub_r + (well_r - hub_r) * 0.54;
    let glint_mid_r = hub_r + (well_r - hub_r) * 0.52;
    let pt = |r: f64, ang: f64| {
        let (sin, cos) = ang.sin_cos();
        format!("{} {}", f2(cx + r * cos), f2(cy + r * sin))
    };
    let mut blades = String::new();
    let mut glints = String::new();
    for idx in 0..count {
        let start = f64::from(idx) * step - std::f64::consts::FRAC_PI_2;
        let finish = start + step * 0.60;
        let _ = write!(
            blades,
            "M{}Q{} {}A{} {} 0 0 1 {}Q{} {}Z",
            pt(hub_r, start),
            pt(mid_r, start + 0.16),
            pt(well_r, start + 0.62),
            f2(well_r),
            f2(well_r),
            pt(well_r, finish + 0.44),
            pt(mid_r, finish + 0.08),
            pt(hub_r, finish),
        );
        let _ = write!(
            glints,
            "M{}Q{} {}",
            pt(hub_r + 0.85, start + 0.06),
            pt(glint_mid_r, start + 0.22),
            pt(well_r - 0.4, start + 0.56),
        );
    }
    (blades, glints)
}

fn gpu_fan(cx: f64, cy: f64) -> String {
    let bezel_r = 11.0;
    let well_r = 9.35;
    let hub_ring_r = 3.5;
    let (blades, glints) = gpu_fan_blades(cx, cy, hub_ring_r - 0.35, well_r - 0.1, 9);
    let ring = circ(cx, cy, bezel_r) + &circ(cx, cy, well_r);
    let x = f2(cx);
    let y = f2(cy);
    let shadow_y = f2(cy + 0.8);
    let hub_shadow_y = f2(cy + 0.55);
    let ink = gr::INK;
    format!(
        r##"<circle cx="{x}" cy="{shadow_y}" r="11.35" fill="#000000" opacity="0.28"/><circle cx="{x}" cy="{y}" r="9.35" fill="url(#lcwl)"/><path d="{blades}" fill="url(#lcbl)" stroke="{ink}" stroke-opacity="0.52" stroke-width="0.35"/><path d="{glints}" fill="none" stroke="url(#lcgl)" stroke-width="0.45" stroke-linecap="round"/><circle cx="{x}" cy="{y}" r="9" fill="none" stroke="#000000" stroke-opacity="0.36" stroke-width="0.9"/><path d="{ring}" fill="url(#lcrg)" fill-rule="evenodd"/><circle cx="{x}" cy="{y}" r="10.5" fill="none" stroke="url(#lcrh)" stroke-width="0.9"/><circle cx="{x}" cy="{y}" r="11" fill="none" stroke="{ink}" stroke-opacity="0.40" stroke-width="0.55"/><circle cx="{x}" cy="{y}" r="9.35" fill="none" stroke="{ink}" stroke-opacity="0.50" stroke-width="0.55"/><circle cx="{x}" cy="{hub_shadow_y}" r="3.75" fill="#000000" opacity="0.34"/><circle cx="{x}" cy="{y}" r="3.5" fill="url(#lcrg)"/><circle cx="{x}" cy="{y}" r="2.65" fill="url(#lchb)" stroke="{ink}" stroke-opacity="0.48" stroke-width="0.5"/><circle cx="{x}" cy="{y}" r="2.25" fill="none" stroke="url(#lcrh)" stroke-width="0.6"/>"##
    )
}

fn lact_defs(p: &Palette, shroud: &str) -> String {
    format!(
        r##"<defs><linearGradient id="lcsh" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="{pk_base}"/><stop offset="16%" stop-color="{pk_base}"/><stop offset="76%" stop-color="{pk_deep}"/><stop offset="100%" stop-color="{pk_ink}"/></linearGradient><linearGradient id="lcwm" x1="0" y1="0" x2="1" y2="0"><stop offset="0%" stop-color="{pk_ink}" stop-opacity="0.24"/><stop offset="9%" stop-color="{o_light}" stop-opacity="0.34"/><stop offset="50%" stop-color="{o_base}" stop-opacity="0.28"/><stop offset="90%" stop-color="{o_light}" stop-opacity="0.24"/><stop offset="100%" stop-color="{pk_ink}" stop-opacity="0.34"/></linearGradient><linearGradient id="lcbt" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="{pk_light}" stop-opacity="0.30"/><stop offset="18%" stop-color="{pk_light}" stop-opacity="0"/><stop offset="82%" stop-color="{pk_ink}" stop-opacity="0"/><stop offset="100%" stop-color="{pk_ink}" stop-opacity="0.54"/></linearGradient><linearGradient id="lcch" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="{gr_ink}"/><stop offset="50%" stop-color="{gr_mid}"/><stop offset="100%" stop-color="{gr_ink}"/></linearGradient><linearGradient id="lcbr" x1="0" y1="0" x2="1" y2="0"><stop offset="0%" stop-color="{gr_hi}"/><stop offset="48%" stop-color="{gr_page}"/><stop offset="100%" stop-color="{gr_base}"/></linearGradient><linearGradient id="lcrg" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="{gr_hi}"/><stop offset="38%" stop-color="{gr_page}"/><stop offset="72%" stop-color="{gr_base}"/><stop offset="100%" stop-color="{gr_deep}"/></linearGradient><linearGradient id="lcrh" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="#ffffff" stop-opacity="0.58"/><stop offset="34%" stop-color="#ffffff" stop-opacity="0"/></linearGradient><radialGradient id="lcwl" cx="50%" cy="46%" r="54%"><stop offset="0%" stop-color="{gr_mid}"/><stop offset="74%" stop-color="{gr_ink}"/><stop offset="100%" stop-color="#000000"/></radialGradient><linearGradient id="lcbl" x1="0.15" y1="0" x2="0.85" y2="1"><stop offset="0%" stop-color="{gr_light}"/><stop offset="46%" stop-color="{gr_deep}"/><stop offset="100%" stop-color="{gr_mid}"/></linearGradient><linearGradient id="lcgl" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="{gr_hi}" stop-opacity="0.34"/><stop offset="62%" stop-color="{gr_hi}" stop-opacity="0.10"/><stop offset="100%" stop-color="{gr_hi}" stop-opacity="0.02"/></linearGradient><radialGradient id="lchb" cx="35%" cy="28%" r="72%"><stop offset="0%" stop-color="{gr_light}"/><stop offset="28%" stop-color="{gr_deep}"/><stop offset="66%" stop-color="{gr_mid}"/><stop offset="100%" stop-color="{gr_ink}"/></radialGradient><linearGradient id="lcpc" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="{gr_mid}"/><stop offset="100%" stop-color="{gr_ink}"/></linearGradient><linearGradient id="lcau" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="{a_pale}"/><stop offset="42%" stop-color="{a_light}"/><stop offset="100%" stop-color="{a_base}"/></linearGradient><clipPath id="lcsc"><path d="{shroud}"/></clipPath></defs>"##,
        pk_base = p.pink.base,
        pk_deep = p.pink.deep,
        pk_ink = p.pink.ink,
        pk_light = p.pink.light,
        o_light = p.orange.light,
        o_base = p.orange.base,
        gr_ink = gr::INK,
        gr_mid = gr::MID_DARK,
        gr_hi = gr::HI,
        gr_page = gr::PAGE,
        gr_base = gr::BASE,
        gr_deep = gr::DEEP,
        gr_light = gr::LIGHT,
        a_pale = p.amber.pale,
        a_light = p.amber.light,
        a_base = p.amber.base,
    )
}

fn lact_connector() -> (String, String, String) {
    let pcb_body = rounded_poly(
        &[
            (10.4, 43.0),
            (43.0, 43.0),
            (43.0, 47.4),
            (41.8, 48.6),
            (39.6, 48.6),
            (39.0, 47.2),
            (37.6, 47.2),
            (37.6, 50.4),
            (16.6, 50.4),
            (16.6, 47.2),
            (14.8, 47.2),
            (14.8, 48.6),
            (10.4, 48.6),
        ],
        0.75,
    );
    let fingers_base = rr(17.1, 47.6, 3.0, 2.6, 0.45) + &rr(21.4, 47.6, 15.6, 2.6, 0.45);
    let mut fingers = rr(17.3, 47.7, 1.1, 2.4, 0.3) + &rr(18.8, 47.7, 1.1, 2.4, 0.3);
    for idx in 0_u32..8 {
        fingers.push_str(&rr(21.7 + f64::from(idx) * 1.90, 47.7, 1.30, 2.4, 0.3));
    }
    (pcb_body, fingers_base, fingers)
}

fn lact(p: &Palette) -> String {
    let shadow = ground_shadow("s", 32.8, 54.6, 22.0, 2.0, 0.22);
    let bracket = rounded_poly(
        &[
            (6.6, 12.6),
            (10.6, 12.6),
            (10.6, 52.2),
            (8.5, 52.2),
            (8.5, 14.9),
            (6.6, 14.9),
        ],
        0.8,
    );
    let (pcb_body, fingers_base, fingers) = lact_connector();
    let shroud = rr(10.2, 14.2, 47.0, 30.8, 5.4);
    let defs = lact_defs(p, &shroud);
    let shroud_rim = inner_top_rim("lcs", &shroud, "#ffffff", 0.42, 1.5, None);
    let shroud_contour = subtle_contour_stroke("lcs", &shroud, &p.pink.ink, 0.14, 0.38, 0.75, None);
    let bracket_rim = inner_top_rim("lcb", &bracket, "#ffffff", 0.50, 1.0, None);
    let bracket_contour = subtle_contour_stroke("lcb", &bracket, gr::INK, 0.14, 0.34, 0.65, None);
    let left_fan = gpu_fan(22.7, 29.6);
    let right_fan = gpu_fan(44.7, 29.6);
    let channel = rect(10.2, 20.6, 47.0, 18.0);
    let seam_shadow = rect(10.2, 14.2, 1.5, 30.8);
    let pink_ink = &p.pink.ink;
    let pink_pale = &p.pink.pale;
    let amber_ink = &p.amber.ink;
    let steel_deep = gr::DEEP;
    format!(
        r##"{defs}{shadow}<path d="{pcb_body}" fill="url(#lcpc)"/><path d="{pcb_body}" fill="none" stroke="{steel_deep}" stroke-opacity="0.42" stroke-width="0.65" stroke-linejoin="round"/><path d="{fingers_base}" fill="{amber_ink}" opacity="0.74"/><path d="{fingers}" fill="url(#lcau)"/><path d="{shroud}" fill="url(#lcsh)"/><g clip-path="url(#lcsc)"><path d="{shroud}" fill="url(#lcwm)"/><path d="{shroud}" fill="url(#lcbt)"/><path d="{channel}" fill="url(#lcch)"/><path d="{channel}" fill="#000000" opacity="0.32"/><path d="M10.2 20.6H57.2" stroke="{pink_ink}" stroke-opacity="0.65" stroke-width="0.85"/><path d="M10.2 38.6H57.2" stroke="{pink_pale}" stroke-opacity="0.28" stroke-width="0.75"/><path d="{seam_shadow}" fill="#000000" opacity="0.22"/></g>{shroud_rim}{shroud_contour}{left_fan}{right_fan}<path d="{bracket}" fill="url(#lcbr)"/><path d="M9.2 14.0V50.8" stroke="#ffffff" stroke-opacity="0.36" stroke-width="0.55" stroke-linecap="round"/>{bracket_rim}{bracket_contour}"##
    )
}

fn peazip_defs(p: &Palette, tile: &str) -> String {
    format!(
        r##"<defs><linearGradient id="pzbg" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="{g_light}"/><stop offset="60%" stop-color="{g_light}"/><stop offset="100%" stop-color="{g_base}"/></linearGradient><radialGradient id="pzsh" cx="28%" cy="18%" r="62%"><stop offset="0%" stop-color="{g_pale}" stop-opacity="0.22"/><stop offset="60%" stop-color="{g_pale}" stop-opacity="0"/></radialGradient><linearGradient id="pzbt" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="{g_ink}" stop-opacity="0"/><stop offset="78%" stop-color="{g_ink}" stop-opacity="0"/><stop offset="100%" stop-color="{g_ink}" stop-opacity="0.24"/></linearGradient><linearGradient id="pzpd" x1="0" y1="0" x2="1" y2="1"><stop offset="0%" stop-color="{g_base}"/><stop offset="52%" stop-color="{g_deep}"/><stop offset="100%" stop-color="{g_deep}"/></linearGradient><linearGradient id="pzhg" x1="0" y1="1" x2="1" y2="0"><stop offset="0%" stop-color="{g_pale}" stop-opacity="0"/><stop offset="28%" stop-color="{g_pale}" stop-opacity="0.30"/><stop offset="72%" stop-color="{g_pale}" stop-opacity="0.30"/><stop offset="100%" stop-color="{g_pale}" stop-opacity="0"/></linearGradient><linearGradient id="pzsd" x1="0" y1="1" x2="1" y2="0"><stop offset="0%" stop-color="{g_ink}" stop-opacity="0"/><stop offset="26%" stop-color="{g_ink}" stop-opacity="0.24"/><stop offset="74%" stop-color="{g_ink}" stop-opacity="0.24"/><stop offset="100%" stop-color="{g_ink}" stop-opacity="0"/></linearGradient><linearGradient id="pzsk" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="{g_ink}"/><stop offset="66%" stop-color="{g_ink}"/><stop offset="100%" stop-color="{g_deep}"/></linearGradient><radialGradient id="pzpa" cx="34%" cy="27%" r="70%"><stop offset="0%" stop-color="{a_pale}"/><stop offset="28%" stop-color="{a_light}"/><stop offset="72%" stop-color="{a_base}"/><stop offset="100%" stop-color="{a_deep}"/></radialGradient><radialGradient id="pzpg" cx="48%" cy="56%" r="58%"><stop offset="0%" stop-color="{a_light}" stop-opacity="0.20"/><stop offset="70%" stop-color="{o_base}" stop-opacity="0.16"/><stop offset="100%" stop-color="{a_ink}" stop-opacity="0.26"/></radialGradient><radialGradient id="pzsp" cx="32%" cy="26%" r="36%"><stop offset="0%" stop-color="#ffffff" stop-opacity="0.46"/><stop offset="55%" stop-color="{a_pale}" stop-opacity="0.14"/><stop offset="100%" stop-color="{a_pale}" stop-opacity="0"/></radialGradient><linearGradient id="pzbr" x1="0" y1="0" x2="1" y2="1"><stop offset="0%" stop-color="{a_light}" stop-opacity="0"/><stop offset="68%" stop-color="{a_light}" stop-opacity="0"/><stop offset="100%" stop-color="{a_pale}" stop-opacity="0.34"/></linearGradient><clipPath id="pztc"><path d="{tile}"/></clipPath></defs>"##,
        g_light = p.green.light,
        g_base = p.green.base,
        g_pale = p.green.pale,
        g_ink = p.green.ink,
        g_deep = p.green.deep,
        a_pale = p.amber.pale,
        a_light = p.amber.light,
        a_base = p.amber.base,
        a_deep = p.amber.deep,
        a_ink = p.amber.ink,
        o_base = p.orange.base,
    )
}

fn peazip_pea(id: &str, cx: f64, cy: f64, socket_r: f64, pea_r: f64, p: &Palette) -> String {
    let pea_d = circ(cx, cy, pea_r);
    let pea_rim = inner_top_rim(id, &pea_d, "#ffffff", 0.48, 1.2, None);
    let pea_contour = subtle_contour_stroke(id, &pea_d, &p.amber.ink, 0.12, 0.38, 0.65, None);
    format!(
        r##"<circle cx="{lip_x}" cy="{lip_y}" r="{sr}" fill="{g_light}" opacity="0.34"/><circle cx="{x}" cy="{y}" r="{sr}" fill="url(#pzsk)"/><circle cx="{x}" cy="{y}" r="{sr_in}" fill="none" stroke="#000000" stroke-opacity="0.22" stroke-width="0.8"/><circle cx="{cast_x}" cy="{cast_y}" r="{pr}" fill="#000000" opacity="0.30"/><path d="{pea_d}" fill="url(#pzpa)"/><path d="{pea_d}" fill="url(#pzpg)"/><path d="{pea_d}" fill="url(#pzsp)"/><circle cx="{x}" cy="{y}" r="{pr_in}" fill="none" stroke="url(#pzbr)" stroke-width="0.9"/>{pea_rim}{pea_contour}"##,
        x = f2(cx),
        y = f2(cy),
        lip_x = f2(cx + 0.35),
        lip_y = f2(cy + 0.45),
        cast_x = f2(cx + 0.25),
        cast_y = f2(cy + 0.95),
        sr = f2(socket_r),
        sr_in = f2(socket_r - 0.35),
        pr = f2(pea_r),
        pr_in = f2(pea_r - 0.45),
        g_light = p.green.light,
    )
}

fn peazip(p: &Palette) -> String {
    let shadow = ground(58.2, 20.0);
    let tile = rr(6.8, 6.8, 50.4, 50.4, 12.8);
    let pod_leaf = concat!(
        "M7.1 56.9C7.1 30.2 25.2 7.1 56.9 7.1",
        "C56.9 33.8 38.8 56.9 7.1 56.9Z",
    );
    let pod_upper = "M9.0 55.0C8.3 31.4 25.6 8.3 55.0 9.0";
    let pod_shadow = "M55.4 10.6C55.8 33.8 38.8 55.8 10.6 55.4";
    let defs = peazip_defs(p, &tile);
    let tile_rim = inner_top_rim("pzt", &tile, "#ffffff", 0.46, 1.5, None);
    let tile_contour = subtle_contour_stroke("pzt", &tile, &p.green.ink, 0.12, 0.34, 0.75, None);
    let bottom_pea = peazip_pea("p1", 17.8, 46.2, 6.4, 4.5, p);
    let center_pea = peazip_pea("p2", 32.0, 32.0, 10.8, 7.8, p);
    let top_pea = peazip_pea("p3", 46.2, 17.8, 6.4, 4.5, p);
    format!(
        r#"{defs}{shadow}<path d="{tile}" fill="url(#pzbg)"/><g clip-path="url(#pztc)"><path d="{pod_shadow}" fill="none" stroke="url(#pzsd)" stroke-width="1.8" stroke-linecap="round"/><path d="{pod_leaf}" fill="url(#pzpd)"/><path d="{pod_upper}" fill="none" stroke="url(#pzhg)" stroke-width="1.15" stroke-linecap="round"/><path d="{tile}" fill="url(#pzsh)"/><path d="{tile}" fill="url(#pzbt)"/></g>{tile_rim}{tile_contour}{bottom_pea}{center_pea}{top_pea}"#
    )
}

fn anydesk(p: &Palette) -> String {
    let pk = &p.pink;
    let o = &p.orange;
    let shadow = ground(56.4, 20.5);
    let pair = |cy: f64| {
        let (r, hx, cx_l, cx_r) = (19.8, 7.6, 26.0, 37.8);
        let diamond = rounded_poly(
            &[
                (cx_l, cy - r),
                (cx_l + r, cy),
                (cx_l, cy + r),
                (cx_l - r, cy),
            ],
            2.2,
        );
        let chevron = rounded_poly(
            &[
                (cx_r, cy - r),
                (cx_r + r, cy),
                (cx_r, cy + r),
                (cx_r - hx / 2.0, cy + r - hx / 2.0),
                (cx_r + r - hx, cy),
                (cx_r - hx / 2.0, cy - r + hx / 2.0),
            ],
            1.6,
        );
        (diamond, chevron)
    };
    let (diamond, chevron) = pair(31.3);
    let (d_base, c_base) = pair(32.5);
    let defs = vgrad3("adf", &pk.light, &pk.base, &pk.deep)
        + &vgrad("ade", &pk.deep, &pk.ink)
        + &format!(
            r##"<defs><radialGradient id="adw" cx="24%" cy="18%" r="72%"><stop offset="0%" stop-color="{o_light}" stop-opacity="0.38"/><stop offset="70%" stop-color="{o_light}" stop-opacity="0"/></radialGradient><radialGradient id="adg" cx="28%" cy="16%" r="64%"><stop offset="0%" stop-color="#ffffff" stop-opacity="0.34"/><stop offset="58%" stop-color="#ffffff" stop-opacity="0"/></radialGradient><linearGradient id="ads" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="{pk_ink}" stop-opacity="0"/><stop offset="68%" stop-color="{pk_ink}" stop-opacity="0"/><stop offset="100%" stop-color="{pk_ink}" stop-opacity="0.14"/></linearGradient></defs>"##,
            o_light = o.light,
            pk_ink = pk.ink,
        );
    let diamond_rim = inner_top_rim("add", &diamond, "#ffffff", 0.54, 1.5, None);
    let diamond_out = subtle_contour_stroke("add", &diamond, &pk.ink, 0.10, 0.26, 0.70, None);
    let chevron_rim = inner_top_rim("adc", &chevron, "#ffffff", 0.52, 1.4, None);
    let chevron_out = subtle_contour_stroke("adc", &chevron, &pk.ink, 0.10, 0.26, 0.70, None);
    let base_left_out = subtle_contour_stroke("addb", &d_base, &pk.ink, 0.0, 0.30, 0.70, None);
    let base_right_out = subtle_contour_stroke("adcb", &c_base, &pk.ink, 0.0, 0.30, 0.70, None);
    format!(
        r#"{defs}{shadow}<path d="{d_base}" fill="url(#ade)"/>{base_left_out}<path d="{c_base}" fill="url(#ade)"/>{base_right_out}<path d="{diamond}" fill="url(#adf)"/><path d="{diamond}" fill="url(#adw)"/><path d="{diamond}" fill="url(#adg)"/><path d="{diamond}" fill="url(#ads)"/>{diamond_rim}{diamond_out}<path d="{chevron}" fill="url(#adf)"/><path d="{chevron}" fill="url(#adw)"/><path d="{chevron}" fill="url(#adg)"/><path d="{chevron}" fill="url(#ads)"/>{chevron_rim}{chevron_out}"#
    )
}
