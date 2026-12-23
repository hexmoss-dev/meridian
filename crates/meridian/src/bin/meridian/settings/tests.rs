use super::{Verb, parse, run_on};
use meridian_config::Store;
use toml::Value;

#[test]
fn a_key_is_described_and_kept_within_its_limit() {
    let root = tempfile::tempdir().expect("a folder");
    let store = Store::at(root.path());
    let described = run_on(
        &store,
        &Verb::Describe {
            group: "motion".to_owned(),
            key: Some("speed".to_owned()),
        },
    )
    .expect("described");
    assert_eq!(
        described,
        "speed: a number, from 0.25 to 4; default 1.0\n    \
             A multiple of the animations' usual speed, from 0.25 to 4.\n"
    );
    let set = |value: &str| {
        run_on(
            &store,
            &Verb::Set {
                group: "motion".to_owned(),
                key: "speed".to_owned(),
                value: value.to_owned(),
            },
        )
        .map_err(|error| error.to_string())
    };
    assert_eq!(
        set("9"),
        Err("speed in motion cannot be 9.0: it is from 0.25 to 4".to_owned())
    );
    assert_eq!(set("2"), Ok(String::new()));
}

#[test]
fn a_value_is_read_as_toml_or_else_as_text() {
    assert_eq!(parse("64"), Value::Integer(64));
    assert_eq!(parse("true"), Value::Boolean(true));
    assert_eq!(parse("\"left\""), Value::String("left".to_owned()));
    assert_eq!(parse("left"), Value::String("left".to_owned()));
    assert_eq!(
        parse("[\"a\", \"b\"]"),
        Value::Array(vec![
            Value::String("a".to_owned()),
            Value::String("b".to_owned())
        ])
    );
}
