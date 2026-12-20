//! Free sculpted silhouettes for office suites, note-taking apps, knowledge
//! bases, ebook readers, cloud sync clients, task managers, and finance apps.

use std::fmt::Write as _;

use super::{AliasGroup, AppIcon, dgrad, satin_shape, silver_metal, vgrad, vgrad3};
use crate::{
    draw::{
        circ, f2, fill, fill_with, folded, ground_shadow, inner_top_rim, line, rect, rr,
        subtle_contour_stroke,
    },
    marks::{arc_band, on_circle, rounded_poly},
    tones::{Tones, graphite as gr},
};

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

/// Symlink aliases mapping desktop, Flatpak, RPM, Arch, and `AppImage` icon
/// names to canonical office, note-taking, sync, and finance icons.
pub const LINKS: &[AliasGroup] = &[
    (
        "libreoffice-main",
        &[
            "org.libreoffice.LibreOffice.startcenter",
            "libreoffice",
            "libreoffice-startcenter",
            "libreoffice7.6-main",
            "libreoffice7.6-startcenter",
        ],
    ),
    (
        "libreoffice-writer",
        &[
            "org.libreoffice.LibreOffice.writer",
            "libreoffice7.6-writer",
        ],
    ),
    (
        "libreoffice-calc",
        &["org.libreoffice.LibreOffice.calc", "libreoffice7.6-calc"],
    ),
    (
        "libreoffice-impress",
        &[
            "org.libreoffice.LibreOffice.impress",
            "libreoffice7.6-impress",
            "libreoffice-chart",
            "org.libreoffice.LibreOffice.chart",
            "libreoffice7.6-chart",
        ],
    ),
    (
        "libreoffice-draw",
        &["org.libreoffice.LibreOffice.draw", "libreoffice7.6-draw"],
    ),
    (
        "libreoffice-base",
        &["org.libreoffice.LibreOffice.base", "libreoffice7.6-base"],
    ),
    (
        "libreoffice-math",
        &["org.libreoffice.LibreOffice.math", "libreoffice7.6-math"],
    ),
    (
        "asc-de",
        &["org.onlyoffice.desktopeditors", "onlyoffice-desktopeditors"],
    ),
    (
        "wps-office-wpsmain",
        &["com.wps.Office.wpsmain", "com.wps.Office2019.wpsmain"],
    ),
    (
        "obsidian",
        &["md.obsidian.Obsidian", "appimagekit-obsidian"],
    ),
    ("logseq", &["com.logseq.Logseq"]),
    (
        "joplin",
        &[
            "net.cozic.joplin_desktop",
            "org.joplinapp.joplin",
            "joplin-desktop",
            "appimagekit-joplin",
        ],
    ),
    ("notion", &["Notion"]),
    (
        "Notesnook",
        &["com.notesnook.Notesnook", "appimagekit-notesnook"],
    ),
    ("trilium", &["com.github.zadam.trilium", "trilium-notes"]),
    ("typora", &["io.typora.Typora"]),
    ("rnote", &["com.github.flxzt.rnote"]),
    ("anki", &["net.ankiweb.Anki"]),
    (
        "accessories-ebook-reader",
        &["org.gnome.Books", "gnome-books", "bookreader"],
    ),
    ("com.bilingify.readest", &["readest", "Readest"]),
    ("zotero", &["org.zotero.Zotero"]),
    ("pdfarranger", &["com.github.jeromerobert.pdfarranger"]),
    (
        "nextcloud",
        &["com.nextcloud.desktopclient.nextcloud", "Nextcloud"],
    ),
    ("dropbox", &["com.dropbox.Client", "caja-dropbox"]),
    ("mega", &["nz.mega.MEGAsync"]),
    (
        "syncthing-gtk",
        &["me.kozec.syncthingtk", "syncthing", "syncthingtray"],
    ),
    ("todoist", &["com.todoist.Todoist"]),
    (
        "planify",
        &["io.github.alainm23.planify", "com.github.alainm23.planner"],
    ),
    ("texstudio", &["org.texstudio.TeXstudio"]),
    ("skrooge", &["org.kde.skrooge"]),
    ("homebank", &["fr.free.Homebank"]),
    (
        "draw.io",
        &["com.jgraph.drawio.desktop", "drawio", "appimagekit-draw.io"],
    ),
];

/// Returns the 33 office, note-taking, knowledge base, ebook, sync, task, and
/// finance application icons.
pub fn icons() -> Vec<AppIcon> {
    let p = Palette::new();
    vec![
        ("libreoffice-main", libreoffice_main(&p)),
        ("libreoffice-writer", libreoffice_writer(&p)),
        ("libreoffice-calc", libreoffice_calc(&p)),
        ("libreoffice-impress", libreoffice_impress(&p)),
        ("libreoffice-draw", libreoffice_draw(&p)),
        ("libreoffice-base", libreoffice_base(&p)),
        ("libreoffice-math", libreoffice_math(&p)),
        ("asc-de", onlyoffice(&p)),
        ("wps-office-wpsmain", wps_office(&p)),
        ("obsidian", obsidian(&p)),
        ("logseq", logseq(&p)),
        ("joplin", joplin(&p)),
        ("notion", notion()),
        ("Notesnook", notesnook()),
        ("trilium", trilium(&p)),
        ("typora", typora(&p)),
        ("rnote", rnote(&p)),
        ("anki", anki(&p)),
        ("accessories-ebook-reader", ebook_reader(&p)),
        ("com.github.johnfactotum.Foliate", foliate(&p)),
        ("com.bilingify.readest", readest(&p)),
        ("zotero", zotero(&p)),
        ("pdfarranger", pdfarranger(&p)),
        ("nextcloud", nextcloud(&p)),
        ("dropbox", dropbox(&p)),
        ("mega", mega(&p)),
        ("syncthing-gtk", syncthing(&p)),
        ("todoist", todoist(&p)),
        ("planify", planify(&p)),
        ("texstudio", texstudio(&p)),
        ("skrooge", skrooge(&p)),
        ("homebank", homebank(&p)),
        ("draw.io", draw_io(&p)),
    ]
}

fn clip_def(id: &str, path_d: &str) -> String {
    format!(r#"<defs><clipPath id="{id}"><path d="{path_d}"/></clipPath></defs>"#)
}

fn radial_grad(id: &str, stops: [&str; 3]) -> String {
    let [top, mid, bottom] = stops;
    format!(
        r#"<defs><radialGradient id="{id}" cx="36%" cy="28%" r="70%"><stop offset="0%" stop-color="{top}"/><stop offset="56%" stop-color="{mid}"/><stop offset="100%" stop-color="{bottom}"/></radialGradient></defs>"#
    )
}

fn sculpted_disc(id: &str, radius: f64, stops: [&str; 3], contour: &str) -> String {
    let disc = circ(32.0, 32.0, radius);
    radial_grad(id, stops)
        + &format!(r#"<path d="{disc}" fill="url(#{id})"/>"#)
        + &inner_top_rim(id, &disc, "#ffffff", 0.34, 1.5, None)
        + &subtle_contour_stroke(id, &disc, contour, 0.10, 0.28, 0.75, None)
}

fn pill_bars(specs: &[(f64, f64, f64, f64)], colour: &str, opacity: &str) -> String {
    let extra = format!(r#" opacity="{opacity}""#);
    let mut out = String::new();
    for &(x, y, w, h) in specs {
        out.push_str(&fill_with(&rr(x, y, w, h, h / 2.0), colour, &extra));
    }
    out
}

fn libreoffice_page(tones: &Tones, neutral: bool, emblem: &str) -> String {
    let shadow = ground_shadow("lo", 32.0, 58.5, 17.0, 1.8, 0.20);
    let body = folded(12.0, 6.0, 40.0, 52.0, 5.5, 17.5);
    let corner = rounded_poly(&[(39.8, 6.0), (52.0, 6.0), (52.0, 18.2)], 2.0);
    let inner = folded(15.4, 9.4, 33.2, 45.2, 3.2, 15.0);
    let (frame_top, frame_bot, corner_top, corner_bot, page_bot, contour) = if neutral {
        (gr::DEEP, gr::INK, gr::HI, gr::LIGHT, gr::PAGE, gr::INK)
    } else {
        (
            tones.light.as_str(),
            tones.deep.as_str(),
            tones.base.as_str(),
            tones.deep.as_str(),
            tones.page.as_str(),
            tones.ink.as_str(),
        )
    };
    let frame_shape = satin_shape("lof", &body, frame_top, frame_bot, contour);
    let corner_shape = satin_shape("loc", &corner, corner_top, corner_bot, contour);
    let sheet_grad = vgrad("los", "#ffffff", page_bot);
    let sheet_stroke = subtle_contour_stroke("los", &inner, contour, 0.10, 0.22, 0.65, None);
    format!(
        r#"{sheet_grad}{shadow}{frame_shape}{corner_shape}<path d="{inner}" fill="url(#los)"/>{sheet_stroke}{emblem}"#
    )
}

fn libreoffice_main(p: &Palette) -> String {
    let s = &p.slate;
    let rules = pill_bars(
        &[
            (20.5, 29.0, 23.0, 2.8),
            (20.5, 35.2, 23.0, 2.6),
            (20.5, 41.2, 18.0, 2.6),
        ],
        &s.deep,
        "0.42",
    );
    let header = fill(&rr(20.5, 21.6, 12.5, 3.6, 1.8), gr::MID_DARK);
    libreoffice_page(s, true, &(header + &rules))
}

fn libreoffice_writer(p: &Palette) -> String {
    let b = &p.blue;
    let heading = fill(&rr(19.8, 22.8, 13.8, 3.4, 1.7), &b.base);
    let accent_card = fill_with(
        &rr(35.8, 22.8, 8.4, 9.4, 2.0),
        &b.light,
        r#" opacity="0.72""#,
    );
    let upper = pill_bars(&[(19.8, 29.0, 13.8, 2.4)], &b.ink, "0.55");
    let lower = pill_bars(
        &[
            (19.8, 35.0, 24.4, 2.4),
            (19.8, 40.2, 24.4, 2.4),
            (19.8, 45.4, 16.5, 2.4),
        ],
        &b.ink,
        "0.52",
    );
    libreoffice_page(b, false, &(heading + &accent_card + &upper + &lower))
}

fn libreoffice_calc(p: &Palette) -> String {
    let g = &p.green;
    let header = fill(&rr(19.6, 25.0, 24.8, 4.4, 1.8), &g.base);
    let mut cells = String::new();
    for row_y in [31.2, 36.4, 41.6] {
        cells.push_str(&fill_with(
            &rr(19.6, row_y, 7.2, 3.6, 1.1),
            &g.deep,
            r#" opacity="0.56""#,
        ));
        cells.push_str(&fill_with(
            &rr(28.4, row_y, 7.2, 3.6, 1.1),
            &g.base,
            r#" opacity="0.30""#,
        ));
        cells.push_str(&fill_with(
            &rr(37.2, row_y, 7.2, 3.6, 1.1),
            &g.base,
            r#" opacity="0.30""#,
        ));
    }
    let spark = fill(&rr(19.6, 46.8, 24.8, 2.6, 1.3), &g.light);
    libreoffice_page(g, false, &(header + &cells + &spark))
}

fn libreoffice_impress(p: &Palette) -> String {
    let o = &p.orange;
    let slide = rr(19.4, 26.2, 25.2, 17.0, 3.2);
    let slide_g = vgrad("lis", &o.base, &o.deep);
    let bars = fill(&rr(22.8, 35.8, 3.6, 4.6, 1.1), &o.pale)
        + &fill(&rr(27.8, 32.8, 3.6, 7.6, 1.1), &o.pale)
        + &fill(&rr(32.8, 30.2, 3.6, 10.2, 1.1), "#ffffff");
    let pie = format!(
        r#"<circle cx="40.2" cy="34.8" r="2.8" fill="{pale}" opacity="0.85"/><path d="M40.2 34.8V32.0A2.8 2.8 0 0 1 43.0 34.8Z" fill="{deep}"/>"#,
        pale = o.pale,
        deep = o.deep,
    );
    let stand = line("M32.0 43.4V47.6M26.6 47.6H37.4", &o.deep, 2.2, "round");
    let emblem = format!(r#"{slide_g}<path d="{slide}" fill="url(#lis)"/>{bars}{pie}{stand}"#);
    libreoffice_page(o, false, &emblem)
}

fn libreoffice_draw(p: &Palette) -> String {
    let a = &p.amber;
    let o = &p.orange;
    let square = rr(20.0, 32.4, 13.4, 13.4, 2.8);
    let triangle = rounded_poly(&[(33.6, 31.2), (43.8, 46.8), (23.4, 46.8)], 1.6);
    let tri_g = vgrad("ldt", &o.light, &o.deep);
    let emblem = format!(
        r#"{tri_g}<circle cx="35.6" cy="31.0" r="7.4" fill="{light}"/><path d="{square}" fill="{base}" opacity="0.92"/><path d="{triangle}" fill="{ink}" opacity="0.16" transform="translate(0 0.8)"/><path d="{triangle}" fill="url(#ldt)"/>"#,
        light = a.light,
        base = a.base,
        ink = a.ink,
    );
    libreoffice_page(a, false, &emblem)
}

fn libreoffice_base(p: &Palette) -> String {
    let v = &p.violet;
    let drum_g = vgrad("lbd", &v.base, &v.deep);
    let cap_g = vgrad("lbc", &v.pale, &v.light);
    let mut tiers = String::new();
    for top_y in [41.2, 35.0, 28.8] {
        let drum = format!(
            "M20.6 {ty}V{by}A11.4 3.6 0 0 0 43.4 {by}V{ty}Z",
            ty = f2(top_y),
            by = f2(top_y + 5.6),
        );
        let _ = write!(
            tiers,
            r#"<path d="{drum}" fill="url(#lbd)"/><ellipse cx="32" cy="{ty}" rx="11.4" ry="3.6" fill="url(#lbc)"/>"#,
            ty = f2(top_y),
        );
    }
    let seam = format!(
        r#"<path d="M20.6 34.8A11.4 3.6 0 0 0 43.4 34.8M20.6 41.0A11.4 3.6 0 0 0 43.4 41.0" fill="none" stroke="{ink}" stroke-opacity="0.22" stroke-width="0.9"/>"#,
        ink = v.ink,
    );
    libreoffice_page(v, false, &(drum_g + &cap_g + &tiers + &seam))
}

fn libreoffice_math(p: &Palette) -> String {
    let pk = &p.pink;
    let radical = "M19.8 39.2H23.2L26.8 46.8L31.8 29.2H44.4";
    let drop_line = line(radical, &pk.ink, 3.0, "round");
    let main_line = line(radical, &pk.deep, 3.0, "round");
    let radicand = fill(&rr(34.2, 35.4, 8.6, 8.6, 2.2), &pk.light)
        + &fill(&rr(36.5, 37.7, 4.0, 4.0, 1.0), "#ffffff");
    let emblem = format!(
        r#"<g opacity="0.18" transform="translate(0 0.8)">{drop_line}</g>{main_line}{radicand}"#
    );
    libreoffice_page(pk, false, &emblem)
}

fn iso_diamond(cy: f64) -> String {
    rounded_poly(
        &[(32.0, cy - 12.2), (57.4, cy), (32.0, cy + 12.2), (6.6, cy)],
        3.0,
    )
}

fn onlyoffice(p: &Palette) -> String {
    let shadow = ground_shadow("oo", 32.0, 58.4, 18.5, 1.9, 0.22);
    let bottom_d = iso_diamond(45.5);
    let mid_d = iso_diamond(32.0);
    let top_d = iso_diamond(18.5);
    let bottom_layer = satin_shape("oob", &bottom_d, &p.pink.light, &p.pink.deep, &p.pink.ink);
    let mid_layer = satin_shape("oom", &mid_d, &p.green.light, &p.green.deep, &p.green.ink);
    let top_layer = satin_shape("oot", &top_d, &p.blue.light, &p.blue.deep, &p.blue.ink);
    let clip_bot = clip_def("oobc", &bottom_d);
    let clip_mid = clip_def("oomc", &mid_d);
    let facet = rounded_poly(
        &[(32.0, 10.6), (48.4, 18.5), (32.0, 26.4), (15.6, 18.5)],
        2.0,
    );
    format!(
        r##"{clip_bot}{clip_mid}{shadow}{bottom_layer}<g clip-path="url(#oobc)"><path d="{mid_d}" fill="{pk_ink}" opacity="0.24" transform="translate(0 2.0)"/></g>{mid_layer}<g clip-path="url(#oomc)"><path d="{top_d}" fill="{gn_ink}" opacity="0.24" transform="translate(0 2.0)"/></g>{top_layer}<path d="{facet}" fill="#ffffff" opacity="0.18"/>"##,
        pk_ink = p.pink.ink,
        gn_ink = p.green.ink,
    )
}

fn wps_office(p: &Palette) -> String {
    const RIBBON: &str = "M15.0 20.4L21.6 43.6L32.0 26.8L42.4 43.6L49.0 20.4";
    const OUTER_LEGS: &str = "M15.0 20.4L21.6 43.6M49.0 20.4L42.4 43.6";
    let b = &p.blue;
    let tile = rr(6.0, 6.0, 52.0, 52.0, 12.0);
    let shadow = ground_shadow("wp", 32.0, 58.5, 20.5, 1.9, 0.22);
    let body = satin_shape("wp", &tile, &b.light, &b.deep, &b.ink);
    let drop_sh = line(RIBBON, &b.ink, 5.2, "round");
    let ribbon = line(RIBBON, &b.pale, 5.2, "round");
    let front = line(OUTER_LEGS, "#ffffff", 5.2, "round");
    format!(
        r#"{shadow}{body}<g opacity="0.26" transform="translate(0 1.3)">{drop_sh}</g>{ribbon}{front}"#
    )
}

const OBSIDIAN_GEM: &[(f64, f64)] = &[
    (33.5, 6.2),
    (48.8, 18.8),
    (51.6, 37.5),
    (34.8, 57.8),
    (19.4, 52.6),
    (12.4, 34.4),
    (18.6, 16.0),
];

fn obsidian(p: &Palette) -> String {
    let v = &p.violet;
    let shadow = ground_shadow("ob", 32.0, 58.4, 15.0, 1.8, 0.22);
    let gem = rounded_poly(OBSIDIAN_GEM, 1.8);
    let clip = clip_def("obc", &gem);
    let base_g = vgrad3("obg", &v.light, &v.base, &v.deep);
    let upper_left = "M18.6 16.0L33.5 6.2L31.0 23.0L12.4 34.4Z";
    let upper_right = "M33.5 6.2L48.8 18.8L37.4 41.0L31.0 23.0Z";
    let lower_right = "M48.8 18.8L51.6 37.5L34.8 57.8L37.4 41.0Z";
    let lower_left = "M12.4 34.4L31.0 23.0L37.4 41.0L19.4 52.6Z";
    let foot = "M19.4 52.6L37.4 41.0L34.8 57.8Z";
    let rim = inner_top_rim("ob", &gem, "#ffffff", 0.38, 1.5, None);
    let contour = subtle_contour_stroke("ob", &gem, &v.ink, 0.12, 0.32, 0.8, None);
    let facet_hi = dgrad("obhi", &v.pale, &v.light);
    let facet_lo = vgrad("oblo", &v.deep, &v.ink);
    format!(
        r##"{clip}{base_g}{facet_hi}{facet_lo}{shadow}<g clip-path="url(#obc)"><path d="{gem}" fill="url(#obg)"/><path d="{upper_left}" fill="url(#obhi)"/><path d="{upper_right}" fill="{base}"/><path d="{lower_left}" fill="{deep}" opacity="0.86"/><path d="{lower_right}" fill="url(#oblo)"/><path d="{foot}" fill="{ink}" opacity="0.72"/><path d="M33.5 6.2L31.0 23.0L37.4 41.0L34.8 57.8M12.4 34.4L31.0 23.0L48.8 18.8" fill="none" stroke="#ffffff" stroke-opacity="0.28" stroke-width="0.9"/></g>{rim}{contour}"##,
        base = v.base,
        deep = v.deep,
        ink = v.ink,
    )
}

fn logseq(p: &Palette) -> String {
    let t = &p.teal;
    let shadow = ground_shadow("ls", 32.0, 58.2, 18.5, 2.0, 0.22);
    let disc = sculpted_disc("ls", 25.5, [&t.base, &t.deep, &t.ink], &t.ink);
    let links = "M24.2 22.8Q33.0 25.5 38.6 36.2M24.2 22.8Q20.4 31.2 21.6 39.8M21.6 39.8Q30.0 41.2 38.6 36.2";
    let orb_g = radial_grad("lso", ["#ffffff", &t.pale, &t.light]);
    let mut orbs = String::new();
    for (cx, cy, rad) in [(38.6, 36.2, 9.8), (24.2, 22.8, 7.2), (21.6, 39.8, 5.2)] {
        let _ = write!(
            orbs,
            r#"<circle cx="{x}" cy="{sy}" r="{r}" fill="{ink}" opacity="0.26"/><circle cx="{x}" cy="{y}" r="{r}" fill="url(#lso)"/>"#,
            x = f2(cx),
            y = f2(cy),
            sy = f2(cy + 1.1),
            r = f2(rad),
            ink = t.ink,
        );
    }
    let edges = line(links, &t.light, 2.2, "round");
    format!(
        r#"{orb_g}{shadow}{disc}<g opacity="0.72">{edges}</g>{orbs}<circle cx="38.6" cy="36.2" r="3.4" fill="{base}" opacity="0.42"/>"#,
        base = t.base,
    )
}

const JOPLIN_J: &str = concat!(
    "M31.5 15.5H44.1",
    "A2.5 2.5 0 0 1 44.1 20.5",
    "H42.4Q41.2 20.5 41.2 21.7V36.5",
    "A12 12 0 0 1 17.2 36.5",
    "A3.4 3.4 0 0 1 24.0 36.5",
    "A5.2 5.2 0 0 0 34.4 36.5",
    "V21.7Q34.4 20.5 33.2 20.5H31.5",
    "A2.5 2.5 0 0 1 31.5 15.5Z",
);

fn joplin(p: &Palette) -> String {
    let b = &p.blue;
    let tile = rr(6.0, 6.0, 52.0, 52.0, 12.0);
    let shadow = ground_shadow("jp", 32.0, 58.5, 20.5, 1.9, 0.22);
    let body = satin_shape("jp", &tile, &b.light, &b.deep, &b.ink);
    let mark_g = vgrad("jpg", "#ffffff", &b.pale);
    format!(
        r#"{mark_g}{shadow}{body}<path d="{JOPLIN_J}" fill="{ink}" opacity="0.26" transform="translate(0 1.3)"/><path d="{JOPLIN_J}" fill="url(#jpg)"/>"#,
        ink = b.ink,
    )
}

const NOTION_N: &str = concat!(
    "M16.5 17.0H26.8L39.4 37.2V21.8",
    "Q39.4 20.2 37.6 20.2H35.5V17.0H47.5V20.2",
    "H45.6Q43.8 20.2 43.8 21.8V47.0H38.6",
    "L24.6 24.6V42.2Q24.6 43.8 26.4 43.8H28.5V47.0",
    "H16.5V43.8H18.4Q20.2 43.8 20.2 42.2V21.8",
    "Q20.2 20.2 18.4 20.2H16.5Z",
);

fn notion() -> String {
    let shadow = ground_shadow("nt", 32.0, 58.5, 20.5, 1.9, 0.20);
    let card = rr(6.0, 6.0, 52.0, 52.0, 11.0);
    let border = rr(7.3, 7.3, 49.4, 49.4, 9.7);
    let card_grad = vgrad("ntc", "#ffffff", gr::PAGE);
    let mark_grad = vgrad("ntn", gr::MID_DARK, gr::INK);
    let rim = inner_top_rim("nt", &card, "#ffffff", 0.55, 1.6, None);
    let contour = subtle_contour_stroke("nt", &card, gr::INK, 0.10, 0.24, 0.75, None);
    let (mid_dark, ink) = (gr::MID_DARK, gr::INK);
    format!(
        r#"{card_grad}{mark_grad}{shadow}<path d="{card}" fill="url(#ntc)"/>{rim}<path d="{border}" fill="none" stroke="{mid_dark}" stroke-width="2.6"/>{contour}<path d="{NOTION_N}" fill="{ink}" opacity="0.16" transform="translate(0 1.0)"/><path d="{NOTION_N}" fill="url(#ntn)"/>"#
    )
}

fn notesnook_bracket(
    start_y: f64,
    end_y: f64,
    side_out: f64,
    side_in: f64,
    from_deg: f64,
    to_deg: f64,
) -> String {
    const R_OUT: f64 = 12.2;
    const R_IN: f64 = 6.6;
    let ro = f2(R_OUT);
    let ri = f2(R_IN);
    let outer_start = on_circle(32.0, start_y, R_OUT, from_deg);
    let outer_end = on_circle(32.0, end_y, R_OUT, to_deg);
    let inner_end = on_circle(32.0, end_y, R_IN, to_deg);
    let inner_start = on_circle(32.0, start_y, R_IN, from_deg);
    format!(
        "M{} {}A{ro} {ro} 0 0 1 {} {}V{}A{ro} {ro} 0 0 1 {} {}L{} {}A{ri} {ri} 0 0 0 {} {}V{}A{ri} {ri} 0 0 0 {} {}Z",
        f2(outer_start.0),
        f2(outer_start.1),
        f2(side_out),
        f2(start_y),
        f2(end_y),
        f2(outer_end.0),
        f2(outer_end.1),
        f2(inner_end.0),
        f2(inner_end.1),
        f2(side_in),
        f2(end_y),
        f2(start_y),
        f2(inner_start.0),
        f2(inner_start.1),
    )
}

fn notesnook() -> String {
    let shadow = ground_shadow("nn", 32.0, 58.5, 20.5, 1.9, 0.22);
    let card = rr(6.0, 6.0, 52.0, 52.0, 11.0);
    let cover = satin_shape("nn", &card, gr::MID_DARK, gr::INK, gr::INK);
    let ring = notesnook_bracket(26.8, 37.2, 44.2, 38.6, -117.0, 28.0)
        + &notesnook_bracket(37.2, 26.8, 19.8, 25.4, 63.0, 208.0);
    let ring_grad = vgrad("nnm", "#ffffff", gr::HI);
    format!(
        r##"{ring_grad}{shadow}{cover}<path d="{ring}" fill="#000000" opacity="0.34" transform="translate(0 1.4)"/><path d="{ring}" fill="url(#nnm)"/>"##
    )
}

fn petal_path(deg: f64, len: f64, bulge: f64) -> String {
    let rad = deg.to_radians();
    let (uy, ux) = rad.sin_cos();
    let (nx, ny) = (-uy, ux);
    let tip = (32.0 + len * ux, 32.0 + len * uy);
    let right_base = (
        32.0 + 0.36 * len * ux + bulge * nx,
        32.0 + 0.36 * len * uy + bulge * ny,
    );
    let right_tip = (
        32.0 + 0.78 * len * ux + 0.56 * bulge * nx,
        32.0 + 0.78 * len * uy + 0.56 * bulge * ny,
    );
    let left_tip = (
        32.0 + 0.78 * len * ux - 0.56 * bulge * nx,
        32.0 + 0.78 * len * uy - 0.56 * bulge * ny,
    );
    let left_base = (
        32.0 + 0.36 * len * ux - bulge * nx,
        32.0 + 0.36 * len * uy - bulge * ny,
    );
    format!(
        "M32 32C{} {} {} {} {} {}C{} {} {} {} 32 32Z",
        f2(right_base.0),
        f2(right_base.1),
        f2(right_tip.0),
        f2(right_tip.1),
        f2(tip.0),
        f2(tip.1),
        f2(left_tip.0),
        f2(left_tip.1),
        f2(left_base.0),
        f2(left_base.1),
    )
}

fn trilium(p: &Palette) -> String {
    let g = &p.green;
    let a = &p.amber;
    let shadow = ground_shadow("tr", 32.0, 58.2, 16.0, 1.9, 0.20);
    let mut sepals = String::new();
    for (idx, deg) in [-30.0_f64, 90.0, 210.0].into_iter().enumerate() {
        let path = petal_path(deg, 25.4, 9.2);
        sepals.push_str(&satin_shape(
            &format!("ts{idx}"),
            &path,
            &g.base,
            &g.deep,
            &g.ink,
        ));
    }
    let mut petals = String::new();
    let mut veins = String::new();
    for (idx, deg) in [-90.0_f64, 30.0, 150.0].into_iter().enumerate() {
        let path = petal_path(deg, 25.8, 13.6);
        petals.push_str(&satin_shape(
            &format!("tp{idx}"),
            &path,
            &g.pale,
            &g.base,
            &g.ink,
        ));
        let tip = on_circle(32.0, 32.0, 17.5, deg);
        let _ = write!(veins, "M32 32L{} {}", f2(tip.0), f2(tip.1));
    }
    let core_g = radial_grad("trc", ["#ffffff", &a.light, &a.deep]);
    let vein_el = line(&veins, &g.deep, 1.2, "round");
    format!(
        r#"{core_g}{shadow}{sepals}{petals}<g opacity="0.34">{vein_el}</g><circle cx="32" cy="32.8" r="4.8" fill="{ink}" opacity="0.22"/><circle cx="32" cy="32" r="4.8" fill="url(#trc)"/>"#,
        ink = g.ink,
    )
}

const TYPORA_COLUMN: &str = concat!(
    "M20.4 16.4H45.6V23.4H42.4",
    "C42.0 21.4 40.6 20.4 38.0 20.4",
    "H35.6V45.4H39.8V48.6H26.2V45.4H30.4V20.4",
    "H28.0C25.4 20.4 24.0 21.4 23.6 23.4H20.4Z",
);

fn typora(p: &Palette) -> String {
    let a = &p.amber;
    let shadow = ground_shadow("ty", 32.0, 58.4, 16.5, 1.8, 0.18);
    let sheet = rr(12.2, 6.2, 39.6, 51.6, 5.8);
    let clip = clip_def("tyc", &sheet);
    let page = satin_shape("typ", &sheet, "#ffffff", gr::PAGE, gr::DEEP);
    let column = satin_shape("tyt", TYPORA_COLUMN, gr::MID_DARK, gr::INK, gr::INK);
    let guides = line(
        "M15.0 20.4H49.0M15.0 34.4H49.0M15.0 48.6H49.0",
        gr::LIGHT,
        0.8,
        "round",
    );
    format!(
        r#"{clip}{shadow}{page}<g clip-path="url(#tyc)"><g opacity="0.55">{guides}</g><path d="M18.2 9.2V54.8" stroke="{rule}" stroke-opacity="0.52" stroke-width="1.2"/></g><path d="{TYPORA_COLUMN}" fill="{ink}" opacity="0.16" transform="translate(0 1.1)"/>{column}"#,
        rule = a.base,
        ink = gr::INK,
    )
}

fn rnote(p: &Palette) -> String {
    let a = &p.amber;
    let t = &p.teal;
    let shadow = ground_shadow("rn", 32.0, 54.6, 22.0, 1.9, 0.20);
    let pad = rr(5.2, 13.4, 48.4, 40.2, 6.8);
    let clip = clip_def("rnc", &pad);
    let pad_shape = satin_shape("rnp", &pad, &a.pale, &a.page, &a.deep);
    let header_g = vgrad("rnh", &a.light, &a.base);
    let header = rect(5.2, 13.4, 48.4, 7.6);
    let mut rings = String::new();
    for x_pos in [13.0, 21.0, 29.0, 37.0, 45.0] {
        rings.push_str(&fill(&rr(x_pos, 15.2, 3.0, 4.2, 1.5), &a.ink));
    }
    let ink_wave = "M12.2 44.6C16.8 35.8 21.6 46.2 27.0 39.2C29.8 35.6 32.0 35.8 34.4 34.6";
    let wave_el = line(ink_wave, &t.base, 3.0, "round");
    let barrel = rr(40.4, 18.9, 21.8, 7.6, 3.6);
    let collar = rect(37.0, 18.9, 3.4, 7.6);
    let nib = "M29.5 22.7L37.0 19.2V26.2Z";
    let barrel_shape = satin_shape("rnb", &barrel, &t.light, &t.deep, &t.ink);
    let metal = silver_metal("rns");
    format!(
        r#"{clip}{header_g}{metal}{shadow}{pad_shape}<g clip-path="url(#rnc)"><path d="{header}" fill="url(#rnh)"/>{rings}{wave_el}</g><g transform="rotate(-45 46.3 22.7)"><path d="{barrel}" fill="{ink}" opacity="0.22" transform="translate(0 1.4)"/><path d="{nib}" fill="url(#rns)"/><path d="M29.5 22.7L32.8 21.2V24.2Z" fill="{ink}"/><path d="{collar}" fill="url(#rns)"/>{barrel_shape}</g>"#,
        ink = gr::INK,
    )
}

fn tilted_star(
    cx: f64,
    cy: f64,
    r_outer: f64,
    r_inner: f64,
    tilt_deg: f64,
    corner_r: f64,
) -> String {
    let verts: Vec<(f64, f64)> = (0..10)
        .map(|idx| {
            let deg = -90.0 + tilt_deg + f64::from(idx) * 36.0;
            let radius = if idx % 2 == 0 { r_outer } else { r_inner };
            on_circle(cx, cy, radius, deg)
        })
        .collect();
    rounded_poly(&verts, corner_r)
}

fn anki(p: &Palette) -> String {
    let b = &p.blue;
    let shadow = ground_shadow("ak", 32.0, 58.2, 18.0, 2.0, 0.22);
    let outer_star = tilted_star(33.4, 33.1, 28.0, 14.4, -10.0, 3.8);
    let inner_star = tilted_star(33.4, 33.1, 21.4, 11.0, -10.0, 2.8);
    let rim_grad = vgrad3("ako", "#ffffff", gr::HI, gr::LIGHT);
    let rim_hi = inner_top_rim("ako", &outer_star, "#ffffff", 0.60, 1.5, None);
    let rim_contour = subtle_contour_stroke("ako", &outer_star, gr::DEEP, 0.14, 0.34, 0.85, None);
    let star_shape = satin_shape("aks", &inner_star, &b.light, &b.deep, &b.ink);
    format!(
        r#"{rim_grad}{shadow}<path d="{outer_star}" fill="url(#ako)"/>{rim_hi}{rim_contour}<path d="{inner_star}" fill="{ink}" opacity="0.20" transform="translate(0 1.0)"/>{star_shape}"#,
        ink = gr::INK,
    )
}

fn ebook_reader(p: &Palette) -> String {
    let g = &p.green;
    let a = &p.amber;
    let pk = &p.pink;
    let shadow = ground_shadow("eb", 32.0, 58.4, 17.5, 1.8, 0.20);
    let back_book = rr(35.6, 10.4, 16.2, 47.4, 4.0);
    let front_book = rr(12.2, 6.2, 27.6, 51.6, 4.6);
    let back_shape = satin_shape("ebb", &back_book, &a.light, &a.deep, &a.ink);
    let front_shape = satin_shape("ebf", &front_book, &g.light, &g.deep, &g.ink);
    let clip_back = clip_def("ebcb", &back_book);
    let clip_front = clip_def("ebcf", &front_book);
    let ribbon_g = vgrad("ebr", &pk.light, &pk.deep);
    let ribbon = "M25.6 6.2H32.2V23.8L28.9 20.8L25.6 23.8Z";
    let spine = rect(12.2, 6.2, 6.4, 51.6);
    let crest = rounded_poly(
        &[(29.0, 29.0), (34.0, 35.0), (29.0, 41.0), (24.0, 35.0)],
        1.2,
    );
    format!(
        r#"{clip_back}{clip_front}{ribbon_g}{shadow}{back_shape}<g clip-path="url(#ebcb)"><path d="{front_book}" fill="{a_ink}" opacity="0.24" transform="translate(1.8 0)"/></g>{front_shape}<g clip-path="url(#ebcf)"><path d="{spine}" fill="{g_ink}" opacity="0.34"/><path d="M18.6 6.2V57.8" stroke="{g_pale}" stroke-opacity="0.24" stroke-width="0.9"/><path d="{crest}" fill="{a_pale}" opacity="0.82"/><path d="{ribbon}" fill="url(#ebr)"/></g>"#,
        a_ink = a.ink,
        g_ink = g.ink,
        g_pale = g.pale,
        a_pale = a.pale,
    )
}

const FOLIATE_LEFT_PAGE: &str =
    "M32.0 15.2C25.2 10.4 15.8 9.8 8.4 13.4V47.6C15.8 44.4 25.2 45.2 32.0 50.0Z";
const FOLIATE_RIGHT_PAGE: &str =
    "M32.0 15.2C38.8 10.4 48.2 9.8 55.6 13.4V47.6C48.2 44.4 38.8 45.2 32.0 50.0Z";

fn foliate(p: &Palette) -> String {
    let g = &p.green;
    let shadow = ground_shadow("fo", 32.0, 54.6, 22.5, 1.9, 0.20);
    let cover = rr(5.2, 14.0, 53.6, 39.6, 5.5);
    let cover_shape = satin_shape("foc", &cover, &g.base, &g.deep, &g.ink);
    let left_page = satin_shape("fol", FOLIATE_LEFT_PAGE, "#ffffff", &g.page, &g.deep);
    let right_page = satin_shape("for", FOLIATE_RIGHT_PAGE, &g.pale, &g.fold, &g.deep);
    let leaf = "M43.8 22.4C49.6 25.4 50.4 33.4 44.2 38.4C38.4 35.4 38.0 27.6 43.8 22.4Z";
    let lines = pill_bars(
        &[
            (12.6, 21.2, 14.2, 2.2),
            (12.6, 26.2, 14.2, 2.2),
            (12.6, 31.2, 14.2, 2.2),
            (12.6, 36.2, 10.4, 2.2),
        ],
        &g.deep,
        "0.34",
    );
    format!(
        r#"{shadow}{cover_shape}{left_page}{right_page}<path d="M32 15.2V50.0" stroke="{ink}" stroke-opacity="0.26" stroke-width="1.2"/>{lines}<path d="{leaf}" fill="{base}"/><path d="M43.8 24.4V37.2" stroke="{pale}" stroke-opacity="0.65" stroke-width="1.0" stroke-linecap="round"/>"#,
        ink = g.ink,
        base = g.base,
        pale = g.pale,
    )
}

const READEST_COVER: &str = concat!(
    "M8.4 16.2H55.6Q57.2 16.2 57.2 17.8V48.6Q57.2 50.4 55.4 50.4",
    "H37.0C35.8 52.3 34.0 53.3 32.0 53.3C30.0 53.3 28.2 52.3 27.0 50.4",
    "H8.6Q6.8 50.4 6.8 48.6V17.8Q6.8 16.2 8.4 16.2Z",
);
const READEST_BLOCK: &str = concat!(
    "M9.2 15.2C16.0 12.8 25.0 13.4 32.0 18.0",
    "C39.0 13.4 48.0 12.8 54.8 15.2",
    "Q55.5 15.5 55.5 16.2V48.2",
    "C48.4 46.2 39.2 46.4 32.0 49.8",
    "C24.8 46.4 15.6 46.2 8.5 48.2V16.2Q8.5 15.5 9.2 15.2Z",
);
const READEST_STACK_LINES: &str = concat!(
    "M9.0 44.8C16.0 42.8 24.8 43.0 31.6 47.0",
    "M9.0 46.6C16.0 44.6 24.8 44.8 31.6 48.5",
    "M32.4 47.0C39.2 43.0 48.0 42.8 55.0 44.8",
    "M32.4 48.5C39.2 44.8 48.0 44.6 55.0 46.6",
);
const READEST_LEFT_PAGE: &str = concat!(
    "M10.8 13.2C17.4 10.8 25.8 11.8 32.0 17.2V45.6",
    "C25.8 41.0 17.4 40.3 10.8 42.2",
    "Q10.1 42.4 10.1 41.6V14.0Q10.1 13.4 10.8 13.2Z",
);
const READEST_RIGHT_BASE: &str = concat!(
    "M32.0 17.2C38.2 11.8 46.6 10.8 53.2 13.2",
    "Q53.9 13.4 53.9 14.0V41.6Q53.9 42.4 53.2 42.2",
    "C46.6 40.3 38.2 41.0 32.0 45.6Z",
);
const READEST_TURN_PAGE: &str = concat!(
    "M32.0 17.2C36.8 12.0 42.8 9.8 48.8 9.0",
    "Q49.5 8.9 49.5 9.7",
    "C49.7 18.8 49.7 28.2 49.5 37.0",
    "Q49.5 37.7 48.8 37.8",
    "C42.8 38.6 36.8 40.8 32.0 45.6Z",
);
const READEST_RIBBON: &str = concat!(
    "M38.4 41.4H44.0V55.9Q44.0 56.6 43.3 56.0",
    "L41.2 53.8L39.1 56.0Q38.4 56.6 38.4 55.9Z",
);
const READEST_LEFT_LINES: &str = concat!(
    "M13.4 17.5C18.4 15.7 24.4 16.3 28.6 19.2",
    "M13.4 22.3C18.4 20.5 24.4 21.1 28.6 24.0",
    "M13.4 27.1C18.4 25.3 24.4 25.9 28.6 28.8",
    "M13.4 31.9C18.4 30.1 24.4 30.7 28.6 33.6",
    "M13.4 36.7C17.4 35.4 21.6 35.6 24.8 37.2",
);
const READEST_TURN_LINES: &str = concat!(
    "M35.0 18.8C38.5 15.9 42.6 14.4 46.5 13.8",
    "M35.0 23.5C38.5 20.6 42.6 19.1 46.5 18.5",
    "M35.0 28.2C38.5 25.3 42.6 23.8 46.5 23.2",
    "M35.0 32.9C38.5 30.0 42.6 28.5 46.5 27.9",
    "M35.0 37.6C37.6 35.4 40.5 34.2 43.4 33.6",
);
const READEST_PEEK_LINES: &str =
    "M50.6 17.8L52.0 18.2M50.6 22.6L52.0 23.0M50.6 27.4L52.0 27.8M50.6 32.2L52.0 32.6";

fn readest_defs(o: &Tones, a: &Tones) -> String {
    let cover_grad = vgrad("rdcov", &o.deep, &o.ink);
    let block_grad = vgrad("rdblk", &a.page, &a.fold);
    let clips = clip_def("rdcovc", READEST_COVER)
        + &clip_def("rdblkc", READEST_BLOCK)
        + &clip_def("rdlpc", READEST_LEFT_PAGE)
        + &clip_def("rdrbc", READEST_RIGHT_BASE)
        + &clip_def("rdtpc", READEST_TURN_PAGE)
        + &clip_def("rdribc", READEST_RIBBON);
    let white = "#ffffff";
    format!(
        r#"{cover_grad}{block_grad}{clips}<defs><linearGradient id="rdlp" x1="0" y1="0" x2="1" y2="0.5"><stop offset="0%" stop-color="{white}"/><stop offset="66%" stop-color="{cream}"/><stop offset="100%" stop-color="{sheet}"/></linearGradient><linearGradient id="rdrb" x1="0" y1="0" x2="1" y2="0.4"><stop offset="0%" stop-color="{shade}"/><stop offset="48%" stop-color="{sheet}"/><stop offset="100%" stop-color="{cream}"/></linearGradient><linearGradient id="rdtp" x1="0" y1="0.2" x2="1" y2="0.05"><stop offset="0%" stop-color="{shade}"/><stop offset="22%" stop-color="{cream}"/><stop offset="100%" stop-color="{white}"/></linearGradient><radialGradient id="rdtsu" cx="44%" cy="56%" r="54%"><stop offset="0%" stop-color="{espresso}" stop-opacity="0.3"/><stop offset="56%" stop-color="{espresso}" stop-opacity="0.14"/><stop offset="100%" stop-color="{espresso}" stop-opacity="0"/></radialGradient><linearGradient id="rdtse" x1="0" y1="0" x2="1" y2="0"><stop offset="0%" stop-color="{espresso}" stop-opacity="0.16"/><stop offset="60%" stop-color="{espresso}" stop-opacity="0.04"/><stop offset="100%" stop-color="{espresso}" stop-opacity="0"/></linearGradient><linearGradient id="rdgl" x1="0" y1="0" x2="1" y2="0"><stop offset="0%" stop-color="{umber}" stop-opacity="0"/><stop offset="66%" stop-color="{umber}" stop-opacity="0"/><stop offset="90%" stop-color="{umber}" stop-opacity="0.14"/><stop offset="100%" stop-color="{espresso}" stop-opacity="0.3"/></linearGradient><linearGradient id="rdgr" x1="0" y1="0" x2="1" y2="0"><stop offset="0%" stop-color="{espresso}" stop-opacity="0.3"/><stop offset="12%" stop-color="{umber}" stop-opacity="0.14"/><stop offset="36%" stop-color="{umber}" stop-opacity="0"/><stop offset="100%" stop-color="{umber}" stop-opacity="0"/></linearGradient><linearGradient id="rdblks" x1="0" y1="0" x2="1" y2="0"><stop offset="0%" stop-color="{umber}" stop-opacity="0.16"/><stop offset="6%" stop-color="{umber}" stop-opacity="0"/><stop offset="94%" stop-color="{umber}" stop-opacity="0"/><stop offset="100%" stop-color="{umber}" stop-opacity="0.16"/></linearGradient><linearGradient id="rdrib" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="{coral}"/><stop offset="30%" stop-color="{rust}"/><stop offset="100%" stop-color="{mahogany}"/></linearGradient><linearGradient id="rdrsh" x1="0" y1="0" x2="1" y2="0"><stop offset="0%" stop-color="{white}" stop-opacity="0.2"/><stop offset="34%" stop-color="{white}" stop-opacity="0"/><stop offset="76%" stop-color="{bark}" stop-opacity="0"/><stop offset="100%" stop-color="{bark}" stop-opacity="0.22"/></linearGradient><linearGradient id="rdrtop" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="{bark}" stop-opacity="0.44"/><stop offset="100%" stop-color="{bark}" stop-opacity="0"/></linearGradient><radialGradient id="rdboss" cx="50%" cy="38%" r="55%"><stop offset="0%" stop-color="{coral}" stop-opacity="0.32"/><stop offset="100%" stop-color="{bark}" stop-opacity="0"/></radialGradient></defs>"#,
        cream = a.pale,
        sheet = a.page,
        shade = a.fold,
        umber = a.deep,
        espresso = a.ink,
        coral = o.light,
        rust = o.base,
        mahogany = o.deep,
        bark = o.ink,
    )
}

fn readest(p: &Palette) -> String {
    const RIBBON_CAST: &str = "M39.3 42.1H44.9V51.0H39.3Z";
    const RIBBON_TUCK: &str = "M38.4 41.4H44.0V46.2H38.4Z";
    const TURN_EDGE: &str = "M49.2 11.0H52.4V38.2Q50.6 38.2 49.2 37.6Z";
    let o = &p.orange;
    let a = &p.amber;
    let defs = readest_defs(o, a);
    let shadow = ground_shadow("rd", 32.0, 57.1, 21.5, 1.9, 0.22);
    let cover_rim = inner_top_rim("rdcov", READEST_COVER, &o.light, 0.36, 1.2, None);
    let cover_edge = subtle_contour_stroke("rdcov", READEST_COVER, &o.ink, 0.18, 0.40, 0.75, None);
    let block_edge = subtle_contour_stroke("rdblk", READEST_BLOCK, &a.deep, 0.16, 0.36, 0.65, None);
    let ribbon_edge =
        subtle_contour_stroke("rdrib", READEST_RIBBON, &o.ink, 0.16, 0.42, 0.68, None);
    let left_rim = inner_top_rim("rdlp", READEST_LEFT_PAGE, "#ffffff", 0.78, 1.4, None);
    let left_edge =
        subtle_contour_stroke("rdlp", READEST_LEFT_PAGE, &a.deep, 0.18, 0.34, 0.64, None);
    let base_rim = inner_top_rim("rdrb", READEST_RIGHT_BASE, "#ffffff", 0.45, 1.2, None);
    let base_edge =
        subtle_contour_stroke("rdrb", READEST_RIGHT_BASE, &a.deep, 0.18, 0.34, 0.64, None);
    let turn_rim = inner_top_rim("rdtp", READEST_TURN_PAGE, "#ffffff", 0.85, 1.4, None);
    let turn_edge =
        subtle_contour_stroke("rdtp", READEST_TURN_PAGE, &a.deep, 0.20, 0.36, 0.66, None);
    format!(
        r#"{defs}{shadow}<path d="{READEST_COVER}" fill="url(#rdcov)"/><g clip-path="url(#rdcovc)"><ellipse cx="32" cy="51.2" rx="5.6" ry="2.6" fill="url(#rdboss)"/><path d="M6.8 49.6H27.2M36.8 49.6H57.2" stroke="{coral}" stroke-opacity="0.18" stroke-width="0.7"/><path d="{RIBBON_CAST}" fill="{bark}" opacity="0.38"/></g>{cover_rim}{cover_edge}<path d="{READEST_BLOCK}" fill="url(#rdblk)"/><g clip-path="url(#rdblkc)"><path d="{READEST_BLOCK}" fill="url(#rdblks)"/><path d="{READEST_LEFT_PAGE}" fill="{espresso}" opacity="0.16" transform="translate(0 1.2)"/><path d="{READEST_RIGHT_BASE}" fill="{espresso}" opacity="0.16" transform="translate(0 1.2)"/><path d="{READEST_STACK_LINES}" fill="none" stroke="{umber}" stroke-opacity="0.38" stroke-width="0.92" stroke-linecap="round"/><path d="M32 18V50" stroke="{espresso}" stroke-opacity="0.28" stroke-width="1.2"/><path d="{RIBBON_CAST}" fill="{espresso}" opacity="0.24"/></g>{block_edge}<path d="{READEST_RIBBON}" fill="url(#rdrib)"/><g clip-path="url(#rdribc)"><path d="{READEST_RIBBON}" fill="url(#rdrsh)"/><path d="{RIBBON_TUCK}" fill="url(#rdrtop)"/></g>{ribbon_edge}<path d="{READEST_LEFT_PAGE}" fill="url(#rdlp)"/><g clip-path="url(#rdlpc)"><path d="{READEST_LEFT_PAGE}" fill="url(#rdgl)"/><path d="{READEST_LEFT_LINES}" fill="none" stroke="{ochre}" stroke-opacity="0.9" stroke-width="1.8" stroke-linecap="round"/></g>{left_rim}{left_edge}<path d="{READEST_RIGHT_BASE}" fill="url(#rdrb)"/><g clip-path="url(#rdrbc)"><path d="{READEST_PEEK_LINES}" fill="none" stroke="{ochre}" stroke-opacity="0.44" stroke-width="1.25" stroke-linecap="round"/><path d="{TURN_EDGE}" fill="url(#rdtse)"/><ellipse cx="43.2" cy="39.2" rx="11.2" ry="6.2" fill="url(#rdtsu)" transform="rotate(-14 43.2 39.2)"/></g>{base_rim}{base_edge}<path d="{READEST_TURN_PAGE}" fill="url(#rdtp)"/><g clip-path="url(#rdtpc)"><path d="{READEST_TURN_PAGE}" fill="url(#rdgr)"/><path d="{READEST_TURN_LINES}" fill="none" stroke="{ochre}" stroke-opacity="0.9" stroke-width="1.8" stroke-linecap="round"/></g>{turn_rim}{turn_edge}<path d="M32 17.2V45.6" stroke="{espresso}" stroke-opacity="0.28" stroke-width="0.9" stroke-linecap="round"/>"#,
        coral = o.light,
        bark = o.ink,
        ochre = a.base,
        umber = a.deep,
        espresso = a.ink,
    )
}

const ZOTERO_Z: &[(f64, f64)] = &[
    (19.4, 17.4),
    (44.6, 17.4),
    (44.6, 23.2),
    (27.4, 40.8),
    (44.6, 40.8),
    (44.6, 46.6),
    (19.4, 46.6),
    (19.4, 40.8),
    (36.6, 23.2),
    (19.4, 23.2),
];

fn zotero(p: &Palette) -> String {
    const DIAG: &str = "M36.6 23.2H44.6L27.4 40.8H19.4Z";
    let pk = &p.pink;
    let hex_pts = [
        on_circle(32.0, 32.0, 26.0, -90.0),
        on_circle(32.0, 32.0, 26.0, -30.0),
        on_circle(32.0, 32.0, 26.0, 30.0),
        on_circle(32.0, 32.0, 26.0, 90.0),
        on_circle(32.0, 32.0, 26.0, 150.0),
        on_circle(32.0, 32.0, 26.0, 210.0),
    ];
    let hex = rounded_poly(&hex_pts, 4.2);
    let shadow = ground_shadow("zo", 32.0, 58.5, 16.5, 1.9, 0.22);
    let badge_g = vgrad3("zoh", "#ffffff", gr::HI, gr::PAGE);
    let badge_rim = inner_top_rim("zoh", &hex, "#ffffff", 0.55, 1.6, None);
    let badge_cnt = subtle_contour_stroke("zoh", &hex, gr::DEEP, 0.14, 0.34, 0.85, None);
    let z_mark = rounded_poly(ZOTERO_Z, 1.0);
    let clip = clip_def("zoc", &z_mark);
    let z_body = satin_shape("zoz", &z_mark, &pk.light, &pk.deep, &pk.ink);
    let diag_g = vgrad("zod", &pk.base, &pk.ink);
    format!(
        r#"{badge_g}{clip}{diag_g}{shadow}<path d="{hex}" fill="url(#zoh)"/>{badge_rim}{badge_cnt}<path d="{z_mark}" fill="{gr_ink}" opacity="0.16" transform="translate(0 1.2)"/>{z_body}<g clip-path="url(#zoc)"><path d="{DIAG}" fill="url(#zod)" opacity="0.34"/><path d="M19.4 23.2H36.6M27.4 40.8H44.6" fill="none" stroke="{pk_ink}" stroke-opacity="0.22" stroke-width="0.9"/></g>"#,
        gr_ink = gr::INK,
        pk_ink = pk.ink,
    )
}

fn pdfarranger(p: &Palette) -> String {
    let pk = &p.pink;
    let shadow = ground_shadow("pa", 32.0, 58.2, 20.5, 1.9, 0.20);
    let back_page = rr(8.6, 8.2, 30.0, 42.0, 5.0);
    let front_page = rr(25.2, 12.2, 30.0, 42.0, 5.0);
    let back_shape = satin_shape("pab", &back_page, &pk.light, &pk.deep, &pk.ink);
    let front_shape = satin_shape("paf", &front_page, "#ffffff", &pk.page, &pk.deep);
    let header = fill(&rr(29.8, 17.4, 20.8, 4.4, 1.8), &pk.base);
    let bars = pill_bars(
        &[
            (29.8, 25.0, 20.8, 2.4),
            (29.8, 30.2, 17.2, 2.4),
            (29.8, 35.4, 14.0, 2.4),
        ],
        &pk.ink,
        "0.42",
    );
    let top_arrow = "M43.2 8.2A13.6 13.6 0 0 1 55.2 15.8M55.2 15.8L51.0 15.4M55.2 15.8L54.8 11.6";
    let bot_arrow = "M20.8 55.8A13.6 13.6 0 0 1 8.8 48.2M8.8 48.2L13.0 48.6M8.8 48.2L9.2 52.4";
    let arrows = line(top_arrow, &pk.base, 2.8, "round") + &line(bot_arrow, &pk.deep, 2.8, "round");
    format!(
        r#"{shadow}<g transform="rotate(-9 23.6 29.2)">{back_shape}</g><g transform="rotate(8 40.2 33.2)"><path d="{front_page}" fill="{ink}" opacity="0.18" transform="translate(-1.2 1.2)"/>{front_shape}{header}{bars}</g>{arrows}"#,
        ink = pk.ink,
    )
}

fn nextcloud(p: &Palette) -> String {
    let b = &p.blue;
    let shadow = ground_shadow("nc", 32.0, 58.4, 18.5, 2.0, 0.22);
    let disc = sculpted_disc("nc", 25.5, [&b.light, &b.base, &b.deep], &b.ink);
    let ring_g = vgrad("ncr", "#ffffff", &b.pale);
    format!(
        r#"{ring_g}{shadow}{disc}<g fill="none" stroke="{ink}" opacity="0.26" stroke-width="3.4" transform="translate(0 1.2)"><circle cx="16.5" cy="32" r="5.8"/><circle cx="32" cy="32" r="9.8"/><circle cx="47.5" cy="32" r="5.8"/></g><g fill="none" stroke="url(#ncr)" stroke-width="3.4"><circle cx="16.5" cy="32" r="5.8"/><circle cx="32" cy="32" r="9.8"/><circle cx="47.5" cy="32" r="5.8"/></g>"#,
        ink = b.ink,
    )
}

const DROPBOX_BASE: &[(f64, f64)] = &[
    (20.15, 25.2),
    (32.0, 32.6),
    (43.85, 25.2),
    (43.85, 46.8),
    (32.0, 54.2),
    (20.15, 46.8),
];
const DROPBOX_BASE_RIGHT: &str = "M32 32.6L43.85 25.2V46.8L32 54.2Z";
const DROPBOX_SHADOW_LEFT: &str = "M32 32V35.1L20.15 42.5V39.4Z";
const DROPBOX_SHADOW_RIGHT: &str = "M32 32L43.85 39.4V42.5L32 35.1Z";
const DROPBOX_WELL: &str = "M32 17.4L44.5 25.2L32 33L19.5 25.2Z";
const DROPBOX_WELL_RIGHT: &str = "M32 17.4L44.5 25.2L32 33Z";
const DROPBOX_FLAP_TL: &str =
    "M32 17.4L19.5 25.2L8.23 18.17Q7 17.4 8.23 16.63L18.27 10.37Q19.5 9.6 20.73 10.37Z";
const DROPBOX_FLAP_TR: &str =
    "M44.5 25.2L32 17.4L43.27 10.37Q44.5 9.6 45.73 10.37L55.77 16.63Q57 17.4 55.77 18.17Z";
const DROPBOX_FLAP_FL: &str =
    "M19.5 25.2L32 33L20.73 40.03Q19.5 40.8 18.27 40.03L8.23 33.77Q7 33 8.23 32.23Z";
const DROPBOX_FLAP_FR: &str =
    "M32 33L44.5 25.2L55.77 32.23Q57 33 55.77 33.77L45.73 40.03Q44.5 40.8 43.27 40.03Z";

fn dropbox(p: &Palette) -> String {
    let blue = &p.blue;
    let shadow = ground_shadow("db", 32.0, 57.0, 16.5, 1.9, 0.22);
    let base_body = rounded_poly(DROPBOX_BASE, 1.65);
    let base_clip = clip_def("dbbc", &base_body);
    let well_clip = clip_def("dbwc", DROPBOX_WELL);
    let base_grad = vgrad("dbbl", &blue.base, &blue.deep);
    let mid_grad = dgrad("dbfl", &blue.light, &blue.base);
    let front_grad = dgrad("dbfr", &blue.base, &blue.deep);
    let base_out = subtle_contour_stroke("dbb", &base_body, &blue.ink, 0.10, 0.28, 0.75, None);
    let flaps = [
        DROPBOX_FLAP_TL,
        DROPBOX_FLAP_TR,
        DROPBOX_FLAP_FL,
        DROPBOX_FLAP_FR,
    ]
    .concat();
    let flap_out = subtle_contour_stroke("dbf", &flaps, &blue.ink, 0.10, 0.28, 0.65, None);
    let mut rims = String::new();
    for (id, path, opacity, width) in [
        ("dbtl", DROPBOX_FLAP_TL, 0.50, 1.35),
        ("dbtr", DROPBOX_FLAP_TR, 0.34, 1.25),
        ("dbfl", DROPBOX_FLAP_FL, 0.44, 1.30),
        ("dbfr", DROPBOX_FLAP_FR, 0.30, 1.20),
    ] {
        rims.push_str(&inner_top_rim(id, path, "#ffffff", opacity, width, None));
    }
    let (light, base, deep, ink) = (&blue.light, &blue.base, &blue.deep, &blue.ink);
    format!(
        r##"{base_grad}{mid_grad}{front_grad}{base_clip}{well_clip}<defs><linearGradient id="dbwr" x1="0.15" y1="0" x2="0.85" y2="1"><stop offset="0%" stop-color="{deep}"/><stop offset="48%" stop-color="{base}"/><stop offset="100%" stop-color="{deep}"/></linearGradient><linearGradient id="dbwao" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="{ink}" stop-opacity="0.56"/><stop offset="58%" stop-color="{ink}" stop-opacity="0"/></linearGradient></defs>{shadow}<path d="{base_body}" fill="url(#dbbl)"/><g clip-path="url(#dbbc)"><path d="{DROPBOX_BASE_RIGHT}" fill="{deep}"/><path d="{DROPBOX_BASE_RIGHT}" fill="{ink}" opacity="0.22"/><path d="{DROPBOX_SHADOW_LEFT}" fill="{ink}" opacity="0.26"/><path d="{DROPBOX_SHADOW_RIGHT}" fill="{ink}" opacity="0.32"/></g>{base_out}<path d="{DROPBOX_WELL}" fill="{ink}"/><g clip-path="url(#dbwc)"><path d="{DROPBOX_WELL_RIGHT}" fill="url(#dbwr)"/><path d="{DROPBOX_WELL}" fill="url(#dbwao)"/><path d="M32 17.4V33" stroke="{ink}" stroke-opacity="0.34" stroke-width="0.75"/></g><path d="{DROPBOX_FLAP_TL}" fill="{light}"/><path d="{DROPBOX_FLAP_TL}" fill="#ffffff" opacity="0.24"/><path d="{DROPBOX_FLAP_TR}" fill="url(#dbfl)"/><path d="{DROPBOX_FLAP_FL}" fill="url(#dbfl)"/><path d="{DROPBOX_FLAP_FL}" fill="#ffffff" opacity="0.13"/><path d="{DROPBOX_FLAP_FR}" fill="url(#dbfr)"/>{rims}{flap_out}"##
    )
}

const MEGA_PEAKS: &[(f64, f64)] = &[
    (18.5, 43.0),
    (18.5, 21.0),
    (23.5, 21.0),
    (32.0, 29.5),
    (40.5, 21.0),
    (45.5, 21.0),
    (45.5, 43.0),
    (40.5, 43.0),
    (40.5, 27.5),
    (32.0, 36.0),
    (23.5, 27.5),
    (23.5, 43.0),
];

fn mega(p: &Palette) -> String {
    let pk = &p.pink;
    let shadow = ground_shadow("mg", 32.0, 58.2, 18.5, 2.0, 0.22);
    let disc = sculpted_disc("mg", 25.5, [&pk.light, &pk.base, &pk.deep], &pk.ink);
    let peaks = rounded_poly(MEGA_PEAKS, 0.7);
    let mark_g = vgrad("mgm", "#ffffff", &pk.pale);
    format!(
        r#"{mark_g}{shadow}{disc}<circle cx="32" cy="32" r="21.0" fill="{ink}" opacity="0.11"/><path d="{peaks}" fill="{ink}" opacity="0.24" transform="translate(0 1.2)"/><path d="{peaks}" fill="url(#mgm)"/>"#,
        ink = pk.ink,
    )
}

fn syncthing(p: &Palette) -> String {
    let t = &p.teal;
    let b = &p.blue;
    let shadow = ground_shadow("st", 32.0, 58.2, 18.5, 2.0, 0.22);
    let disc = sculpted_disc("st", 25.5, [&t.light, &b.base, &b.deep], &b.ink);
    let hub = (34.4, 34.4);
    let outer_nodes = [
        on_circle(32.0, 32.0, 16.8, -32.0),
        on_circle(32.0, 32.0, 16.8, 62.0),
        on_circle(32.0, 32.0, 16.8, 168.0),
    ];
    let mut spokes = String::new();
    let mut dots = String::new();
    for (nx, ny) in outer_nodes {
        let _ = write!(spokes, "M{} {}L{} {}", f2(hub.0), f2(hub.1), f2(nx), f2(ny));
        let _ = write!(
            dots,
            r#"<circle cx="{x}" cy="{sy}" r="3.8" fill="{ink}" opacity="0.24"/><circle cx="{x}" cy="{y}" r="3.8" fill="url(#stn)"/>"#,
            x = f2(nx),
            y = f2(ny),
            sy = f2(ny + 0.9),
            ink = b.ink,
        );
    }
    let node_g = radial_grad("stn", ["#ffffff", &t.pale, &t.light]);
    let spoke_el = line(&spokes, "#ffffff", 2.6, "round");
    format!(
        r#"{node_g}{shadow}{disc}<circle cx="32" cy="32" r="16.8" fill="none" stroke="{pale}" stroke-opacity="0.86" stroke-width="2.6"/><g opacity="0.22" transform="translate(0 0.9)">{spoke_sh}</g>{spoke_el}{dots}<circle cx="34.4" cy="35.3" r="4.3" fill="{ink}" opacity="0.26"/><circle cx="34.4" cy="34.4" r="4.3" fill="url(#stn)"/>"#,
        pale = t.pale,
        spoke_sh = line(&spokes, &b.ink, 2.6, "round"),
        ink = b.ink,
    )
}

fn chevron_ribbon(dy: f64) -> String {
    rounded_poly(
        &[
            (6.4, 15.6 + dy),
            (22.2, 24.4 + dy),
            (57.6, 6.8 + dy),
            (57.6, 14.0 + dy),
            (22.2, 31.6 + dy),
            (6.4, 22.8 + dy),
        ],
        1.8,
    )
}

fn todoist(p: &Palette) -> String {
    let pk = &p.pink;
    let shadow = ground_shadow("td", 32.0, 58.2, 18.0, 1.9, 0.22);
    let specs: [(&str, f64, &str, &str); 3] = [
        ("td1", 0.0, &pk.pale, &pk.base),
        ("td2", 12.8, &pk.light, &pk.base),
        ("td3", 25.6, &pk.base, &pk.deep),
    ];
    let mut ribbons = String::new();
    for (id, dy, top, bot) in specs {
        let path = chevron_ribbon(dy);
        ribbons.push_str(&satin_shape(id, &path, top, bot, &pk.ink));
    }
    shadow + &ribbons
}

fn planify(p: &Palette) -> String {
    let t = &p.teal;
    let b = &p.blue;
    let shadow = ground_shadow("pl", 32.0, 58.2, 18.5, 2.0, 0.22);
    let disc = sculpted_disc("pl", 25.5, [&t.light, &b.base, &b.deep], &b.ink);
    let arc = arc_band(32.0, 32.0, 18.4, 3.4, -82.0, 196.0);
    let arc_g = dgrad("pla", "#ffffff", &t.pale);
    let check = "M22.0 32.6L29.0 39.6L43.2 24.4";
    let check_drop = line(check, &b.ink, 5.2, "round");
    let check_mark = line(check, "#ffffff", 5.2, "round");
    format!(
        r#"{arc_g}{shadow}{disc}<circle cx="32" cy="32" r="18.4" fill="none" stroke="{pale}" stroke-opacity="0.28" stroke-width="2.4"/><path d="{arc}" fill="url(#pla)" opacity="0.92"/><g opacity="0.26" transform="translate(0 1.2)">{check_drop}</g>{check_mark}"#,
        pale = t.pale,
    )
}

fn texstudio(p: &Palette) -> String {
    let v = &p.violet;
    let b = &p.blue;
    let shadow = ground_shadow("tx", 32.0, 58.4, 20.5, 2.0, 0.20);
    let page = rr(6.4, 6.4, 51.2, 51.2, 10.0);
    let clip = clip_def("txc", &page);
    let sheet = satin_shape("txp", &page, "#ffffff", &v.page, &v.deep);
    let grid = line(
        "M18.0 6.4V57.6M32.0 6.4V57.6M46.0 6.4V57.6M6.4 18.0H57.6M6.4 32.0H57.6M6.4 46.0H57.6",
        &v.fold,
        0.9,
        "round",
    );
    let curve = "M43.4 15.8C38.0 13.8 34.4 17.6 33.4 24.8L30.6 39.2C29.6 46.4 26.0 50.2 20.6 48.2";
    let curve_g = dgrad("txk", &b.light, &v.deep);
    let bars = fill(&rr(13.6, 15.4, 11.4, 3.0, 1.5), &b.base)
        + &fill_with(
            &rr(13.6, 20.8, 7.6, 2.4, 1.2),
            &b.light,
            r#" opacity="0.80""#,
        )
        + &fill(&rr(38.6, 42.2, 11.6, 2.8, 1.4), &v.base)
        + &fill(&rr(41.2, 37.2, 6.4, 2.4, 1.2), &b.light)
        + &fill(&rr(41.2, 47.4, 6.4, 2.4, 1.2), &v.light);
    format!(
        r#"{clip}{curve_g}{shadow}{sheet}<g clip-path="url(#txc)"><g opacity="0.52">{grid}</g>{bars}<g opacity="0.18" transform="translate(0 1.2)">{curve_sh}</g><path d="{curve}" fill="none" stroke="url(#txk)" stroke-width="5.2" stroke-linecap="round"/><circle cx="43.8" cy="16.4" r="3.0" fill="{b_light}"/><circle cx="20.2" cy="47.6" r="3.0" fill="{v_deep}"/></g>"#,
        curve_sh = line(curve, &v.ink, 5.2, "round"),
        b_light = b.light,
        v_deep = v.deep,
    )
}

fn skrooge(p: &Palette) -> String {
    const BARS: &str = "M19.2 29.1H36.8M19.2 34.9H35.0";
    let a = &p.amber;
    let o = &p.orange;
    let shadow = ground_shadow("sk", 32.0, 58.2, 18.5, 2.0, 0.22);
    let coin = sculpted_disc("sk", 25.5, [&a.pale, &a.light, &a.base], &a.deep);
    let face_g = radial_grad("skf", [&a.pale, &a.fold, &a.light]);
    let upper = on_circle(34.4, 32.0, 11.5, -42.0);
    let lower = on_circle(34.4, 32.0, 11.5, 42.0);
    let c_arc = format!(
        "M{} {}A11.5 11.5 0 1 0 {} {}",
        f2(upper.0),
        f2(upper.1),
        f2(lower.0),
        f2(lower.1),
    );
    let bronze_g = format!(
        r#"<defs><linearGradient id="ske" gradientUnits="userSpaceOnUse" x1="32" y1="18" x2="32" y2="46"><stop offset="0%" stop-color="{top}"/><stop offset="100%" stop-color="{bot}"/></linearGradient></defs>"#,
        top = o.base,
        bot = a.ink,
    );
    let (pale, deep, ink) = (&a.pale, &a.deep, &a.ink);
    format!(
        r#"{face_g}{bronze_g}{shadow}{coin}<circle cx="32" cy="32" r="20.6" fill="url(#skf)"/><circle cx="32" cy="32" r="20.6" fill="none" stroke="{deep}" stroke-opacity="0.34" stroke-width="1.1"/><circle cx="32" cy="32" r="19.8" fill="none" stroke="{pale}" stroke-opacity="0.56" stroke-width="0.9"/><g fill="none" stroke="{ink}" stroke-opacity="0.24" stroke-linecap="round" transform="translate(0 1.0)"><path d="{c_arc}" stroke-width="4"/><path d="{BARS}" stroke-width="3"/></g><g fill="none" stroke="{pale}" stroke-opacity="0.72" stroke-linecap="round" transform="translate(0 -0.8)"><path d="{c_arc}" stroke-width="4"/><path d="{BARS}" stroke-width="3"/></g><g fill="none" stroke="url(#ske)" stroke-linecap="round"><path d="{c_arc}" stroke-width="4"/><path d="{BARS}" stroke-width="3"/></g>"#
    )
}

const HOMEBANK_HOUSE: &[(f64, f64)] = &[
    (32.0, 19.0),
    (38.2, 24.7),
    (38.2, 21.2),
    (41.8, 21.2),
    (41.8, 28.1),
    (45.4, 31.4),
    (41.8, 31.4),
    (41.8, 43.8),
    (22.2, 43.8),
    (22.2, 31.4),
    (18.6, 31.4),
];

fn homebank(p: &Palette) -> String {
    let a = &p.amber;
    let o = &p.orange;
    let shadow = ground_shadow("hb", 32.0, 58.2, 18.5, 2.0, 0.22);
    let ring = sculpted_disc("hbo", 25.5, [&a.light, &o.light, &o.base], &o.deep);
    let disc = circ(32.0, 32.0, 19.2);
    let disc_clip = clip_def("hbdc", &disc);
    let disc_grad = vgrad("hbd", "#ffffff", gr::HI);
    let house = rounded_poly(HOMEBANK_HOUSE, 0.8);
    let plinth = rr(20.6, 42.6, 22.8, 2.0, 1.0);
    let doorway = rr(29.2, 35.6, 5.6, 8.2, 1.4);
    let house_grad = vgrad("hbh", gr::MID_DARK, gr::INK);
    let (ring_accent, dark_ink, door_tint) = (&o.base, gr::INK, gr::LIGHT);
    format!(
        r#"{disc_clip}{disc_grad}{house_grad}{shadow}{ring}<g clip-path="url(#hbdc)"><path d="{disc}" fill="url(#hbd)"/><circle cx="32" cy="33.0" r="19.2" fill="none" stroke="{dark_ink}" stroke-opacity="0.14" stroke-width="1.6"/></g><circle cx="32" cy="32" r="19.2" fill="none" stroke="{ring_accent}" stroke-opacity="0.30" stroke-width="0.9"/><path d="{house}{plinth}" fill="{dark_ink}" opacity="0.18" transform="translate(0 1.2)"/><path d="{house}{plinth}" fill="url(#hbh)"/><path d="{doorway}" fill="{door_tint}" opacity="0.24"/>"#
    )
}

fn draw_io(p: &Palette) -> String {
    let o = &p.orange;
    let a = &p.amber;
    let shadow = ground_shadow("dr", 32.0, 58.2, 22.0, 1.9, 0.20);
    let pipes = "M32.0 23.0V32.0M17.2 40.5V32.0H46.8V40.5";
    let pipe_drop = line(pipes, gr::INK, 4.4, "round");
    let pipe_body = line(pipes, gr::BASE, 4.4, "round");
    let pipe_glint = line(pipes, gr::HI, 1.4, "round");
    let parent = rr(18.0, 6.4, 28.0, 18.8, 5.4);
    let left_child = rr(6.4, 38.8, 21.6, 18.8, 5.2);
    let right_child = rr(36.0, 38.8, 21.6, 18.8, 5.2);
    let parent_shape = satin_shape("drp", &parent, &o.light, &o.deep, &o.ink);
    let left_shape = satin_shape("drl", &left_child, &a.light, &o.base, &o.ink);
    let right_shape = satin_shape("drr", &right_child, &a.light, &a.deep, &a.ink);
    let hub_g = silver_metal("drh");
    let badge = fill(&rr(25.2, 14.0, 13.6, 3.4, 1.7), &o.pale);
    format!(
        r#"{hub_g}{shadow}<g opacity="0.22" transform="translate(0 1.0)">{pipe_drop}</g>{pipe_body}<g opacity="0.55" transform="translate(0 -0.7)">{pipe_glint}</g><circle cx="32" cy="32" r="3.4" fill="url(#drh)" stroke="{ink}" stroke-opacity="0.26" stroke-width="0.7"/>{parent_shape}{badge}{left_shape}{right_shape}"#,
        ink = gr::INK,
    )
}
