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
