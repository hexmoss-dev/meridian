use super::*;
use crate::tests::{LISTED, qwerty};

fn traced(word: &str, keys: &Keys) -> Vec<Point> {
    let centres = word_path(word, keys).expect("keys for each letter");
    let mut path = Vec::new();
    for (index, pair) in centres.windows(2).enumerate() {
        for step in 0..10 {
            let part = step as f32 / 10.0;
            let wobble = 0.25
                * (part * std::f32::consts::PI).sin()
                * if index % 2 == 0 { 1.0 } else { -1.0 };
            path.push((
                pair[0].0 + (pair[1].0 - pair[0].0) * part,
                pair[0].1 + (pair[1].1 - pair[0].1) * part + wobble,
            ));
        }
    }
    path.push(*centres.last().expect("a key"));
    path
}

#[test]
fn a_glide_through_a_word_s_keys_is_that_word() {
    let lexicon = Lexicon::parse(LISTED);
    let keys = qwerty();
    for word in [
        "the", "hello", "world", "quick", "typing", "keyboard", "going",
    ] {
        let found = lexicon.glide(&traced(word, &keys), &keys, 3);
        assert_eq!(found.first().map(String::as_str), Some(word), "{found:?}");
    }
}

#[test]
fn the_glide_s_shape_tells_apart_words_on_the_same_keys() {
    let lexicon = Lexicon::parse(LISTED);
    let keys = qwerty();
    let found = lexicon.glide(&traced("word", &keys), &keys, 3);
    assert_eq!(found.first().map(String::as_str), Some("word"), "{found:?}");
    let found = lexicon.glide(&traced("tie", &keys), &keys, 3);
    assert_eq!(found.first().map(String::as_str), Some("tie"), "{found:?}");
}

#[test]
fn letters_without_keys_of_their_own_glide_over_their_plain_ones() {
    let lexicon = Lexicon::parse(LISTED);
    let keys = qwerty();
    let found = lexicon.glide(&traced("cafe", &keys), &keys, 1);
    assert_eq!(found, ["café"]);
}

fn english() -> (String, Lexicon) {
    let listed = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../data/words/eng.tsv"
    ))
    .expect("the English words");
    let lexicon = Lexicon::parse(&listed);
    (listed, lexicon)
}

#[test]
fn a_glide_lifted_on_a_word_s_last_key_is_that_word_over_a_commoner_one() {
    let (_, lexicon) = english();
    let keys = qwerty();
    let found = lexicon.glide(&traced("hello", &keys), &keys, 3);
    assert_eq!(
        found.first().map(String::as_str),
        Some("hello"),
        "{found:?}"
    );
}

#[test]
fn common_words_glide_to_themselves() {
    let (listed, lexicon) = english();
    let keys = qwerty();
    let words: Vec<&str> = listed
        .lines()
        .filter_map(|line| line.split('\t').next())
        .filter(|word| word.len() > 1 && word.chars().all(|c| c.is_ascii_lowercase()))
        .take(500)
        .collect();
    let missed: Vec<(&str, String)> = words
        .iter()
        .filter_map(|&word| {
            let found = lexicon.glide(&traced(word, &keys), &keys, 1);
            let first = found.into_iter().next().unwrap_or_default();
            (first != word).then_some((word, first))
        })
        .collect();
    assert!(missed.len() * 20 <= words.len(), "missed {missed:?}");
}

#[test]
fn the_user_s_words_can_be_glided() {
    let mut lexicon = Lexicon::parse(LISTED);
    let keys = qwerty();
    let path = traced("meridian", &keys);
    assert_ne!(lexicon.glide(&path, &keys, 1), ["Meridian"]);
    lexicon.add("Meridian");
    assert_eq!(lexicon.glide(&path, &keys, 1), ["Meridian"]);
}

#[test]
fn glide_with_zero_count_or_non_finite_path_returns_empty() {
    let lexicon = Lexicon::parse(LISTED);
    let keys = qwerty();
    let valid = traced("hello", &keys);

    assert_eq!(
        lexicon.glide(&valid, &keys, 0),
        Vec::<String>::new(),
        "count == 0 must return no words"
    );

    let nan_path = [(f32::NAN, 0.0), (1.0, 0.0)];
    assert_eq!(
        lexicon.glide(&nan_path, &keys, 3),
        Vec::<String>::new(),
        "NaN coordinates must return empty"
    );

    let inf_path = [(0.0, 0.0), (f32::INFINITY, 1.0)];
    assert_eq!(
        lexicon.glide(&inf_path, &keys, 3),
        Vec::<String>::new(),
        "infinite coordinates must return empty"
    );

    let huge_finite = [(-1e38_f32, 0.0), (1e38_f32, 0.0)];
    let resampled = resample(&huge_finite, POINTS);
    assert!(
        resampled
            .iter()
            .all(|&(x, y)| x.is_finite() && y.is_finite()),
        "resample must keep coordinates finite: {resampled:?}"
    );
}
