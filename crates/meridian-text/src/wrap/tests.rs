use super::*;
use crate::{elide::ELLIPSIS, font::sans};

fn lines_of(set: &Set) -> Vec<f32> {
    let mut baselines: Vec<f32> = set.runs.iter().map(|run| run.glyphs[0].y).collect();
    baselines.dedup_by(|one, other| (*one - *other).abs() < 1e-3);
    baselines
}

#[test]
fn text_wraps_between_words_to_its_width() {
    let mut typesetter = Typesetter::default();
    let line = typesetter.set("one one", &sans(), None);
    let one = typesetter.set("one", &sans(), None);
    let set = typesetter.wrapped(
        "one one\none",
        &sans(),
        one.width + 1.0,
        None,
        (Justify::Start, Breaks::Anywhere),
    );
    assert_eq!(lines_of(&set).len(), 3);
    assert!((set.height - 3.0 * line.height).abs() < 1e-3);
    assert!(set.width <= one.width + 1.0);
    let wide = typesetter.wrapped(
        "one one",
        &sans(),
        1000.0,
        None,
        (Justify::Start, Breaks::Anywhere),
    );
    assert!(
        (wide.width - line.width).abs() < 1e-4,
        "one line where it fits"
    );
    let word = typesetter.wrapped(
        "unbreakable",
        &sans(),
        one.width,
        None,
        (Justify::Start, Breaks::Anywhere),
    );
    assert!(
        lines_of(&word).len() > 1,
        "a word wider than the room is broken"
    );
    assert!(word.width <= one.width);
}

#[test]
fn a_title_keeps_its_words_whole_and_cuts_one_too_wide_for_its_line() {
    let mut typesetter = Typesetter::default();
    let one = typesetter.set("one", &sans(), None);
    let ellipsis = typesetter.set(ELLIPSIS, &sans(), None).runs[0].glyphs[0].id;
    let width = one.width + 1.0;
    let title = (Justify::Start, Breaks::BetweenWords);
    let set = typesetter.wrapped("unbreakable one", &sans(), width, Some(3), title);
    let lines = lines_of(&set);
    assert_eq!(lines.len(), 2, "the word broken across lines");
    let last_on = |baseline: f32| {
        set.runs
            .iter()
            .filter(|run| (run.glyphs[0].y - baseline).abs() < 1e-3)
            .flat_map(|run| &run.glyphs)
            .last()
            .map(|glyph| glyph.id)
    };
    assert_eq!(last_on(lines[0]), Some(ellipsis), "the word not cut short");
    assert_ne!(last_on(lines[1]), Some(ellipsis), "the word after it cut");
    assert!(set.width <= width, "{} wide for {width}", set.width);
    let after: Vec<_> = set
        .spots
        .iter()
        .filter(|spot| spot.text.start >= 12)
        .collect();
    assert_eq!(
        (
            after.first().map(|spot| spot.text.start),
            after.last().map(|spot| spot.text.end)
        ),
        (Some(12), Some(15)),
        "the word after it whole"
    );
}

#[test]
fn centred_lines_go_along_the_middle_of_the_widest() {
    let mut typesetter = Typesetter::default();
    let two = typesetter.set("one one", &sans(), None);
    let one = typesetter.set("one", &sans(), None);
    let set = typesetter.wrapped(
        "one one one",
        &sans(),
        two.width + 1.0,
        None,
        (Justify::Centre, Breaks::Anywhere),
    );
    assert!((set.width - two.width).abs() < 1e-3, "{}", set.width);
    let last = set.runs.last().expect("a run").glyphs[0].y;
    let left = set
        .runs
        .iter()
        .flat_map(|run| &run.glyphs)
        .filter(|glyph| (glyph.y - last).abs() < 1e-3)
        .map(|glyph| glyph.x)
        .fold(f32::INFINITY, f32::min);
    assert!(
        (left - (two.width - one.width) / 2.0).abs() < 1.0,
        "the last line starts at {left}"
    );
    let start = typesetter.wrapped(
        "one one one",
        &sans(),
        two.width + 1.0,
        None,
        (Justify::Start, Breaks::Anywhere),
    );
    assert!(start.runs.last().expect("a run").glyphs[0].x.abs() < 1.0);
}

#[test]
fn wrapped_text_left_over_past_its_last_line_ends_in_an_ellipsis() {
    let mut typesetter = Typesetter::default();
    let one = typesetter.set("one", &sans(), None);
    let ellipsis = typesetter.set(ELLIPSIS, &sans(), None).runs[0].glyphs[0].id;
    let ends = |set: &Set| {
        set.runs
            .last()
            .and_then(|run| run.glyphs.last())
            .map(|glyph| glyph.id)
    };
    let width = one.width + 1.0;
    let cut = typesetter.wrapped(
        "one one one",
        &sans(),
        width,
        Some(2),
        (Justify::Start, Breaks::Anywhere),
    );
    assert_eq!(lines_of(&cut).len(), 2);
    assert!((cut.height - 2.0 * one.height).abs() < 1e-3);
    assert!(cut.width <= width);
    assert_eq!(ends(&cut), Some(ellipsis));
    let paragraphs = typesetter.wrapped(
        "one\none\none",
        &sans(),
        width,
        Some(2),
        (Justify::Start, Breaks::Anywhere),
    );
    assert_eq!(lines_of(&paragraphs).len(), 2);
    assert_eq!(
        ends(&paragraphs),
        Some(ellipsis),
        "a paragraph left over too"
    );
    let all = typesetter.wrapped(
        "one one",
        &sans(),
        width,
        Some(2),
        (Justify::Start, Breaks::Anywhere),
    );
    assert_ne!(ends(&all), Some(ellipsis), "nothing left over");
    let blank = typesetter.wrapped(
        "one\n\none",
        &sans(),
        width,
        Some(2),
        (Justify::Start, Breaks::Anywhere),
    );
    assert_eq!(lines_of(&blank).len(), 2, "cut on the blank line");
}

#[test]
fn a_name_wrapped_short_of_lines_keeps_its_end_on_its_last() {
    let mut typesetter = Typesetter::default();
    let name = "holiday photos from the long summer trip.png";
    let width = typesetter.set("holiday photos", &sans(), None).width + 1.0;
    let laid = (Justify::Centre, Breaks::Anywhere);
    let set = typesetter.wrapped_cut_in_middle(name, &sans(), width, Some(2), laid);
    assert_eq!(lines_of(&set).len(), 2);
    assert!(set.width <= width, "{} wide for {width}", set.width);
    let last = set.spots.iter().map(|spot| spot.text.end).max();
    assert_eq!(last, Some(name.len()), "the extension kept");
    let first_line = typesetter.wrapped(name, &sans(), width, Some(1), laid);
    let first_end = first_line.spots.iter().map(|spot| spot.text.end).max();
    assert!(
        set.spots
            .iter()
            .any(|spot| Some(spot.text.start) >= first_end && spot.text.end < name.len() - 4),
        "the second line starts where the first ends"
    );
    let cut = typesetter.wrapped(name, &sans(), width, Some(2), laid);
    assert_ne!(
        cut.spots.iter().map(|spot| spot.text.end).max(),
        Some(name.len()),
        "cut at its end without"
    );
}

#[test]
fn unbroken_filenames_avoid_single_character_orphan_second_lines() {
    let mut typesetter = Typesetter::default();
    let line_texts = |text: &str, set: &Set| -> Vec<String> {
        let mut lines: Vec<(f32, usize, usize)> = Vec::new();
        for spot in &set.spots {
            if spot.text.is_empty() {
                continue;
            }
            if let Some(last) = lines
                .last_mut()
                .filter(|(top, _, _)| (*top - spot.top).abs() < 1.0)
            {
                last.1 = last.1.min(spot.text.start);
                last.2 = last.2.max(spot.text.end);
            } else {
                lines.push((spot.top, spot.text.start, spot.text.end));
            }
        }
        lines
            .into_iter()
            .map(|(_, start, end)| text[start..end].to_owned())
            .collect()
    };

    for (name, prefix) in [
        ("portrait_photo.jpg", "portrait_photo.jp"),
        ("archive_sample.tar.gz", "archive_sample.tar.g"),
        ("abcdefghijklmnopq", "abcdefghijklmnop"),
    ] {
        let width = typesetter.set(prefix, &sans(), None).width + 0.5;
        for justify in [Justify::Start, Justify::Centre] {
            let set = typesetter.wrapped_cut_in_middle(
                name,
                &sans(),
                width,
                Some(2),
                (justify, Breaks::Anywhere),
            );
            assert!(set.width <= width + 0.01, "{name}: {} > {width}", set.width);
            let lines = line_texts(name, &set);
            assert_eq!(lines.len(), 2, "{name} ({justify:?}): {lines:?}");
            assert!(
                lines[1].chars().count() >= MIN_BROKEN_TAIL,
                "{name} ({justify:?}) produced orphan second line: {lines:?}"
            );
            assert_eq!(format!("{}{}", lines[0], lines[1]), name);
        }
    }
}

#[test]
fn centered_wrap_ignores_hidden_paragraphs_past_line_limit() {
    let mut typesetter = Typesetter::default();
    let font = sans();
    let short_hidden = typesetter.wrapped(
        "hi\nbb\nx",
        &font,
        300.0,
        Some(2),
        (Justify::Centre, Breaks::BetweenWords),
    );
    let wide_hidden = typesetter.wrapped(
        "hi\nbb\nWWWWWWWWWWWWWWWWWWWWWW",
        &font,
        300.0,
        Some(2),
        (Justify::Centre, Breaks::BetweenWords),
    );
    let first_line_left = |set: &Set| {
        set.spots
            .iter()
            .find(|spot| spot.text.start == 0 && !spot.text.is_empty())
            .expect("first line spot")
            .left
    };
    assert!(
        (first_line_left(&wide_hidden) - first_line_left(&short_hidden)).abs() < 0.01,
        "hidden third paragraph shifted centered first line: {} vs {}",
        first_line_left(&wide_hidden),
        first_line_left(&short_hidden),
    );
    assert!(
        (wide_hidden.width - short_hidden.width).abs() < 0.01,
        "hidden third paragraph inflated width: {} vs {}",
        wide_hidden.width,
        short_hidden.width,
    );
}

#[test]
fn centered_anywhere_at_exact_line_limit_with_more_paragraphs_does_not_rewrap() {
    let mut typesetter = Typesetter::default();
    let font = sans();
    let with_dot = typesetter.set("abcdefghijklm.", &font, None).width;
    let with_r = typesetter.set("abcdefghijklm.r", &font, None).width;
    let width = f32::midpoint(with_dot, with_r);
    let text = "abcdefghijklm.rs\nnext";

    let start = typesetter.wrapped(
        text,
        &font,
        width,
        Some(2),
        (Justify::Start, Breaks::Anywhere),
    );
    let centered = typesetter.wrapped(
        text,
        &font,
        width,
        Some(2),
        (Justify::Centre, Breaks::Anywhere),
    );
    let first_line_end = |set: &Set| {
        let first_top = set.spots.first().expect("first spot").top;
        set.spots
            .iter()
            .filter(|spot| (spot.top - first_top).abs() < 0.5)
            .map(|spot| spot.text.end)
            .max()
            .expect("first line end")
    };
    assert_eq!(
        first_line_end(&centered),
        first_line_end(&start),
        "centered wrap must not re-break line 0 at a narrower rebalanced width when rebalancing is skipped"
    );
}

#[test]
fn complex_script_text_wraps_between_words_without_spaces() {
    let mut typesetter = Typesetter::default();
    let font = sans();
    let thai = "สวัสดีประเทศไทยยินดีต้อนรับทุกคน";
    let full = typesetter.set(thai, &font, None);
    let narrowest = typesetter.narrowest(thai, &font, Breaks::BetweenWords);
    assert!(
        narrowest < full.width * 0.75,
        "Thai sentence without spaces should expose word break opportunities: narrowest={narrowest}, full={}",
        full.width
    );
    let wrapped = typesetter.wrapped(
        thai,
        &font,
        full.width * 0.6,
        None,
        (Justify::Start, Breaks::BetweenWords),
    );
    assert!(
        lines_of(&wrapped).len() >= 2,
        "Thai sentence should wrap across multiple lines at word boundaries"
    );
}

fn visual_line_spans(text: &str, set: &Set) -> Vec<(String, f32, f32)> {
    let mut lines: Vec<(f32, usize, usize, f32, f32)> = Vec::new();
    for spot in &set.spots {
        if spot.text.is_empty() || text[spot.text.clone()].trim().is_empty() {
            continue;
        }
        if let Some(last) = lines
            .last_mut()
            .filter(|(top, _, _, _, _)| (*top - spot.top).abs() < 1.0)
        {
            last.1 = last.1.min(spot.text.start);
            last.2 = last.2.max(spot.text.end);
            last.3 = last.3.min(spot.left);
            last.4 = last.4.max(spot.right);
        } else {
            lines.push((
                spot.top,
                spot.text.start,
                spot.text.end,
                spot.left,
                spot.right,
            ));
        }
    }
    lines
        .into_iter()
        .map(|(_, start, end, left, right)| (text[start..end].trim_end().to_owned(), left, right))
        .collect()
}

#[test]
fn centered_wrapped_text_keeps_start_breaks_and_centers_inside_set_width() {
    let mut typesetter = Typesetter::default();
    let title = "Fan Control Service Is Not Running";
    let heading_cases = [
        (title, Font::TITLE, 312.0),
        (title, Font::HEADING, 312.0),
        (title, sans(), 312.0),
    ];
    let sample = "alpha beta gamma delta epsilon";
    let base_sans = typesetter.set("alpha beta gamma", &sans(), None).width;
    let base_title = typesetter
        .set("Fan Control Service Is Not", &Font::TITLE, None)
        .width;

    let mut cases: Vec<(&str, Font, f32)> = heading_cases.to_vec();
    for delta in [0.05_f32, 0.25, 0.5, 1.0, 2.0, 5.0] {
        cases.push((sample, sans(), base_sans + delta));
        cases.push((title, Font::TITLE, base_title + delta));
    }

    for (text, font, width) in cases {
        for breaks in [Breaks::Anywhere, Breaks::BetweenWords] {
            let start = typesetter.wrapped(text, &font, width, None, (Justify::Start, breaks));
            let centered = typesetter.wrapped(text, &font, width, None, (Justify::Centre, breaks));
            let start_lines = visual_line_spans(text, &start);
            let centered_lines = visual_line_spans(text, &centered);
            let start_texts: Vec<&str> = start_lines.iter().map(|(s, _, _)| s.as_str()).collect();
            let centered_texts: Vec<&str> =
                centered_lines.iter().map(|(s, _, _)| s.as_str()).collect();
            assert_eq!(
                centered_texts, start_texts,
                "centered wrap changed line breaks at width={width} ({breaks:?})"
            );
            assert!(
                (centered.width - start.width).abs() < 0.1,
                "centered width {} diverged from start width {} at width={width}",
                centered.width,
                start.width
            );
            let min_left = centered_lines
                .iter()
                .map(|(_, left, _)| *left)
                .fold(f32::INFINITY, f32::min);
            assert!(
                min_left.abs() < 0.5,
                "widest centered line shifted right by {min_left}px at width={width} ({breaks:?})"
            );
            for (line_text, left, right) in &centered_lines {
                let mid = f32::midpoint(*left, *right);
                let expected_mid = centered.width * 0.5;
                assert!(
                    (mid - expected_mid).abs() < 0.5,
                    "line {line_text:?} centered at {mid} instead of {expected_mid} (set.width={}, width={width})",
                    centered.width
                );
            }
        }
    }

    let styled = typesetter.wrapped_styled(
        title,
        &Font::TITLE,
        312.0,
        None,
        (Justify::Centre, Breaks::Anywhere),
        &[StyleSpan {
            range: 0..3,
            weight: Some(crate::Weight::BOLD),
            italic: false,
            monospace: false,
            font_family: None,
            font_size: None,
        }],
    );
    let styled_lines = visual_line_spans(title, &styled);
    let styled_min_left = styled_lines
        .iter()
        .map(|(_, left, _)| *left)
        .fold(f32::INFINITY, f32::min);
    assert!(
        styled_min_left.abs() < 0.5,
        "wrapped_styled centered text shifted right by {styled_min_left}px (set.width={})",
        styled.width
    );
}

#[test]
fn wrapped_with_zero_lines_returns_empty_set() {
    let mut typesetter = Typesetter::default();
    let set = typesetter.wrapped(
        "hello world",
        &sans(),
        100.0,
        Some(0),
        (Justify::Start, Breaks::BetweenWords),
    );
    assert!(set.runs.is_empty(), "expected no runs for Some(0) lines");
    assert_eq!(set.height, 0.0);
}
