use super::*;

fn open_with_groups(title_lines: &[usize]) -> Open {
    let titles = title_lines
        .iter()
        .enumerate()
        .map(|(index, &line)| Title {
            line,
            icon: "face-smile-symbolic",
            name: format!("Group {index}"),
        })
        .collect::<Vec<_>>();
    Open {
        at: At::default(),
        query: String::new(),
        lines: Rc::default(),
        rows: Vec::new(),
        bar: titles.clone(),
        titles,
        chosen: None,
        top: 0,
        scroll: (ScrollTo::Top(0), 0),
    }
}

#[test]
fn scrolling_within_a_group_reports_unchanged() {
    let mut open = open_with_groups(&[0, 5, 12]);
    assert_eq!(open.group_in_sight(), Some(0));

    assert!(!open.scrolled(10.0));
    assert_eq!(open.top, 0);
    assert!(!open.scrolled(4.0 * LINE));
    assert_eq!(open.top, 4);
    assert!(!open.scrolled(4.4 * LINE));
    assert_eq!(open.top, 4);
}

#[test]
fn scrolling_across_group_boundaries_reports_changed() {
    let mut open = open_with_groups(&[0, 5, 12]);

    assert!(open.scrolled(4.6 * LINE));
    assert_eq!(open.top, 5);
    assert_eq!(open.group_in_sight(), Some(1));

    assert!(!open.scrolled(11.0 * LINE));
    assert_eq!(open.top, 11);

    assert!(open.scrolled(12.0 * LINE));
    assert_eq!(open.top, 12);
    assert_eq!(open.group_in_sight(), Some(2));

    assert!(open.scrolled(4.0 * LINE));
    assert_eq!(open.top, 4);
    assert_eq!(open.group_in_sight(), Some(0));

    assert!(!open.scrolled(-20.0));
    assert_eq!(open.top, 0);
}

#[test]
fn scrolling_search_results_without_titles_reports_unchanged() {
    let mut open = open_with_groups(&[]);
    assert_eq!(open.group_in_sight(), None);

    assert!(!open.scrolled(3.0 * LINE));
    assert_eq!(open.top, 3);
    assert!(!open.scrolled(9.0 * LINE));
    assert_eq!(open.top, 9);
}

#[test]
fn fill_uses_supplied_in_memory_recent_emoji() {
    let mut open = open_with_groups(&[]);
    let groups = vec![Group {
        name: "smileys-emotion".to_owned(),
        icon: "emoji-people-symbolic",
        emoji: vec![meridian_emoji::Emoji {
            text: "😀".to_owned(),
            name: "grinning face".to_owned(),
        }],
    }];
    let recent = vec!["🎉".to_owned(), "🔥".to_owned()];
    Card::fill(&mut open, &groups, &recent, String::new());
    assert_eq!(open.titles.len(), 2);
    assert_eq!(open.titles[0].icon, "emoji-recent-symbolic");
    assert!(matches!(&open.lines[1], Line::Emoji(items) if items == &recent));
}

#[test]
fn stale_recent_read_does_not_clobber_newer_local_pick() {
    let dir = tempfile::tempdir().expect("temp dir");
    let writer = meridian_emoji::RecentWriter::in_store(meridian_config::Store::at(dir.path()));
    let mut cache = RecentCache::with_writer(writer);
    cache.seed(vec!["😀".to_owned()]);
    let stale_gen = cache.start_refresh().expect("refresh generation");

    cache.record_pick("🎉");
    assert_eq!(cache.items, vec!["🎉".to_owned(), "😀".to_owned()]);

    assert!(
        !cache.apply_read(stale_gen, vec!["😀".to_owned()]),
        "stale disk read must not overwrite a newer local pick"
    );
    assert_eq!(cache.items, vec!["🎉".to_owned(), "😀".to_owned()]);

    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while cache.writer.has_pending() && std::time::Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    let fresh_gen = cache
        .start_refresh()
        .expect("refresh allowed once writer settles");
    assert!(cache.apply_read(
        fresh_gen,
        vec!["🔥".to_owned(), "🎉".to_owned(), "😀".to_owned()],
    ));
    assert_eq!(
        cache.items,
        vec!["🔥".to_owned(), "🎉".to_owned(), "😀".to_owned()]
    );
}

#[test]
fn left_and_right_keys_edit_search_text_when_query_is_non_empty() {
    use meridian_toolkit::{
        surface::{Component, Surface, WindowOptions, window},
        testing::Driver,
    };

    struct FieldHarness {
        query: String,
        moves: Vec<(isize, isize)>,
    }

    impl Component for FieldHarness {
        type Message = Message;

        fn update(&mut self, message: Message) {
            match message {
                Message::Typed(text) => self.query = text,
                Message::Move(dx, dy) => self.moves.push((dx, dy)),
                _ => {}
            }
        }

        fn view(&self, _: &Context) -> Vec<Surface<Message>> {
            vec![window(
                "emoji",
                WindowOptions::default(),
                field(&self.query),
            )]
        }
    }

    // Empty query: plain Left/Right navigate the grid; Shift+Left does not.
    let mut empty_driver = Driver::with_size(320.0, 80.0, |_| FieldHarness {
        query: String::new(),
        moves: Vec::new(),
    });
    empty_driver.shortcut("Left");
    empty_driver.shortcut("Right");
    empty_driver.shortcut("<Shift>Left");
    assert_eq!(
        empty_driver.with(|harness| harness.moves.clone()),
        vec![(-1, 0), (1, 0)]
    );

    // Non-empty query: Left/Right edit text instead of moving the grid; Up/Down still move.
    let mut typing_driver = Driver::with_size(320.0, 80.0, |_| FieldHarness {
        query: "smile".to_owned(),
        moves: Vec::new(),
    });
    typing_driver.shortcut("Left");
    typing_driver.shortcut("<Shift>Left");
    typing_driver.shortcut("<Control>Left");
    typing_driver.shortcut("Right");
    assert!(
        typing_driver.with(|harness| harness.moves.is_empty()),
        "Left/Right must stay in the text field while a search query is present"
    );
    typing_driver.shortcut("Down");
    assert_eq!(
        typing_driver.with(|harness| harness.moves.clone()),
        vec![(0, 1)]
    );
}
