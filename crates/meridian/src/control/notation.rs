//! A picked color written out in the notations people paste it as.

/// `rgb` in each notation, by the name `meridian color --format` takes.
pub fn written(rgb: [u8; 3]) -> [(&'static str, String); 6] {
    let [red, green, blue] = rgb;
    let channels = unit(rgb);
    let (hue, saturation, lightness) = meridian_accent::srgb_to_hsl(channels);
    let hsv = meridian_accent::srgb_to_hsv(channels);
    let (ok_lightness, chroma, ok_hue) = meridian_accent::srgb_to_oklch(channels);
    let [cyan, magenta, yellow, black] = cmyk(rgb);
    let percent = |part: f64| (part * 100.0).round();
    [
        ("hex", format!("#{red:02x}{green:02x}{blue:02x}")),
        ("rgb", format!("rgb({red}, {green}, {blue})")),
        (
            "hsl",
            format!(
                "hsl({}, {}%, {}%)",
                hue.round(),
                percent(saturation),
                percent(lightness)
            ),
        ),
        (
            "hsv",
            format!(
                "hsv({}, {}%, {}%)",
                hue.round(),
                percent(hsv.1),
                percent(hsv.2)
            ),
        ),
        (
            "oklch",
            format!(
                "oklch({:.1}% {chroma:.3} {ok_hue:.1})",
                ok_lightness * 100.0
            ),
        ),
        (
            "cmyk",
            format!(
                "cmyk({}%, {}%, {}%, {}%)",
                percent(cyan),
                percent(magenta),
                percent(yellow),
                percent(black)
            ),
        ),
    ]
}

fn unit(rgb: [u8; 3]) -> [f64; 3] {
    rgb.map(|part| f64::from(part) / 255.0)
}

fn cmyk(rgb: [u8; 3]) -> [f64; 4] {
    let [red, green, blue] = unit(rgb);
    let black = 1.0 - red.max(green).max(blue);
    if black >= 1.0 {
        return [0.0, 0.0, 0.0, 1.0];
    }
    let ink = |part: f64| (1.0 - part - black) / (1.0 - black);
    [ink(red), ink(green), ink(blue), black]
}

#[cfg(test)]
mod tests;
