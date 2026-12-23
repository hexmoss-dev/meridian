use super::*;

use emojis::Group as Kind;

fn groups() -> Vec<Group> {
    let list = [
        ("😀", "grinning face", Kind::SmileysAndEmotion),
        ("☺\u{fe0f}", "smiling face", Kind::SmileysAndEmotion),
        ("👋", "waving hand", Kind::PeopleAndBody),
        ("👋🏻", "waving hand: light skin tone", Kind::PeopleAndBody),
        ("✌\u{fe0f}", "victory hand", Kind::PeopleAndBody),
        ("\u{1FAEA}", "not in any font", Kind::PeopleAndBody),
        ("❄\u{fe0f}", "snowflake", Kind::TravelAndPlaces),
        ("⛄", "snowman without snow", Kind::TravelAndPlaces),
        ("☃\u{fe0f}", "snowman", Kind::TravelAndPlaces),
    ];
    groups_of(list, |text| !text.contains('\u{1FAEA}'))
}

fn texts(emoji: &[&Emoji]) -> Vec<String> {
    emoji.iter().map(|emoji| emoji.text.clone()).collect()
}

#[test]
fn only_whole_emoji_a_font_draws_are_read_in_their_groups() {
    let groups = groups();
    let read: Vec<(&str, Vec<&str>)> = groups
        .iter()
        .map(|group| {
            (
                group.name.as_str(),
                group
                    .emoji
                    .iter()
                    .map(|emoji| emoji.text.as_str())
                    .collect(),
            )
        })
        .collect();
    assert_eq!(
        read,
        [
            ("smileys-emotion", vec!["😀", "☺\u{fe0f}"]),
            ("people-body", vec!["👋", "✌\u{fe0f}"]),
            ("travel-places", vec!["❄\u{fe0f}", "⛄", "☃\u{fe0f}"]),
        ]
    );
    assert_eq!(groups[0].emoji[0].name, "grinning face");
}

#[test]
fn the_whole_list_is_read_in_its_groups_without_tones() {
    let groups = read(|_| true);
    let names: Vec<&str> = groups.iter().map(|group| group.name.as_str()).collect();
    assert_eq!(names[0], "smileys-emotion");
    assert_eq!(names.last(), Some(&"flags"));
    assert_eq!(groups[0].emoji[0].text, "😀");
    let count: usize = groups.iter().map(|group| group.emoji.len()).sum();
    assert!(count > 1800, "{count}");
    assert!(groups.iter().flat_map(|group| &group.emoji).all(|emoji| {
        !emoji
            .text
            .chars()
            .any(|point| SKIN_TONES.contains(&u32::from(point)))
    }));
}

#[test]
fn emoji_are_found_by_the_starts_of_the_words_of_their_names() {
    let groups = groups();
    assert_eq!(
        texts(&find(&groups, "snow")),
        ["❄\u{fe0f}", "⛄", "☃\u{fe0f}"]
    );
    assert_eq!(texts(&find(&groups, "Face SMIL")), ["☺\u{fe0f}"]);
    assert!(find(&groups, "now").is_empty());
}

#[test]
fn an_emoji_named_as_typed_comes_first() {
    let groups = groups();
    assert_eq!(texts(&find(&groups, "snowman")), ["☃\u{fe0f}", "⛄"]);
    assert_eq!(
        texts(&find(&groups, "face")),
        ["😀", "☺\u{fe0f}"],
        "neither named so, in the list's order"
    );
}

#[test]
fn an_emoji_picked_goes_first_once_and_the_oldest_go() {
    let folder = tempfile::tempdir().unwrap();
    let store = Store::at(folder.path());
    for text in ["a", "b", "a"] {
        keep_picked_in(&store, text);
    }
    assert_eq!(store.get::<PickedEmoji>().recent, ["a", "b"]);
    for index in 0..RECENT {
        keep_picked_in(&store, &index.to_string());
    }
    let recent = store.get::<PickedEmoji>().recent;
    assert_eq!(recent.len(), RECENT);
    assert_eq!(recent[0], (RECENT - 1).to_string());
}

#[test]
fn recent_writer_serializes_rapid_picks_without_losing_entries() {
    let folder = tempfile::tempdir().unwrap();
    let store = Store::at(folder.path());
    let writer = RecentWriter::in_store(store.clone());
    let picks: Vec<String> = (0..12).map(|index| format!("e{index}")).collect();
    for pick in &picks {
        writer.keep(pick);
    }
    // Dropping joins the writer thread so every queued write has landed.
    drop(writer);
    let expected: Vec<String> = picks.into_iter().rev().collect();
    assert_eq!(store.get::<PickedEmoji>().recent, expected);
}
