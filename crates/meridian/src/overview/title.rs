//! The selected window's title, set in a pill.

use meridian_text::Font;

use crate::{
    geometry::{Logical, Point, Rectangle, Size},
    typeset::{Text, Typesetter, one_line},
};

/// The title's pill: text inset, how far below the window, how wide at most.
pub const TITLE_PAD_X: f64 = 12.0;
pub const TITLE_PAD_Y: f64 = 6.0;
pub const TITLE_BELOW: f64 = 10.0;
/// Premultiplied.
pub const TITLE_PILL: [f32; 4] = [0.0, 0.0, 0.0, 0.6];
pub const TITLE_MAX_WIDTH: f64 = 360.0;

/// The selected window's title, set in a pill.
#[derive(Debug)]
pub struct Title {
    /// The text alone; the GPU paints the pill under it, if any.
    pub text: Text,
    /// Premultiplied.
    pub ink: [f32; 4],
    pub size: Size<i32, Logical>,
}

pub(crate) const WHITE_INK: [f32; 4] = [1.0, 1.0, 1.0, 1.0];
pub(crate) const DARK_INK: [f32; 4] = [0.11, 0.11, 0.125, 1.0];

pub(crate) fn set_title(typesetter: &Typesetter, title: &str, font: &Font, ink: [f32; 4]) -> Title {
    set_title_within(
        typesetter,
        title,
        font,
        ink,
        TITLE_MAX_WIDTH - 2.0 * TITLE_PAD_X,
    )
}

pub(crate) fn set_title_within(
    typesetter: &Typesetter,
    title: &str,
    font: &Font,
    ink: [f32; 4],
    max_text_width: f64,
) -> Title {
    let text = typesetter.set(&one_line(title), font, Some(max_text_width.max(1.0)));
    let width = (text.size.w + 2.0 * TITLE_PAD_X).ceil() as i32;
    let raw_height = (text.size.h + 2.0 * TITLE_PAD_Y).ceil() as i32;
    // Even pill height keeps integer half-radius equal to half the shorter side
    // so glass panes stay circular capsules matching RoundedRect.
    let height = raw_height + (raw_height & 1);
    Title {
        text,
        ink,
        size: (width, height).into(),
    }
}

/// Logical placement of the overview title pill centered beneath `frame` and
/// clamped inside `usable` bounds so bottom-row windows do not push it off-screen.
pub(crate) fn title_pill_rect(
    frame: Rectangle<f64, Logical>,
    size: Size<f64, Logical>,
    usable: Rectangle<i32, Logical>,
) -> Rectangle<f64, Logical> {
    let usable = usable.to_f64();
    let min_x = usable.loc.x + TITLE_BELOW;
    let max_x = (usable.loc.x + usable.size.w - size.w - TITLE_BELOW).max(min_x);
    let x = (frame.loc.x + (frame.size.w - size.w) / 2.0).clamp(min_x, max_x);
    let min_y = usable.loc.y + TITLE_BELOW;
    let max_y = (usable.loc.y + usable.size.h - size.h - TITLE_BELOW).max(min_y);
    let y = (frame.loc.y + frame.size.h + TITLE_BELOW).clamp(min_y, max_y);
    Rectangle::new(Point::from((x, y)), size)
}

#[cfg(test)]
mod tests;
