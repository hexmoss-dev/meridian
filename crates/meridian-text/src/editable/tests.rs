use super::*;
use crate::{Weight, font::sans};

#[test]
fn a_caret_moves_by_characters_and_words_and_stands_between_glyphs() {
    let mut typesetter = Typesetter::default();
    let line = typesetter.editable("one two", &sans());
    assert!(line.caret(0).abs() < f32::EPSILON);
    let after_one = line.caret(3);
    assert!(after_one > 0.0 && after_one < line.caret(7));
    assert!((line.caret(7) - line.width()).abs() < 0.5);
    assert_eq!(line.index_at(after_one + 0.4), 3);
    assert_eq!(line.index_at(-10.0), 0);
    assert_eq!(line.index_at(1000.0), 7);
    assert_eq!(line.right(0), 1);
    assert_eq!(line.left(7), 6);
    assert_eq!(line.next_word(0), 3);
    assert_eq!(line.next_word(3), 7);
    assert_eq!(line.previous_word(7), 4);
    assert_eq!(line.previous_word(4), 0);
    assert_eq!(line.word_at(5), 4..7);
    let punctuated = typesetter.editable("one two!", &sans());
    assert_eq!(punctuated.previous_word(8), 4, "past what is no word");
    assert_eq!(punctuated.next_word(7), 8);
    let spans = line.spans(4..7);
    assert_eq!(spans.len(), 1);
    assert!((spans[0].0 - line.caret(4)).abs() < 0.5 && (spans[0].1 - line.caret(7)).abs() < 0.5);
}

#[test]
fn backspace_deletes_a_character_or_a_whole_emoji() {
    let mut typesetter = Typesetter::default();
    // An e and a combining acute, then a family made of four people.
    let text = "e\u{301}\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}\u{200D}\u{1F466}";
    let line = typesetter.editable(text, &sans());
    let accent = "e\u{301}".len();
    assert_eq!(line.before(text, text.len()), accent..text.len());
    assert_eq!(line.before(text, accent), 1..accent);
    assert_eq!(line.after(0), 0..accent);
    assert_eq!(line.before(text, 0), 0..0);
}

#[test]
fn an_empty_line_is_as_tall_as_one_with_text() {
    let mut typesetter = Typesetter::default();
    let empty = typesetter.editable("", &sans());
    let full = typesetter.editable("Meridian", &sans());
    assert!(empty.height() > 0.0);
    assert!((empty.height() - full.height()).abs() < 0.5);
    assert!(empty.caret(0).abs() < f32::EPSILON);
}

#[test]
fn lines_of_an_editable_are_moved_between_and_ended() {
    let mut typesetter = Typesetter::default();
    let font = Font::BODY;
    let one = typesetter.editable_in("ab", &font, Some(200.0));
    let lines = typesetter.editable_in("ab\ncd", &font, Some(200.0));
    let (_, first, height) = lines.caret_place(1);
    let (_, second, _) = lines.caret_place(4);
    assert!(second >= first + height - 0.5, "{first} {second}");
    let x = lines.caret_place(1).0;
    assert_eq!(lines.vertical(1, x, true), Some(4));
    assert_eq!(lines.vertical(4, x, false), Some(1));
    assert_eq!(lines.vertical(1, x, false), None);
    assert_eq!(lines.vertical(4, x, true), None);
    assert_eq!(lines.line_ends(4), (3, 5));
    assert_eq!(lines.index_at_point(0.0, second + 1.0), 3);
    assert!((lines.height() - 2.0 * one.height()).abs() < 1.0);
    let open = typesetter.editable_in("ab\n", &font, Some(200.0));
    assert!((open.height() - lines.height()).abs() < 1.0);
    let wrapped = typesetter.editable_in("word word word word", &font, Some(40.0));
    assert!(wrapped.height() > 2.0 * one.height());
    assert_eq!(lines.boxes(0..5).len(), 2);
}

#[test]
fn editable_update_reshapes_only_changed_paragraphs_and_slices_visible_band() {
    let mut typesetter = Typesetter::default();
    let font = Font::MONOSPACE;
    let mut lines: Vec<String> = (0..100).map(|i| format!("log line {i:04}")).collect();
    let initial = lines.join("\n");
    let mut editable = typesetter.editable_in(&initial, &font, Some(400.0));
    let line_h = editable.height() / 100.0;

    // Editing one paragraph in the middle reshapes only that single paragraph.
    lines[50] = "log line 0050 edited".to_owned();
    let edited = lines.join("\n");
    assert_eq!(
        editable.update(&mut typesetter, &edited, &font, Some(400.0)),
        1
    );

    // Appending two lines reshapes only the two new paragraphs.
    lines.push("log line 0100".to_owned());
    lines.push("log line 0101".to_owned());
    let appended = lines.join("\n");
    assert_eq!(
        editable.update(&mut typesetter, &appended, &font, Some(400.0)),
        2
    );
    assert_eq!(editable.logical_line_tops().len(), 102);

    // Viewport band slices only the paragraphs inside the band.
    let band_top = 40.0 * line_h;
    let band_bot = 45.0 * line_h;
    let band_lines = editable.logical_line_tops_in_band(Some((band_top, band_bot)));
    assert!(band_lines.len() <= 7, "got {} lines", band_lines.len());
    let band_set = editable.runs_in_band(Some((band_top, band_bot)));
    assert!(!band_set.runs.is_empty());
    assert!(
        band_set
            .runs
            .iter()
            .all(|run| run.bottom >= band_top && run.top <= band_bot)
    );

    // Empty paragraphs report the full line height instead of a 1 px floor.
    let with_blank = typesetter.editable_in("first\n\nthird", &font, Some(400.0));
    let tops = with_blank.logical_line_tops();
    assert_eq!(tops.len(), 3);
    let blank_height = tops[1].2 - tops[1].1;
    let first_height = tops[0].2 - tops[0].1;
    assert!(
        (blank_height - first_height).abs() < 1.0,
        "blank line height {blank_height} vs first line {first_height}"
    );
}

#[test]
fn editable_styled_shapes_spans_incrementally_and_shifts_spots() {
    let mut typesetter = Typesetter::default();
    let text = "plain line\nbold word";
    let bold_start = "plain line\n".len();
    let span = StyleSpan {
        range: bold_start..(bold_start + 4),
        weight: Some(Weight::BOLD),
        italic: false,
        monospace: false,
        font_family: None,
        font_size: None,
    };
    let mut editable =
        typesetter.editable_in_styled(text, &Font::BODY, None, std::slice::from_ref(&span));
    let set = editable.runs_in_band(None);
    assert!(
        set.spots
            .iter()
            .any(|spot| spot.text.start >= bold_start && spot.text.end <= bold_start + 4),
        "runs_in_band must expose byte-shifted spots for second paragraph"
    );
    // Updating with identical text and spans reshapes 0 paragraphs.
    assert_eq!(
        editable.update_styled(&mut typesetter, text, &Font::BODY, None, &[span]),
        0
    );
    // Changing only the second paragraph's span reshapes only 1 paragraph.
    let mono_span = StyleSpan {
        range: bold_start..(bold_start + 4),
        weight: None,
        italic: false,
        monospace: true,
        font_family: None,
        font_size: None,
    };
    assert_eq!(
        editable.update_styled(&mut typesetter, text, &Font::BODY, None, &[mono_span]),
        1
    );
}

#[test]
fn runs_in_band_retains_lines_whose_ascenders_or_descenders_enter_band() {
    let mut typesetter = Typesetter::default();
    let editable = typesetter.editable_in("Hg\nHg\nHg", &Font::BODY, Some(400.0));
    let full = editable.runs_in_band(None);
    assert_eq!(full.runs.len(), 3);

    let middle_run = &full.runs[1];
    let baseline = middle_run.glyphs[0].y;
    let middle_spot = full
        .spots
        .iter()
        .find(|spot| spot.top <= baseline && baseline <= spot.bottom)
        .expect("spot for middle line");
    assert!(middle_spot.top + 2.0 < baseline);
    assert!(baseline + 2.0 < middle_spot.bottom);

    // Band intersecting only the ascender region above the middle baseline.
    let ascender_band = (middle_spot.top, baseline - 1.0);
    let ascender_set = editable.runs_in_band(Some(ascender_band));
    assert!(
        ascender_set
            .runs
            .iter()
            .any(|run| (run.glyphs[0].y - baseline).abs() < 0.01),
        "middle line ascender must not be culled when baseline lies below band"
    );

    // Band intersecting only the descender region below the middle baseline.
    let descender_band = (baseline + 1.0, middle_spot.bottom);
    let descender_set = editable.runs_in_band(Some(descender_band));
    assert!(
        descender_set
            .runs
            .iter()
            .any(|run| (run.glyphs[0].y - baseline).abs() < 0.01),
        "middle line descender must not be culled when baseline lies above band"
    );

    // Band strictly below the middle line must exclude it.
    let below_set = editable.runs_in_band(Some((middle_spot.bottom + 1.0, editable.height())));
    assert!(
        below_set
            .runs
            .iter()
            .all(|run| (run.glyphs[0].y - baseline).abs() > 0.5),
        "middle line must be culled when band starts past its line bottom"
    );
}

#[test]
fn single_paragraph_exposes_line_height_and_borrowed_set() {
    let mut typesetter = Typesetter::default();
    let single = typesetter.editable_in("fn main() {}", &Font::MONOSPACE, None);
    assert!(single.line_height() > 0.0);
    let borrowed = single.single_set().expect("single paragraph exposes set");
    let copied = single.runs_in_band(None);
    assert_eq!(borrowed.runs.len(), copied.runs.len());
    assert_eq!(borrowed.spots.len(), copied.spots.len());

    let multi = typesetter.editable_in("a\nb", &Font::MONOSPACE, None);
    assert!(multi.single_set().is_none());
}

#[test]
fn inverted_or_nan_band_and_mid_char_word_indices_do_not_panic() {
    let mut typesetter = Typesetter::default();
    let editable = typesetter.editable_in("привіт світ\nрядок", &Font::MONOSPACE, None);

    assert!(editable.runs_in_band(Some((100.0, 10.0))).runs.is_empty());
    assert!(
        editable
            .runs_in_band(Some((f32::NAN, 10.0)))
            .runs
            .is_empty()
    );
    assert_eq!(
        editable.logical_line_tops_in_band(Some((100.0, 10.0))),
        Vec::<(usize, f32, f32)>::new()
    );

    // Byte index 1 lies inside the 2-byte UTF-8 character 'п'; index 999 is out of bounds.
    let _ = editable.next_word(1);
    let _ = editable.previous_word(1);
    let _ = editable.word_at(1);
    let _ = editable.next_word(999);
    let _ = editable.previous_word(999);
    let _ = editable.word_at(999);
}

#[test]
fn rewrap_and_width_only_update_match_fresh_shaping_without_reshaping() {
    let mut typesetter = Typesetter::default();
    let text = "fn resize_handler(width: f32, height: f32) -> f32 { width + height }\nsecond wrapped paragraph with longer words to break across lines";
    let spans = [
        StyleSpan {
            range: 0..2,
            weight: Some(parley::FontWeight::BOLD),
            italic: false,
            monospace: false,
            font_family: None,
            font_size: None,
        },
        StyleSpan {
            range: 70..84,
            weight: None,
            italic: true,
            monospace: false,
            font_family: None,
            font_size: None,
        },
    ];

    let mut editable = typesetter.editable_in_styled(text, &Font::MONOSPACE, Some(420.0), &spans);
    assert!(!editable.rewrap(Some(420.0)));

    for next_width in [Some(180.0), Some(260.0), None, Some(150.0)] {
        let shaped =
            editable.update_styled(&mut typesetter, text, &Font::MONOSPACE, next_width, &spans);
        assert_eq!(shaped, 0, "width-only update must rewrap in place");
        let fresh = typesetter.editable_in_styled(text, &Font::MONOSPACE, next_width, &spans);
        assert_eq!(editable.width().to_bits(), fresh.width().to_bits());
        assert_eq!(editable.height().to_bits(), fresh.height().to_bits());
        for byte in [0, 12, 48, 72, text.len()] {
            assert_eq!(editable.caret_place(byte), fresh.caret_place(byte));
        }
        let got_set = editable.runs_in_band(None);
        let fresh_set = fresh.runs_in_band(None);
        assert_eq!(got_set.runs.len(), fresh_set.runs.len());
        for (a, b) in got_set.runs.iter().zip(&fresh_set.runs) {
            assert_eq!(a.glyphs.len(), b.glyphs.len());
            for (ga, gb) in a.glyphs.iter().zip(&b.glyphs) {
                assert_eq!(ga.id, gb.id);
                assert_eq!(ga.x.to_bits(), gb.x.to_bits());
                assert_eq!(ga.y.to_bits(), gb.y.to_bits());
            }
        }
    }
}

#[test]
fn rtl_paragraphs_move_visually_left_and_right_across_newlines() {
    let mut typesetter = Typesetter::default();
    let text = "مرحبا\nعالم";
    let editable = typesetter.editable_in(text, &Font::BODY, None);
    let para0_end = "مرحبا".len();
    let para1_start = para0_end + 1;

    // On an RTL paragraph, logical para0_end is the visual left edge:
    // pressing Right must move visually rightward into paragraph 0, not jump to paragraph 1.
    let after_right = editable.right(para0_end);
    assert!(
        after_right < para0_end,
        "right() at visual left edge of RTL paragraph must enter paragraph, got {after_right} (para0_end={para0_end})"
    );

    // At the visual right edge of paragraph 0 (logical byte 0), pressing Right
    // must cross into paragraph 1.
    let crossed_right = editable.right(0);
    assert!(
        crossed_right >= para1_start,
        "right() at visual right edge of RTL paragraph 0 must cross into paragraph 1, got {crossed_right}"
    );

    // At logical start of RTL paragraph 1 (visual right edge), pressing Left
    // must move visually leftward into paragraph 1, not jump back to paragraph 0.
    let after_left = editable.left(para1_start);
    assert!(
        after_left > para1_start,
        "left() at visual right edge of RTL paragraph 1 must move into paragraph 1, got {after_left}"
    );
}

#[test]
fn vertical_navigation_does_not_skip_shorter_styled_line() {
    let mut typesetter = Typesetter::default();
    let base = Font::BODY.size(32.0);

    // Wrapped lines inside one paragraph styled smaller than base line_height:
    // caret_place clamps height up to self.line_height, so stepping by caret height
    // skips line 2 entirely.
    let wrapped = "aaaa bbbb cccc dddd eeee ffff";
    let wrapped_spans = [StyleSpan {
        range: 0..wrapped.len(),
        weight: None,
        italic: false,
        monospace: false,
        font_family: None,
        font_size: Some(6.0),
    }];
    let wrapped_ed = typesetter.editable_in_styled(wrapped, &base, Some(22.0), &wrapped_spans);
    let line_ranges: Vec<(std::ops::Range<usize>, f32, f32)> = wrapped_ed.paragraphs[0]
        .layout
        .lines()
        .map(|line| {
            let m = line.metrics();
            (line.text_range(), m.block_min_coord, m.block_max_coord)
        })
        .collect();
    assert!(
        line_ranges.len() >= 3,
        "expected >=3 wrapped lines, got {line_ranges:?}"
    );
    let (x, _, _) = wrapped_ed.caret_place(0);
    let down1 = wrapped_ed
        .vertical(0, x, true)
        .expect("line 2 must be reachable from line 1");
    assert!(
        line_ranges[1].0.contains(&down1),
        "vertical down from line 0 must land on line 1 ({:?}), got {down1}; lines={line_ranges:?}, line_h={}",
        line_ranges[1].0,
        wrapped_ed.line_height(),
    );
    let down2 = wrapped_ed
        .vertical(down1, x, true)
        .expect("line 3 must be reachable from line 2");
    assert!(
        line_ranges[2].0.contains(&down2),
        "second vertical down must land on line 2 ({:?}), got {down2}; lines={line_ranges:?}",
        line_ranges[2].0,
    );
    let up1 = wrapped_ed
        .vertical(down2, x, false)
        .expect("line 2 must be reachable going up from line 3");
    assert!(
        line_ranges[1].0.contains(&up1),
        "vertical up from line 2 must land on line 1 ({:?}), got {up1}",
        line_ranges[1].0,
    );
}
