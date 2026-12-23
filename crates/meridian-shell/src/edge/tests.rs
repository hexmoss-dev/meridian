use super::{Shade, text_on};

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

#[test]
fn plateless_shade_reuses_shared_glass_hysteresis_thresholds() {
    assert_eq!(Shade::Dark.after(157.0 / 255.0), Shade::Dark);
    assert_eq!(Shade::Dark.after(158.0 / 255.0), Shade::Light);
    assert_eq!(Shade::Light.after(123.0 / 255.0), Shade::Light);
    assert_eq!(Shade::Light.after(122.0 / 255.0), Shade::Dark);
}
