use std::collections::HashSet;

use resvg::usvg;

use crate::draw::tests::{assert_gpu_paintable, assert_no_unused_defs, ink_bounds};

use super::*;

fn assert_valid_app_svg(name: &str, body: &str) -> usvg::Tree {
    let doc = svg(body, 64);
    assert!(!doc.contains("var(--"), "{name}: unresolved CSS var");
    assert!(!doc.contains("<text"), "{name}: embedded <text>");
    assert!(!doc.contains("<filter"), "{name}: SVG filter");
    assert!(
        !doc.contains("ground-shadow"),
        "{name}: must not include a grounding shadow"
    );
    assert!(
        !(doc.contains("<rect") && (doc.contains("rx=") || doc.contains("ry="))),
        "{name}: circular <rect rx> instead of draw::rr"
    );
    assert_no_unused_defs(name, &doc);
    let tree = usvg::Tree::from_data(doc.as_bytes(), &usvg::Options::default())
        .unwrap_or_else(|err| panic!("{name}: usvg parse failed: {err}"));
    assert_gpu_paintable(name, &tree);
    tree
}

#[test]
fn app_icon_names_and_aliases_are_unique_and_valid_svgs() {
    let mark_body = mark();
    assert!(
        mark_body.contains(r#"id="scmf""#) && mark_body.contains(r#"id="scmn""#),
        "meridian.svg must include subtle contour strokes on both arches"
    );
    assert_valid_app_svg("meridian", &mark_body);
    assert_valid_app_svg("org.hexmoss.meridian.Settings", &settings());

    let icons = all_icons();
    let mut canonical = HashSet::new();
    for (name, body) in &icons {
        assert!(
            canonical.insert(*name),
            "duplicate canonical app icon: {name}"
        );
        let tree = assert_valid_app_svg(name, body);
        if *name == "lact" {
            assert!(
                !body.contains(r##"stop-color="#000000""##),
                "lact must not use pure #000000 gradient stops"
            );
        }
        if *name == "rnote" {
            let bounds = ink_bounds(tree.root()).expect("rnote has visible ink");
            assert!(
                bounds.left() >= 4.0
                    && bounds.top() >= 4.0
                    && bounds.right() <= 60.0
                    && bounds.bottom() <= 60.0,
                "rnote exceeds safe bounds 4..60 (got {:.2},{:.2}..{:.2},{:.2})",
                bounds.left(),
                bounds.top(),
                bounds.right(),
                bounds.bottom()
            );
        }
    }

    let mut seen_aliases = HashSet::new();
    for (target, aliases) in all_links() {
        assert!(
            canonical.contains(target) || target.starts_with("../"),
            "app alias target missing: {target}"
        );
        for alias in aliases {
            assert!(
                !canonical.contains(alias),
                "app alias collides with canonical icon: {alias}"
            );
            assert!(seen_aliases.insert(*alias), "duplicate app alias: {alias}");
        }
    }
}
