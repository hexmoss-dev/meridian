use std::collections::BTreeSet;

use super::{EN_US, RU, UK};

fn keys(source: &str) -> BTreeSet<&str> {
    source
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .filter_map(|line| line.split_once('=').map(|(key, _)| key.trim()))
        .collect()
}

#[test]
fn bundled_translations_cover_all_english_keys() {
    let english = keys(EN_US);
    assert_ne!(english, BTreeSet::default());
    assert_eq!(keys(RU), english, "ru keys match en-US");
    assert_eq!(keys(UK), english, "uk keys match en-US");
}
