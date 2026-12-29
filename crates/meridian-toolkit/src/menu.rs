//! Menus: a card of items in sections with a line between each, the items
//! filled under the pointer and gone through by Up and Down.

mod item;
mod rows;

use meridian_style::Tier;
use xkbcommon::xkb::Keysym;

pub(crate) use item::Toggle;
pub use item::{MenuItem, TopMenu, fitted};
use rows::{owned_menu_pages, rows, title_row};

use crate::access::Role;
use crate::view::{
    Align, Axis, Insets, IntoView, Side, View, WidgetAccess, WidgetInput, WidgetLayout, WidgetLook,
    column, empty, scroll,
};

pub(crate) const RADIUS: f32 = 14.5;
/// Maximum width of a menu card before labels ellipsize, in logical pixels.
pub const MAX_WIDTH: f32 = 320.0;
/// Inner padding around a menu card's items, in logical pixels.
pub const PADDING: f32 = 5.0;
/// How tall an item is, and how far its label is from its ends. Its
/// corners bend over as far as the card's less the padding.
#[cfg(any(test, all(feature = "testing", feature = "own-drawing")))]
pub(crate) const ITEM: f32 = meridian_style::Density::Default.metrics().menu_item;
pub(crate) const ITEM_SIDES: f32 = 10.0;
/// The mark of an item that is on, and the room kept for it before every
/// label once one item is checked.
pub(crate) const CHECK: f32 = 16.0;
/// Diameter of a leading color swatch before an item's label.
pub(crate) const SWATCH: f32 = 10.0;
pub(crate) const SPACING: f32 = 6.0;
pub(crate) const LINE: f32 = 0.16;
pub(crate) const LINE_ENDS: f32 = 4.0;
pub(crate) const FROM_POINT: (f32, f32) = (12.0, 8.0);
/// Modest vertical fingertip clearance for point-anchored menus opened via touch.
pub(crate) const FROM_POINT_TOUCH: (f32, f32) = (12.0, 24.0);

pub(crate) fn from_point_for(touch: bool) -> (f32, f32) {
    if touch { FROM_POINT_TOUCH } else { FROM_POINT }
}
pub(crate) const LINE_SIDES: f32 = 0.0;
pub(crate) const ARROW_OPACITY: f32 = 0.65;

fn uses_inline_submenu<M>(sections: &[Vec<MenuItem<M>>]) -> bool {
    sections.iter().flatten().any(|item| {
        let Some(sub) = &item.submenu else {
            return false;
        };
        item.inline_submenu || crate::density::inline_submenus() || uses_inline_submenu(sub)
    })
}

/// A menu of `sections`, those with no items left out, on a card of the
/// menu's tier; the first item has the focus as it opens, shown once the
/// keyboard is used.
#[track_caller]
pub fn menu<M: Clone + 'static>(
    sections: impl IntoIterator<Item = impl IntoIterator<Item = MenuItem<M>>>,
) -> View<M> {
    let sections: Vec<Vec<MenuItem<M>>> = sections
        .into_iter()
        .map(|section| section.into_iter().collect())
        .collect();
    if uses_inline_submenu(&sections) {
        return menu_card(scrolled(owned_menu_pages(None, None, sections))).max_width(MAX_WIDTH);
    }
    menu_card(scrolled(
        column(rows(None, sections))
            .arrow_navigation()
            .role(Role::Menu),
    ))
    .max_width(MAX_WIDTH)
}

/// A menu shown in the place of the one an item of which opened it, as
/// [`menu`] is: `title` over its `sections`, on an item going back that
/// tells `back` as it is pressed, or as Left is struck in the submenu.
#[track_caller]
pub fn submenu<M: Clone + 'static>(
    title: impl Into<String>,
    back: M,
    sections: impl IntoIterator<Item = impl IntoIterator<Item = MenuItem<M>>>,
) -> View<M> {
    let sections: Vec<Vec<MenuItem<M>>> = sections
        .into_iter()
        .map(|section| section.into_iter().collect())
        .collect();
    let left = back.clone();
    let title = Some(title_row(title.into(), back));
    if uses_inline_submenu(&sections) {
        return menu_card(scrolled(owned_menu_pages(title, Some(left), sections)))
            .max_width(MAX_WIDTH);
    }
    let rows = rows(title, sections);
    menu_card(scrolled(
        column(rows)
            .arrow_navigation()
            .role(Role::Menu)
            .on_key(move |keystroke| {
                (keystroke.pressed && keystroke.keysym == Keysym::Left).then(|| left.clone())
            }),
    ))
    .max_width(MAX_WIDTH)
}

#[track_caller]
fn scrolled<M: 'static>(rows: impl IntoView<M>) -> View<M> {
    scroll(Axis::Down, rows)
        .bar_ends_with_corners(
            (0.0, crate::view::CornerClearance::Menu),
            (0.0, crate::view::CornerClearance::Menu),
        )
        .max_content_size(f32::INFINITY)
        .into()
}

fn corner_divisor(style: &meridian_style::Style) -> f32 {
    if style.simple_corners {
        1.0
    } else {
        meridian_style::CONTINUOUS
    }
}

/// Outer corner radius of a menu or popover card in `style`, capped so rows
/// stay concentric continuous squircles inside `PADDING` without snapping
/// to circular pill ends.
pub(crate) fn card_radius(style: &meridian_style::Style) -> f32 {
    let max_outer = (item_height() / 2.0 + PADDING) / corner_divisor(style);
    (RADIUS * style.corner_scale).min(max_outer)
}

pub(crate) fn item_radius(style: &meridian_style::Style) -> f32 {
    (card_radius(style) - PADDING / corner_divisor(style)).max(0.0)
}

pub(crate) fn card_corners(look: &mut crate::view::Look, style: &meridian_style::Style) {
    look.radii = [card_radius(style); 4];
    look.corner_scale = Some(crate::view::CornerScaling::Concentric {
        simple: style.simple_corners,
    });
}

pub(crate) fn item_corners(look: &mut crate::view::Look, style: &meridian_style::Style) {
    look.radii = [item_radius(style); 4];
    look.corner_scale = Some(crate::view::CornerScaling::Concentric {
        simple: style.simple_corners,
    });
}

pub(crate) fn item_height() -> f32 {
    crate::density::density_metrics().menu_item
}

/// `content` on a card of the menu's tier, as menus are, for what opens
/// from a bar or a dock as they do.
#[track_caller]
pub fn menu_card<M: 'static>(content: impl IntoView<M>) -> View<M> {
    let content = content.into();
    let mut card = View::from(crate::overlay![content.margin(Insets::all(PADDING))].clip()).styled(
        |look, style| {
            crate::view::widget::material::app_part(look, style, Tier::Menu, style.floating);
            card_corners(look, style);
        },
    );
    card.look_mut().glass_scope = Some(crate::view::GlassScope::Scheme);
    card
}

/// A point `at` on its surface with `menu` beside it, below it or above as
/// `downward` says, as a menu opened at the pointer: `dismissed` is told as
/// it is clicked away or Escape is struck on it.
#[track_caller]
pub fn menu_at<M: Clone + 'static>(
    at: (f32, f32),
    downward: bool,
    menu: impl IntoView<M>,
    dismissed: M,
) -> View<M> {
    menu_at_for(at, downward, false, menu, dismissed)
}

/// A point `at` on its surface with `menu` beside it, below or above as
/// `downward` says, offset with fingertip clearance for touch input:
/// `dismissed` is told when it is tapped away or Escape is pressed.
#[track_caller]
pub fn menu_at_touch<M: Clone + 'static>(
    at: (f32, f32),
    downward: bool,
    menu: impl IntoView<M>,
    dismissed: M,
) -> View<M> {
    menu_at_for(at, downward, true, menu, dismissed)
}

#[track_caller]
fn menu_at_for<M: Clone + 'static>(
    at: (f32, f32),
    downward: bool,
    touch: bool,
    menu: impl IntoView<M>,
    dismissed: M,
) -> View<M> {
    let menu = menu.into();
    let (dx, vertical) = from_point_for(touch);
    let (side, dy) = if downward {
        (Side::Bottom, vertical)
    } else {
        (Side::Top, -vertical)
    };
    let escaped = dismissed.clone();
    let menu = menu.on_key(move |keystroke| {
        (keystroke.pressed && keystroke.keysym == Keysym::Escape).then(|| escaped.clone())
    });
    let mut anchor = empty()
        .min_size(1.0, 1.0)
        .align(Align::Start, Align::Start)
        .margin(Insets {
            top: at.1.round(),
            left: at.0.round(),
            ..Insets::default()
        })
        .popover(side, menu)
        .popover_align(Align::Start)
        .popover_offset(dx, dy)
        .on_popover_dismissed(dismissed);
    anchor.popover_options_mut().pointer = true;
    anchor
}

#[cfg(test)]
mod tests;
