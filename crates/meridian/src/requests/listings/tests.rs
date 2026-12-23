use super::*;

#[test]
fn words_are_quoted_for_the_shell_unless_plain() {
    assert_eq!(quoted("firefox"), "firefox");
    assert_eq!(
        quoted("--new-window=https://x.org/a"),
        "--new-window=https://x.org/a"
    );
    assert_eq!(quoted("two words"), "'two words'");
    assert_eq!(quoted("it's"), r"'it'\''s'");
    assert_eq!(quoted("$HOME"), "'$HOME'");
}

#[test]
fn keys_are_named_modifiers_first() {
    let modifiers = Modifiers {
        logo: true,
        shift: true,
        ..Modifiers::default()
    };
    assert_eq!(keys(modifiers, Keysym::Tab), "Super+Shift+Tab");
    assert_eq!(keys(Modifiers::default(), Keysym::Print), "Print");
}
