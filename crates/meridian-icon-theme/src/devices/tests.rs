use std::collections::HashSet;

use super::*;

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
fn generated_device_svgs_parse_with_unique_ids_and_no_css_vars_or_rounded_rects() {
    let pen = test_pen();
    for (size, items) in [
        (64, pen.devices64()),
        (64, pen.places64()),
        (24, pen.devices24()),
        (24, pen.places24()),
    ] {
        for (name, body) in items {
            let doc = svg(&body, size);
            assert!(
                !doc.contains("var(--"),
                "{name}@{size} must not use CSS custom properties"
            );
            assert!(
                !doc.contains("<rect"),
                "{name}@{size} must use path primitives instead of <rect>"
            );
            assert!(
                !doc.contains("ground-shadow"),
                "{name}@{size} must not include a grounding shadow"
            );
            let mut ids = HashSet::new();
            for part in doc.split(" id=\"").skip(1) {
                let id = part
                    .split('"')
                    .next()
                    .expect("id attribute has a closing quote");
                assert!(ids.insert(id), "{name}@{size} has duplicate defs id `{id}`");
            }
            resvg::usvg::Tree::from_data(doc.as_bytes(), &resvg::usvg::Options::default())
                .unwrap_or_else(|err| panic!("{name}@{size} failed usvg parse: {err}"));
        }
    }
}
