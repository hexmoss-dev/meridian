use std::collections::HashMap;

use meridian_loop::bus::error;

use super::{MAX_CHOICE_OPTIONS, MAX_CHOICES, MAX_TEXT_BYTES, parse_choices, validate_text};
use crate::portal::{Properties, owned};

type RawChoice = (String, String, Vec<(String, String)>, String);

#[test]
fn access_dialog_rejects_oversized_text_and_choices() {
    assert!(validate_text("title", &"a".repeat(MAX_TEXT_BYTES)).is_ok());
    let (kind, _) = validate_text("title", &"a".repeat(MAX_TEXT_BYTES + 1))
        .expect_err("oversized title must fail");
    assert_eq!(kind, error::INVALID_ARGS);

    let too_many_choices: Vec<RawChoice> = (0..=MAX_CHOICES)
        .map(|i| {
            (
                format!("c{i}"),
                "label".to_owned(),
                Vec::new(),
                String::new(),
            )
        })
        .collect();
    let options: Properties = HashMap::from([("choices".to_owned(), owned(too_many_choices))]);
    let Err((kind, _)) = parse_choices(&options) else {
        panic!("excess choices must fail");
    };
    assert_eq!(kind, error::INVALID_ARGS);

    let too_many_options: Vec<(String, String)> = (0..=MAX_CHOICE_OPTIONS)
        .map(|i| (format!("o{i}"), "opt".to_owned()))
        .collect();
    let options: Properties = HashMap::from([(
        "choices".to_owned(),
        owned(vec![(
            "c0".to_owned(),
            "label".to_owned(),
            too_many_options,
            String::new(),
        )]),
    )]);
    let Err((kind, _)) = parse_choices(&options) else {
        panic!("excess choice options must fail");
    };
    assert_eq!(kind, error::INVALID_ARGS);

    let oversized_option: Properties = HashMap::from([(
        "choices".to_owned(),
        owned(vec![(
            "c0".to_owned(),
            "label".to_owned(),
            vec![("o0".to_owned(), "x".repeat(MAX_TEXT_BYTES + 1))],
            String::new(),
        )]),
    )]);
    let Err((kind, _)) = parse_choices(&oversized_option) else {
        panic!("oversized option label must fail");
    };
    assert_eq!(kind, error::INVALID_ARGS);
}

#[test]
fn access_dialog_accepts_exact_choice_and_option_bounds() {
    let max_choices: Vec<RawChoice> = (0..MAX_CHOICES)
        .map(|i| {
            (
                format!("c{i}"),
                "label".to_owned(),
                Vec::new(),
                String::new(),
            )
        })
        .collect();
    let options: Properties = HashMap::from([("choices".to_owned(), owned(max_choices))]);
    assert_eq!(
        parse_choices(&options).expect("exact MAX_CHOICES").len(),
        MAX_CHOICES
    );

    let max_options: Vec<(String, String)> = (0..MAX_CHOICE_OPTIONS)
        .map(|i| (format!("o{i}"), "opt".to_owned()))
        .collect();
    let options: Properties = HashMap::from([(
        "choices".to_owned(),
        owned(vec![(
            "c0".to_owned(),
            "label".to_owned(),
            max_options,
            String::new(),
        )]),
    )]);
    let parsed = parse_choices(&options).expect("exact MAX_CHOICE_OPTIONS");
    assert_eq!(parsed[0].options.len(), MAX_CHOICE_OPTIONS);
}
