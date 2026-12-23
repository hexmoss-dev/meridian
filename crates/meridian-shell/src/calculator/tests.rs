use super::*;

fn worked(text: &str) -> Option<String> {
    evaluate(text).map(written)
}

#[test]
fn sums_follow_the_usual_order() {
    assert_eq!(worked("12*3+4").as_deref(), Some("40"));
    assert_eq!(worked("(1 + 2) × 3").as_deref(), Some("9"));
    assert_eq!(worked("2^3^2").as_deref(), Some("512"));
    assert_eq!(worked("-2^2").as_deref(), Some("-4"));
    assert_eq!(worked("2^-1").as_deref(), Some("0.5"));
    assert_eq!(worked("7 % 4").as_deref(), Some("3"));
    assert_eq!(worked("1/3").as_deref(), Some("0.3333333333"));
    assert_eq!(worked("0,5 + 1.25").as_deref(), Some("1.75"));
}

#[test]
fn what_is_not_a_sum_is_left_alone() {
    for text in [
        "firefox",
        "2048",
        "",
        "1 +",
        "(1 + 2",
        "1 / 0",
        "2 apples + 3",
    ] {
        assert_eq!(worked(text), None, "{text}");
    }
}

#[test]
fn a_sum_nested_past_any_meant_is_none() {
    for nesting in ["(", "-", "+", "2^"] {
        let text = format!("{}1+1", nesting.repeat(100_000));
        assert_eq!(worked(&text), None, "{nesting}");
    }
    assert_eq!(worked("-(-(2^3))").as_deref(), Some("8"));
    let deepest = format!("{}1+1{}", "(".repeat(63), ")".repeat(63));
    assert_eq!(worked(&deepest).as_deref(), Some("2"));
}
