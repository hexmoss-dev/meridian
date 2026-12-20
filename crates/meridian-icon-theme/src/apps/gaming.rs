//! Gaming launchers, emulators, GPU tuning, and game-streaming app icons as
//! free sculpted silhouettes.

use std::fmt::Write as _;

use super::{AliasGroup, AppIcon, dark_metal, dgrad, satin_shape, silver_metal, vgrad, vgrad3};
use crate::{
    draw::{
        circ, f2, fill, fill_with, ground_shadow, inner_top_rim, line, rect, rounded_star, rr,
        subtle_contour_stroke,
    },
    marks::{arc_band, capsule, on_circle, rounded_poly},
    tones::{Tones, graphite as gr},
};

pub const LINKS: &[AliasGroup] = &[
    (
        "steam",
        &[
            "com.valvesoftware.Steam",
            "steam-launcher",
            "steam-icon",
            "steampowered",
            "steamlink",
            "com.valvesoftware.SteamLink",
        ],
    ),
    ("lutris", &["net.lutris.Lutris"]),
    (
        "heroic",
        &["com.heroicgameslauncher.hgl", "appimagekit-heroic"],
    ),
    ("modrinth", &["com.modrinth.ModrinthApp"]),
    ("minecraft", &["com.mojang.Minecraft", "minecraft-launcher"]),
    (
        "retroarch",
        &[
            "org.libretro.RetroArch",
            "com.libretro.RetroArch",
            "appimagekit-retroarch",
            "steam_icon_1118310",
        ],
    ),
    ("dolphin-emu", &["org.DolphinEmu.dolphin-emu"]),
    ("PCSX2", &["net.pcsx2.PCSX2", "pcsx2", "appimagekit-PCSX2"]),
    ("rpcs3", &["net.rpcs3.RPCS3", "appimagekit-rpcs3"]),
    (
        "duckstation",
        &[
            "org.duckstation.DuckStation",
            "duckstation-qt",
            "duckstation-sdl",
            "appimagekit-duckstation-qt",
        ],
    ),
    ("ryujinx", &["org.ryujinx.Ryujinx"]),
    ("citra", &["org.citra_emu.citra"]),
    ("cemu", &["info.cemu.Cemu", "Cemu"]),
    ("ppsspp", &["org.ppsspp.PPSSPP"]),
    ("mgba", &["io.mgba.mGBA"]),
    ("snes9x", &["com.snes9x.Snes9x"]),
    (
        "dosbox",
        &[
            "com.dosbox.DOSBox",
            "dosbox-staging",
            "org.dosbox-staging.dosbox-staging",
            "dosbox-x",
            "com.dosbox_x.DOSBox-X",
        ],
    ),
    (
        "nvidia",
        &[
            "nvidia-settings",
            "nvidia-x-server-settings",
            "nvidia-drivers-settings",
        ],
    ),
    ("net.davidotek.pupgui2", &["protonup-qt"]),
    (
        "wine",
        &[
            "org.winehq.Wine",
            "bottles_wine",
            "winecfg",
            "wine-winecfg",
            "wine-uninstaller",
            "msiexec",
        ],
    ),
    ("winetricks", &["bottles_winetricks"]),
    (
        "openrgb",
        &["org.openrgb.OpenRGB", "OpenRGB", "appimagekit-OpenRGB"],
    ),
    (
        "preferences-desktop-gaming",
        &[
            "org.gnome.Games",
            "applications-games",
            "input-gamepad",
            "input-joystick",
        ],
    ),
    (
        "moonlight",
        &["com.moonlight_stream.Moonlight", "appimagekit-moonlight"],
    ),
    ("parsec", &["com.parsecgaming.parsec"]),
    ("osu", &["sh.ppy.osu", "osu-lazer"]),
];

pub fn icons() -> Vec<AppIcon> {
    vec![
        ("steam", steam()),
        ("lutris", lutris()),
        ("heroic", heroic()),
        ("com.usebottles.bottles", bottles()),
        ("org.prismlauncher.PrismLauncher", prism_launcher()),
        ("modrinth", modrinth()),
        ("minecraft", minecraft()),
        ("retroarch", retroarch()),
        ("dolphin-emu", dolphin_emu()),
        ("PCSX2", pcsx2()),
        ("rpcs3", rpcs3()),
        ("duckstation", duckstation()),
        ("ryujinx", ryujinx()),
        ("citra", citra()),
        ("cemu", cemu()),
        ("ppsspp", ppsspp()),
        ("mgba", mgba()),
        ("net.kuribo64.melonDS", melon_ds()),
        ("snes9x", snes9x()),
        ("dosbox", dosbox()),
        ("goverlay", goverlay()),
        ("corectrl", corectrl()),
        ("nvidia", nvidia()),
        ("net.davidotek.pupgui2", pupgui2()),
        ("wine", wine()),
        ("winetricks", winetricks()),
        ("itch", itch()),
        ("openrgb", openrgb()),
        ("org.coolercontrol.CoolerControl", cooler_control()),
        ("org.freedesktop.Piper", piper()),
        ("preferences-desktop-gaming", gaming_gamepad()),
        ("moonlight", moonlight()),
        ("parsec", parsec()),
        ("osu", osu()),
    ]
}

fn disc_base(id: &str, top: &str, bottom: &str, contour: &str) -> String {
    let disc = circ(32.0, 32.0, 25.4);
    ground_shadow(id, 32.0, 58.6, 17.5, 1.9, 0.22) + &satin_shape(id, &disc, top, bottom, contour)
}

fn diag_satin(id: &str, path_d: &str, top_left: &str, bottom_right: &str, contour: &str) -> String {
    dgrad(id, top_left, bottom_right)
        + &format!(r#"<path d="{path_d}" fill="url(#{id})"/>"#)
        + &inner_top_rim(id, path_d, "#ffffff", 0.34, 1.5, None)
        + &subtle_contour_stroke(id, path_d, contour, 0.10, 0.28, 0.75, None)
}

fn silver_satin(id: &str, path_d: &str, contour: &str) -> String {
    silver_metal(id)
        + &format!(r#"<path d="{path_d}" fill="url(#{id})"/>"#)
        + &inner_top_rim(id, path_d, "#ffffff", 0.44, 1.5, None)
        + &subtle_contour_stroke(id, path_d, contour, 0.10, 0.28, 0.75, None)
}

fn dark_satin(id: &str, path_d: &str) -> String {
    dark_metal(id)
        + &format!(r#"<path d="{path_d}" fill="url(#{id})"/>"#)
        + &inner_top_rim(id, path_d, gr::HI, 0.28, 1.5, None)
        + &subtle_contour_stroke(id, path_d, gr::INK, 0.14, 0.34, 0.75, None)
}

fn clip_def(id: &str, path_d: &str) -> String {
    format!(r#"<defs><clipPath id="{id}"><path d="{path_d}"/></clipPath></defs>"#)
}

fn wedge_sector(cx: f64, cy: f64, r_in: f64, r_out: f64, start: f64, end: f64) -> String {
    let out_start = on_circle(cx, cy, r_out, start);
    let out_end = on_circle(cx, cy, r_out, end);
    let in_end = on_circle(cx, cy, r_in, end);
    let in_start = on_circle(cx, cy, r_in, start);
    let large = u8::from(end - start > 180.0);
    let (ro, ri) = (f2(r_out), f2(r_in));
    format!(
        "M{} {}A{ro} {ro} 0 {large} 1 {} {}L{} {}A{ri} {ri} 0 {large} 0 {} {}Z",
        f2(out_start.0),
        f2(out_start.1),
        f2(out_end.0),
        f2(out_end.1),
        f2(in_end.0),
        f2(in_end.1),
        f2(in_start.0),
        f2(in_start.1),
    )
}

fn dpad_path(cx: f64, cy: f64, half_span: f64, half_bar: f64, corner_r: f64) -> String {
    let points = [
        (cx - half_bar, cy - half_span),
        (cx + half_bar, cy - half_span),
        (cx + half_bar, cy - half_bar),
        (cx + half_span, cy - half_bar),
        (cx + half_span, cy + half_bar),
        (cx + half_bar, cy + half_bar),
        (cx + half_bar, cy + half_span),
        (cx - half_bar, cy + half_span),
        (cx - half_bar, cy + half_bar),
        (cx - half_span, cy + half_bar),
        (cx - half_span, cy - half_bar),
        (cx - half_bar, cy - half_bar),
    ];
    rounded_poly(&points, corner_r)
}

fn button_diamond(cx: f64, cy: f64, spread: f64, btn_r: f64, colors: [&str; 4]) -> String {
    let offsets = [(0.0, -spread), (spread, 0.0), (0.0, spread), (-spread, 0.0)];
    let mut out = String::new();
    for ((dx, dy), color) in offsets.into_iter().zip(colors) {
        let _ = write!(
            out,
            r#"<circle cx="{}" cy="{}" r="{}" fill="{color}"/>"#,
            f2(cx + dx),
            f2(cy + dy),
            f2(btn_r),
        );
    }
    out
}

fn fan_blades(cx: f64, cy: f64, hub_r: f64, tip_r: f64, count: u32, fill_ref: &str) -> String {
    let step = 360.0 / f64::from(count);
    let mut out = String::new();
    for index in 0..count {
        let base_deg = f64::from(index) * step - 90.0;
        let root_lead = on_circle(cx, cy, hub_r, base_deg - 10.0);
        let mid_lead = on_circle(cx, cy, f64::midpoint(hub_r, tip_r), base_deg + 8.0);
        let tip_lead = on_circle(cx, cy, tip_r, base_deg + 28.0);
        let tip_trail = on_circle(cx, cy, tip_r * 0.92, base_deg + 50.0);
        let mid_trail = on_circle(cx, cy, f64::midpoint(hub_r, tip_r) * 0.95, base_deg + 32.0);
        let root_trail = on_circle(cx, cy, hub_r, base_deg + 18.0);
        let blade = format!(
            "M{} {}Q{} {} {} {}A{} {} 0 0 1 {} {}Q{} {} {} {}Z",
            f2(root_lead.0),
            f2(root_lead.1),
            f2(mid_lead.0),
            f2(mid_lead.1),
            f2(tip_lead.0),
            f2(tip_lead.1),
            f2(tip_r),
            f2(tip_r),
            f2(tip_trail.0),
            f2(tip_trail.1),
            f2(mid_trail.0),
            f2(mid_trail.1),
            f2(root_trail.0),
            f2(root_trail.1),
        );
        let _ = write!(
            out,
            r#"<path d="{blade}" fill="{fill_ref}" stroke="{ink}" stroke-opacity="0.24" stroke-width="0.6"/>"#,
            ink = gr::INK,
        );
    }
    out
}

struct IsoCube {
    outline: String,
    top: String,
    left: String,
    right: String,
}

fn iso_cube(cx: f64, cy: f64, rx: f64, ry: f64, side_h: f64) -> IsoCube {
    let half_h = ry + side_h * 0.5;
    let top_y = cy - half_h;
    let upper_y = top_y + ry;
    let center_y = upper_y + ry;
    let lower_y = upper_y + side_h;
    let bottom_y = center_y + side_h;
    let outline = rounded_poly(
        &[
            (cx, top_y),
            (cx + rx, upper_y),
            (cx + rx, lower_y),
            (cx, bottom_y),
            (cx - rx, lower_y),
            (cx - rx, upper_y),
        ],
        1.8,
    );
    let top = format!(
        "M{} {}L{} {}L{} {}L{} {}Z",
        f2(cx),
        f2(top_y),
        f2(cx + rx),
        f2(upper_y),
        f2(cx),
        f2(center_y),
        f2(cx - rx),
        f2(upper_y),
    );
    let left = format!(
        "M{} {}L{} {}L{} {}L{} {}Z",
        f2(cx - rx),
        f2(upper_y),
        f2(cx),
        f2(center_y),
        f2(cx),
        f2(bottom_y),
        f2(cx - rx),
        f2(lower_y),
    );
    let right = format!(
        "M{} {}L{} {}L{} {}L{} {}Z",
        f2(cx),
        f2(center_y),
        f2(cx + rx),
        f2(upper_y),
        f2(cx + rx),
        f2(lower_y),
        f2(cx),
        f2(bottom_y),
    );
    IsoCube {
        outline,
        top,
        left,
        right,
    }
}

fn bitangent_hull(wheel: (f64, f64), wheel_r: f64, pivot: (f64, f64), pivot_r: f64) -> String {
    let dx = pivot.0 - wheel.0;
    let dy = pivot.1 - wheel.1;
    let dist = dx.hypot(dy);
    let theta = dy.atan2(dx);
    let phi = ((wheel_r - pivot_r) / dist).acos();
    let pt = |center: (f64, f64), radius: f64, angle: f64| {
        let (sin, cos) = angle.sin_cos();
        (center.0 + radius * cos, center.1 + radius * sin)
    };
    let upper_angle = theta + phi;
    let lower_angle = theta - phi;
    let wheel_upper = pt(wheel, wheel_r, upper_angle);
    let pivot_upper = pt(pivot, pivot_r, upper_angle);
    let wheel_lower = pt(wheel, wheel_r, lower_angle);
    let pivot_lower = pt(pivot, pivot_r, lower_angle);
    let wheel_arc = f2(wheel_r);
    let pivot_arc = f2(pivot_r);
    format!(
        "M{} {}L{} {}A{wheel_arc} {wheel_arc} 0 1 1 {} {}L{} {}A{pivot_arc} {pivot_arc} 0 0 1 {} {}Z",
        f2(pivot_upper.0),
        f2(pivot_upper.1),
        f2(wheel_upper.0),
        f2(wheel_upper.1),
        f2(wheel_lower.0),
        f2(wheel_lower.1),
        f2(pivot_lower.0),
        f2(pivot_lower.1),
        f2(pivot_upper.0),
        f2(pivot_upper.1),
    )
}

fn steam_crank_arm(pivot: (f64, f64), left_x: f64, angle_deg: f64, half_w: f64) -> String {
    let (sin, cos) = angle_deg.to_radians().sin_cos();
    let top_x = pivot.0 + half_w * sin;
    let top_y = pivot.1 - half_w * cos;
    let bot_x = pivot.0 - half_w * sin;
    let bot_y = pivot.1 + half_w * cos;
    let left_top_y = top_y - (top_x - left_x) / cos * sin;
    let left_bot_y = bot_y - (bot_x - left_x) / cos * sin;
    let rad = f2(half_w);
    format!(
        "M{} {}L{} {}A{rad} {rad} 0 0 1 {} {}L{} {}Z",
        f2(left_x),
        f2(left_top_y),
        f2(top_x),
        f2(top_y),
        f2(bot_x),
        f2(bot_y),
        f2(left_x),
        f2(left_bot_y),
    )
}

fn steam() -> String {
    const WHEEL: (f64, f64) = (38.8, 24.4);
    const PIVOT: (f64, f64) = (23.2, 41.0);
    let blue = Tones::app("blue");
    let disc = circ(32.0, 32.0, 25.5);
    let shadow = ground_shadow("st", 32.0, 58.6, 17.5, 1.9, 0.22);
    let grad = format!(
        r#"<defs><linearGradient id="stb" gradientUnits="userSpaceOnUse" x1="32" y1="6.5" x2="32" y2="57.5"><stop offset="0%" stop-color="{light}"/><stop offset="52%" stop-color="{base}"/><stop offset="100%" stop-color="{deep}"/></linearGradient></defs>"#,
        light = blue.light,
        base = blue.base,
        deep = blue.deep,
    );
    let clip = clip_def("stc", &disc);
    let rim = inner_top_rim("str", &disc, "#ffffff", 0.36, 1.5, None);
    let contour = subtle_contour_stroke("stk", &disc, &blue.ink, 0.12, 0.30, 0.75, None);
    let piston = bitangent_hull(WHEEL, 9.0, PIVOT, 6.2);
    let arm_cut = steam_crank_arm(PIVOT, 6.5, 22.0, 4.6);
    let arm = steam_crank_arm(PIVOT, 6.5, 22.0, 3.0);
    format!(
        r##"{grad}{clip}{shadow}<path d="{disc}" fill="url(#stb)"/><g clip-path="url(#stc)"><path d="{piston}" fill="{ink}" opacity="0.22" transform="translate(0 1.2)"/><path d="{piston}" fill="#ffffff"/><circle cx="38.8" cy="24.4" r="6.6" fill="url(#stb)"/><circle cx="38.8" cy="25.2" r="4.2" fill="{ink}" opacity="0.20"/><circle cx="38.8" cy="24.4" r="4.2" fill="#ffffff"/><path d="{arm_cut}" fill="url(#stb)"/><path d="{arm}" fill="{ink}" opacity="0.20" transform="translate(0 0.9)"/><path d="{arm}" fill="#ffffff"/></g>{rim}{contour}"##,
        ink = blue.ink,
    )
}

fn lutris() -> String {
    let amber = Tones::app("amber");
    let orange = Tones::app("orange");
    let shadow = ground_shadow("lu", 32.0, 58.6, 17.5, 1.9, 0.22);
    let orb = circ(35.0, 36.0, 15.0);
    let orb_grad = format!(
        r#"<defs><radialGradient id="luo" cx="38%" cy="30%" r="68%"><stop offset="0%" stop-color="{light}"/><stop offset="56%" stop-color="{base}"/><stop offset="100%" stop-color="{deep}"/></radialGradient></defs>"#,
        light = amber.light,
        base = orange.base,
        deep = orange.deep,
    );
    let orb_contour = subtle_contour_stroke("luo", &orb, &orange.ink, 0.10, 0.28, 0.75, None);
    let otter = concat!(
        "M48.0 13.0C51.4 13.8 54.4 15.6 54.6 18.2",
        "C54.8 20.6 51.8 22.8 47.0 23.4",
        "C42.6 24.0 38.4 22.6 33.4 22.8",
        "C24.4 23.2 19.6 29.6 20.2 37.8",
        "C20.8 45.2 26.8 50.4 35.6 50.6",
        "C42.4 50.8 47.6 48.2 51.2 44.2",
        "C52.4 45.4 51.8 48.0 49.6 50.2",
        "C44.8 54.8 38.4 56.8 31.4 56.8",
        "C17.6 56.8 7.6 46.6 7.6 32.8",
        "C7.6 18.4 18.6 7.4 33.4 7.4",
        "C39.8 7.4 44.6 9.6 48.0 13.0Z",
    );
    let chest = concat!(
        "M54.6 18.2C54.8 20.6 51.8 22.8 47.0 23.4",
        "C42.6 24.0 38.4 22.6 33.4 22.8",
        "C24.4 23.2 19.6 29.6 20.2 37.8",
        "C20.8 45.2 26.8 50.4 35.6 50.6",
        "C42.4 50.8 47.6 48.2 51.2 44.2",
        "C51.6 46.2 50.6 48.8 48.4 50.8",
        "C43.6 53.6 37.8 54.4 31.8 53.8",
        "C21.6 52.8 15.6 45.4 15.4 35.4",
        "C15.2 26.2 21.0 19.8 31.4 19.0",
        "C37.2 18.6 41.4 19.6 45.4 17.6",
        "C48.4 16.0 52.4 16.0 54.6 18.2Z",
    );
    let fur_grad = vgrad3("luf", &amber.base, &amber.deep, &amber.ink);
    let cream_grad = vgrad("lub", "#ffffff", &amber.pale);
    let otter_clip = clip_def("luc", otter);
    let otter_rim = inner_top_rim("lur", otter, "#ffffff", 0.34, 1.5, None);
    let otter_contour = subtle_contour_stroke("luk", otter, &amber.ink, 0.12, 0.32, 0.75, None);
    let paw = "M23.4 23.8C26.4 22.4 30.2 24.2 30.6 27.0C30.8 29.0 28.4 30.4 25.8 29.6C23.0 28.8 21.4 25.0 23.4 23.8Z";
    let smile = line("M47.4 20.6Q50.4 21.2 52.4 19.6", &amber.ink, 0.9, "round");
    format!(
        r##"{orb_grad}{fur_grad}{cream_grad}{otter_clip}{shadow}<path d="{orb}" fill="url(#luo)"/><ellipse cx="31.2" cy="29.4" rx="6.2" ry="3.8" fill="#ffffff" fill-opacity="0.22" transform="rotate(-22 31.2 29.4)"/>{orb_contour}<circle cx="43.0" cy="10.2" r="2.7" fill="{aink}"/><path d="{otter}" fill="{oink}" opacity="0.24" transform="translate(0 1.2)"/><path d="{otter}" fill="url(#luf)"/><g clip-path="url(#luc)"><path d="{chest}" fill="url(#lub)"/></g>{otter_rim}{otter_contour}<circle cx="35.2" cy="11.4" r="3.0" fill="{adeep}" stroke="{aink}" stroke-opacity="0.30" stroke-width="0.7"/><circle cx="35.4" cy="11.6" r="1.4" fill="{aink}"/><path d="{paw}" fill="{oink}" opacity="0.22" transform="translate(0 0.9)"/><path d="{paw}" fill="{adeep}" stroke="{aink}" stroke-opacity="0.28" stroke-width="0.7"/><ellipse cx="53.2" cy="17.8" rx="2.2" ry="1.7" fill="{ink}"/><circle cx="52.6" cy="17.2" r="0.6" fill="#ffffff" opacity="0.75"/><circle cx="45.2" cy="14.8" r="2.0" fill="{ink}"/><circle cx="45.8" cy="14.1" r="0.7" fill="#ffffff"/><g opacity="0.52">{smile}</g>"##,
        aink = amber.ink,
        adeep = amber.deep,
        oink = orange.ink,
        ink = gr::INK,
    )
}

fn heroic() -> String {
    let teal = Tones::app("teal");
    let blue = Tones::app("blue");
    let shield = rounded_poly(
        &[
            (32.0, 6.8),
            (51.8, 11.4),
            (46.8, 43.2),
            (32.0, 57.0),
            (17.2, 43.2),
            (12.2, 11.4),
        ],
        2.2,
    );
    let left_facet = "M12.2 6.8H32.0V57.0H12.2Z";
    let right_facet = "M32.0 6.8H51.8V57.0H32.0Z";
    let shadow = ground_shadow("hr", 32.0, 58.4, 13.5, 1.9, 0.22);
    let grad_base = vgrad3("hrb", &teal.light, &blue.light, &blue.base);
    let sword_dark = vgrad("hrd", gr::MID_DARK, gr::INK);
    let blade_sheen = vgrad("hrm", "#ffffff", gr::HI);
    let clip = clip_def("hrc", &shield);
    let rim = inner_top_rim("hri", &shield, "#ffffff", 0.44, 1.5, None);
    let contour = subtle_contour_stroke("hrk", &shield, &blue.ink, 0.10, 0.28, 0.75, None);
    let blade = "M32.0 13.4L35.2 18.6L34.4 38.2H29.6L28.8 18.6Z";
    let blade_left = "M32.0 13.4L28.8 18.6L29.6 38.2H32.0Z";
    let guard = rounded_poly(
        &[(23.2, 38.0), (40.8, 38.0), (39.4, 41.2), (24.6, 41.2)],
        0.9,
    );
    let hilt = rr(30.2, 40.8, 3.6, 6.8, 1.0);
    let pommel = rounded_poly(
        &[(32.0, 46.6), (34.8, 49.2), (32.0, 51.8), (29.2, 49.2)],
        0.7,
    );
    let guard_glint = line("M24.2 38.6H39.8", "#ffffff", 0.75, "round");
    format!(
        r##"{grad_base}{sword_dark}{blade_sheen}{clip}{shadow}<g clip-path="url(#hrc)"><path d="{shield}" fill="url(#hrb)"/><path d="{left_facet}" fill="#ffffff" opacity="0.16"/><path d="{right_facet}" fill="{bbase}" opacity="0.24"/><path d="M32 7.4V56.4" fill="none" stroke="#ffffff" stroke-opacity="0.26" stroke-width="0.8"/></g>{rim}{contour}<g fill="{bink}" opacity="0.20" transform="translate(0 1.0)"><path d="{blade}"/><path d="{guard}"/><path d="{hilt}"/><path d="{pommel}"/></g><g fill="url(#hrd)"><path d="{blade}"/><path d="{guard}"/><path d="{hilt}"/><path d="{pommel}"/></g><path d="{blade_left}" fill="url(#hrm)" opacity="0.26"/><g opacity="0.28">{guard_glint}</g>"##,
        bbase = blue.base,
        bink = blue.ink,
    )
}

fn potion_bottle(id: &str, cx: f64, top_y: f64, width: f64, liquid_tones: [&str; 3]) -> String {
    let [liquid_top, liquid_bottom, contour] = liquid_tones;
    let amber = Tones::app("amber");
    let half_w = width * 0.5;
    let neck_half = width * 0.22;
    let cork_h = 4.2;
    let neck_top = top_y + cork_h - 0.6;
    let shoulder_y = neck_top + 6.0;
    let bottom_y = 53.4;
    let body = format!(
        "M{} {}H{}V{}C{} {} {} {} {} {}V{}A4.4 4.4 0 0 1 {} {}H{}A4.4 4.4 0 0 1 {} {}V{}C{} {} {} {} {} {}Z",
        f2(cx - neck_half),
        f2(neck_top),
        f2(cx + neck_half),
        f2(neck_top + 3.2),
        f2(cx + neck_half),
        f2(shoulder_y),
        f2(cx + half_w),
        f2(shoulder_y + 1.4),
        f2(cx + half_w),
        f2(shoulder_y + 6.4),
        f2(bottom_y - 4.4),
        f2(cx + half_w - 4.4),
        f2(bottom_y),
        f2(cx - half_w + 4.4),
        f2(cx - half_w),
        f2(bottom_y - 4.4),
        f2(shoulder_y + 6.4),
        f2(cx - half_w),
        f2(shoulder_y + 1.4),
        f2(cx - neck_half),
        f2(shoulder_y),
        f2(cx - neck_half),
        f2(neck_top + 3.2),
    );
    let cork = rr(
        cx - neck_half + 0.6,
        top_y,
        neck_half * 2.0 - 1.2,
        cork_h,
        1.2,
    );
    let lip = rr(
        cx - neck_half - 1.0,
        neck_top - 0.4,
        neck_half * 2.0 + 2.0,
        2.2,
        1.0,
    );
    let liquid_y = shoulder_y + 8.6;
    let liquid = rect(
        cx - half_w - 1.0,
        liquid_y,
        width + 2.0,
        bottom_y - liquid_y + 1.0,
    );
    let glint = rr(
        cx - half_w + 2.4,
        shoulder_y + 8.0,
        2.4,
        bottom_y - shoulder_y - 13.0,
        1.2,
    );
    let grad = vgrad(id, liquid_top, liquid_bottom);
    let glass = vgrad(&format!("{id}g"), gr::HI, gr::LIGHT);
    let clip = clip_def(&format!("{id}c"), &body);
    let rim = inner_top_rim(&format!("{id}r"), &body, "#ffffff", 0.42, 1.3, None);
    let stroke = subtle_contour_stroke(&format!("{id}k"), &body, contour, 0.12, 0.28, 0.72, None);
    format!(
        r##"{grad}{glass}{clip}<path d="{cork}" fill="{cork_col}"/><path d="{body}" fill="url(#{id}g)"/><g clip-path="url(#{id}c)"><path d="{liquid}" fill="url(#{id})"/><ellipse cx="{}" cy="{}" rx="{}" ry="1.8" fill="#ffffff" fill-opacity="0.28"/><path d="{glint}" fill="#ffffff" fill-opacity="0.24"/></g><path d="{lip}" fill="{lip_col}"/>{rim}{stroke}"##,
        f2(cx),
        f2(liquid_y),
        f2(half_w - 1.2),
        cork_col = amber.base,
        lip_col = gr::PAGE,
    )
}

fn bottles() -> String {
    let blue = Tones::app("blue");
    let amber = Tones::app("amber");
    let orange = Tones::app("orange");
    let pink = Tones::app("pink");
    let shadow = ground_shadow("bt", 32.0, 55.0, 22.0, 1.9, 0.22);
    let blue_bottle = potion_bottle(
        "btl",
        13.6,
        15.0,
        15.6,
        [&blue.light, &blue.deep, &blue.ink],
    );
    let pink_bottle = potion_bottle(
        "btr",
        50.4,
        15.0,
        15.6,
        [&pink.light, &pink.deep, &pink.ink],
    );
    let amber_bottle = potion_bottle(
        "btm",
        32.0,
        10.6,
        18.0,
        [&amber.light, &orange.base, &orange.ink],
    );
    format!("{shadow}{blue_bottle}{pink_bottle}{amber_bottle}")
}

fn prism_launcher() -> String {
    let green = Tones::app("green");
    let teal = Tones::app("teal");
    let blue = Tones::app("blue");
    let violet = Tones::app("violet");
    let pink = Tones::app("pink");
    let amber = Tones::app("amber");
    let orange = Tones::app("orange");
    let slate = Tones::app("slate");
    let verts: Vec<(f64, f64)> = (0..6)
        .map(|idx| on_circle(32.0, 32.0, 25.6, f64::from(idx) * 60.0 - 90.0))
        .collect();
    let hex = rounded_poly(&verts, 2.8);
    let shadow = ground_shadow("pr", 32.0, 58.6, 17.5, 1.9, 0.22);
    let clip = clip_def("prc", &hex);
    let rim = inner_top_rim("pri", &hex, "#ffffff", 0.42, 1.5, None);
    let contour = subtle_contour_stroke("prk", &hex, &slate.ink, 0.12, 0.30, 0.75, None);
    let palette = [
        (&amber.light, &orange.base),
        (&pink.light, &pink.base),
        (&violet.light, &violet.deep),
        (&blue.light, &blue.deep),
        (&teal.light, &teal.base),
        (&green.light, &green.base),
    ];
    let mut grads = String::new();
    let mut sectors = String::new();
    for (idx, (light, dark)) in palette.into_iter().enumerate() {
        let v0 = verts[idx];
        let v1 = verts[(idx + 1) % 6];
        let gid = format!("pr{idx}");
        grads.push_str(&vgrad(&gid, light, dark));
        let _ = write!(
            sectors,
            r#"<path d="M32 32L{} {}L{} {}Z" fill="url(#{gid})"/>"#,
            f2(v0.0),
            f2(v0.1),
            f2(v1.0),
            f2(v1.1),
        );
    }
    let cube = iso_cube(32.0, 32.0, 10.91, 6.3, 12.6);
    let cube_clip = clip_def("prq", &cube.outline);
    let cube_contour =
        subtle_contour_stroke("prq", &cube.outline, gr::DEEP, 0.12, 0.32, 0.75, None);
    format!(
        r##"{grads}{clip}{cube_clip}{shadow}<g clip-path="url(#prc)">{sectors}</g>{rim}{contour}<path d="{outline}" fill="{ink}" opacity="0.26" transform="translate(0 1.2)"/><g clip-path="url(#prq)"><path d="{top}" fill="#ffffff"/><path d="{left}" fill="{page}"/><path d="{right}" fill="{light}"/><path d="M21.1 25.7L32 32L42.9 25.7M32 32V44.6" fill="none" stroke="#ffffff" stroke-opacity="0.45" stroke-width="0.7"/></g>{cube_contour}"##,
        outline = cube.outline,
        top = cube.top,
        left = cube.left,
        right = cube.right,
        ink = gr::INK,
        page = gr::PAGE,
        light = gr::LIGHT,
    )
}

fn modrinth() -> String {
    const AXIS_DEG: f64 = 46.0;
    const GAP_HALF_DEG: f64 = 27.0;
    let green = Tones::app("green");
    let base = disc_base("mr", &green.base, &green.deep, &green.ink);
    let ring = arc_band(
        32.0,
        32.0,
        16.0,
        3.8,
        AXIS_DEG + GAP_HALF_DEG,
        AXIS_DEG + 360.0 - GAP_HALF_DEG,
    );
    let (sin, cos) = AXIS_DEG.to_radians().sin_cos();
    let rotate =
        |dx: f64, dy: f64, ox: f64, oy: f64| (ox + dx * cos - dy * sin, oy + dx * sin + dy * cos);
    let handle_start = on_circle(32.0, 32.0, 3.2, AXIS_DEG);
    let handle_end = on_circle(32.0, 32.0, 17.6, AXIS_DEG);
    let (nx, ny) = (-sin * 2.4, cos * 2.4);
    let handle = rounded_poly(
        &[
            (handle_start.0 + nx, handle_start.1 + ny),
            (handle_end.0 + nx, handle_end.1 + ny),
            (handle_end.0 - nx, handle_end.1 - ny),
            (handle_start.0 - nx, handle_start.1 - ny),
        ],
        1.6,
    );
    let jaw_origin = on_circle(32.0, 32.0, -1.5, AXIS_DEG);
    let jaw_pts = [
        (-8.2, -6.8),
        (-1.8, -8.8),
        (5.8, -5.8),
        (7.2, 0.0),
        (5.8, 5.8),
        (-1.8, 8.8),
        (-8.2, 6.8),
        (-8.6, 3.4),
        (-2.2, 4.3),
        (1.8, 2.1),
        (1.8, -2.1),
        (-2.2, -4.3),
        (-8.6, -3.4),
    ]
    .map(|(dx, dy)| rotate(dx, dy, jaw_origin.0, jaw_origin.1));
    let jaw = rounded_poly(&jaw_pts, 1.1);
    format!(
        r##"{base}<g fill="{ink}" opacity="0.22" transform="translate(0 1.1)"><path d="{ring}"/><path d="{handle}"/><path d="{jaw}"/></g><g fill="#ffffff"><path d="{ring}"/><path d="{handle}"/><path d="{jaw}"/></g>"##,
        ink = green.ink,
    )
}

fn minecraft() -> String {
    let green = Tones::app("green");
    let amber = Tones::app("amber");
    let cube = iso_cube(32.0, 32.0, 24.4, 12.95, 25.9);
    let shadow = ground_shadow("mc", 32.0, 58.6, 18.5, 1.9, 0.22);
    let top_grad = vgrad("mct", &green.light, &green.base);
    let left_grad = vgrad("mcl", &amber.base, &amber.deep);
    let right_grad = vgrad("mcr", &amber.deep, &amber.ink);
    let clip = clip_def("mcc", &cube.outline);
    let rim = inner_top_rim("mci", &cube.outline, "#ffffff", 0.36, 1.5, None);
    let contour = subtle_contour_stroke("mck", &cube.outline, &amber.ink, 0.12, 0.32, 0.75, None);
    let left_grass = concat!(
        "M7.6 19.0L32 32V40.4L26.0 37.3V34.0L19.8 30.8V35.2",
        "L13.6 32.0V27.6L7.6 24.5Z",
    );
    let right_grass = concat!(
        "M32 32L56.4 19.0V25.2L50.4 28.3V32.4L44.2 35.6V31.4",
        "L38.0 34.6V39.2L32 42.3Z",
    );
    let soil_patches = concat!(
        "M13.6 38.4L19.8 41.6V47.6L13.6 44.4Z",
        "M38.0 43.2L44.2 40.0V46.0L38.0 49.2Z",
        "M46.4 33.4L52.0 30.5V36.0L46.4 38.9Z",
    );
    let top_tile = "M24.0 15.0L32.0 10.8L40.0 15.0L32.0 19.2Z";
    format!(
        r#"{top_grad}{left_grad}{right_grad}{clip}{shadow}<g clip-path="url(#mcc)"><path d="{top}" fill="url(#mct)"/><path d="{left}" fill="url(#mcl)"/><path d="{right}" fill="url(#mcr)"/><path d="{top_tile}" fill="{gpale}" opacity="0.24"/><path d="{soil_patches}" fill="{aink}" opacity="0.28"/><path d="{left_grass}" fill="{gbase}"/><path d="{right_grass}" fill="{gdeep}"/><path d="M7.6 19.0L32 32L56.4 19.0" fill="none" stroke="{gpale}" stroke-opacity="0.34" stroke-width="0.9"/></g>{rim}{contour}"#,
        top = cube.top,
        left = cube.left,
        right = cube.right,
        gpale = green.pale,
        gbase = green.base,
        gdeep = green.deep,
        aink = amber.ink,
    )
}

fn retroarch() -> String {
    let left_edge = 5.6;
    let top_edge = 12.8;
    let cell = 4.8;
    let pt = |col: f64, row: f64| (left_edge + col * cell, top_edge + row * cell);
    let outline = rounded_poly(
        &[
            pt(2.0, 0.0),
            pt(3.2, 0.0),
            pt(3.2, 1.6),
            pt(4.0, 1.6),
            pt(4.0, 2.0),
            pt(7.0, 2.0),
            pt(7.0, 1.6),
            pt(7.8, 1.6),
            pt(7.8, 0.0),
            pt(9.0, 0.0),
            pt(9.0, 2.0),
            pt(9.8, 2.0),
            pt(9.8, 3.0),
            pt(11.0, 3.0),
            pt(11.0, 6.6),
            pt(9.8, 6.6),
            pt(9.8, 5.0),
            pt(9.0, 5.0),
            pt(9.0, 6.8),
            pt(7.8, 6.8),
            pt(7.8, 8.0),
            pt(6.0, 8.0),
            pt(6.0, 6.2),
            pt(5.0, 6.2),
            pt(5.0, 8.0),
            pt(3.2, 8.0),
            pt(3.2, 6.8),
            pt(2.0, 6.8),
            pt(2.0, 5.0),
            pt(1.2, 5.0),
            pt(1.2, 6.6),
            pt(0.0, 6.6),
            pt(0.0, 3.0),
            pt(1.2, 3.0),
            pt(1.2, 2.0),
            pt(2.0, 2.0),
        ],
        0.9,
    );
    let shadow = ground_shadow("ra", 32.0, 54.4, 21.0, 1.9, 0.22);
    let body = silver_satin("rab", &outline, gr::DEEP);
    let left_eye = rr(
        left_edge + 2.8 * cell,
        top_edge + 3.2 * cell,
        1.2 * cell,
        1.2 * cell,
        1.0,
    );
    let right_eye = rr(
        left_edge + 7.0 * cell,
        top_edge + 3.2 * cell,
        1.2 * cell,
        1.2 * cell,
        1.0,
    );
    format!(
        r##"{shadow}{body}<path d="{left_eye}" fill="{ink}"/><path d="{right_eye}" fill="{ink}"/><path d="{left_eye}" fill="none" stroke="#ffffff" stroke-opacity="0.34" stroke-width="0.6" transform="translate(0 0.6)"/><path d="{right_eye}" fill="none" stroke="#ffffff" stroke-opacity="0.34" stroke-width="0.6" transform="translate(0 0.6)"/>"##,
        ink = gr::INK,
    )
}

fn dolphin_emu() -> String {
    let blue = Tones::app("blue");
    let disc = circ(32.0, 32.0, 25.5);
    let shadow = ground_shadow("dl", 32.0, 58.6, 17.5, 1.9, 0.22);
    let disc_grad = vgrad3("dlm", "#ffffff", gr::PAGE, gr::LIGHT);
    let disc_rim = inner_top_rim("dlm", &disc, "#ffffff", 0.50, 1.5, None);
    let disc_contour = subtle_contour_stroke("dlm", &disc, gr::DEEP, 0.10, 0.28, 0.75, None);
    let dolphin_grad = dgrad("dld", &blue.light, &blue.base);
    let dolphin = concat!(
        "M13.2 34.0C14.8 31.8 16.4 30.8 18.2 30.0",
        "C19.2 26.2 24.6 22.8 32.0 22.8",
        "C34.4 21.2 37.6 20.6 40.2 21.0",
        "C38.6 22.4 37.8 23.6 38.4 24.6",
        "C44.0 27.2 48.2 32.6 49.4 39.2",
        "C50.6 40.4 51.4 42.2 51.2 43.8",
        "C49.6 43.4 48.2 42.2 47.4 40.8",
        "C46.6 42.2 45.2 43.4 43.6 43.8",
        "C44.2 41.6 44.6 39.4 44.0 37.4",
        "C41.4 33.0 36.8 30.2 31.0 29.8",
        "C32.4 32.4 34.4 34.8 36.6 36.0",
        "C32.2 36.2 28.2 34.2 25.4 30.8",
        "C21.6 31.6 18.0 33.2 15.2 35.0",
        "C14.0 35.2 13.2 34.8 13.2 34.0Z",
    );
    let sheen = line(
        "M20.4 27.2C24.8 24.4 30.4 23.8 35.6 25.0",
        "#ffffff",
        1.1,
        "round",
    );
    format!(
        r#"{disc_grad}{dolphin_grad}{shadow}<path d="{disc}" fill="url(#dlm)"/>{disc_rim}{disc_contour}<path d="{dolphin}" fill="{ink}" opacity="0.16" transform="translate(0 1.0)"/><path d="{dolphin}" fill="url(#dld)"/><g opacity="0.34">{sheen}</g>"#,
        ink = blue.ink,
    )
}

fn pcsx2() -> String {
    let blue = Tones::app("blue");
    let violet = Tones::app("violet");
    let diamond = rounded_poly(&[(32.0, 6.0), (58.0, 32.0), (32.0, 58.0), (6.0, 32.0)], 3.6);
    let shadow = ground_shadow("ps", 32.0, 58.6, 15.0, 1.9, 0.22);
    let tile_grad = vgrad("psb", "#ffffff", gr::PAGE);
    let tile_rim = inner_top_rim("psb", &diamond, "#ffffff", 0.48, 1.5, None);
    let tile_contour = subtle_contour_stroke("psb", &diamond, gr::DEEP, 0.12, 0.30, 0.75, None);
    let upper_grad = dgrad("psp", &blue.light, &blue.base);
    let lower_grad = dgrad("psi", &blue.deep, &violet.deep);
    let poly = |pts: &[(f64, f64)]| {
        let mut out = String::new();
        for (idx, &(u, v)) in pts.iter().enumerate() {
            let cmd = if idx == 0 { "M" } else { "L" };
            let px = 32.0 + (u - v) * std::f64::consts::FRAC_1_SQRT_2;
            let py = 32.0 + (u + v) * std::f64::consts::FRAC_1_SQRT_2;
            let _ = write!(out, "{cmd}{} {}", f2(px), f2(py));
        }
        out
    };
    let stroke_p = poly(&[
        (-11.2, -2.8),
        (-11.2, -11.8),
        (-3.0, -11.8),
        (-3.0, -7.2),
        (-9.0, -7.2),
    ]);
    let ribbon_s = poly(&[
        (11.2, -11.8),
        (3.0, -11.8),
        (3.0, -7.3),
        (11.2, -7.3),
        (11.2, -2.8),
        (3.0, -2.8),
    ]);
    let digit_two = poly(&[
        (-6.8, 2.8),
        (6.8, 2.8),
        (6.8, 7.3),
        (-6.8, 7.3),
        (-6.8, 11.8),
        (6.8, 11.8),
    ]);
    let left_bar = poly(&[(-11.4, 4.2), (-11.4, 10.4)]);
    let right_bar = poly(&[(11.4, 4.2), (11.4, 10.4)]);
    let all_strokes = format!("{stroke_p}{ribbon_s}{digit_two}{left_bar}{right_bar}");
    format!(
        r#"{tile_grad}{upper_grad}{lower_grad}{shadow}<path d="{diamond}" fill="url(#psb)"/>{tile_rim}{tile_contour}<path d="{all_strokes}" fill="none" stroke="{ink}" stroke-opacity="0.16" stroke-width="3.2" stroke-linecap="round" stroke-linejoin="round" transform="translate(0 0.9)"/><path d="{stroke_p}{ribbon_s}{left_bar}" fill="none" stroke="url(#psp)" stroke-width="3.2" stroke-linecap="round" stroke-linejoin="round"/><path d="{digit_two}{right_bar}" fill="none" stroke="url(#psi)" stroke-width="3.2" stroke-linecap="round" stroke-linejoin="round"/>"#,
        ink = blue.ink,
    )
}

fn rpcs3() -> String {
    let violet = Tones::app("violet");
    let blue = Tones::app("blue");
    let verts: Vec<(f64, f64)> = (0..6)
        .map(|idx| on_circle(32.0, 32.0, 25.9, f64::from(idx) * 60.0 - 90.0))
        .collect();
    let inner_verts: Vec<(f64, f64)> = (0..6)
        .map(|idx| on_circle(32.0, 32.0, 22.0, f64::from(idx) * 60.0 - 90.0))
        .collect();
    let hex = rounded_poly(&verts, 2.0);
    let inner_hex = rounded_poly(&inner_verts, 1.6);
    let shadow = ground_shadow("rp", 32.0, 58.6, 16.5, 1.9, 0.22);
    let base = diag_satin("rpb", &hex, &violet.light, &blue.deep, &blue.ink);
    let clip = clip_def("rpc", &hex);
    let ribbon_grad = vgrad("rpf", "#ffffff", &violet.pale);
    let sheen = "M8 16L48 6L56 18L12 30Z";
    let ribbon = concat!(
        "M21.5 19.3H40.6A4.6 4.6 0 0 1 45.2 23.9V40.1A4.6 4.6 0 0 1 40.6 44.7",
        "H21.5A2.7 2.7 0 0 1 21.5 39.3H37.8A2.0 2.0 0 0 0 39.8 37.3V36.7",
        "A2.0 2.0 0 0 0 37.8 34.7H25.1A2.7 2.7 0 0 1 25.1 29.3H37.8",
        "A2.0 2.0 0 0 0 39.8 27.3V26.7A2.0 2.0 0 0 0 37.8 24.7",
        "H21.5A2.7 2.7 0 0 1 21.5 19.3Z",
    );
    let spine_shade = line("M39.8 24.4V39.6", &violet.light, 0.9, "round");
    format!(
        r##"{clip}{ribbon_grad}{shadow}{base}<g clip-path="url(#rpc)"><path d="{sheen}" fill="#ffffff" opacity="0.14"/><path d="{inner_hex}" fill="none" stroke="{pale}" stroke-opacity="0.22" stroke-width="0.9"/></g><path d="{ribbon}" fill="{ink}" opacity="0.24" transform="translate(0 1.2)"/><path d="{ribbon}" fill="url(#rpf)"/><g opacity="0.24">{spine_shade}</g>"##,
        pale = violet.pale,
        ink = blue.ink,
    )
}

fn duckstation() -> String {
    let amber = Tones::app("amber");
    let orange = Tones::app("orange");
    let base = disc_base("dk", &amber.light, &amber.deep, &amber.ink);
    let head_grad = vgrad("dkh", "#ffffff", &amber.pale);
    let bill_grad = vgrad("dkb", &orange.light, &orange.deep);
    let head = concat!(
        "M40.0 25.4C39.4 18.6 33.8 14.8 27.4 15.2",
        "C20.4 15.6 15.6 21.4 15.6 29.0",
        "C15.6 38.6 20.4 48.2 31.2 49.2",
        "C36.2 49.4 40.8 48.0 42.4 45.8",
        "C43.6 44.4 42.6 42.4 40.2 41.4",
        "C37.2 40.2 36.0 37.6 36.8 34.8",
        "C37.4 32.8 39.2 31.6 41.2 30.8Z",
    );
    let bill = concat!(
        "M38.8 26.4C43.4 25.8 48.4 26.4 51.0 28.4",
        "C52.4 29.6 52.2 31.8 50.4 33.0",
        "C47.6 34.8 42.8 34.6 38.4 32.8",
        "C37.8 30.6 38.0 28.2 38.8 26.4Z",
    );
    let sheen = "M20.4 22.8C23.8 18.2 30.4 16.8 35.6 19.6C31.0 19.2 25.0 20.6 20.4 22.8Z";
    let bill_glint = line(
        "M40.6 27.6C44.2 27.2 47.6 27.8 49.6 29.0",
        &amber.pale,
        1.1,
        "round",
    );
    let bill_smile = line("M40.6 31.4Q45.4 32.2 49.4 30.8", &orange.ink, 0.9, "round");
    let eye = circ(32.8, 24.4, 3.2);
    let glint = circ(33.8, 23.3, 1.15);
    let sub_glint = circ(31.9, 25.4, 0.45);
    format!(
        r##"{head_grad}{bill_grad}{base}<circle cx="32" cy="32" r="21.6" fill="none" stroke="{pale}" stroke-opacity="0.28" stroke-width="0.9"/><path d="{head}" fill="{ink}" opacity="0.18" transform="translate(0 1.2)"/><path d="{head}" fill="url(#dkh)"/><path d="{sheen}" fill="#ffffff" opacity="0.52"/><path d="{bill}" fill="{oink}" opacity="0.22" transform="translate(0 1.0)"/><path d="{bill}" fill="url(#dkb)"/><g opacity="0.55">{bill_glint}</g><g opacity="0.30">{bill_smile}</g><path d="{eye}" fill="{gr_ink}"/><path d="{glint}" fill="#ffffff"/><path d="{sub_glint}" fill="#ffffff" opacity="0.65"/>"##,
        pale = amber.pale,
        ink = amber.ink,
        oink = orange.ink,
        gr_ink = gr::INK,
    )
}

fn ryujinx() -> String {
    let teal = Tones::app("teal");
    let blue = Tones::app("blue");
    let pink = Tones::app("pink");
    let orange = Tones::app("orange");
    let left_jc = concat!(
        "M16.5 9.5H19.7A1.8 1.8 0 0 1 21.5 11.3V46.7A1.8 1.8 0 0 1 19.7 48.5",
        "H16.5A10 10 0 0 1 6.5 38.5V19.5A10 10 0 0 1 16.5 9.5Z",
    );
    let right_jc = concat!(
        "M44.3 15.5H47.5A10 10 0 0 1 57.5 25.5V44.5A10 10 0 0 1 47.5 54.5",
        "H44.3A1.8 1.8 0 0 1 42.5 52.7V17.3A1.8 1.8 0 0 1 44.3 15.5Z",
    );
    let shadow = ground_shadow("ry", 32.0, 56.2, 22.0, 1.9, 0.20);
    let left_grad = vgrad3("ryl", &teal.light, &blue.light, &blue.base);
    let left_rim = inner_top_rim("ryl", left_jc, "#ffffff", 0.42, 1.5, None);
    let left_contour = subtle_contour_stroke("ryl", left_jc, &blue.ink, 0.10, 0.28, 0.75, None);
    let right_grad = vgrad3("ryr", &pink.light, &orange.light, &pink.base);
    let right_rim = inner_top_rim("ryr", right_jc, "#ffffff", 0.42, 1.5, None);
    let right_contour = subtle_contour_stroke("ryr", right_jc, &pink.ink, 0.10, 0.28, 0.75, None);
    let blue_hash_grad = vgrad("ryhb", &blue.light, &blue.base);
    let coral_hash_grad = vgrad("ryhp", &orange.light, &pink.base);
    let hash_blue = capsule(30.0, 24.9, 27.6, 39.1, 2.9) + &capsule(25.2, 28.8, 39.0, 28.8, 2.9);
    let hash_coral = capsule(36.4, 24.9, 34.0, 39.1, 2.9) + &capsule(24.8, 35.2, 38.6, 35.2, 2.9);
    format!(
        r#"{left_grad}{right_grad}{blue_hash_grad}{coral_hash_grad}{shadow}<path d="{left_jc}" fill="url(#ryl)"/>{left_rim}{left_contour}<path d="{right_jc}" fill="url(#ryr)"/>{right_rim}{right_contour}<g fill="{ink}" opacity="0.18" transform="translate(0 1.0)"><path d="{hash_coral}"/><path d="{hash_blue}"/></g><path d="{hash_coral}" fill="url(#ryhp)"/><path d="{hash_blue}" fill="url(#ryhb)"/>"#,
        ink = gr::INK,
    )
}

fn citra() -> String {
    let orange = Tones::app("orange");
    let amber = Tones::app("amber");
    let green = Tones::app("green");
    let rind = circ(32.0, 32.4, 25.0);
    let pith = circ(32.0, 32.4, 21.4);
    let shadow = ground_shadow("ci", 32.0, 58.6, 17.5, 1.9, 0.22);
    let base = satin_shape("cir", &rind, &orange.light, &orange.deep, &orange.ink);
    let seg_grad = dgrad("cis", &amber.light, &orange.base);
    let mut wedges = String::new();
    for idx in 0..8 {
        let start = f64::from(idx) * 45.0 + 4.0;
        let end = f64::from(idx) * 45.0 + 41.0;
        let wedge = wedge_sector(32.0, 32.4, 3.0, 19.8, start, end);
        let _ = write!(wedges, r#"<path d="{wedge}" fill="url(#cis)"/>"#);
    }
    let leaf = concat!(
        "M35.6 12.4C38.6 7.4 45.4 6.6 50.4 9.2",
        "C48.2 14.2 42.4 16.4 35.6 12.4Z",
    );
    let leaf_shape = diag_satin("cil", leaf, &green.light, &green.deep, &green.ink);
    let vein = line("M37.4 11.8Q43.0 9.8 48.2 9.6", &green.pale, 0.9, "round");
    format!(
        r#"{seg_grad}{shadow}{base}<path d="{pith}" fill="{pale}"/>{wedges}<circle cx="32" cy="32.4" r="2.8" fill="{pale}"/>{leaf_shape}{vein}"#,
        pale = amber.pale,
    )
}

fn cemu() -> String {
    let blue = Tones::app("blue");
    let tile = rr(6.0, 6.0, 52.0, 52.0, 11.0);
    let shadow = ground_shadow("cm", 32.0, 58.6, 20.0, 1.9, 0.22);
    let tile_grad = vgrad3("cmb", &blue.light, &blue.base, &blue.deep);
    let clip = clip_def("cmc", &tile);
    let tile_rim = inner_top_rim("cmb", &tile, "#ffffff", 0.40, 1.5, None);
    let tile_contour = subtle_contour_stroke("cmb", &tile, &blue.ink, 0.12, 0.30, 0.75, None);
    let glyph = arc_band(32.5, 32.0, 14.5, 6.8, 40.0, 320.0);
    let glyph_grad = vgrad("cmf", "#ffffff", &blue.pale);
    format!(
        r##"{tile_grad}{clip}{glyph_grad}{shadow}<path d="{tile}" fill="url(#cmb)"/><g clip-path="url(#cmc)"><path d="M6 16L46 6L58 16L10 28Z" fill="#ffffff" opacity="0.14"/></g>{tile_rim}{tile_contour}<path d="{glyph}" fill="{ink}" opacity="0.24" transform="translate(0 1.4)"/><path d="{glyph}" fill="url(#cmf)"/>"##,
        ink = blue.ink,
    )
}

fn ppsspp() -> String {
    let blue = Tones::app("blue");
    let shadow = ground_shadow("pp", 32.0, 58.4, 17.5, 1.9, 0.22);
    let grad = vgrad3("ppb", &blue.light, &blue.base, &blue.deep);
    let glint = vgrad("pph", "#ffffff", &blue.pale);
    let mut arrows = String::new();
    for (idx, deg) in [-135.0_f64, -45.0, 45.0, 135.0].into_iter().enumerate() {
        let (uy, ux) = deg.to_radians().sin_cos();
        let (vx, vy) = (-uy, ux);
        let pt =
            |dist: f64, side: f64| (32.0 + dist * ux + side * vx, 32.0 + dist * uy + side * vy);
        let pad = rounded_poly(
            &[
                pt(3.2, 0.0),
                pt(11.4, -8.6),
                pt(26.8, -8.6),
                pt(26.8, 8.6),
                pt(11.4, 8.6),
            ],
            2.0,
        );
        let inlay = rounded_poly(
            &[
                pt(7.8, 0.0),
                pt(13.8, -4.6),
                pt(22.2, -4.6),
                pt(22.2, 4.6),
                pt(13.8, 4.6),
            ],
            1.2,
        );
        let pad_id = format!("pp{idx}");
        let rim = inner_top_rim(&pad_id, &pad, "#ffffff", 0.42, 1.4, None);
        let contour = subtle_contour_stroke(&pad_id, &pad, &blue.ink, 0.12, 0.30, 0.75, None);
        let _ = write!(
            arrows,
            r#"<path d="{pad}" fill="url(#ppb)"/><path d="{inlay}" fill="url(#pph)" opacity="0.22"/>{rim}{contour}"#,
        );
    }
    format!("{grad}{glint}{shadow}{arrows}")
}

fn mgba() -> String {
    let violet = Tones::app("violet");
    let green = Tones::app("green");
    let teal = Tones::app("teal");
    let shell = concat!(
        "M15.8 13.6H48.2C54.2 13.6 58.2 18.6 58.2 25.4V38.6",
        "C58.2 45.4 54.2 50.4 48.2 50.4H15.8",
        "C9.8 50.4 5.8 45.4 5.8 38.6V25.4",
        "C5.8 18.6 9.8 13.6 15.8 13.6Z",
    );
    let left_bump = rr(10.0, 12.2, 11.4, 4.4, 2.2);
    let right_bump = rr(42.6, 12.2, 11.4, 4.4, 2.2);
    let shadow = ground_shadow("mg", 32.0, 52.4, 21.5, 1.9, 0.22);
    let body = satin_shape("mgb", shell, &violet.light, &violet.deep, &violet.ink);
    let bezel = rr(18.0, 18.2, 28.0, 23.6, 3.2);
    let lcd = rr(20.6, 20.6, 22.8, 18.8, 1.6);
    let lcd_grad = vgrad("mgl", &green.pale, &teal.light);
    let dpad = dpad_path(11.8, 29.6, 3.8, 1.3, 0.5);
    let start_pill = capsule(11.4, 40.8, 15.0, 42.6, 1.8);
    let select_pill = capsule(11.4, 44.4, 15.0, 46.2, 1.8);
    format!(
        r#"{lcd_grad}{shadow}<path d="{left_bump}" fill="{light}"/><path d="{right_bump}" fill="{light}"/>{body}<path d="{bezel}" fill="{ink}"/><path d="{lcd}" fill="url(#mgl)"/><path d="{dpad}" fill="{hi}"/><circle cx="50.0" cy="32.4" r="2.3" fill="{hi}"/><circle cx="54.2" cy="27.8" r="2.3" fill="{hi}"/><path d="{start_pill}" fill="{pale}" opacity="0.62"/><path d="{select_pill}" fill="{pale}" opacity="0.62"/>"#,
        light = gr::LIGHT,
        ink = gr::INK,
        hi = gr::HI,
        pale = violet.pale,
    )
}

fn melon_ds() -> String {
    let green = Tones::app("green");
    let pink = Tones::app("pink");
    let base = disc_base("ml", &green.base, &green.ink, &green.ink);
    let pith = circ(32.0, 32.0, 21.4);
    let flesh = circ(32.0, 32.0, 19.2);
    let flesh_grad = dgrad("mlf", &pink.light, &pink.deep);
    let mut seeds = String::new();
    for idx in 0..8 {
        let deg = f64::from(idx) * 45.0 + 22.5;
        let tip = on_circle(32.0, 32.0, 8.6, deg);
        let tail = on_circle(32.0, 32.0, 13.8, deg);
        let prev_pt = on_circle(32.0, 32.0, 12.4, deg - 7.0);
        let next_pt = on_circle(32.0, 32.0, 12.4, deg + 7.0);
        let seed = format!(
            "M{} {}Q{} {} {} {}Q{} {} {} {}Z",
            f2(tip.0),
            f2(tip.1),
            f2(prev_pt.0),
            f2(prev_pt.1),
            f2(tail.0),
            f2(tail.1),
            f2(next_pt.0),
            f2(next_pt.1),
            f2(tip.0),
            f2(tip.1),
        );
        let _ = write!(seeds, r#"<path d="{seed}" fill="{ink}"/>"#, ink = gr::INK);
    }
    format!(
        r##"{flesh_grad}{base}<path d="{pith}" fill="{gpale}"/><path d="{flesh}" fill="url(#mlf)"/><circle cx="28.0" cy="27.2" r="8.2" fill="#ffffff" fill-opacity="0.14"/>{seeds}"##,
        gpale = green.pale,
    )
}

fn snes9x() -> String {
    let violet = Tones::app("violet");
    let shell = concat!(
        "M17.0 20.0C21.2 20.0 23.2 21.2 26.0 21.2H38.0",
        "C40.8 21.2 42.8 20.0 47.0 20.0",
        "A12.0 12.0 0 1 1 47.0 44.0",
        "C42.4 44.0 40.2 42.2 37.2 42.2H26.8",
        "C23.8 42.2 21.6 44.0 17.0 44.0",
        "A12.0 12.0 0 1 1 17.0 20.0Z",
    );
    let left_bumper = rr(10.6, 17.4, 11.4, 4.4, 2.2);
    let right_bumper = rr(42.0, 17.4, 11.4, 4.4, 2.2);
    let bumper_grad = vgrad("sns", gr::LIGHT, gr::DEEP);
    let shadow = ground_shadow("sn", 32.0, 47.2, 22.0, 1.9, 0.22);
    let body = silver_satin("snb", shell, gr::DEEP);
    let dpad_well = circ(17.0, 32.0, 8.2);
    let dpad = dpad_path(17.0, 32.0, 5.2, 1.8, 0.7);
    let select_pill = capsule(26.2, 35.3, 28.8, 32.7, 1.8);
    let start_pill = capsule(33.2, 35.3, 35.8, 32.7, 1.8);
    let btn_plate = circ(47.0, 32.0, 9.4);
    let btn_shadow = button_diamond(47.0, 32.6, 5.5, 2.35, [gr::INK; 4]);
    let buttons = button_diamond(
        47.0,
        32.0,
        5.5,
        2.35,
        [&violet.light, &violet.deep, &violet.deep, &violet.light],
    );
    format!(
        r#"{bumper_grad}{shadow}<path d="{left_bumper}{right_bumper}" fill="url(#sns)"/>{body}<path d="{dpad_well}" fill="{light}" opacity="0.40"/><path d="{dpad}" fill="{ink}"/><circle cx="17.0" cy="32.0" r="1.2" fill="{mid}" opacity="0.65"/><path d="{select_pill}{start_pill}" fill="{deep}"/><path d="{btn_plate}" fill="{base}" opacity="0.42"/><circle cx="47.0" cy="32.0" r="9.4" fill="none" stroke="{deep}" stroke-opacity="0.34" stroke-width="0.8"/><g opacity="0.22">{btn_shadow}</g>{buttons}"#,
        light = gr::LIGHT,
        ink = gr::INK,
        mid = gr::MID_DARK,
        deep = gr::DEEP,
        base = gr::BASE,
    )
}

fn dosbox() -> String {
    let amber = Tones::app("amber");
    let green = Tones::app("green");
    let casing = rr(6.6, 7.0, 50.8, 41.2, 5.8);
    let stand = rr(16.4, 47.4, 31.2, 9.6, 3.2);
    let shadow = ground_shadow("db", 32.0, 58.6, 18.0, 1.9, 0.22);
    let stand_body = satin_shape("dbs", &stand, &amber.fold, &amber.base, &amber.ink);
    let case_body = satin_shape("dbc", &casing, &amber.pale, &amber.fold, &amber.ink);
    let bezel = rr(11.4, 11.4, 41.2, 29.2, 4.0);
    let screen = rr(13.6, 13.6, 36.8, 24.8, 2.6);
    let chevron = line("M18.6 22.0L24.4 26.0L18.6 30.0", &amber.light, 2.6, "round");
    let cursor = rr(27.8, 28.0, 10.6, 3.2, 1.0);
    let slot = rr(13.8, 43.4, 15.6, 2.0, 1.0);
    let led = circ(49.2, 44.4, 1.6);
    format!(
        r#"{shadow}{stand_body}{case_body}<path d="{bezel}" fill="{mid}"/><path d="{screen}" fill="{ink}"/>{chevron}<path d="{cursor}" fill="{alight}"/><path d="{slot}" fill="{aink}" opacity="0.32"/><path d="{led}" fill="{glight}"/>"#,
        mid = gr::MID_DARK,
        ink = gr::INK,
        alight = amber.light,
        aink = amber.ink,
        glight = green.light,
    )
}

fn goverlay() -> String {
    let orange = Tones::app("orange");
    let green = Tones::app("green");
    let panel = rr(5.6, 10.8, 52.8, 42.4, 7.0);
    let shadow = ground_shadow("go", 32.0, 54.8, 22.0, 1.9, 0.22);
    let body = dark_satin("gob", &panel);
    let fps_pill = rr(10.4, 15.6, 16.4, 4.4, 2.2);
    let thermal_pill = rr(30.4, 15.6, 10.6, 4.4, 2.2);
    let load_pill = rr(43.2, 15.6, 10.4, 4.4, 2.2);
    let well = rr(10.4, 23.2, 43.2, 24.8, 3.6);
    let area = "M12.4 41.2L19.6 38.0L26.2 39.4L33.8 31.6L41.4 33.8L48.6 27.6L51.6 29.0V46.2H12.4Z";
    let fps_line = line(
        "M12.4 41.2L19.6 38.0L26.2 39.4L33.8 31.6L41.4 33.8L48.6 27.6L51.6 29.0",
        &green.light,
        2.2,
        "round",
    );
    let temp_line = line(
        "M12.4 34.4L21.0 33.4L29.6 35.8L38.2 36.2L51.6 34.0",
        &orange.light,
        1.8,
        "round",
    );
    let grid = line("M12.4 30.8H51.6M12.4 38.6H51.6", gr::DEEP, 0.7, "round");
    format!(
        r#"{shadow}{body}<path d="{fps_pill}" fill="{glight}"/><path d="{thermal_pill}" fill="{olight}"/><path d="{load_pill}" fill="{base}"/><path d="{well}" fill="{ink}"/>{grid}<path d="{area}" fill="{gbase}" opacity="0.22"/>{temp_line}{fps_line}<circle cx="51.6" cy="29.0" r="2.2" fill="{gpale}"/>"#,
        glight = green.light,
        olight = orange.light,
        base = gr::BASE,
        ink = gr::INK,
        gbase = green.base,
        gpale = green.pale,
    )
}

fn corectrl() -> String {
    let amber = Tones::app("amber");
    let orange = Tones::app("orange");
    let pink = Tones::app("pink");
    let body = rr(9.5, 9.5, 45.0, 45.0, 6.5);
    let shadow = ground_shadow("cc", 32.0, 58.3, 19.5, 1.9, 0.22);
    let mut leads = String::new();
    for idx in 0..6 {
        let pos = 16.0 + f64::from(idx) * 6.0;
        leads.push_str(&rr(pos - 1.3, 6.5, 2.6, 51.0, 1.0));
        leads.push_str(&rr(6.5, pos - 1.3, 51.0, 2.6, 1.0));
    }
    let pin_metal = silver_metal("ccp");
    let chip = dark_satin("ccb", &body);
    let top_track = rr(18.4, 16.5, 4.0, 14.5, 1.8);
    let bot_track = rr(18.4, 31.0, 4.0, 16.5, 1.8);
    let knob = rr(15.2, 28.4, 10.4, 4.8, 1.8);
    let top_c =
        "M45.5 16.5H33.5Q31.0 16.5 31.0 19.0V27.5Q31.0 30.0 33.5 30.0H45.5V25.8H35.6V20.7H45.5Z";
    let bot_c =
        "M45.5 34.0H33.5Q31.0 34.0 31.0 36.5V45.0Q31.0 47.5 33.5 47.5H45.5V43.3H35.6V38.2H45.5Z";
    let g_warm = vgrad("ccw", &amber.light, &orange.light);
    let g_hot = vgrad("cch", &pink.light, &orange.base);
    let ink = gr::INK;
    format!(
        r#"{pin_metal}{g_warm}{g_hot}{shadow}<path d="{leads}" fill="url(#ccp)"/>{chip}<g fill="{ink}" opacity="0.28" transform="translate(0 1.2)"><path d="{top_track}"/><path d="{bot_track}"/><path d="{knob}"/><path d="{top_c}"/><path d="{bot_c}"/></g><path d="{top_track}" fill="url(#ccw)"/><path d="{bot_track}" fill="url(#cch)"/><path d="{knob}" fill="url(#cch)"/><path d="{top_c}" fill="url(#ccw)"/><path d="{bot_c}" fill="url(#cch)"/>"#
    )
}

fn nvidia() -> String {
    let green = Tones::app("green");
    let tile = rr(6.0, 6.0, 52.0, 52.0, 11.0);
    let shadow = ground_shadow("nv", 32.0, 58.6, 20.0, 1.9, 0.22);
    let card_grad = vgrad("nvb", gr::MID_DARK, gr::INK);
    let card_rim = inner_top_rim("nvb", &tile, gr::HI, 0.30, 1.5, None);
    let card_contour = subtle_contour_stroke("nvb", &tile, gr::INK, 0.14, 0.36, 0.75, None);
    let mark_grad = vgrad("nvg", &green.light, &green.base);
    let right_block = "M32.0 18.2H50.8Q52.6 18.2 52.6 20.0V44.0Q52.6 45.8 50.8 45.8H32.0Z";
    let outer_eye = concat!(
        "M11.4 32.0C15.8 24.2 23.4 20.2 32.0 20.2V23.0",
        "C24.8 23.0 18.8 26.4 15.2 32.0",
        "C18.8 37.6 24.8 41.0 32.0 41.0V43.8",
        "C23.4 43.8 15.8 39.8 11.4 32.0Z",
    );
    let mid_eye = concat!(
        "M18.2 32.0C20.8 27.4 26.0 25.2 32.0 25.2V27.8",
        "C27.2 27.8 23.4 29.6 21.4 32.0",
        "C23.4 34.4 27.2 36.2 32.0 36.2V38.8",
        "C26.0 38.8 20.8 36.6 18.2 32.0Z",
    );
    let inner_hook = concat!(
        "M24.4 32.0C25.8 30.2 28.6 29.8 32.0 30.0V31.6",
        "C29.6 31.4 28.0 31.8 27.2 32.4",
        "C28.2 33.2 29.8 33.6 32.0 33.6V35.2",
        "C28.4 35.2 25.6 34.0 24.4 32.0Z",
    );
    let outer_cut = concat!(
        "M32.0 20.2C39.6 20.2 46.2 24.4 49.6 32.0",
        "C46.2 39.6 39.6 43.8 32.0 43.8V41.0",
        "C38.4 41.0 43.6 37.6 46.2 32.0",
        "C43.6 26.4 38.4 23.0 32.0 23.0Z",
    );
    let mid_cut = concat!(
        "M32.0 25.2C37.2 25.2 41.0 27.8 43.2 32.0",
        "C41.0 36.2 37.2 38.8 32.0 38.8V36.2",
        "C35.8 36.2 38.6 34.4 40.0 32.0",
        "C38.6 29.6 35.8 27.8 32.0 27.8Z",
    );
    let pupil_cut = "M32.0 30.0C34.4 30.2 36.0 31.0 37.0 32.0C36.0 33.2 34.4 34.0 32.0 34.0Z";
    format!(
        r#"{card_grad}{mark_grad}{shadow}<path d="{tile}" fill="url(#nvb)"/>{card_rim}{card_contour}<g fill="{ink}" opacity="0.34" transform="translate(0 1.2)"><path d="{right_block}"/><path d="{outer_eye}"/><path d="{mid_eye}"/><path d="{inner_hook}"/></g><path d="{right_block}{outer_eye}{mid_eye}{inner_hook}" fill="url(#nvg)"/><path d="{outer_cut}{mid_cut}{pupil_cut}" fill="url(#nvb)"/>"#,
        ink = gr::INK,
    )
}

fn pupgui2() -> String {
    let blue = Tones::app("blue");
    let teal = Tones::app("teal");
    let disc = circ(32.0, 32.0, 25.4);
    let shadow = ground_shadow("pu", 32.0, 58.6, 17.5, 1.9, 0.22);
    let body = diag_satin("pub", &disc, &teal.light, &blue.deep, &blue.ink);
    let metal = silver_metal("pum");
    let arrow = rounded_poly(
        &[
            (32.0, 15.8),
            (43.2, 28.2),
            (36.4, 28.2),
            (36.4, 46.2),
            (27.6, 46.2),
            (27.6, 28.2),
            (20.8, 28.2),
        ],
        1.8,
    );
    format!(
        r#"{metal}{shadow}{body}<ellipse cx="32" cy="32" rx="19.2" ry="7.4" fill="none" stroke="{pale}" stroke-opacity="0.72" stroke-width="2.0" transform="rotate(34 32 32)"/><ellipse cx="32" cy="32" rx="19.2" ry="7.4" fill="none" stroke="{pale}" stroke-opacity="0.72" stroke-width="2.0" transform="rotate(-34 32 32)"/><circle cx="47.2" cy="22.0" r="2.4" fill="{pale}"/><circle cx="16.8" cy="42.0" r="2.4" fill="{pale}"/><path d="{arrow}" fill="{ink}" opacity="0.22" transform="translate(0 1.3)"/><path d="{arrow}" fill="url(#pum)"/>"#,
        pale = teal.pale,
        ink = blue.ink,
    )
}

fn wine() -> String {
    let pink = Tones::app("pink");
    let goblet = concat!(
        "M18.6 6.6H45.4C46.8 6.6 47.8 7.8 48.0 9.4",
        "L48.6 18.8C49.0 29.0 42.6 35.8 34.4 37.0",
        "V51.4C38.6 52.0 42.6 53.2 44.2 55.2",
        "C44.8 56.2 44.0 57.4 42.6 57.4H21.4",
        "C20.0 57.4 19.2 56.2 19.8 55.2",
        "C21.4 53.2 25.4 52.0 29.6 51.4V37.0",
        "C21.4 35.8 15.0 29.0 15.4 18.8",
        "L16.0 9.4C16.2 7.8 17.2 6.6 18.6 6.6Z",
    );
    let shadow = ground_shadow("wn", 32.0, 58.6, 13.5, 1.9, 0.22);
    let glass = silver_satin("wng", goblet, gr::DEEP);
    let fill_grad = vgrad("wnf", &pink.base, &pink.ink);
    let clip = clip_def("wnc", goblet);
    let liquid = "M14 19.4Q23 22.0 32 19.4T50 19.4V38.0H14Z";
    let glint = rr(20.0, 10.6, 2.8, 18.2, 1.4);
    let rim_lip = line("M19.0 8.6H45.0", "#ffffff", 1.1, "round");
    format!(
        r##"{fill_grad}{clip}{shadow}{glass}<g clip-path="url(#wnc)"><path d="{liquid}" fill="url(#wnf)"/><ellipse cx="32" cy="19.6" rx="15.0" ry="2.2" fill="{plight}" opacity="0.48"/><path d="{glint}" fill="#ffffff" opacity="0.34"/></g>{rim_lip}"##,
        plight = pink.light,
    )
}

fn winetricks() -> String {
    let amber = Tones::app("amber");
    let orange = Tones::app("orange");
    let pink = Tones::app("pink");
    let wand = capsule(15.6, 54.6, 36.6, 23.6, 5.2);
    let tip = capsule(32.8, 29.2, 36.6, 23.6, 5.2);
    let ribbon = concat!(
        "M13.2 41.2C18.6 33.4 28.4 33.6 34.4 39.2",
        "C39.2 43.6 45.6 43.2 49.4 37.8",
        "C47.0 46.2 38.6 49.0 31.8 43.8",
        "C26.2 39.6 18.8 39.6 13.2 41.2Z",
    );
    let star = rounded_star(39.4, 17.6, 11.4, 5.0, 1.2);
    let upper_spark = rounded_star(22.4, 13.6, 3.6, 1.4, 0.4);
    let lower_spark = rounded_star(47.6, 31.2, 3.2, 1.3, 0.4);
    let shadow = ground_shadow("wt", 32.0, 58.6, 15.0, 1.9, 0.22);
    let wand_body = dark_satin("wtw", &wand);
    let star_body = diag_satin("wts", &star, &amber.pale, &orange.base, &orange.ink);
    let ribbon_body = diag_satin("wtr", ribbon, &pink.light, &pink.deep, &pink.ink);
    format!(
        r#"{shadow}{ribbon_body}{wand_body}<path d="{tip}" fill="{hi}"/>{star_body}<path d="{upper_spark}" fill="{pale}"/><path d="{lower_spark}" fill="{pale}"/>"#,
        hi = gr::HI,
        pale = amber.pale,
    )
}

fn itch() -> String {
    let pink = Tones::app("pink");
    let orange = Tones::app("orange");
    let tile = rr(6.0, 6.0, 52.0, 52.0, 11.0);
    let shadow = ground_shadow("ic", 32.0, 58.6, 20.0, 1.9, 0.22);
    let tile_grad = vgrad3("icb", &pink.light, &orange.base, &pink.deep);
    let clip = clip_def("icc", &tile);
    let tile_rim = inner_top_rim("icb", &tile, "#ffffff", 0.38, 1.5, None);
    let tile_contour = subtle_contour_stroke("icb", &tile, &pink.ink, 0.12, 0.30, 0.75, None);
    let pad_grad = vgrad("icg", "#ffffff", &pink.pale);
    let arrow_grad = vgrad("ica", &orange.base, &pink.deep);
    let gamepad = concat!(
        "M32.0 20.6C35.8 20.6 38.6 18.6 42.6 18.6",
        "C47.4 18.6 50.8 23.0 52.2 31.8",
        "C53.2 38.4 52.2 44.6 48.6 46.2",
        "C45.2 47.6 42.2 44.2 39.4 40.4",
        "C37.6 38.4 35.2 37.8 32.0 37.8",
        "C28.8 37.8 26.4 38.4 24.6 40.4",
        "C21.8 44.2 18.8 47.6 15.4 46.2",
        "C11.8 44.6 10.8 38.4 11.8 31.8",
        "C13.2 23.0 16.6 18.6 21.4 18.6",
        "C25.4 18.6 28.2 20.6 32.0 20.6Z",
    );
    let download = rounded_poly(
        &[
            (29.2, 24.0),
            (34.8, 24.0),
            (34.8, 29.8),
            (38.0, 29.8),
            (32.0, 36.2),
            (26.0, 29.8),
            (29.2, 29.8),
        ],
        0.85,
    );
    format!(
        r##"{tile_grad}{clip}{pad_grad}{arrow_grad}{shadow}<path d="{tile}" fill="url(#icb)"/><g clip-path="url(#icc)"><path d="M6 16L46 6L58 16L10 28Z" fill="#ffffff" opacity="0.14"/></g>{tile_rim}{tile_contour}<path d="{gamepad}" fill="{ink}" opacity="0.22" transform="translate(0 1.2)"/><path d="{gamepad}" fill="url(#icg)"/><path d="{download}" fill="url(#ica)"/>"##,
        ink = pink.ink,
    )
}

fn openrgb() -> String {
    let amber = Tones::app("amber");
    let orange = Tones::app("orange");
    let green = Tones::app("green");
    let teal = Tones::app("teal");
    let blue = Tones::app("blue");
    let violet = Tones::app("violet");
    let pink = Tones::app("pink");
    let shadow = ground_shadow("rg", 32.0, 58.6, 12.5, 1.9, 0.22);
    let bulb = circ(32.0, 26.8, 20.4);
    let core_grad = vgrad("rgw", "#ffffff", gr::HI);
    let bulb_rim = inner_top_rim("rgo", &bulb, "#ffffff", 0.44, 1.5, None);
    let bulb_contour = subtle_contour_stroke("rgo", &bulb, gr::DEEP, 0.10, 0.28, 0.75, None);
    let spectrum = [
        (&pink.light, &pink.deep),
        (&amber.light, &orange.base),
        (&green.light, &green.base),
        (&teal.light, &teal.base),
        (&blue.light, &blue.deep),
        (&violet.light, &violet.deep),
    ];
    let mut grads = String::new();
    let mut sectors = String::new();
    for (idx, (light, dark)) in (0_u32..).zip(spectrum) {
        let start = 120.0 + f64::from(idx) * 50.0;
        let wedge = wedge_sector(32.0, 26.8, 10.2, 20.4, start, start + 50.0);
        let gid = format!("rg{idx}");
        grads.push_str(&vgrad(&gid, light, dark));
        let _ = write!(sectors, r#"<path d="{wedge}" fill="url(#{gid})"/>"#);
    }
    let screw = rr(23.6, 44.0, 16.8, 10.4, 2.4);
    let screw_body = dark_satin("rgs", &screw);
    let tip = rr(27.2, 53.0, 9.6, 4.2, 2.0);
    let grooves = line(
        "M25.4 47.0H38.6M25.4 49.8H38.6M25.4 52.4H38.6",
        gr::INK,
        1.2,
        "round",
    );
    let ridges = line("M25.8 47.8H38.2M25.8 50.6H38.2", gr::LIGHT, 0.7, "round");
    format!(
        r#"{core_grad}{grads}{shadow}<path d="{bulb}" fill="url(#rgw)"/>{sectors}{bulb_rim}{bulb_contour}<path d="{tip}" fill="{ink}"/>{screw_body}{grooves}<g opacity="0.34">{ridges}</g>"#,
        ink = gr::INK,
    )
}

fn cooler_control() -> String {
    let blue = Tones::app("blue");
    let teal = Tones::app("teal");
    let disc = circ(32.0, 32.0, 25.4);
    let shadow = ground_shadow("cl", 32.0, 58.6, 17.5, 1.9, 0.22);
    let body = dark_satin("clb", &disc);
    let well = circ(32.0, 32.0, 20.6);
    let metal = silver_metal("clm");
    let blades = fan_blades(32.0, 32.0, 7.6, 19.8, 7, "url(#clm)");
    let hub = circ(32.0, 32.0, 8.2);
    let hub_body = diag_satin("clh", &hub, &teal.light, &blue.deep, &blue.ink);
    let mut frost = String::new();
    for idx in 0..3 {
        let deg = f64::from(idx) * 60.0;
        let p0 = on_circle(32.0, 32.0, 4.6, deg);
        let p1 = on_circle(32.0, 32.0, 4.6, deg + 180.0);
        let _ = write!(
            frost,
            "M{} {}L{} {}",
            f2(p0.0),
            f2(p0.1),
            f2(p1.0),
            f2(p1.1),
        );
    }
    let crystal = line(&frost, &blue.pale, 1.4, "round");
    format!(
        r#"{metal}{shadow}{body}<path d="{well}" fill="{ink}"/>{blades}{hub_body}{crystal}<circle cx="32" cy="32" r="1.8" fill="{pale}"/>"#,
        ink = gr::INK,
        pale = blue.pale,
    )
}

fn piper() -> String {
    let teal = Tones::app("teal");
    let mouse = concat!(
        "M32.0 6.6C41.8 6.6 48.2 12.6 48.8 22.8",
        "L49.4 37.8C49.8 49.4 42.4 57.4 32.0 57.4",
        "C21.6 57.4 14.4 49.4 15.0 37.8",
        "L15.8 22.8C16.4 12.6 22.2 6.6 32.0 6.6Z",
    );
    let thumb_top = rr(13.6, 22.6, 2.8, 6.2, 1.2);
    let thumb_bot = rr(13.6, 30.2, 2.8, 5.6, 1.2);
    let shadow = ground_shadow("pi", 32.0, 58.6, 14.0, 1.9, 0.22);
    let body = dark_satin("pib", mouse);
    let seam = line(
        "M16.2 26.2Q32.0 28.4 48.2 26.2M32.0 7.4V27.2",
        gr::INK,
        1.3,
        "round",
    );
    let trough = rr(29.2, 12.2, 5.6, 11.4, 2.8);
    let wheel = rr(30.2, 13.4, 3.6, 9.0, 1.8);
    let wheel_grad = vgrad("piw", &teal.light, &teal.deep);
    let palm_arc = line("M24.2 47.4Q32.0 51.6 39.8 47.4", &teal.light, 1.8, "round");
    let dpi_led = circ(32.0, 30.8, 1.4);
    format!(
        r#"{wheel_grad}{shadow}<path d="{thumb_top}" fill="{light}"/><path d="{thumb_bot}" fill="{light}"/>{body}{seam}<path d="{trough}" fill="{ink}"/><path d="{wheel}" fill="url(#piw)"/><path d="{dpi_led}" fill="{tlight}"/>{palm_arc}"#,
        light = gr::LIGHT,
        ink = gr::INK,
        tlight = teal.light,
    )
}

fn gaming_gamepad() -> String {
    let teal = Tones::app("teal");
    let pink = Tones::app("pink");
    let amber = Tones::app("amber");
    let blue = Tones::app("blue");
    let left_bumper =
        "M12.2 20.0C13.0 14.2 15.6 12.4 19.2 12.4H22.0C23.2 12.4 24.0 13.2 24.0 14.4V20.0H12.2Z";
    let right_bumper =
        "M51.8 20.0C51.0 14.2 48.4 12.4 44.8 12.4H42.0C40.8 12.4 40.0 13.2 40.0 14.4V20.0H51.8Z";
    let pad = concat!(
        "M32 15.0C38.5 15.0 42.8 15.2 46.8 16.2",
        "C50.8 17.2 53.8 21.0 55.2 26.5",
        "C56.6 32.0 58.7 37.0 58.2 41.5",
        "C57.7 46.0 55.0 51.2 51.0 51.2",
        "C47.4 51.2 45.4 47.8 43.6 44.6",
        "C42.1 42.0 39.2 41.4 32.0 41.4",
        "C24.8 41.4 21.9 42.0 20.4 44.6",
        "C18.6 47.8 16.6 51.2 13.0 51.2",
        "C9.0 51.2 6.3 46.0 5.8 41.5",
        "C5.3 37.0 7.4 32.0 8.8 26.5",
        "C10.2 21.0 13.2 17.2 17.2 16.2",
        "C21.2 15.2 25.5 15.0 32.0 15.0Z",
    );
    let shadow = ground_shadow("gp", 32.0, 52.8, 22.5, 1.9, 0.20);
    let body = dark_satin("gpb", pad);
    let dpad = dpad_path(18.0, 27.6, 4.6, 1.6, 0.65);
    let btns = button_diamond(
        46.0,
        27.6,
        4.0,
        1.85,
        [&amber.light, &pink.light, &teal.light, &blue.light],
    );
    let bumper_g = vgrad("gpm", gr::HI, gr::LIGHT);
    let mut sticks = String::new();
    for cx in [25.5, 38.5] {
        let _ = write!(
            sticks,
            r#"<circle cx="{cx}" cy="35.5" r="4.1" fill="{ink}" opacity="0.65"/><circle cx="{cx}" cy="35.5" r="2.8" fill="{deep}"/><circle cx="{cx}" cy="35.5" r="2.2" fill="none" stroke="{hi}" stroke-opacity="0.22" stroke-width="0.65"/>"#,
            ink = gr::INK,
            deep = gr::DEEP,
            hi = gr::HI,
        );
    }
    format!(
        r#"{shadow}{bumper_g}<path d="{left_bumper}" fill="url(#gpm)"/><path d="{right_bumper}" fill="url(#gpm)"/>{body}<circle cx="18.0" cy="27.6" r="6.0" fill="{ink}" opacity="0.34"/><path d="{dpad}" fill="{hi}"/>{btns}{sticks}<path d="{menu_l}" fill="{base}"/><path d="{menu_r}" fill="{base}"/><circle cx="32.0" cy="24.2" r="1.5" fill="{tlight}"/>"#,
        hi = gr::HI,
        ink = gr::INK,
        base = gr::BASE,
        tlight = teal.light,
        menu_l = rr(25.8, 22.0, 2.6, 1.3, 0.65),
        menu_r = rr(35.6, 22.0, 2.6, 1.3, 0.65),
    )
}

fn moonlight() -> String {
    let blue = Tones::app("blue");
    let slate = Tones::app("slate");
    let disc = circ(32.0, 32.0, 25.4);
    let shadow = ground_shadow("mn", 32.0, 58.6, 17.5, 1.9, 0.22);
    let night = diag_satin("mnb", &disc, &slate.deep, gr::INK, gr::INK);
    let crescent = concat!(
        "M34.2 10.0A22.0 22.0 0 1 0 52.8 39.2",
        "A17.6 17.6 0 0 1 34.2 10.0Z",
    );
    let moon = diag_satin("mnm", crescent, gr::HI, &blue.light, &blue.deep);
    let bright_star = rounded_star(42.0, 19.6, 3.4, 1.3, 0.4);
    let east_star = circ(47.4, 27.6, 1.5);
    let inner_star = circ(40.0, 27.8, 1.1);
    format!(
        r#"{shadow}{night}{moon}<path d="{bright_star}" fill="{pale}"/><path d="{east_star}" fill="{pale}" opacity="0.82"/><path d="{inner_star}" fill="{pale}" opacity="0.68"/>"#,
        pale = blue.pale,
    )
}

fn parsec() -> String {
    let pink = Tones::app("pink");
    let orange = Tones::app("orange");
    let blue = Tones::app("blue");
    let back_outer = rounded_poly(
        &[
            (13.6, 10.0),
            (18.6, 6.6),
            (49.8, 19.2),
            (49.8, 54.2),
            (44.8, 57.6),
            (13.6, 45.0),
        ],
        2.6,
    );
    let back_hole = rounded_poly(
        &[(25.4, 20.4), (37.2, 25.2), (37.2, 42.4), (25.4, 37.6)],
        1.4,
    );
    let front_outer = rounded_poly(
        &[(13.6, 10.0), (44.8, 22.6), (44.8, 57.6), (13.6, 45.0)],
        2.6,
    );
    let front_hole = rounded_poly(
        &[(21.4, 21.8), (37.0, 28.1), (37.0, 45.8), (21.4, 39.5)],
        1.4,
    );
    let shadow = ground_shadow("pa", 32.0, 58.6, 16.5, 1.9, 0.22);
    let back_grad = vgrad3("pab", &blue.light, &blue.base, &blue.deep);
    let front_grad = vgrad3("paf", &pink.light, &orange.base, &pink.deep);
    let back_rim = inner_top_rim("pab", &back_outer, "#ffffff", 0.38, 1.4, None);
    let back_contour = subtle_contour_stroke("pab", &back_outer, &blue.ink, 0.12, 0.30, 0.75, None);
    let front_rim = inner_top_rim("paf", &front_outer, "#ffffff", 0.42, 1.5, None);
    let front_contour =
        subtle_contour_stroke("paf", &front_outer, &pink.ink, 0.12, 0.30, 0.75, None);
    format!(
        r#"{back_grad}{front_grad}{shadow}<path d="{back_outer}{back_hole}" fill="url(#pab)" fill-rule="evenodd"/>{back_rim}{back_contour}<path d="{front_outer}{front_hole}" fill="url(#paf)" fill-rule="evenodd"/>{front_rim}{front_contour}"#
    )
}

fn osu() -> String {
    let pink = Tones::app("pink");
    let outer = circ(32.0, 32.0, 25.2);
    let inner = circ(32.0, 32.0, 21.5);
    let dot = circ(32.0, 32.0, 3.5);
    let shadow = ground_shadow("os", 32.0, 58.6, 17.5, 1.9, 0.22);
    let outer_ring = satin_shape("oso", &outer, "#ffffff", &pink.pale, &pink.deep);
    let fill_body = diag_satin("osf", &inner, &pink.light, &pink.deep, &pink.ink);
    let clip = clip_def("osc", &inner);
    let ring_grad = vgrad("osr", "#ffffff", &pink.pale);
    let dot_shadow = fill_with(
        &dot,
        &pink.ink,
        r#" opacity="0.24" transform="translate(0 1.0)""#,
    );
    let dot_core = fill(&dot, "#ffffff");
    format!(
        r##"{clip}{ring_grad}{shadow}{outer_ring}{fill_body}<g clip-path="url(#osc)"><ellipse cx="32" cy="18.2" rx="16.4" ry="9.2" fill="#ffffff" fill-opacity="0.22"/></g><circle cx="32" cy="33.0" r="12.5" fill="none" stroke="{ink}" stroke-opacity="0.22" stroke-width="2.6"/><circle cx="32" cy="32" r="12.5" fill="none" stroke="url(#osr)" stroke-width="2.6"/>{dot_shadow}{dot_core}"##,
        ink = pink.ink,
    )
}
