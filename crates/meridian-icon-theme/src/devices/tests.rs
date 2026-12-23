use std::collections::HashSet;

use resvg::usvg;

use crate::draw::tests::{assert_gpu_paintable, assert_no_unused_defs};

use super::*;

const ACCENT_ITEMS: [&str; 15] = [
    "battery",
    "computer",
    "input-dialpad",
    "input-keyboard",
    "multimedia-player",
    "network-vpn",
    "network-wireless",
    "network-workgroup",
    "pda",
    "phone",
    "scanner",
    "tablet",
    "uninterruptible-power-supply",
    "video-display",
    "video-television",
];

fn test_pen() -> Pen {
    Pen {
        accent: Tones::of("teal"),
        amber: Tones::of("amber"),
        blue: Tones::of("blue"),
        lit: Tones::of("green").base,
        recording: Tones::of("pink").base,
    }
}

#[test]
fn devices_have_matching_64_and_24_names_including_encrypted_drives() {
    let pen = test_pen();
    let names64: Vec<&str> = pen.devices64().into_iter().map(|(name, _)| name).collect();
    let names24: Vec<&str> = pen.devices24().into_iter().map(|(name, _)| name).collect();
    assert_eq!(names64, names24);
    assert!(names64.contains(&"drive-harddisk-encrypted"));
    assert!(names64.contains(&"drive-removable-media-encrypted"));

    let canonical: HashSet<&str> = names64.iter().copied().collect();
    assert_eq!(canonical.len(), names64.len());

    let mut linked = HashSet::new();
    for (target, link) in LINKS {
        assert!(
            canonical.contains(target),
            "link target `{target}` is not a canonical device"
        );
        assert!(
            !canonical.contains(link),
            "link name `{link}` collides with a canonical device"
        );
        assert!(linked.insert(link), "duplicate link name `{link}`");
    }

    let mut aliased = HashSet::new();
    for (alias, _) in SYMBOLIC_ALIASES {
        assert!(
            canonical.contains(alias),
            "symbolic alias `{alias}` is not a canonical device"
        );
        assert!(aliased.insert(alias), "duplicate symbolic alias `{alias}`");
    }

    let places64: Vec<&str> = pen.places64().into_iter().map(|(name, _)| name).collect();
    let places24: Vec<&str> = pen.places24().into_iter().map(|(name, _)| name).collect();
    assert_eq!(places64, places24);
}

#[test]
fn generated_device_svgs_have_no_unused_defs_or_phantom_accents() {
    let pen = test_pen();
    let accent_set: HashSet<&str> = ACCENT_ITEMS.into_iter().collect();
    for (size, items) in [
        (64, pen.devices64()),
        (64, pen.places64()),
        (24, pen.devices24()),
        (24, pen.places24()),
    ] {
        for (name, body) in items {
            let label = format!("{name}@{size}");
            let doc = svg(&body, size);
            assert!(
                !doc.contains("var(--"),
                "{label} must not use CSS custom properties"
            );
            assert!(
                !doc.contains("<rect"),
                "{label} must use path primitives instead of <rect>"
            );
            assert!(
                !doc.contains("ground-shadow"),
                "{label} must not include a grounding shadow"
            );
            assert_no_unused_defs(&label, &doc);
            let expects_accent = accent_set.contains(name);
            let has_accent = doc.contains(r#"class="accent"#);
            assert_eq!(
                has_accent, expects_accent,
                "{label} accent class mismatch (expected {expects_accent}, got {has_accent})"
            );
            let tree = usvg::Tree::from_data(doc.as_bytes(), &usvg::Options::default())
                .unwrap_or_else(|err| panic!("{label} failed usvg parse: {err}"));
            assert_gpu_paintable(&label, &tree);
        }
    }
}
