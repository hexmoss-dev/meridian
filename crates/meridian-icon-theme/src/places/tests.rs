use resvg::usvg;

use crate::draw::tests::{assert_gpu_paintable, assert_no_unused_defs, ink_bounds};

use super::*;

fn assert_valid_place_svg(label: &str, doc: &str, check_safe_bounds: bool) {
    assert!(!doc.contains("<rect"), "{label}: must not emit <rect>");
    assert!(!doc.contains("<text"), "{label}: must not emit <text>");
    assert!(!doc.contains("var(--"), "{label}: must not emit CSS vars");
    assert!(
        !doc.contains("ground-shadow"),
        "{label}: must not include a grounding shadow"
    );
    assert_no_unused_defs(label, doc);
    let tree = usvg::Tree::from_str(doc, &usvg::Options::default())
        .unwrap_or_else(|err| panic!("{label}: failed usvg parse: {err}"));
    assert_gpu_paintable(label, &tree);
    if check_safe_bounds {
        let bounds = ink_bounds(tree.root()).expect("place has visible ink");
        assert!(
            bounds.left() >= 4.0
                && bounds.top() >= 4.0
                && bounds.right() <= 60.0
                && bounds.bottom() <= 60.0,
            "{label}: exceeds safe bounds 4..60 (got {:.2},{:.2}..{:.2},{:.2})",
            bounds.left(),
            bounds.top(),
            bounds.right(),
            bounds.bottom()
        );
    }
}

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

#[test]
fn generated_place_svgs_parse_cleanly_and_keep_safe_bounds() {
    let tones = Tones::of("teal");
    let ink = Ink::accent(&tones);
    let closed_shell = folder(&tones);
    let open_shell = open(&tones);
    let closed24 = folder24(&tones);
    let open24_shell = open24(&tones);

    assert_valid_place_svg("folder@64", &svg(&closed_shell, 64), true);
    assert_valid_place_svg("folder-open@64", &svg(&open_shell, 64), true);
    assert_valid_place_svg("folder@24", &svg(&closed24, 24), false);
    assert_valid_place_svg("folder-open@24", &svg(&open24_shell, 24), false);
    assert_valid_place_svg("user-trash@64", &svg(&trash(), 64), true);
    assert_valid_place_svg("user-trash-full@64", &svg(&trash_full(), 64), true);
    assert_valid_place_svg("user-trash@24", &svg(&trash24(), 24), false);
    assert_valid_place_svg("user-trash-full@24", &svg(&trash_full24(), 24), false);

    for (name, emblem) in emblems(&ink) {
        let (_, rows) = emblems24::EMBLEMS
            .iter()
            .find(|(drawn, _)| *drawn == name)
            .unwrap_or_else(|| panic!("{name} has no 24 px emblem"));
        let large = svg(&format!("{closed_shell}{emblem}"), 64);
        let small = svg(
            &format!("{closed24}{}", emblem24(rows, (12.0, 14.0), &tones)),
            24,
        );
        assert_valid_place_svg(&format!("{name}@64"), &large, true);
        assert_valid_place_svg(&format!("{name}@24"), &small, false);
        if let Some((open_name, _)) = OPEN_VARIANTS.iter().find(|(_, base)| *base == name) {
            let open_large = svg(&format!("{open_shell}{}", open_emblem(&emblem)), 64);
            let open_small = svg(
                &format!("{open24_shell}{}", emblem24(rows, (12.0, 16.0), &tones)),
                24,
            );
            assert_valid_place_svg(&format!("{open_name}@64"), &open_large, true);
            assert_valid_place_svg(&format!("{open_name}@24"), &open_small, false);
        }
    }
}
