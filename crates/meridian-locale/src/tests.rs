use crate::tr_noop;

#[test]
fn tr_macros_resolve_session_messages() {
    let search = crate::tr!("search");
    assert!(!search.is_empty() && search != "search", "{search}");
    assert_eq!(crate::tr!("search",), search);
    assert!(crate::tr!("secret-of-app", app = "demo").contains("demo"));
    assert!(crate::tr!("secret-of-app"; &[("app", "demo")]).contains("demo"));
    assert_eq!(tr_noop!("search"), "search");
}
