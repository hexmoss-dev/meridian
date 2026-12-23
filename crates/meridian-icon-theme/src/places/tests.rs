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
