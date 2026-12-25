mod glass;
mod optics;
mod palette;

use super::*;

fn near(first: Color, second: Color) -> bool {
    first
        .iter()
        .zip(second)
        .all(|(first, second)| (first - second).abs() < 0.003)
}

fn hex(color: Color) -> u32 {
    color[..3].iter().fold(0, |hex, channel| {
        hex << 8 | (channel * 255.0).round() as u32
    })
}

fn near_hex(color: Color, wanted: u32) -> bool {
    hex(color)
        .to_be_bytes()
        .iter()
        .zip(wanted.to_be_bytes())
        .all(|(got, wanted)| got.abs_diff(wanted) <= 2)
}

fn untinted(scheme: Scheme) -> Choices {
    Choices {
        scheme,
        glass_tint: 0.0,
        surface_tint: 0.0,
        shadows: true,
        ..Choices::default()
    }
}

fn dark() -> Style {
    Style::new(untinted(Scheme::Dark))
}

fn composite_over(fg: Color, bg: Color) -> Color {
    let a = fg[3];
    [
        fg[0] * a + bg[0] * (1.0 - a),
        fg[1] * a + bg[1] * (1.0 - a),
        fg[2] * a + bg[2] * (1.0 - a),
        1.0,
    ]
}
