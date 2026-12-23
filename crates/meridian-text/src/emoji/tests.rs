use super::{Presentation, presentation};

fn slices(text: &str) -> Vec<&str> {
    match presentation(text) {
        Presentation::None => Vec::new(),
        Presentation::Whole => vec![text],
        Presentation::Ranges(ranges) => ranges.into_iter().map(|r| &text[r]).collect(),
    }
}

#[test]
fn detects_emoji_sequences_without_swallowing_plain_text() {
    assert_eq!(slices("hi \u{1F600} ok"), vec!["\u{1F600}"]);
    assert_eq!(slices("\u{2764}\u{FE0F}"), vec!["\u{2764}\u{FE0F}"]);
    assert_eq!(slices("\u{2764}\u{FE0E}"), [""; 0]);
    assert_eq!(
        slices("1\u{FE0F}\u{20E3} #\u{20E3}"),
        vec!["1\u{FE0F}\u{20E3}", "#\u{20E3}"]
    );
    assert_eq!(slices("\u{1F1FA}\u{1F1F8}"), vec!["\u{1F1FA}\u{1F1F8}"]);
    assert_eq!(
        slices("\u{2764}\u{200D}\u{1F525}"),
        vec!["\u{2764}\u{200D}\u{1F525}"]
    );
    assert_eq!(
        slices("\u{1F469}\u{200D}\u{2695}\u{FE0F}"),
        vec!["\u{1F469}\u{200D}\u{2695}\u{FE0F}"]
    );
    assert_eq!(slices("\u{1F600}\u{200D}abc"), vec!["\u{1F600}"]);
    assert_eq!(slices("a\u{FE0F}"), [""; 0]);
    assert_eq!(slices("b\u{1F3FB}"), vec!["\u{1F3FB}"]);
    assert_eq!(slices("12345 # *"), [""; 0]);
}

#[test]
fn presentation_classifies_none_whole_and_ranges_inline_and_heap() {
    assert_eq!(presentation(""), Presentation::None);
    assert_eq!(presentation("plain ascii"), Presentation::None);
    assert_eq!(presentation("caf\u{00E9}"), Presentation::None);
    assert_eq!(presentation("\u{2764}\u{FE0E}"), Presentation::None);
    assert_eq!(presentation(&"caf\u{00E9} ".repeat(6)), Presentation::None);

    assert_eq!(presentation("\u{1F600}"), Presentation::Whole);
    assert_eq!(presentation("\u{2764}\u{FE0F}"), Presentation::Whole);
    assert_eq!(
        presentation("\u{1F469}\u{200D}\u{2695}\u{FE0F}"),
        Presentation::Whole
    );
    assert_eq!(presentation(&"\u{1F600}".repeat(20)), Presentation::Whole);

    assert_eq!(
        presentation("hi \u{1F600} ok"),
        Presentation::Ranges(std::iter::once(3..7).collect())
    );
    let long_mixed = "prefix longer than sixteen \u{1F600} end";
    let emoji_start = long_mixed.find('\u{1F600}').expect("emoji offset");
    assert_eq!(
        presentation(long_mixed),
        Presentation::Ranges(
            std::iter::once(emoji_start..emoji_start + '\u{1F600}'.len_utf8()).collect()
        )
    );
}
