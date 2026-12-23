use super::{Change, Target, level, parse};

fn words(line: &str) -> Vec<String> {
    line.split_whitespace().map(str::to_owned).collect()
}

#[test]
fn levels_are_fractions_or_percentages() {
    assert_eq!(level("0.65"), Some(0.65));
    assert_eq!(level("65"), Some(0.65));
    assert_eq!(level("65%"), Some(0.65));
    assert_eq!(level("5%"), Some(0.05));
    assert_eq!(level("1"), Some(1.0));
    assert_eq!(level("DP-1"), None);
    assert_eq!(level("NaN"), None);
}

#[test]
fn the_display_is_the_current_one_unless_named() {
    assert_eq!(
        parse(None, &words("40")).ok().flatten(),
        Some((Target::Current, Change::Set(0.4)))
    );
    assert_eq!(
        parse(Some("DP-1"), &words("up 10")).ok().flatten(),
        Some((Target::Named("DP-1".to_owned()), Change::By(0.1)))
    );
    assert_eq!(
        parse(Some("*"), &words("down")).ok().flatten(),
        Some((Target::All, Change::By(-0.05)))
    );
    assert_eq!(
        parse(None, &words("up")).ok().flatten(),
        Some((Target::Current, Change::By(0.05)))
    );
    assert!(parse(None, &words("")).is_ok_and(|asked| asked.is_none()));
    assert!(parse(None, &words("brighter")).is_err());
    assert!(parse(None, &words("up lots")).is_err());
    assert!(parse(Some("DP-1"), &words("40 50")).is_err());
}
