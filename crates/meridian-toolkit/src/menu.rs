//! Menus: a card of items in sections with a line between each, the items
//! filled under the pointer and gone through by Up and Down.

use meridian_motion::Spring;
use meridian_style::{Color, Tier};
use meridian_text::Font;
use xkbcommon::xkb::Keysym;

use crate::access::Role;
use crate::view::{
    Align, Axis, Insets, IntoView, Length, Paint, Side, Sink, View, Widget, WidgetAccess,
    WidgetInput, WidgetLayout, WidgetLook, WidgetMaterial, WidgetMotion, column, empty, icon,
    label, scroll,
};

pub(crate) const RADIUS: f32 = 14.5;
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
pub(crate) const LINE: f32 = 0.1;
pub(crate) const LINE_ENDS: f32 = 4.0;
pub(crate) const FROM_POINT: (f32, f32) = (12.0, 8.0);
/// Modest vertical fingertip clearance for point-anchored menus opened via touch.
pub(crate) const FROM_POINT_TOUCH: (f32, f32) = (12.0, 24.0);

pub(crate) fn from_point_for(touch: bool) -> (f32, f32) {
    if touch { FROM_POINT_TOUCH } else { FROM_POINT }
}
pub(crate) const LINE_SIDES: f32 = 0.0;
pub(crate) const ARROW_OPACITY: f32 = 0.3;

/// An item of a menu, telling its message as it is pressed.
#[must_use]
pub struct MenuItem<M> {
    label: String,
    pressed: Sink<M>,
    check: Option<bool>,
    swatch: Option<Color>,
    widest: Option<f32>,
    opens: bool,
    submenu: Option<Vec<Vec<MenuItem<M>>>>,
    inline_submenu: bool,
    leading: Option<View<M>>,
    shortcut: Option<String>,
    enabled: bool,
    heading: bool,
    destructive: bool,
    strip: Option<Vec<MenuItem<M>>>,
}

impl<M> MenuItem<M> {
    /// Transforms the message produced by this item and any nested submenu or
    /// strip items using `told`.
    pub fn map<N: 'static, F: Fn(M) -> N + 'static>(self, told: F) -> MenuItem<N>
    where
        M: 'static,
    {
        let meta = crate::view::MapperMeta::of::<F>();
        let told: std::rc::Rc<dyn Fn(M) -> N> = std::rc::Rc::new(told);
        self.mapped_meta(&told, meta)
    }

    pub(crate) fn mapped_meta<N: 'static>(
        self,
        told: &std::rc::Rc<dyn Fn(M) -> N>,
        meta: crate::view::MapperMeta,
    ) -> MenuItem<N>
    where
        M: 'static,
    {
        MenuItem {
            label: self.label,
            pressed: match self.pressed {
                Sink::Tell(message) => Sink::Tell(told(message)),
                Sink::Run(run) => Sink::Run(run),
            },
            check: self.check,
            swatch: self.swatch,
            widest: self.widest,
            opens: self.opens,
            submenu: self.submenu.map(|sections| {
                sections
                    .into_iter()
                    .map(|items| {
                        items
                            .into_iter()
                            .map(|item| item.mapped_meta(told, meta))
                            .collect()
                    })
                    .collect()
            }),
            inline_submenu: self.inline_submenu,
            leading: self.leading.map(|view| view.mapped_meta(told, meta)),
            shortcut: self.shortcut,
            enabled: self.enabled,
            heading: self.heading,
            destructive: self.destructive,
            strip: self.strip.map(|items| {
                items
                    .into_iter()
                    .map(|item| item.mapped_meta(told, meta))
                    .collect()
            }),
        }
    }

    /// Creates a menu item labeled `label` that sends `pressed` when activated.
    pub fn new(label: impl Into<String>, pressed: M) -> Self {
        Self::with_sink(label, Sink::Tell(pressed))
    }

    /// Creates a non-interactive dimmed menu item labeled `label`.
    pub fn disabled(label: impl Into<String>) -> Self {
        Self::with_sink(label, Sink::Run(std::rc::Rc::new(|| {}))).enabled(false)
    }

    /// A non-interactive dimmed section heading inside a menu, skipped by
    /// keyboard focus and pointer clicks.
    pub fn heading(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            pressed: Sink::Run(std::rc::Rc::new(|| {})),
            check: None,
            swatch: None,
            widest: None,
            opens: false,
            submenu: None,
            inline_submenu: false,
            leading: None,
            shortcut: None,
            enabled: false,
            heading: true,
            destructive: false,
            strip: None,
        }
    }

    /// A compact horizontal strip of items (such as emoji reactions or icon
    /// actions) rendered side-by-side inside a menu section.
    pub fn strip(items: impl IntoIterator<Item = MenuItem<M>>) -> Self {
        Self {
            label: String::new(),
            pressed: Sink::Run(std::rc::Rc::new(|| {})),
            check: None,
            swatch: None,
            widest: None,
            opens: false,
            submenu: None,
            inline_submenu: false,
            leading: None,
            shortcut: None,
            enabled: true,
            heading: false,
            destructive: false,
            strip: Some(items.into_iter().collect()),
        }
    }

    /// An item that opens a submenu of `sections` as a cascading child popup
    /// beside the item (or in place while the app is used by touch) without
    /// requiring submenu state in the component.
    pub fn submenu(
        label: impl Into<String>,
        sections: impl IntoIterator<Item = impl IntoIterator<Item = MenuItem<M>>>,
    ) -> Self {
        Self {
            label: label.into(),
            pressed: Sink::Run(std::rc::Rc::new(|| {})),
            check: None,
            swatch: None,
            widest: None,
            opens: true,
            submenu: Some(
                sections
                    .into_iter()
                    .map(|section| section.into_iter().collect())
                    .collect(),
            ),
            inline_submenu: false,
            leading: None,
            shortcut: None,
            enabled: true,
            heading: false,
            destructive: false,
            strip: None,
        }
    }

    /// An item that opens a submenu of `sections` in place inside the same
    /// menu card with a back row at its top.
    pub fn inline_submenu(
        label: impl Into<String>,
        sections: impl IntoIterator<Item = impl IntoIterator<Item = MenuItem<M>>>,
    ) -> Self {
        Self {
            inline_submenu: true,
            ..Self::submenu(label, sections)
        }
    }

    pub(crate) fn with_sink(label: impl Into<String>, pressed: Sink<M>) -> Self {
        Self {
            label: label.into(),
            pressed,
            check: None,
            swatch: None,
            widest: None,
            opens: false,
            submenu: None,
            inline_submenu: false,
            leading: None,
            shortcut: None,
            enabled: true,
            heading: false,
            destructive: false,
            strip: None,
        }
    }

    /// Returns the item's display label.
    pub fn label(&self) -> &str {
        &self.label
    }

    /// Reports whether the item is interactive.
    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    /// A toggle, marked while `on`.
    pub fn checked(mut self, on: bool) -> Self {
        self.check = Some(on);
        self
    }

    /// A leading color dot shown before the label.
    pub fn swatch(mut self, color: Color) -> Self {
        self.swatch = Some(color);
        self
    }

    /// A custom leading view shown before the label.
    pub fn leading(mut self, view: impl IntoView<M>) -> Self {
        self.leading = Some(view.into());
        self
    }

    /// Displays a dimmed keyboard shortcut hint at the trailing end of the item
    /// (parsed as an accelerator such as `"<Control>c"` when valid, or shown
    /// verbatim otherwise).
    pub fn shortcut(mut self, accelerator: impl Into<String>) -> Self {
        self.shortcut = Some(accelerator.into());
        self
    }

    /// One opening a submenu in the menu's place, as Right does while it
    /// has the focus: an arrow at its end says so.
    pub fn opens_submenu(mut self) -> Self {
        self.opens = true;
        self
    }

    /// Its label cut short with an ellipsis past `width`, as a long
    /// window title is.
    pub fn cut_short(mut self, width: impl Into<Length>) -> Self {
        self.widest = Some(width.into().0);
        self
    }

    /// Shown dimmed and not pressed while not `enabled`.
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// Marks the item as destructive, coloring its label in destructive red.
    pub fn destructive(mut self) -> Self {
        self.destructive = true;
        self
    }
}

/// `sections` with their labels cut short for a menu of them to be no
/// wider than `width`.
pub fn fitted<M>(
    width: impl Into<Length>,
    sections: impl IntoIterator<Item = impl IntoIterator<Item = MenuItem<M>>>,
) -> Vec<Vec<MenuItem<M>>> {
    let width = width.into().0;
    let sections: Vec<Vec<MenuItem<M>>> = sections
        .into_iter()
        .map(|section| section.into_iter().collect())
        .collect();
    let items = || sections.iter().flatten();
    let mut room = width - 2.0 * (PADDING + ITEM_SIDES);
    if items().any(|item| item.check == Some(true)) {
        room -= CHECK + SPACING;
    }
    if items().any(|item| item.swatch.is_some()) {
        room -= SWATCH + SPACING;
    }
    if items().any(|item| item.opens) {
        room -= CHECK + SPACING;
    }
    sections
        .into_iter()
        .map(|items| {
            items
                .into_iter()
                .map(|mut item| {
                    if item.strip.is_some() {
                        return item;
                    }
                    item.submenu = item.submenu.map(|sub| fitted(width, sub));
                    item.cut_short(room)
                })
                .collect()
        })
        .collect()
}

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
        return menu_card(scrolled(owned_menu_pages(None, None, sections)));
    }
    menu_card(scrolled(
        column(rows(None, sections))
            .arrow_navigation()
            .role(Role::Menu),
    ))
}

#[track_caller]
fn owned_menu_pages<M: Clone + 'static>(
    first: Option<View<M>>,
    on_left: Option<M>,
    sections: Vec<Vec<MenuItem<M>>>,
) -> View<M> {
    let mut pages: Vec<View<M>> = Vec::new();
    build_owned_page(&mut pages, 0, None, first, on_left, sections);
    crate::view::owned_stack(0_usize, pages)
        .slide(Spring::QUICK, crate::view::Axis::Across)
        .into()
}

#[track_caller]
fn build_owned_page<M: Clone + 'static>(
    pages: &mut Vec<View<M>>,
    id: usize,
    parent: Option<usize>,
    first: Option<View<M>>,
    on_left: Option<M>,
    sections: Vec<Vec<MenuItem<M>>>,
) {
    let slot = pages.len();
    pages.push(empty());
    let built_rows = build_rows(first, sections, |item, indented, swatched, slot, sub| {
        let child_id = pages.len();
        let title = item.label.clone();
        let row = submenu_trigger_row(item, indented, swatched, slot, child_id);
        let back = title_row_switch(title, id);
        build_owned_page(pages, child_id, Some(id), Some(back), None, sub);
        row
    });
    let mut page: View<M> = column(built_rows)
        .arrow_navigation()
        .role(Role::Menu)
        .key(id)
        .into();
    if let Some(parent_id) = parent {
        page.handlers_mut()
            .key_switch
            .push((Keysym::Left, crate::view::Key::of(parent_id)));
    } else if let Some(left) = on_left {
        page = page.on_key(move |keystroke| {
            (keystroke.pressed && keystroke.keysym == Keysym::Left).then(|| left.clone())
        });
    }
    pages[slot] = page;
}

#[track_caller]
fn submenu_trigger_row<M: Clone + 'static>(
    item: MenuItem<M>,
    indented: bool,
    swatched: bool,
    slot: (usize, usize),
    target_page: usize,
) -> View<M> {
    let check = indented.then(|| {
        icon("object-select-symbolic", CHECK)
            .opacity(if item.check == Some(true) { 1.0 } else { 0.0 })
            .align(Align::Center, Align::Center)
    });
    let dot = swatched.then(|| swatch_view(item.swatch));
    let leading = item.leading.map(|v| v.align(Align::Center, Align::Center));
    let key = ("item", slot, item.label.clone());
    let name = item.label.clone();
    let text = label(item.label);
    let text = if item.destructive {
        text.color(crate::paint::GLASS_DESTRUCTIVE_TEXT)
    } else {
        text
    };
    let text = match item.widest {
        Some(widest) => text.ellipsize().max_text_width(widest),
        None => text,
    };
    let arrow = icon("go-next-symbolic", CHECK)
        .opacity(ARROW_OPACITY)
        .align(Align::End, Align::Center)
        .expand_width();
    let mut row = item_control(
        crate::row![
            ..check,
            ..dot,
            ..leading,
            text.align(Align::Start, Align::Center),
            arrow
        ]
        .spacing(SPACING)
        .into(),
    )
    .enabled(item.enabled)
    .accessible_name(name)
    .role(Role::MenuItem)
    .key(key);
    let target = crate::view::Key::of(target_page);
    let handlers = row.handlers_mut();
    handlers.switch_page = Some(target);
    handlers.keeps_popover = true;
    handlers.key_switch.push((Keysym::Right, target));
    row
}

#[track_caller]
fn title_row_switch<M: 'static>(title: String, parent_page: usize) -> View<M> {
    let key = ("title", title.clone());
    let name = title.clone();
    let mut row = item_control(
        crate::overlay![
            icon("go-previous-symbolic", CHECK)
                .opacity(ARROW_OPACITY)
                .align(Align::Start, Align::Center),
            label(title)
                .font(Font::HEADING)
                .ellipsize()
                .align(Align::Center, Align::Center)
                .margin(Insets {
                    left: CHECK + SPACING,
                    right: CHECK + SPACING,
                    ..Insets::default()
                }),
        ]
        .into(),
    )
    .accessible_name(name)
    .accessible_description(crate::i18n::tr!("back"))
    .role(Role::MenuItem)
    .key(key);
    let handlers = row.handlers_mut();
    handlers.switch_page = Some(crate::view::Key::of(parent_page));
    handlers.keeps_popover = true;
    row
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
        return menu_card(scrolled(owned_menu_pages(title, Some(left), sections)));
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

#[track_caller]
fn section_line<M>(at: usize) -> View<M> {
    empty()
        .min_size(0.0, 1.0)
        .background(Paint::Foreground(LINE))
        .margin(Insets {
            top: LINE_ENDS,
            right: LINE_SIDES,
            bottom: LINE_ENDS,
            left: LINE_SIDES,
        })
        .key(("line", at))
}

#[track_caller]
fn rows<M: Clone + 'static>(
    first: Option<View<M>>,
    sections: Vec<Vec<MenuItem<M>>>,
) -> Vec<View<M>> {
    build_rows(first, sections, submenu_popup_row)
}

#[track_caller]
fn build_rows<M: Clone + 'static>(
    first: Option<View<M>>,
    sections: Vec<Vec<MenuItem<M>>>,
    mut on_submenu: impl FnMut(
        MenuItem<M>,
        bool,
        bool,
        (usize, usize),
        Vec<Vec<MenuItem<M>>>,
    ) -> View<M>,
) -> Vec<View<M>> {
    let sections: Vec<_> = sections
        .into_iter()
        .filter(|items| !items.is_empty())
        .collect();
    let indented = sections
        .iter()
        .flatten()
        .any(|item| item.check == Some(true));
    let swatched = sections.iter().flatten().any(|item| item.swatch.is_some());
    let mut rows = Vec::new();
    let has_leading = first.is_some();
    let mut first_focusable = first.map(|view| {
        rows.push(view);
        0
    });
    let mut strip_autofocused = false;
    for (at, items) in sections.into_iter().enumerate() {
        if at > 0 || has_leading {
            rows.push(section_line(at));
        }
        for (item_at, mut item) in items.into_iter().enumerate() {
            let slot = (at, item_at);
            if item.heading {
                rows.push(heading_row(item.label, item.widest, slot));
                continue;
            }
            if item.strip.as_ref().is_some_and(Vec::is_empty) {
                continue;
            }
            if let Some(strip) = item.strip {
                let focus_first = first_focusable.is_none() && !strip_autofocused;
                let (row, focused) = strip_row(strip, focus_first, slot);
                strip_autofocused |= focused;
                rows.push(row);
                continue;
            }
            if first_focusable.is_none() && !strip_autofocused && item.enabled {
                first_focusable = Some(rows.len());
            }
            let row = match item.submenu.take() {
                Some(sub) => on_submenu(item, indented, swatched, slot, sub),
                None => item_row(item, indented, swatched, slot),
            };
            rows.push(row);
        }
    }
    if let Some(at) = first_focusable
        && let Some(first) = rows.get_mut(at)
    {
        *first = std::mem::replace(first, empty()).autofocus();
    }
    rows
}

#[track_caller]
fn heading_row<M>(text: String, widest: Option<f32>, slot: (usize, usize)) -> View<M> {
    let key = ("heading", slot, text.clone());
    let title = label(text).font(Font::SMALL).opacity(crate::style::DIM);
    let title = match widest {
        Some(widest) => title.ellipsize().max_text_width(widest),
        None => title,
    };
    title
        .align(Align::Start, Align::Center)
        .margin(Insets {
            top: 6.0,
            right: ITEM_SIDES,
            bottom: 4.0,
            left: ITEM_SIDES,
        })
        .key(key)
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

/// `content` on a card of the menu's tier, as menus are, for what opens
/// from a bar or a dock as they do.
#[track_caller]
pub fn menu_card<M: 'static>(content: impl IntoView<M>) -> View<M> {
    let content = content.into();
    View::from(crate::overlay![content.margin(Insets::all(PADDING))].clip()).styled(
        |look, style| {
            crate::view::widget::material::app_part(look, style, Tier::Menu, style.floating);
            card_corners(look, style);
        },
    )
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
    let menu = menu.into();
    let (dx, vertical) = FROM_POINT;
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

const SUBMENU_GAP: f32 = 2.0;

#[track_caller]
fn swatch_view<M>(color: Option<Color>) -> View<M> {
    match color {
        Some(color) => crate::controls::swatch(color)
            .min_size(SWATCH, SWATCH)
            .max_width(SWATCH)
            .max_height(SWATCH)
            .radius(meridian_style::control_radius(SWATCH))
            .align(Align::Center, Align::Center),
        None => empty()
            .min_size(SWATCH, SWATCH)
            .max_width(SWATCH)
            .max_height(SWATCH)
            .align(Align::Center, Align::Center),
    }
}

#[track_caller]
fn submenu_popup_row<M: Clone + 'static>(
    item: MenuItem<M>,
    indented: bool,
    swatched: bool,
    slot: (usize, usize),
    sections: Vec<Vec<MenuItem<M>>>,
) -> View<M> {
    let check = indented.then(|| {
        icon("object-select-symbolic", CHECK)
            .opacity(if item.check == Some(true) { 1.0 } else { 0.0 })
            .align(Align::Center, Align::Center)
    });
    let dot = swatched.then(|| swatch_view(item.swatch));
    let leading = item.leading.map(|v| v.align(Align::Center, Align::Center));
    let key = ("item", slot, item.label.clone());
    let name = item.label.clone();
    let text = label(item.label);
    let text = if item.destructive {
        text.color(crate::paint::GLASS_DESTRUCTIVE_TEXT)
    } else {
        text
    };
    let text = match item.widest {
        Some(widest) => text.ellipsize().max_text_width(widest),
        None => text,
    };
    let arrow = icon("go-next-symbolic", CHECK)
        .opacity(ARROW_OPACITY)
        .align(Align::End, Align::Center)
        .expand_width();
    let child = menu(sections);
    let mut row = item_control(
        crate::row![
            ..check,
            ..dot,
            ..leading,
            text.align(Align::Start, Align::Center),
            arrow
        ]
        .spacing(SPACING)
        .into(),
    )
    .enabled(item.enabled)
    .accessible_name(name)
    .role(Role::MenuItem)
    .popover_on_press(Side::Right, child, None)
    .popover_align(Align::Start)
    .popover_offset(0.0, -PADDING)
    .key(key);
    row.handlers_mut().keeps_popover = true;
    let options = row.popover_options_mut();
    options.submenu = true;
    options.gap = PADDING + SUBMENU_GAP;
    row
}

#[track_caller]
fn item_row<M: Clone + 'static>(
    item: MenuItem<M>,
    indented: bool,
    swatched: bool,
    slot: (usize, usize),
) -> View<M> {
    let check = indented.then(|| {
        icon("object-select-symbolic", CHECK)
            .opacity(if item.check == Some(true) { 1.0 } else { 0.0 })
            .align(Align::Center, Align::Center)
    });
    let dot = swatched.then(|| swatch_view(item.swatch));
    let leading = item.leading.map(|v| v.align(Align::Center, Align::Center));
    let key = ("item", slot, item.label.clone());
    let name = item.label.clone();
    let text = label(item.label);
    let text = if item.destructive {
        text.color(crate::paint::GLASS_DESTRUCTIVE_TEXT)
    } else {
        text
    };
    let text = match item.widest {
        Some(widest) => text.ellipsize().max_text_width(widest),
        None => text,
    };
    let shortcut = item.shortcut.map(|accel| {
        let shown = crate::accelerator::label(&accel);
        let shown = if shown.is_empty() { accel } else { shown };
        label(shown)
            .font(Font::SMALL)
            .opacity(meridian_style::DIM)
            .align(Align::End, Align::Center)
            .expand_width()
            .margin(Insets {
                left: 12.0,
                ..Insets::default()
            })
    });
    let has_shortcut = shortcut.is_some();
    let arrow = item.opens.then(|| {
        let icon = icon("go-next-symbolic", CHECK)
            .opacity(ARROW_OPACITY)
            .align(Align::End, Align::Center);
        if has_shortcut {
            icon
        } else {
            icon.expand_width()
        }
    });
    let row = item.pressed.clone().attach_press(
        item_control(
            crate::row![
                ..check,
                ..dot,
                ..leading,
                text.align(Align::Start, Align::Center),
                ..shortcut,
                ..arrow
            ]
            .spacing(SPACING)
            .into(),
        )
        .enabled(item.enabled)
        .accessible_name(name)
        .key(key),
    );
    let row = match item.check {
        Some(on) => row.role(Role::MenuItemCheckBox).toggled(on),
        None => row.role(Role::MenuItem),
    };
    if !item.opens {
        return row;
    }
    let opened = item.pressed;
    let mut row = row;
    row.handlers_mut().keeps_popover = true;
    match opened {
        Sink::Tell(opened) => row.on_key(move |keystroke| {
            (keystroke.pressed && keystroke.keysym == Keysym::Right).then(|| opened.clone())
        }),
        Sink::Run(opened) => row.on_key(move |keystroke| {
            if keystroke.pressed && keystroke.keysym == Keysym::Right {
                opened();
            }
            None
        }),
    }
}

#[track_caller]
fn title_row<M: Clone + 'static>(title: String, back: M) -> View<M> {
    let key = ("title", title.clone());
    let name = title.clone();
    let mut row = item_control(
        crate::overlay![
            icon("go-previous-symbolic", CHECK)
                .opacity(ARROW_OPACITY)
                .align(Align::Start, Align::Center),
            label(title)
                .font(Font::HEADING)
                .ellipsize()
                .align(Align::Center, Align::Center)
                .margin(Insets {
                    left: CHECK + SPACING,
                    right: CHECK + SPACING,
                    ..Insets::default()
                }),
        ]
        .into(),
    )
    .on_press(back)
    .accessible_name(name)
    .accessible_description(crate::i18n::tr!("back"))
    .role(Role::MenuItem)
    .key(key);
    row.handlers_mut().keeps_popover = true;
    row
}

pub(crate) fn item_height() -> f32 {
    crate::density::density_metrics().menu_item
}

#[track_caller]
fn item_control<M: 'static>(content: View<M>) -> View<M> {
    View::from(
        crate::overlay![content.min_size(0.0, item_height()).margin(Insets {
            right: ITEM_SIDES,
            left: ITEM_SIDES,
            ..Insets::default()
        })]
        .item_control(true),
    )
    .styled(item_corners)
    .color_transition(Spring::QUICK)
}

#[track_caller]
fn strip_row<M: Clone + 'static>(
    items: Vec<MenuItem<M>>,
    autofocus_first: bool,
    slot: (usize, usize),
) -> (View<M>, bool) {
    let height = item_height();
    let mut focused = false;
    let buttons = items.into_iter().enumerate().map(|(index, item)| {
        let content: View<M> = if let Some(leading) = item.leading {
            leading.align(Align::Center, Align::Center)
        } else {
            let text = label(item.label.clone());
            let text = if item.destructive {
                text.color(crate::paint::GLASS_DESTRUCTIVE_TEXT)
            } else {
                text
            };
            text.align(Align::Center, Align::Center).into()
        };
        let mut button = item.pressed.attach_press(
            View::from(
                crate::overlay![
                    content
                        .min_size(height - 12.0, height)
                        .margin(Insets::x(6.0))
                ]
                .item_control(true),
            )
            .styled(item_corners)
            .color_transition(Spring::QUICK)
            .enabled(item.enabled)
            .accessible_name(item.label)
            .role(Role::MenuItem)
            .key(("strip-item", index)),
        );
        if autofocus_first && !focused && item.enabled {
            button = button.autofocus();
            focused = true;
        }
        button
    });
    (
        crate::row(buttons)
            .spacing(2.0)
            .align(Align::Center, Align::Center)
            .key(("strip", slot))
            .into(),
        focused,
    )
}

#[cfg(test)]
#[expect(
    clippy::allow_attributes,
    reason = "float_cmp in tests differs across clippy versions"
)]
#[allow(clippy::float_cmp, reason = "sizes laid out from whole numbers")]
mod tests;
