//! Free sculpted developer editor, IDE, terminal, container, database, and
//! debugging application icons.

use std::fmt::Write as _;

use crate::{
    apps::{AliasGroup, AppIcon, dgrad, satin_shape, silver_metal, vgrad, vgrad3},
    draw::{
        circ, f2, fill, fill_with, ground_shadow, inner_top_rim, line, num, rect, rr,
        subtle_contour_stroke,
    },
    marks::{arc_band, capsule, on_circle, rounded_poly},
    tones::{Tones, graphite as gr},
};

pub const LINKS: &[AliasGroup] = &[
    (
        "vscode",
        &["com.visualstudio.code", "code", "visual-studio-code"],
    ),
    (
        "vscodium",
        &[
            "com.vscodium.codium",
            "vscodium-insiders",
            "com.vscodium.codium-insiders",
        ],
    ),
    ("zed", &["dev.zed.Zed"]),
    ("cursor", &["cursor-editor"]),
    (
        "intellij",
        &[
            "com.jetbrains.IntelliJ-IDEA-Community",
            "com.jetbrains.IntelliJ-IDEA-Ultimate",
            "idea",
            "idea-community",
            "idea-ultimate",
            "intellij-idea",
            "intellij-idea-ce",
            "intellij-idea-community",
            "intellij-idea-ultimate",
            "intellij-idea-ultimate-edition",
            "intellij_idea",
        ],
    ),
    (
        "pycharm",
        &[
            "com.jetbrains.PyCharm-Community",
            "com.jetbrains.PyCharm-Professional",
            "pycharm-community",
            "pycharm-professional",
            "pycharm-education",
        ],
    ),
    ("clion", &["com.jetbrains.CLion"]),
    (
        "rustrover",
        &["com.jetbrains.RustRover", "jetbrains-rustrover"],
    ),
    ("goland", &["com.jetbrains.GoLand"]),
    ("webstorm", &["com.jetbrains.WebStorm"]),
    ("rider", &["com.jetbrains.Rider"]),
    (
        "androidstudio",
        &[
            "com.google.AndroidStudio",
            "android-studio",
            "studio",
            "androidstudio-preview",
            "android-studio-beta",
            "android-studio-canary",
        ],
    ),
    (
        "nvim",
        &[
            "io.neovim.nvim",
            "nvim-gtk",
            "nvim-qt",
            "org.daa.NeovimGtk",
            "pynvim",
        ],
    ),
    ("vim", &["org.vim.Vim", "gvim", "vim-qt"]),
    (
        "emacs",
        &[
            "org.gnu.emacs",
            "appimagekit-emacs",
            "emacs-nox",
            "emacs-snapshot",
            "gnome-emacs",
            "xemacs",
        ],
    ),
    (
        "sublime-text",
        &[
            "com.sublimetext.three",
            "sublime_text",
            "sublime-text-2",
            "sublime-text-3",
        ],
    ),
    ("helix", &["com.helix_editor.Helix"]),
    ("geany", &["org.geany.Geany"]),
    ("builder", &["org.gnome.Builder"]),
    (
        "qtcreator",
        &[
            "io.qt.QtCreator",
            "QtProject-qtcreator",
            "QtProject-qtcreator-qt5",
            "qt-creator",
            "qtcreator_logo_32",
        ],
    ),
    ("Alacritty", &["com.alacritty.Alacritty"]),
    ("kitty", &["appimagekit-kitty"]),
    (
        "org.wezfurlong.wezterm",
        &["appimagekit-org.wezfurlong.wezterm"],
    ),
    (
        "github-desktop",
        &["io.github.shiftey.Desktop", "appimagekit-github-desktop"],
    ),
    ("gitkraken", &["com.axosoft.GitKraken", "GitKraken"]),
    ("git", &["git-dag", "git-gui"]),
    ("postman", &["com.getpostman.Postman"]),
    ("dbeaver", &["io.dbeaver.DBeaverCommunity", "dbeaver-ee"]),
    (
        "godot",
        &[
            "org.godotengine.Godot",
            "org.godotengine.Godot3",
            "godot-mono",
            "steam_icon_404790",
        ],
    ),
    (
        "unityhub",
        &[
            "com.unity.UnityHub",
            "appimagekit-unityhub",
            "unity-editor-icon",
        ],
    ),
    (
        "arduino",
        &["cc.arduino.arduinoide", "arduino-ide", "arduino-icon-small"],
    ),
    ("wireshark", &["org.wireshark.Wireshark", "kali-wireshark"]),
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

pub fn icons() -> Vec<AppIcon> {
    let palette = Palette::load();
    vec![
        ("vscode", vscode(&palette)),
        ("vscodium", vscodium(&palette)),
        ("zed", zed(&palette)),
        ("cursor", cursor(&palette)),
        ("jetbrains-toolbox", jetbrains_toolbox(&palette)),
        ("intellij", intellij(&palette)),
        ("pycharm", pycharm(&palette)),
        ("clion", clion(&palette)),
        ("rustrover", rustrover(&palette)),
        ("goland", goland(&palette)),
        ("webstorm", webstorm(&palette)),
        ("rider", rider(&palette)),
        ("androidstudio", androidstudio(&palette)),
        ("nvim", nvim(&palette)),
        ("vim", vim(&palette)),
        ("emacs", emacs(&palette)),
        ("sublime-text", sublime_text(&palette)),
        ("helix", helix(&palette)),
        ("geany", geany(&palette)),
        ("builder", builder(&palette)),
        ("qtcreator", qtcreator(&palette)),
        ("Alacritty", alacritty(&palette)),
        ("kitty", kitty(&palette)),
        ("foot", foot(&palette)),
        ("com.mitchellh.ghostty", ghostty(&palette)),
        ("org.wezfurlong.wezterm", wezterm(&palette)),
        ("github-desktop", github_desktop(&palette)),
        ("gitkraken", gitkraken(&palette)),
        ("git", git(&palette)),
        ("docker-desktop", docker_desktop(&palette)),
        ("postman", postman(&palette)),
        ("dbeaver", dbeaver(&palette)),
        ("godot", godot(&palette)),
        ("unityhub", unityhub()),
        ("arduino", arduino(&palette)),
        ("wireshark", wireshark(&palette)),
    ]
}

fn clip(id: &str, path_d: &str, body: &str) -> String {
    format!(
        r#"<defs><clipPath id="cp{id}"><path d="{path_d}"/></clipPath></defs><g clip-path="url(#cp{id})">{body}</g>"#
    )
}

fn dot(cx: f64, cy: f64, r: f64, color: &str) -> String {
    format!(
        r#"<circle cx="{}" cy="{}" r="{}" fill="{color}"/>"#,
        f2(cx),
        f2(cy),
        f2(r),
    )
}

fn ring(cx: f64, cy: f64, r: f64, color: &str, opacity: f64, width: f64) -> String {
    format!(
        r#"<circle cx="{}" cy="{}" r="{}" fill="none" stroke="{color}" stroke-opacity="{}" stroke-width="{}"/>"#,
        f2(cx),
        f2(cy),
        f2(r),
        num(opacity),
        num(width),
    )
}

fn medallion(id: &str, top: &str, bottom: &str, contour: &str) -> String {
    let disc = circ(32.0, 32.0, 25.5);
    ground_shadow(id, 32.0, 58.2, 17.0, 1.9, 0.20) + &satin_shape(id, &disc, top, bottom, contour)
}

fn hex_vertices(radius: f64) -> [(f64, f64); 6] {
    [
        on_circle(32.0, 32.0, radius, -90.0),
        on_circle(32.0, 32.0, radius, -30.0),
        on_circle(32.0, 32.0, radius, 30.0),
        on_circle(32.0, 32.0, radius, 90.0),
        on_circle(32.0, 32.0, radius, 150.0),
        on_circle(32.0, 32.0, radius, 210.0),
    ]
}

fn poly_path(points: &[(f64, f64)]) -> String {
    let mut path = String::new();
    for (idx, (x, y)) in points.iter().enumerate() {
        let cmd = if idx == 0 { "M" } else { "L" };
        let _ = write!(path, "{cmd}{} {}", f2(*x), f2(*y));
    }
    path.push('Z');
    path
}

fn vscode(palette: &Palette) -> String {
    let back_arm = rounded_poly(
        &[
            (6.8, 39.4),
            (44.2, 6.7),
            (51.0, 9.8),
            (51.0, 14.0),
            (13.2, 46.8),
        ],
        2.4,
    );
    let front_arm = rounded_poly(
        &[
            (6.8, 24.6),
            (13.2, 17.2),
            (51.0, 50.0),
            (51.0, 54.2),
            (44.2, 57.3),
        ],
        2.4,
    );
    let spine = rounded_poly(
        &[(43.8, 6.5), (57.5, 12.2), (57.5, 51.8), (43.8, 57.5)],
        2.4,
    );
    let shadow = ground_shadow("vs", 32.0, 58.3, 19.5, 1.9, 0.20);
    let back = satin_shape(
        "vb",
        &back_arm,
        &palette.blue.deep,
        &palette.blue.ink,
        &palette.blue.ink,
    );
    let cross_shadow = clip(
        "vx",
        &back_arm,
        &fill_with(
            &front_arm,
            &palette.blue.ink,
            r#" opacity="0.34" transform="translate(0 1.4)""#,
        ),
    );
    let front = satin_shape(
        "vf",
        &front_arm,
        &palette.blue.base,
        &palette.blue.deep,
        &palette.blue.ink,
    );
    let spine_front_shadow = clip(
        "vs1",
        &front_arm,
        &fill_with(
            &spine,
            &palette.blue.ink,
            r#" opacity="0.28" transform="translate(-1.4 0)""#,
        ),
    );
    let spine_back_shadow = clip(
        "vs2",
        &back_arm,
        &fill_with(
            &spine,
            &palette.blue.ink,
            r#" opacity="0.24" transform="translate(-1.4 0)""#,
        ),
    );
    let pillar = satin_shape(
        "vp",
        &spine,
        &palette.blue.light,
        &palette.blue.base,
        &palette.blue.ink,
    );
    shadow + &back + &cross_shadow + &front + &spine_front_shadow + &spine_back_shadow + &pillar
}

fn vscodium(palette: &Palette) -> String {
    let disc = circ(32.0, 32.0, 25.5);
    let coral = "M26.2 48.2C24.8 47.4 24.6 45.2 25.0 42.8C20.2 40.4 16.0 35.4 15.8 29.0C15.7 26.2 17.4 24.6 19.4 25.0C21.4 25.4 21.8 27.6 21.6 29.8C21.4 33.2 23.8 35.6 27.0 36.2C25.8 31.0 24.2 25.4 23.4 19.4C23.1 16.8 24.8 15.0 27.0 15.4C29.0 15.8 29.4 18.0 29.4 20.6C29.4 23.4 30.2 25.2 31.2 25.8C32.4 22.4 34.4 18.0 36.8 15.2C38.4 13.4 41.2 14.2 41.6 16.4C42.0 18.4 40.4 20.4 38.6 22.4C36.6 24.6 35.2 27.8 34.8 31.6C38.2 31.0 41.6 28.6 43.6 25.4C44.8 23.4 47.4 23.6 48.0 25.8C48.6 28.2 46.2 32.8 42.0 35.4C38.4 37.6 34.6 39.6 32.6 42.4C31.8 44.2 31.6 46.6 30.6 48.2C29.6 49.6 27.4 49.2 26.2 48.2Z";
    let shadow = ground_shadow("vc", 32.0, 58.2, 17.0, 1.9, 0.20);
    let plate = silver_metal("vcd")
        + &format!(r#"<path d="{disc}" fill="url(#vcd)"/>"#)
        + &inner_top_rim("vcd", &disc, "#ffffff", 0.56, 1.5, None)
        + &subtle_contour_stroke("vcd", &disc, gr::DEEP, 0.14, 0.34, 0.75, None)
        + &ring(32.0, 32.0, 22.6, &palette.blue.base, 0.14, 0.9);
    let drop = fill_with(
        coral,
        &palette.blue.ink,
        r#" opacity="0.22" transform="translate(0 1.2)""#,
    );
    let tree = vgrad3(
        "vct",
        &palette.blue.light,
        &palette.teal.base,
        &palette.blue.deep,
    ) + &format!(r#"<path d="{coral}" fill="url(#vct)"/>"#)
        + &inner_top_rim("vct", coral, "#ffffff", 0.36, 1.1, None)
        + &subtle_contour_stroke("vct", coral, &palette.blue.ink, 0.12, 0.30, 0.7, None);
    shadow + &plate + &drop + &tree
}

fn zed(palette: &Palette) -> String {
    let card = rr(6.0, 6.0, 52.0, 52.0, 11.0);
    let outer_z = "M13.8 36.8V13.8H50.2L13.8 50.2H50.2V27.2";
    let mid_upper = "M18.2 33.0V18.2H39.6L18.2 39.6";
    let mid_lower = "M45.8 31.0V45.8H24.4L45.8 24.4";
    let inner_upper = "M22.6 29.0V22.6H29.0";
    let inner_lower = "M41.4 35.0V41.4H35.0";
    let shadow = ground_shadow("zd", 32.0, 58.3, 20.5, 1.9, 0.22);
    let chassis = satin_shape("zf", &card, &palette.slate.deep, gr::INK, gr::INK);
    let drop = format!(
        r#"<g opacity="0.32" transform="translate(0 1.1)">{o}{mu}{ml}{iu}{il}</g>"#,
        o = line(outer_z, gr::INK, 2.4, "round"),
        mu = line(mid_upper, gr::INK, 2.4, "round"),
        ml = line(mid_lower, gr::INK, 2.4, "round"),
        iu = line(inner_upper, gr::INK, 2.4, "round"),
        il = line(inner_lower, gr::INK, 2.4, "round"),
    );
    let strokes = line(outer_z, "#ffffff", 2.4, "round")
        + &line(mid_upper, &palette.blue.pale, 2.4, "round")
        + &line(mid_lower, &palette.blue.pale, 2.4, "round")
        + &line(inner_upper, &palette.blue.light, 2.4, "round")
        + &line(inner_lower, &palette.blue.light, 2.4, "round");
    shadow + &chassis + &drop + &strokes
}

fn cursor(palette: &Palette) -> String {
    let [v0, v1, v2, v3, v4, v5] = hex_vertices(25.5);
    let center = (32.0, 32.0);
    let outline = rounded_poly(&[v0, v1, v2, v3, v4, v5], 2.8);
    let top_face = poly_path(&[v0, v1, center, v5]);
    let left_face = poly_path(&[v5, center, v3, v4]);
    let right_face = poly_path(&[v1, v2, v3, center]);
    let pointer_light = poly_path(&[(16.2, 21.8), (49.6, 21.8), (32.0, 32.2)]);
    let pointer_mid = poly_path(&[(49.6, 21.8), (32.0, 51.8), (32.0, 32.2)]);
    let faces = silver_metal("ct")
        + &vgrad("cl", gr::DEEP, gr::MID_DARK)
        + &vgrad("cr", gr::MID_DARK, gr::INK)
        + &format!(r#"<path d="{top_face}" fill="url(#ct)"/>"#)
        + &format!(r#"<path d="{left_face}" fill="url(#cl)"/>"#)
        + &format!(r#"<path d="{right_face}" fill="url(#cr)"/>"#);
    let shadow = ground_shadow("cu", 32.0, 58.3, 18.0, 1.9, 0.22);
    let cube = clip("cu", &outline, &faces)
        + &inner_top_rim("cu", &outline, "#ffffff", 0.40, 1.4, None)
        + &subtle_contour_stroke("cu", &outline, gr::INK, 0.14, 0.34, 0.75, None);
    let arrow = fill(&pointer_light, gr::HI)
        + &dgrad("cp", &palette.blue.pale, gr::LIGHT)
        + &format!(r#"<path d="{pointer_mid}" fill="url(#cp)"/>"#)
        + &line(
            "M16.2 21.8L32 32.2L32 51.8",
            &palette.blue.light,
            1.0,
            "round",
        );
    shadow + &cube + &arrow
}

fn jetbrains_toolbox(palette: &Palette) -> String {
    let [v0, v1, v2, v3, v4, v5] = hex_vertices(25.5);
    let center = (32.0, 32.0);
    let outline = rounded_poly(&[v0, v1, v2, v3, v4, v5], 2.8);
    let top_face = poly_path(&[v0, v1, center, v5]);
    let left_face = poly_path(&[v5, center, v3, v4]);
    let right_face = poly_path(&[v1, v2, v3, center]);
    let plate = poly_path(&[(34.2, 33.4), (51.6, 23.4), (51.6, 43.2), (34.2, 53.2)]);
    let bar = poly_path(&[(37.4, 44.6), (48.4, 38.2), (48.4, 41.4), (37.4, 47.8)]);
    let faces = dgrad("jt", &palette.amber.light, &palette.orange.base)
        + &vgrad("jl", &palette.pink.light, &palette.pink.deep)
        + &vgrad("jr", &palette.violet.base, &palette.violet.ink)
        + &format!(r#"<path d="{top_face}" fill="url(#jt)"/>"#)
        + &format!(r#"<path d="{left_face}" fill="url(#jl)"/>"#)
        + &format!(r#"<path d="{right_face}" fill="url(#jr)"/>"#);
    let shadow = ground_shadow("tb", 32.0, 58.3, 18.0, 1.9, 0.22);
    let cube = clip("tb", &outline, &faces)
        + &inner_top_rim("tb", &outline, "#ffffff", 0.36, 1.4, None)
        + &subtle_contour_stroke("tb", &outline, gr::INK, 0.12, 0.32, 0.75, None);
    let badge = vgrad("jp", gr::MID_DARK, gr::INK)
        + &format!(r#"<path d="{plate}" fill="url(#jp)"/>"#)
        + &fill(&bar, "#ffffff");
    shadow + &cube + &badge
}

type CubicSeg = ((f64, f64), (f64, f64), (f64, f64));

fn cubic_chain(start: (f64, f64), segs: &[CubicSeg], x: f64, y: f64, scale: f64) -> String {
    let mut path = format!("M{} {}", f2(x + start.0 * scale), f2(y + start.1 * scale));
    for &(c1, c2, end) in segs {
        let _ = write!(
            path,
            "C{} {} {} {} {} {}",
            f2(x + c1.0 * scale),
            f2(y + c1.1 * scale),
            f2(x + c2.0 * scale),
            f2(y + c2.1 * scale),
            f2(x + end.0 * scale),
            f2(y + end.1 * scale),
        );
    }
    path
}

fn straight_glyph_path(ch: char, x: f64, y: f64, scale: f64) -> Option<String> {
    let px = |u: f64| f2(x + u * scale);
    let py = |v: f64| f2(y + v * scale);
    let r = |val: f64| f2(val * scale);
    match ch {
        'I' => Some(format!(
            "M{} {}H{}M{} {}V{}M{} {}H{}",
            px(1.8),
            py(0.0),
            px(7.2),
            px(4.5),
            py(0.0),
            py(13.0),
            px(1.8),
            py(13.0),
            px(7.2),
        )),
        'L' => Some(format!("M{} {}V{}H{}", px(1.0), py(0.0), py(13.0), px(8.2))),
        'W' => Some(format!(
            "M{} {}L{} {}L{} {}L{} {}L{} {}",
            px(0.0),
            py(0.0),
            px(2.2),
            py(13.0),
            px(4.5),
            py(4.5),
            px(6.8),
            py(13.0),
            px(9.0),
            py(0.0),
        )),
        'P' => Some(format!(
            "M{} {}V{}H{}A{} {} 0 0 1 {} {}H{}",
            px(0.8),
            py(13.0),
            py(0.0),
            px(5.0),
            r(3.5),
            r(3.5),
            px(5.0),
            py(7.0),
            px(0.8),
        )),
        'R' => Some(format!(
            "M{} {}V{}H{}A{} {} 0 0 1 {} {}H{}M{} {}L{} {}",
            px(0.8),
            py(13.0),
            py(0.0),
            px(5.0),
            r(3.5),
            r(3.5),
            px(5.0),
            py(7.0),
            px(0.8),
            px(5.0),
            py(7.0),
            px(8.4),
            py(13.0),
        )),
        'D' => Some(format!(
            "M{} {}H{}A{} {} 0 0 1 {} {}H{}Z",
            px(0.8),
            py(0.0),
            px(3.2),
            r(5.4),
            r(6.5),
            px(3.2),
            py(13.0),
            px(0.8),
        )),
        _ => None,
    }
}

fn curved_glyph_path(ch: char, x: f64, y: f64, scale: f64) -> String {
    let px = |u: f64| f2(x + u * scale);
    let py = |v: f64| f2(y + v * scale);
    let r = |val: f64| f2(val * scale);
    let oval = || {
        format!(
            "M{} {}A{} {} 0 0 1 {} {}V{}A{} {} 0 0 1 {} {}Z",
            px(0.5),
            py(4.0),
            r(4.0),
            r(4.0),
            px(8.5),
            py(4.0),
            py(9.0),
            r(4.0),
            r(4.0),
            px(0.5),
            py(9.0),
        )
    };
    match ch {
        'J' => {
            format!(
                "M{} {}H{}M{} {}V{}",
                px(2.8),
                py(0.0),
                px(8.4),
                px(6.8),
                py(0.0),
                py(9.2)
            ) + &cubic_chain(
                (6.8, 9.2),
                &[
                    ((6.8, 11.6), (5.6, 13.0), (3.6, 13.0)),
                    ((1.9, 13.0), (0.8, 12.0), (0.6, 10.5)),
                ],
                x,
                y,
                scale,
            )
        }
        'C' => format!(
            "M{} {}A{} {} 0 0 0 {} {}V{}A{} {} 0 0 0 {} {}",
            px(8.26),
            py(2.0),
            r(4.0),
            r(4.0),
            px(0.8),
            py(4.0),
            py(9.0),
            r(4.0),
            r(4.0),
            px(8.26),
            py(11.0),
        ),
        'G' => format!(
            "M{} {}A{} {} 0 0 0 {} {}V{}A{} {} 0 0 0 {} {}V{}H{}",
            px(7.86),
            py(1.43),
            r(4.0),
            r(4.0),
            px(0.8),
            py(4.0),
            py(9.0),
            r(4.0),
            r(4.0),
            px(8.8),
            py(9.0),
            py(6.8),
            px(5.0),
        ),
        'O' => oval(),
        'Q' => format!(
            "{}M{} {}L{} {}",
            oval(),
            px(5.5),
            py(9.4),
            px(8.9),
            py(13.0)
        ),
        'S' => cubic_chain(
            (8.1, 2.2),
            &[
                ((7.3, 0.5), (5.8, 0.0), (4.3, 0.0)),
                ((2.1, 0.0), (0.9, 1.4), (0.9, 3.2)),
                ((0.9, 5.0), (2.3, 5.8), (4.5, 6.5)),
                ((6.7, 7.2), (8.1, 8.0), (8.1, 9.8)),
                ((8.1, 11.6), (6.9, 13.0), (4.7, 13.0)),
                ((3.2, 13.0), (1.7, 12.5), (0.9, 10.8)),
            ],
            x,
            y,
            scale,
        ),
        _ => String::new(),
    }
}

fn scaled_glyph(ch: char, x: f64, y: f64, scale: f64, width: f64, color: &str) -> String {
    let path =
        straight_glyph_path(ch, x, y, scale).unwrap_or_else(|| curved_glyph_path(ch, x, y, scale));
    line(&path, color, width, "round")
}

fn jb_glyph(ch: char, x: f64, y: f64) -> String {
    scaled_glyph(ch, x, y, 1.0, 2.9, "#ffffff")
}

struct JetBrainsSpec<'a> {
    top_left: &'a str,
    top_right: &'a str,
    bottom_left: &'a str,
    bottom_right: &'a str,
    contour: &'a str,
    letters: (char, char),
}

fn jetbrains_ide(spec: &JetBrainsSpec<'_>) -> String {
    let card = rr(6.0, 6.0, 52.0, 52.0, 11.0);
    let plate = rr(13.5, 13.5, 37.0, 37.0, 5.5);
    let quads = [
        (
            "jtl",
            poly_path(&[(6.0, 6.0), (35.0, 6.0), (32.0, 32.0), (6.0, 35.0)]),
        ),
        (
            "jtr",
            poly_path(&[(30.0, 6.0), (58.0, 6.0), (58.0, 35.0), (32.0, 32.0)]),
        ),
        (
            "jbl",
            poly_path(&[(6.0, 30.0), (32.0, 32.0), (35.0, 58.0), (6.0, 58.0)]),
        ),
        (
            "jbr",
            poly_path(&[(32.0, 32.0), (58.0, 30.0), (58.0, 58.0), (30.0, 58.0)]),
        ),
    ];
    let mut quadrants = dgrad("jtl", spec.top_left, spec.top_right)
        + &vgrad("jtr", spec.top_right, spec.bottom_right)
        + &vgrad("jbl", spec.bottom_left, spec.bottom_right)
        + &dgrad("jbr", spec.bottom_left, spec.bottom_right);
    for (grad_id, path) in quads {
        let _ = write!(quadrants, r#"<path d="{path}" fill="url(#{grad_id})"/>"#);
    }
    let shadow = ground_shadow("ji", 32.0, 58.3, 20.5, 1.9, 0.22);
    let base = clip("ji", &card, &quadrants)
        + &inner_top_rim("ji", &card, "#ffffff", 0.36, 1.5, None)
        + &subtle_contour_stroke("ji", &card, spec.contour, 0.12, 0.32, 0.75, None);
    let inset = fill_with(
        &plate,
        gr::INK,
        r#" opacity="0.28" transform="translate(0 1.2)""#,
    ) + &vgrad("jp", gr::MID_DARK, gr::INK)
        + &format!(r#"<path d="{plate}" fill="url(#jp)"/>"#)
        + &inner_top_rim("jp", &plate, gr::LIGHT, 0.24, 1.1, None)
        + &subtle_contour_stroke("jp", &plate, gr::INK, 0.16, 0.36, 0.7, None)
        + &fill(&rr(19.0, 40.1, 12.0, 2.8, 1.4), "#ffffff");
    let mark = jb_glyph(spec.letters.0, 20.5, 19.0) + &jb_glyph(spec.letters.1, 34.5, 19.0);
    shadow + &base + &inset + &mark
}

fn intellij(palette: &Palette) -> String {
    jetbrains_ide(&JetBrainsSpec {
        top_left: &palette.orange.light,
        top_right: &palette.pink.base,
        bottom_left: &palette.violet.base,
        bottom_right: &palette.blue.base,
        contour: &palette.blue.ink,
        letters: ('I', 'J'),
    })
}

fn pycharm(palette: &Palette) -> String {
    jetbrains_ide(&JetBrainsSpec {
        top_left: &palette.green.light,
        top_right: &palette.amber.light,
        bottom_left: &palette.teal.base,
        bottom_right: &palette.green.deep,
        contour: &palette.green.ink,
        letters: ('P', 'C'),
    })
}

fn clion(palette: &Palette) -> String {
    jetbrains_ide(&JetBrainsSpec {
        top_left: &palette.teal.light,
        top_right: &palette.green.light,
        bottom_left: &palette.blue.base,
        bottom_right: &palette.teal.deep,
        contour: &palette.teal.ink,
        letters: ('C', 'L'),
    })
}

fn rustrover(palette: &Palette) -> String {
    jetbrains_ide(&JetBrainsSpec {
        top_left: &palette.orange.light,
        top_right: &palette.amber.light,
        bottom_left: &palette.pink.base,
        bottom_right: &palette.green.base,
        contour: &palette.orange.ink,
        letters: ('R', 'R'),
    })
}

fn goland(palette: &Palette) -> String {
    jetbrains_ide(&JetBrainsSpec {
        top_left: &palette.blue.light,
        top_right: &palette.teal.light,
        bottom_left: &palette.violet.light,
        bottom_right: &palette.blue.deep,
        contour: &palette.violet.ink,
        letters: ('G', 'O'),
    })
}

fn webstorm(palette: &Palette) -> String {
    jetbrains_ide(&JetBrainsSpec {
        top_left: &palette.blue.light,
        top_right: &palette.teal.light,
        bottom_left: &palette.blue.base,
        bottom_right: &palette.teal.deep,
        contour: &palette.teal.ink,
        letters: ('W', 'S'),
    })
}

fn rider(palette: &Palette) -> String {
    jetbrains_ide(&JetBrainsSpec {
        top_left: &palette.pink.light,
        top_right: &palette.amber.light,
        bottom_left: &palette.violet.base,
        bottom_right: &palette.pink.deep,
        contour: &palette.pink.ink,
        letters: ('R', 'D'),
    })
}

fn androidstudio(palette: &Palette) -> String {
    let arc = arc_band(32.0, 34.0, 18.8, 6.2, 22.0, 158.0);
    let left_leg = rounded_poly(
        &[(27.5, 17.5), (32.0, 19.5), (17.2, 56.2), (12.8, 53.6)],
        2.0,
    );
    let right_leg = rounded_poly(
        &[(36.5, 17.5), (32.0, 19.5), (46.8, 56.2), (51.2, 53.6)],
        2.0,
    );
    let crossbar = rr(18.0, 37.5, 28.0, 4.4, 2.0);
    let handle = circ(32.0, 12.2, 5.2) + &circ(32.0, 12.2, 2.1);
    let shadow = ground_shadow("as", 32.0, 58.0, 19.0, 1.9, 0.20);
    let green_arc = satin_shape(
        "aa",
        &arc,
        &palette.green.light,
        &palette.green.deep,
        &palette.green.ink,
    );
    let legs = silver_metal("al")
        + &format!(r#"<path d="{left_leg}" fill="url(#al)"/>"#)
        + &format!(r#"<path d="{right_leg}" fill="url(#al)"/>"#)
        + &subtle_contour_stroke("al", &left_leg, gr::INK, 0.12, 0.30, 0.7, None)
        + &subtle_contour_stroke("ar", &right_leg, gr::INK, 0.12, 0.30, 0.7, None);
    let bar = satin_shape(
        "ab",
        &crossbar,
        &palette.green.base,
        &palette.green.deep,
        &palette.green.ink,
    );
    let crown = format!(
        r#"<path d="{handle}" fill="{}" fill-rule="evenodd"/>"#,
        gr::LIGHT
    ) + &dot(32.0, 18.5, 5.8, gr::MID_DARK)
        + &dot(32.0, 18.5, 3.6, gr::HI)
        + &line("M29.6 18.5H34.4", gr::INK, 1.3, "round");
    shadow + &green_arc + &legs + &bar + &crown
}

fn nvim(palette: &Palette) -> String {
    let left_col = rounded_poly(&[(9.5, 16.5), (21.5, 7.0), (21.5, 57.0), (9.5, 48.0)], 2.2);
    let right_col = rounded_poly(
        &[(42.5, 7.0), (54.5, 16.5), (54.5, 48.0), (42.5, 57.0)],
        2.2,
    );
    let diag = rounded_poly(
        &[(14.4, 12.6), (21.5, 7.0), (49.6, 51.4), (42.5, 57.0)],
        2.2,
    );
    let shadow = ground_shadow("nv", 32.0, 58.2, 19.0, 1.9, 0.20);
    let left = satin_shape(
        "nl",
        &left_col,
        &palette.blue.light,
        &palette.blue.deep,
        &palette.blue.ink,
    );
    let right = satin_shape(
        "nr",
        &right_col,
        &palette.green.light,
        &palette.green.base,
        &palette.green.ink,
    );
    let cast = clip(
        "nc",
        &right_col,
        &fill_with(&diag, &palette.green.ink, r#" opacity="0.24""#),
    );
    let bridge = satin_shape(
        "nd",
        &diag,
        &palette.green.base,
        &palette.teal.deep,
        &palette.green.ink,
    );
    shadow + &left + &right + &cast + &bridge
}

fn vim(palette: &Palette) -> String {
    let diamond = rounded_poly(&[(32.0, 6.2), (57.8, 32.0), (32.0, 57.8), (6.2, 32.0)], 3.8);
    let inner_diamond = rounded_poly(
        &[(32.0, 10.6), (53.4, 32.0), (32.0, 53.4), (10.6, 32.0)],
        2.6,
    );
    let right_facet = poly_path(&[(32.0, 6.2), (57.8, 32.0), (32.0, 57.8), (32.0, 32.0)]);
    let v_shape = rounded_poly(
        &[
            (12.2, 14.4),
            (24.9, 14.4),
            (24.9, 18.8),
            (22.5, 18.8),
            (32.0, 36.6),
            (41.5, 18.8),
            (39.1, 18.8),
            (39.1, 14.4),
            (51.8, 14.4),
            (51.8, 18.8),
            (49.2, 18.8),
            (32.0, 51.0),
            (14.8, 18.8),
            (12.2, 18.8),
        ],
        0.6,
    );
    let v_right_half = poly_path(&[(32.0, 14.0), (53.0, 14.0), (53.0, 52.0), (32.0, 52.0)]);
    let shadow = ground_shadow("vm", 32.0, 58.3, 18.0, 1.9, 0.22);
    let base = satin_shape(
        "vd",
        &diamond,
        &palette.green.light,
        &palette.green.deep,
        &palette.green.ink,
    ) + &clip(
        "vf",
        &diamond,
        &(fill_with(&right_facet, &palette.green.ink, r#" opacity="0.16""#)
            + &format!(
                r#"<path d="{inner_diamond}" fill="none" stroke="{}" stroke-opacity="0.24" stroke-width="1"/>"#,
                palette.green.pale,
            )),
    );
    let v_drop = fill_with(
        &v_shape,
        &palette.green.ink,
        r#" opacity="0.28" transform="translate(0 1.6)""#,
    );
    let v_fill = silver_metal("vv")
        + &format!(r#"<path d="{v_shape}" fill="url(#vv)"/>"#)
        + &clip(
            "vc",
            &v_shape,
            &fill_with(&v_right_half, gr::DEEP, r#" opacity="0.18""#),
        )
        + &inner_top_rim("vv", &v_shape, "#ffffff", 0.55, 1.2, None)
        + &subtle_contour_stroke("vv", &v_shape, gr::INK, 0.16, 0.38, 0.75, None);
    shadow + &base + &v_drop + &v_fill
}

fn emacs(palette: &Palette) -> String {
    let swirl = "M45.6 17.2C37.2 15.2 27.0 16.6 20.8 20.2C18.8 21.4 18.8 24.4 21.2 25.8C25.6 28.2 30.2 29.8 34.4 30.8C28.2 32.4 22.2 34.8 18.2 37.8C15.8 39.6 16.6 43.8 20.6 45.2C27.8 47.8 38.6 47.6 47.2 45.2C39.6 44.6 29.8 43.6 25.2 41.4C23.2 40.4 23.4 39.2 25.4 38.4C30.4 35.4 36.6 33.4 41.8 31.8C43.4 31.2 43.4 29.0 41.8 28.4C37.0 26.8 31.6 25.2 27.2 23.6C25.4 22.8 25.6 22.0 27.6 21.4C33.4 19.6 39.8 18.6 45.6 17.2Z";
    let base = medallion(
        "em",
        &palette.violet.base,
        &palette.violet.ink,
        &palette.violet.ink,
    );
    let inner_ring = ring(32.0, 32.0, 21.8, &palette.violet.pale, 0.22, 0.9);
    let drop = fill_with(
        swirl,
        &palette.violet.ink,
        r#" opacity="0.34" transform="translate(0 1.4)""#,
    );
    let glyph = vgrad("es", "#ffffff", &palette.violet.pale)
        + &format!(r#"<path d="{swirl}" fill="url(#es)"/>"#)
        + &inner_top_rim("es", swirl, "#ffffff", 0.50, 1.0, None);
    base + &inner_ring + &drop + &glyph
}

fn sublime_text(palette: &Palette) -> String {
    let upper_bar = rounded_poly(
        &[(13.0, 19.0), (51.0, 7.0), (51.0, 20.0), (13.0, 32.0)],
        2.4,
    );
    let center_bar = rounded_poly(
        &[(13.0, 19.0), (51.0, 32.0), (51.0, 45.0), (13.0, 32.0)],
        2.4,
    );
    let lower_bar = rounded_poly(
        &[(13.0, 44.0), (51.0, 32.0), (51.0, 45.0), (13.0, 57.0)],
        2.4,
    );
    let shadow = ground_shadow("st", 32.0, 58.2, 16.5, 1.9, 0.20);
    let mid = satin_shape(
        "sm",
        &center_bar,
        &palette.orange.deep,
        &palette.orange.ink,
        &palette.orange.ink,
    );
    let upper_crease = clip(
        "sc1",
        &center_bar,
        &fill_with(
            &upper_bar,
            &palette.orange.ink,
            r#" opacity="0.34" transform="translate(0 1.8)""#,
        ),
    );
    let lower_crease = clip(
        "sc2",
        &center_bar,
        &fill_with(
            &lower_bar,
            &palette.orange.ink,
            r#" opacity="0.34" transform="translate(0 -1.8)""#,
        ),
    );
    let top = satin_shape(
        "sa",
        &upper_bar,
        &palette.amber.light,
        &palette.orange.base,
        &palette.orange.ink,
    );
    let bot = satin_shape(
        "sb",
        &lower_bar,
        &palette.orange.light,
        &palette.orange.deep,
        &palette.orange.ink,
    );
    shadow + &mid + &upper_crease + &lower_crease + &top + &bot
}

fn beveled_strip(id: &str, path_d: &str, start: &str, end: &str, contour: &str) -> String {
    dgrad(id, start, end)
        + &format!(r#"<path d="{path_d}" fill="url(#{id})"/>"#)
        + &inner_top_rim(id, path_d, "#ffffff", 0.44, 1.2, None)
        + &subtle_contour_stroke(id, path_d, contour, 0.12, 0.32, 0.75, None)
}

fn helix(palette: &Palette) -> String {
    let front_1 = rounded_poly(
        &[(11.0, 14.9), (53.0, 6.5), (53.0, 15.5), (11.0, 23.9)],
        2.0,
    );
    let back_1 = rounded_poly(
        &[(11.0, 14.9), (53.0, 23.3), (53.0, 32.3), (11.0, 23.9)],
        2.0,
    );
    let front_2 = rounded_poly(
        &[(11.0, 31.7), (53.0, 23.3), (53.0, 32.3), (11.0, 40.7)],
        2.0,
    );
    let back_2 = rounded_poly(
        &[(11.0, 31.7), (53.0, 40.1), (53.0, 49.1), (11.0, 40.7)],
        2.0,
    );
    let front_3 = rounded_poly(
        &[(11.0, 48.5), (53.0, 40.1), (53.0, 49.1), (11.0, 57.5)],
        2.0,
    );
    let shadow = ground_shadow("hx", 32.0, 58.3, 18.0, 1.9, 0.20);
    let upper_back = beveled_strip(
        "hxb1",
        &back_1,
        &palette.violet.base,
        &palette.blue.ink,
        &palette.violet.ink,
    );
    let lower_back = beveled_strip(
        "hxb2",
        &back_2,
        &palette.violet.base,
        &palette.blue.ink,
        &palette.violet.ink,
    );
    let weave_shadows = clip(
        "hw1",
        &back_1,
        &(fill_with(
            &front_1,
            &palette.violet.ink,
            r#" opacity="0.38" transform="translate(1.8 1.6)""#,
        ) + &fill_with(
            &front_2,
            &palette.violet.ink,
            r#" opacity="0.38" transform="translate(-1.8 -1.6)""#,
        )),
    ) + &clip(
        "hw2",
        &back_2,
        &(fill_with(
            &front_2,
            &palette.violet.ink,
            r#" opacity="0.38" transform="translate(1.8 1.6)""#,
        ) + &fill_with(
            &front_3,
            &palette.violet.ink,
            r#" opacity="0.38" transform="translate(-1.8 -1.6)""#,
        )),
    );
    let top_strip = beveled_strip(
        "hxf1",
        &front_1,
        &palette.teal.light,
        &palette.blue.base,
        &palette.blue.ink,
    );
    let mid_strip = beveled_strip(
        "hxf2",
        &front_2,
        &palette.blue.light,
        &palette.teal.base,
        &palette.blue.ink,
    );
    let bot_strip = beveled_strip(
        "hxf3",
        &front_3,
        &palette.teal.light,
        &palette.blue.deep,
        &palette.blue.ink,
    );
    shadow + &upper_back + &lower_back + &weave_shadows + &top_strip + &mid_strip + &bot_strip
}

fn geany(palette: &Palette) -> String {
    let handle = "M17.8 25.2C8.2 21.6 3.6 28.4 5.6 35.4C7.0 40.8 13.8 42.8 19.6 40.4L18.4 36.2C14.6 37.6 10.8 36.8 10.2 33.8C9.6 30.6 12.2 27.6 16.8 29.2Z";
    let foot = "M22.8 43.6H37.2C38.0 47.4 40.6 49.6 43.4 50.8C44.2 51.2 44.2 53.6 42.4 53.6H17.6C15.8 53.6 15.8 51.2 16.6 50.8C19.4 49.6 22.0 47.4 22.8 43.6Z";
    let collar = rr(21.6, 43.4, 16.8, 3.0, 1.5);
    let body = "M15.8 26.0C19.8 22.6 38.2 22.6 43.6 27.6C48.2 27.0 52.8 24.4 56.8 20.6C58.0 19.6 59.0 21.4 57.8 23.4L48.4 37.6C44.8 43.0 39.2 46.4 30.2 46.4C20.4 46.4 13.6 41.4 13.4 33.6C13.3 30.2 14.2 27.6 15.8 26.0Z";
    let sheen = "M15.8 33.2C23.0 37.2 35.8 37.2 44.6 32.8L46.2 35.4C36.4 40.6 22.4 40.4 14.8 36.2Z";
    let rim = rr(18.6, 23.2, 22.8, 3.6, 1.8);
    let lid = "M21.4 24.2C22.8 17.6 37.2 17.6 38.6 24.2Z";
    let spark = "M53.2 10.2Q53.8 14.2 57.8 14.8Q53.8 15.4 53.2 19.4Q52.6 15.4 48.6 14.8Q52.6 14.2 53.2 10.2Z";
    let shadow = ground_shadow("gn", 30.5, 54.6, 19.0, 1.9, 0.22);
    let loop_handle = satin_shape(
        "gh",
        handle,
        &palette.amber.base,
        &palette.orange.deep,
        &palette.orange.ink,
    );
    let pedestal = satin_shape(
        "gf",
        foot,
        &palette.orange.base,
        &palette.orange.ink,
        &palette.orange.ink,
    ) + &fill(&collar, &palette.amber.light);
    let lamp = satin_shape(
        "gb",
        body,
        &palette.amber.light,
        &palette.orange.deep,
        &palette.orange.ink,
    );
    let band = clip(
        "gs",
        body,
        &(vgrad("gsb", &palette.amber.pale, &palette.amber.light)
            + &format!(r#"<path d="{sheen}" fill="url(#gsb)" opacity="0.58"/>"#)
            + r##"<path d="M19.0 29.8C26.0 32.4 34.4 32.4 41.2 29.6" fill="none" stroke="#ffffff" stroke-opacity="0.45" stroke-width="1.3" stroke-linecap="round"/>"##),
    );
    let dome = satin_shape(
        "gl",
        lid,
        &palette.amber.pale,
        &palette.amber.base,
        &palette.orange.ink,
    ) + &satin_shape(
        "gr",
        &rim,
        &palette.amber.pale,
        &palette.amber.base,
        &palette.orange.ink,
    ) + &vgrad("gk", "#ffffff", &palette.amber.base)
        + r#"<circle cx="30" cy="16.2" r="2.8" fill="url(#gk)"/>"#;
    let glint = format!(
        r#"<circle cx="53.2" cy="14.8" r="4.6" fill="{}" opacity="0.22"/>"#,
        palette.amber.light,
    ) + &vgrad("gsp", "#ffffff", &palette.amber.pale)
        + &format!(r#"<path d="{spark}" fill="url(#gsp)"/>"#)
        + &dot(45.8, 13.0, 1.3, &palette.amber.pale);
    shadow + &loop_handle + &pedestal + &lamp + &band + &dome + &glint
}

fn builder(palette: &Palette) -> String {
    let plinth = rounded_poly(&[(8.8, 48.6), (37.2, 48.6), (39.6, 57.4), (6.4, 57.4)], 2.4);
    let turret = rounded_poly(
        &[(12.2, 43.4), (30.2, 43.4), (32.4, 49.4), (10.2, 49.4)],
        2.0,
    );
    let lower_arm = capsule(20.6, 47.4, 14.2, 24.4, 12.8);
    let upper_arm = capsule(14.2, 24.4, 38.6, 13.0, 11.4);
    let upper_jaw = rounded_poly(
        &[
            (39.8, 9.8),
            (54.4, 13.4),
            (57.6, 25.2),
            (51.8, 25.8),
            (49.4, 18.8),
            (39.4, 16.4),
        ],
        1.8,
    );
    let lower_jaw = rounded_poly(
        &[
            (36.6, 16.0),
            (43.2, 16.4),
            (45.6, 26.8),
            (52.4, 29.8),
            (51.4, 35.6),
            (39.6, 32.2),
        ],
        1.8,
    );
    let shadow = ground_shadow("bd", 23.0, 58.3, 17.5, 1.8, 0.22);
    let claw = satin_shape("bj1", &upper_jaw, gr::DEEP, gr::INK, gr::INK)
        + &satin_shape("bj2", &lower_jaw, gr::DEEP, gr::INK, gr::INK)
        + &line("M51.6 20.0L53.4 24.2", gr::HI, 1.4, "round")
        + &line("M46.6 28.4L50.8 30.6", gr::HI, 1.4, "round");
    let lower_boom = satin_shape(
        "b1",
        &lower_arm,
        &palette.amber.light,
        &palette.orange.deep,
        &palette.orange.ink,
    ) + &format!(
        r#"<path d="M19.0 41.6L15.8 30.2" fill="none" stroke="{}" stroke-opacity="0.38" stroke-width="3" stroke-linecap="round"/>"#,
        palette.orange.ink,
    );
    let upper_boom = satin_shape(
        "b2",
        &upper_arm,
        &palette.amber.light,
        &palette.orange.base,
        &palette.orange.ink,
    ) + &format!(
        r#"<path d="M20.2 21.6L32.6 15.8" fill="none" stroke="{}" stroke-opacity="0.36" stroke-width="2.8" stroke-linecap="round"/>"#,
        palette.orange.ink,
    );
    let base = satin_shape("bt", &turret, gr::MID_DARK, gr::INK, gr::INK)
        + &satin_shape("bp", &plinth, gr::DEEP, gr::INK, gr::INK)
        + &format!(
            r#"<path d="M10.4 53.2H35.6" fill="none" stroke="{}" stroke-opacity="0.45" stroke-width="1.2" stroke-linecap="round"/><path d="M10.4 54.2H35.6" fill="none" stroke="{}" stroke-opacity="0.22" stroke-width="0.9" stroke-linecap="round"/>"#,
            gr::INK,
            gr::LIGHT,
        );
    let mut bearings = silver_metal("bbr");
    for (cx, cy, radius) in [(20.6, 47.4, 5.8), (14.2, 24.4, 6.2), (38.6, 13.0, 5.8)] {
        let _ = write!(
            bearings,
            r#"<circle cx="{x}" cy="{y}" r="{ro}" fill="{ink}"/><circle cx="{x}" cy="{y}" r="{rs}" fill="url(#bbr)" stroke="{ink}" stroke-opacity="0.35" stroke-width="0.7"/><circle cx="{x}" cy="{y}" r="{rm}" fill="{mid}"/><circle cx="{x}" cy="{y}" r="{ri}" fill="{hi}"/>"#,
            x = f2(cx),
            y = f2(cy),
            ro = f2(radius),
            rs = f2(radius * 0.74),
            rm = f2(radius * 0.42),
            ri = f2(radius * 0.21),
            ink = gr::INK,
            mid = gr::MID_DARK,
            hi = gr::HI,
        );
    }
    shadow + &claw + &lower_boom + &upper_boom + &base + &bearings
}

fn qtcreator(palette: &Palette) -> String {
    let plate = rounded_poly(
        &[
            (15.5, 10.0),
            (59.0, 10.0),
            (59.0, 43.5),
            (48.5, 54.0),
            (5.0, 54.0),
            (5.0, 20.5),
        ],
        2.8,
    );
    let shade = poly_path(&[(59.0, 14.0), (59.0, 54.0), (11.0, 54.0)]);
    let shadow = ground_shadow("qt", 32.0, 55.2, 22.0, 1.9, 0.20);
    let body = satin_shape(
        "qp",
        &plate,
        &palette.green.light,
        &palette.green.base,
        &palette.green.ink,
    );
    let fold = clip(
        "qf",
        &plate,
        &fill_with(&shade, &palette.green.deep, r#" opacity="0.46""#),
    );
    let drop = format!(
        r#"<g opacity="0.26" transform="translate(0 1.2)">{q}{c}</g>"#,
        q = scaled_glyph('Q', 16.5, 22.5, 1.45, 3.6, &palette.green.ink),
        c = scaled_glyph('C', 34.5, 22.5, 1.45, 3.6, &palette.green.ink),
    );
    let mark = scaled_glyph('Q', 16.5, 22.5, 1.45, 3.6, "#ffffff")
        + &scaled_glyph('C', 34.5, 22.5, 1.45, 3.6, "#ffffff");
    shadow + &body + &fold + &drop + &mark
}

fn alacritty(palette: &Palette) -> String {
    let a_outer = rounded_poly(
        &[
            (32.0, 6.8),
            (51.2, 50.6),
            (43.2, 50.6),
            (32.0, 24.4),
            (20.8, 50.6),
            (12.8, 50.6),
        ],
        1.8,
    );
    let right_half = poly_path(&[(32.0, 6.8), (51.2, 50.6), (32.0, 50.6)]);
    let crystal = rounded_poly(
        &[(32.0, 33.4), (39.6, 45.2), (32.0, 57.2), (24.4, 45.2)],
        1.6,
    );
    let crystal_hi = poly_path(&[(32.0, 35.6), (36.8, 44.8), (32.0, 46.8), (27.2, 44.8)]);
    let shadow = ground_shadow("al", 32.0, 58.2, 16.5, 1.9, 0.20);
    let peak = satin_shape(
        "ap",
        &a_outer,
        &palette.amber.light,
        &palette.orange.base,
        &palette.orange.ink,
    );
    let facet = clip(
        "af",
        &a_outer,
        &fill_with(&right_half, &palette.orange.deep, r#" opacity="0.45""#),
    );
    let gem = satin_shape(
        "ag",
        &crystal,
        &palette.blue.pale,
        &palette.blue.base,
        &palette.blue.ink,
    ) + &fill_with(&crystal_hi, &palette.blue.pale, r#" opacity="0.65""#);
    shadow + &peak + &facet + &gem
}

fn kitty(palette: &Palette) -> String {
    let head = "M15.4 21.8C15.0 18.8 15.2 16.0 15.6 13.6L16.4 8.0Q16.8 6.4 18.6 7.4L24.8 11.4C27.2 10.6 36.8 10.6 39.2 11.4L45.4 7.4Q47.2 6.4 47.6 8.0L48.4 13.6C48.8 16.0 49.0 18.8 48.6 21.8Z";
    let left_ear = rounded_poly(&[(17.8, 9.6), (22.2, 12.6), (17.2, 14.6)], 0.8);
    let right_ear = rounded_poly(&[(46.2, 9.6), (41.8, 12.6), (46.8, 14.6)], 0.8);
    let nose = rounded_poly(&[(30.5, 17.2), (33.5, 17.2), (32.0, 18.8)], 0.5);
    let term = rr(11.0, 19.0, 42.0, 36.0, 7.5);
    let screen = rr(13.2, 21.2, 37.6, 31.6, 5.4);
    let left_paw = rr(6.5, 29.0, 7.0, 14.0, 3.5);
    let right_paw = rr(50.5, 29.0, 7.0, 14.0, 3.5);
    let chevron = "M19 31L27 38L19 45";
    let cursor = rr(31.0, 42.2, 13.0, 3.8, 1.9);
    let shadow = ground_shadow("kt", 32.0, 56.2, 19.0, 1.9, 0.22);
    let cat_head = satin_shape(
        "kth",
        head,
        &palette.amber.light,
        &palette.orange.deep,
        &palette.orange.ink,
    );
    let markings = clip(
        "ktf",
        head,
        &(fill_with(&left_ear, &palette.pink.pale, r#" opacity="0.78""#)
            + &fill_with(&right_ear, &palette.pink.pale, r#" opacity="0.78""#)
            + &format!(
                r#"<path d="M29.0 10.6L29.6 14.2M32.0 10.4V14.4M35.0 10.6L34.4 14.2" fill="none" stroke="{}" stroke-opacity="0.45" stroke-width="1.5" stroke-linecap="round"/>"#,
                palette.orange.ink,
            )),
    );
    let face = dot(24.6, 17.0, 2.4, "#ffffff")
        + &dot(39.4, 17.0, 2.4, "#ffffff")
        + &dot(24.9, 17.1, 1.35, gr::INK)
        + &dot(39.1, 17.1, 1.35, gr::INK)
        + &dot(24.1, 16.3, 0.55, "#ffffff")
        + &dot(38.5, 16.3, 0.55, "#ffffff")
        + &dot(30.4, 18.7, 1.5, &palette.amber.pale)
        + &dot(33.6, 18.7, 1.5, &palette.amber.pale)
        + &fill(&nose, &palette.pink.light);
    let window = satin_shape("ktw", &term, gr::MID_DARK, gr::INK, gr::INK)
        + &fill_with(&screen, gr::INK, r#" opacity="0.52""#)
        + &clip(
            "ktp",
            &term,
            &(fill_with(
                &left_paw,
                gr::INK,
                r#" opacity="0.34" transform="translate(1.2 1.0)""#,
            ) + &fill_with(
                &right_paw,
                gr::INK,
                r#" opacity="0.34" transform="translate(-1.2 1.0)""#,
            )),
        );
    let prompt = format!(
        r#"<g opacity="0.36" transform="translate(0 1.2)">{cs}{bs}</g>{cf}{bf}"#,
        cs = line(chevron, gr::INK, 3.8, "round"),
        bs = fill(&cursor, gr::INK),
        cf = line(chevron, "#ffffff", 3.8, "round"),
        bf = fill(&cursor, "#ffffff"),
    );
    let paws = satin_shape(
        "ktl",
        &left_paw,
        &palette.amber.light,
        &palette.orange.deep,
        &palette.orange.ink,
    ) + &satin_shape(
        "ktr",
        &right_paw,
        &palette.amber.light,
        &palette.orange.deep,
        &palette.orange.ink,
    ) + &format!(
        r#"<path d="M9.6 33.8H12.8M9.6 38.2H12.8M51.2 33.8H54.4M51.2 38.2H54.4" fill="none" stroke="{}" stroke-opacity="0.42" stroke-width="1.1" stroke-linecap="round"/>"#,
        palette.orange.ink,
    );
    shadow + &cat_head + &markings + &face + &window + &prompt + &paws
}

fn foot(palette: &Palette) -> String {
    const SOLE: &str = concat!(
        "M16.2 21.8",
        "C19.8 21.0 25.4 23.8 28.0 28.2",
        "C29.4 30.6 28.4 34.0 26.8 36.8",
        "C25.4 39.2 25.0 41.4 24.2 43.4",
        "C23.2 45.8 18.8 46.0 17.6 43.6",
        "C16.6 41.6 18.4 38.6 18.2 35.6",
        "C18.0 32.8 15.6 30.2 15.2 27.2",
        "C14.9 24.8 15.2 22.4 16.2 21.8Z",
    );
    const TOES: [(f64, f64, f64); 5] = [
        (16.8, 17.8, 1.85),
        (20.7, 18.6, 1.50),
        (23.9, 20.1, 1.35),
        (26.6, 22.1, 1.20),
        (28.7, 24.5, 1.05),
    ];
    let card = rr(6.0, 6.0, 52.0, 52.0, 11.0);
    let cursor = rr(33.5, 41.5, 14.5, 3.8, 1.9);
    let mut print = String::from(SOLE);
    for (cx, cy, radius) in TOES {
        print.push_str(&circ(cx, cy, radius));
    }
    let shadow = ground_shadow("ft", 32.0, 58.3, 20.5, 1.9, 0.22);
    let chassis = satin_shape("ftc", &card, gr::MID_DARK, gr::INK, gr::INK);
    let gold = vgrad3(
        "ftg",
        &palette.amber.pale,
        &palette.amber.light,
        &palette.amber.base,
    );
    let drop = format!(
        r#"<g opacity="0.40" transform="translate(0 1.2)">{p}{u}</g>"#,
        p = fill(&print, gr::INK),
        u = fill(&cursor, gr::INK),
    );
    let marks =
        format!(r#"<path d="{print}" fill="url(#ftg)"/><path d="{cursor}" fill="url(#ftg)"/>"#)
            + &inner_top_rim("fts", SOLE, "#ffffff", 0.34, 1.0, None)
            + &inner_top_rim("ftu", &cursor, "#ffffff", 0.34, 1.0, None);
    shadow + &chassis + &gold + &drop + &marks
}

fn ghostty(palette: &Palette) -> String {
    let outer = "M10.0 29.0A22.0 22.0 0 0 1 54.0 29.0V50.4C54.0 54.8 50.6 57.0 46.8 57.0C43.6 57.0 41.8 53.4 39.4 53.4C37.0 53.4 35.4 57.0 32.0 57.0C28.6 57.0 27.0 53.4 24.6 53.4C22.2 53.4 20.4 57.0 17.2 57.0C13.4 57.0 10.0 54.8 10.0 50.4Z";
    let inner = "M14.2 29.0A17.8 17.8 0 0 1 49.8 29.0V49.2C49.8 51.8 47.8 52.8 45.6 52.8C43.2 52.8 41.6 49.4 39.4 49.4C37.2 49.4 35.2 52.8 32.0 52.8C28.8 52.8 26.8 49.4 24.6 49.4C22.4 49.4 20.8 52.8 18.4 52.8C16.2 52.8 14.2 51.8 14.2 49.2Z";
    let chevron = "M20.5 24.5L27.5 30.0L20.5 35.5";
    let underscore = rr(32.5, 32.0, 10.5, 3.8, 1.9);
    let shadow = ground_shadow("gh", 32.0, 58.2, 16.5, 1.8, 0.20);
    let frame = satin_shape(
        "gho",
        outer,
        &palette.blue.light,
        &palette.blue.base,
        &palette.blue.ink,
    );
    let face = vgrad("ghf", "#ffffff", &palette.blue.pale)
        + &format!(r#"<path d="{inner}" fill="url(#ghf)"/>"#)
        + &inner_top_rim("ghf", inner, "#ffffff", 0.55, 1.0, None)
        + &subtle_contour_stroke("ghf", inner, &palette.blue.deep, 0.14, 0.24, 0.75, None);
    let eyes = vgrad("ghe", &palette.blue.deep, &palette.blue.ink)
        + &format!(
            r#"<path d="{chevron}" fill="none" stroke="url(#ghe)" stroke-width="3.8" stroke-linecap="round" stroke-linejoin="round"/><path d="{underscore}" fill="url(#ghe)"/>"#
        );
    shadow + &frame + &face + &eyes
}

fn wezterm(palette: &Palette) -> String {
    let card = rr(6.0, 6.0, 52.0, 52.0, 11.0);
    let dollar_s = "M24.2 24.4C23.4 22.4 21.8 21.8 19.8 21.8C17.0 21.8 15.2 23.6 15.2 26.2C15.2 29.0 17.4 30.2 20.0 31.4C22.6 32.6 24.8 34.0 24.8 37.0C24.8 39.8 22.8 41.8 19.8 41.8C17.8 41.8 16.2 41.0 15.4 39.2";
    let dollar_bar = "M20.0 19.0V45.0";
    let letter_w = "M31.2 21.2L35.2 42.6L40.0 27.6L44.8 42.6L48.8 21.2";
    let shadow = ground_shadow("wz", 32.0, 58.3, 20.5, 1.9, 0.22);
    let chassis = satin_shape("wzc", &card, gr::MID_DARK, gr::INK, gr::INK);
    let grad = format!(
        r#"<defs><linearGradient id="wzm" gradientUnits="userSpaceOnUse" x1="14" y1="20" x2="50" y2="44"><stop offset="0%" stop-color="{}"/><stop offset="100%" stop-color="{}"/></linearGradient></defs>"#,
        palette.blue.light, palette.violet.light,
    );
    let drop = format!(
        r#"<g opacity="0.40" transform="translate(0 1.2)">{b}{s}{w}</g>"#,
        b = line(dollar_bar, gr::INK, 2.8, "round"),
        s = line(dollar_s, gr::INK, 3.4, "round"),
        w = line(letter_w, gr::INK, 3.8, "round"),
    );
    let monogram = format!(
        r#"<g fill="none" stroke="url(#wzm)" stroke-linecap="round" stroke-linejoin="round"><path d="{dollar_bar}{dollar_s}{letter_w}" stroke-opacity="0.16" stroke-width="6.2"/><path d="{dollar_bar}" stroke-width="2.8"/><path d="{dollar_s}" stroke-width="3.4"/><path d="{letter_w}" stroke-width="3.8"/></g>"#
    );
    shadow + &chassis + &grad + &drop + &monogram
}

fn octocat_path(bottom_y: f64) -> String {
    let by = f2(bottom_y);
    format!(
        concat!(
            "M22.6 {by}V48.8",
            "C18.6 49.6 17.0 46.8 15.2 45.2",
            "C14.2 44.3 14.6 43.5 15.6 43.6",
            "C17.0 43.8 18.2 44.8 19.2 46.0",
            "C20.4 47.4 21.8 47.0 23.0 46.0",
            "C23.3 44.0 24.1 42.4 25.2 41.4",
            "C19.6 40.6 16.0 37.2 16.0 31.0",
            "C16.0 28.0 17.1 25.4 18.8 23.6",
            "C18.3 21.6 18.5 18.8 19.8 17.2",
            "C22.6 17.4 24.8 19.0 26.4 20.4",
            "C28.2 19.9 30.1 19.6 32.0 19.6",
            "C33.9 19.6 35.8 19.9 37.6 20.4",
            "C39.2 19.0 41.4 17.4 44.2 17.2",
            "C45.5 18.8 45.7 21.6 45.2 23.6",
            "C46.9 25.4 48.0 28.0 48.0 31.0",
            "C48.0 37.2 44.4 40.6 38.8 41.4",
            "C40.4 42.8 41.4 45.2 41.4 48.4V{by}Z",
        ),
        by = by
    )
}

fn github_desktop(palette: &Palette) -> String {
    let disc = circ(32.0, 32.0, 25.5);
    let cat = octocat_path(57.6);
    let cat_drop = octocat_path(56.8);
    let shadow = ground_shadow("gh", 32.0, 58.2, 17.0, 1.9, 0.20);
    let base = vgrad3(
        "ghm",
        &palette.violet.light,
        &palette.violet.base,
        &palette.violet.deep,
    ) + &format!(r#"<path d="{disc}" fill="url(#ghm)"/>"#)
        + &inner_top_rim("ghm", &disc, "#ffffff", 0.36, 1.5, None)
        + &subtle_contour_stroke("ghm", &disc, &palette.violet.ink, 0.10, 0.28, 0.75, None);
    let silhouette = clip(
        "ghd",
        &disc,
        &(vgrad("gho", "#ffffff", &palette.violet.pale)
            + &fill_with(
                &cat_drop,
                &palette.violet.ink,
                r#" opacity="0.24" transform="translate(0 1.0)""#,
            )
            + &format!(r#"<path d="{cat}" fill="url(#gho)"/>"#)
            + &inner_top_rim("ghr", &cat, "#ffffff", 0.42, 1.0, None)),
    );
    shadow + &base + &silhouette
}

fn gitkraken(palette: &Palette) -> String {
    let outer_arc = "M24.2 46.8C22.8 49.4 20.6 47.8 18.66 45.81A19.2 19.2 0 1 1 45.34 45.81C43.4 47.8 41.2 49.4 39.8 46.8";
    let left_arc = "M19.36 24.70A14.6 14.6 0 0 0 21.50 42.14C22.6 43.4 24.2 43.6 25.2 42.4";
    let right_arc = "M44.64 24.70A14.6 14.6 0 0 1 42.50 42.14C41.4 43.4 39.8 43.6 38.8 42.4";
    let left_leg = "M29.8 37.6V46.2C29.8 48.6 29.2 50.0 28.2 50.6";
    let right_leg = "M34.2 37.6V46.2C34.2 48.6 34.8 50.0 35.8 50.6";
    let head = "M32.0 17.8C36.8 17.8 40.8 23.4 40.8 29.6C40.8 34.4 38.4 37.8 35.4 39.0H28.6C25.6 37.8 23.2 34.4 23.2 29.6C23.2 23.4 27.2 17.8 32.0 17.8Z";
    let base = medallion("gk", gr::MID_DARK, gr::INK, gr::INK);
    let grad = format!(
        r#"<defs><linearGradient id="gkt" gradientUnits="userSpaceOnUse" x1="32" y1="12" x2="32" y2="52"><stop offset="0%" stop-color="{}"/><stop offset="100%" stop-color="{}"/></linearGradient></defs>"#,
        palette.teal.light, palette.teal.base,
    );
    let drop = format!(
        r#"<g opacity="0.28" transform="translate(0 1.1)">{oa}{la}{ra}{ll}{rl}{hd}</g>"#,
        oa = line(outer_arc, gr::INK, 2.5, "round"),
        la = line(left_arc, gr::INK, 2.3, "round"),
        ra = line(right_arc, gr::INK, 2.3, "round"),
        ll = line(left_leg, gr::INK, 2.4, "round"),
        rl = line(right_leg, gr::INK, 2.4, "round"),
        hd = fill(head, gr::INK),
    );
    let kraken = format!(
        r#"<g fill="none" stroke="url(#gkt)" stroke-linecap="round" stroke-linejoin="round"><path d="{outer_arc}" stroke-width="2.5"/><path d="{left_arc}{right_arc}" stroke-width="2.3"/><path d="{left_leg}{right_leg}" stroke-width="2.4"/></g><path d="{head}" fill="url(#gkt)"/>"#
    ) + &inner_top_rim("gkh", head, "#ffffff", 0.36, 1.0, None)
        + &dot(27.8, 31.2, 2.3, gr::INK)
        + &dot(36.2, 31.2, 2.3, gr::INK)
        + &dot(28.3, 30.8, 1.0, "#ffffff")
        + &dot(35.7, 30.8, 1.0, "#ffffff");
    base + &grad + &drop + &kraken
}

fn git(palette: &Palette) -> String {
    let diamond = rounded_poly(&[(32.0, 6.8), (57.2, 32.0), (32.0, 57.2), (6.8, 32.0)], 4.2);
    let shadow = ground_shadow("gt", 32.0, 58.2, 18.0, 1.9, 0.20);
    let base = satin_shape(
        "gd",
        &diamond,
        &palette.orange.light,
        &palette.orange.deep,
        &palette.orange.ink,
    );
    let lines = line(
        "M21.8 16.2L30.5 24.8V42.5",
        &palette.orange.pale,
        3.6,
        "round",
    ) + &line("M30.5 24.8L41.5 35.5", &palette.orange.pale, 3.6, "round");
    let nodes = dot(30.5, 24.8, 4.4, &palette.orange.pale)
        + &dot(30.5, 42.5, 4.4, &palette.orange.pale)
        + &dot(41.5, 35.5, 4.4, &palette.orange.pale)
        + &dot(30.5, 24.8, 1.7, &palette.orange.base)
        + &dot(30.5, 42.5, 1.7, &palette.orange.base)
        + &dot(41.5, 35.5, 1.7, &palette.orange.base);
    shadow + &base + &clip("gb", &diamond, &(lines + &nodes))
}

fn docker_desktop(palette: &Palette) -> String {
    let whale = "M6.2 31.8H43.6C46.0 31.8 48.2 30.8 49.4 28.4C48.4 25.0 49.8 21.6 52.8 20.6C53.6 23.4 53.0 26.2 51.8 28.0C54.2 27.6 56.6 28.4 57.8 30.4C56.2 33.4 53.0 34.4 49.6 33.8C46.4 44.6 37.8 51.6 25.2 51.6C13.6 51.6 6.2 44.4 6.2 33.6Z";
    let crates = [
        (12.2, 24.8, &palette.blue.light),
        (19.6, 24.8, &palette.teal.light),
        (27.0, 24.8, &palette.blue.light),
        (34.4, 24.8, &palette.teal.light),
        (19.6, 18.8, &palette.blue.pale),
        (27.0, 18.8, &palette.blue.light),
        (34.4, 18.8, &palette.blue.pale),
        (27.0, 12.8, &palette.teal.light),
    ];
    let shadow = ground_shadow("dk", 30.0, 53.6, 21.0, 1.9, 0.20);
    let stack: String = crates
        .into_iter()
        .map(|(x, y, color)| fill(&rr(x, y, 6.2, 5.0, 1.2), color))
        .collect();
    let body = satin_shape(
        "dw",
        whale,
        &palette.blue.light,
        &palette.blue.deep,
        &palette.blue.ink,
    );
    let belly = line(
        "M10.5 42.0C17.5 46.2 28.5 46.4 37.2 42.4",
        &palette.blue.pale,
        1.8,
        "round",
    );
    let eye = dot(15.2, 37.8, 1.8, &palette.blue.pale) + &dot(15.2, 37.8, 0.8, &palette.blue.ink);
    shadow + &stack + &body + &belly + &eye
}

fn postman(palette: &Palette) -> String {
    let diag = |along: f64, across: f64| -> (f64, f64) {
        let unit = std::f64::consts::FRAC_1_SQRT_2;
        (
            32.0 + (along - across) * unit,
            32.0 + (-along - across) * unit,
        )
    };
    let disc = circ(32.0, 32.0, 25.5);
    let helmet = circ(42.6, 21.4, 4.1);
    let torso = rounded_poly(
        &[
            diag(10.0, 3.2),
            diag(10.0, -3.4),
            diag(-0.8, -2.8),
            diag(-0.8, 2.4),
        ],
        1.6,
    );
    let arm = rounded_poly(
        &[
            diag(8.0, -4.3),
            diag(7.0, -5.8),
            diag(-2.4, -5.0),
            diag(-2.0, -3.7),
        ],
        0.9,
    );
    let upper_leg = rounded_poly(
        &[
            diag(-2.1, 2.3),
            diag(-2.1, 0.45),
            diag(-18.8, 0.25),
            diag(-19.4, 1.45),
        ],
        0.7,
    );
    let lower_leg = rounded_poly(
        &[
            diag(-2.1, -0.55),
            diag(-2.1, -2.7),
            diag(-20.4, -1.5),
            diag(-20.8, -0.35),
        ],
        0.7,
    );
    let figure = format!("{helmet}{torso}{arm}{upper_leg}{lower_leg}");
    let visor_start = diag(15.0, -3.6);
    let visor_ctrl = diag(17.8, -0.4);
    let visor_end = diag(15.2, 3.4);
    let visor = format!(
        "M{} {}Q{} {} {} {}",
        f2(visor_start.0),
        f2(visor_start.1),
        f2(visor_ctrl.0),
        f2(visor_ctrl.1),
        f2(visor_end.0),
        f2(visor_end.1),
    );
    let shadow = ground_shadow("pm", 32.0, 58.2, 17.0, 1.9, 0.20);
    let base = vgrad3(
        "pmm",
        &palette.orange.light,
        &palette.orange.base,
        &palette.orange.deep,
    ) + &format!(r#"<path d="{disc}" fill="url(#pmm)"/>"#)
        + &inner_top_rim("pmm", &disc, "#ffffff", 0.36, 1.5, None)
        + &subtle_contour_stroke("pmm", &disc, &palette.orange.ink, 0.10, 0.28, 0.75, None);
    let drop = fill_with(
        &figure,
        &palette.orange.ink,
        r#" opacity="0.22" transform="translate(0 1.2)""#,
    );
    let suit = fill(&figure, "#ffffff") + &line(&visor, &palette.orange.base, 1.3, "round");
    shadow + &base + &drop + &suit
}

fn dbeaver(palette: &Palette) -> String {
    let left_ear = circ(15.2, 15.2, 7.2);
    let right_ear = circ(48.8, 15.2, 7.2);
    let left_in = circ(15.6, 15.6, 3.8);
    let right_in = circ(48.4, 15.6, 3.8);
    let head = "M32 10.6C45.8 10.6 55.6 20.2 55.6 34.0C55.6 47.4 45.6 56.2 32 56.2C18.4 56.2 8.4 47.4 8.4 34.0C8.4 20.2 18.2 10.6 32 10.6Z";
    let snout = "M32 32.4C41.8 32.4 48.2 37.8 48.2 44.4C48.2 50.6 41.2 54.4 32 54.4C22.8 54.4 15.8 50.6 15.8 44.4C15.8 37.8 22.2 32.4 32 32.4Z";
    let nose = "M32 33.4C36.6 33.4 39.2 35.6 39.2 38.4C39.2 41.2 35.8 43.2 32 43.2C28.2 43.2 24.8 41.2 24.8 38.4C24.8 35.6 27.4 33.4 32 33.4Z";
    let left_tooth = rr(26.6, 43.2, 4.9, 8.2, 1.5);
    let right_tooth = rr(32.5, 43.2, 4.9, 8.2, 1.5);
    let shadow = ground_shadow("db", 32.0, 57.6, 20.0, 1.9, 0.22);
    let ears = satin_shape(
        "dbe",
        &format!("{left_ear}{right_ear}"),
        &palette.amber.deep,
        &palette.amber.ink,
        &palette.amber.ink,
    ) + &fill(&left_in, &palette.amber.light)
        + &fill(&right_in, &palette.amber.light);
    let face = satin_shape(
        "dbf",
        head,
        &palette.amber.base,
        &palette.amber.deep,
        &palette.amber.ink,
    );
    let muzzle = vgrad("dbm", &palette.amber.pale, &palette.amber.fold)
        + &format!(r#"<path d="{snout}" fill="url(#dbm)"/>"#);
    let eyes = dot(22.6, 28.4, 3.3, gr::INK)
        + &dot(41.4, 28.4, 3.3, gr::INK)
        + &dot(21.6, 27.3, 1.1, "#ffffff")
        + &dot(40.4, 27.3, 1.1, "#ffffff");
    let teeth = fill_with(
        &format!("{left_tooth}{right_tooth}"),
        &palette.amber.ink,
        r#" opacity="0.22" transform="translate(0 0.8)""#,
    ) + &fill(&left_tooth, "#ffffff")
        + &fill(&right_tooth, "#ffffff");
    let snout_top = fill(nose, &palette.amber.ink) + &dot(30.4, 36.6, 1.3, &palette.amber.light);
    shadow + &ears + &face + &muzzle + &teeth + &snout_top + &eyes
}

fn godot(palette: &Palette) -> String {
    let head = "M28.6 6.8H35.4Q36.6 6.8 36.8 8.0L37.4 12.4H41.2L43.4 9.0Q44.2 7.8 45.5 8.4L49.4 10.4Q50.6 11.0 50.0 12.3L48.0 16.4C50.2 18.4 51.6 21.0 52.2 24.2H55.8Q57.4 24.2 57.4 25.8V32.8Q57.4 34.4 55.8 34.4H52.4V42.6C52.4 51.4 45.2 57.2 32.0 57.2C18.8 57.2 11.6 51.4 11.6 42.6V34.4H8.2Q6.6 34.4 6.6 32.8V25.8Q6.6 24.2 8.2 24.2H11.8C12.4 21.0 13.8 18.4 16.0 16.4L14.0 12.3Q13.4 11.0 14.6 10.4L18.5 8.4Q19.8 7.8 20.6 9.0L22.8 12.4H26.6L27.2 8.0Q27.4 6.8 28.6 6.8Z";
    let nose_well = rr(29.8, 31.8, 4.4, 4.8, 1.8);
    let nose_ridge = rr(30.4, 32.2, 3.2, 3.8, 1.4);
    let jaw_slot = rr(16.0, 41.6, 32.0, 8.2, 3.8);
    let jaw_bars = rr(17.8, 43.4, 7.6, 4.6, 1.8)
        + &rr(27.0, 43.4, 10.0, 4.6, 1.8)
        + &rr(38.6, 43.4, 7.6, 4.6, 1.8);
    let shadow = ground_shadow("gd", 32.0, 58.2, 19.5, 1.9, 0.22);
    let body = satin_shape(
        "gb",
        head,
        &palette.blue.light,
        &palette.blue.deep,
        &palette.blue.ink,
    );
    let mut face_eyes =
        vgrad("ges", &palette.slate.ink, gr::INK) + &vgrad("gei", "#ffffff", &palette.blue.pale);
    for cx in [22.4, 41.6] {
        let _ = write!(
            face_eyes,
            r##"<circle cx="{x}" cy="29.8" r="6" fill="url(#ges)" stroke="{pale}" stroke-opacity="0.22" stroke-width="0.9"/><circle cx="{x}" cy="29.8" r="4.3" fill="url(#gei)"/><circle cx="{x}" cy="29.8" r="2.2" fill="{ink}"/><circle cx="{gx}" cy="28.6" r="0.85" fill="#ffffff" opacity="0.85"/>"##,
            x = f2(cx),
            gx = f2(cx - 1.2),
            pale = palette.blue.pale,
            ink = palette.blue.ink,
        );
    }
    let nose = fill_with(&nose_well, &palette.blue.ink, r#" opacity="0.32""#)
        + &fill_with(&nose_ridge, &palette.blue.pale, r#" opacity="0.92""#);
    let mouth = vgrad("gjm", &palette.slate.ink, gr::INK)
        + &vgrad("gjb", "#ffffff", &palette.blue.pale)
        + &format!(
            r#"<path d="{jaw_slot}" fill="url(#gjm)" opacity="0.90"/><path d="{jaw_bars}" fill="url(#gjb)"/><path d="M21 52.8C24.8 54.0 39.2 54.0 43 52.8" fill="none" stroke="{}" stroke-opacity="0.28" stroke-width="1" stroke-linecap="round"/>"#,
            palette.blue.pale,
        );
    shadow + &body + &face_eyes + &nose + &mouth
}

fn unityhub() -> String {
    let top_prong = rounded_poly(
        &[
            (32.0, 7.2),
            (46.2, 15.4),
            (41.2, 18.4),
            (32.0, 13.0),
            (22.8, 18.4),
            (17.8, 15.4),
        ],
        1.6,
    );
    let left_prong = rounded_poly(
        &[
            (10.5, 19.6),
            (10.5, 44.4),
            (29.6, 55.4),
            (29.6, 49.6),
            (15.6, 41.4),
            (15.6, 22.6),
        ],
        1.6,
    );
    let right_prong = rounded_poly(
        &[
            (53.5, 19.6),
            (53.5, 44.4),
            (34.4, 55.4),
            (34.4, 49.6),
            (48.4, 41.4),
            (48.4, 22.6),
        ],
        1.6,
    );
    let hub_top = poly_path(&[(32.0, 19.0), (43.2, 25.5), (32.0, 32.0), (20.8, 25.5)]);
    let hub_left = poly_path(&[(20.8, 25.5), (32.0, 32.0), (32.0, 45.0), (20.8, 38.5)]);
    let hub_right = poly_path(&[(43.2, 25.5), (43.2, 38.5), (32.0, 45.0), (32.0, 32.0)]);
    let shadow = ground_shadow("un", 32.0, 58.0, 18.5, 1.9, 0.22);
    let top = satin_shape("ut", &top_prong, gr::HI, gr::LIGHT, gr::INK);
    let left = satin_shape("ul", &left_prong, gr::DEEP, gr::MID_DARK, gr::INK);
    let right = satin_shape("ur", &right_prong, gr::MID_DARK, gr::INK, gr::INK);
    let core = fill(&hub_top, gr::PAGE) + &fill(&hub_left, gr::BASE) + &fill(&hub_right, gr::DEEP);
    format!(
        r#"{shadow}<g transform="translate(32 32) scale(1.05) translate(-32 -32)">{core}{left}{right}{top}</g>"#
    )
}

fn arduino(palette: &Palette) -> String {
    let infinity = "M21.0 23.0C16.0 23.0 12.6 27.0 12.6 32.0C12.6 37.0 16.0 41.0 21.0 41.0C27.2 41.0 29.8 34.8 32.0 32.0C34.2 29.2 36.8 23.0 43.0 23.0C48.0 23.0 51.4 27.0 51.4 32.0C51.4 37.0 48.0 41.0 43.0 41.0C36.8 41.0 34.2 34.8 32.0 32.0C29.8 29.2 27.2 23.0 21.0 23.0Z";
    let base = medallion(
        "ar",
        &palette.teal.light,
        &palette.teal.deep,
        &palette.teal.ink,
    );
    let loop_path = line(infinity, &palette.teal.pale, 4.4, "round");
    let minus = fill(&rect(17.6, 30.8, 6.8, 2.4), gr::HI);
    let plus =
        fill(&rect(39.6, 30.8, 6.8, 2.4), gr::HI) + &fill(&rect(41.8, 28.6, 2.4, 6.8), gr::HI);
    base + &loop_path + &minus + &plus
}

fn wireshark(palette: &Palette) -> String {
    let fin = "M17.5 41.0C20.2 24.6 28.2 14.2 37.8 11.2C36.0 21.2 37.8 31.8 43.6 41.0Z";
    let wave = "M6.0 37.5C13.5 32.5 22.0 38.2 31.5 38.2C41.0 38.2 49.5 32.8 58.0 36.8V44.8C58.0 49.6 53.8 53.0 48.8 53.0H15.2C10.2 53.0 6.0 49.6 6.0 44.8Z";
    let foam = "M10.2 42.6C16.8 39.2 24.4 43.4 32.0 43.4C39.6 43.4 47.2 39.4 53.8 42.2";
    let shadow = ground_shadow("ws", 32.0, 54.6, 22.0, 1.9, 0.20);
    let dorsal = vgrad3("wf", &palette.slate.base, gr::MID_DARK, gr::INK)
        + &format!(r#"<path d="{fin}" fill="url(#wf)"/>"#)
        + &inner_top_rim("wf", fin, gr::HI, 0.36, 1.4, None)
        + &subtle_contour_stroke("wf", fin, gr::INK, 0.14, 0.32, 0.75, None);
    let ocean = satin_shape(
        "wo",
        wave,
        &palette.blue.light,
        &palette.blue.deep,
        &palette.blue.ink,
    );
    let crest = line(foam, &palette.teal.pale, 2.2, "round");
    shadow + &dorsal + &ocean + &crest
}
