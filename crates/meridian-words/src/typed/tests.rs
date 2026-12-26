use super::*;
use crate::tests::{LISTED, qwerty};

#[test]
fn a_mistyped_word_is_corrected_to_the_likeliest_close_one() {
    let lexicon = Lexicon::parse(LISTED);
    let keys = qwerty();
    assert_eq!(lexicon.correction("teh", &keys).as_deref(), Some("the"));
    assert_eq!(lexicon.correction("hrllo", &keys).as_deref(), Some("hello"));
    assert_eq!(lexicon.correction("Wprld", &keys).as_deref(), Some("World"));
    assert_eq!(lexicon.correction("cafe", &keys).as_deref(), Some("café"));
}

#[test]
fn english_contractions_and_standalone_i_normalize_cleanly() {
    let lexicon = Lexicon::parse(
        "I\t12300000\ndon't\t1580000\nI'm\t1410000\ncan't\t631000\nwon't\t219000\n\
         id\t20000\nI'd\t500000\n",
    );
    let keys = qwerty();
    assert_eq!(lexicon.correction("dont", &keys).as_deref(), Some("don't"));
    assert_eq!(lexicon.correction("im", &keys).as_deref(), Some("I'm"));
    assert_eq!(lexicon.correction("cant", &keys).as_deref(), Some("can't"));
    assert_eq!(lexicon.correction("wont", &keys).as_deref(), Some("won't"));
    assert_eq!(lexicon.correction("i", &keys).as_deref(), Some("I"));
    // Known words like "id" must not be rewritten into contractions.
    assert_eq!(lexicon.correction("id", &keys), None);
}

#[test]
fn contraction_index_prefers_highest_weight_and_updates_on_user_add_and_remove() {
    let mut lexicon = Lexicon::parse("we're\t900000\nwer'e\t1000\n");
    let keys = qwerty();
    assert_eq!(lexicon.correction("were", &keys).as_deref(), Some("we're"));

    lexicon.add("y'all");
    assert_eq!(lexicon.correction("yall", &keys).as_deref(), Some("y'all"));

    lexicon.remove("y'all");
    assert_eq!(lexicon.correction("yall", &keys), None);
}

#[test]
fn words_and_what_is_not_only_letters_are_left_as_typed() {
    let lexicon = Lexicon::parse(LISTED);
    let keys = qwerty();
    assert_eq!(lexicon.correction("hell", &keys), None);
    assert_eq!(lexicon.correction("2nd", &keys), None);
    assert_eq!(lexicon.correction("xqzvbk", &keys), None);
    let lexicon = Lexicon::parse("a\t9000000\n");
    assert_eq!(lexicon.correction("q", &keys), None);
}

#[test]
fn a_neighbouring_key_s_letter_is_a_likelier_mistake() {
    let mut mistakes = Mistakes::new("gor", &qwerty());
    let near = mistakes.making("for", 2.0).expect("close enough");
    let far = mistakes.making("nor", 2.0).expect("close enough");
    assert!(near < far, "{near} beside {far}");
}

#[test]
fn corrections_are_as_each_word_held_alone_would_have_them() {
    let listed = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../data/words/eng.tsv"
    ))
    .expect("the English words")
    .lines()
    .take(3000)
    .collect::<Vec<_>>()
    .join("\n");
    let lexicon = Lexicon::parse(&listed);
    let keys = qwerty();
    for typed in [
        "teh", "hrllo", "wprld", "becuase", "q", "th", "peopel", "tyoing",
    ] {
        let length = fold(typed).chars().count();
        let most = allowed(length);
        let mut alone: Vec<(f32, &str)> = lexicon
            .folded
            .iter()
            .map(|&index| &lexicon.words[index])
            .filter(|word| word.length.abs_diff(length) as f32 <= most / SPARE)
            .filter_map(|word| {
                let made = Mistakes::new(typed, &keys).making(&word.folded, most)?;
                Some((made + (1.0 - word.weight) * RARITY, word.text.as_str()))
            })
            .collect();
        alone.sort_by(|one, other| one.0.total_cmp(&other.0));
        let mut expected: Vec<String> = Vec::new();
        for (_, word) in alone {
            let cased = cased_as(typed, word);
            if !expected.contains(&cased) {
                expected.push(cased);
            }
        }
        expected.truncate(20);
        assert_eq!(lexicon.corrections(typed, &keys, 20), expected, "{typed}");
    }
}

#[test]
fn words_past_the_mistakes_allowed_are_left_out_and_only_they() {
    let keys = qwerty();
    let words: Vec<&str> = LISTED
        .lines()
        .filter_map(|line| line.split('\t').next())
        .collect();
    for typed in ["teh", "hrllo", "wprld", "gor", "keybaord", "tyoing", "q"] {
        for word in &words {
            let made = Mistakes::new(typed, &keys)
                .making(word, f32::INFINITY)
                .expect("any word");
            for most in [0.5, 1.0, 2.0] {
                assert_eq!(
                    Mistakes::new(typed, &keys).making(word, most),
                    (made <= most).then_some(made),
                    "{typed} into {word} within {most}"
                );
            }
        }
    }
    // Two letters swapped reach back past a row already past it.
    for (typed, word) in [
        ("pcytbaxwi", "cpytvxawi"),
        ("gidkef", "fkeekf"),
        ("qtmnxagf", "qfnmxgaf"),
    ] {
        let made = Mistakes::new(typed, &keys)
            .making(word, f32::INFINITY)
            .expect("any word");
        let most = made.max(allowed(typed.len()));
        assert_eq!(
            Mistakes::new(typed, &keys).making(word, most),
            Some(made),
            "{typed} into {word}"
        );
    }
}

#[test]
fn corrections_bails_early_on_oversized_token() {
    let listed = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../data/words/eng.tsv"
    ))
    .expect("the English words");
    let lexicon = Lexicon::parse(&listed);
    let keys = qwerty();
    let long_token = "a".repeat(10_000);
    let started = std::time::Instant::now();
    let result = lexicon.corrections(&long_token, &keys, 3);
    let elapsed = started.elapsed();
    assert_eq!(result, Vec::<String>::new());
    assert!(
        elapsed < std::time::Duration::from_millis(50),
        "oversized token took {elapsed:?} instead of bailing early"
    );
}
