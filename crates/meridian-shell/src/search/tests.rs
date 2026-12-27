use super::{SESSION_ACTIONS, Searchable, Usage, find_apps};

fn app(name: &str, keywords: &str) -> Searchable {
    Searchable {
        name: name.to_lowercase(),
        haystack: keywords.to_lowercase(),
    }
}

fn found<'a>(apps: &'a [(&'a str, Searchable)], text: &str, usage: &Usage) -> Vec<&'a str> {
    find_apps(apps.iter().map(|(id, app)| (*id, app)), text, usage)
}

#[test]
fn a_name_starting_so_comes_before_a_word_of_it_before_the_rest() {
    let apps = [
        ("keywords", app("Zed", "terminal emulator")),
        ("holds", app("Gnometerminus", "")),
        ("word", app("Black Terminal", "")),
        ("starts", app("Terminal", "")),
    ];
    assert_eq!(
        found(&apps, "term", &Usage::default()),
        ["starts", "word", "holds", "keywords"]
    );
    assert_eq!(found(&apps, "nothing", &Usage::default()), [""; 0]);
}

#[test]
fn apps_found_alike_go_by_starts_then_by_how_lately_then_by_name() {
    let apps = [
        ("plain", app("Files", "")),
        ("often", app("Firefox", "")),
        ("lately", app("Fish", "")),
        ("also", app("Filezilla", "")),
    ];
    let usage = Usage::of(
        &[("often", 9), ("lately", 1), ("also", 1)],
        &["lately", "also"],
    );
    assert_eq!(
        found(&apps, "fi", &usage),
        ["often", "lately", "also", "plain"]
    );
    assert_eq!(
        found(&apps, "fi", &Usage::default()),
        ["plain", "also", "often", "lately"],
        "by name with nothing started"
    );
}

#[test]
fn a_better_match_beats_more_starts() {
    let apps = [
        ("often", app("Code Editor", "")),
        ("starts", app("Editor", "")),
    ];
    let usage = Usage::of(&[("often", 50)], &["often"]);
    assert_eq!(found(&apps, "edit", &usage), ["starts", "often"]);
}

#[test]
fn starts_returns_zero_for_unknown_and_count_for_recorded() {
    let usage = Usage::of(&[("often", 4)], &["often"]);
    assert_eq!(usage.starts("often"), 4);
    assert_eq!(usage.starts("never"), 0);
}

fn actions(text: &str) -> Vec<&'static str> {
    SESSION_ACTIONS
        .iter()
        .filter(|action| action.matches(text))
        .map(|action| action.name)
        .collect()
}

#[test]
fn what_the_session_can_do_is_found_by_its_names() {
    assert_eq!(actions("lo"), ["lock", "log-out"]);
    assert_eq!(actions("sleep"), ["suspend"]);
    assert_eq!(actions("suspend"), ["suspend"]);
    assert_eq!(actions("shut d"), ["power-off"]);
    assert_eq!(actions("off"), ["power-off"]);
    assert_eq!(actions("ower"), [""; 0]);
}

#[test]
fn record_start_bounds_starts_strictly_on_count_ties_and_keeps_latest() {
    let mut usage = Usage::default();
    for idx in 0..(super::USAGE_KEPT + 15) {
        usage.record_start(&format!("org.example.App{idx:03}.desktop"));
    }
    assert_eq!(usage.starts.len(), super::USAGE_KEPT);
    let newest = format!("org.example.App{:03}.desktop", super::USAGE_KEPT + 14);
    assert_eq!(usage.starts(&newest), 1);
}
