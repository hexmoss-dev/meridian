use std::collections::BTreeSet;

use super::{BUILTINS, EN_US};

const EXPECTED_TAGS: &[&str] = &[
    "de", "es", "fr", "it", "ja", "ko", "pl", "pt-BR", "ru", "uk", "zh-CN",
];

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
    let bundled_tags: Vec<&str> = BUILTINS.iter().map(|&(tag, _)| tag).collect();
    assert_eq!(bundled_tags, EXPECTED_TAGS);
    for &(tag, source) in BUILTINS {
        assert_eq!(keys(source), english, "{tag} keys match en-US");
    }
}
