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
    let text = typesetter.set(
        &one_line(title),
        font,
        Some(TITLE_MAX_WIDTH - 2.0 * TITLE_PAD_X),
    );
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
mod tests {
    use super::*;

    #[test]
    fn set_title_always_produces_even_height_for_circular_pill_radius() {
        let typesetter = Typesetter::default();
        for size in 9..=22 {
            let font = Font::from_description(&format!("Sans {size}"));
            let title = set_title(&typesetter, "Settings", &font, WHITE_INK);
            assert_eq!(
                title.size.h % 2,
                0,
                "font size {size}: pill height {} must be even",
                title.size.h
            );
        }
    }

    #[test]
    fn title_pill_rect_clamps_inside_output_usable_bounds() {
        let usable = Rectangle::new((0, 32).into(), (1280, 720).into());
        let size = Size::from((200.0, 32.0));
        let bottom_window = Rectangle::new((540.0, 500.0).into(), (200.0, 240.0).into());
        let clamped = title_pill_rect(bottom_window, size, usable);
        assert!(
            clamped.loc.y + clamped.size.h
                <= f64::from(usable.loc.y + usable.size.h) - TITLE_BELOW + 1e-6,
            "pill pushed past usable bottom: {clamped:?}"
        );
        let left_window = Rectangle::new((-40.0, 200.0).into(), (100.0, 100.0).into());
        let clamped_left = title_pill_rect(left_window, size, usable);
        assert!(
            clamped_left.loc.x >= f64::from(usable.loc.x) + TITLE_BELOW - 1e-6,
            "pill pushed past usable left: {clamped_left:?}"
        );
    }
}
