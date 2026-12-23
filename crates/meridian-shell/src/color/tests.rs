use super::*;

fn bytes(text: &str) -> Option<[u8; 4]> {
    parse(text).map(|color| color.map(|part| (part * 255.0).round() as u8))
}

#[test]
fn a_blue_is_read_in_every_notation_the_picker_writes() {
    let blue = Some([0x35, 0x84, 0xe4, 0xff]);
    assert_eq!(bytes("#3584e4"), blue);
    assert_eq!(bytes("rgb(53, 132, 228)"), blue);
    assert_eq!(bytes("oklch(61.4% 0.164 255.3)"), blue);
    // Rounded to whole percents and degrees, which come back a step off.
    for close in [
        "hsl(213, 76%, 55%)",
        "hsv(213, 77%, 89%)",
        "cmyk(77%, 42%, 0%, 11%)",
    ] {
        let [red, green, blue, _] = bytes(close).unwrap();
        assert!(
            red.abs_diff(0x35) <= 2 && green.abs_diff(0x84) <= 2 && blue.abs_diff(0xe4) <= 2,
            "{close} read as {red}, {green}, {blue}"
        );
    }
}

#[test]
fn css_forms_and_alpha_are_read() {
    assert_eq!(bytes("  #fff\n"), Some([255, 255, 255, 255]));
    assert_eq!(bytes("#ff000080"), Some([255, 0, 0, 0x80]));
    assert_eq!(bytes("rgb(255 0 0 / 50%)"), Some([255, 0, 0, 128]));
    assert_eq!(bytes("rgba(0, 0, 255, 0.5)"), Some([0, 0, 255, 128]));
    assert_eq!(bytes("hsl(120deg 100% 25%)"), Some([0, 128, 0, 255]));
    assert_eq!(bytes("RGB(100%, 0%, 0%)"), Some([255, 0, 0, 255]));
}

#[test]
fn hsl_hsv_and_oklch_round_trip_across_hues() {
    assert_eq!(bytes("hsl(0, 100%, 50%)"), Some([255, 0, 0, 255]));
    assert_eq!(bytes("hsl(60, 100%, 50%)"), Some([255, 255, 0, 255]));
    assert_eq!(bytes("hsl(180, 100%, 50%)"), Some([0, 255, 255, 255]));
    assert_eq!(bytes("hsl(240, 100%, 50%)"), Some([0, 0, 255, 255]));
    assert_eq!(bytes("hsl(300, 100%, 50%)"), Some([255, 0, 255, 255]));
    assert_eq!(bytes("hsv(120, 100%, 100%)"), Some([0, 255, 0, 255]));
    assert_eq!(bytes("hsv(181, 89%, 55%)"), Some([15, 138, 140, 255]));
    assert_eq!(bytes("oklch(57.9% 0.096 196.7)"), Some([15, 139, 141, 255]));
    assert_eq!(bytes("oklch(62.8% 0.182 36.8)"), Some([224, 85, 43, 255]));
    assert_eq!(bytes("oklch(60.0% 0.000 0.0)"), Some([128, 128, 128, 255]));
}

#[test]
fn text_that_is_not_only_a_colour_is_none() {
    for text in [
        "red",
        "#12345",
        "#ggg",
        "#fff and more",
        "rgb(1, 2)",
        "rgb(a, b, c)",
        "color: rgb(1, 2, 3)",
        "cmyk(1%, 2%, 3%)",
        "f(1, 2, 3)",
        "",
    ] {
        assert_eq!(bytes(text), None, "{text}");
    }
}
