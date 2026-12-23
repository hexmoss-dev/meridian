use std::collections::HashSet;

use resvg::usvg;

use super::*;

#[test]
fn app_icon_names_and_aliases_are_unique_and_valid_svgs() {
    let icons = all_icons();
    let mut canonical = HashSet::new();
    for (name, body) in &icons {
        assert!(
            canonical.insert(*name),
            "duplicate canonical app icon: {name}"
        );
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
        usvg::Tree::from_data(doc.as_bytes(), &usvg::Options::default())
            .unwrap_or_else(|err| panic!("{name}: usvg parse failed: {err}"));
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
