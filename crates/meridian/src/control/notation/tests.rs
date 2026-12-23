use super::*;

fn written_as(rgb: [u8; 3]) -> Vec<String> {
    written(rgb).into_iter().map(|(_, text)| text).collect()
}

#[test]
fn a_blue_is_written_in_every_notation() {
    assert_eq!(
        written_as([0x35, 0x84, 0xe4]),
        [
            "#3584e4",
            "rgb(53, 132, 228)",
            "hsl(213, 76%, 55%)",
            "hsv(213, 77%, 89%)",
            "oklch(61.4% 0.164 255.3)",
            "cmyk(77%, 42%, 0%, 11%)",
        ]
    );
}

#[test]
fn red_has_hue_zero_and_greys_have_no_hue_to_speak_of() {
    assert_eq!(
        written_as([255, 0, 0]),
        [
            "#ff0000",
            "rgb(255, 0, 0)",
            "hsl(0, 100%, 50%)",
            "hsv(0, 100%, 100%)",
            "oklch(62.8% 0.258 29.2)",
            "cmyk(0%, 100%, 100%, 0%)",
        ]
    );
    assert_eq!(
        written_as([255, 255, 255])[2..],
        [
            "hsl(0, 0%, 100%)",
            "hsv(0, 0%, 100%)",
            "oklch(100.0% 0.000 0.0)",
            "cmyk(0%, 0%, 0%, 0%)",
        ]
    );
    assert_eq!(
        written_as([0, 0, 0])[2..],
        [
            "hsl(0, 0%, 0%)",
            "hsv(0, 0%, 0%)",
            "oklch(0.0% 0.000 0.0)",
            "cmyk(0%, 0%, 0%, 100%)",
        ]
    );
}

#[test]
fn colours_across_every_hue_sector_write_consistently() {
    assert_eq!(
        written_as([0x0f, 0x8b, 0x8d])[2..5],
        [
            "hsl(181, 81%, 31%)",
            "hsv(181, 89%, 55%)",
            "oklch(57.9% 0.096 196.7)",
        ]
    );
    assert_eq!(
        written_as([0xe0, 0x55, 0x2b])[2..5],
        [
            "hsl(14, 74%, 52%)",
            "hsv(14, 81%, 88%)",
            "oklch(62.8% 0.182 36.8)",
        ]
    );
    assert_eq!(
        written_as([0x4a, 0x8f, 0x3c])[2..5],
        [
            "hsl(110, 41%, 40%)",
            "hsv(110, 58%, 56%)",
            "oklch(58.5% 0.137 140.4)",
        ]
    );
    assert_eq!(
        written_as([0xd6, 0x40, 0x6b])[2..5],
        [
            "hsl(343, 65%, 55%)",
            "hsv(343, 70%, 84%)",
            "oklch(59.9% 0.188 7.7)",
        ]
    );
    assert_eq!(
        written_as([0x80, 0x80, 0x80])[2..5],
        [
            "hsl(0, 0%, 50%)",
            "hsv(0, 0%, 50%)",
            "oklch(60.0% 0.000 0.0)",
        ]
    );
}
