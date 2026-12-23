//! The numbers the human interface guidelines give, written from the
//! values the widgets use into `docs/hig/src/values.txt`, which their
//! chapters include by name, and into the page listing them. The test fails
//! while either file differs from what the code holds; run it with
//! `MERIDIAN_HIG_WRITE=1` to write them again.

mod style;
mod widgets;

use meridian_motion::Spring;
use meridian_style::{Choices, Color, Scheme, Shadow, Style};

#[doc(hidden)]
pub enum Entry {
    Value(&'static str, &'static str, String),
    Table(&'static str, &'static [&'static str], Vec<Vec<String>>),
}

#[derive(Default)]
struct Cited(Vec<Entry>);

impl Cited {
    fn value(&mut self, name: &'static str, what: &'static str, shown: String) {
        self.0.push(Entry::Value(name, what, shown));
    }

    fn table(&mut self, name: &'static str, head: &'static [&'static str], rows: &[Vec<String>]) {
        self.0.push(Entry::Table(name, head, rows.to_vec()));
    }
}

fn number(value: f32) -> String {
    let rounded = (value * 100.0).round() / 100.0;
    format!("{rounded}")
}

#[doc(hidden)]
#[must_use]
pub fn entries(accents: &[(&str, u32)], max_surface_tint: f32) -> Vec<Entry> {
    cited(accents, max_surface_tint).0
}

fn px(value: f32) -> String {
    format!("{} px", number(value))
}

fn share(value: f32) -> String {
    format!("{}%", number(value * 100.0))
}

fn hex(color: Color) -> String {
    let byte = |channel: f32| (channel * 255.0).round() as u8;
    let shown = format!(
        "`#{:02x}{:02x}{:02x}`",
        byte(color[0]),
        byte(color[1]),
        byte(color[2])
    );
    if color[3] < 1.0 {
        format!("{shown} at {}", share(color[3]))
    } else {
        shown
    }
}

fn millis(spring: Spring) -> String {
    format!("{} ms", number((spring.response * 1000.0) as f32))
}

fn spring_named(spring: Spring) -> String {
    let name = [
        ("quick", Spring::QUICK),
        ("swift", Spring::SWIFT),
        ("smooth", Spring::SMOOTH),
        ("slow", Spring::SLOW),
    ]
    .into_iter()
    .find(|(_, named)| named.response.to_bits() == spring.response.to_bits());
    match name {
        Some((name, _)) => format!("the {name} spring, {}", millis(spring)),
        None => millis(spring),
    }
}

fn cast(shadow: Shadow) -> Vec<String> {
    vec![px(shadow.y), px(shadow.blur), share(shadow.color[3])]
}

fn style(scheme: Scheme) -> Style {
    Style::new(Choices {
        scheme,
        glass_tint: 0.0,
        surface_tint: 0.0,
        corner_scale: 1.0,
        shadows: true,
        ..Choices::default()
    })
}

fn cited(accents: &[(&str, u32)], max_surface_tint: f32) -> Cited {
    let (light, dark) = (style(Scheme::Light), style(Scheme::Dark));
    let mut cited = Cited::default();
    style::collect(&mut cited, &light, &dark, accents, max_surface_tint);
    widgets::collect(&mut cited);
    cited
}
