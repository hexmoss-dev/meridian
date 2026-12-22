use super::*;
use crate::Typesetter;

#[test]
fn a_family_not_installed_sets_digits_and_spaces_as_its_letters() {
    let mut typesetter = Typesetter::default();
    let font = Font::from_description("No Such Family At All 11");
    let set = typesetter.set("Mono 11", &font, None);
    let sources: Vec<_> = set
        .runs
        .iter()
        .map(|run| typesetter.source(&run.font))
        .collect();
    assert!(
        sources.windows(2).all(|pair| pair[0] == pair[1]),
        "{sources:?}"
    );
}

#[test]
fn text_is_set_as_much_larger_as_the_session_asks() {
    let mut typesetter = Typesetter::default();
    let interface = Font::BODY;
    let other = Font::from_description("DejaVu Serif 11");
    let size = |typesetter: &mut Typesetter, font: &Font| {
        let set = typesetter.set("Mg", font, None);
        set.runs[0].size
    };
    assert!(!typesetter.follow_session("", 1.0));
    assert!((size(&mut typesetter, &interface) - interface.pixels()).abs() < 0.01);
    assert!(typesetter.follow_session("Noto Sans 22", 1.0));
    assert!((size(&mut typesetter, &interface) - 2.0 * interface.pixels()).abs() < 0.01);
    let heading = Font::HEADING;
    assert!((size(&mut typesetter, &heading) - 2.0 * heading.pixels()).abs() < 0.01);
    assert!((size(&mut typesetter, &other) - other.pixels()).abs() < 0.01);
    assert!(typesetter.follow_session("Noto Sans 11", 1.5));
    assert!((size(&mut typesetter, &other) - 1.5 * other.pixels()).abs() < 0.01);
    assert!(!typesetter.follow_session("Noto Sans 11", 1.5));
}

#[test]
fn a_description_parts_into_its_family_styles_and_size() {
    assert_eq!(
        Font::parts("Noto Sans Bold Italic 11"),
        (
            "Noto Sans".to_owned(),
            vec!["Bold".to_owned(), "Italic".to_owned()],
            Some("11".to_owned())
        )
    );
    assert_eq!(
        Font::parts("Monospace"),
        ("Monospace".to_owned(), Vec::new(), None)
    );
}

#[test]
fn a_description_names_families_style_and_size() {
    let font = Font::from_description("Noto Sans Semi-Bold Italic 11");
    assert_eq!(
        font.families[..],
        [FontFamilyName::Named("Noto Sans".into())]
    );
    assert_eq!(font.weight, FontWeight::SEMI_BOLD);
    assert_eq!(font.style, FontStyle::Italic);
    assert!((font.size - 11.0 * 96.0 / 72.0).abs() < 1e-4);

    let font = Font::from_description("Cantarell, monospace Condensed 14px @wght=650 #tnum=1,zero");
    assert_eq!(
        font.families[..],
        [
            FontFamilyName::Named("Cantarell".into()),
            FontFamilyName::Generic(GenericFamily::Monospace)
        ]
    );
    assert_eq!(font.width, FontWidth::CONDENSED);
    assert!((font.size - 14.0).abs() < 1e-4);
    assert_eq!(
        font.variations,
        [FontVariation::new(Tag::new(b"wght"), 650.0)]
    );
    assert_eq!(
        font.features,
        [
            FontFeature::new(Tag::new(b"tnum"), 1),
            FontFeature::new(Tag::new(b"zero"), 1)
        ]
    );
}

#[test]
fn a_description_leaving_things_out_is_the_regular_face_at_ten_points() {
    let font = Font::from_description("Sans");
    assert_eq!(
        font.families[..],
        [FontFamilyName::Generic(GenericFamily::SansSerif)]
    );
    assert_eq!(font.weight, FontWeight::NORMAL);
    assert!((font.size - 10.0 * 96.0 / 72.0).abs() < 1e-4);
    assert_eq!(Font::from_description("").families.as_ref(), []);
    // A family whose name ends in a style word keeps the rest.
    let font = Font::from_description("Noto Sans Bold");
    assert_eq!(
        font.families[..],
        [FontFamilyName::Named("Noto Sans".into())]
    );
    assert_eq!(font.weight, FontWeight::BOLD);
}

#[test]
fn a_font_is_written_as_the_description_it_would_be_read_from() {
    assert_eq!(Font::BODY.to_string(), "11");
    assert_eq!(Font::HEADING.to_string(), "Bold 11");
    assert_eq!(Font::LARGE_TITLE.to_string(), "ExtraBold 26");
    assert_eq!(
        Font::MONOSPACE.size(9.0).tabular().to_string(),
        "monospace 9 #tnum=1"
    );
    let font = Font::from_description("Noto Sans Semi-Bold Italic 9.5");
    assert_eq!(font.to_string(), "Noto Sans SemiBold Italic 9.5");
    assert_eq!(Font::from_description(&font.to_string()), font);

    let full = Font::from_description(
        "Cantarell, monospace Condensed Book Oblique 14px @wght=650,wdth=90 #tnum=1,zero=1,ss01=1",
    );
    assert_eq!(Font::from_description(&full.to_string()), full);

    let arbitrary = Font::from_description("Inter 11").weight(Weight::new(450.0));
    let reparsed = Font::from_description(&arbitrary.to_string());
    assert_eq!(reparsed.weight, Weight::new(450.0));
    assert_eq!(reparsed.to_string(), arbitrary.to_string());

    let slanted = Font::from_description("Inter Oblique=-10 12");
    assert_eq!(slanted.style, FontStyle::Oblique(Some(-10.0)));
    assert_eq!(Font::from_description(&slanted.to_string()), slanted);
}

#[test]
fn a_run_s_font_is_found_back_by_its_file() {
    let mut typesetter = Typesetter::default();
    let set = typesetter.set("Meridian", &sans(), None);
    let run = &set.runs[0];
    let (path, index) = typesetter.source(&run.font).expect("a file");
    let data = std::fs::read(&path).expect("the file");
    assert_eq!(index, run.font.index);
    assert_eq!(data, run.font.data.data(), "the bytes laid out with");
    assert_eq!(typesetter.source(&run.font), Some((path, index)), "kept");
}

#[test]
fn session_fonts_emoji_stack_borrows_interface_and_prepends_emoji() {
    let emoji = FontFamilyName::Generic(GenericFamily::Emoji);
    let sans = FontFamilyName::Generic(GenericFamily::SansSerif);
    let mono = FontFamilyName::Generic(GenericFamily::Monospace);
    let body = Font::BODY;
    let monospace = Font::MONOSPACE;

    let default_session = SessionFonts::default();
    let borrowed = default_session.emoji_stack_for(&body);
    assert!(matches!(borrowed, Cow::Borrowed(_)));
    assert_eq!(borrowed.as_ref(), &[emoji.clone(), sans.clone()]);

    let custom = SessionFonts::from_interface("Inter 11", 1.0);
    let custom_borrowed = custom.emoji_stack_for(&body);
    assert!(matches!(custom_borrowed, Cow::Borrowed(_)));
    assert_eq!(custom_borrowed.first(), Some(&emoji));
    assert_eq!(
        custom_borrowed
            .iter()
            .filter(|family| **family == emoji)
            .count(),
        1
    );

    let mono_borrowed = custom.emoji_stack_for(&monospace);
    assert!(matches!(mono_borrowed, Cow::Borrowed(_)));
    assert_eq!(mono_borrowed.as_ref(), &[emoji.clone(), mono, sans.clone()]);

    let custom_font = Font::from_description("Inter 11");
    let owned = custom.emoji_stack_for(&custom_font);
    assert!(matches!(owned, Cow::Owned(_)));
    assert_eq!(owned.first(), Some(&emoji));

    let emoji_font = Font::from_description("emoji 11");
    let already_emoji = custom.emoji_stack_for(&emoji_font);
    assert!(matches!(already_emoji, Cow::Borrowed(_)));
    assert_eq!(already_emoji.first(), Some(&emoji));
}

#[test]
fn session_monospace_routes_font_monospace_and_inline_spans() {
    let session = SessionFonts::from_descriptions("Inter 11", "JetBrains Mono Medium 14", 1.0);
    let mono_font = Font::MONOSPACE;
    let resolved = session.resolve(&mono_font);
    assert_eq!(
        resolved.stack,
        &[
            FontFamilyName::Named("JetBrains Mono".into()),
            FontFamilyName::Generic(GenericFamily::Monospace),
            FontFamilyName::Generic(GenericFamily::SansSerif),
            FontFamilyName::Generic(GenericFamily::Emoji),
        ]
    );
    assert_eq!(resolved.weight, FontWeight::MEDIUM);
    assert!((resolved.size - 14.0 * PIXELS_A_POINT).abs() < 0.01);

    let mut typesetter = Typesetter::default();
    assert!(!typesetter.follow_monospace(""));
    assert!(typesetter.follow_monospace("Serif 16"));
    let mono_set = typesetter.set("code", &Font::MONOSPACE, None);
    assert!((mono_set.runs[0].size - 16.0 * PIXELS_A_POINT).abs() < 0.01);
    let body_set = typesetter.set("body", &Font::BODY, None);
    assert!((body_set.runs[0].size - Font::BODY.pixels()).abs() < 0.01);
    assert!(typesetter.follow_session_fonts("Sans 12", "Serif 15", 1.0));
    let updated_mono = typesetter.set("code", &Font::MONOSPACE, None);
    assert!((updated_mono.runs[0].size - 15.0 * PIXELS_A_POINT).abs() < 0.01);
}

#[test]
fn session_interface_applies_size_only_ratio_and_attribute_defaults_with_overrides() {
    let mut typesetter = Typesetter::default();
    assert!(typesetter.follow_session("13", 1.0));
    let sized = typesetter.set("Mg", &Font::BODY, None);
    assert!(
        (sized.runs[0].size - 13.0 * PIXELS_A_POINT).abs() < 0.01,
        "size-only interface description must scale Font::BODY: got {}",
        sized.runs[0].size
    );
    let small = typesetter.set("Mg", &Font::SMALL, None);
    assert!(
        (small.runs[0].size - Font::SMALL.pixels() * (13.0 / 11.0)).abs() < 0.01,
        "size-only ratio must scale Font::SMALL proportionally"
    );

    let session = SessionFonts::from_interface(
        "Inter Medium Condensed Italic 12 @wght=550,opsz=12 #tnum=0,zero=1",
        1.0,
    );
    let body_font = Font::BODY;
    let body = session.resolve(&body_font);
    assert_eq!(body.weight, FontWeight::MEDIUM);
    assert_eq!(body.width, FontWidth::CONDENSED);
    assert_eq!(body.style, FontStyle::Italic);
    assert!((body.size - 12.0 * PIXELS_A_POINT).abs() < 0.01);
    assert_eq!(
        body.variations.as_ref(),
        &[
            FontVariation::new(Tag::new(b"wght"), 550.0),
            FontVariation::new(Tag::new(b"opsz"), 12.0),
        ]
    );
    assert_eq!(
        body.features.as_ref(),
        &[
            FontFeature::new(Tag::new(b"tnum"), 0),
            FontFeature::new(Tag::new(b"zero"), 1),
        ]
    );

    let title_font = Font::TITLE;
    let title = session.resolve(&title_font);
    assert_eq!(title.weight, FontWeight::EXTRA_BOLD);
    assert_eq!(title.width, FontWidth::CONDENSED);
    assert_eq!(title.style, FontStyle::Italic);
    assert_eq!(
        title.variations.as_ref(),
        &[FontVariation::new(Tag::new(b"opsz"), 12.0)]
    );
    assert!((title.size - Font::TITLE.pixels() * (12.0 / 11.0)).abs() < 0.01);

    let tabular_body = Font::BODY.tabular();
    let resolved_tabular = session.resolve(&tabular_body);
    assert_eq!(
        resolved_tabular.features.as_ref(),
        &[
            FontFeature::new(Tag::new(b"tnum"), 1),
            FontFeature::new(Tag::new(b"zero"), 1),
        ]
    );

    let upright_session = SessionFonts::from_interface("Inter Medium 11", 1.0);
    let italic_body = Font::BODY.italic();
    let resolved_italic = upright_session.resolve(&italic_body);
    assert_eq!(resolved_italic.style, FontStyle::Italic);
    assert_eq!(resolved_italic.weight, FontWeight::MEDIUM);

    let mut styled = Typesetter::default();
    assert!(styled.follow_session("Sans Bold 11", 1.0));
    let bold_set = styled.set("Mg", &Font::BODY, None);
    let normal_override = styled.set("Mg", &Font::BODY.weight(Weight::NORMAL), None);
    let title_override = styled.set("Mg", &Font::TITLE, None);
    assert_ne!(
        (bold_set.runs[0].font.data.id(), &bold_set.runs[0].coords),
        (
            normal_override.runs[0].font.data.id(),
            &normal_override.runs[0].coords
        ),
        "interface bold default must apply to Font::BODY while explicit Weight::NORMAL overrides it"
    );
    assert!(
        (title_override.runs[0].size - Font::TITLE.pixels()).abs() < 0.01,
        "title size matches 11pt interface ratio"
    );
}

#[test]
fn normalize_font_families_sorts_case_insensitively_and_deduplicates() {
    let raw = [
        FontFamilyInfo {
            name: "  ".to_owned(),
            monospace: false,
        },
        FontFamilyInfo {
            name: "roboto".to_owned(),
            monospace: false,
        },
        FontFamilyInfo {
            name: "JetBrains Mono".to_owned(),
            monospace: false,
        },
        FontFamilyInfo {
            name: "  Cantarell  ".to_owned(),
            monospace: false,
        },
        FontFamilyInfo {
            name: "jetbrains mono".to_owned(),
            monospace: true,
        },
        FontFamilyInfo {
            name: "Roboto".to_owned(),
            monospace: false,
        },
    ];
    let normalized = normalize_font_families(raw);
    assert_eq!(
        normalized,
        vec![
            FontFamilyInfo {
                name: "Cantarell".to_owned(),
                monospace: false,
            },
            FontFamilyInfo {
                name: "JetBrains Mono".to_owned(),
                monospace: true,
            },
            FontFamilyInfo {
                name: "Roboto".to_owned(),
                monospace: false,
            },
        ]
    );
}

#[test]
fn system_and_monospace_font_families_are_sorted_deduplicated_and_consistent() {
    let all = system_font_families();
    let mono = monospace_font_families();
    assert_eq!(
        families(),
        all.iter().map(|f| f.name.clone()).collect::<Vec<_>>()
    );
    for pair in all.windows(2) {
        assert!(
            pair[0].name.to_lowercase() < pair[1].name.to_lowercase(),
            "system_font_families must be strictly sorted case-insensitively: {:?} vs {:?}",
            pair[0].name,
            pair[1].name
        );
    }
    let expected_mono: Vec<String> = all
        .iter()
        .filter(|f| f.monospace)
        .map(|f| f.name.clone())
        .collect();
    assert_eq!(mono, expected_mono);
    // Second call hits the cache and matches identically.
    assert_eq!(system_font_families(), all);
}

#[test]
fn monospace_font_families_excludes_proportional_generic_fallbacks() {
    let mut fonts = FontContext::new();
    let mono_names: std::collections::HashSet<String> = monospace_font_families()
        .into_iter()
        .map(|name| name.to_lowercase())
        .collect();
    let family_ids: Vec<_> = fonts.collection.family_ids().collect();
    let mut saw_real_mono = false;
    for id in family_ids {
        let Some(family) = fonts.collection.family(id) else {
            continue;
        };
        let name = family.name().trim().to_owned();
        if name.is_empty() {
            continue;
        }
        let fixed_pitch = is_family_monospace(&family);
        let reported = mono_names.contains(&name.to_lowercase());
        if fixed_pitch {
            saw_real_mono = true;
            assert!(
                reported,
                "fixed-pitch family {name:?} must be included in monospace_font_families"
            );
        } else {
            assert!(
                !reported,
                "proportional family {name:?} must not be classified as monospace"
            );
        }
    }
    assert!(
        saw_real_mono || mono_names.is_empty(),
        "expected at least one fixed-pitch family when monospace_font_families is non-empty"
    );
}
