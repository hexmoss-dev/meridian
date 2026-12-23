use parley::FontStyle;

use super::{FontKey, MAX_CACHED_TEXT_BYTES, SetCache};
use crate::{Font, Set};

fn set_with_width(width: f32) -> Set {
    Set {
        width,
        ..Set::default()
    }
}

#[test]
fn set_cache_hits_evicts_fifo_drops_empty_buckets_and_skips_oversized() {
    let mut cache = SetCache::default();
    cache.insert_with_limit("a", &Font::BODY, set_with_width(10.0), 2);
    cache.insert_with_limit("a", &Font::HEADING, set_with_width(12.0), 2);
    assert_eq!(cache.get("a", &Font::BODY).map(|set| set.width), Some(10.0));
    assert_eq!(
        cache.get("a", &Font::HEADING).map(|set| set.width),
        Some(12.0)
    );

    cache.insert_with_limit("b", &Font::BODY, set_with_width(20.0), 2);
    assert!(cache.get("a", &Font::BODY).is_none());
    assert_eq!(
        cache.get("a", &Font::HEADING).map(|set| set.width),
        Some(12.0)
    );
    assert_eq!(cache.get("b", &Font::BODY).map(|set| set.width), Some(20.0));

    cache.insert_with_limit("c", &Font::BODY, set_with_width(30.0), 2);
    assert!(cache.get("a", &Font::HEADING).is_none());
    assert!(
        !cache.entries.contains_key("a"),
        "evicting the last font for a text key must drop its empty bucket"
    );
    assert_eq!(cache.entries.len(), 2);
    assert_eq!(cache.order.len(), 2);

    let oversized = "x".repeat(MAX_CACHED_TEXT_BYTES + 1);
    cache.insert_with_limit(&oversized, &Font::BODY, set_with_width(99.0), 8);
    assert!(cache.get(&oversized, &Font::BODY).is_none());
    assert_eq!(cache.order.len(), 2);

    cache.insert_line_height(&Font::BODY, 16.0);
    assert_eq!(cache.line_height(&Font::BODY), Some(16.0));
    assert_eq!(cache.line_height(&Font::HEADING), None);

    cache.clear();
    assert!(cache.entries.is_empty());
    assert_eq!(cache.order, []);
    assert_eq!(cache.line_height(&Font::BODY), None);
}

#[test]
fn font_key_distinguishes_all_layout_fields() {
    let body = Font::BODY;
    let body_key = FontKey::from_font(&body);
    assert!(body_key.matches(&body));
    assert!(!body_key.matches(&body.clone().bold()));
    assert!(!body_key.matches(&body.clone().size(14.0)));
    assert!(!body_key.matches(&body.clone().italic()));
    assert!(!body_key.matches(&body.clone().tabular()));
    assert!(!body_key.matches(&body.clone().family("Inter")));
    assert!(!body_key.matches(&Font::MONOSPACE));

    let oblique = |angle| {
        let mut font = Font::BODY;
        font.style = FontStyle::Oblique(angle);
        font
    };
    let oblique_none = oblique(None);
    let oblique_12 = oblique(Some(12.0));
    let oblique_14 = oblique(Some(14.0));
    assert!(FontKey::from_font(&oblique_12).matches(&oblique_12));
    assert!(!FontKey::from_font(&oblique_12).matches(&oblique_14));
    assert!(!FontKey::from_font(&oblique_12).matches(&oblique_none));

    let regular = Font::from_description("Sans 11");
    let condensed = Font::from_description("Sans Condensed 11");
    assert!(!FontKey::from_font(&regular).matches(&condensed));

    let var_650 = Font::from_description("Sans 11 @wght=650");
    let var_700 = Font::from_description("Sans 11 @wght=700");
    assert!(FontKey::from_font(&var_650).matches(&var_650));
    assert!(!FontKey::from_font(&var_650).matches(&var_700));

    let feat_on = Font::from_description("Sans 11 #zero=1");
    let feat_off = Font::from_description("Sans 11 #zero=0");
    assert!(FontKey::from_font(&feat_on).matches(&feat_on));
    assert!(!FontKey::from_font(&feat_on).matches(&feat_off));
}

#[test]
fn layout_cache_distinguishes_breaks_evicts_fifo_and_matches_fresh_wraps() {
    use crate::{Breaks, Justify, Typesetter};

    let mut cache = SetCache::default();
    cache.insert_layout_with_limit("a", &Font::BODY, Breaks::Anywhere, parley::Layout::new(), 2);
    cache.insert_layout_with_limit(
        "a",
        &Font::BODY,
        Breaks::BetweenWords,
        parley::Layout::new(),
        2,
    );
    assert!(cache.layout("a", &Font::BODY, Breaks::Anywhere).is_some());
    assert!(
        cache
            .layout("a", &Font::BODY, Breaks::BetweenWords)
            .is_some()
    );
    cache.insert_layout_with_limit("b", &Font::BODY, Breaks::Anywhere, parley::Layout::new(), 2);
    assert!(cache.layout("a", &Font::BODY, Breaks::Anywhere).is_none());
    assert!(
        cache
            .layout("a", &Font::BODY, Breaks::BetweenWords)
            .is_some()
    );
    assert!(cache.layout("b", &Font::BODY, Breaks::Anywhere).is_some());

    let oversized = "x".repeat(super::MAX_CACHED_LAYOUT_BYTES + 1);
    cache.insert_layout_with_limit(
        &oversized,
        &Font::BODY,
        Breaks::Anywhere,
        parley::Layout::new(),
        8,
    );
    assert!(
        cache
            .layout(&oversized, &Font::BODY, Breaks::Anywhere)
            .is_none()
    );
    cache.clear();
    assert!(cache.layouts.is_empty());
    assert!(cache.layout_order.is_empty());

    // Cached shaped layouts must produce bit-identical wraps across repeated
    // width, alignment, and break-rule changes compared to fresh shaping.
    let text = "Long wrapping paragraph with multiple sentences that reflows cleanly across narrow and wide widths";
    let mut cached = Typesetter::default();
    for &(justify, breaks) in &[
        (Justify::Start, Breaks::Anywhere),
        (Justify::Centre, Breaks::Anywhere),
        (Justify::Start, Breaks::BetweenWords),
        (Justify::Centre, Breaks::BetweenWords),
    ] {
        for width in [360.0_f32, 240.0, 140.0, 280.0, 420.0] {
            let got = cached.wrapped(text, &Font::BODY, width, None, (justify, breaks));
            let mut fresh = Typesetter::default();
            let expected = fresh.wrapped(text, &Font::BODY, width, None, (justify, breaks));
            assert_eq!(got.width.to_bits(), expected.width.to_bits());
            assert_eq!(got.height.to_bits(), expected.height.to_bits());
            assert_eq!(got.runs.len(), expected.runs.len());
            for (a, b) in got.runs.iter().zip(&expected.runs) {
                assert_eq!(a.glyphs.len(), b.glyphs.len());
                for (ga, gb) in a.glyphs.iter().zip(&b.glyphs) {
                    assert_eq!(ga.id, gb.id);
                    assert_eq!(ga.x.to_bits(), gb.x.to_bits());
                    assert_eq!(ga.y.to_bits(), gb.y.to_bits());
                }
            }
        }
    }
}
