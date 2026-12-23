use super::*;

#[test]
fn a_pace_of_no_bits_is_refused() {
    let serve = |pace: &str| Cli::try_parse_from(["meridian-stream", "serve", "--pace", pace]);
    assert!(serve("0").is_err());
    assert!(serve("1").is_ok());
}
