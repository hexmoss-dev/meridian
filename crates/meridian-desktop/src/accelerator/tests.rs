use super::{Parsed, parse};

#[test]
fn parses_modifiers_aliases_and_above_tab() {
    assert_eq!(
        parse("<Primary><Mod1><Shift><Mod4>Above_Tab"),
        Some(Parsed {
            shift: true,
            control: true,
            alt: true,
            super_key: true,
            key: "grave",
        })
    );
    assert_eq!(parse("<Unknown>a"), None);
    assert_eq!(parse("<Control>"), None);
    assert_eq!(parse(""), None);
}
