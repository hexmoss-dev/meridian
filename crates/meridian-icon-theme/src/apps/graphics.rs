//! Free sculpted graphics, photography, vector, CAD, and 3D application icons
//! plus Linux desktop symlink alias groups.

use std::fmt::Write as _;

use super::{AliasGroup, AppIcon, dgrad, satin_shape, vgrad, vgrad3};
use crate::{
    draw::{
        circ, f2, fill, fill_with, ground_shadow, inner_top_rim, involute_gear, line, rect, rr,
        subtle_contour_stroke,
    },
    marks::{on_circle, rounded_poly},
    tones::{Tones, graphite as gr},
};

pub const LINKS: &[AliasGroup] = &[
    ("gimp", &["org.gimp.GIMP"]),
    ("inkscape", &["org.inkscape.Inkscape", "inkscape-logo"]),
    (
        "krita",
        &["org.kde.krita", "calligrakrita", "steam_icon_280680"],
    ),
    ("darktable", &["org.darktable.Darktable"]),
    ("rawtherapee", &["com.rawtherapee.RawTherapee"]),
    (
        "blender",
        &["org.blender.Blender", "Blender", "steam_icon_365670"],
    ),
    (
        "figma",
        &["io.github.Figma_Linux.figma_linux", "figma-linux"],
    ),
    (
        "freecad",
        &[
            "org.freecad.FreeCAD",
            "org.freecadweb.FreeCAD",
            "freecad-daily",
        ],
    ),
    ("kicad", &["org.kicad.KiCad"]),
    ("librecad", &["org.librecad.librecad"]),
    ("openscad", &["org.openscad.OpenSCAD"]),
    ("PrusaSlicer", &["com.prusa3d.PrusaSlicer", "prusa-slicer"]),
    ("orcaslicer", &["io.github.softfever.OrcaSlicer"]),
    (
        "cura-icon",
        &["com.ultimaker.cura", "appimagekit-cura-icon"],
    ),
    (
        "fontforge",
        &[
            "org.fontforge.FontForge",
            "appimagekit-org.fontforge.FontForge",
        ],
    ),
    ("aseprite", &["steam_icon_431730"]),
    ("pixelorama", &["com.orama_interactive.Pixelorama"]),
    ("scribus", &["net.scribus.Scribus", "scribus-ng"]),
    ("kipi-panorama", &["net.sourceforge.Hugin", "hugin"]),
    ("upscayl", &["org.upscayl.Upscayl"]),
    ("sweethome3d", &["com.sweethome3d.Sweethome3d"]),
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

pub fn icons() -> Vec<AppIcon> {
    let pal = Palette::new();
    vec![
        ("gimp", gimp(&pal)),
        ("inkscape", inkscape(&pal)),
        ("krita", krita(&pal)),
        ("darktable", darktable(&pal)),
        ("rawtherapee", rawtherapee(&pal)),
        ("blender", blender(&pal)),
        ("figma", figma(&pal)),
        ("freecad", freecad(&pal)),
        ("kicad", kicad(&pal)),
        ("librecad", librecad(&pal)),
        ("openscad", openscad(&pal)),
        ("PrusaSlicer", prusa_slicer(&pal)),
        ("orcaslicer", orcaslicer(&pal)),
        ("bambustudio", bambustudio(&pal)),
        ("cura-icon", cura_icon(&pal)),
        ("fontforge", fontforge(&pal)),
        ("aseprite", aseprite(&pal)),
        ("pixelorama", pixelorama(&pal)),
        ("scribus", scribus(&pal)),
        ("kipi-panorama", kipi_panorama(&pal)),
        ("upscayl", upscayl(&pal)),
        ("com.github.huluti.Curtail", curtail(&pal)),
        ("com.github.maoschanz.drawing", drawing(&pal)),
        ("sweethome3d", sweethome3d(&pal)),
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

fn satin3(id: &str, path_d: &str, stops: [&str; 3], contour: &str) -> String {
    let [top, mid, bottom] = stops;
    vgrad3(id, top, mid, bottom)
        + &format!(r#"<path d="{path_d}" fill="url(#{id})"/>"#)
        + &inner_top_rim(id, path_d, "#ffffff", 0.36, 1.5, None)
        + &subtle_contour_stroke(id, path_d, contour, 0.10, 0.28, 0.75, None)
}

fn radial_grad(id: &str, stops: [&str; 3]) -> String {
    let [inner, mid, outer] = stops;
    format!(
        r#"<defs><radialGradient id="{id}" cx="36%" cy="30%" r="68%"><stop offset="0%" stop-color="{inner}"/><stop offset="56%" stop-color="{mid}"/><stop offset="100%" stop-color="{outer}"/></radialGradient></defs>"#
    )
}

fn clip_def(id: &str, path_d: &str) -> String {
    format!(r#"<defs><clipPath id="{id}"><path d="{path_d}"/></clipPath></defs>"#)
}

fn wedge_sector(cx: f64, cy: f64, r_in: f64, r_out: f64, start: f64, end: f64) -> String {
    let o0 = on_circle(cx, cy, r_out, start);
    let o1 = on_circle(cx, cy, r_out, end);
    let i1 = on_circle(cx, cy, r_in, end);
    let i0 = on_circle(cx, cy, r_in, start);
    let large = u8::from(end - start > 180.0);
    let (ro, ri) = (f2(r_out), f2(r_in));
    format!(
        "M{} {}A{ro} {ro} 0 {large} 1 {} {}L{} {}A{ri} {ri} 0 {large} 0 {} {}Z",
        f2(o0.0),
        f2(o0.1),
        f2(o1.0),
        f2(o1.1),
        f2(i1.0),
        f2(i1.1),
        f2(i0.0),
        f2(i0.1),
    )
}

fn angled_brush(
    id: &str,
    tail: (f64, f64),
    tip: (f64, f64),
    shaft_w: f64,
    tip_tones: [&str; 2],
    contour: &str,
) -> String {
    let (dx, dy) = (tip.0 - tail.0, tip.1 - tail.1);
    let total = dx.hypot(dy);
    let (ux, uy) = (dx / total, dy / total);
    let (nx, ny) = (-uy, ux);
    let at = |frac: f64, side: f64| {
        (
            tail.0 + dx * frac + nx * side,
            tail.1 + dy * frac + ny * side,
        )
    };
    let tail_r = shaft_w * 0.34;
    let neck_r = shaft_w * 0.62;
    let handle = rounded_poly(
        &[
            at(0.0, -tail_r),
            at(0.58, -neck_r),
            at(0.58, neck_r),
            at(0.0, tail_r),
        ],
        tail_r,
    );
    let ferrule = rounded_poly(
        &[
            at(0.56, -neck_r * 1.06),
            at(0.71, -neck_r * 1.06),
            at(0.71, neck_r * 1.06),
            at(0.56, neck_r * 1.06),
        ],
        0.9,
    );
    let f0 = at(0.70, -neck_r * 1.02);
    let f1 = at(0.70, neck_r * 1.02);
    let b0 = at(0.84, -neck_r * 1.48);
    let b1 = at(0.87, neck_r * 1.30);
    let bristle = format!(
        "M{} {}Q{} {} {} {}Q{} {} {} {}Z",
        f2(f0.0),
        f2(f0.1),
        f2(b0.0),
        f2(b0.1),
        f2(tip.0),
        f2(tip.1),
        f2(b1.0),
        f2(b1.1),
        f2(f1.0),
        f2(f1.1),
    );
    let [tip_top, tip_bot] = tip_tones;
    let handle_id = format!("{id}h");
    let ferrule_id = format!("{id}f");
    let bristle_id = format!("{id}b");
    satin_shape(&handle_id, &handle, gr::DEEP, gr::INK, gr::INK)
        + &satin3(
            &ferrule_id,
            &ferrule,
            [gr::HI, gr::PAGE, gr::LIGHT],
            gr::DEEP,
        )
        + &satin_shape(&bristle_id, &bristle, tip_top, tip_bot, contour)
}

fn oval(cx: f64, cy: f64, rx: f64, ry: f64) -> String {
    format!(
        "M{} {}a{} {} 0 1 0 {} 0a{} {} 0 1 0 {} 0Z",
        f2(cx - rx),
        f2(cy),
        f2(rx),
        f2(ry),
        f2(2.0 * rx),
        f2(rx),
        f2(ry),
        f2(-2.0 * rx),
    )
}

fn wilber_brush(pal: &Palette) -> String {
    const BRISTLE: &str = "M50.4 47.0Q55.2 48.2 57.6 55.0Q51.4 54.8 48.2 50.8Z";
    let handle = rounded_poly(
        &[(34.4, 39.0), (47.2, 45.4), (45.2, 49.0), (33.4, 41.0)],
        1.0,
    );
    let ferrule = rounded_poly(
        &[(46.8, 45.0), (50.8, 47.2), (48.6, 51.2), (44.6, 49.0)],
        0.8,
    );
    let cast = format!(
        r#"<g opacity="0.22">{}</g>"#,
        line("M34.8 41.2L55.6 54.6", "#000000", 4.0, "round"),
    );
    let glint = format!(
        r#"<g opacity="0.38">{}</g>"#,
        line("M51.2 48.6Q54.0 49.6 55.8 53.0", "#ffffff", 1.1, "round"),
    );
    cast + &satin_shape(
        "gmbh",
        &handle,
        &pal.amber.light,
        &pal.orange.base,
        &pal.orange.ink,
    ) + &satin3("gmbf", &ferrule, [gr::HI, gr::PAGE, gr::LIGHT], gr::DEEP)
        + &satin_shape("gmbb", BRISTLE, gr::DEEP, gr::INK, gr::INK)
        + &glint
}

fn gimp(pal: &Palette) -> String {
    const HEAD: &str = concat!(
        "M18.6 11.4",
        "C20.8 14.8 23.6 20.4 28.4 21.4",
        "C36.4 22.8 43.2 17.6 47.6 10.4",
        "C48.4 9.0 50.2 9.4 50.8 11.8",
        "C52.6 18.8 53.0 30.2 49.4 39.0",
        "C46.2 46.2 38.6 49.6 29.6 49.0",
        "C21.2 48.4 14.4 44.2 12.2 37.8",
        "C11.2 34.4 13.6 29.6 16.0 24.4",
        "C17.2 21.0 17.0 13.8 18.6 11.4Z",
    );
    const RIGHT_EAR: &str =
        "M48.4 14.0C45.2 17.6 42.4 20.4 40.4 23.0L47.6 24.8C49.2 21.0 49.4 16.6 48.4 14.0Z";
    const MUZZLE: &str = "M15.4 33.4Q28.0 30.2 43.4 36.2Q39.2 46.8 28.4 47.2Q18.0 45.8 15.4 33.4Z";
    const NOSE: &str = "M7.58 33.75A5.2 4 -22 1 1 17.22 29.85A5.2 4 -22 1 1 7.58 33.75Z";
    let shadow = ground_shadow("gm", 32.0, 56.6, 20.5, 1.9, 0.22);
    let head = satin3(
        "gmh",
        HEAD,
        [&pal.amber.base, &pal.amber.deep, &pal.amber.ink],
        &pal.amber.ink,
    );
    let accents = clip_def("gmhc", HEAD)
        + &format!(
            r#"<g clip-path="url(#gmhc)">{ear}{muzzle}</g>"#,
            ear = fill_with(RIGHT_EAR, &pal.amber.ink, r#" opacity="0.18""#),
            muzzle = fill_with(MUZZLE, &pal.amber.light, r#" opacity="0.22""#),
        );
    let left_eye = oval(25.0, 28.0, 5.0, 6.0);
    let right_eye = oval(34.8, 28.5, 5.4, 6.4);
    let eye_shadows = fill_with(
        &oval(25.0, 28.9, 5.1, 6.1),
        &pal.amber.ink,
        r#" opacity="0.20""#,
    ) + &fill_with(
        &oval(34.8, 29.4, 5.5, 6.5),
        &pal.amber.ink,
        r#" opacity="0.20""#,
    );
    let eyes = eye_shadows
        + &satin3(
            "gmel",
            &left_eye,
            ["#ffffff", "#ffffff", gr::HI],
            &pal.amber.ink,
        )
        + &satin3(
            "gmer",
            &right_eye,
            ["#ffffff", "#ffffff", gr::HI],
            &pal.amber.ink,
        )
        + &fill(&circ(24.4, 29.0, 2.8), gr::INK)
        + &fill(&circ(34.0, 29.5, 3.0), gr::INK)
        + &fill(&circ(23.1, 27.5, 1.15), "#ffffff")
        + &fill(&circ(32.6, 27.9, 1.25), "#ffffff")
        + &fill_with(&circ(25.3, 30.2, 0.45), "#ffffff", r#" opacity="0.72""#)
        + &fill_with(&circ(35.1, 30.8, 0.50), "#ffffff", r#" opacity="0.72""#);
    let nose = fill_with(
        NOSE,
        &pal.amber.ink,
        r#" opacity="0.26" transform="translate(0.4 1.0)""#,
    ) + &radial_grad("gmn", [gr::DEEP, gr::MID_DARK, gr::INK])
        + &format!(r#"<path d="{NOSE}" fill="url(#gmn)"/>"#)
        + &subtle_contour_stroke("gmn", NOSE, gr::INK, 0.16, 0.36, 0.75, None)
        + r##"<ellipse cx="10.8" cy="30.2" rx="1.8" ry="1.0" transform="rotate(-22 10.8 30.2)" fill="#ffffff" opacity="0.72"/>"##;
    let smile = line("M20.4 39.6Q31.2 45.2 40.2 37.6", gr::INK, 2.2, "round")
        + &format!(
            r#"<g opacity="0.26" transform="translate(0 1.0)">{}</g>"#,
            line(
                "M21.4 39.8Q31.2 44.8 39.4 38.0",
                &pal.amber.light,
                1.0,
                "round",
            ),
        );
    shadow + &head + &accents + &eyes + &nose + &smile + &wilber_brush(pal)
}

fn inkscape(pal: &Palette) -> String {
    const PEAK: &str = concat!(
        "M32.0 6.8",
        "C33.4 6.8 34.8 7.6 36.2 9.0",
        "L55.8 30.8",
        "C57.6 32.8 57.6 35.6 55.2 37.2",
        "L45.4 42.6",
        "C43.2 43.8 44.8 46.2 42.2 47.4",
        "L34.4 50.8",
        "C32.4 51.6 30.2 51.4 28.6 49.8",
        "L23.8 45.4",
        "C21.8 43.6 18.2 44.6 15.8 42.6",
        "L8.4 36.8",
        "C6.4 35.2 6.4 32.6 8.2 30.6",
        "L27.8 9.0",
        "C29.2 7.6 30.6 6.8 32.0 6.8Z",
    );
    const FACET: &str =
        "M32.0 7.2L31.4 49.8L23.8 45.4L15.8 42.6L8.4 36.8C6.8 35.4 6.8 32.8 8.4 30.8Z";
    const SNOW: &str = concat!(
        "M32.0 9.0",
        "L41.8 20.0",
        "C40.0 21.8 38.2 21.0 36.6 19.6",
        "L34.0 23.4",
        "C32.8 25.0 31.2 25.0 30.0 23.2",
        "L27.6 19.4",
        "C25.8 21.2 24.0 21.6 22.2 20.0Z",
    );
    const POOL: &str = concat!(
        "M21.0 54.4",
        "C21.0 52.0 26.2 50.6 32.4 51.4",
        "C38.4 52.2 42.8 53.2 42.6 55.2",
        "C42.4 56.8 37.6 57.4 31.6 57.2",
        "C25.4 57.0 21.0 56.2 21.0 54.4Z",
    );
    const DROP: &str = "M49.6 47.4C51.6 50.2 52.8 52.2 52.4 54.0C52.0 55.6 50.2 56.4 48.6 55.8C47.0 55.2 46.4 53.2 47.4 51.0Z";
    let shadow = ground_shadow("ik", 32.0, 58.6, 18.5, 1.9, 0.22);
    let mountain = satin_shape("ikm", PEAK, gr::DEEP, gr::INK, gr::INK);
    let ridge = fill_with(FACET, gr::MID_DARK, r#" opacity="0.45""#);
    let cap = satin3("iks", SNOW, ["#ffffff", gr::HI, gr::PAGE], gr::BASE);
    let pool = satin_shape("ikp", POOL, &pal.slate.deep, &pal.slate.ink, &pal.slate.ink);
    let drop = satin_shape("ikd", DROP, &pal.slate.base, &pal.slate.ink, &pal.slate.ink)
        + &fill_with(&circ(49.2, 52.8, 0.9), "#ffffff", r#" opacity="0.55""#);
    shadow + &mountain + &ridge + &cap + &pool + &drop
}

fn krita(pal: &Palette) -> String {
    let disc = circ(32.0, 32.0, 25.4);
    let shadow = ground_shadow("kr", 32.0, 58.6, 17.5, 1.9, 0.22);
    let pink_sec = wedge_sector(32.0, 32.0, 0.0, 25.4, 200.0, 332.0);
    let amber_sec = wedge_sector(32.0, 32.0, 0.0, 25.4, 328.0, 444.0);
    let blue_sec = wedge_sector(32.0, 32.0, 0.0, 25.4, 80.0, 204.0);
    let wheel = clip_def("krw", &disc)
        + &dgrad("krp", &pal.pink.pale, &pal.pink.base)
        + &dgrad("kra", &pal.amber.pale, &pal.amber.base)
        + &dgrad("krb", &pal.blue.pale, &pal.blue.base)
        + &radial_grad("krc", ["#ffffff", gr::HI, "#ffffff"])
        + &format!(
            r#"<g clip-path="url(#krw)"><path d="{pink_sec}" fill="url(#krp)"/><path d="{amber_sec}" fill="url(#kra)"/><path d="{blue_sec}" fill="url(#krb)"/><circle cx="32" cy="32" r="15.5" fill="url(#krc)" opacity="0.28"/></g>"#
        )
        + &inner_top_rim("kr", &disc, "#ffffff", 0.36, 1.5, None)
        + &subtle_contour_stroke("kr", &disc, &pal.slate.ink, 0.10, 0.28, 0.75, None);
    let brush_cast = line("M14.2 15.6L43.2 44.6", "#000000", 5.8, "round");
    let cast = format!(r#"<g opacity="0.16">{brush_cast}</g>"#);
    let brush = angled_brush(
        "krbr",
        (11.4, 11.4),
        (48.6, 48.2),
        6.4,
        [&pal.blue.light, &pal.slate.ink],
        &pal.slate.ink,
    );
    let glint = fill_with(&circ(42.0, 41.8, 1.5), &pal.blue.pale, r#" opacity="0.65""#);
    shadow + &wheel + &cast + &brush + &glint
}

fn aperture_blade(cx: f64, cy: f64, r_outer: f64, r_hole: f64, gap: f64, deg: f64) -> String {
    let t0 = deg.to_radians();
    let t1 = (deg + 60.0).to_radians();
    let (s0, c0) = t0.sin_cos();
    let (s1, c1) = t1.sin_cos();
    let r_trail = r_hole - gap;
    let r_lead = r_hole + gap;
    let det = 60.0_f64.to_radians().sin();
    let ix = (r_trail * s1 - r_lead * s0) / det;
    let iy = (-r_trail * c1 + r_lead * c0) / det;
    let trail_len = (r_outer * r_outer - r_trail * r_trail).sqrt();
    let lead_len = (r_outer * r_outer - r_lead * r_lead).sqrt();
    let bx = r_trail * c0 - trail_len * s0;
    let by = r_trail * s0 + trail_len * c0;
    let ex = r_lead * c1 - lead_len * s1;
    let ey = r_lead * s1 + lead_len * c1;
    let rad = f2(r_outer);
    format!(
        "M{} {}L{} {}A{rad} {rad} 0 0 1 {} {}Z",
        f2(cx + ix),
        f2(cy + iy),
        f2(cx + bx),
        f2(cy + by),
        f2(cx + ex),
        f2(cy + ey),
    )
}

fn darktable(pal: &Palette) -> String {
    let hues = [
        &pal.amber,
        &pal.orange,
        &pal.pink,
        &pal.violet,
        &pal.blue,
        &pal.green,
    ];
    let shadow = ground_shadow("dt", 32.0, 58.6, 17.5, 1.9, 0.22);
    let mut blades = String::new();
    for (idx, tone) in (0_u8..).zip(hues) {
        let deg = -90.0 + f64::from(idx) * 60.0;
        let leaf = aperture_blade(32.0, 32.0, 25.4, 8.6, 0.9, deg);
        let id = format!("dtb{idx}");
        blades.push_str(&satin_shape(&id, &leaf, &tone.light, &tone.deep, &tone.ink));
    }
    let core_path = circ(32.0, 32.0, 6.2);
    let core = radial_grad("dtc", [gr::DEEP, gr::MID_DARK, gr::INK])
        + &format!(r#"<path d="{core_path}" fill="url(#dtc)"/>"#)
        + &subtle_contour_stroke("dtc", &core_path, gr::INK, 0.25, 0.45, 0.75, None)
        + &fill_with(&circ(30.2, 30.0, 1.6), "#ffffff", r#" opacity="0.45""#);
    shadow + &blades + &core
}

fn rawtherapee(pal: &Palette) -> String {
    let hues = [
        &pal.orange,
        &pal.amber,
        &pal.green,
        &pal.teal,
        &pal.blue,
        &pal.violet,
        &pal.pink,
    ];
    let shadow = ground_shadow("rt", 32.0, 58.6, 17.5, 1.9, 0.22);
    let outer = circ(32.0, 32.0, 25.4);
    let step = 360.0 / 7.0;
    let mut ring = clip_def("rtc", &outer);
    ring.push_str(r#"<g clip-path="url(#rtc)">"#);
    for idx in 0_u8..7 {
        let start = -90.0 + f64::from(idx) * step;
        let end = start + step + 1.0;
        let start_tone = hues[usize::from(idx)];
        let next_tone = hues[usize::from((idx + 1) % 7)];
        let p0 = on_circle(32.0, 32.0, 19.0, start);
        let p1 = on_circle(32.0, 32.0, 19.0, start + step);
        let sec = wedge_sector(32.0, 32.0, 11.4, 25.4, start, end);
        let _ = write!(
            ring,
            r#"<defs><linearGradient id="rts{idx}" gradientUnits="userSpaceOnUse" x1="{}" y1="{}" x2="{}" y2="{}"><stop offset="0%" stop-color="{c0}"/><stop offset="100%" stop-color="{c1}"/></linearGradient></defs><path d="{sec}" fill="url(#rts{idx})"/>"#,
            f2(p0.0),
            f2(p0.1),
            f2(p1.0),
            f2(p1.1),
            c0 = start_tone.base,
            c1 = next_tone.base,
        );
    }
    ring.push_str("</g>");
    let ring_finish = inner_top_rim("rt", &outer, "#ffffff", 0.36, 1.6, None)
        + &subtle_contour_stroke("rt", &outer, &pal.slate.ink, 0.10, 0.28, 0.75, None);
    let bezel = satin3(
        "rtb",
        &circ(32.0, 32.0, 12.6),
        [gr::HI, gr::PAGE, gr::LIGHT],
        gr::DEEP,
    );
    let glass_path = circ(32.0, 32.0, 10.4);
    let glass = radial_grad("rtg", [&pal.slate.deep, gr::MID_DARK, gr::INK])
        + &format!(r#"<path d="{glass_path}" fill="url(#rtg)"/>"#)
        + &fill_with(&circ(28.4, 28.0, 2.5), "#ffffff", r#" opacity="0.48""#)
        + &fill_with(&circ(35.6, 35.4, 1.1), &pal.blue.pale, r#" opacity="0.55""#);
    shadow + &ring + &ring_finish + &bezel + &glass
}

fn blender(pal: &Palette) -> String {
    const BODY: &str = concat!(
        "M49.44 23.16",
        "L33.51 9.79",
        "A3.61 3.61 0 0 0 28.88 15.31",
        "L35.18 20.6",
        "L9.8 20.6",
        "A3.6 3.6 0 0 0 9.8 27.8",
        "L23.62 27.8",
        "L9.14 41.37",
        "A3.61 3.61 0 0 0 14.06 46.63",
        "L20.59 40.51",
        "A17.8 17.8 0 1 0 49.44 23.16Z",
    );
    let (cx, cy) = (38.0, 36.8);
    let shadow = ground_shadow("bl", 34.0, 56.4, 17.5, 1.9, 0.22);
    let body = satin3(
        "blb",
        BODY,
        [&pal.amber.light, &pal.amber.base, &pal.orange.base],
        &pal.orange.ink,
    );
    let white_ring_path = circ(cx, cy, 11.4);
    let white_ring = vgrad("blw", "#ffffff", gr::HI)
        + &format!(r#"<path d="{white_ring_path}" fill="url(#blw)"/>"#)
        + &subtle_contour_stroke(
            "blw",
            &white_ring_path,
            &pal.orange.deep,
            0.10,
            0.24,
            0.75,
            None,
        );
    let core_path = circ(cx, cy, 7.0);
    let core = radial_grad("blc", [&pal.blue.light, &pal.blue.base, &pal.blue.deep])
        + &format!(r#"<path d="{core_path}" fill="url(#blc)"/>"#)
        + &subtle_contour_stroke("blc", &core_path, &pal.blue.ink, 0.14, 0.34, 0.75, None)
        + &fill_with(
            &circ(cx - 2.2, cy - 2.2, 1.8),
            "#ffffff",
            r#" opacity="0.48""#,
        );
    shadow + &body + &white_ring + &core
}

fn figma(pal: &Palette) -> String {
    const TOP_L: &str = "M23.6 6.8H32.0V23.6H23.6A8.4 8.4 0 0 1 23.6 6.8Z";
    const TOP_R: &str = "M32.0 6.8H40.4A8.4 8.4 0 0 1 40.4 23.6H32.0Z";
    const MID_L: &str = "M23.6 23.6H32.0V40.4H23.6A8.4 8.4 0 0 1 23.6 23.6Z";
    const BOT_L: &str = "M23.6 40.4H32.0V48.8A8.4 8.4 0 1 1 23.6 40.4Z";
    let mid_r = circ(40.4, 32.0, 8.4);
    let shadow = ground_shadow("fg", 27.5, 58.6, 12.5, 1.9, 0.22);
    let p_orange = satin_shape(
        "fgo",
        TOP_L,
        &pal.orange.light,
        &pal.orange.deep,
        &pal.orange.ink,
    );
    let p_pink = satin_shape("fgp", TOP_R, &pal.pink.light, &pal.pink.base, &pal.pink.ink);
    let p_violet = satin_shape(
        "fgv",
        MID_L,
        &pal.violet.light,
        &pal.violet.deep,
        &pal.violet.ink,
    );
    let p_blue = satin_shape(
        "fgb",
        &mid_r,
        &pal.blue.light,
        &pal.blue.deep,
        &pal.blue.ink,
    );
    let p_green = satin_shape(
        "fgg",
        BOT_L,
        &pal.green.light,
        &pal.green.deep,
        &pal.green.ink,
    );
    shadow + &p_orange + &p_pink + &p_violet + &p_blue + &p_green
}

fn freecad(pal: &Palette) -> String {
    let gear = involute_gear(36.0, 38.0, 15.2, 19.6, 8);
    let red_shield = rounded_poly(
        &[
            (16.6, 7.2),
            (51.8, 7.2),
            (51.8, 17.8),
            (21.2, 56.8),
            (10.2, 56.8),
            (10.2, 14.2),
        ],
        2.0,
    );
    let f_mark = rounded_poly(
        &[
            (17.8, 16.0),
            (44.4, 16.0),
            (44.4, 24.6),
            (26.4, 24.6),
            (26.4, 30.8),
            (37.6, 30.8),
            (37.6, 39.0),
            (26.4, 39.0),
            (26.4, 49.4),
            (17.8, 49.4),
        ],
        1.4,
    );
    let shadow = ground_shadow("fc", 32.0, 58.4, 19.5, 1.9, 0.22);
    let blue_gear = satin3(
        "fcg",
        &gear,
        [&pal.blue.light, &pal.blue.base, &pal.blue.deep],
        &pal.blue.ink,
    );
    let red_body = satin3(
        "fcb",
        &red_shield,
        [&pal.pink.light, &pal.orange.light, &pal.pink.base],
        &pal.pink.ink,
    );
    let f_cast = fill_with(
        &f_mark,
        &pal.pink.ink,
        r#" opacity="0.22" transform="translate(0 1.4)""#,
    );
    let f_grad = vgrad("fcf", "#ffffff", gr::HI);
    let f_rim = subtle_contour_stroke("fcf", &f_mark, &pal.blue.ink, 0.10, 0.24, 0.65, None);
    shadow
        + &blue_gear
        + &red_body
        + &f_grad
        + &f_cast
        + &format!(r#"<path d="{f_mark}" fill="url(#fcf)"/>"#)
        + &f_rim
}

fn kicad(pal: &Palette) -> String {
    const K_MARK: &str = concat!(
        "M12.2 16.6H23.2V18.8L21.0 19.8V30.4L31.0 19.8L29.0 18.8V16.6H39.4V18.8",
        "L36.8 20.0L27.4 30.0L38.0 44.4L40.2 45.4V47.6H29.4V45.4L31.4 44.4",
        "L23.4 33.4L21.0 35.8V44.4L23.2 45.4V47.6H12.2V45.4L14.6 44.4V19.8L12.2 18.8Z",
    );
    const I_MARK: &str = "M41.2 27.6H49.6V44.4L51.8 45.4V47.6H41.2V45.4L43.4 44.4V30.8L41.2 29.8Z";
    let card = rr(6.0, 6.0, 52.0, 52.0, 11.0);
    let shadow = ground_shadow("kc", 32.0, 58.3, 20.5, 1.9, 0.22);
    let body = satin3(
        "kcb",
        &card,
        [&pal.blue.light, &pal.blue.base, &pal.blue.deep],
        &pal.blue.ink,
    );
    let dot = circ(46.5, 19.4, 4.4);
    let glyph = format!("{K_MARK}{I_MARK}");
    let g_shadow = fill_with(
        &glyph,
        &pal.blue.ink,
        r#" opacity="0.22" transform="translate(0 1.2)""#,
    );
    let g_grad = vgrad("kcg", "#ffffff", &pal.blue.pale);
    let dot_shadow = fill_with(
        &dot,
        &pal.blue.ink,
        r#" opacity="0.22" transform="translate(0 1.0)""#,
    );
    let dot_grad = vgrad3("kcd", &pal.amber.pale, &pal.amber.light, &pal.orange.light);
    shadow
        + &body
        + &g_grad
        + &dot_grad
        + &g_shadow
        + &format!(r#"<path d="{glyph}" fill="url(#kcg)"/>"#)
        + &dot_shadow
        + &format!(r#"<path d="{dot}" fill="url(#kcd)"/>"#)
}

fn librecad(pal: &Palette) -> String {
    let outer_tri = rounded_poly(&[(8.6, 7.0), (56.8, 56.8), (8.6, 56.8)], 2.6);
    let inner_tri = rounded_poly(&[(16.4, 25.0), (39.0, 48.6), (16.4, 48.6)], 1.6);
    let shadow = ground_shadow("lc", 32.0, 58.6, 20.0, 1.9, 0.22);
    let set_square = vgrad("lct", &pal.green.light, &pal.green.deep)
        + &format!(r#"<path d="{outer_tri}{inner_tri}" fill="url(#lct)" fill-rule="evenodd"/>"#)
        + &inner_top_rim("lct", &outer_tri, "#ffffff", 0.36, 1.5, None)
        + &subtle_contour_stroke("lct", &outer_tri, &pal.green.ink, 0.12, 0.30, 0.75, None);
    let mut ticks = String::new();
    for idx in 0..6 {
        let ty = 15.0 + f64::from(idx) * 6.8;
        let _ = write!(ticks, "M9.4 {}H12.8", f2(ty));
    }
    for idx in 0..5 {
        let tx = 16.5 + f64::from(idx) * 7.2;
        let _ = write!(ticks, "M{} 56.0V52.8", f2(tx));
    }
    let markings = line(&ticks, &pal.green.pale, 1.1, "round");
    let blade_path = rr(13.6, 24.4, 43.8, 7.8, 1.8);
    let head_path = rr(6.6, 15.8, 9.4, 25.0, 2.4);
    let cast = fill_with(
        &blade_path,
        "#000000",
        r#" opacity="0.18" transform="translate(0 1.8)""#,
    );
    let blade = satin3("lcb", &blade_path, [gr::HI, gr::PAGE, gr::LIGHT], gr::DEEP);
    let head = satin_shape("lch", &head_path, gr::DEEP, gr::INK, gr::INK)
        + &fill(&circ(11.3, 21.2, 1.4), &pal.amber.light)
        + &fill(&circ(11.3, 35.4, 1.4), &pal.amber.light);
    shadow + &set_square + &markings + &cast + &blade + &head
}

fn openscad(pal: &Palette) -> String {
    let shadow = ground_shadow("os", 32.0, 58.2, 17.5, 1.9, 0.22);
    let sphere_path = circ(32.0, 32.0, 24.5);
    let sphere_grad = format!(
        r##"<defs><radialGradient id="oss" cx="34%" cy="28%" r="70%"><stop offset="0%" stop-color="#ffffff"/><stop offset="28%" stop-color="{hi}"/><stop offset="68%" stop-color="{page}"/><stop offset="100%" stop-color="{base}"/></radialGradient><linearGradient id="osbw" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="{warm_hi}"/><stop offset="58%" stop-color="{warm_mid}"/><stop offset="100%" stop-color="{ink}"/></linearGradient></defs>"##,
        hi = gr::HI,
        page = gr::PAGE,
        base = gr::BASE,
        warm_hi = pal.amber.base,
        warm_mid = pal.amber.ink,
        ink = gr::INK,
    );
    let sphere = sphere_grad
        + &format!(r#"<path d="{sphere_path}" fill="url(#oss)"/>"#)
        + &inner_top_rim("oss", &sphere_path, "#ffffff", 0.48, 1.6, None)
        + &subtle_contour_stroke("oss", &sphere_path, gr::DEEP, 0.14, 0.34, 0.8, None);
    let specs = [
        (32.0, 15.6, 9.4, 4.8, 0.0_f64),
        (19.4, 39.2, 9.2, 5.4, 58.0_f64),
        (44.6, 39.2, 9.2, 5.4, -58.0_f64),
    ];
    let mut bores = String::new();
    for (idx, (cx, cy, rx, ry, angle)) in specs.into_iter().enumerate() {
        let _ = write!(
            bores,
            r##"<defs><clipPath id="osb{idx}"><ellipse cx="0" cy="0" rx="{rx}" ry="{ry}"/></clipPath></defs><g transform="translate({cx} {cy}) rotate({angle})"><ellipse cx="0" cy="0" rx="{rx}" ry="{ry}" fill="none" stroke="#ffffff" stroke-opacity="0.52" stroke-width="1.3"/><g clip-path="url(#osb{idx})"><ellipse cx="0" cy="0" rx="{rx}" ry="{ry}" fill="{ink}"/><ellipse cx="0" cy="0" rx="{rx}" ry="{ry}" fill="url(#osbw)" opacity="0.58"/><ellipse cx="0" cy="{dy}" rx="{irx}" ry="{iry}" fill="{ink}"/></g><ellipse cx="0" cy="0" rx="{rx}" ry="{ry}" fill="none" stroke="{deep}" stroke-opacity="0.48" stroke-width="0.8"/></g>"##,
            cx = f2(cx),
            cy = f2(cy),
            angle = f2(angle),
            rx = f2(rx),
            ry = f2(ry),
            dy = f2(ry * 0.34),
            irx = f2(rx * 0.94),
            iry = f2(ry * 0.92),
            ink = gr::INK,
            deep = gr::DEEP,
        );
    }
    shadow + &sphere + &bores
}

fn prusa_slicer(pal: &Palette) -> String {
    let shadow = ground_shadow("ps", 32.0, 58.6, 19.0, 1.9, 0.22);
    let cube_outer = rounded_poly(
        &[
            (32.0, 22.0),
            (57.2, 33.4),
            (57.2, 45.8),
            (32.0, 57.2),
            (6.8, 45.8),
            (6.8, 33.4),
        ],
        2.2,
    );
    let top_face = rounded_poly(
        &[(32.0, 22.0), (57.2, 33.4), (32.0, 44.8), (6.8, 33.4)],
        1.8,
    );
    let right_face = "M32.0 44.8L57.2 33.4V45.8L32.0 57.2Z";
    let cube = satin_shape(
        "psc",
        &cube_outer,
        &pal.orange.base,
        &pal.orange.deep,
        &pal.orange.ink,
    ) + &fill_with(right_face, &pal.orange.ink, r#" opacity="0.24""#)
        + &satin_shape(
            "pst",
            &top_face,
            &pal.orange.pale,
            &pal.orange.light,
            &pal.orange.deep,
        );
    let layers = line(
        "M7.4 37.8L32.0 49.0L56.6 37.8M7.4 42.0L32.0 53.2L56.6 42.0",
        &pal.orange.ink,
        1.2,
        "round",
    );
    let bead = line(
        "M19.0 33.4L32.0 39.2L44.0 33.8",
        &pal.amber.pale,
        2.0,
        "round",
    );
    let fins = satin_shape(
        "psf",
        &rr(24.0, 6.8, 16.0, 8.8, 1.8),
        gr::DEEP,
        gr::INK,
        gr::INK,
    ) + &line("M25.0 9.6H39.0M25.0 12.8H39.0", gr::LIGHT, 1.1, "round");
    let block = satin3(
        "psb",
        &rr(25.6, 15.8, 12.8, 4.4, 1.2),
        [gr::HI, gr::PAGE, gr::LIGHT],
        gr::DEEP,
    );
    let nozzle = satin_shape(
        "psn",
        &rounded_poly(&[(28.4, 20.2), (35.6, 20.2), (32.0, 27.2)], 0.9),
        &pal.amber.light,
        &pal.amber.deep,
        &pal.amber.ink,
    );
    shadow + &cube + &layers + &bead + &fins + &block + &nozzle
}

fn orcaslicer(pal: &Palette) -> String {
    const ORCA: &str = concat!(
        "M9.2 28.8",
        "C9.2 22.8 15.8 17.6 25.8 17.2",
        "C28.8 13.4 31.8 10.2 35.4 9.6",
        "C36.6 9.4 36.8 10.6 36.2 12.6",
        "C35.4 15.0 35.2 17.2 35.8 18.8",
        "C43.2 21.4 48.6 27.6 50.6 36.2",
        "C53.0 35.2 55.2 35.8 56.6 37.4",
        "C54.8 39.0 53.0 39.6 51.4 39.8",
        "C52.8 41.0 53.6 42.2 53.4 43.4",
        "C51.0 43.0 48.6 41.6 46.8 39.0",
        "C43.2 34.8 38.4 32.4 32.4 32.6",
        "C34.2 35.8 34.0 39.4 31.4 41.0",
        "C27.8 40.8 24.4 37.8 22.6 33.8",
        "C17.2 34.4 11.4 33.6 9.6 31.4",
        "C9.0 30.6 9.2 29.6 9.2 28.8Z",
    );
    const BELLY: &str = concat!(
        "M10.4 31.0",
        "C15.2 30.6 20.6 31.4 25.2 31.8",
        "C30.0 29.0 36.8 28.2 42.6 31.4",
        "C45.2 32.8 47.2 35.4 48.2 38.6",
        "L46.2 40.4",
        "C41.6 35.8 35.8 33.6 28.4 34.4",
        "L21.4 35.0",
        "C15.6 35.4 10.6 34.0 10.4 31.0Z",
    );
    const EYE_PATCH: &str = "M14.8 25.0C15.2 22.8 18.4 21.4 21.4 22.0C23.2 22.4 23.4 24.4 21.8 25.6C19.4 27.2 14.4 27.0 14.8 25.0Z";
    const FLIPPER: &str = "M23.0 32.2C26.6 31.6 31.0 33.6 33.4 37.2C34.4 39.2 33.4 41.2 31.2 41.2C27.6 41.0 24.2 37.8 22.2 33.8C21.8 33.0 22.2 32.4 23.0 32.2Z";
    const WAVE: &str = concat!(
        "M7.4 50.6",
        "C16.6 47.4 25.8 49.4 35.0 48.6",
        "C43.6 47.8 50.8 45.6 56.2 43.4",
        "C57.4 43.0 57.8 44.4 57.0 45.8",
        "C53.2 52.4 43.2 55.6 31.4 55.6",
        "C20.4 55.6 11.6 53.8 7.2 52.0",
        "C6.4 51.6 6.6 51.0 7.4 50.6Z",
    );
    const FOAM: &str = "M13.6 50.8C22.0 49.6 30.8 50.6 39.4 49.4C45.8 48.6 50.8 46.8 54.4 45.0";
    let shadow = ground_shadow("or", 32.0, 57.4, 20.5, 1.8, 0.20);
    let wave = diag_satin("orw", WAVE, &pal.teal.light, &pal.blue.base, &pal.blue.ink)
        + &format!(
            r#"<g opacity="0.75">{}</g>"#,
            line(FOAM, &pal.teal.pale, 1.6, "round"),
        );
    let body = satin_shape("orm", ORCA, gr::MID_DARK, gr::INK, gr::INK);
    let markings = clip_def("orc", ORCA)
        + &vgrad("oru", "#ffffff", gr::HI)
        + &format!(r#"<g clip-path="url(#orc)"><path d="{BELLY}" fill="url(#oru)"/></g>"#)
        + &fill(EYE_PATCH, "#ffffff")
        + &satin_shape("orf", FLIPPER, gr::MID_DARK, gr::INK, gr::INK);
    shadow + &wave + &body + &markings
}

fn bambustudio(pal: &Palette) -> String {
    let segments = [
        (
            "bblt",
            [(13.4, 6.8), (30.2, 6.8), (30.2, 28.6), (13.4, 35.0)],
            &pal.green.light,
            &pal.green.base,
        ),
        (
            "bblb",
            [(13.4, 39.0), (30.2, 32.6), (30.2, 57.2), (13.4, 57.2)],
            &pal.green.base,
            &pal.green.deep,
        ),
        (
            "bbrt",
            [(33.8, 6.8), (50.6, 6.8), (50.6, 32.0), (33.8, 25.6)],
            &pal.green.light,
            &pal.green.base,
        ),
        (
            "bbrb",
            [(33.8, 29.6), (50.6, 36.0), (50.6, 57.2), (33.8, 57.2)],
            &pal.green.base,
            &pal.green.deep,
        ),
    ];
    let shadow = ground_shadow("bb", 32.0, 58.6, 15.5, 1.9, 0.22);
    let mut columns = String::new();
    for (id, pts, top, bottom) in segments {
        let shape = rounded_poly(&pts, 2.4);
        columns.push_str(&satin_shape(id, &shape, top, bottom, &pal.green.ink));
    }
    let ribs = line(
        "M16.8 15.6H26.8M16.8 48.2H26.8M37.2 15.6H47.2M37.2 48.2H47.2",
        &pal.green.pale,
        1.4,
        "round",
    );
    shadow + &columns + &ribs
}

fn cura_icon(pal: &Palette) -> String {
    let bracket_path = rounded_poly(
        &[
            (17.6, 6.8),
            (57.2, 6.8),
            (57.2, 18.4),
            (23.2, 18.4),
            (18.6, 23.0),
            (18.6, 41.0),
            (23.2, 45.6),
            (57.2, 45.6),
            (57.2, 57.2),
            (17.6, 57.2),
            (6.8, 46.4),
            (6.8, 17.6),
        ],
        2.4,
    );
    let fold_facet = "M17.6 6.8H57.2V18.4H23.2L14.2 14.0Z";
    let shadow = ground_shadow("cu", 32.0, 58.6, 19.0, 1.9, 0.22);
    let bracket = satin_shape(
        "cub",
        &bracket_path,
        &pal.blue.light,
        &pal.blue.deep,
        &pal.blue.ink,
    ) + &fill_with(fold_facet, &pal.blue.pale, r#" opacity="0.22""#);
    let cube_outer = rounded_poly(
        &[
            (41.2, 20.6),
            (53.4, 26.4),
            (53.4, 37.6),
            (41.2, 43.4),
            (29.0, 37.6),
            (29.0, 26.4),
        ],
        1.6,
    );
    let cube_top = "M41.2 20.6L53.4 26.4L41.2 32.2L29.0 26.4Z";
    let cube_right = "M41.2 32.2L53.4 26.4V37.6L41.2 43.4Z";
    let cube = satin3("cuc", &cube_outer, [gr::HI, gr::PAGE, gr::LIGHT], gr::DEEP)
        + &fill_with(cube_top, "#ffffff", r#" opacity="0.48""#)
        + &fill_with(cube_right, gr::DEEP, r#" opacity="0.24""#);
    shadow + &bracket + &cube
}

fn fontforge(pal: &Palette) -> String {
    const CALLIGRAPHY: &str = concat!(
        "M47.2 16.8",
        "C44.6 11.4 38.8 8.8 32.0 8.8",
        "C22.0 8.8 15.2 14.2 15.2 21.2",
        "C15.2 28.4 20.8 32.2 29.6 35.0",
        "C37.2 37.4 40.6 39.8 40.6 43.6",
        "C40.6 47.4 37.0 49.6 31.6 49.6",
        "C25.6 49.6 21.8 46.8 19.6 42.6",
        "Q17.8 45.2 16.8 47.2",
        "C19.4 52.6 25.2 55.2 32.0 55.2",
        "C42.0 55.2 48.8 49.8 48.8 42.8",
        "C48.8 35.6 43.2 31.8 34.4 29.0",
        "C26.8 26.6 23.4 24.2 23.4 20.4",
        "C23.4 16.6 27.0 14.4 32.4 14.4",
        "C38.4 14.4 42.2 17.2 44.4 21.4",
        "Q46.2 18.8 47.2 16.8Z",
    );
    const SHEEN: &str = concat!(
        "M45.2 16.4",
        "C42.6 12.2 37.8 10.2 32.0 10.2",
        "C23.4 10.2 17.4 14.8 17.4 21.0",
        "C17.4 27.0 22.0 30.4 30.6 33.2",
        "C38.4 35.8 42.4 38.6 42.4 43.4",
    );
    let shadow = ground_shadow("ff", 32.0, 58.4, 18.0, 1.9, 0.22);
    let glyph = satin_shape(
        "ffg",
        CALLIGRAPHY,
        &pal.slate.base,
        &pal.slate.ink,
        &pal.slate.ink,
    );
    let sheen = clip_def("ffcp", CALLIGRAPHY)
        + &format!(
            r#"<g clip-path="url(#ffcp)" opacity="0.24">{}</g>"#,
            line(SHEEN, gr::HI, 2.2, "round"),
        );
    let arms = "M11.6 10.6H52.4M11.6 53.4H52.4";
    let tangents = format!(
        r#"<g opacity="0.20" transform="translate(0 0.7)">{}</g>{}"#,
        line(arms, "#000000", 2.2, "round"),
        line(arms, &pal.amber.base, 1.8, "round"),
    );
    let mut handles = String::new();
    for (idx, (hx, hy)) in [(11.6, 10.6), (52.4, 10.6), (11.6, 53.4), (52.4, 53.4)]
        .into_iter()
        .enumerate()
    {
        let id = format!("ffh{idx}");
        handles.push_str(&satin_shape(
            &id,
            &circ(hx, hy, 2.6),
            &pal.amber.light,
            &pal.orange.deep,
            &pal.orange.ink,
        ));
        handles.push_str(&fill(&circ(hx, hy, 0.9), &pal.amber.pale));
    }
    let mut nodes = String::new();
    for (idx, (nx, ny)) in [(32.0, 10.6), (32.0, 32.0), (32.0, 53.4)]
        .into_iter()
        .enumerate()
    {
        let id = format!("ffn{idx}");
        nodes.push_str(&satin3(
            &id,
            &rr(nx - 3.1, ny - 3.1, 6.2, 6.2, 1.2),
            [gr::HI, gr::PAGE, gr::LIGHT],
            gr::INK,
        ));
        nodes.push_str(&fill(
            &rr(nx - 1.1, ny - 1.1, 2.2, 2.2, 0.4),
            &pal.slate.ink,
        ));
    }
    shadow + &glyph + &sheen + &tangents + &handles + &nodes
}

fn aseprite(pal: &Palette) -> String {
    const BODY: &str = "M11.0 6.8H53.0V11.0H57.2V53.0H53.0V57.2H11.0V53.0H6.8V11.0H11.0Z";
    const FACE: &str = "M15.2 11.0H48.8V15.2H53.0V48.8H48.8V53.0H15.2V48.8H11.0V15.2H15.2Z";
    const CHIN: &str = "M11.0 44.6H15.2V48.8H48.8V44.6H53.0V48.8H48.8V53.0H15.2V48.8H11.0Z";
    let shadow = ground_shadow("as", 32.0, 58.6, 19.0, 1.9, 0.22);
    let frame = satin_shape("asf", BODY, &pal.slate.deep, &pal.slate.ink, &pal.slate.ink);
    let face = satin3("ass", FACE, ["#ffffff", gr::HI, gr::PAGE], gr::BASE);
    let chin = vgrad("asch", gr::LIGHT, gr::BASE)
        + &format!(r#"<path d="{CHIN}" fill="url(#asch)" opacity="0.72"/>"#);
    let eyes = fill(&rect(21.4, 21.8, 4.0, 11.0), &pal.slate.ink)
        + &fill(&rect(38.6, 21.8, 4.0, 11.0), &pal.slate.ink);
    let cheeks = fill_with(
        &rect(15.6, 33.8, 4.2, 3.0),
        &pal.pink.light,
        r#" opacity="0.82""#,
    ) + &fill_with(
        &rect(44.2, 33.8, 4.2, 3.0),
        &pal.pink.light,
        r#" opacity="0.82""#,
    );
    shadow + &frame + &face + &chin + &eyes + &cheeks
}

fn diamond_tile(cx: f64, cy: f64, half_diag: f64, corner_r: f64) -> String {
    rounded_poly(
        &[
            (cx, cy - half_diag),
            (cx + half_diag, cy),
            (cx, cy + half_diag),
            (cx - half_diag, cy),
        ],
        corner_r,
    )
}

fn pixelorama(pal: &Palette) -> String {
    let step = 12.4 * std::f64::consts::FRAC_1_SQRT_2;
    let half_diag = 10.8 * std::f64::consts::FRAC_1_SQRT_2;
    let layout: [(i32, i32, &Tones); 9] = [
        (-1, -1, &pal.teal),
        (0, -1, &pal.blue),
        (1, -1, &pal.amber),
        (-1, 0, &pal.blue),
        (0, 0, &pal.amber),
        (1, 0, &pal.pink),
        (-1, 1, &pal.teal),
        (0, 1, &pal.pink),
        (1, 1, &pal.amber),
    ];
    let shadow = ground_shadow("px", 32.0, 58.6, 15.5, 1.9, 0.22);
    let mut tiles = String::new();
    for (idx, (row, col, tone)) in layout.into_iter().enumerate() {
        let cx = 32.0 + f64::from(col - row) * step;
        let cy = 32.0 + f64::from(col + row) * step;
        let path = diamond_tile(cx, cy, half_diag, 1.7);
        let id = format!("pxt{idx}");
        let top = if row == 0 && col == 0 {
            &tone.pale
        } else {
            &tone.light
        };
        tiles.push_str(&satin_shape(&id, &path, top, &tone.deep, &tone.ink));
    }
    shadow + &tiles
}

fn scribus(pal: &Palette) -> String {
    const RIBBON: &str = concat!(
        "M15.4 45.2",
        "C21.2 48.2 28.4 44.6 34.4 45.4",
        "C39.6 46.0 44.4 48.4 47.6 45.8",
        "C44.4 51.4 37.8 52.8 31.6 50.8",
        "C25.2 48.8 19.6 49.4 15.4 45.2Z",
    );
    const NIB: &str = concat!(
        "M42.8 14.8",
        "L49.2 21.2",
        "C45.8 28.6 40.4 33.4 33.4 36.8",
        "L19.0 44.6",
        "L26.8 30.2",
        "C30.2 23.2 35.0 17.8 42.8 14.8Z",
    );
    const NIB_SHADE: &str = "M49.2 21.2C45.8 28.6 40.4 33.4 33.4 36.8L19.0 44.6L46.0 18.0Z";
    let base = disc_base("scb", &pal.blue.light, &pal.blue.deep, &pal.blue.ink);
    let ring = format!(
        r#"<circle cx="32" cy="32" r="21.6" fill="none" stroke="{pale}" stroke-opacity="0.28" stroke-width="1.1"/>"#,
        pale = pal.blue.pale,
    );
    let ribbon = fill(RIBBON, &pal.blue.pale);
    let collar = rounded_poly(
        &[(41.0, 14.0), (44.4, 10.6), (53.2, 19.4), (49.8, 22.8)],
        1.6,
    );
    let nib_cast = fill_with(
        NIB,
        "#000000",
        r#" opacity="0.20" transform="translate(1.0 1.8)""#,
    );
    let nib = satin3("scn", NIB, [gr::HI, gr::PAGE, gr::LIGHT], gr::DEEP)
        + &fill_with(NIB_SHADE, gr::DEEP, r#" opacity="0.24""#)
        + &line("M32.6 31.0L19.6 44.0", gr::INK, 1.4, "round")
        + &fill(&circ(33.4, 30.2, 2.2), gr::INK);
    let grip = satin_shape("scg", &collar, gr::DEEP, gr::INK, gr::INK);
    base + &ring + &ribbon + &nib_cast + &nib + &grip
}

fn kipi_panorama(pal: &Palette) -> String {
    const RIBBON: &str = concat!(
        "M7.8 11.4",
        "Q32.0 19.6 56.2 11.4",
        "Q58.4 10.8 58.4 13.4",
        "V50.6",
        "Q58.4 53.2 56.2 52.6",
        "Q32.0 44.4 7.8 52.6",
        "Q5.6 53.2 5.6 50.6",
        "V13.4",
        "Q5.6 10.8 7.8 11.4Z",
    );
    const BACK_RANGE: &str =
        "M5.6 37.0L16.5 24.0L27.5 34.0L41.0 25.0L54.0 34.5L58.4 31.2V52.0H5.6Z";
    const FRONT_RANGE: &str = "M5.6 45.0L19.0 29.0L31.5 41.5L45.5 31.5L58.4 42.0V52.0H5.6Z";
    let shadow = ground_shadow("kp", 32.0, 54.6, 22.0, 1.9, 0.22);
    let sky =
        vgrad3("kps", &pal.blue.pale, &pal.blue.light, &pal.teal.light) + &clip_def("kpc", RIBBON);
    let sun = fill(&circ(45.5, 22.8, 3.8), &pal.amber.pale);
    let seams = line("M23.2 14.4V49.6M40.8 14.4V49.6", "#ffffff", 0.9, "butt");
    let mountains = fill(BACK_RANGE, &pal.blue.base)
        + &fill(FRONT_RANGE, &pal.teal.deep)
        + &format!(r#"<g opacity="0.28">{seams}</g>"#);
    let content = format!(
        r#"<g clip-path="url(#kpc)"><path d="{RIBBON}" fill="url(#kps)"/>{sun}{mountains}</g>"#
    );
    let finish = inner_top_rim("kp", RIBBON, "#ffffff", 0.36, 1.5, None)
        + &subtle_contour_stroke("kp", RIBBON, &pal.blue.ink, 0.12, 0.30, 0.75, None);
    shadow + &sky + &content + &finish
}

fn upscayl(pal: &Palette) -> String {
    let shadow = ground_shadow("up", 32.0, 58.6, 19.0, 1.9, 0.22);
    let pixels: [(f64, f64, &str); 9] = [
        (6.8, 49.0, &pal.slate.deep),
        (16.0, 49.0, &pal.blue.deep),
        (6.8, 39.8, &pal.blue.deep),
        (16.0, 39.8, &pal.violet.deep),
        (25.2, 39.8, &pal.blue.base),
        (6.8, 30.6, &pal.slate.base),
        (16.0, 30.6, &pal.blue.base),
        (16.0, 21.4, &pal.violet.base),
        (25.2, 21.4, &pal.violet.light),
    ];
    let mut grid = String::new();
    for (idx, (px, py, tone)) in pixels.into_iter().enumerate() {
        let cell = rr(px, py, 8.2, 8.2, 1.6);
        let id = format!("upp{idx}");
        grid.push_str(&satin_shape(
            &id,
            &cell,
            tone,
            &pal.slate.ink,
            &pal.slate.ink,
        ));
    }
    let crystal_path = rounded_poly(
        &[
            (41.2, 6.8),
            (57.2, 39.4),
            (46.8, 57.2),
            (25.2, 57.2),
            (25.2, 36.4),
        ],
        2.0,
    );
    let right_facet = "M41.2 6.8L57.2 39.4L46.8 57.2L37.4 57.2Z";
    let crystal = diag_satin(
        "upc",
        &crystal_path,
        &pal.violet.pale,
        &pal.blue.base,
        &pal.violet.ink,
    ) + &fill_with(right_facet, &pal.violet.deep, r#" opacity="0.52""#)
        + &line("M41.2 8.2L37.6 56.2", "#ffffff", 1.2, "round");
    let sparkle =
        "M15.6 10.4L17.0 14.0L20.6 15.4L17.0 16.8L15.6 20.4L14.2 16.8L10.6 15.4L14.2 14.0Z";
    shadow + &grid + &crystal + &fill(sparkle, &pal.violet.pale)
}

fn curtail(pal: &Palette) -> String {
    let shadow = ground_shadow("ct", 32.0, 54.6, 18.0, 1.9, 0.22);
    let card_path = rr(20.4, 11.0, 23.2, 42.0, 4.2);
    let card = satin3("ctc", &card_path, [gr::HI, gr::PAGE, gr::LIGHT], gr::DEEP);
    let photo_path = rr(23.4, 14.2, 17.2, 28.4, 2.2);
    let photo = vgrad("ctp", &pal.blue.light, &pal.teal.light)
        + &clip_def("ctpc", &photo_path)
        + &format!(
            r#"<g clip-path="url(#ctpc)"><path d="{photo_path}" fill="url(#ctp)"/><circle cx="35.6" cy="20.2" r="2.6" fill="{sun}"/><path d="M23.4 37.0L29.6 27.6L35.4 33.4L39.2 29.6L40.6 32.0V42.6H23.4Z" fill="{hill}"/></g>"#,
            sun = pal.amber.pale,
            hill = pal.teal.deep,
        );
    let left_arrow = rounded_poly(
        &[
            (5.6, 27.2),
            (13.8, 27.2),
            (13.8, 21.4),
            (23.0, 32.0),
            (13.8, 42.6),
            (13.8, 36.8),
            (5.6, 36.8),
        ],
        1.6,
    );
    let right_arrow = rounded_poly(
        &[
            (58.4, 27.2),
            (50.2, 27.2),
            (50.2, 21.4),
            (41.0, 32.0),
            (50.2, 42.6),
            (50.2, 36.8),
            (58.4, 36.8),
        ],
        1.6,
    );
    let left_clamp = satin_shape(
        "ctl",
        &left_arrow,
        &pal.amber.light,
        &pal.orange.deep,
        &pal.orange.ink,
    );
    let right_clamp = satin_shape(
        "ctr",
        &right_arrow,
        &pal.amber.light,
        &pal.orange.deep,
        &pal.orange.ink,
    );
    shadow + &card + &photo + &left_clamp + &right_clamp
}

fn drawing(pal: &Palette) -> String {
    const PALETTE_OUTLINE: &str = concat!(
        "M30.0 12.2",
        "C44.4 12.2 55.2 19.6 55.2 29.2",
        "C55.2 35.0 49.4 36.4 45.6 38.4",
        "C42.2 40.2 44.6 46.8 41.2 50.4",
        "C38.4 53.2 31.6 53.0 26.0 52.6",
        "C13.6 51.6 5.6 43.2 5.6 32.4",
        "C5.6 20.6 16.2 12.2 30.0 12.2Z",
    );
    let hole = circ(34.6, 44.4, 4.0);
    let shadow = ground_shadow("dr", 31.0, 54.6, 21.0, 1.9, 0.22);
    let board = vgrad("drb", &pal.amber.page, &pal.amber.fold)
        + &format!(r#"<path d="{PALETTE_OUTLINE}{hole}" fill="url(#drb)" fill-rule="evenodd"/>"#)
        + &inner_top_rim("drb", PALETTE_OUTLINE, "#ffffff", 0.44, 1.5, None)
        + &subtle_contour_stroke(
            "drb",
            PALETTE_OUTLINE,
            &pal.amber.deep,
            0.14,
            0.32,
            0.75,
            None,
        )
        + &format!(
            r#"<circle cx="34.6" cy="44.4" r="4.0" fill="none" stroke="{deep}" stroke-opacity="0.34" stroke-width="0.9"/>"#,
            deep = pal.amber.deep,
        );
    let dabs = [
        (14.8, 35.6, &pal.pink),
        (16.8, 24.0, &pal.orange),
        (27.6, 19.2, &pal.green),
        (39.4, 21.8, &pal.blue),
    ];
    let mut paint = String::new();
    for (idx, (dx, dy, tone)) in dabs.into_iter().enumerate() {
        let id = format!("drd{idx}");
        paint.push_str(&satin_shape(
            &id,
            &circ(dx, dy, 4.1),
            &tone.light,
            &tone.deep,
            &tone.ink,
        ));
        paint.push_str(&fill_with(
            &circ(dx - 1.3, dy - 1.3, 1.1),
            "#ffffff",
            r#" opacity="0.52""#,
        ));
    }
    let brush = angled_brush(
        "drbr",
        (56.8, 12.6),
        (35.8, 38.2),
        5.0,
        [&pal.violet.light, &pal.violet.deep],
        &pal.violet.ink,
    );
    shadow + &board + &paint + &brush
}

fn quad_path(pts: [(f64, f64); 4]) -> String {
    format!(
        "M{} {}L{} {}L{} {}L{} {}Z",
        f2(pts[0].0),
        f2(pts[0].1),
        f2(pts[1].0),
        f2(pts[1].1),
        f2(pts[2].0),
        f2(pts[2].1),
        f2(pts[3].0),
        f2(pts[3].1),
    )
}

fn sweethome3d(pal: &Palette) -> String {
    let hex = [
        on_circle(32.0, 32.0, 25.5, -90.0),
        on_circle(32.0, 32.0, 25.5, -30.0),
        on_circle(32.0, 32.0, 25.5, 30.0),
        on_circle(32.0, 32.0, 25.5, 90.0),
        on_circle(32.0, 32.0, 25.5, 150.0),
        on_circle(32.0, 32.0, 25.5, 210.0),
    ];
    let center = (32.0, 32.0);
    let outline = rounded_poly(&hex, 2.8);
    let left_wall = quad_path([hex[0], center, hex[4], hex[5]]);
    let right_wall = quad_path([hex[0], hex[1], hex[2], center]);
    let floor = quad_path([center, hex[2], hex[3], hex[4]]);
    let creases = format!(
        "M{} {}L32 32M{} {}L32 32L{} {}",
        f2(hex[0].0),
        f2(hex[0].1),
        f2(hex[4].0),
        f2(hex[4].1),
        f2(hex[2].0),
        f2(hex[2].1),
    );
    let shadow = ground_shadow("sh", 32.0, 58.3, 18.0, 1.9, 0.22);
    let room = clip_def("shc", &outline)
        + &vgrad("shl", &pal.blue.light, &pal.blue.base)
        + &vgrad("shr", &pal.blue.base, &pal.blue.deep)
        + &vgrad("shf", &pal.amber.light, &pal.orange.base)
        + &format!(
            r#"<g clip-path="url(#shc)"><path d="{left_wall}" fill="url(#shl)"/><path d="{right_wall}" fill="url(#shr)"/><path d="{floor}" fill="url(#shf)"/><g opacity="0.24">{}</g></g>"#,
            line(&creases, &pal.blue.ink, 1.0, "round"),
        )
        + &inner_top_rim("shh", &outline, "#ffffff", 0.36, 1.5, None)
        + &subtle_contour_stroke("shh", &outline, &pal.blue.ink, 0.12, 0.32, 0.75, None);
    let cube_mid = (32.0, 35.6);
    let cube_pts = [
        on_circle(cube_mid.0, cube_mid.1, 14.4, -90.0),
        on_circle(cube_mid.0, cube_mid.1, 14.4, -30.0),
        on_circle(cube_mid.0, cube_mid.1, 14.4, 30.0),
        on_circle(cube_mid.0, cube_mid.1, 14.4, 90.0),
        on_circle(cube_mid.0, cube_mid.1, 14.4, 150.0),
        on_circle(cube_mid.0, cube_mid.1, 14.4, 210.0),
    ];
    let cube_outline = rounded_poly(&cube_pts, 1.6);
    let cube_top = quad_path([cube_pts[0], cube_pts[1], cube_mid, cube_pts[5]]);
    let cube_left = quad_path([cube_pts[5], cube_mid, cube_pts[3], cube_pts[4]]);
    let cube_right = quad_path([cube_pts[1], cube_pts[2], cube_pts[3], cube_mid]);
    let floor_shadow = quad_path([(32.0, 36.2), (45.4, 43.9), (32.0, 51.6), (18.6, 43.9)]);
    let cube_edges = format!(
        "M{} {}L32 35.6L{} {}M32 35.6V{}",
        f2(cube_pts[5].0),
        f2(cube_pts[5].1),
        f2(cube_pts[1].0),
        f2(cube_pts[1].1),
        f2(cube_pts[3].1),
    );
    let cube = fill_with(&floor_shadow, &pal.orange.ink, r#" opacity="0.24""#)
        + &clip_def("shk", &cube_outline)
        + &format!(
            r#"<g clip-path="url(#shk)">{t}{l}{r}<g opacity="0.28">{e}</g></g>"#,
            t = fill(&cube_top, &pal.pink.light),
            l = fill(&cube_left, &pal.pink.base),
            r = fill(&cube_right, &pal.pink.deep),
            e = line(&cube_edges, "#ffffff", 0.9, "round"),
        )
        + &inner_top_rim("shq", &cube_outline, "#ffffff", 0.36, 1.2, None)
        + &subtle_contour_stroke("shq", &cube_outline, &pal.pink.ink, 0.14, 0.36, 0.75, None);
    shadow + &room + &cube
}
