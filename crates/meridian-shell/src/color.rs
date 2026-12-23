//! Text that is one color and nothing else: hex, or the rgb, hsl, hsv,
//! oklch or cmyk function, as CSS and the color picker write them. Color
//! names are left out, being words more often than colors.

use meridian_toolkit::canvas::Color;

/// The color `text` is, if it is one.
pub fn parse(text: &str) -> Option<Color> {
    let text = text.trim();
    if let Some(hex) = text.strip_prefix('#') {
        return from_hex(hex);
    }
    let (name, inside) = text.strip_suffix(')')?.split_once('(')?;
    let parts: Vec<&str> = inside
        .split(|c: char| c == ',' || c == '/' || c.is_whitespace())
        .filter(|part| !part.is_empty())
        .collect();
    let name = name.trim().to_ascii_lowercase();
    let (parts, alpha) = match (name.as_str(), parts.len()) {
        ("cmyk", 4) => (parts.as_slice(), None),
        ("cmyk", _) => return None,
        (_, 3) => (parts.as_slice(), None),
        (_, 4) => (&parts[..3], Some(fraction(parts[3], 1.0)?)),
        _ => return None,
    };
    let [red, green, blue] = match name.as_str() {
        "rgb" | "rgba" => [
            fraction(parts[0], 255.0)?,
            fraction(parts[1], 255.0)?,
            fraction(parts[2], 255.0)?,
        ],
        "hsl" | "hsla" => meridian_accent::hsl_to_srgb(
            degrees(parts[0])?,
            fraction(parts[1], 100.0)?,
            fraction(parts[2], 100.0)?,
        ),
        "hsv" => meridian_accent::hsv_to_srgb(
            degrees(parts[0])?,
            fraction(parts[1], 100.0)?,
            fraction(parts[2], 100.0)?,
        ),
        "oklch" => meridian_accent::oklch_to_srgb(
            fraction(parts[0], 1.0)?,
            number(parts[1])?,
            degrees(parts[2])?,
        ),
        "cmyk" => {
            let ink = |part| fraction(part, 100.0);
            let black = ink(parts[3])?;
            [
                (1.0 - ink(parts[0])?) * (1.0 - black),
                (1.0 - ink(parts[1])?) * (1.0 - black),
                (1.0 - ink(parts[2])?) * (1.0 - black),
            ]
        }
        _ => return None,
    };
    let unit = |part: f64| part.clamp(0.0, 1.0) as f32;
    Some([red, green, blue, alpha.unwrap_or(1.0)].map(unit))
}

fn from_hex(hex: &str) -> Option<Color> {
    if !hex.bytes().all(|digit| digit.is_ascii_hexdigit()) {
        return None;
    }
    let digits: Vec<f32> = match hex.len() {
        3 | 4 => hex
            .chars()
            .map(|digit| digit.to_digit(16).map(|digit| digit as f32 * 17.0))
            .collect::<Option<_>>()?,
        6 | 8 => (0..hex.len())
            .step_by(2)
            .map(|at| u8::from_str_radix(&hex[at..at + 2], 16).ok().map(f32::from))
            .collect::<Option<_>>()?,
        _ => return None,
    };
    let alpha = digits.get(3).copied().unwrap_or(255.0);
    Some([digits[0], digits[1], digits[2], alpha].map(|part| part / 255.0))
}

fn number(part: &str) -> Option<f64> {
    part.parse().ok().filter(|number: &f64| number.is_finite())
}

fn fraction(part: &str, whole: f64) -> Option<f64> {
    match part.strip_suffix('%') {
        Some(percent) => Some(number(percent)? / 100.0),
        None => Some(number(part)? / whole),
    }
}

fn degrees(part: &str) -> Option<f64> {
    number(part.strip_suffix("deg").unwrap_or(part)).map(|hue| hue.rem_euclid(360.0))
}

#[cfg(test)]
mod tests;
