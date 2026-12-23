//! The header bar Meridian draws over windows it decorates, in the look
//! of its own apps' toolbars: how it is laid out and painted, and where its
//! buttons are.

use meridian_style::{
    Choices, Scheme, Style, alpha,
    window_buttons::{
        AT_REST, CIRCLE, CLOSE, FILL, MAXIMIZE, MINIMIZE, REACH_ACROSS, RIM, ROW, SPACING,
        UNFOCUSED,
    },
};
use meridian_text::Font;

use crate::{
    geometry::{Logical, Point, Rectangle},
    glass::premultiplied,
    settings::{Look, WindowButton},
    typeset::{Text, Typesetter, one_line},
};

pub const HEIGHT: i32 = 40;
/// How large a button's symbol is.
pub const SYMBOL: f64 = meridian_style::window_buttons::SYMBOL as f64;

const BUTTONS_IN: f64 = 18.0;
const SIDES: f64 = 12.0;
const TITLE_SPACING: f64 = 8.0;
const NEUTRAL_HOVER_FILL: f32 = FILL + 0.04;
const NEUTRAL_PRESS_FILL: f32 = FILL + 0.12;
const NEUTRAL_PRESS_RIM: f32 = RIM + 0.05;
const CLOSE_PRESS_DIM: f32 = 0.85;

/// What the bar shows.
#[derive(Debug, Clone, PartialEq)]
pub struct Content {
    pub width: i32,
    pub title: String,
    /// How far it is the window in use, from 0 to 1: on its way while the
    /// focus changes.
    pub active: f32,
    pub maximized: bool,
    pub can_maximize: bool,
    /// How much the top corners are cut to the window's radius, from none
    /// to whole.
    pub round: f32,
    /// How far the close, maximize and minimize buttons answer the pointer:
    /// 1 under it, 2 pressed, and on their way between.
    pub buttons: [f32; 3],
}

/// How the GPU paints the bar, in its logical pixels: colors premultiplied,
/// each button's middle across it, if it has one.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Paint {
    pub background: [f32; 4],
    pub radius: f32,
    pub close: Option<f32>,
    pub maximize: Option<f32>,
    pub minimize: Option<f32>,
    pub maximized: bool,
    /// Of close, maximize and minimize: the circle, the line round its
    /// edge, and the symbol on it.
    pub fills: [[f32; 4]; 3],
    pub rims: [[f32; 4]; 3],
    pub symbols: [[f32; 4]; 3],
}

/// The title, set, and where on the bar its top left goes.
#[derive(Debug)]
pub struct Title {
    pub text: Text,
    pub at: Point<f64, Logical>,
}

/// A title shown, and its color, premultiplied.
pub type Shown<'a> = (&'a Title, [f32; 4]);

#[derive(Debug, Clone, PartialEq)]
struct Written {
    text: String,
    font: Font,
    width: f64,
}

/// A window's titlebar: its title, set again only when it changes.
#[derive(Debug, Default)]
pub struct Titlebar {
    title: Option<(Written, Title)>,
}

impl Titlebar {
    /// The narrowest a decorated window may be: its buttons still fit.
    pub fn minimum_width(look: &Look) -> i32 {
        let side = |buttons: usize| {
            if buttons == 0 {
                SIDES
            } else {
                let buttons = buttons as f64;
                BUTTONS_IN
                    + buttons * f64::from(CIRCLE)
                    + (buttons - 1.0) * f64::from(SPACING)
                    + TITLE_SPACING
            }
        };
        (side(look.buttons.left.len()) + side(look.buttons.right.len())).ceil() as i32
    }

    /// How the bar is painted, and its title with its color, if it has
    /// one with room for it.
    pub fn draw(
        &mut self,
        look: &Look,
        content: &Content,
        typesetter: &Typesetter,
    ) -> (Paint, Option<Shown<'_>>) {
        let style = Style::new(Choices {
            scheme: if look.dark {
                Scheme::Dark
            } else {
                Scheme::Light
            },
            accent: look.accent,
            surface_tint: look.surface_tint,
            ..Choices::default()
        });
        let window = style.dialog;
        let at_rest = UNFOCUSED + (AT_REST - UNFOCUSED) * content.active;
        let mut paint = Paint {
            background: premultiplied(window.background),
            radius: look.rounded(f64::from(crate::window::CORNER_RADIUS)) as f32 * content.round,
            close: None,
            maximize: None,
            minimize: None,
            maximized: content.maximized,
            fills: [[0.0; 4]; 3],
            rims: [[0.0; 4]; 3],
            symbols: [[0.0; 4]; 3],
        };
        for (index, &answers) in content.buttons.iter().enumerate() {
            let drawn = if look.colored_window_buttons {
                colored_button_paint(index, answers, content.active, window.foreground)
            } else {
                neutral_button_paint(
                    index,
                    answers,
                    at_rest,
                    window.foreground,
                    style.destructive,
                )
            };
            [paint.symbols[index], paint.fills[index], paint.rims[index]] = drawn;
        }
        let width = f64::from(content.width);
        let (mut start, mut end) = (SIDES, width - SIDES);
        let half = f64::from(CIRCLE) / 2.0;
        for (button, center) in slots(look, content.width, content.can_maximize) {
            let slot = match button {
                WindowButton::Close => &mut paint.close,
                WindowButton::Maximize => &mut paint.maximize,
                WindowButton::Minimize => &mut paint.minimize,
            };
            *slot = Some(center as f32);
            if center < width / 2.0 {
                start = start.max(center + half + TITLE_SPACING);
            } else {
                end = end.min(center - half - TITLE_SPACING);
            }
        }
        if end <= start || content.title.is_empty() {
            self.title = None;
            return (paint, None);
        }
        let written = Written {
            text: content.title.clone(),
            font: look.title_font.clone(),
            width: end - start,
        };
        if self.title.as_ref().is_none_or(|(set, _)| *set != written) {
            let title = write(typesetter, &written, (start, f64::from(HEIGHT) / 2.0));
            self.title = Some((written, title));
        }
        let ink = premultiplied(window.foreground);
        (paint, self.title.as_ref().map(|(_, title)| (title, ink)))
    }

    /// The button under a point on the bar, in its own coordinates.
    pub fn button_at(
        look: &Look,
        width: i32,
        can_maximize: bool,
        x: f64,
        y: f64,
    ) -> Option<WindowButton> {
        slots(look, width, can_maximize)
            .into_iter()
            .find_map(|(button, center)| slot(center).contains((x, y)).then_some(button))
    }

    /// Where a button is on a bar `width` wide, if the bar has it.
    pub fn button_area(
        look: &Look,
        width: i32,
        can_maximize: bool,
        button: WindowButton,
    ) -> Option<Rectangle<f64, Logical>> {
        slots(look, width, can_maximize)
            .into_iter()
            .find_map(|(shown, center)| (shown == button).then(|| slot(center)))
    }
}

fn colored_button_paint(
    index: usize,
    answers: f32,
    active: f32,
    window_foreground: [f32; 4],
) -> [[f32; 4]; 3] {
    let colors = [CLOSE, MAXIMIZE, MINIMIZE][index];
    let hovered = answers.clamp(0.0, 1.0);
    let pressed = (answers - 1.0).clamp(0.0, 1.0);
    let unfocused_symbol = alpha(window_foreground, UNFOCUSED);
    let unfocused = [
        unfocused_symbol,
        alpha(unfocused_symbol, FILL),
        alpha(unfocused_symbol, RIM),
    ]
    .map(premultiplied);
    let colored_rest = [colors.ink_rest, colors.fill, colors.rim].map(premultiplied);
    let fill = mix(
        premultiplied(colors.fill),
        premultiplied(colors.pressed),
        pressed,
    );
    let colored_hover = [
        premultiplied(colors.ink_hover),
        fill,
        premultiplied(colors.rim),
    ];
    let focus = active.clamp(0.0, 1.0);
    std::array::from_fn(|channel| {
        let rest = mix(unfocused[channel], colored_rest[channel], focus);
        mix(rest, colored_hover[channel], hovered)
    })
}

fn neutral_button_paint(
    index: usize,
    answers: f32,
    at_rest: f32,
    window_foreground: [f32; 4],
    destructive: meridian_style::Signal,
) -> [[f32; 4]; 3] {
    let hovered = answers.clamp(0.0, 1.0);
    let pressed = (answers - 1.0).clamp(0.0, 1.0);
    let symbol = alpha(window_foreground, at_rest + (1.0 - at_rest) * hovered);
    let rest_fill = at_rest * FILL;
    let fill_alpha = rest_fill
        + (NEUTRAL_HOVER_FILL - rest_fill) * hovered
        + (NEUTRAL_PRESS_FILL - NEUTRAL_HOVER_FILL) * pressed;
    let rest_rim = at_rest * RIM;
    let rim_alpha = rest_rim + (RIM - rest_rim) * hovered + (NEUTRAL_PRESS_RIM - RIM) * pressed;
    let mut drawn = [
        symbol,
        alpha(window_foreground, fill_alpha),
        alpha(window_foreground, rim_alpha),
    ]
    .map(premultiplied);
    if index == 0 {
        let [r, g, b, a] = destructive.background;
        let pressed_red = [
            r * CLOSE_PRESS_DIM,
            g * CLOSE_PRESS_DIM,
            b * CLOSE_PRESS_DIM,
            a,
        ];
        let on_red_fill = mix(
            premultiplied(destructive.background),
            premultiplied(pressed_red),
            pressed,
        );
        let on_red = [
            premultiplied(destructive.foreground),
            on_red_fill,
            premultiplied(alpha(destructive.foreground, RIM)),
        ];
        for (drawn, on_red) in drawn.iter_mut().zip(on_red) {
            *drawn = mix(*drawn, on_red, hovered);
        }
    }
    drawn
}

fn mix(from: [f32; 4], to: [f32; 4], share: f32) -> [f32; 4] {
    std::array::from_fn(|channel| from[channel] + (to[channel] - from[channel]) * share)
}

fn slot(center: f64) -> Rectangle<f64, Logical> {
    let (across, down) = (
        f64::from(CIRCLE) / 2.0 + f64::from(REACH_ACROSS),
        f64::from(ROW) / 2.0,
    );
    let middle = f64::from(HEIGHT) / 2.0;
    Rectangle::new(
        (center - across, middle - down).into(),
        (2.0 * across, 2.0 * down).into(),
    )
}

fn slots(look: &Look, width: i32, can_maximize: bool) -> Vec<(WindowButton, f64)> {
    let step = f64::from(CIRCLE + SPACING);
    let first = BUTTONS_IN + f64::from(CIRCLE) / 2.0;
    let shown = move |&&button: &&WindowButton| button != WindowButton::Maximize || can_maximize;
    let left = (look.buttons.left.iter().filter(shown))
        .zip(0..)
        .map(|(&button, at)| (button, first + step * f64::from(at)));
    let right = (look.buttons.right.iter().filter(shown))
        .zip(0..)
        .map(|(&button, at)| (button, f64::from(width) - first - step * f64::from(at)));
    left.chain(right).collect()
}

fn write(typesetter: &Typesetter, written: &Written, (left, middle): (f64, f64)) -> Title {
    let text = typesetter.set(&one_line(&written.text), &written.font, Some(written.width));
    let at = Point::from((left, middle - text.size.h / 2.0));
    Title { text, at }
}

#[cfg(test)]
mod tests;
