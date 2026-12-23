use super::text_on;

#[test]
fn a_colour_chosen_has_the_text_most_seen_on_it() {
    let white = text_on([0.0, 0.0, 0.0, 1.0]);
    assert!(white.iter().all(|&channel| channel > 0.99), "{white:?}");
    let black = text_on([1.0, 1.0, 0.8, 1.0]);
    assert!(
        black[..3].iter().all(|&channel| channel < 0.01),
        "{black:?}"
    );
}
