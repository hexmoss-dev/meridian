use super::*;
use crate::font::sans;

#[test]
fn text_is_drawn_where_fonts_have_glyphs_for_all_of_it() {
    let mut typesetter = Typesetter::default();
    assert!(typesetter.draws("a", &sans()));
    assert!(
        typesetter.draws("\u{2744}\u{fe0f}", &sans()),
        "a snowflake in its emoji presentation"
    );
    assert!(
        typesetter.draws("\u{1FAEB}", &Font::from_description("Noto Sans 11")),
        "an emoji newer than the typesetter, after a face of text"
    );
    assert!(!typesetter.draws("a\u{10FFFD}", &sans()), "private use");
}

#[test]
fn emoji_presentation_sequences_prefer_emoji_font() {
    let mut typesetter = Typesetter::default();
    let font = sans();
    let is_color = |run: &Run| {
        skrifa::FontRef::from_index(run.font.data.as_ref(), run.font.index).is_ok_and(|face| {
            use skrifa::raw::TableProvider;
            face.colr().is_ok() || face.cbdt().is_ok() || face.sbix().is_ok()
        })
    };
    let emoji_present = typesetter.set("\u{1F600}", &font, None);
    if !emoji_present.runs.iter().any(is_color) {
        return;
    }
    for sample in [
        "\u{2764}\u{fe0f}",
        "\u{2600}\u{fe0f}",
        "\u{26a0}\u{fe0f}",
        "\u{2b1c}",
    ] {
        let set = typesetter.set(sample, &font, None);
        assert!(
            set.runs.iter().any(is_color),
            "{sample:?} should pick a color emoji font, got {:?}",
            set.runs
                .iter()
                .map(|run| typesetter.source(&run.font))
                .collect::<Vec<_>>()
        );
    }
    let text_heart = typesetter.set("\u{2764}\u{fe0e}", &font, None);
    assert!(
        text_heart.runs.iter().all(|run| !is_color(run)),
        "VS15 text presentation should stay on the text font"
    );
    let digits = typesetter.set("12345 # *", &font, None);
    assert!(
        digits.runs.iter().all(|run| !is_color(run)),
        "plain ASCII digits and symbols must stay on the text font"
    );
}

#[test]
fn typesetter_set_caches_invalidates_on_session_change_and_matches_ellipsis() {
    let mut typesetter = Typesetter::default();
    let sample = "Hello \u{1F600}";
    let first = typesetter.set(sample, &Font::BODY, None);
    assert!(typesetter.sets.get(sample, &Font::BODY).is_some());
    let cached = typesetter.set(sample, &Font::BODY, None);
    let fresh = Typesetter::default().set(sample, &Font::BODY, None);

    assert!((cached.width - fresh.width).abs() < f32::EPSILON);
    assert!((cached.height - fresh.height).abs() < f32::EPSILON);
    assert_eq!(cached.runs.len(), fresh.runs.len());
    for (a, b) in cached.runs.iter().zip(&fresh.runs) {
        assert_eq!(a.glyphs, b.glyphs);
    }

    let ellipsis = typesetter.ellipsis(&Font::BODY);
    let uncached_ellipsis = typesetter
        .lay_out(elide::ELLIPSIS, &Font::BODY, None)
        .width();
    assert!((ellipsis - uncached_ellipsis).abs() < f32::EPSILON);
    assert!(typesetter.sets.get(elide::ELLIPSIS, &Font::BODY).is_some());

    assert!(typesetter.follow_session("Sans 11", 1.5));
    assert!(typesetter.sets.get(sample, &Font::BODY).is_none());
    let scaled = typesetter.set(sample, &Font::BODY, None);
    assert!(scaled.width > first.width);

    assert!(typesetter.follow_session("Serif 11", 1.5));
    assert!(typesetter.sets.get(sample, &Font::BODY).is_none());
}

#[test]
fn set_rich_places_inline_box_on_text_baseline_and_emits_spot() {
    let mut typesetter = Typesetter::default();
    let text = "a \u{FFFC} b";
    let box_index = "a ".len();
    let spec = InlineBoxSpec {
        id: 7,
        index: box_index,
        width: 32.0,
        ascent: 14.0,
        descent: 6.0,
    };
    let set = typesetter.set_rich(
        text,
        &Font::BODY,
        None,
        Breaks::Anywhere,
        Justify::Start,
        &[],
        &[spec],
    );
    assert_eq!(set.inline_boxes.len(), 1);
    let placed = set.inline_boxes[0];
    assert_eq!(placed.id, 7);
    assert_eq!(placed.index, box_index);
    assert!((placed.width - 32.0).abs() < 0.01);
    assert!((placed.height - 20.0).abs() < 0.01);
    assert!((placed.baseline - 14.0).abs() < 0.01);
    assert!(placed.x > 0.0, "inline box should sit after leading text");

    let glyph_baseline = set
        .runs
        .iter()
        .flat_map(|run| &run.glyphs)
        .next()
        .expect("at least one glyph")
        .y;
    assert!(
        ((placed.y + placed.baseline) - glyph_baseline).abs() < 1.5,
        "inline box baseline ({}) should align with text baseline ({glyph_baseline})",
        placed.y + placed.baseline
    );
    assert!(
        set.spots.iter().any(|spot| {
            spot.text == (box_index..(box_index + '\u{FFFC}'.len_utf8()))
                && (spot.left - placed.x).abs() < 0.01
                && (spot.right - (placed.x + 32.0)).abs() < 0.01
        }),
        "inline box must emit a matching cluster spot"
    );
}

#[test]
fn set_rich_wraps_inline_boxes_and_applies_font_size_and_strikethrough() {
    let mut typesetter = Typesetter::default();
    let text = "hello \u{FFFC} world";
    let box_index = "hello ".len();
    let spec = InlineBoxSpec {
        id: 1,
        index: box_index,
        width: 60.0,
        ascent: 12.0,
        descent: 4.0,
    };
    let narrow = typesetter.narrowest_rich(text, &Font::BODY, Breaks::BetweenWords, &[], &[spec]);
    assert!(
        narrow >= 60.0,
        "narrowest_rich must be at least inline box width, got {narrow}"
    );

    let wrapped = typesetter.set_rich(
        text,
        &Font::BODY,
        Some(70.0),
        Breaks::Anywhere,
        Justify::Start,
        &[],
        &[spec],
    );
    let unwrapped = typesetter.set_rich(
        text,
        &Font::BODY,
        None,
        Breaks::Anywhere,
        Justify::Start,
        &[],
        &[spec],
    );
    assert!(wrapped.height > unwrapped.height);
    assert_eq!(wrapped.inline_boxes.len(), 1);

    let styled = typesetter.set_rich(
        "small BIG",
        &Font::BODY,
        None,
        Breaks::Anywhere,
        Justify::Start,
        &[StyleSpan {
            range: 6..9,
            weight: Some(Weight::BOLD),
            italic: false,
            monospace: false,
            font_family: Some(String::from("serif")),
            font_size: Some(28.0),
        }],
        &[],
    );
    let max_size = styled.runs.iter().map(|r| r.size).fold(0.0_f32, f32::max);
    assert!(
        (max_size - 28.0).abs() < 0.1,
        "expected 28px run, got {max_size}"
    );
    for spot in &styled.spots {
        assert!(spot.strikethrough_size > 0.0);
        assert!(
            spot.strikethrough > spot.top && spot.strikethrough < spot.bottom,
            "strikethrough {} must sit inside line {}..{}",
            spot.strikethrough,
            spot.top,
            spot.bottom
        );
    }
}

#[test]
fn set_rich_skips_malformed_inline_box_specs_without_panicking() {
    let mut typesetter = Typesetter::default();
    let text = "abc \u{FFFC} def";
    let valid_idx = "abc ".len();
    let specs = [
        InlineBoxSpec {
            id: 1,
            index: 0,
            width: 10.0,
            ascent: 8.0,
            descent: 2.0,
        },
        InlineBoxSpec {
            id: 2,
            index: 999,
            width: 10.0,
            ascent: 8.0,
            descent: 2.0,
        },
        InlineBoxSpec {
            id: 3,
            index: valid_idx,
            width: f32::NAN,
            ascent: 8.0,
            descent: 2.0,
        },
        InlineBoxSpec {
            id: 4,
            index: valid_idx,
            width: 20.0,
            ascent: 10.0,
            descent: 4.0,
        },
        InlineBoxSpec {
            id: 5,
            index: valid_idx,
            width: 30.0,
            ascent: 10.0,
            descent: 4.0,
        },
    ];
    let set = typesetter.set_rich(
        text,
        &Font::BODY,
        None,
        Breaks::Anywhere,
        Justify::Start,
        &[],
        &specs,
    );
    assert_eq!(set.inline_boxes.len(), 1);
    assert_eq!(set.inline_boxes[0].id, 4);
}

#[test]
fn set_exposes_first_line_baseline_for_single_multiline_and_wrapped() {
    let mut typesetter = Typesetter::default();
    assert_eq!(Set::default().baseline, None);

    let heading = typesetter.set("Documents", &Font::HEADING, None);
    let heading_base = heading.baseline.expect("heading baseline");
    let heading_glyph_y = heading.runs[0].glyphs[0].y;
    assert!((heading_base - heading_glyph_y).abs() < 0.01);
    assert!(heading_base > 0.0 && heading_base < heading.height);

    let small = typesetter.set("3 items", &Font::SMALL, None);
    let small_base = small.baseline.expect("small baseline");
    assert!((small_base - small.runs[0].glyphs[0].y).abs() < 0.01);
    assert!(heading_base > small_base);

    let single = typesetter.set("First line", &Font::BODY, None);
    let single_base = single.baseline.expect("single baseline");
    let multiline = typesetter.set("First line\nSecond line", &Font::BODY, None);
    assert!((multiline.baseline.expect("multiline baseline") - single_base).abs() < 0.01);

    let wrapped = typesetter.wrapped(
        "one two three four five six",
        &Font::BODY,
        40.0,
        None,
        (Justify::Start, Breaks::BetweenWords),
    );
    assert!(wrapped.height > single.height);
    assert!((wrapped.baseline.expect("wrapped baseline") - single_base).abs() < 0.01);

    let elided = typesetter.set(
        "A very long title that gets cut",
        &Font::HEADING,
        Some(40.0),
    );
    assert!((elided.baseline.expect("elided baseline") - heading_base).abs() < 0.01);
}

#[test]
fn editable_empty_and_scaled_sets_expose_first_line_baseline() {
    let mut typesetter = Typesetter::default();
    let single_base = typesetter
        .set("First line", &Font::BODY, None)
        .baseline
        .expect("single baseline");

    let empty = typesetter.set("", &Font::BODY, None);
    assert!(
        empty
            .baseline
            .is_some_and(|b| (b - single_base).abs() < 0.01)
    );

    let editable = typesetter.editable("Hello", &Font::BODY);
    assert!((editable.baseline().expect("editable baseline") - single_base).abs() < 0.01);

    let empty_editable = typesetter.editable("", &Font::BODY);
    assert!(
        empty_editable
            .baseline()
            .is_some_and(|b| (b - single_base).abs() < 0.01)
    );

    let unscaled = typesetter
        .set("Documents", &Font::HEADING, None)
        .baseline
        .expect("unscaled baseline");
    typesetter.follow_session("", 1.5);
    let scaled = typesetter
        .set("Documents", &Font::HEADING, None)
        .baseline
        .expect("scaled baseline");
    assert!(scaled > unscaled * 1.2);
}
