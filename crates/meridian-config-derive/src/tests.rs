use super::{choices, keys, renamed_as};

#[test]
fn names_are_written_as_serde_writes_them() {
    assert_eq!(renamed_as("icon_size", Some("kebab-case")), "icon-size");
    assert_eq!(renamed_as("NightLight", Some("kebab-case")), "night-light");
    assert_eq!(renamed_as("PowerOff", Some("lowercase")), "poweroff");
    assert_eq!(renamed_as("icon_size", Some("camelCase")), "iconSize");
    assert_eq!(renamed_as("icon_size", Some("PascalCase")), "IconSize");
    assert_eq!(renamed_as("icon_size", Some("UPPERCASE")), "ICONSIZE");
    assert_eq!(
        renamed_as("icon_size", Some("SCREAMING-KEBAB-CASE")),
        "ICON-SIZE"
    );
    assert_eq!(renamed_as("icon_size", None), "icon_size");
}

#[test]
fn derive_handles_generics_nested_serde_and_rejects_duplicate_limits() {
    let generic_enum: syn::DeriveInput =
        syn::parse_str("#[derive(Choices)] enum Mode<T> { One, Two, #[doc(hidden)] _Marker(T) }")
            .unwrap();
    let tokens = choices(&generic_enum)
        .expect("generic enum derives Choices")
        .to_string();
    assert!(
        tokens.contains("impl < T >"),
        "generic parameters must be preserved on Choices impl: {tokens}"
    );

    let nested_serde: syn::DeriveInput = syn::parse_str(
        "#[derive(Keys)] #[serde(bound(serialize = \"\"))] struct S { #[serde(rename(serialize = \"a\"))] x: u32 }",
    )
    .unwrap();
    assert!(
        keys(&nested_serde).is_ok(),
        "parenthesized nested serde attrs must not fail Keys derive"
    );

    let dup_limit: syn::DeriveInput = syn::parse_str(
        "#[derive(Keys)] struct S { #[key(items = 1)] #[key(items = 2)] x: Vec<String> }",
    )
    .unwrap();
    assert!(
        keys(&dup_limit).is_err(),
        "duplicate #[key] limits on one field must be rejected"
    );
}
