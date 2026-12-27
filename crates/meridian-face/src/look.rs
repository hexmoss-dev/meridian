//! How the lock screen and the login screen look: white on the backdrop,
//! and the cards and menus on it, on the shell's glass when glass is on.

use meridian_toolkit::{
    Align, Insets, Paint, Role, Spring, View, WidgetAccess, WidgetInput, WidgetLayout, WidgetLook,
    WidgetMotion, canvas::Color, column, overlay, style::Tier, surface::WidgetMaterial,
};

pub use meridian_toolkit::style::LOGIN_BACKDROP as BACKDROP;

pub const WHITE: Color = [1.0; 4];
pub const FOREGROUND: Paint = Paint::styled(|style| {
    Paint::Color(if style.glass {
        style.glass(Tier::Card).foreground
    } else {
        WHITE
    })
});
/// How much of its color text that matters less is drawn in.
pub const DIM: f32 = 0.55;
const CARD_RADIUS: f32 = 18.0;
const CARD_WIDTH: f32 = 320.0;
const ROW_RADIUS: f32 = 12.0;

/// `content` on a card, as what is playing and the notifications
/// waiting show under the date.
pub fn card<M>(content: View<M>) -> View<M> {
    overlay![content.margin(Insets {
        top: 10.0,
        right: 12.0,
        bottom: 10.0,
        left: 12.0,
    })]
    .min_size(CARD_WIDTH + 24.0, 0.0)
    .radius(CARD_RADIUS)
    .part(Tier::Card)
    .align(Align::Center, Align::Start)
    .margin(Insets {
        top: 24.0,
        ..Insets::default()
    })
    .into()
}

/// `rows` in a menu on the screen, there at once and fading out as it
/// closes, as the desktop's are.
pub fn menu<M>(rows: Vec<View<M>>) -> View<M> {
    overlay![
        column(rows)
            .arrow_navigation()
            .role(Role::Menu)
            .margin(Insets::all(6.0))
    ]
    .radius(CARD_RADIUS)
    .part(Tier::Menu)
    .animate(Spring::SWIFT)
    .into()
}

/// `content` as a row of a menu, to fill as a flat control.
pub fn menu_row<M>(content: View<M>) -> View<M> {
    overlay![content.margin(Insets {
        top: 6.0,
        right: 12.0,
        bottom: 6.0,
        left: 12.0,
    })]
    .radius(ROW_RADIUS)
    .role(Role::MenuItem)
    .into()
}

#[cfg(test)]
mod tests;
