use super::*;

#[test]
fn failed_source_registration_leaves_asking_empty() {
    let (tx, _rx) = channel::channel();
    let mut inhibitors = ShortcutInhibitors::from_registration(tx, Err("loop closed"));
    assert!(inhibitors.begin_ask("org.example.App").is_none());
    assert!(inhibitors.asking.is_empty());
}

#[test]
fn begin_ask_deduplicates_and_finish_ask_clears_matching_request() {
    let (tx, _rx) = channel::channel();
    let mut inhibitors = ShortcutInhibitors::from_registration(tx, Ok::<(), &str>(()));
    let (path, _) = inhibitors
        .begin_ask("org.example.App")
        .expect("first ask starts");
    assert!(inhibitors.begin_ask("org.example.App").is_none());

    inhibitors.finish_ask("org.example.App", "/wrong/path");
    assert!(inhibitors.asking.contains_key("org.example.App"));

    inhibitors.finish_ask("org.example.App", &path);
    assert!(!inhibitors.asking.contains_key("org.example.App"));
    assert!(inhibitors.begin_ask("org.example.App").is_some());
}
