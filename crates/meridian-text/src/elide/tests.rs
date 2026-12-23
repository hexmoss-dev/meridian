use std::ops::Range;

use super::*;
use crate::{Breaks, Glyph, Justify, font::sans};

#[test]
fn text_is_set_as_glyphs_along_its_baseline() {
    let set = Typesetter::default().set("Meridian", &sans(), None);
    let glyphs: Vec<Glyph> = set.runs.iter().flat_map(|run| run.glyphs.clone()).collect();
    assert_eq!(glyphs.len(), 8);
    assert!(glyphs.windows(2).all(|pair| pair[1].x > pair[0].x));
    assert!(
        glyphs
            .iter()
            .all(|glyph| (glyph.y - glyphs[0].y).abs() < 1e-4)
    );
    assert!(glyphs[0].y > 0.0 && glyphs[0].y < set.height);
    assert!(set.width > 0.0);
}

#[test]
fn each_cluster_is_spotted_by_the_bytes_it_stands_for() {
    let mut typesetter = Typesetter::default();
    let set = typesetter.set("ab\ncd", &sans(), None);
    let texts: Vec<_> = set.spots.iter().map(|spot| spot.text.clone()).collect();
    assert_eq!(texts, [0..1, 1..2, 3..4, 4..5]);
    assert!(set.spots[1].left >= set.spots[0].right - 1e-4);
    assert!(set.spots[2].top >= set.spots[0].bottom - 1e-4);
    let spot = &set.spots[0];
    assert!(spot.underline > spot.top && spot.underline < spot.bottom);

    let wide = typesetter.set("Meridian", &sans(), None).width;
    let cut = typesetter.set("Meridian", &sans(), Some(wide / 2.0));
    let last = cut.spots.last().expect("the ellipsis");
    assert!(last.text.is_empty() && last.text.start < 8);
    assert!(
        cut.spots
            .iter()
            .all(|spot| spot.text.end <= last.text.start)
    );

    let middle = typesetter.set_cut_in_middle("Meridian", &sans(), wide * 0.7);
    let texts: Vec<_> = middle.spots.iter().map(|spot| spot.text.clone()).collect();
    assert_eq!(texts.last(), Some(&(7..8)));
    assert!(texts.iter().any(Range::is_empty));
}

#[test]
fn each_line_of_text_goes_under_the_last() {
    let mut typesetter = Typesetter::default();
    let one = typesetter.set("one", &sans(), None);
    let two = typesetter.set("one\ntwo", &sans(), None);
    assert!((two.height - 2.0 * one.height).abs() < 1e-3);
    let baselines: Vec<f32> = two.runs.iter().map(|run| run.glyphs[0].y).collect();
    assert!((baselines[1] - baselines[0] - one.height).abs() < 1e-3);
}

#[test]
fn a_line_too_wide_is_cut_and_ends_in_an_ellipsis() {
    let mut typesetter = Typesetter::default();
    let text = "A title much too long for the room it is given";
    let whole = typesetter.set(text, &sans(), None);
    let room = whole.width / 2.0;
    let cut = typesetter.set(text, &sans(), Some(room));
    assert!(cut.width <= room, "{} over {room}", cut.width);
    let kept: usize = cut.runs.iter().map(|run| run.glyphs.len()).sum::<usize>() - 1;
    let longer = (kept + 1..=text.len())
        .map(|end| text[..end].trim_end())
        .find(|longer| longer.len() > kept)
        .expect("more of the text");
    let over = typesetter.set(&format!("{longer}{ELLIPSIS}"), &sans(), None);
    assert!(over.width > room, "{longer:?} fits too");
    let ellipsis = typesetter.set(ELLIPSIS, &sans(), None);
    let last = cut.runs.last().and_then(|run| run.glyphs.last());
    let ends = ellipsis.runs[0].glyphs[0].id;
    assert_eq!(last.map(|glyph| glyph.id), Some(ends));

    let fits = typesetter.set(text, &sans(), Some(whole.width));
    assert!(
        (fits.width - whole.width).abs() < 1e-4,
        "left whole where it fits"
    );
    let none = typesetter.set(text, &sans(), Some(1.0));
    let glyphs: usize = none.runs.iter().map(|run| run.glyphs.len()).sum();
    assert_eq!(glyphs, 1, "the ellipsis alone");
}

#[test]
fn lines_cut_to_no_room_are_as_wide_as_their_ellipsis() {
    let mut typesetter = Typesetter::default();
    let ellipsis = typesetter.ellipsis(&sans());
    assert!(ellipsis > 0.0);
    let none = typesetter.set("Meridian\nand more", &sans(), Some(0.0));
    assert!((none.width - ellipsis).abs() < 1e-4, "{}", none.width);
}

#[test]
fn a_line_cut_in_its_middle_keeps_its_start_and_its_end() {
    let mut typesetter = Typesetter::default();
    let text = "a-file-whose-name-is-much-too-long-for-its-room.pdf";
    let whole = typesetter.set(text, &sans(), None);
    let room = whole.width / 2.0;
    let cut = typesetter.set_cut_in_middle(text, &sans(), room);
    assert!(cut.width <= room, "{} over {room}", cut.width);
    assert!(cut.width > room * 0.8, "{} well short of {room}", cut.width);
    let ids = |set: &Set| -> Vec<u32> {
        set.runs
            .iter()
            .flat_map(|run| run.glyphs.iter().map(|glyph| glyph.id))
            .collect()
    };
    let (cut, whole) = (ids(&cut), ids(&whole));
    let ellipsis = ids(&typesetter.set(ELLIPSIS, &sans(), None))[0];
    let at = cut
        .iter()
        .position(|&id| id == ellipsis)
        .expect("an ellipsis");
    let (start, end) = (&cut[..at], &cut[at + 1..]);
    assert!(whole.starts_with(start) && whole.ends_with(end));
    assert!(end.len() >= 4, "the extension kept");
    assert!(start.len().abs_diff(end.len()) <= 1, "{start:?} {end:?}");

    let fits = typesetter.set_cut_in_middle(text, &sans(), room * 2.0);
    assert_eq!(ids(&fits), whole, "left whole where it fits");
    let none = typesetter.set_cut_in_middle(text, &sans(), 1.0);
    assert_eq!(ids(&none), [ellipsis], "the ellipsis alone");
}

#[test]
fn middle_elision_maps_suffix_spots_when_removing_fewer_bytes_than_ellipsis() {
    assert_eq!(Kept::Ends(2, 3).of(5..6, 0), 3..4);
    assert_eq!(Kept::Ends(2, 4).of(5..6, 0), 4..5);

    let mut typesetter = Typesetter::default();
    let font = sans();
    let whole = typesetter.set("WWWWWW", &font, None).width;
    let elided = typesetter.set("WW\u{2026}WW", &font, None).width;
    assert!(elided < whole, "expected {elided} < {whole}");
    let set = typesetter.set_cut_in_middle("WWWWWW", &font, f32::midpoint(elided, whole));
    let texts: Vec<_> = set.spots.iter().map(|spot| spot.text.clone()).collect();
    assert_eq!(texts, vec![0..1, 1..2, 2..2, 4..5, 5..6]);
}

#[test]
fn middle_elision_of_empty_text_handles_negative_and_nan_width() {
    let mut typesetter = Typesetter::default();
    let font = sans();
    for width in [-1.0, f32::NAN] {
        let cut = typesetter.set_cut_in_middle("", &font, width);
        assert_eq!(cut.spots, []);
    }
    let wrapped = typesetter.wrapped_cut_in_middle(
        "",
        &font,
        -1.0,
        Some(1),
        (Justify::Start, Breaks::BetweenWords),
    );
    assert!(wrapped.spots.iter().all(|spot| spot.text == (0..0)));
}
