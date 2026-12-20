//! File types: a tinted sheet with a curled corner fold and overhead satin
//! lighting, a type mark centered on `(32, 37.5)` across a 26 px span; on the
//! 24 grid a two-plane sheet with pixel marks, at 16 px whole-pixel drawings.

use std::io;

use crate::{
    draw::{
        circ, fill, fill_with, float, folded, ground_shadow, inner_top_rim, involute_gear, line,
        num, optical_play_triangle, pdf_trefoil, rect, rounded, rr, subtle_contour_stroke, svg,
    },
    marks::rounded_poly,
    pixels,
    theme::Theme,
    tones::{Tones, graphite as gr},
};

const TYPES: [(&str, &str, &str); 52] = [
    ("text", "text-x-generic", "slate"),
    ("blank", "application-x-generic", "slate"),
    ("document", "x-office-document", "blue"),
    ("spreadsheet", "x-office-spreadsheet", "green"),
    ("presentation", "x-office-presentation", "orange"),
    ("pdf", "application-pdf", "pink"),
    ("image", "image-x-generic", "violet"),
    ("audio", "audio-x-generic", "pink"),
    ("video", "video-x-generic", "violet"),
    ("archive", "package-x-generic", "amber"),
    ("code", "text-x-script", "blue"),
    ("font", "font-x-generic", "slate"),
    ("executable", "application-x-executable", "slate"),
    ("calendar", "x-office-calendar", "orange"),
    ("contacts", "x-office-address-book", "amber"),
    ("drawing", "x-office-drawing", "violet"),
    ("library", "application-x-sharedlib", "slate"),
    ("firmware", "application-x-firmware", "green"),
    ("certificate", "application-certificate", "amber"),
    ("symlink", "inode-symlink", "slate"),
    ("model", "model-x-generic", "teal"),
    ("rpm", "application-x-rpm", "blue"),
    ("deb", "application-x-deb", "pink"),
    ("flatpak", "application-vnd.flatpak", "teal"),
    ("appimage", "application-x-iso9660-appimage", "blue"),
    ("iso", "application-x-cd-image", "slate"),
    ("apk", "application-vnd.android.package-archive", "green"),
    ("jar", "application-x-java-archive", "orange"),
    ("exe", "application-x-ms-dos-executable", "blue"),
    ("json", "application-json", "amber"),
    ("yaml", "application-yaml", "violet"),
    ("xml", "application-xml", "orange"),
    ("markdown", "text-x-markdown", "blue"),
    ("database", "application-vnd.sqlite3", "teal"),
    ("patch", "text-x-patch", "green"),
    ("log", "text-x-log", "slate"),
    ("systemd", "text-x-systemd-unit", "teal"),
    ("tex", "text-x-tex", "violet"),
    ("po", "text-x-po", "teal"),
    ("hex", "text-x-hex", "slate"),
    ("ebook", "application-epub+zip", "green"),
    ("comic", "application-vnd.comicbook+zip", "orange"),
    ("subtitle", "application-x-subrip", "violet"),
    ("playlist", "audio-x-mpegurl", "pink"),
    ("pgp-key", "application-pgp-keys", "amber"),
    ("pgp-encrypted", "application-pgp-encrypted", "pink"),
    ("svg", "image-svg+xml", "violet"),
    ("torrent", "application-x-bittorrent", "blue"),
    ("vm-disk", "application-x-qemu-disk", "slate"),
    (
        "odf-db",
        "application-vnd.oasis.opendocument.database",
        "violet",
    ),
    (
        "formula",
        "application-vnd.oasis.opendocument.formula",
        "blue",
    ),
    ("desktop", "application-x-desktop", "teal"),
];

const TEMPLATES: [&str; 4] = ["document", "spreadsheet", "presentation", "drawing"];

const LINKS: [(&str, &[&str]); 37] = [
    (
        "text-x-script",
        &[
            "text-x-csrc",
            "text-x-chdr",
            "text-x-c++src",
            "text-x-c++hdr",
            "text-x-objcsrc",
            "text-x-objc++src",
            "text-rust",
            "text-x-python",
            "text-x-python3",
            "application-x-shellscript",
            "text-x-java",
            "text-x-go",
            "application-javascript",
            "application-typescript",
            "text-css",
            "text-html",
            "text-x-makefile",
            "text-x-csharp",
            "text-x-kotlin",
            "text-x-scala",
            "text-x-vala",
            "text-x-lua",
            "application-x-ruby",
            "application-x-perl",
            "application-x-php",
            "text-x-meson",
            "text-x-cmake",
            "text-x-qml",
            "application-vnd.dart",
            "text-x-haskell",
            "text-x-fortran",
            "text-x-zig",
            "text-x-elixir",
            "text-x-ocaml",
            "text-x-nim",
            "text-x-julia",
            "text-x-r",
            "text-x-dart",
            "text-x-vue",
            "text-x-scss",
            "text-x-sass",
            "text-x-javascript",
            "text-javascript",
            "application-x-awk",
            "text-x-pkgbuild",
            "text-x-justfile",
            "text-x-toml",
            "application-toml",
        ],
    ),
    (
        "text-x-generic",
        &[
            "text-plain",
            "text-x-readme",
            "text-x-copying",
            "text-x-changelog",
            "text-x-authors",
        ],
    ),
    ("application-x-generic", &["text-x-preview"]),
    (
        "package-x-generic",
        &[
            "application-zip",
            "application-x-zip",
            "application-x-tar",
            "application-x-compressed-tar",
            "application-x-xz-compressed-tar",
            "application-x-bzip-compressed-tar",
            "application-x-bzip2-compressed-tar",
            "application-x-zstd-compressed-tar",
            "application-x-lzma-compressed-tar",
            "application-gzip",
            "application-x-gzip",
            "application-x-bzip",
            "application-x-bzip2",
            "application-x-xz",
            "application-zstd",
            "application-x-7z-compressed",
            "application-vnd.rar",
            "application-x-rar",
            "application-x-archive",
            "application-x-cpio",
            "application-x-cab",
            "application-x-addon",
            "x-package-repository",
        ],
    ),
    (
        "x-office-document",
        &[
            "application-msword",
            "application-rtf",
            "text-rtf",
            "text-enriched",
            "application-vnd.oasis.opendocument.text",
            "application-vnd.openxmlformats-officedocument.wordprocessingml.document",
            "application-vnd.wordperfect",
        ],
    ),
    (
        "x-office-spreadsheet",
        &[
            "application-vnd.ms-excel",
            "application-vnd.oasis.opendocument.spreadsheet",
            "application-vnd.openxmlformats-officedocument.spreadsheetml.sheet",
            "text-csv",
            "text-x-csv",
            "text-tab-separated-values",
        ],
    ),
    (
        "x-office-presentation",
        &[
            "application-vnd.ms-powerpoint",
            "application-vnd.oasis.opendocument.presentation",
            "application-vnd.openxmlformats-officedocument.presentationml.presentation",
        ],
    ),
    ("x-office-calendar", &["text-calendar", "text-vcalendar"]),
    ("x-office-address-book", &["x-office-addressbook"]),
    (
        "audio-x-generic",
        &[
            "audio-mpeg",
            "audio-mp3",
            "audio-flac",
            "audio-x-flac",
            "audio-ogg",
            "audio-x-vorbis+ogg",
            "audio-mp4",
            "audio-x-wav",
            "audio-aac",
            "audio-x-opus+ogg",
            "application-ogg",
            "audio-x-matroska",
        ],
    ),
    (
        "video-x-generic",
        &[
            "video-mp4",
            "video-webm",
            "video-x-matroska",
            "application-x-matroska",
            "video-mpeg",
            "video-quicktime",
            "video-x-msvideo",
            "video-ogg",
        ],
    ),
    (
        "image-x-generic",
        &[
            "image-png",
            "image-jpeg",
            "image-gif",
            "image-webp",
            "image-bmp",
            "image-tiff",
            "image-x-ico",
            "image-vnd.microsoft.icon",
            "image-avif",
            "image-heif",
            "image-x-xcf",
            "application-x-krita",
        ],
    ),
    (
        "font-x-generic",
        &[
            "application-x-font-ttf",
            "application-x-font-otf",
            "application-font-woff",
            "font-ttf",
            "font-otf",
            "font-woff",
            "font-woff2",
        ],
    ),
    (
        "application-certificate",
        &[
            "application-pkix-cert",
            "application-x-x509-ca-cert",
            "application-x-pkcs12",
            "application-pkcs12",
        ],
    ),
    (
        "model-x-generic",
        &[
            "model",
            "model-stl",
            "model-gltf+json",
            "model-gltf-binary",
            "application-x-blender",
        ],
    ),
    (
        "application-x-deb",
        &["application-vnd.debian.binary-package"],
    ),
    (
        "application-vnd.flatpak",
        &[
            "application-vnd.flatpak.ref",
            "application-vnd.flatpak.repo",
        ],
    ),
    (
        "application-x-iso9660-appimage",
        &["application-vnd.appimage"],
    ),
    (
        "application-x-cd-image",
        &[
            "application-x-iso",
            "application-vnd.efi.iso",
            "application-vnd.efi.img",
            "application-x-raw-disk-image",
            "application-x-apple-diskimage",
            "application-vnd.squashfs",
        ],
    ),
    ("application-x-java-archive", &["application-x-jar"]),
    ("application-yaml", &["text-x-yaml", "application-x-yaml"]),
    (
        "application-xml",
        &[
            "text-xml",
            "application-rss+xml",
            "application-atom+xml",
            "application-xslt+xml",
        ],
    ),
    ("text-x-markdown", &["text-markdown"]),
    (
        "application-vnd.sqlite3",
        &[
            "application-x-sqlite3",
            "application-x-sqlite2",
            "application-sql",
            "text-x-sql",
        ],
    ),
    ("text-x-patch", &["application-x-patch", "text-x-diff"]),
    ("text-x-tex", &["text-x-bibtex"]),
    ("text-x-po", &["text-x-gettext-translation"]),
    (
        "text-x-hex",
        &["application-vnd.tcpdump.pcap", "application-x-pcapng"],
    ),
    (
        "application-epub+zip",
        &["application-x-mobipocket-ebook", "image-vnd.djvu"],
    ),
    (
        "application-vnd.comicbook+zip",
        &[
            "application-x-cbz",
            "application-x-cbr",
            "application-x-cb7",
        ],
    ),
    (
        "application-x-subrip",
        &["application-x-srt", "text-x-ssa", "text-x-subviewer"],
    ),
    (
        "audio-x-mpegurl",
        &["audio-x-scpls", "application-xspf+xml"],
    ),
    (
        "application-pgp-keys",
        &[
            "application-pgp",
            "application-pgp-signature",
            "application-x-pem-file",
            "application-x-pem-key",
        ],
    ),
    (
        "application-pgp-encrypted",
        &[
            "application-x-keepassxc",
            "application-x-keepass2",
            "multipart-encrypted",
        ],
    ),
    (
        "image-svg+xml",
        &["image-x-svg+xml", "application-illustrator"],
    ),
    (
        "application-x-qemu-disk",
        &[
            "application-x-vmdk-disk",
            "application-x-virtualbox-vdi",
            "application-x-virtualbox-ova",
        ],
    ),
    ("../places/folder", &["inode-directory"]),
];

struct SheetPalette<'a> {
    pale: &'a str,
    page: &'a str,
    fold: &'a str,
    deep: &'a str,
    ink: &'a str,
}

impl<'a> SheetPalette<'a> {
    fn from_tones(sheet: &'a Tones, mark: &'a Tones) -> Self {
        Self {
            pale: &sheet.pale,
            page: &sheet.page,
            fold: &mark.fold,
            deep: &mark.deep,
            ink: &mark.ink,
        }
    }

    const GRAPHITE: Self = Self {
        pale: gr::HI,
        page: gr::PAGE,
        fold: gr::LIGHT,
        deep: gr::DEEP,
        ink: gr::INK,
    };
}

fn sheet64(palette: &SheetPalette<'_>, content: &str, dashed: bool) -> String {
    let SheetPalette {
        pale,
        page,
        fold,
        deep,
        ink,
    } = *palette;
    let sheet = folded(12.0, 6.0, 40.0, 52.0, 6.5, 13.0);
    let fold_path = "M39 5.5L52.5 19H43.2C39.91 19 39 18.09 39 14.8Z";
    let curl = "M39 14.8H47.8L52 19V23.6H43.4C39.6 23.6 39 20.6 39 16.2Z";
    let crease = "M39 6V14.8C39 18.09 39.91 19 43.2 19H52";
    let shadow = ground_shadow("m", 32.0, 58.6, 17.5, 1.8, 0.16);
    let rim = inner_top_rim("m", &sheet, "#ffffff", 0.50, 1.5, None);
    let contour = subtle_contour_stroke("m", &sheet, deep, 0.14, 0.28, 0.8, None);
    let dash = if dashed {
        let inset = folded(12.75, 6.75, 38.5, 50.5, 5.75, 12.5);
        format!(
            r#"<path d="{inset}" fill="none" stroke="{fold}" stroke-width="1.5" stroke-dasharray="3.2 2.2"/>"#
        )
    } else {
        String::new()
    };
    format!(
        r#"<defs><linearGradient id="ms" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="{pale}"/><stop offset="100%" stop-color="{page}"/></linearGradient><linearGradient id="mf" x1="0" y1="1" x2="1" y2="0"><stop offset="0%" stop-color="{fold}"/><stop offset="85%" stop-color="{page}"/></linearGradient><linearGradient id="mcs" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="{ink}" stop-opacity="0.14"/><stop offset="45%" stop-color="{ink}" stop-opacity="0.13"/><stop offset="100%" stop-color="{ink}" stop-opacity="0"/></linearGradient><clipPath id="mcp"><path d="{sheet}"/></clipPath></defs>{shadow}<g clip-path="url(#mcp)"><path d="{sheet}" fill="url(#ms)"/>{content}{rim}{dash}<path d="{curl}" fill="url(#mcs)"/><path d="{fold_path}" fill="url(#mf)"/><path d="{crease}" fill="none" stroke="{deep}" stroke-opacity="0.10" stroke-width="0.65" stroke-linejoin="round"/></g>{contour}"#
    )
}

fn sheet24(palette: &SheetPalette<'_>, content: &str, dashed: bool) -> String {
    let SheetPalette {
        pale,
        page,
        fold,
        deep,
        ..
    } = *palette;
    let sheet = folded(4.5, 2.5, 15.0, 19.0, 2.4, 4.8);
    let fold_path = "M14.7 2.1L19.9 7.3H16.2C15.0 7.3 14.7 7.0 14.7 5.8Z";
    let rim = inner_top_rim("m2", &sheet, "#ffffff", 0.42, 0.9, None);
    let contour = subtle_contour_stroke("m2", &sheet, deep, 0.12, 0.24, 0.5, None);
    let dash = if dashed {
        let inset = folded(5.0, 3.0, 14.0, 18.0, 1.9, 4.4);
        format!(
            r#"<path d="{inset}" fill="none" stroke="{fold}" stroke-width="1" stroke-dasharray="2 1.3"/>"#
        )
    } else {
        String::new()
    };
    format!(
        r#"<defs><linearGradient id="ms2" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="{pale}"/><stop offset="100%" stop-color="{page}"/></linearGradient><clipPath id="mcp2"><path d="{sheet}"/></clipPath></defs><g clip-path="url(#mcp2)"><path d="{sheet}" fill="url(#ms2)"/>{content}{rim}{dash}<path d="{fold_path}" fill="{fold}"/></g>{contour}"#
    )
}

fn sheet16(page: &str, fold: &str) -> String {
    format!(
        r#"<path d="M4.5 1.5H9.5L12.5 4.5V13.5a1 1 0 0 1-1 1H4.5a1 1 0 0 1-1-1V2.5a1 1 0 0 1 1-1Z" fill="{page}"/><path d="M9.5 1.5V4.5H12.5Z" fill="{fold}"/>"#
    )
}

fn text_lines(lines: &[(f64, f64, &str)], ink: &str) -> String {
    lines
        .iter()
        .map(|&(y, w, opacity)| {
            let extra = format!(r#" opacity="{opacity}""#);
            fill_with(&rr(19.0, y, w, 2.4, 1.2), ink, &extra)
        })
        .collect()
}

fn mark_text(tones: &Tones) -> String {
    text_lines(
        &[
            (27.5, 26.0, "0.58"),
            (33.3, 26.0, "0.52"),
            (39.1, 26.0, "0.48"),
            (44.9, 16.5, "0.38"),
        ],
        &tones.ink,
    )
}

fn mark_document(tones: &Tones) -> String {
    let lines = text_lines(
        &[
            (31.5, 26.0, "0.60"),
            (36.9, 26.0, "0.50"),
            (42.3, 26.0, "0.50"),
            (47.7, 16.0, "0.38"),
        ],
        &tones.ink,
    );
    fill(&rr(19.0, 24.5, 13.5, 3.2, 1.6), &tones.base) + &lines
}

fn mark_pdf(tones: &Tones) -> String {
    let base = &tones.base;
    let ink = &tones.ink;
    let curve = pdf_trefoil(32.0, 37.5, 3.5, 6.2);
    format!(
        r#"<defs><linearGradient id="pdfk" x1="0" y1="0" x2="1" y2="1"><stop offset="0%" stop-color="{base}"/><stop offset="100%" stop-color="{ink}"/></linearGradient></defs><path d="{curve}" fill="none" stroke="url(#pdfk)" stroke-width="2.4" stroke-linejoin="round"/>"#
    )
}

fn mark_spreadsheet(tones: &Tones) -> String {
    let rows = [33.4, 39.0, 44.6]
        .map(|y| {
            fill_with(
                &rr(19.0, y, 9.5, 3.8, 1.4),
                &tones.deep,
                r#" opacity="0.55""#,
            ) + &fill_with(
                &rr(30.5, y, 14.5, 3.8, 1.4),
                &tones.base,
                r#" opacity="0.28""#,
            )
        })
        .concat();
    fill(&rr(19.0, 26.4, 26.0, 4.8, 2.0), &tones.base) + &rows
}

fn mark_presentation(tones: &Tones) -> String {
    let bars = [(23.5, 36.0, 5.2), (30.1, 33.0, 8.2), (36.7, 30.5, 10.7)]
        .map(|(x, y, h)| fill(&rr(x, y, 3.8, h, 1.3), &tones.pale))
        .concat();
    fill(&rr(19.0, 27.5, 26.0, 17.0, 3.8), &tones.base)
        + &bars
        + &line("M32 44.5V47.8M27 47.8H37", &tones.deep, 2.2, "round")
}

fn mark_image(tones: &Tones) -> String {
    let light = &tones.light;
    let base = &tones.base;
    let deep = &tones.deep;
    let ink = &tones.ink;
    let sun = Tones::app("amber").pale;
    let frame = rr(19.0, 26.5, 26.0, 22.0, 4.5);
    format!(
        r#"<defs><linearGradient id="sky" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="{light}"/><stop offset="100%" stop-color="{base}"/></linearGradient><clipPath id="cimg"><path d="{frame}"/></clipPath></defs><g clip-path="url(#cimg)"><path d="{frame}" fill="url(#sky)"/><circle cx="38.2" cy="32.5" r="2.7" fill="{sun}"/><path d="M17 49L27.5 36.8L36.5 47L40 42.2L47 49Z" fill="{deep}"/><path d="M29.5 49L39 39.5L47.5 49Z" fill="{ink}" opacity="0.65"/></g>"#
    )
}

fn mark_audio(tones: &Tones) -> String {
    let base = &tones.base;
    let deep = &tones.deep;
    let pale = &tones.pale;
    format!(
        r#"<defs><linearGradient id="adisc" x1="0" y1="0" x2="1" y2="1"><stop offset="0%" stop-color="{base}"/><stop offset="100%" stop-color="{deep}"/></linearGradient></defs><circle cx="32" cy="37.5" r="11.8" fill="url(#adisc)"/><circle cx="32" cy="37.5" r="9.2" fill="none" stroke="{pale}" stroke-opacity="0.22" stroke-width="0.8"/><path d="M29.4 32.8L36.7 31.4C37.3 31.3 37.7 31.7 37.7 32.3V40.2A2.3 1.9 -16 1 1 35.6 38.6V34.5L31 35.4V41.6A2.3 1.9 -16 1 1 28.9 40V33.6C28.9 33.1 29.1 32.9 29.4 32.8Z" fill="{pale}"/>"#
    )
}

fn mark_video(tones: &Tones) -> String {
    let base = &tones.base;
    let ink = &tones.ink;
    let pale = &tones.pale;
    let card = rr(19.0, 27.5, 26.0, 20.0, 4.8);
    let play = optical_play_triangle(32.0, 37.5, 10.2, 1.5);
    format!(
        r#"<defs><linearGradient id="vid" x1="0" y1="0" x2="1" y2="1"><stop offset="0%" stop-color="{base}"/><stop offset="100%" stop-color="{ink}"/></linearGradient></defs><path d="{card}" fill="url(#vid)"/><path d="{play}" fill="{pale}"/>"#
    )
}

fn mark_archive(tones: &Tones) -> String {
    let teeth: String = [8.0, 12.0, 16.0, 20.0, 24.0, 28.0]
        .into_iter()
        .enumerate()
        .map(|(idx, y)| {
            let x = if idx.is_multiple_of(2) { 29.0 } else { 32.4 };
            rr(x, y, 2.6, 2.2, 0.6)
        })
        .collect();
    let pull_tab = rr(27.5, 38.6, 9.0, 10.6, 3.0) + &rr(30.0, 43.0, 4.0, 3.6, 1.2);
    fill_with(
        &rect(28.6, 6.0, 6.8, 27.5),
        &tones.fold,
        r#" opacity="0.52""#,
    ) + &fill(&teeth, &tones.deep)
        + &fill(&rr(28.2, 32.5, 7.6, 5.2, 1.8), &tones.ink)
        + &fill_with(
            &rr(30.6, 34.2, 2.8, 1.8, 0.9),
            &tones.pale,
            r#" opacity="0.7""#,
        )
        + &fill_with(&pull_tab, &tones.deep, r#" fill-rule="evenodd""#)
}

fn mark_calendar(tones: &Tones) -> String {
    let base = &tones.base;
    let deep = &tones.deep;
    let fold = &tones.fold;
    let card = rr(20.0, 28.2, 24.0, 20.3, 4.0);
    let header = rect(20.0, 28.2, 24.0, 6.2);
    let cells = [
        (23.0, 36.8, deep.as_str(), r#" opacity="0.65""#),
        (29.8, 36.8, deep.as_str(), r#" opacity="0.65""#),
        (36.6, 36.8, base.as_str(), ""),
        (23.0, 42.2, deep.as_str(), r#" opacity="0.65""#),
        (29.8, 42.2, deep.as_str(), r#" opacity="0.65""#),
        (36.6, 42.2, base.as_str(), r#" opacity="0.32""#),
    ]
    .map(|(x, y, color, extra)| fill_with(&rr(x, y, 4.4, 3.8, 1.2), color, extra))
    .concat();
    let pins = fill(&rr(25.4, 25.8, 2.6, 5.0, 1.3), &tones.ink)
        + &fill(&rr(36.0, 25.8, 2.6, 5.0, 1.3), &tones.ink);
    format!(
        r#"<defs><linearGradient id="calh" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="{base}"/><stop offset="100%" stop-color="{deep}"/></linearGradient><clipPath id="ccal"><path d="{card}"/></clipPath></defs><g clip-path="url(#ccal)"><path d="{card}" fill="{fold}" opacity="0.72"/><path d="{header}" fill="url(#calh)"/></g>{cells}{pins}"#
    )
}

fn mark_contacts(tones: &Tones) -> String {
    let base = &tones.base;
    let deep = &tones.deep;
    let pale = &tones.pale;
    let card = rr(19.0, 28.0, 26.0, 19.0, 4.4);
    let shoulders = "M21.8 42.8C21.8 39.7 23.9 38.2 26.6 38.2C29.3 38.2 31.4 39.7 31.4 42.8C31.4 43.3 31.0 43.7 30.5 43.7H22.7C22.2 43.7 21.8 43.3 21.8 42.8Z";
    let bars = fill(&rr(33.4, 33.4, 8.4, 2.4, 1.2), pale)
        + &fill_with(&rr(33.4, 37.6, 6.4, 2.2, 1.1), pale, r#" opacity="0.65""#)
        + &fill_with(&rr(33.4, 41.4, 4.8, 2.0, 1.0), pale, r#" opacity="0.40""#);
    format!(
        r#"<defs><linearGradient id="cnt" x1="0" y1="0" x2="1" y2="1"><stop offset="0%" stop-color="{base}"/><stop offset="100%" stop-color="{deep}"/></linearGradient></defs><path d="{card}" fill="url(#cnt)"/><circle cx="26.6" cy="34.6" r="2.8" fill="{pale}"/>{}{bars}"#,
        fill(shoulders, pale)
    )
}

fn mark_drawing(tones: &Tones) -> String {
    let base = &tones.base;
    let ink = &tones.ink;
    let pale = &tones.pale;
    let handles = line("M22 44.5V31.8M42 30.5V43.2", &tones.light, 1.6, "round")
        + &format!(
            r#"<circle cx="22" cy="31.8" r="2.3" fill="{base}"/><circle cx="22" cy="31.8" r="1" fill="{pale}"/><circle cx="42" cy="43.2" r="2.3" fill="{base}"/><circle cx="42" cy="43.2" r="1" fill="{pale}"/>"#
        );
    let anchors = fill(&rr(19.0, 41.5, 6.0, 6.0, 1.8), ink)
        + &fill(&rr(20.6, 43.1, 2.8, 2.8, 0.8), pale)
        + &fill(&rr(39.0, 27.5, 6.0, 6.0, 1.8), ink)
        + &fill(&rr(40.6, 29.1, 2.8, 2.8, 0.8), pale);
    format!(
        r#"<defs><linearGradient id="drw" x1="0" y1="0" x2="1" y2="1"><stop offset="0%" stop-color="{base}"/><stop offset="100%" stop-color="{ink}"/></linearGradient></defs>{handles}<path d="M22 44.5C22 32.5 42 42.5 42 30.5" fill="none" stroke="url(#drw)" stroke-width="2.8" stroke-linecap="round"/>{anchors}"#
    )
}

fn mark_library(tones: &Tones, sheet_page: &str) -> String {
    let left = rr(21.2, 33.4, 13.2, 8.2, 4.1);
    let right = rr(29.6, 33.4, 13.2, 8.2, 4.1);
    let crossing = rect(29.0, 30.5, 6.0, 5.5);
    format!(
        r#"<defs><clipPath id="clib"><path d="{crossing}"/></clipPath></defs><g transform="rotate(-40 32 37.5)">{}{}<g clip-path="url(#clib)">{}{}</g></g>"#,
        line(&left, &tones.base, 2.8, "round"),
        line(&right, &tones.ink, 2.8, "round"),
        line(&left, sheet_page, 4.6, "round"),
        line(&left, &tones.base, 2.8, "round")
    )
}

fn mark_firmware(tones: &Tones) -> String {
    let base = &tones.base;
    let ink = &tones.ink;
    let pale = &tones.pale;
    let vertical_pins = [26.8, 31.0, 35.2]
        .map(|x| rr(x, 25.8, 2.0, 4.2, 0.8) + &rr(x, 45.0, 2.0, 4.2, 0.8))
        .concat();
    let side_pins = [32.3, 36.5, 40.7]
        .map(|y| rr(20.3, y, 4.2, 2.0, 0.8) + &rr(39.5, y, 4.2, 2.0, 0.8))
        .concat();
    let pins = fill(&(vertical_pins + &side_pins), &tones.deep);
    let body = rr(23.5, 29.0, 17.0, 17.0, 3.4);
    let die = fill_with(&rr(27.5, 33.0, 9.0, 9.0, 2.0), ink, r#" opacity="0.42""#)
        + &fill_with(&rr(29.3, 34.8, 5.4, 5.4, 1.3), pale, r#" opacity="0.88""#);
    format!(
        r#"<defs><linearGradient id="fw" x1="0" y1="0" x2="1" y2="1"><stop offset="0%" stop-color="{base}"/><stop offset="100%" stop-color="{ink}"/></linearGradient></defs>{pins}<path d="{body}" fill="url(#fw)"/>{die}<circle cx="26.2" cy="31.7" r="0.9" fill="{pale}" opacity="0.65"/>"#
    )
}

fn mark_certificate(tones: &Tones) -> String {
    let base = &tones.base;
    let ink = &tones.ink;
    let pale = &tones.pale;
    let ribbon = fill("M26.8 38.5H37.2V48.8L32 45.6L26.8 48.8Z", &tones.deep)
        + &fill_with("M32 38.5H37.2V48.8L32 45.6Z", ink, r#" opacity="0.28""#);
    let check = line("M29.2 35.1L31.2 37.1L35 33.1", pale, 2.0, "round");
    format!(
        r#"<defs><linearGradient id="crt" x1="0" y1="0" x2="1" y2="1"><stop offset="0%" stop-color="{base}"/><stop offset="100%" stop-color="{ink}"/></linearGradient></defs>{ribbon}<circle cx="32" cy="35" r="8.4" fill="url(#crt)"/><circle cx="32" cy="35" r="6" fill="none" stroke="{pale}" stroke-opacity="0.35" stroke-width="0.9"/>{check}"#
    )
}

fn mark_symlink(tones: &Tones) -> String {
    let base = &tones.base;
    let ink = &tones.ink;
    let head = line("M35.4 28.9L41.5 33.5L35.4 38.1", ink, 3.2, "round");
    format!(
        r#"<defs><linearGradient id="sym" x1="0" y1="1" x2="1" y2="0"><stop offset="0%" stop-color="{base}"/><stop offset="100%" stop-color="{ink}"/></linearGradient></defs><path d="M22.5 46.2V41.9C22.5 36.9 26.5 33.5 31.8 33.5H39.8" fill="none" stroke="url(#sym)" stroke-width="3.2" stroke-linecap="round"/>{head}"#
    )
}

fn package_box(id: &str, tones: &Tones, emblem: &str) -> String {
    let light = &tones.light;
    let base = &tones.base;
    let deep = &tones.deep;
    let ink = &tones.ink;
    let body = rr(20.2, 29.8, 23.6, 18.7, 3.8);
    let shadow = rect(20.2, 31.4, 23.6, 2.0);
    let lid = rr(19.0, 26.2, 26.0, 5.2, 2.2);
    format!(
        r#"<defs><linearGradient id="pkg{id}" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="{base}"/><stop offset="100%" stop-color="{deep}"/></linearGradient><linearGradient id="lid{id}" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="{light}"/><stop offset="100%" stop-color="{base}"/></linearGradient></defs><path d="{body}" fill="url(#pkg{id})"/><path d="{shadow}" fill="{ink}" opacity="0.22"/><path d="{lid}" fill="url(#lid{id})"/>{emblem}"#
    )
}

fn mark_rpm(tones: &Tones) -> String {
    let cog = involute_gear(32.0, 40.6, 3.4, 4.9, 8) + &circ(32.0, 40.6, 1.8);
    let emblem = fill_with(&cog, &tones.pale, r#" fill-rule="evenodd""#);
    package_box("rpm", tones, &emblem)
}

fn mark_deb(tones: &Tones) -> String {
    let swirl = line(
        "M32.4 40.6C32.4 39.5 31 39.1 30.3 40C29.4 41.1 30.2 42.9 31.8 43.1C33.8 43.3 35.4 41.6 35.1 39.5C34.8 37 32.1 35.6 29.6 36.4C27.2 37.2 26.2 40 27.3 42.6C28.3 44.8 30.8 45.9 33.4 45.3",
        &tones.pale,
        1.85,
        "round",
    );
    package_box("deb", tones, &swirl)
}

fn mark_flatpak(tones: &Tones) -> String {
    let light = &tones.light;
    let pale = &tones.pale;
    let base = &tones.base;
    let deep = &tones.deep;
    let ink = &tones.ink;
    let seam = format!(
        r#"<path d="M21.8 37.6L32 43.2L42.2 37.6" fill="none" stroke="{pale}" stroke-opacity="0.62" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/><path d="M32 37.5V49" fill="none" stroke="{pale}" stroke-opacity="0.3" stroke-width="0.9"/>"#
    );
    format!(
        r#"<defs><linearGradient id="fp1" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="{pale}"/><stop offset="100%" stop-color="{light}"/></linearGradient><linearGradient id="fp2" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="{deep}"/><stop offset="100%" stop-color="{ink}"/></linearGradient></defs><path d="M32 25.5L43 31.5L32 37.5L21 31.5Z" fill="url(#fp1)"/><path d="M32 27.9L38.6 31.5L32 35.1L25.4 31.5Z" fill="{pale}" opacity="0.55"/><path d="M21 31.5L32 37.5V49.5L21 43.5Z" fill="{base}"/><path d="M43 31.5L32 37.5V49.5L43 43.5Z" fill="url(#fp2)"/>{seam}"#
    )
}

fn mark_appimage(tones: &Tones) -> String {
    let light = &tones.light;
    let base = &tones.base;
    let deep = &tones.deep;
    let ink = &tones.ink;
    let arrow = line(
        "M32 36.2V26.4M27.6 30.6L32 26.2L36.4 30.6",
        ink,
        2.7,
        "round",
    );
    format!(
        r#"<defs><linearGradient id="appi" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="{deep}"/><stop offset="100%" stop-color="{ink}"/></linearGradient></defs><path d="M32 28.8L42.4 34.2L32 39.6L21.6 34.2Z" fill="{light}"/><path d="M21.6 34.2L32 39.6V49.2L21.6 43.8Z" fill="{base}"/><path d="M42.4 34.2L32 39.6V49.2L42.4 43.8Z" fill="url(#appi)"/>{arrow}"#
    )
}

fn mark_iso(tones: &Tones) -> String {
    let light = &tones.light;
    let deep = &tones.deep;
    let pale = &tones.pale;
    let ink = &tones.ink;
    let disc = circ(32.0, 37.5, 11.8) + &circ(32.0, 37.5, 3.2);
    let hub = circ(32.0, 37.5, 5.4) + &circ(32.0, 37.5, 3.2);
    let wedges = "M27.74 34.52L22.66 30.96A11.4 11.4 0 0 1 28.1 26.79L30.22 32.61A5.2 5.2 0 0 0 27.74 34.52ZM36.26 40.48L41.34 44.04A11.4 11.4 0 0 1 35.9 48.21L33.78 42.39A5.2 5.2 0 0 0 36.26 40.48Z";
    format!(
        r#"<defs><linearGradient id="isod" x1="0" y1="0" x2="1" y2="1"><stop offset="0%" stop-color="{light}"/><stop offset="100%" stop-color="{deep}"/></linearGradient></defs><path d="{disc}" fill="url(#isod)" fill-rule="evenodd"/><path d="{wedges}" fill="{pale}" opacity="0.52"/><path d="{hub}" fill="{ink}" opacity="0.34" fill-rule="evenodd"/><circle cx="32" cy="37.5" r="11.4" fill="none" stroke="{pale}" stroke-opacity="0.34" stroke-width="0.8"/>"#
    )
}

fn mark_apk(tones: &Tones) -> String {
    let base = &tones.base;
    let deep = &tones.deep;
    let pale = &tones.pale;
    let antennae = line("M26.8 31.8L23.8 27M37.2 31.8L40.2 27", deep, 2.2, "round");
    let dome = "M20.5 41.5A11.5 11.5 0 0 1 43.5 41.5V43.8C43.5 45.2 42.4 46.2 41 46.2H23C21.6 46.2 20.5 45.2 20.5 43.8Z";
    format!(
        r#"<defs><linearGradient id="apkg" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="{base}"/><stop offset="100%" stop-color="{deep}"/></linearGradient></defs>{antennae}<path d="{dome}" fill="url(#apkg)"/><circle cx="27.2" cy="39.2" r="1.7" fill="{pale}"/><circle cx="36.8" cy="39.2" r="1.7" fill="{pale}"/>"#
    )
}

fn mark_jar(tones: &Tones) -> String {
    let base = &tones.base;
    let deep = &tones.deep;
    let pale = &tones.pale;
    let ink = &tones.ink;
    let steam = line(
        "M27.6 32.2C26.4 30.3 29 28.6 27.8 26.5M32.4 31.8C31.2 29.7 33.8 28 32.6 25.8",
        base,
        2.0,
        "round",
    );
    let handle = line(
        "M38.2 35.8H40.6C42.4 35.8 43.4 37 43.4 38.8C43.4 40.6 42.4 41.8 40.6 41.8H38.2",
        deep,
        2.4,
        "round",
    );
    let cup = "M21.5 35.4C21.5 34.6 22.1 34 22.9 34H37.1C37.9 34 38.5 34.6 38.5 35.4V40.6C38.5 43.8 36 45.8 32.8 45.8H27.2C24 45.8 21.5 43.8 21.5 40.6Z";
    let rim = fill_with(&rr(23.5, 35.4, 13.0, 1.8, 0.9), pale, r#" opacity="0.4""#);
    let saucer = fill(&rr(20.5, 47.2, 19.0, 2.2, 1.1), ink);
    format!(
        r#"<defs><linearGradient id="jarg" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="{base}"/><stop offset="100%" stop-color="{deep}"/></linearGradient></defs>{steam}{handle}<path d="{cup}" fill="url(#jarg)"/>{rim}{saucer}"#
    )
}

fn mark_exe(tones: &Tones) -> String {
    let base = &tones.base;
    let deep = &tones.deep;
    let ink = &tones.ink;
    let pale = &tones.pale;
    let tl = rr(20.0, 27.0, 11.2, 9.7, 2.0);
    let tr = rr(32.8, 27.0, 11.2, 9.7, 2.0);
    let bl = rr(20.0, 38.3, 11.2, 9.7, 2.0);
    let br = rr(32.8, 38.3, 11.2, 9.7, 2.0);
    let glints = fill_with(&rr(21.6, 28.4, 8.0, 1.5, 0.75), pale, r#" opacity="0.35""#)
        + &fill_with(&rr(34.4, 28.4, 8.0, 1.5, 0.75), pale, r#" opacity="0.35""#);
    format!(
        r#"<defs><linearGradient id="exeg" x1="0" y1="0" x2="1" y2="1"><stop offset="0%" stop-color="{base}"/><stop offset="100%" stop-color="{deep}"/></linearGradient></defs><path d="{tl}" fill="url(#exeg)"/><path d="{tr}" fill="{base}"/><path d="{bl}" fill="{deep}"/><path d="{br}" fill="{ink}"/>{glints}"#
    )
}

fn mark_json(tones: &Tones) -> String {
    let base = &tones.base;
    let ink = &tones.ink;
    let pale = &tones.pale;
    let braces = "M28 27.5C25.2 27.5 24.2 28.9 24.2 31.3V34.2C24.2 36 23.1 37.5 21 37.5C23.1 37.5 24.2 39 24.2 40.8V43.7C24.2 46.1 25.2 47.5 28 47.5M36 27.5C38.8 27.5 39.8 28.9 39.8 31.3V34.2C39.8 36 40.9 37.5 43 37.5C40.9 37.5 39.8 39 39.8 40.8V43.7C39.8 46.1 38.8 47.5 36 47.5";
    format!(
        r#"<defs><linearGradient id="jsng" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="{base}"/><stop offset="100%" stop-color="{ink}"/></linearGradient></defs><path d="{braces}" fill="none" stroke="url(#jsng)" stroke-width="2.9" stroke-linecap="round" stroke-linejoin="round"/><circle cx="32" cy="37.5" r="2.7" fill="{base}"/><circle cx="31.3" cy="36.8" r="0.9" fill="{pale}" opacity="0.65"/>"#
    )
}

fn mark_yaml(tones: &Tones) -> String {
    let base = &tones.base;
    let deep = &tones.deep;
    let ink = &tones.ink;
    let rail = fill_with(&rr(21.2, 31.8, 1.8, 15.2, 0.9), base, r#" opacity="0.38""#);
    let top = fill(&rr(19.5, 27.0, 12.5, 3.2, 1.6), ink)
        + &format!(r#"<circle cx="34.4" cy="28.6" r="1.4" fill="{base}"/>"#);
    let row2 = fill(&rr(24.8, 33.4, 7.2, 2.8, 1.4), deep)
        + &format!(r#"<circle cx="34.1" cy="34.8" r="1.25" fill="{base}"/>"#)
        + &fill_with(&rr(37.0, 33.4, 7.5, 2.8, 1.4), base, r#" opacity="0.7""#);
    let row3 = fill(&rr(24.8, 39.2, 5.6, 2.8, 1.4), deep)
        + &format!(r#"<circle cx="32.5" cy="40.6" r="1.25" fill="{base}"/>"#)
        + &fill_with(&rr(35.4, 39.2, 9.1, 2.8, 1.4), base, r#" opacity="0.55""#);
    let row4 = fill(&rr(27.5, 45.0, 3.4, 2.6, 1.3), base)
        + &fill_with(&rr(32.5, 45.0, 10.5, 2.6, 1.3), deep, r#" opacity="0.55""#);
    rail + &top + &row2 + &row3 + &row4
}

fn mark_xml(tones: &Tones) -> String {
    let base = &tones.base;
    let deep = &tones.deep;
    let pale = &tones.pale;
    let brackets = line(
        "M26.2 31.5L19.8 37.5L26.2 43.5M37.8 31.5L44.2 37.5L37.8 43.5",
        &tones.ink,
        2.8,
        "round",
    );
    let diamond = rounded_poly(
        &[(32.0, 32.5), (36.8, 37.5), (32.0, 42.5), (27.2, 37.5)],
        1.3,
    );
    format!(
        r#"<defs><linearGradient id="xmlg" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="{base}"/><stop offset="100%" stop-color="{deep}"/></linearGradient></defs>{brackets}<path d="{diamond}" fill="url(#xmlg)"/><circle cx="32" cy="37.5" r="1.5" fill="{pale}"/>"#
    )
}

fn mark_markdown(tones: &Tones) -> String {
    let base = &tones.base;
    let deep = &tones.deep;
    let ink = &tones.ink;
    let header = rr(19.5, 26.5, 25.0, 5.2, 2.2);
    let bullets = format!(
        r#"<circle cx="21.4" cy="37.2" r="1.8" fill="{base}"/><circle cx="21.4" cy="43.6" r="1.8" fill="{base}"/>"#
    ) + &fill_with(&rr(25.2, 35.8, 10.5, 2.8, 1.4), ink, r#" opacity="0.62""#)
        + &fill_with(&rr(25.2, 42.2, 8.8, 2.8, 1.4), ink, r#" opacity="0.48""#);
    let arrow = line("M40.8 35V45.2M37.4 42L40.8 45.6L44.2 42", ink, 2.5, "round");
    format!(
        r#"<defs><linearGradient id="mdg" x1="0" y1="0" x2="1" y2="0"><stop offset="0%" stop-color="{base}"/><stop offset="100%" stop-color="{deep}"/></linearGradient></defs><path d="{header}" fill="url(#mdg)"/>{bullets}{arrow}"#
    )
}

fn mark_database(tones: &Tones) -> String {
    let light = &tones.light;
    let pale = &tones.pale;
    let base = &tones.base;
    let deep = &tones.deep;
    let ink = &tones.ink;
    let tier3 = "M21 40.6V45C21 46.8 25.9 48.2 32 48.2C38.1 48.2 43 46.8 43 45V40.6C43 42.4 38.1 43.8 32 43.8C25.9 43.8 21 42.4 21 40.6Z";
    let tier2 = "M21 35V39.2C21 41 25.9 42.4 32 42.4C38.1 42.4 43 41 43 39.2V35C43 36.8 38.1 38.2 32 38.2C25.9 38.2 21 36.8 21 35Z";
    let tier1 = "M21 29.4V33.6C21 35.4 25.9 36.8 32 36.8C38.1 36.8 43 35.4 43 33.6V29.4Z";
    format!(
        r#"<defs><linearGradient id="dbg1" x1="0" y1="0" x2="1" y2="0"><stop offset="0%" stop-color="{base}"/><stop offset="100%" stop-color="{deep}"/></linearGradient><linearGradient id="dbg2" x1="0" y1="0" x2="1" y2="0"><stop offset="0%" stop-color="{deep}"/><stop offset="100%" stop-color="{ink}"/></linearGradient></defs><path d="{tier3}" fill="{ink}"/><path d="{tier2}" fill="url(#dbg2)"/><path d="{tier1}" fill="url(#dbg1)"/><ellipse cx="32" cy="29.4" rx="11" ry="3.2" fill="{light}"/><ellipse cx="32" cy="29" rx="8.2" ry="1.9" fill="{pale}" opacity="0.45"/>"#
    )
}

fn mark_patch(tones: &Tones) -> String {
    let base = &tones.base;
    let deep = &tones.deep;
    let pale = &tones.pale;
    let ink = &tones.ink;
    let upper = rr(19.5, 28.0, 25.0, 8.2, 2.8);
    let lower = rr(19.5, 38.8, 25.0, 8.2, 2.8);
    let plus = line("M24.2 30.1V34.1M22.2 32.1H26.2", pale, 2.0, "round")
        + &fill_with(&rr(29.2, 30.9, 12.2, 2.4, 1.2), pale, r#" opacity="0.78""#);
    let minus = line("M22.2 42.9H26.2", ink, 2.0, "round")
        + &fill_with(&rr(29.2, 41.7, 10.6, 2.4, 1.2), ink, r#" opacity="0.45""#);
    format!(
        r#"<defs><linearGradient id="patg" x1="0" y1="0" x2="1" y2="1"><stop offset="0%" stop-color="{base}"/><stop offset="100%" stop-color="{deep}"/></linearGradient></defs><path d="{upper}" fill="url(#patg)"/>{plus}<path d="{lower}" fill="{ink}" opacity="0.18"/>{minus}"#
    )
}

fn mark_log(tones: &Tones) -> String {
    let base = &tones.base;
    let ink = &tones.ink;
    let pale = &tones.pale;
    let hands = line("M26 33.8V37.5L28.6 39.2", pale, 1.8, "round");
    let bars = fill_with(&rr(35.0, 31.2, 9.8, 2.4, 1.2), ink, r#" opacity="0.62""#)
        + &fill_with(&rr(35.0, 36.3, 7.6, 2.4, 1.2), ink, r#" opacity="0.5""#)
        + &fill_with(&rr(35.0, 41.4, 9.8, 2.4, 1.2), ink, r#" opacity="0.42""#);
    format!(
        r#"<defs><linearGradient id="logg" x1="0" y1="0" x2="1" y2="1"><stop offset="0%" stop-color="{base}"/><stop offset="100%" stop-color="{ink}"/></linearGradient></defs><circle cx="26" cy="37.5" r="6.8" fill="url(#logg)"/>{hands}{bars}"#
    )
}

fn mark_systemd(tones: &Tones) -> String {
    let base = &tones.base;
    let deep = &tones.deep;
    let pale = &tones.pale;
    let brackets = line(
        "M25.5 29H21.2V46H25.5M38.5 29H42.8V46H38.5",
        &tones.ink,
        2.8,
        "round",
    );
    let play = optical_play_triangle(32.0, 37.5, 5.4, 0.7);
    format!(
        r#"<defs><linearGradient id="sysg" x1="0" y1="0" x2="1" y2="1"><stop offset="0%" stop-color="{base}"/><stop offset="100%" stop-color="{deep}"/></linearGradient></defs>{brackets}<circle cx="32" cy="37.5" r="5.6" fill="url(#sysg)"/><path d="{play}" fill="{pale}"/>"#
    )
}

fn mark_tex(tones: &Tones) -> String {
    let base = &tones.base;
    let ink = &tones.ink;
    format!(
        r#"<defs><linearGradient id="texg" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="{base}"/><stop offset="100%" stop-color="{ink}"/></linearGradient></defs><path d="M40.5 29.6V27.2H23.2L32.8 37.5L23.2 47.8H40.5V45.4" fill="none" stroke="url(#texg)" stroke-width="3" stroke-linecap="round" stroke-linejoin="round"/>"#
    )
}

fn mark_po(tones: &Tones) -> String {
    let light = &tones.light;
    let base = &tones.base;
    let ink = &tones.ink;
    let pale = &tones.pale;
    let back_box = rr(28.0, 26.8, 16.5, 11.4, 3.6);
    let front_box = rr(19.5, 34.4, 16.5, 11.4, 3.6);
    let back_lines = fill_with(&rr(31.4, 30.2, 9.6, 1.8, 0.9), pale, r#" opacity="0.75""#)
        + &fill_with(&rr(31.4, 33.4, 6.8, 1.8, 0.9), pale, r#" opacity="0.55""#);
    let front_lines = fill(&rr(22.8, 37.8, 9.8, 1.8, 0.9), pale)
        + &fill_with(&rr(22.8, 41.0, 6.6, 1.8, 0.9), pale, r#" opacity="0.72""#);
    format!(
        r#"<defs><linearGradient id="pog1" x1="0" y1="0" x2="1" y2="1"><stop offset="0%" stop-color="{light}"/><stop offset="100%" stop-color="{base}"/></linearGradient><linearGradient id="pog2" x1="0" y1="0" x2="1" y2="1"><stop offset="0%" stop-color="{base}"/><stop offset="100%" stop-color="{ink}"/></linearGradient></defs><path d="{back_box}" fill="url(#pog1)"/><path d="M39.2 37.8L43 41.2L41.8 37.4Z" fill="{base}"/>{back_lines}<path d="{front_box}" fill="url(#pog2)"/><path d="M24.8 45.4L21 48.8L22.2 45Z" fill="{ink}"/>{front_lines}"#
    )
}

fn mark_hex(tones: &Tones) -> String {
    let cells = [
        (0, 0, Some(&tones.ink)),
        (1, 0, None),
        (2, 0, Some(&tones.deep)),
        (0, 1, None),
        (1, 1, Some(&tones.base)),
        (2, 1, Some(&tones.ink)),
        (0, 2, Some(&tones.deep)),
        (1, 2, Some(&tones.ink)),
        (2, 2, None),
    ];
    cells
        .into_iter()
        .map(|(col, row, colour)| {
            let x = 20.6 + f64::from(col) * 8.2;
            let y = 26.1 + f64::from(row) * 8.2;
            if let Some(colour) = colour {
                fill(&rr(x, y, 6.4, 6.4, 1.8), colour)
            } else {
                let hollow = rr(x, y, 6.4, 6.4, 1.8) + &rr(x + 1.7, y + 1.7, 3.0, 3.0, 0.8);
                fill_with(&hollow, &tones.base, r#" fill-rule="evenodd""#)
            }
        })
        .collect()
}

fn mark_ebook(tones: &Tones) -> String {
    let light = &tones.light;
    let base = &tones.base;
    let deep = &tones.deep;
    let ink = &tones.ink;
    let pale = &tones.pale;
    let left_page = "M20 29.8C24.2 28.4 28.6 28.8 32 31.2V47.6C28.6 45.4 24.2 45 20 46.2Z";
    let right_page = "M44 29.8C39.8 28.4 35.4 28.8 32 31.2V47.6C35.4 45.4 39.8 45 44 46.2Z";
    let spine_shadow = fill_with(&rect(31.0, 31.0, 2.0, 16.4), ink, r#" opacity="0.28""#);
    let spine = line("M32 31.2V47.6", ink, 1.3, "round");
    let text = format!(
        r#"<path d="M22.5 34.4C24.8 33.9 27.2 34.1 29.4 35.1M22.5 38.4C24.8 37.9 27.2 38.1 29.4 39.1M22.5 42.4C24.8 41.9 27.2 42.1 29.4 43.1M41.5 34.4C39.2 33.9 36.8 34.1 34.6 35.1M41.5 38.4C39.2 37.9 36.8 38.1 34.6 39.1" fill="none" stroke="{pale}" stroke-opacity="0.55" stroke-width="1.3" stroke-linecap="round"/>"#
    );
    format!(
        r#"<defs><linearGradient id="ebkg1" x1="0" y1="0" x2="1" y2="0"><stop offset="0%" stop-color="{base}"/><stop offset="100%" stop-color="{deep}"/></linearGradient><linearGradient id="ebkg2" x1="0" y1="0" x2="1" y2="0"><stop offset="0%" stop-color="{base}"/><stop offset="100%" stop-color="{light}"/></linearGradient></defs><path d="{left_page}" fill="url(#ebkg1)"/><path d="{right_page}" fill="url(#ebkg2)"/>{spine_shadow}{spine}{text}"#
    )
}

fn mark_comic(tones: &Tones) -> String {
    let base = &tones.base;
    let deep = &tones.deep;
    let ink = &tones.ink;
    let pale = &tones.pale;
    let top = rr(20.0, 26.5, 24.0, 9.2, 2.4);
    let bl = fill_with(&rr(20.0, 37.7, 9.5, 10.8, 2.4), ink, r#" opacity="0.82""#);
    let br = fill_with(&rr(31.5, 37.7, 12.5, 10.8, 2.4), base, r#" opacity="0.65""#);
    let top_art = fill_with(
        "M24 33.4L29 28.8L31.5 32.2L36 28.2L40.5 33.4Z",
        pale,
        r#" opacity="0.55""#,
    );
    let br_lines = line(
        "M34.2 45.4L41.2 40.4M36.6 46.2L41.4 42.8",
        pale,
        1.5,
        "round",
    );
    format!(
        r#"<defs><linearGradient id="cmcg" x1="0" y1="0" x2="1" y2="1"><stop offset="0%" stop-color="{base}"/><stop offset="100%" stop-color="{deep}"/></linearGradient></defs><path d="{top}" fill="url(#cmcg)"/>{top_art}{bl}<circle cx="24.7" cy="42.6" r="2.2" fill="{pale}" opacity="0.72"/>{br}{br_lines}"#
    )
}

fn mark_subtitle(tones: &Tones) -> String {
    let base = &tones.base;
    let ink = &tones.ink;
    let pale = &tones.pale;
    let card = rr(19.5, 28.5, 25.0, 16.6, 4.0);
    let lines = fill(&rr(23.5, 33.6, 17.0, 2.6, 1.3), pale)
        + &fill_with(&rr(26.0, 38.4, 12.0, 2.6, 1.3), pale, r#" opacity="0.78""#);
    format!(
        r#"<defs><linearGradient id="subg" x1="0" y1="0" x2="1" y2="1"><stop offset="0%" stop-color="{base}"/><stop offset="100%" stop-color="{ink}"/></linearGradient></defs><path d="{card}" fill="url(#subg)"/><path d="M26.5 44.8L23.5 48.8L30.5 44.8Z" fill="{ink}"/>{lines}"#
    )
}

fn mark_playlist(tones: &Tones) -> String {
    let base = &tones.base;
    let deep = &tones.deep;
    let ink = &tones.ink;
    let lines = fill_with(&rr(19.5, 31.8, 11.0, 2.5, 1.25), ink, r#" opacity="0.68""#)
        + &fill_with(&rr(19.5, 36.8, 9.2, 2.5, 1.25), ink, r#" opacity="0.56""#)
        + &fill_with(&rr(19.5, 41.8, 7.6, 2.5, 1.25), ink, r#" opacity="0.44""#);
    let note = "M36 33.3L43.3 31.9C43.9 31.8 44.3 32.2 44.3 32.8V40.7A2.3 1.9 -16 1 1 42.2 39.1V35L37.6 35.9V42.1A2.3 1.9 -16 1 1 35.5 40.5V34.1C35.5 33.6 35.7 33.4 36 33.3Z";
    format!(
        r#"<defs><linearGradient id="plsg" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="{base}"/><stop offset="100%" stop-color="{deep}"/></linearGradient></defs>{lines}<path d="{note}" fill="url(#plsg)"/>"#
    )
}

fn mark_pgp_key(tones: &Tones) -> String {
    let base = &tones.base;
    let ink = &tones.ink;
    let pale = &tones.pale;
    let bow = circ(26.2, 37.5, 6.6) + &circ(25.2, 37.5, 2.6);
    let shaft = "M32 35.6H43.2C44 35.6 44.5 36.2 44.5 37V38C44.5 38.8 44 39.4 43.2 39.4H43V41.6C43 42.3 42.4 42.8 41.7 42.8C41 42.8 40.4 42.3 40.4 41.6V39.4H38.6V42.6C38.6 43.3 38 43.8 37.3 43.8C36.6 43.8 36 43.3 36 42.6V39.4H32Z";
    format!(
        r#"<defs><linearGradient id="keyg" x1="0" y1="0" x2="1" y2="1"><stop offset="0%" stop-color="{base}"/><stop offset="100%" stop-color="{ink}"/></linearGradient></defs><path d="{shaft}" fill="url(#keyg)"/><path d="{bow}" fill="url(#keyg)" fill-rule="evenodd"/><path d="M22.2 34.4A4.9 4.9 0 0 1 28.4 33" fill="none" stroke="{pale}" stroke-opacity="0.45" stroke-width="1.2" stroke-linecap="round"/>"#
    )
}

fn mark_pgp_encrypted(tones: &Tones) -> String {
    let base = &tones.base;
    let deep = &tones.deep;
    let ink = &tones.ink;
    let pale = &tones.pale;
    let shackle = line(
        "M26.5 35V31.5A5.5 5.5 0 0 1 37.5 31.5V35",
        deep,
        3.0,
        "round",
    );
    let body = rr(22.0, 34.4, 20.0, 14.4, 3.8);
    let rim = fill_with(&rr(24.5, 36.0, 15.0, 1.6, 0.8), pale, r#" opacity="0.32""#);
    let stem = fill(&rr(30.9, 41.5, 2.2, 3.8, 1.0), pale);
    format!(
        r#"<defs><linearGradient id="lckg" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="{base}"/><stop offset="100%" stop-color="{ink}"/></linearGradient></defs>{shackle}<path d="{body}" fill="url(#lckg)"/>{rim}<circle cx="32" cy="40.3" r="2.2" fill="{pale}"/>{stem}"#
    )
}

fn mark_svg(tones: &Tones) -> String {
    let base = &tones.base;
    let deep = &tones.deep;
    let ink = &tones.ink;
    let pale = &tones.pale;
    let curve = line(
        "M21.5 44.5C21.5 34.5 42.5 34.5 42.5 44.5",
        deep,
        2.4,
        "round",
    );
    let anchors = fill(&rr(19.0, 42.0, 5.2, 5.2, 1.4), ink)
        + &fill(&rr(20.4, 43.4, 2.4, 2.4, 0.6), pale)
        + &fill(&rr(39.8, 42.0, 5.2, 5.2, 1.4), ink)
        + &fill(&rr(41.2, 43.4, 2.4, 2.4, 0.6), pale);
    let slit = line("M32 37.4V31.8", pale, 1.2, "round");
    format!(
        r#"<defs><linearGradient id="svgg" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="{base}"/><stop offset="100%" stop-color="{ink}"/></linearGradient></defs>{curve}{anchors}<path d="M32 37.8L27.2 30.8L29.2 26.2H34.8L36.8 30.8Z" fill="url(#svgg)"/>{slit}<circle cx="32" cy="31.2" r="1.4" fill="{pale}"/>"#
    )
}

fn mark_torrent(tones: &Tones) -> String {
    let base = &tones.base;
    let ink = &tones.ink;
    let swarm = "M21.31 39A10.8 10.8 0 0 1 39.64 29.86M39.34 26.37L39.64 29.86L36.26 30.77\
                 M42.69 36A10.8 10.8 0 0 1 24.36 45.14M24.66 48.63L24.36 45.14L27.74 44.23";
    let arrow = line(
        "M32 31.6V42.4M27.8 38.4L32 42.6L36.2 38.4",
        ink,
        2.7,
        "round",
    );
    format!(
        r#"<defs><linearGradient id="torg" x1="0" y1="0" x2="1" y2="1"><stop offset="0%" stop-color="{base}"/><stop offset="100%" stop-color="{ink}"/></linearGradient></defs><path d="{swarm}" fill="none" stroke="url(#torg)" stroke-width="2.5" stroke-linecap="round" stroke-linejoin="round"/>{arrow}"#
    )
}

fn mark_vm_disk(tones: &Tones) -> String {
    let light = &tones.light;
    let base = &tones.base;
    let deep = &tones.deep;
    let ink = &tones.ink;
    let bezel = rr(19.5, 27.5, 25.0, 17.6, 3.8) + &rr(22.2, 30.2, 19.6, 12.2, 2.0);
    let stand = line("M32 45.1V48M27.2 48H36.8", deep, 2.2, "round");
    let cube = fill("M32 31.8L36 34L32 36.2L28 34Z", light)
        + &fill("M28 34L32 36.2V40.8L28 38.6Z", base)
        + &fill("M36 34L32 36.2V40.8L36 38.6Z", ink);
    format!(
        r#"<defs><linearGradient id="vmdg" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="{deep}"/><stop offset="100%" stop-color="{ink}"/></linearGradient></defs><path d="{bezel}" fill="url(#vmdg)" fill-rule="evenodd"/>{stand}{cube}"#
    )
}

fn mark_formula(tones: &Tones) -> String {
    let base = &tones.base;
    let deep = &tones.deep;
    let ink = &tones.ink;
    let bars = fill(&rr(33.6, 36.8, 8.4, 2.4, 1.2), base)
        + &fill_with(&rr(33.6, 41.4, 8.4, 2.4, 1.2), deep, r#" opacity="0.6""#);
    format!(
        r#"<defs><linearGradient id="frmg" x1="0" y1="0" x2="1" y2="1"><stop offset="0%" stop-color="{base}"/><stop offset="100%" stop-color="{ink}"/></linearGradient></defs><path d="M20.2 38.2H23.4L26.8 45.2L31.4 30.2H43.6" fill="none" stroke="url(#frmg)" stroke-width="2.8" stroke-linecap="round" stroke-linejoin="round"/>{bars}"#
    )
}

fn mark_desktop(tones: &Tones) -> String {
    let base = &tones.base;
    let deep = &tones.deep;
    let ink = &tones.ink;
    let pale = &tones.pale;
    let tl = rr(21.0, 26.5, 9.4, 9.4, 2.8);
    let tr = fill_with(&rr(33.6, 26.5, 9.4, 9.4, 2.8), base, r#" opacity="0.78""#);
    let bl = fill(&rr(21.0, 39.1, 9.4, 9.4, 2.8), deep);
    let br = fill(&rr(33.6, 39.1, 9.4, 9.4, 2.8), ink);
    let glyphs = format!(r#"<circle cx="25.7" cy="31.2" r="2.1" fill="{pale}" opacity="0.82"/>"#)
        + &fill_with(&rr(36.4, 29.3, 3.8, 3.8, 1.0), pale, r#" opacity="0.85""#)
        + &fill_with(&rr(23.6, 42.7, 4.2, 2.2, 1.1), pale, r#" opacity="0.8""#)
        + &fill_with(
            &optical_play_triangle(38.3, 43.8, 4.0, 0.5),
            pale,
            r#" opacity="0.85""#,
        );
    format!(
        r#"<defs><linearGradient id="dskg" x1="0" y1="0" x2="1" y2="1"><stop offset="0%" stop-color="{base}"/><stop offset="100%" stop-color="{deep}"/></linearGradient></defs><path d="{tl}" fill="url(#dskg)"/>{tr}{bl}{br}{glyphs}"#
    )
}

fn mark64(kind: &str, tones: &Tones, sheet_page: &str) -> String {
    match kind {
        "text" => mark_text(tones),
        "document" => mark_document(tones),
        "pdf" => mark_pdf(tones),
        "spreadsheet" => mark_spreadsheet(tones),
        "presentation" => mark_presentation(tones),
        "image" => mark_image(tones),
        "audio" => mark_audio(tones),
        "video" => mark_video(tones),
        "archive" => mark_archive(tones),
        "code" => {
            line(
                "M26 32.5L20.5 37.5L26 42.5M38 32.5L43.5 37.5L38 42.5",
                &tones.deep,
                2.8,
                "round",
            ) + &line("M34 30.8L30 44.2", &tones.base, 2.6, "round")
        }
        "executable" => {
            fill(&rr(19.0, 27.5, 26.0, 20.0, 4.6), &tones.ink)
                + &line("M24.5 33.4L28.8 37.3L24.5 41.2", &tones.pale, 2.3, "round")
                + &fill(&rr(31.7, 39.8, 7.8, 2.3, 1.15), &tones.light)
        }
        "font" => fill_with(
            "M29.8 27.5H34.2L41.8 47.5H37.4L35.7 42.7H28.3L26.6 47.5H22.2ZM32 32.8L29.6 39.4H34.4Z",
            &tones.ink,
            r#" fill-rule="evenodd""#,
        ),
        "model" => {
            fill("M32 25.5L42.4 31.5L32 37.5L21.6 31.5Z", &tones.light)
                + &fill("M21.6 31.5L32 37.5V49.5L21.6 43.5Z", &tones.base)
                + &fill("M42.4 31.5L32 37.5V49.5L42.4 43.5Z", &tones.deep)
        }
        "calendar" => mark_calendar(tones),
        "contacts" => mark_contacts(tones),
        "drawing" => mark_drawing(tones),
        "library" => mark_library(tones, sheet_page),
        "firmware" => mark_firmware(tones),
        "certificate" => mark_certificate(tones),
        "symlink" => mark_symlink(tones),
        "rpm" => mark_rpm(tones),
        "deb" => mark_deb(tones),
        "flatpak" => mark_flatpak(tones),
        "appimage" => mark_appimage(tones),
        "iso" => mark_iso(tones),
        "apk" => mark_apk(tones),
        "jar" => mark_jar(tones),
        "exe" => mark_exe(tones),
        "json" => mark_json(tones),
        "yaml" => mark_yaml(tones),
        "xml" => mark_xml(tones),
        "markdown" => mark_markdown(tones),
        "database" | "odf-db" => mark_database(tones),
        "patch" => mark_patch(tones),
        "log" => mark_log(tones),
        "systemd" => mark_systemd(tones),
        "tex" => mark_tex(tones),
        "po" => mark_po(tones),
        "hex" => mark_hex(tones),
        "ebook" => mark_ebook(tones),
        "comic" => mark_comic(tones),
        "subtitle" => mark_subtitle(tones),
        "playlist" => mark_playlist(tones),
        "pgp-key" => mark_pgp_key(tones),
        "pgp-encrypted" => mark_pgp_encrypted(tones),
        "svg" => mark_svg(tones),
        "torrent" => mark_torrent(tones),
        "vm-disk" => mark_vm_disk(tones),
        "formula" => mark_formula(tones),
        "desktop" => mark_desktop(tones),
        _ => String::new(),
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "one table of drawings reads best whole"
)]
fn mark24(kind: &str) -> &'static [&'static str] {
    match kind {
        "text" | "document" => &[
            "#########",
            ".........",
            "#########",
            ".........",
            "#########",
            ".........",
            "######...",
        ],
        "pdf" => &[
            "...###...",
            "..#...#..",
            "...#.#...",
            ".##.#.##.",
            "#..###..#",
            ".##...##.",
        ],
        "spreadsheet" => &[
            "#########",
            "#########",
            "#..#....#",
            "#########",
            "#..#....#",
            "#########",
        ],
        "presentation" => &[
            "#########",
            "######.##",
            "####.#.##",
            "##.#.#.##",
            "#########",
            "....#....",
            "..#####..",
        ],
        "image" => &[
            "#########",
            "######.##",
            "###.#####",
            "##...#.##",
            "#.......#",
            "#########",
        ],
        "audio" => &[
            "...######",
            "...######",
            "...#....#",
            "...#....#",
            ".###..###",
            "####.####",
            "###..###.",
        ],
        "video" => &[
            "#########",
            "###.#####",
            "###..####",
            "###...###",
            "###..####",
            "###.#####",
            "#########",
        ],
        "archive" => &[
            "...##....",
            "....##...",
            "...##....",
            "..#####..",
            "..#...#..",
            "..#####..",
            "...###...",
        ],
        "code" => &[
            ".....#...",
            "..#..#.#.",
            ".#..#...#",
            "..#.#..#.",
            "...#.....",
        ],
        "executable" => &[
            "#########",
            "##.######",
            "###.#####",
            "##.######",
            "#####...#",
            "#########",
        ],
        "font" => &[
            "...###...",
            "..##.##..",
            "..##.##..",
            ".##...##.",
            ".#######.",
            "##.....##",
            "##.....##",
        ],
        "calendar" => &[
            "..#...#..",
            "#########",
            ".........",
            "#########",
            "##.#.#.##",
            "#########",
            "##.#.####",
            "#########",
        ],
        "contacts" => &[
            "#########",
            "##.##...#",
            "#...#####",
            "#...##..#",
            "#########",
        ],
        "drawing" => &[
            "......###",
            "......###",
            ".....+###",
            "....#....",
            "...#.....",
            "###......",
            "###......",
            "###......",
        ],
        "library" => &[
            ".###.###.",
            "#..#.#..#",
            "#..###..#",
            "#..#.#..#",
            ".###.###.",
        ],
        "firmware" => &[
            "..#.#.#..",
            ".#######.",
            "###...###",
            ".##...##.",
            "###...###",
            ".#######.",
            "..#.#.#..",
        ],
        "certificate" => &[
            "..###..", ".#####.", ".#####.", "..###..", ".##.##.", ".##.##.", ".#...#.",
        ],
        "symlink" => &[
            ".....#..", ".....##.", "..######", ".##..##.", ".#...#..", "##......", "##......",
        ],
        "model" => &[
            "...###...",
            ".#######.",
            "#.#####.#",
            "##.###.##",
            "####.####",
            "####.####",
            ".###.###.",
            "...#.#...",
        ],
        "rpm" => &[
            "#########",
            "#########",
            ".#..#..#.",
            ".##...##.",
            ".#.#.#.#.",
            ".##...##.",
            ".#######.",
        ],
        "deb" => &[
            "#########",
            "#########",
            ".###.###.",
            ".##.#..#.",
            ".#.#.##.#",
            ".##...##.",
            ".#######.",
        ],
        "flatpak" => &[
            "...###...",
            ".#######.",
            "#.#####.#",
            "#########",
            "##..#..##",
            "#.##.##.#",
            ".###.###.",
            "...#.#...",
        ],
        "appimage" => &[
            "....#....",
            "...###...",
            "..#####..",
            "....#....",
            ".#######.",
            "###.#.###",
            ".#######.",
            "...###...",
        ],
        "iso" => &[
            "..#####..",
            ".####+##.",
            "####+####",
            "###+.+###",
            "###...###",
            "###+.+###",
            "####+####",
            ".##+####.",
            "..#####..",
        ],
        "apk" => &[
            ".#.....#.",
            "..#...#..",
            "..#####..",
            ".#######.",
            "##.###.##",
            "#########",
            ".#######.",
        ],
        "jar" => &[
            "..#..#...",
            ".#..#....",
            "..#..#...",
            ".######..",
            ".########",
            ".######.#",
            "..####...",
            ".######..",
        ],
        "exe" => &[
            "####.####",
            "####.####",
            "####.####",
            ".........",
            "####.####",
            "####.####",
            "####.####",
        ],
        "json" => &[
            "..##.##..",
            ".#.....#.",
            ".#.....#.",
            "#...#...#",
            ".#.....#.",
            ".#.....#.",
            "..##.##..",
        ],
        "yaml" => &[
            "#####.#..",
            ".........",
            "..###.###",
            ".........",
            "..##.####",
            ".........",
            "....#####",
        ],
        "xml" => &[
            "..#.#.#..",
            ".#.###.#.",
            "#.##.##.#",
            ".#.###.#.",
            "..#.#.#..",
        ],
        "markdown" => &[
            "#########",
            "#########",
            ".........",
            "#.###..#.",
            ".......#.",
            "#.###.###",
            ".......#.",
        ],
        "database" | "odf-db" => &[
            "..#####..",
            ".#######.",
            "#########",
            ".........",
            "#########",
            ".........",
            "#########",
            "..#####..",
        ],
        "patch" => &[
            ".#.......",
            "###.#####",
            ".#.......",
            ".........",
            "###.#####",
        ],
        "log" => &[
            ".###.####",
            "##.#.....",
            "#..#.###.",
            "####.....",
            ".###.####",
        ],
        "systemd" => &[
            "##.....##",
            "#.......#",
            "#..###..#",
            "#..###..#",
            "#..###..#",
            "#.......#",
            "##.....##",
        ],
        "tex" => &[
            ".#######.",
            "..#....#.",
            "...#.....",
            "....#....",
            "...#.....",
            "..#....#.",
            ".#######.",
        ],
        "po" => &[
            "...######",
            "...#++++#",
            "######++#",
            "#....####",
            "#....#...",
            "######...",
            ".#.......",
        ],
        "hex" => &[
            "##.++.##", "##.++.##", "........", "++.##.##", "++.##.##", "........", "##.##.++",
            "##.##.++",
        ],
        "ebook" => &[
            "###...###",
            "####.####",
            "####.####",
            "####.####",
            "####.####",
            ".#######.",
        ],
        "comic" => &[
            "#########",
            "#########",
            ".........",
            "###.#####",
            "###.#####",
            "###.#####",
            "###.#####",
        ],
        "subtitle" => &[
            "#########",
            "#########",
            "##.....##",
            "#########",
            "###...###",
            "#########",
            "..##.....",
        ],
        "playlist" => &[
            "....#####",
            "###.#...#",
            "....#...#",
            "###.#...#",
            "...##..##",
            "##.##..##",
            "...#...#.",
        ],
        "pgp-key" => &[
            ".###.....",
            "#..######",
            "#..######",
            ".###..#.#",
            "......#..",
        ],
        "pgp-encrypted" => &[
            "..#####..",
            ".##...##.",
            ".##...##.",
            ".#######.",
            "###.#.###",
            "###.#.###",
            "#########",
            ".#######.",
        ],
        "svg" => &[
            "...###...",
            "..#####..",
            "...###...",
            "...#.#...",
            ".##...##.",
            "##.....##",
            "##.....##",
        ],
        "torrent" => &[
            "..#####..",
            ".#....##.",
            "#...#....",
            "#...#....",
            "#...#...#",
            "...###..#",
            "....#...#",
            ".##....#.",
            "..#####..",
        ],
        "vm-disk" => &[
            "#########",
            "#.......#",
            "#..###..#",
            "#..###..#",
            "#########",
            "....#....",
            "..#####..",
        ],
        "formula" => &[
            "....#####",
            "....#....",
            "...#..###",
            "##.#.....",
            "..#...###",
            "..#......",
        ],
        "desktop" => &[
            "###.###", "#.#.###", "###.###", ".......", "###.###", "###.#.#", "###.###",
        ],
        _ => &[],
    }
}

/// Each type's mark at 16 px, on whole pixels: `ink` the mark, `page` the
/// page showing through it, `on_ink` a light part on the ink.
#[expect(
    clippy::too_many_lines,
    reason = "one table of drawings reads best whole"
)]
fn mark16(kind: &str, ink: &str, page: &str, on_ink: &str) -> String {
    let plain = |d: &str, width: Option<&str>| {
        let width = width
            .map(|w| format!(r#" stroke-width="{w}""#))
            .unwrap_or_default();
        format!(r#"<path d="{d}" stroke="{ink}"{width}/>"#)
    };
    let box_ = |x: f64, y: f64, w: f64, h: f64, r: f64, colour: &str| {
        format!(r#"<path d="{}" fill="{colour}"/>"#, rounded(x, y, w, h, r))
    };
    let dot = |x: f64, y: f64, r: f64, colour: &str| {
        format!(
            r#"<circle cx="{}" cy="{}" r="{}" fill="{colour}"/>"#,
            num(x),
            num(y),
            float(r)
        )
    };
    let stroked = |d: &str, colour: &str, width: f64| {
        format!(
            r#"<path d="{d}" fill="none" stroke="{colour}" stroke-width="{}" stroke-linecap="round" stroke-linejoin="round"/>"#,
            num(width)
        )
    };
    let filled = |d: &str, colour: &str| format!(r#"<path d="{d}" fill="{colour}"/>"#);
    let frame = |x: f64, y: f64, w: f64, h: f64, r: f64, width: f64| {
        format!(
            r#"<path d="{}" fill="none" stroke="{ink}" stroke-width="{}" stroke-linejoin="round"/>"#,
            rounded(x, y, w, h, r),
            num(width)
        )
    };
    match kind {
        "text" => plain("M5 7.5h6M5 9.5h6M5 11.5h4", None),
        "document" => plain("M5 7h4", Some("2")) + &plain("M5 10.5h6M5 12.5h4", None),
        "spreadsheet" => {
            box_(5.0, 7.0, 6.0, 5.0, 0.0, ink)
                + &format!(r#"<path d="M5 9.5h6M7.5 7v5" stroke="{page}"/>"#)
        }
        "presentation" => box_(5.0, 7.0, 6.0, 4.0, 0.0, ink) + &box_(7.0, 11.0, 2.0, 2.0, 0.0, ink),
        "pdf" => {
            box_(5.0, 6.0, 3.0, 3.0, 0.0, ink) + &plain("M9 6.5h2M9 8.5h2M5 10.5h6M5 12.5h4", None)
        }
        "image" => {
            filled("M6 9h1v1h1v1h2v-1h1v1h1v2H4v-2h1v-1h1z", ink)
                + &box_(9.0, 6.0, 2.0, 2.0, 0.5, ink)
        }
        "audio" => {
            format!(r#"<path d="M7.5 12V7.5l3-.75V11" fill="none" stroke="{ink}"/>"#)
                + &dot(6.5, 12.1, 1.2, ink)
                + &dot(9.5, 11.1, 1.2, ink)
        }
        "video" => box_(5.0, 7.0, 6.0, 5.0, 1.2, ink) + &filled("M7.25 8v3l2.25-1.5z", page),
        "archive" => {
            box_(4.0, 6.0, 8.0, 2.0, 0.0, ink)
                + &box_(5.0, 9.0, 6.0, 4.0, 0.0, ink)
                + &filled("M7 10h2v1H7z", page)
        }
        "code" => {
            box_(4.0, 7.0, 8.0, 5.0, 1.0, ink)
                + &filled(
                    "M6 8h1v1H6zM5 9h1v1H5zM6 10h1v1H6zM9 8h1v1H9zM10 9h1v1h-1zM9 10h1v1H9z",
                    page,
                )
        }
        "font" => stroked("M5 13l2.25-5.75h.5L10 13M5.9 11.2h3.2", ink, 1.1),
        "executable" => {
            box_(5.0, 7.0, 6.0, 5.0, 1.0, ink) + &stroked("M6.5 8.5L8 9.75 6.5 11", on_ink, 0.9)
        }
        "calendar" => {
            box_(5.0, 8.0, 6.0, 5.0, 0.0, ink)
                + &plain("M6.5 6.5V8M9.5 6.5V8", None)
                + &format!(r#"<path d="M5 9.5h6" stroke="{page}" stroke-width=".8"/>"#)
        }
        "contacts" => {
            box_(5.0, 7.0, 6.0, 5.0, 1.0, ink)
                + &dot(7.0, 9.2, 0.9, page)
                + &format!(r#"<path d="M9 8.5h1.5M9 10.5h1.5" stroke="{page}"/>"#)
        }
        "drawing" => {
            stroked("M5 12C5.5 9 9 8 11 9", ink, 1.1)
                + &box_(4.0, 11.0, 2.0, 2.0, 0.3, ink)
                + &box_(10.0, 8.0, 2.0, 2.0, 0.3, ink)
        }
        "library" => frame(4.5, 8.5, 4.0, 3.0, 1.5, 1.0) + &frame(7.5, 8.5, 4.0, 3.0, 1.5, 1.0),
        "firmware" => {
            plain(
                "M6.5 7v1M9.5 7v1M6.5 12v1M9.5 12v1M5 8.5h1M5 10.5h1M10 8.5h1M10 10.5h1",
                None,
            ) + &box_(6.0, 8.0, 4.0, 4.0, 0.6, ink)
        }
        "certificate" => {
            plain("M5 6.5h6", None)
                + &filled("M8.8 12.2L8.4 14L9.5 13.5L10.6 14L10.2 12.2Z", ink)
                + &dot(9.5, 11.0, 1.8, ink)
        }
        "symlink" => stroked(
            "M5.5 12.5c0-2.5 1.5-3.5 4-3.5M8.5 7.5L10 9l-1.5 1.5",
            ink,
            1.1,
        ),
        "model" => {
            filled("M8 7l3 1.7v3.5L8 13.9 5 12.2V8.7z", ink)
                + &filled("M8 7.6l2.2 1.25L8 10.1 5.8 8.85z", page)
        }
        "rpm" => {
            box_(4.0, 6.0, 8.0, 2.0, 0.5, ink)
                + &box_(4.5, 8.5, 7.0, 4.5, 0.6, ink)
                + &dot(8.0, 10.75, 1.3, page)
                + &dot(8.0, 10.75, 0.55, ink)
        }
        "deb" => {
            box_(4.0, 6.0, 8.0, 2.0, 0.5, ink)
                + &box_(4.5, 8.5, 7.0, 4.5, 0.6, ink)
                + &stroked(
                    "M8.2 10.8C8.2 10.1 7.2 10.1 7.2 10.9C7.2 11.8 8.8 12.1 9.3 11.1C9.8 10 8.6 9.2 7.3 9.5",
                    page,
                    0.85,
                )
        }
        "flatpak" => {
            filled("M8 6.5L11.5 8.5V12.5L8 14.5L4.5 12.5V8.5Z", ink)
                + &filled("M8 7.3L10.6 8.8L8 10.3L5.4 8.8Z", page)
                + &stroked("M5.2 10.8L8 12.4L10.8 10.8", page, 0.85)
        }
        "appimage" => {
            stroked("M8 10V6.5M6 8.3L8 6.3L10 8.3", ink, 1.1)
                + &filled("M4.5 10L8 11.7L11.5 10V12.8L8 14.3L4.5 12.8Z", ink)
        }
        "iso" => {
            dot(8.0, 9.75, 3.3, ink)
                + &stroked("M6 8.3A2.4 2.4 0 0 1 8.4 7.4", page, 0.8)
                + &dot(8.0, 9.75, 1.2, page)
        }
        "apk" => {
            stroked("M6.3 8.2L5.3 6.7M9.7 8.2L10.7 6.7", ink, 0.9)
                + &filled(
                    "M4.5 11.5A3.5 3.5 0 0 1 11.5 11.5V12.3A0.7 0.7 0 0 1 10.8 13H5.2A0.7 0.7 0 0 1 4.5 12.3Z",
                    ink,
                )
                + &dot(6.6, 10.6, 0.65, page)
                + &dot(9.4, 10.6, 0.65, page)
        }
        "jar" => {
            stroked("M6.5 7.5V6.3M8.5 7.5V6.3", ink, 0.85)
                + &stroked("M10 9.2H11.2A0.8 0.8 0 0 1 11.2 10.8H10", ink, 0.9)
                + &filled(
                    "M4.8 8.5H10.2V11.2A1.8 1.8 0 0 1 8.4 12.8H6.6A1.8 1.8 0 0 1 4.8 11.2Z",
                    ink,
                )
        }
        "exe" => {
            box_(4.5, 6.5, 7.0, 6.5, 1.0, ink)
                + &format!(r#"<path d="M8 6.5v6.5M4.5 9.75h7" stroke="{page}"/>"#)
        }
        "json" => {
            stroked(
                "M6.8 6.8C5.6 6.8 5.6 7.8 5.6 8.6C5.6 9.3 5 9.75 4.5 9.75C5 9.75 5.6 10.2 5.6 10.9C5.6 11.7 5.6 12.7 6.8 12.7",
                ink,
                1.05,
            ) + &stroked(
                "M9.2 6.8C10.4 6.8 10.4 7.8 10.4 8.6C10.4 9.3 11 9.75 11.5 9.75C11 9.75 10.4 10.2 10.4 10.9C10.4 11.7 10.4 12.7 9.2 12.7",
                ink,
                1.05,
            ) + &dot(8.0, 9.75, 0.9, ink)
        }
        "yaml" => {
            plain("M4.5 7.5h4M6 9.5h2M6 11.5h2M9.5 9.5h2M9.5 11.5h1.5", None)
                + &dot(9.7, 7.5, 0.65, ink)
        }
        "xml" => {
            stroked(
                "M6.3 7.5L4.5 9.75L6.3 12M9.7 7.5L11.5 9.75L9.7 12",
                ink,
                1.0,
            ) + &filled("M8 8L9.6 9.75L8 11.5L6.4 9.75Z", ink)
        }
        "markdown" => {
            box_(4.5, 6.5, 7.0, 1.8, 0.6, ink)
                + &plain("M4.5 9.75h3.5M4.5 11.75h3", None)
                + &stroked("M10 9v3.5M8.7 11.2L10 12.6L11.3 11.2", ink, 0.95)
        }
        "database" | "odf-db" => {
            filled(
                "M4.5 7.5A3.5 1.2 0 1 0 11.5 7.5A3.5 1.2 0 1 0 4.5 7.5Z",
                ink,
            ) + &filled(
                "M4.5 8.8C4.5 9.8 11.5 9.8 11.5 8.8V10.4C11.5 11.4 4.5 11.4 4.5 10.4Z",
                ink,
            ) + &filled(
                "M4.5 11.2C4.5 12.2 11.5 12.2 11.5 11.2V12.6C11.5 13.6 4.5 13.6 4.5 12.6Z",
                ink,
            )
        }
        "patch" => {
            stroked("M5.8 7.2v2.6M4.5 8.5h2.6M4.5 11.5h2.6", ink, 0.95)
                + &plain("M8.5 8.5h3M8.5 11.5h3", None)
        }
        "log" => {
            dot(6.2, 9.75, 2.1, ink)
                + &stroked("M6.2 8.6V9.8L7.1 10.3", page, 0.75)
                + &plain("M9.3 8h2.2M9.3 9.75h1.8M9.3 11.5h2.2", None)
        }
        "systemd" => {
            stroked("M6 7H4.7V12.5H6M10 7H11.3V12.5H10", ink, 1.0) + &dot(8.0, 9.75, 1.5, ink)
        }
        "tex" => stroked("M10.5 7.5V6.7H5.5L8.4 9.75L5.5 12.8H10.5V12", ink, 1.05),
        "po" => {
            fill_with(&rounded(7.0, 6.5, 4.5, 3.5, 1.0), ink, r#" opacity="0.55""#)
                + &box_(4.5, 8.5, 5.0, 3.8, 1.0, ink)
                + &filled("M5.5 12L4.8 13.4L6.8 12.2Z", ink)
                + &format!(r#"<path d="M5.7 10.4h2.6" stroke="{page}" stroke-width="0.9"/>"#)
        }
        "hex" => [
            (0, 0, true),
            (1, 0, false),
            (2, 0, true),
            (0, 1, false),
            (1, 1, true),
            (2, 1, true),
            (0, 2, true),
            (1, 2, true),
            (2, 2, false),
        ]
        .into_iter()
        .map(|(col, row, solid)| {
            let x = 4.5 + f64::from(col) * 2.5;
            let y = 6.5 + f64::from(row) * 2.3;
            let tile = rounded(x, y, 1.9, 1.8, 0.4);
            if solid {
                fill(&tile, ink)
            } else {
                fill_with(&tile, ink, r#" opacity="0.38""#)
            }
        })
        .collect(),
        "ebook" => {
            filled(
                "M4.5 7.5C6 7 7.2 7.3 8 8.2V12.8C7.2 12 6 11.7 4.5 12.2Z",
                ink,
            ) + &filled(
                "M11.5 7.5C10 7 8.8 7.3 8 8.2V12.8C8.8 12 10 11.7 11.5 12.2Z",
                ink,
            ) + &format!(r#"<path d="M8 8.2v4.6" stroke="{page}" stroke-width="0.9"/>"#)
        }
        "comic" => {
            box_(4.5, 6.5, 7.0, 2.6, 0.5, ink)
                + &box_(4.5, 10.0, 2.8, 3.0, 0.5, ink)
                + &box_(8.2, 10.0, 3.3, 3.0, 0.5, ink)
        }
        "subtitle" => {
            box_(4.5, 7.0, 7.0, 5.0, 1.0, ink)
                + &filled("M6 11.8L5.2 13.3L7.5 11.8Z", ink)
                + &format!(
                    r#"<path d="M5.7 8.8h4.6M6.5 10.4h3" stroke="{page}" stroke-width="0.9"/>"#
                )
        }
        "playlist" => {
            plain("M4.5 7.5h3M4.5 9.5h2.5M4.5 11.5h2", None)
                + &format!(r#"<path d="M8.8 11.6V7.5l2.6-.6V10.8" fill="none" stroke="{ink}"/>"#)
                + &dot(8.0, 11.7, 1.0, ink)
                + &dot(10.6, 10.9, 1.0, ink)
        }
        "pgp-key" => {
            format!(
                r#"<circle cx="6.2" cy="9.75" r="2" fill="none" stroke="{ink}" stroke-width="1.2"/>"#
            ) + &stroked("M8.2 9.75h3.3M10.2 9.75v1.8M11.5 9.75v1.3", ink, 1.1)
        }
        "pgp-encrypted" => {
            stroked("M6.3 9V7.8A1.7 1.7 0 0 1 9.7 7.8V9", ink, 1.1)
                + &box_(5.0, 8.8, 6.0, 4.4, 1.0, ink)
                + &dot(8.0, 10.6, 0.75, page)
                + &format!(r#"<path d="M8 11v1.2" stroke="{page}" stroke-width="0.9"/>"#)
        }
        "svg" => {
            stroked("M5 12C5.5 9.2 10.5 9.2 11 12", ink, 1.0)
                + &box_(4.2, 11.2, 1.8, 1.8, 0.3, ink)
                + &box_(10.0, 11.2, 1.8, 1.8, 0.3, ink)
                + &filled("M8 9.8L6.5 7.4L7.2 6.2H8.8L9.5 7.4Z", ink)
        }
        "torrent" => {
            stroked(
                "M4.9 10.2A3.15 3.15 0 0 1 10.2 7.5M10.1 6.4L10.2 7.5L9.1 7.8\
                 M11.1 9.3A3.15 3.15 0 0 1 5.8 12M5.9 13.1L5.8 12L6.9 11.7",
                ink,
                0.9,
            ) + &stroked("M8 8V11.3M6.8 10.1L8 11.3L9.2 10.1", ink, 0.95)
        }
        "vm-disk" => {
            frame(4.5, 6.8, 7.0, 4.8, 0.9, 1.0)
                + &plain("M8 11.6V13M6.3 13h3.4", None)
                + &box_(6.8, 8.2, 2.4, 2.0, 0.4, ink)
        }
        "formula" => {
            stroked("M4.5 10.2h1.2l1.2 2.4L8.5 7.2H11.5", ink, 1.05)
                + &plain("M9 9.5h2.2M9 11.3h2.2", None)
        }
        "desktop" => {
            box_(4.5, 6.5, 2.8, 2.8, 0.8, ink)
                + &box_(8.7, 6.5, 2.8, 2.8, 0.8, ink)
                + &box_(4.5, 10.2, 2.8, 2.8, 0.8, ink)
                + &box_(8.7, 10.2, 2.8, 2.8, 0.8, ink)
        }
        _ => String::new(),
    }
}

fn icon64(kind: &str, sheet: &Tones, mark: &Tones, dashed: bool) -> String {
    let palette = SheetPalette::from_tones(sheet, mark);
    svg(
        &sheet64(&palette, &mark64(kind, mark, &sheet.page), dashed),
        64,
    )
}

fn icon24(kind: &str, sheet: &Tones, mark: &Tones, dashed: bool) -> String {
    let palette = SheetPalette::from_tones(sheet, mark);
    let rows = mark24(kind);
    let glyph = if rows.is_empty() {
        String::new()
    } else {
        pixels::set(rows, (12.0, 14.5), &mark.ink, None)
    };
    svg(&sheet24(&palette, &glyph, dashed), 24)
}

fn icon16(kind: &str, sheet: &Tones, mark: &Tones) -> String {
    svg(
        &(sheet16(&sheet.page, &mark.fold) + &mark16(kind, &mark.ink, &sheet.page, &mark.pale)),
        16,
    )
}

fn image_missing(theme: &Theme) -> io::Result<()> {
    let deep = gr::DEEP;
    let pink = Tones::app("pink");
    let frame = |x: f64, y: f64, w: f64, h: f64, r: f64, width: f64| {
        format!(
            r#"<path d="{}" fill="none" stroke="{deep}" stroke-width="{}" stroke-linejoin="round"/>"#,
            rounded(x, y, w, h, r),
            num(width)
        )
    };
    let dot = |x: f64, y: f64, r: &str| {
        format!(
            r#"<circle cx="{}" cy="{}" r="{r}" fill="{}"/>"#,
            num(x),
            num(y),
            pink.base
        )
    };
    let cross = |d: &str, width: f64| line(d, &pink.pale, width, "round");
    let mark_64 = frame(19.0, 27.5, 26.0, 20.0, 4.0, 2.4)
        + &fill("M22 44.5L28.5 36.8L33 41.8L36 38.6L42 44.5Z", deep);
    let badge_64 = dot(44.0, 48.0, "8") + &cross("M41 45l6 6M47 45l-6 6", 2.2);
    theme.write(
        "scalable",
        "status",
        "image-missing",
        &svg(
            &(sheet64(&SheetPalette::GRAPHITE, &mark_64, false) + &badge_64),
            64,
        ),
    )?;
    let mark_24 = frame(7.0, 10.5, 10.0, 8.0, 1.5, 1.3)
        + &fill("M8 17.5l2.5-3 1.75 2 1.25-1.25 2.5 2.25z", deep);
    let badge_24 = dot(16.5, 17.5, "3.8") + &cross("M15 16l3 3M18 16l-3 3", 1.3);
    theme.write(
        "24x24",
        "status",
        "image-missing",
        &svg(
            &(sheet24(&SheetPalette::GRAPHITE, &mark_24, false) + &badge_24),
            24,
        ),
    )?;
    theme.write(
        "16x16",
        "status",
        "image-missing",
        &svg(
            &(sheet16(gr::PAGE, gr::LIGHT)
                + &fill("M5 10h1v1h1v1h2v-1h1v1h1v1H4v-2h1z", deep)
                + &dot(11.5, 11.5, "3.0")
                + &cross("M10.2 10.2l2.6 2.6M12.8 10.2l-2.6 2.6", 1.1)),
            16,
        ),
    )
}

/// Writes every file type, its templates and the names linked to it, and
/// the icon for a missing picture.
pub fn write(theme: &Theme) -> io::Result<()> {
    for size in ["scalable", "24x24", "16x16"] {
        theme.clear(size, "mimetypes")?;
        theme.clear(size, "status")?;
    }
    for (kind, name, hue) in TYPES {
        let sheet = Tones::of(hue);
        let mark = Tones::app(hue);
        theme.write(
            "scalable",
            "mimetypes",
            name,
            &icon64(kind, &sheet, &mark, false),
        )?;
        theme.write(
            "24x24",
            "mimetypes",
            name,
            &icon24(kind, &sheet, &mark, false),
        )?;
        theme.write("16x16", "mimetypes", name, &icon16(kind, &sheet, &mark))?;
        if TEMPLATES.contains(&kind) {
            let template = format!("{name}-template");
            theme.write(
                "scalable",
                "mimetypes",
                &template,
                &icon64(kind, &sheet, &mark, true),
            )?;
            theme.write(
                "24x24",
                "mimetypes",
                &template,
                &icon24(kind, &sheet, &mark, true),
            )?;
            theme.link("16x16", "mimetypes", &template, name)?;
        }
    }
    image_missing(theme)?;
    for size in ["scalable", "24x24", "16x16"] {
        for (target, names) in LINKS {
            for name in names {
                theme.link(size, "mimetypes", name, target)?;
            }
        }
    }
    for context in ["mimetypes", "status"] {
        theme.mirror("16x16", context)?;
        theme.mirror("24x24", context)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use resvg::usvg;

    use super::*;

    fn assert_valid_svg(label: &str, doc: &str) {
        assert!(
            !doc.contains("<rect"),
            "{label} must not emit <rect> elements"
        );
        assert!(
            !doc.contains("<text"),
            "{label} must not emit <text> elements"
        );
        assert!(
            !doc.contains("var(--"),
            "{label} must not emit CSS custom properties"
        );
        let mut ids = HashSet::new();
        for part in doc.split(r#" id=""#).skip(1) {
            let (id, _) = part
                .split_once('"')
                .expect("id attribute has a closing quote");
            assert!(ids.insert(id), "{label} has duplicate SVG id `{id}`");
        }
        usvg::Tree::from_str(doc, &usvg::Options::default())
            .unwrap_or_else(|error| panic!("{label} failed usvg parse: {error}"));
    }

    #[test]
    fn canonical_and_link_names_are_unique_and_resolved() {
        let mut kinds = HashSet::new();
        let mut canonical = HashSet::new();
        let mut emitted = HashSet::new();
        for (kind, name, _) in TYPES {
            assert!(kinds.insert(kind), "duplicate kind `{kind}` in TYPES");
            assert!(
                canonical.insert(name),
                "duplicate canonical name `{name}` in TYPES"
            );
            assert!(
                emitted.insert(name.to_owned()),
                "duplicate emitted name `{name}`"
            );
            if TEMPLATES.contains(&kind) {
                let template = format!("{name}-template");
                assert!(
                    emitted.insert(template.clone()),
                    "duplicate template name `{template}`"
                );
            }
        }
        let mut links = HashSet::new();
        for (target, names) in LINKS {
            if !target.starts_with("../") {
                assert!(
                    canonical.contains(target),
                    "LINKS target `{target}` is not a canonical name in TYPES"
                );
            }
            for &name in names {
                assert!(links.insert(name), "duplicate link name `{name}` in LINKS");
                assert!(
                    !emitted.contains(name),
                    "link name `{name}` collides with a canonical name"
                );
            }
        }
    }

    #[test]
    fn every_canonical_type_renders_valid_svgs_at_all_sizes() {
        for (kind, name, hue) in TYPES {
            let sheet = Tones::of(hue);
            let mark = Tones::app(hue);
            if kind != "blank" {
                assert!(
                    !mark64(kind, &mark, &sheet.page).is_empty(),
                    "{name} missing mark64"
                );
                assert!(!mark24(kind).is_empty(), "{name} missing mark24");
                assert!(
                    !mark16(kind, &mark.ink, &sheet.page, &mark.pale).is_empty(),
                    "{name} missing mark16"
                );
            }
            assert_valid_svg(&format!("{name} 64"), &icon64(kind, &sheet, &mark, false));
            assert_valid_svg(&format!("{name} 24"), &icon24(kind, &sheet, &mark, false));
            assert_valid_svg(&format!("{name} 16"), &icon16(kind, &sheet, &mark));
            if TEMPLATES.contains(&kind) {
                assert_valid_svg(
                    &format!("{name}-template 64"),
                    &icon64(kind, &sheet, &mark, true),
                );
                assert_valid_svg(
                    &format!("{name}-template 24"),
                    &icon24(kind, &sheet, &mark, true),
                );
            }
        }
    }
}
