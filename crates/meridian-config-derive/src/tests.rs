use super::renamed_as;

#[test]
fn names_are_written_as_serde_writes_them() {
    assert_eq!(renamed_as("icon_size", Some("kebab-case")), "icon-size");
    assert_eq!(renamed_as("NightLight", Some("kebab-case")), "night-light");
    assert_eq!(renamed_as("PowerOff", Some("lowercase")), "poweroff");
    assert_eq!(renamed_as("icon_size", None), "icon_size");
}
