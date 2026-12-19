//! Folders and places in Sculpted Satin (Recessed Ink): two-plane accent
//! folders with continuous corners, clipped contour-following top rims, and
//! closed-path recessed ink emblems centered on `(32, 37)`. The trash is
//! machined graphite. On the 24 grid emblems are set pixel by pixel in
//! recessed ink; at 16 px a place is its symbolic drawing in the accent.

mod emblems24;

use std::io;

use crate::{
    draw::{
        circ, fill_class, folded, ground_shadow, inner_top_rim, num, optical_play_triangle,
        rounded_star, rr, stop_color, subtle_contour_stroke, svg,
    },
    marks::{Ink, arc_band, capsule, circ_cw, gear, on_circle, rounded_poly},
    pixels,
    theme::Theme,
    tones::{Tones, class, graphite as gr},
};

const BACK_CLOSED: &str = "M11.5 10H22.2C25.4 10 26.8 14.8 30.4 14.8H52.5\
                           C56.4 14.8 59 17.2 59 21.2V46.5C59 51.2 56.2 54 51.5 54\
                           H12.5C7.8 54 5 51.2 5 46.5V16.5C5 12.5 7.6 10 11.5 10Z";
const BACK_OPEN: &str = "M13.5 10H23.2C26.2 10 27.6 14.5 31 14.5H50\
                         C53.5 14.5 56 17 56 20.5V45H8V16C8 12.5 10.5 10 13.5 10Z";
const FRONT_OPEN: &str = "M9.5 26.5H54.5C58.2 26.5 60.1 28.4 59.5 32.1\
                          L57.1 47.6C56.5 51.5 54.1 54 50.2 54H13.8\
                          C9.9 54 7.5 51.5 6.9 47.6L4.5 32.1C3.9 28.4 5.8 26.5 9.5 26.5Z";

const BACK24_CLOSED: &str = "M4.5 4H8.4C9.6 4 10.2 5.8 11.5 5.8H19.5\
                             C21 5.8 22 6.8 22 8.2V17.7C22 19.4 20.9 20.5 19.2 20.5\
                             H4.8C3.1 20.5 2 19.4 2 17.7V6.5C2 5 3 4 4.5 4Z";
const BACK24_OPEN: &str = "M5.2 4H8.8C9.9 4 10.5 5.6 11.7 5.6H18.8\
                           C20.1 5.6 21 6.5 21 7.8V17H3V6.2C3 4.9 3.9 4 5.2 4Z";
const FRONT24_OPEN: &str = "M3.6 10H20.4C21.8 10 22.5 10.7 22.3 12.1\
                            L21.4 18C21.2 19.5 20.2 20.5 18.8 20.5H5.2\
                            C3.8 20.5 2.8 19.5 2.6 18L1.7 12.1C1.5 10.7 2.2 10 3.6 10Z";

/// Names whose 16 px drawing is another's symbolic one.
const SYMBOLIC_ALIASES: [(&str, &str); 12] = [
    ("folder-drag-accept", "folder-open"),
    ("user-home-open", "folder-open"),
    ("folder-documents-open", "folder-open"),
    ("folder-download-open", "folder-open"),
    ("folder-music-open", "folder-open"),
    ("folder-pictures-open", "folder-open"),
    ("folder-publicshare-open", "folder-open"),
    ("folder-remote-open", "folder-open"),
    ("folder-templates-open", "folder-open"),
    ("folder-videos-open", "folder-open"),
    ("folder-private", "security-high"),
    ("bookmark-missing", "user-bookmarks"),
];

/// Open-folder state variants paired with the closed place whose emblem they carry.
const OPEN_VARIANTS: [(&str, &str); 9] = [
    ("user-home-open", "user-home"),
    ("folder-documents-open", "folder-documents"),
    ("folder-download-open", "folder-download"),
    ("folder-music-open", "folder-music"),
    ("folder-pictures-open", "folder-pictures"),
    ("folder-publicshare-open", "folder-publicshare"),
    ("folder-remote-open", "folder-remote"),
    ("folder-templates-open", "folder-templates"),
    ("folder-videos-open", "folder-videos"),
];

/// Symlink aliases linked across `scalable`, `24x24`, and `16x16`.
const LINKS: [(&str, &[&str]); 12] = [
    ("folder-pictures", &["folder-photo", "folder-images"]),
    ("folder-videos", &["folder-video", "folder-movies"]),
    ("folder-download", &["folder-downloads"]),
    ("user-home", &["folder-home"]),
    ("folder-music", &["folder-audio"]),
    ("folder-documents", &["folder-docs"]),
    ("folder-development", &["folder-build"]),
    ("folder-locked", &["folder-encrypted"]),
    ("folder-tar", &["folder-archive"]),
    ("folder-temp", &["folder-tmp"]),
    ("user-trash", &["emptytrash", "trashcan_empty"]),
    ("user-trash-full", &["trashcan_full"]),
];

const KEYHOLE: &str = "M32 37.9A1.75 1.75 0 0 1 32.85 41.18L32.85 43.0\
                       A0.85 0.85 0 0 1 31.15 43.0L31.15 41.18A1.75 1.75 0 0 1 32 37.9Z";

fn corner_dash(corner: (f64, f64), span: (f64, f64), width: f64) -> String {
    let (cx, cy) = corner;
    let (dx, dy) = span;
    let sx = width.copysign(dx);
    let sy = width.copysign(dy);
    rounded_poly(
        &[
            (cx, cy + dy),
            (cx, cy),
            (cx + dx, cy),
            (cx + dx, cy + sy),
            (cx + sx, cy + sy),
            (cx + sx, cy + dy),
        ],
        width * 0.46,
    )
}

#[expect(
    clippy::too_many_lines,
    reason = "one table of drawings reads best whole"
)]
pub fn emblems(ink: &Ink) -> Vec<(&'static str, String)> {
    let bookmark = ink.emblem(&rounded_poly(
        &[
            (25.0, 27.4),
            (39.0, 27.4),
            (39.0, 46.6),
            (32.0, 41.4),
            (25.0, 46.6),
        ],
        1.8,
    ));
    vec![
        (
            "folder-documents",
            ink.emblem(
                &(folded(24.5, 27.25, 15.0, 19.5, 2.6, 5.0)
                    + &rr(27.5, 34.25, 9.0, 1.8, 0.9)
                    + &rr(27.5, 38.25, 9.0, 1.8, 0.9)
                    + &rr(27.5, 42.25, 6.0, 1.8, 0.9)),
            ),
        ),
        (
            "folder-download",
            ink.emblem(
                &(String::from(
                    "M30.2 29A1.8 1.8 0 0 1 33.8 29V33.6H38.0C38.9 33.6 39.3 34.6 38.7 35.2\
                     L32.8 41.0C32.35 41.45 31.65 41.45 31.2 41.0L25.3 35.2\
                     C24.7 34.6 25.1 33.6 26.0 33.6H30.2Z",
                ) + &rr(23.5, 43.9, 17.0, 2.8, 1.4)),
            ),
        ),
        (
            "folder-pictures",
            ink.emblem(
                &(rr(22.0, 29.5, 20.0, 15.0, 3.0)
                    + &circ(36.4, 34.3, 1.9)
                    + "M24.6 42.1L28.8 37.0Q29.4 36.2 30.0 36.9L32.3 39.4Q32.8 39.9 33.3 39.4\
                       L34.9 37.9Q35.4 37.4 36.0 38.0L39.4 42.1Q39.7 42.4 39.2 42.4H25.0\
                       Q24.3 42.4 24.6 42.1Z"),
            ),
        ),
        (
            "folder-music",
            ink.emblem(
                "M28.1 30.5L38.5 28.5C39.3 28.4 40 29 40 29.8V40.5A3.2 2.6 -18 1 1 37.2 38.3\
                 V32.8L30.5 34.1V42.3A3.2 2.6 -18 1 1 27.7 40.1V31.7C27.7 31 27.8 30.6 28.1 30.5Z",
            ),
        ),
        (
            "folder-videos",
            ink.emblem(
                &(rr(22.0, 29.5, 20.0, 15.0, 3.2) + &optical_play_triangle(32.0, 37.0, 8.6, 1.3)),
            ),
        ),
        (
            "user-desktop",
            ink.emblem(&(rr(22.0, 28.6, 20.0, 13.4, 2.6) + &rr(26.5, 43.6, 11.0, 2.2, 1.1))),
        ),
        (
            "folder-templates",
            ink.emblem(
                &(folded(23.0, 32.2, 13.3, 14.3, 2.2, 4.0)
                    + &folded(25.6, 34.8, 8.1, 9.1, 0.85, 2.3)
                    + &corner_dash((27.0, 27.5), (3.6, 2.7), 2.6)
                    + &rr(32.6, 27.5, 2.8, 2.6, 1.3)
                    + &corner_dash((41.0, 27.5), (-3.6, 3.7), 2.6)
                    + &rr(38.4, 33.2, 2.6, 3.2, 1.3)
                    + &corner_dash((41.0, 42.1), (-2.7, -3.7), 2.6)),
            ),
        ),
        (
            "folder-publicshare",
            ink.emblem(
                &(circ(28.2, 32.5, 3.3)
                    + "M23.0 44.8H33.4C34.1 44.8 34.6 44.3 34.6 43.6C34.6 40.1 31.8 37.6 28.2 37.6\
                       C24.6 37.6 21.8 40.1 21.8 43.6C21.8 44.3 22.3 44.8 23.0 44.8Z"
                    + &circ(36.6, 31.8, 2.8)
                    + "M34.5 36.7C35.2 36.4 35.9 36.3 36.7 36.3C39.8 36.3 42.2 38.6 42.2 41.8\
                       C42.2 42.5 41.7 43.0 41.0 43.0H36.7C36.4 40.2 35.6 38.2 34.5 36.7Z"),
            ),
        ),
        (
            "user-home",
            ink.emblem(
                "M32 27.6L41.8 35.7C42.3 36.1 42 36.9 41.3 36.9H39.6V44.8\
                 C39.6 45.7 38.9 46.4 38 46.4H34.4V41C34.4 40.1 33.7 39.4 32.8 39.4\
                 H31.2C30.3 39.4 29.6 40.1 29.6 41V46.4H26C25.1 46.4 24.4 45.7 24.4 44.8\
                 V36.9H22.7C22 36.9 21.7 36.1 22.2 35.7L32 27.6Z",
            ),
        ),
        (
            "folder-applications",
            ink.emblem(
                &[(23.0, 28.0), (33.2, 28.0), (23.0, 38.2), (33.2, 38.2)]
                    .map(|(x, y)| rr(x, y, 7.8, 7.8, 2.4))
                    .concat(),
            ),
        ),
        (
            "folder-projects",
            ink.emblem(
                &(String::from(
                    "M24.8 31.6H27.4V30.1C27.4 28.6 28.6 27.5 30.2 27.5H33.8\
                     C35.4 27.5 36.6 28.6 36.6 30.1V31.6H39.2C40.9 31.6 42.0 32.7 42.0 34.4\
                     V36.4C42.0 37.3 41.3 38.0 40.4 38.0H34.6V37.2C34.6 36.5 34.0 36.0 33.3 36.0\
                     H30.7C30.0 36.0 29.4 36.5 29.4 37.2V38.0H23.6C22.7 38.0 22.0 37.3 22.0 36.4\
                     V34.4C22.0 32.7 23.1 31.6 24.8 31.6Z",
                ) + &rr(29.5, 29.5, 5.0, 2.2, 0.8)
                    + &rr(30.6, 37.2, 2.8, 3.2, 1.0)
                    + "M22.0 39.6H29.4V40.4C29.4 41.1 30.0 41.6 30.7 41.6H33.3\
                       C34.0 41.6 34.6 41.1 34.6 40.4V39.6H42.0V43.2C42.0 44.9 40.9 46.0 39.2 46.0\
                       H24.8C23.1 46.0 22.0 44.9 22.0 43.2Z"),
            ),
        ),
        (
            "folder-temp",
            ink.emblem(
                &(rr(24.0, 27.2, 16.0, 2.6, 1.3)
                    + &rr(24.0, 44.2, 16.0, 2.6, 1.3)
                    + "M25.8 31.4H38.2C38.2 34.5 35.1 35.8 33.1 37.0C35.1 38.2 38.2 39.5 38.2 42.6\
                       H25.8C25.8 39.5 28.9 38.2 30.9 37.0C28.9 35.8 25.8 34.5 25.8 31.4Z"),
            ),
        ),
        ("folder-bookmark", bookmark.clone()),
        ("user-bookmarks", bookmark),
        (
            "folder-favorites",
            ink.emblem(&rounded_star(32.0, 37.9, 9.7, 4.55, 1.25)),
        ),
        (
            "folder-backup",
            ink.emblem(
                &(rr(22.5, 38.2, 19.0, 7.8, 2.5)
                    + &circ(37.5, 42.1, 1.3)
                    + "M24.76 33.86A7.5 7.5 0 0 1 37.40 30.59L38.75 29.29\
                       Q39.15 28.90 39.22 29.45L39.78 34.40Q39.85 34.95 39.32 34.81\
                       L34.88 33.68Q34.35 33.55 34.75 33.16L35.60 32.33\
                       A5 5 0 0 0 27.17 34.51A1.25 1.25 0 0 1 24.76 33.86Z"),
            ),
        ),
        (
            "folder-recent",
            ink.emblem(
                &(circ(32.0, 37.0, 9.8)
                    + "M30.95 31.6A1.05 1.05 0 0 1 33.05 31.6V36.43L36.57 38.72\
                       A1.05 1.05 0 0 1 35.43 40.48L31.43 37.88Q30.95 37.57 30.95 36.95Z"),
            ),
        ),
        (
            "folder-books",
            ink.emblem(
                "M31.0 30.8C28.4 28.9 25.6 28.2 23.1 28.4C22.4 28.5 22.0 29.0 22.0 29.7V42.7\
                 C22.0 43.4 22.5 43.9 23.2 43.9C25.7 43.8 28.4 44.5 31.0 46.0Z\
                 M33.0 30.8C35.6 28.9 38.4 28.2 40.9 28.4C41.6 28.5 42.0 29.0 42.0 29.7V42.7\
                 C42.0 43.4 41.5 43.9 40.8 43.9C38.3 43.8 35.6 44.5 33.0 46.0Z",
            ),
        ),
        (
            "folder-camera",
            ink.emblem(
                &(String::from(
                    "M25.0 31.4H26.9L28.2 29.1C28.6 28.6 29.1 28.4 29.7 28.4H34.3\
                     C34.9 28.4 35.4 28.6 35.8 29.1L37.1 31.4H39.0C41.0 31.4 42.0 32.4 42.0 34.4\
                     V42.2C42.0 44.2 41.0 45.2 39.0 45.2H25.0C23.0 45.2 22.0 44.2 22.0 42.2\
                     V34.4C22.0 32.4 23.0 31.4 25.0 31.4Z",
                ) + &circ(32.0, 38.3, 4.5)
                    + &circ(32.0, 38.3, 2.3)),
            ),
        ),
        (
            "folder-cd",
            ink.emblem(
                &(circ(32.0, 37.0, 9.8)
                    + &circ(32.0, 37.0, 3.1)
                    + &arc_band(32.0, 37.0, 6.6, 1.6, 195.0, 255.0)),
            ),
        ),
        (
            "folder-cloud",
            ink.emblem(
                "M25.4 44.2H38.4A4.3 4.3 0 0 0 39 35.7A6.3 6.3 0 0 0 26.7 35.1\
                 A4.6 4.6 0 0 0 25.4 44.2Z",
            ),
        ),
        (
            "folder-code",
            ink.emblem(
                "M25.8 32.2C26.3 31.7 27.1 31.7 27.6 32.2C28.1 32.7 28.1 33.5 27.6 34.0\
                 L24.5 37L27.6 40.0C28.1 40.5 28.1 41.3 27.6 41.8C27.1 42.3 26.3 42.3 25.8 41.8\
                 L21.9 37.9C21.4 37.4 21.4 36.6 21.9 36.1Z\
                 M38.2 32.2C37.7 31.7 36.9 31.7 36.4 32.2C35.9 32.7 35.9 33.5 36.4 34.0\
                 L39.5 37L36.4 40.0C35.9 40.5 35.9 41.3 36.4 41.8C36.9 42.3 37.7 42.3 38.2 41.8\
                 L42.1 37.9C42.6 37.4 42.6 36.6 42.1 36.1Z\
                 M33.1 30.5C33.75 30.65 34.15 31.3 34.0 31.95L31.7 42.5\
                 C31.55 43.15 30.9 43.55 30.25 43.4C29.6 43.25 29.2 42.6 29.35 41.95\
                 L31.65 31.4C31.8 30.75 32.45 30.35 33.1 30.5Z",
            ),
        ),
        (
            "folder-development",
            ink.emblem(&gear(32.0, 37.0, 9.8, 7.2, 3.2)),
        ),
        (
            "folder-games",
            ink.emblem(
                &(rr(21.5, 30.7, 21.0, 12.6, 6.3)
                    + "M25.2 36.1h1.9v-1.9h1.8v1.9h1.9v1.8h-1.9v1.9h-1.8v-1.9h-1.9Z"
                    + &circ(35.3, 35.6, 1.35)
                    + &circ(38.1, 38.4, 1.35)),
            ),
        ),
        (
            "folder-git",
            // Clockwise unioned stems and commit nodes merge cleanly under nonzero fill.
            ink.emblem_nonzero(
                &(rr(25.7, 30.1, 2.6, 13.8, 1.3)
                    + "M35.7 32.1H38.3V34.2C38.3 39.0 33.8 40.0 28.3 41.6V39.0\
                       C32.7 37.8 35.7 36.9 35.7 34.2Z"
                    + &circ_cw(27.0, 30.1, 2.7)
                    + &circ_cw(27.0, 43.9, 2.7)
                    + &circ_cw(37.0, 32.1, 2.7)),
            ),
        ),
        (
            "folder-image-people",
            ink.emblem(
                &(rr(24.5, 27.25, 15.0, 19.5, 2.6)
                    + &circ(32.0, 34.0, 3.1)
                    + "M26.6 44.4C26.6 41.0 29.0 39.0 32.0 39.0C35.0 39.0 37.4 41.0 37.4 44.4Z"),
            ),
        ),
        (
            "folder-important",
            ink.emblem(
                &(rounded_poly(&[(32.0, 27.2), (42.0, 45.6), (22.0, 45.6)], 2.4)
                    + &rr(30.9, 33.4, 2.2, 6.4, 1.1)
                    + &circ(32.0, 42.3, 1.3)),
            ),
        ),
        (
            "folder-locked",
            ink.emblem(
                &(String::from(
                    "M27.1 35.2H27.2V32.4A4.8 4.8 0 0 1 36.8 32.4V35.2H36.9\
                     C38.9 35.2 39.5 35.8 39.5 37.8V43.8C39.5 45.8 38.9 46.4 36.9 46.4\
                     H27.1C25.1 46.4 24.5 45.8 24.5 43.8V37.8C24.5 35.8 25.1 35.2 27.1 35.2Z\
                     M29.6 35.2V32.4A2.4 2.4 0 0 1 34.4 32.4V35.2Z",
                ) + KEYHOLE),
            ),
        ),
        (
            "folder-unlocked",
            ink.emblem(
                &(String::from(
                    "M27.1 35.2H27.2V32.4A4.8 4.8 0 0 1 36.8 32.4A1.2 1.2 0 0 1 34.4 32.4\
                     A2.4 2.4 0 0 0 29.6 32.4V35.2H36.9\
                     C38.9 35.2 39.5 35.8 39.5 37.8V43.8C39.5 45.8 38.9 46.4 36.9 46.4\
                     H27.1C25.1 46.4 24.5 45.8 24.5 43.8V37.8C24.5 35.8 25.1 35.2 27.1 35.2Z",
                ) + KEYHOLE),
            ),
        ),
        (
            "folder-mail",
            ink.emblem(
                &(rr(22.0, 30.0, 20.0, 14.0, 2.8)
                    + "M24.74 31.48L32.0 36.88L39.26 31.48A0.9 0.9 0 0 1 40.34 32.92\
                       L32.54 38.72Q32.0 39.12 31.46 38.72L23.66 32.92\
                       A0.9 0.9 0 0 1 24.74 31.48Z"),
            ),
        ),
        (
            "folder-network",
            ink.emblem_nonzero(
                &(rr(28.5, 27.6, 7.0, 5.6, 1.6)
                    + &rr(22.0, 40.8, 7.0, 5.6, 1.6)
                    + &rr(35.0, 40.8, 7.0, 5.6, 1.6)
                    + &rr(30.9, 32.7, 2.2, 5.3, 0.5)
                    + "M24.4 41.3V37.6C24.4 36.5 25.3 35.8 26.4 35.8H37.6\
                       C38.7 35.8 39.6 36.5 39.6 37.6V41.3H37.4V38.0H26.6V41.3Z"),
            ),
        ),
        (
            "folder-notes",
            ink.emblem(
                &(rr(24.5, 27.5, 15.0, 19.0, 2.6)
                    + &circ(28.0, 31.2, 1.15)
                    + &circ(32.0, 31.2, 1.15)
                    + &circ(36.0, 31.2, 1.15)
                    + &rr(27.5, 36.0, 9.0, 1.8, 0.9)
                    + &rr(27.5, 40.2, 9.0, 1.8, 0.9)),
            ),
        ),
        (
            "folder-print",
            ink.emblem(
                &(rr(26.5, 27.4, 11.0, 3.8, 1.1)
                    + "M24.8 32.8H39.2C41.0 32.8 42.0 33.8 42.0 35.6V40.2\
                       C42.0 41.8 41.0 42.8 39.4 42.8H38.6V39.2C38.6 38.2 37.9 37.6 36.9 37.6\
                       H27.1C26.1 37.6 25.4 38.2 25.4 39.2V42.8H24.6C23.0 42.8 22.0 41.8 22.0 40.2\
                       V35.6C22.0 33.8 23.0 32.8 24.8 32.8Z"
                    + &rr(27.0, 39.2, 10.0, 7.4, 1.2)),
            ),
        ),
        (
            "folder-remote",
            ink.emblem(
                "M29.02 36.15A3.0 9.6 0 0 1 34.98 36.15Z\
                 M34.98 37.85A3.0 9.6 0 0 1 29.02 37.85Z\
                 M22.24 36.15A9.8 9.8 0 0 1 29.80 27.45Q27.3 30.8 27.2 36.15Z\
                 M34.20 27.45A9.8 9.8 0 0 1 41.76 36.15H36.8Q36.7 30.8 34.20 27.45Z\
                 M27.2 37.85Q27.3 43.2 29.80 46.55A9.8 9.8 0 0 1 22.24 37.85Z\
                 M41.76 37.85A9.8 9.8 0 0 1 34.20 46.55Q36.7 43.2 36.8 37.85Z",
            ),
        ),
        (
            "folder-root",
            ink.emblem_nonzero(
                &(capsule(28.8, 29.0, 26.8, 45.0, 2.8)
                    + &capsule(37.2, 29.0, 35.2, 45.0, 2.8)
                    + &rr(23.0, 32.1, 18.4, 2.8, 1.4)
                    + &rr(22.6, 39.1, 18.4, 2.8, 1.4)),
            ),
        ),
        (
            "folder-script",
            ink.emblem(
                &(rr(22.0, 29.5, 20.0, 15.0, 3.0)
                    + "M27.3 33.4C26.9 33.0 26.2 33.0 25.8 33.4C25.4 33.8 25.4 34.5 25.8 34.9\
                       L28.1 37.0L25.8 39.1C25.4 39.5 25.4 40.2 25.8 40.6C26.2 41.0 26.9 41.0 27.3 40.6\
                       L30.4 37.7C30.8 37.3 30.8 36.7 30.4 36.3Z"
                    + &rr(32.5, 39.2, 6.2, 2.0, 1.0)),
            ),
        ),
        (
            "folder-sound",
            ink.emblem(
                &(rounded_poly(
                    &[
                        (22.5, 33.8),
                        (26.4, 33.8),
                        (31.6, 29.0),
                        (31.6, 45.0),
                        (26.4, 40.2),
                        (22.5, 40.2),
                    ],
                    1.1,
                ) + &arc_band(31.8, 37.0, 4.8, 2.2, -42.0, 42.0)
                    + &arc_band(31.8, 37.0, 8.8, 2.2, -45.0, 45.0)),
            ),
        ),
        (
            "folder-sync",
            ink.emblem_nonzero(
                &(arc_band(32.0, 37.0, 7.6, 2.6, 195.0, 322.0)
                    + &rounded_poly(&[(39.8, 28.0), (40.0, 34.8), (33.5, 33.5)], 0.9)
                    + &arc_band(32.0, 37.0, 7.6, 2.6, 15.0, 142.0)
                    + &rounded_poly(&[(24.2, 46.0), (24.0, 39.2), (30.5, 40.5)], 0.9)),
            ),
        ),
        (
            "folder-tar",
            ink.emblem(
                &(rr(22.0, 28.4, 20.0, 4.8, 1.6)
                    + &rr(23.5, 34.8, 17.0, 10.8, 2.2)
                    + &rr(29.0, 38.0, 6.0, 2.0, 1.0)),
            ),
        ),
        (
            "folder-text",
            ink.emblem(
                "M24.6 28.0H39.4C40.4 28.0 41.0 28.6 41.0 29.6V30.2C41.0 31.2 40.4 31.8 39.4 31.8\
                 H33.9V44.4C33.9 45.4 33.3 46.0 32.3 46.0H31.7C30.7 46.0 30.1 45.4 30.1 44.4\
                 V31.8H24.6C23.6 31.8 23.0 31.2 23.0 30.2V29.6C23.0 28.6 23.6 28.0 24.6 28.0Z",
            ),
        ),
        (
            "folder-torrent",
            ink.emblem(
                &(rr(23.5, 28.2, 5.2, 3.2, 1.2)
                    + &rr(35.3, 28.2, 5.2, 3.2, 1.2)
                    + "M23.5 33.0H28.7V37.3A3.3 3.3 0 0 0 35.3 37.3V33.0H40.5V37.3\
                       A8.5 8.5 0 0 1 23.5 37.3Z"),
            ),
        ),
        (
            "folder-videocamera",
            ink.emblem(
                &(rr(22.0, 30.8, 14.2, 12.4, 2.8)
                    + &rounded_poly(
                        &[(37.4, 34.8), (42.0, 31.8), (42.0, 42.2), (37.4, 39.2)],
                        1.2,
                    )),
            ),
        ),
        (
            "folder-visiting",
            ink.emblem(
                &(rr(24.5, 27.5, 15.0, 19.0, 2.6)
                    + &rr(29.5, 29.9, 5.0, 1.8, 0.9)
                    + &circ(32.0, 36.8, 2.6)
                    + "M27.2 44.3C27.2 41.7 29.3 40.3 32.0 40.3C34.7 40.3 36.8 41.7 36.8 44.3Z"),
            ),
        ),
        (
            "folder-wifi",
            ink.emblem(
                &(circ(32.0, 42.4, 2.3)
                    + &arc_band(32.0, 42.4, 6.8, 2.4, 225.0, 315.0)
                    + &arc_band(32.0, 42.4, 11.8, 2.4, 225.0, 315.0)),
            ),
        ),
        (
            "folder-activities",
            ink.emblem(
                &(0..6)
                    .map(|dot| {
                        let (x, y) = on_circle(32.0, 37.0, 7.4, f64::from(dot) * 60.0);
                        circ(x, y, 2.4)
                    })
                    .collect::<String>(),
            ),
        ),
        (
            "folder-private",
            ink.emblem(
                "M31.0 27.6Q32.0 27.3 33.0 27.6L39.0 29.4Q40.0 29.7 40.0 30.8V36.2\
                 C40.0 41.2 36.8 44.6 32.7 46.4Q32.0 46.7 31.3 46.4\
                 C27.2 44.6 24.0 41.2 24.0 36.2V30.8Q24.0 29.7 25.0 29.4Z\
                 M32 33.0A2.1 2.1 0 0 1 33.05 36.92L33.05 39.15\
                 A1.05 1.05 0 0 1 30.95 39.15L30.95 36.92A2.1 2.1 0 0 1 32 33.0Z",
            ),
        ),
        (
            "bookmark-missing",
            ink.emblem(
                &(rounded_poly(&[(27.0, 27.4), (39.0, 27.4), (39.0, 39.4)], 1.5)
                    + &rounded_poly(
                        &[
                            (25.0, 28.6),
                            (39.0, 42.6),
                            (39.0, 46.6),
                            (32.0, 41.4),
                            (25.0, 46.6),
                        ],
                        1.5,
                    )),
            ),
        ),
    ]
}

fn folder_shell(tones: &Tones, back: &str, front: &str, sheets: &str, shadow_rx: f64) -> String {
    let deep_stop = stop_color(&tones.deep, Some(class::DEEP));
    let ink_stop = stop_color(&tones.ink, Some(class::INK));
    let light_stop = stop_color(&tones.light, Some(class::LIGHT));
    let defs = format!(
        r#"<defs><linearGradient id="fb" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" {deep_stop}/><stop offset="100%" {ink_stop}/></linearGradient><linearGradient id="fts" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" {light_stop} stop-opacity="0.52"/><stop offset="52%" {light_stop} stop-opacity="0"/></linearGradient><linearGradient id="fbs" x1="0" y1="0" x2="0" y2="1"><stop offset="58%" {deep_stop} stop-opacity="0"/><stop offset="100%" {deep_stop} stop-opacity="0.42"/></linearGradient><clipPath id="cb"><path d="{back}"/></clipPath><clipPath id="cf"><path d="{front}"/></clipPath></defs>"#,
    );
    let shadow = ground_shadow("f", 32.0, 54.8, shadow_rx, 2.0, 0.16);
    let back_fill = format!(r#"<path d="{back}" fill="url(#fb)"/>"#);
    let back_rim = inner_top_rim("b", back, &tones.light, 0.28, 1.5, Some(class::LIGHT));
    let crease = format!(
        r#"<g clip-path="url(#cb)"><path class="{}" d="{front}" fill="{}" opacity="0.22" transform="translate(0 -1.0)"/></g>"#,
        class::INK,
        tones.ink,
    );
    let front_fill = format!(
        r#"<g clip-path="url(#cf)">{}<path d="{front}" fill="url(#fts)"/><path d="{front}" fill="url(#fbs)"/></g>"#,
        fill_class(front, &tones.base, class::BASE),
    );
    let front_rim = inner_top_rim("f", front, &tones.pale, 0.34, 1.6, Some(class::PALE));
    let front_contour =
        subtle_contour_stroke("f", front, &tones.ink, 0.06, 0.24, 0.75, Some(class::INK));
    defs + &shadow
        + &back_fill
        + &back_rim
        + sheets
        + &crease
        + &front_fill
        + &front_rim
        + &front_contour
}

fn folder(tones: &Tones) -> String {
    let front = rr(5.0, 20.0, 54.0, 34.0, 8.0);
    folder_shell(tones, BACK_CLOSED, &front, "", 23.5)
}

fn open(tones: &Tones) -> String {
    let back_sheet = rr(12.8, 16.4, 36.4, 17.0, 3.2);
    let front_sheet = rr(11.2, 18.4, 41.6, 18.0, 3.5);
    let sheets = format!(
        r#"<path class="{}" d="{back_sheet}" fill="{}" transform="rotate(-2 31 25)"/>"#,
        class::FOLD,
        tones.fold,
    ) + &fill_class(&front_sheet, &tones.page, class::PAGE)
        + &subtle_contour_stroke(
            "s",
            &front_sheet,
            &tones.ink,
            0.08,
            0.14,
            0.65,
            Some(class::INK),
        );
    folder_shell(tones, BACK_OPEN, FRONT_OPEN, &sheets, 21.5)
}

fn folder24_shell(tones: &Tones, back: &str, front: &str, sheets: &str) -> String {
    let deep_stop = stop_color(&tones.deep, Some(class::DEEP));
    let ink_stop = stop_color(&tones.ink, Some(class::INK));
    let light_stop = stop_color(&tones.light, Some(class::LIGHT));
    let defs = format!(
        r#"<defs><linearGradient id="fb" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" {deep_stop}/><stop offset="100%" {ink_stop}/></linearGradient><linearGradient id="fts" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" {light_stop} stop-opacity="0.45"/><stop offset="55%" {light_stop} stop-opacity="0"/></linearGradient><linearGradient id="fbs" x1="0" y1="0" x2="0" y2="1"><stop offset="60%" {deep_stop} stop-opacity="0"/><stop offset="100%" {deep_stop} stop-opacity="0.3"/></linearGradient><clipPath id="cf"><path d="{front}"/></clipPath></defs>"#,
    );
    let back_fill = format!(r#"<path d="{back}" fill="url(#fb)"/>"#);
    let front_fill = format!(
        r#"<g clip-path="url(#cf)">{}<path d="{front}" fill="url(#fts)"/><path d="{front}" fill="url(#fbs)"/></g>"#,
        fill_class(front, &tones.base, class::BASE),
    );
    let front_rim = inner_top_rim("f", front, &tones.pale, 0.32, 0.9, Some(class::PALE));
    defs + &back_fill + sheets + &front_fill + &front_rim
}

fn folder24(tones: &Tones) -> String {
    let front = rr(2.0, 7.8, 20.0, 12.7, 3.0);
    folder24_shell(tones, BACK24_CLOSED, &front, "")
}

fn open24(tones: &Tones) -> String {
    let back_sheet = rr(4.8, 6.2, 13.6, 6.4, 1.2);
    let front_sheet = rr(4.2, 7.0, 15.6, 6.8, 1.3);
    let sheets = format!(
        r#"<path class="{}" d="{back_sheet}" fill="{}" transform="rotate(-2 11.6 9.4)"/>"#,
        class::FOLD,
        tones.fold,
    ) + &fill_class(&front_sheet, &tones.page, class::PAGE);
    folder24_shell(tones, BACK24_OPEN, FRONT24_OPEN, &sheets)
}

fn trash_defs() -> String {
    format!(
        r#"<defs><linearGradient id="tb" x1="0" y1="0" x2="1" y2="0"><stop offset="0%" stop-color="{base}"/><stop offset="30%" stop-color="{light}"/><stop offset="70%" stop-color="{base}"/><stop offset="100%" stop-color="{deep}"/></linearGradient><linearGradient id="tl" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="{base}"/><stop offset="100%" stop-color="{deep}"/></linearGradient></defs>"#,
        base = gr::BASE,
        light = gr::LIGHT,
        deep = gr::DEEP,
    )
}

fn trash_bin(full: bool) -> String {
    let top_y = if full { 20.5 } else { 18.0 };
    let top = num(top_y);
    let cast = num(top_y + 2.6);
    let flute_y = num(top_y + 7.0);
    let body_d = format!(
        "M15.6 {top}H48.4L46.1 53.2C45.9 55.5 44.1 57.2 41.8 57.2H22.2\
         C19.9 57.2 18.1 55.5 17.9 53.2Z"
    );
    let lid_d = rr(12.0, 12.2, 40.0, 6.2, 3.1);
    let shadow = ground_shadow("t", 32.0, 58.0, 17.0, 1.9, 0.18);
    let papers = if full {
        format!(
            r#"<g transform="translate(0 1.4)"><path d="M21 21L23.5 14.8L32 16.2L30.5 21.5Z" fill="{hi}" stroke="{base}" stroke-opacity="0.35" stroke-width="0.6"/><path d="M29.5 21L34.5 13.6L43.5 16.0L40.5 21.5Z" fill="{page}" stroke="{base}" stroke-opacity="0.35" stroke-width="0.6"/><path d="M36 21L41.5 15.8L46.5 18.8L44.5 21.5Z" fill="{light}"/></g>"#,
            hi = gr::HI,
            page = gr::PAGE,
            light = gr::LIGHT,
            base = gr::BASE,
        )
    } else {
        String::new()
    };
    let body = format!(
        r#"<path d="{body_d}" fill="url(#tb)"/><path d="M15.6 {top}H48.4L48.2 {cast}H15.8Z" fill="{ink}" opacity="0.18"/><g stroke="{ink}" stroke-opacity="0.32" stroke-width="2.2" stroke-linecap="round"><path d="M24.5 {flute_y}V51M32 {flute_y}V51M39.5 {flute_y}V51"/></g><g stroke="{page}" stroke-opacity="0.36" stroke-width="0.9" stroke-linecap="round"><path d="M25.3 {flute_y}V51M32.8 {flute_y}V51M40.3 {flute_y}V51"/></g>"#,
        ink = gr::INK,
        page = gr::PAGE,
    ) + &subtle_contour_stroke("tb", &body_d, gr::DEEP, 0.14, 0.36, 0.75, None);
    let lid_inner = format!(
        r#"<path d="M25 12.2V9.5C25 7.9 26.3 6.8 27.9 6.8H36.1C37.7 6.8 39 7.9 39 9.5V12.2" fill="none" stroke="{}" stroke-width="2.5" stroke-linecap="round"/><path d="{lid_d}" fill="url(#tl)"/>"#,
        gr::DEEP,
    ) + &inner_top_rim("tl", &lid_d, gr::HI, 0.42, 1.5, None);
    let lid = if full {
        format!(r#"<g transform="translate(0 2.0) rotate(-7 13 18)">{lid_inner}</g>"#)
    } else {
        lid_inner
    };
    trash_defs() + &shadow + &papers + &body + &lid
}

fn trash() -> String {
    trash_bin(false)
}

fn trash_full() -> String {
    trash_bin(true)
}

fn trash24_bin(full: bool) -> String {
    let top_y = if full { 8.0 } else { 7.0 };
    let top = num(top_y);
    let cast = num(top_y + 1.0);
    let flute_y = num(top_y + 2.8);
    let body_d = format!(
        "M6.0 {top}H18.0L17.1 20.0C17.0 20.9 16.3 21.5 15.4 21.5H8.6\
         C7.7 21.5 7.0 20.9 6.9 20.0Z"
    );
    let lid_d = rr(4.5, 4.8, 15.0, 2.6, 1.3);
    let papers = if full {
        format!(
            r#"<g><path d="M8.0 8.2L9.0 5.6L12.4 6.2L11.8 8.4Z" fill="{}"/><path d="M11.4 8.2L13.3 5.2L16.6 6.2L15.4 8.4Z" fill="{}"/></g>"#,
            gr::HI,
            gr::PAGE,
        )
    } else {
        String::new()
    };
    let body = format!(
        r#"<path d="{body_d}" fill="url(#tb)"/><path d="M6.0 {top}H18.0L17.9 {cast}H6.1Z" fill="{ink}" opacity="0.18"/><path d="M10 {flute_y}V19M14 {flute_y}V19" fill="none" stroke="{ink}" stroke-opacity="0.32" stroke-width="1.1" stroke-linecap="round"/><path d="M10.5 {flute_y}V19M14.5 {flute_y}V19" fill="none" stroke="{page}" stroke-opacity="0.32" stroke-width="0.5" stroke-linecap="round"/>"#,
        ink = gr::INK,
        page = gr::PAGE,
    );
    let lid_inner = format!(
        r#"<path d="M9.5 4.8V3.8C9.5 3.2 10.0 2.7 10.6 2.7H13.4C14.0 2.7 14.5 3.2 14.5 3.8V4.8" fill="none" stroke="{}" stroke-width="1.1" stroke-linecap="round"/><path d="{lid_d}" fill="url(#tl)"/>"#,
        gr::DEEP,
    ) + &inner_top_rim("tl", &lid_d, gr::HI, 0.42, 0.9, None);
    let lid = if full {
        format!(r#"<g transform="rotate(-10 4.8 7.2)">{lid_inner}</g>"#)
    } else {
        lid_inner
    };
    trash_defs() + &papers + &body + &lid
}

fn trash24() -> String {
    trash24_bin(false)
}

fn trash_full24() -> String {
    trash24_bin(true)
}

fn open_emblem(emblem: &str) -> String {
    // Open-flap emblems sit at (32, 40.5) at 0.85x scale; retagging the
    // gradient id keeps the closed-folder (32, 37) emblem-guide test scoped.
    let retagged = emblem
        .replace(r#"id="em""#, r#"id="emo""#)
        .replace("url(#em)", "url(#emo)");
    format!(r#"<g transform="translate(32 40.5) scale(0.85) translate(-32 -37)">{retagged}</g>"#)
}

fn emblem24(rows: &[&str], middle: (f64, f64), tones: &Tones) -> String {
    format!(
        r#"<g opacity="0.28" transform="translate(0 0.5)">{}</g>{}"#,
        pixels::set(rows, middle, &tones.pale, Some(class::PALE)),
        pixels::set(rows, middle, &tones.ink, Some(class::INK)),
    )
}

fn write_small16(theme: &Theme, tones: &Tones) -> io::Result<()> {
    for name in theme.names("scalable", "places")? {
        let drawn = SYMBOLIC_ALIASES
            .iter()
            .find(|(alias, _)| *alias == name)
            .map_or(name.as_str(), |(_, drawn)| drawn);
        let Some(tiny) = theme.symbolic(drawn)? else {
            panic!("{name} has no symbolic drawing");
        };
        let color = if name.starts_with("user-trash") {
            format!(r#"fill="{}""#, gr::BASE)
        } else {
            format!(r#"class="{}" fill="{}""#, class::BASE, tones.base)
        };
        theme.write(
            "16x16",
            "places",
            &name,
            &tiny.replace(r##"fill="#2e3436""##, &color),
        )?;
    }
    Ok(())
}

/// Writes every folder and place but the network ones, which are drawn as
/// devices.
pub fn write(theme: &Theme) -> io::Result<()> {
    let tones = Tones::of("teal");
    let ink = Ink::accent(&tones);
    for size in ["scalable", "24x24", "16x16"] {
        theme.clear_but(
            size,
            "places",
            &["network-server.svg", "network-workgroup.svg"],
        )?;
    }
    let place = |name: &str, large: &str, small: &str| -> io::Result<()> {
        theme.write("scalable", "places", name, &svg(large, 64))?;
        theme.write("24x24", "places", name, &svg(small, 24))
    };
    let closed_shell = folder(&tones);
    let open_shell = open(&tones);
    let closed24 = folder24(&tones);
    let open24_shell = open24(&tones);
    place("folder", &closed_shell, &closed24)?;
    place("folder-open", &open_shell, &open24_shell)?;
    place("folder-drag-accept", &open_shell, &open24_shell)?;
    for (name, emblem) in emblems(&ink) {
        let Some((_, rows)) = emblems24::EMBLEMS.iter().find(|(drawn, _)| *drawn == name) else {
            panic!("{name} has no 24 px emblem");
        };
        let small = format!("{closed24}{}", emblem24(rows, (12.0, 14.0), &tones));
        place(name, &format!("{closed_shell}{emblem}"), &small)?;
        if let Some((open_name, _)) = OPEN_VARIANTS.iter().find(|(_, base)| *base == name) {
            let open_large = format!("{open_shell}{}", open_emblem(&emblem));
            let open_small = format!("{open24_shell}{}", emblem24(rows, (12.0, 16.0), &tones));
            place(open_name, &open_large, &open_small)?;
        }
    }
    place("user-trash", &trash(), &trash24())?;
    place("user-trash-full", &trash_full(), &trash_full24())?;

    write_small16(theme, &tones)?;
    for size in ["scalable", "24x24", "16x16"] {
        for (target, names) in LINKS {
            for name in names {
                theme.link(size, "places", name, target)?;
            }
        }
    }
    theme.mirror("16x16", "places")?;
    theme.mirror("24x24", "places")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_place_has_an_emblem_at_both_sizes() {
        let ink = Ink::accent(&Tones::of("teal"));
        let drawn: Vec<&str> = emblems(&ink).iter().map(|(name, _)| *name).collect();
        for (name, _) in emblems24::EMBLEMS {
            assert!(drawn.contains(name), "{name} has no 64 px emblem");
        }
        assert_eq!(drawn.len(), emblems24::EMBLEMS.len());
    }

    #[test]
    fn open_variants_and_links_reference_drawn_places() {
        let ink = Ink::accent(&Tones::of("teal"));
        let drawn: Vec<&str> = emblems(&ink).iter().map(|(name, _)| *name).collect();
        for (open_name, base) in OPEN_VARIANTS {
            assert!(drawn.contains(&base), "{open_name} base {base} is missing");
            assert!(
                SYMBOLIC_ALIASES
                    .iter()
                    .any(|(alias, _)| *alias == open_name),
                "{open_name} has no symbolic alias"
            );
        }
        let sample = open_emblem(&ink.emblem(&rr(24.0, 29.0, 16.0, 16.0, 2.0)));
        assert!(sample.contains(r#"id="emo""#));
        assert!(sample.contains("url(#emo)"));
        assert!(!sample.contains(r#"id="em""#));
        assert!(!sample.contains("url(#em)"));

        let mut canonical = drawn;
        canonical.extend([
            "folder",
            "folder-open",
            "folder-drag-accept",
            "user-trash",
            "user-trash-full",
        ]);
        canonical.extend(OPEN_VARIANTS.iter().map(|(open_name, _)| *open_name));
        let mut seen = Vec::new();
        for (target, aliases) in LINKS {
            assert!(
                canonical.contains(&target),
                "link target {target} is not a canonical place"
            );
            for alias in aliases {
                assert!(
                    !canonical.contains(alias),
                    "link alias {alias} collides with a canonical place"
                );
                assert!(!seen.contains(alias), "duplicate link alias {alias}");
                seen.push(*alias);
            }
        }
    }
}
