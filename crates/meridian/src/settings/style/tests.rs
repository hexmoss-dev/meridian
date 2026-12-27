use super::*;

fn theme(id: &str) -> Theme {
    Theme {
        id: id.to_owned(),
        name: id.to_owned(),
    }
}

#[test]
fn a_cursor_list_tells_which_style_shows_each() {
    let choices = by_style(vec![theme("a"), theme("b"), theme("c")], "a", "b");
    let marks: Vec<_> = choices.iter().map(|choice| choice.uses.clone()).collect();
    assert_eq!(marks, [vec![LIGHT], vec![DARK], vec![]]);
    let shared = by_style(vec![theme("a")], "a", "a");
    assert_eq!(shared[0].uses, [LIGHT, DARK]);
}

#[test]
fn a_pick_is_for_both_styles_unless_told_one() {
    assert_eq!(sided("new", None, "a", "b"), ("new", "new"));
    assert_eq!(sided("new", Some(StyleSide::Light), "a", "b"), ("new", "b"));
    assert_eq!(sided("new", Some(StyleSide::Dark), "a", "b"), ("a", "new"));
}

#[test]
fn a_picture_in_use_from_elsewhere_is_listed_too() {
    let installed = Wallpaper {
        name: "Pair".to_owned(),
        light: "file:///pair-l.png".to_owned(),
        dark: "file:///pair-d.png".to_owned(),
        added: false,
    };
    let choices = wallpaper_choices(&[installed], "file:///pair-l.png", "file:///mine.png");
    assert_eq!(choices.len(), 2);
    assert_eq!(choices[0].uses, [LIGHT]);
    assert_eq!(choices[1].id, "/mine.png");
    assert_eq!(choices[1].uses, [DARK]);
}

#[test]
fn a_name_nothing_has_is_refused_saying_where_to_look() {
    let refused = listed(StyleKind::Icon, &[theme("a")], "b")
        .unwrap_err()
        .to_string();
    assert!(refused.contains("meridian style icon"), "{refused}");
    assert!(listed(StyleKind::Icon, &[theme("a")], "a").is_ok());
}

#[test]
fn cursor_size_rejects_negative_and_oversized_values() {
    let keys = Keys::new(None);
    assert!(matches!(
        keys.cursor(None, None, Some(-1)),
        Err(StyleError::CursorSize(-1))
    ));
    assert!(matches!(
        keys.cursor(None, None, Some(257)),
        Err(StyleError::CursorSize(257))
    ));
    assert!(matches!(
        keys.cursor(None, None, Some(100_000)),
        Err(StyleError::CursorSize(100_000))
    ));
    assert!(matches!(
        keys.cursor(None, None, Some(0)),
        Err(StyleError::NoFiles)
    ));
    assert!(matches!(
        keys.cursor(None, None, Some(256)),
        Err(StyleError::NoFiles)
    ));
}
