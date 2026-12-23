use std::collections::HashSet;

use resvg::usvg;

use crate::draw::tests::{assert_gpu_paintable, assert_no_unused_defs, ink_bounds};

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
    assert!(
        !doc.contains(r#"id="rcm""#) && !doc.contains(r#"id="rcm2""#),
        "{label} must not emit redundant nested sheet clipPath"
    );
    assert_no_unused_defs(label, doc);
    let tree = usvg::Tree::from_str(doc, &usvg::Options::default())
        .unwrap_or_else(|error| panic!("{label} failed usvg parse: {error}"));
    assert_gpu_paintable(label, &tree);
}

#[test]
fn small_sheets_snap_to_integer_pixel_edges() {
    let sheet = Tones::of("blue");
    let mark = Tones::app("blue");

    let doc24 = icon24("blank", &sheet, &mark, false);
    let tree24 = usvg::Tree::from_str(&doc24, &usvg::Options::default()).expect("24px blank");
    let Some(usvg::Node::Group(clipped)) = tree24.root().children().first() else {
        panic!("sheet24 starts with clipped sheet group");
    };
    let b24 = clipped
        .children()
        .first()
        .and_then(usvg::Node::abs_bounding_box)
        .expect("sheet24 base fill has bounds");
    assert!(
        (b24.left() - 4.0).abs() < 0.02,
        "sheet24 left {}",
        b24.left()
    );
    assert!((b24.top() - 2.0).abs() < 0.02, "sheet24 top {}", b24.top());
    assert!(
        (b24.right() - 20.0).abs() < 0.02,
        "sheet24 right {}",
        b24.right()
    );
    assert!(
        (b24.bottom() - 22.0).abs() < 0.02,
        "sheet24 bottom {}",
        b24.bottom()
    );
    let contour24 = tree24
        .root()
        .children()
        .last()
        .and_then(|node| match node {
            usvg::Node::Path(path) => path.abs_stroke_bounding_box(),
            _ => None,
        })
        .expect("sheet24 outer contour has stroke bounds");
    assert!(
        (contour24.left() - 4.0).abs() < 0.02
            && (contour24.top() - 2.0).abs() < 0.02
            && (contour24.right() - 20.0).abs() < 0.02
            && (contour24.bottom() - 22.0).abs() < 0.02,
        "sheet24 contour bounds {:.2},{:.2}..{:.2},{:.2}",
        contour24.left(),
        contour24.top(),
        contour24.right(),
        contour24.bottom()
    );

    let doc16 = icon16("blank", &sheet, &mark);
    let tree16 = usvg::Tree::from_str(&doc16, &usvg::Options::default()).expect("16px blank");
    let b16 = ink_bounds(tree16.root()).expect("16px blank has bounds");
    assert!(
        (b16.left() - 3.0).abs() < 0.02,
        "sheet16 left {}",
        b16.left()
    );
    assert!((b16.top() - 1.0).abs() < 0.02, "sheet16 top {}", b16.top());
    assert!(
        (b16.right() - 13.0).abs() < 0.02,
        "sheet16 right {}",
        b16.right()
    );
    assert!(
        (b16.bottom() - 15.0).abs() < 0.02,
        "sheet16 bottom {}",
        b16.bottom()
    );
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
