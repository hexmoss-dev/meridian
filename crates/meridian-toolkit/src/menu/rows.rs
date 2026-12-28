//! Menu row views, section dividers, horizontal strips, and inline or
//! cascading submenu pages.

use meridian_motion::Spring;
use meridian_style::Color;
use meridian_text::Font;
use xkbcommon::xkb::Keysym;

use super::{
    ARROW_OPACITY, CHECK, ITEM_SIDES, LINE, LINE_ENDS, LINE_SIDES, MenuItem, PADDING, SPACING,
    SWATCH, item::Toggle, item_corners, item_height, menu,
};
use crate::access::Role;
use crate::view::{
    Align, Insets, Paint, Side, Sink, View, Widget, WidgetAccess, WidgetInput, WidgetLayout,
    WidgetLook, WidgetMaterial, WidgetMotion, column, empty, icon, label,
};

const SUBMENU_GAP: f32 = 2.0;
const RADIO_DOT: f32 = 6.0;

#[track_caller]
fn toggle_indicator<M: 'static>(toggle: Option<Toggle>) -> View<M> {
    match toggle {
        Some(Toggle::Checkbox(true)) => icon("object-select-symbolic", CHECK)
            .align(Align::Center, Align::Center)
            .into(),
        Some(Toggle::Radio(true)) => crate::overlay![
            empty()
                .min_size(RADIO_DOT, RADIO_DOT)
                .max_width(RADIO_DOT)
                .max_height(RADIO_DOT)
                .radius(RADIO_DOT / 2.0)
                .background(Paint::Foreground(1.0))
                .align(Align::Center, Align::Center)
        ]
        .min_size(CHECK, CHECK)
        .align(Align::Center, Align::Center)
        .into(),
        _ => empty()
            .min_size(CHECK, CHECK)
            .align(Align::Center, Align::Center),
    }
}

#[track_caller]
fn leading_view<M: 'static>(
    leading: Option<View<M>>,
    icon_name: Option<String>,
) -> Option<View<M>> {
    leading
        .map(|view| view.align(Align::Center, Align::Center))
        .or_else(|| {
            icon_name.map(|name| icon(name, CHECK).align(Align::Center, Align::Center).into())
        })
}

#[track_caller]
pub(super) fn owned_menu_pages<M: Clone + 'static>(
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
fn item_label<M>(text: String, destructive: bool, widest: Option<f32>) -> View<M> {
    let text = label(text).ellipsize();
    let text = if destructive {
        text.color(crate::paint::GLASS_DESTRUCTIVE_TEXT)
    } else {
        text
    };
    let text = match widest {
        Some(widest) => text.max_text_width(widest),
        None => text,
    };
    text.align(Align::Start, Align::Center).into()
}

#[track_caller]
fn submenu_trigger_row<M: Clone + 'static>(
    item: MenuItem<M>,
    indented: bool,
    swatched: bool,
    slot: (usize, usize),
    target_page: usize,
) -> View<M> {
    let check = indented.then(|| toggle_indicator(item.toggle));
    let dot = swatched.then(|| swatch_view(item.swatch));
    let leading = leading_view(item.leading, item.icon_name);
    let key = ("item", slot, item.label.clone());
    let name = item.label.clone();
    let text = item_label(item.label, item.destructive, item.widest);
    let arrow = icon("go-next-symbolic", CHECK)
        .opacity(ARROW_OPACITY)
        .align(Align::End, Align::Center)
        .expand_width();
    let mut row = item_control(
        crate::row![..check, ..dot, ..leading, text, arrow]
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
pub(super) fn rows<M: Clone + 'static>(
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
    let indented = sections.iter().flatten().any(|item| {
        matches!(
            item.toggle,
            Some(Toggle::Checkbox(true) | Toggle::Radio(true))
        )
    });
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

fn menu_dim_opacity(look: &mut crate::view::Look, style: &meridian_style::Style) {
    look.opacity = if crate::view::widget::material::app_glass_active(style) {
        meridian_style::Glass::DIM_OPACITY
    } else {
        meridian_style::DIM
    };
}

#[track_caller]
fn heading_row<M>(text: String, widest: Option<f32>, slot: (usize, usize)) -> View<M> {
    let key = ("heading", slot, text.clone());
    let title = label(text).font(Font::SMALL).ellipsize();
    let title = match widest {
        Some(widest) => title.max_text_width(widest),
        None => title,
    };
    View::from(title)
        .styled(menu_dim_opacity)
        .align(Align::Start, Align::Center)
        .margin(Insets {
            top: 6.0,
            right: ITEM_SIDES,
            bottom: 4.0,
            left: ITEM_SIDES,
        })
        .key(key)
}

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
    let check = indented.then(|| toggle_indicator(item.toggle));
    let dot = swatched.then(|| swatch_view(item.swatch));
    let leading = leading_view(item.leading, item.icon_name);
    let key = ("item", slot, item.label.clone());
    let name = item.label.clone();
    let text = item_label(item.label, item.destructive, item.widest);
    let arrow = icon("go-next-symbolic", CHECK)
        .opacity(ARROW_OPACITY)
        .align(Align::End, Align::Center)
        .expand_width();
    let child = menu(sections);
    let mut row = item_control(
        crate::row![..check, ..dot, ..leading, text, arrow]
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
    let check = indented.then(|| toggle_indicator(item.toggle));
    let dot = swatched.then(|| swatch_view(item.swatch));
    let leading = leading_view(item.leading, item.icon_name);
    let key = ("item", slot, item.label.clone());
    let name = item.label.clone();
    let text = item_label(item.label, item.destructive, item.widest);
    let shortcut = item.shortcut.map(|accel| {
        let shown = crate::accelerator::label(&accel);
        let shown = if shown.is_empty() { accel } else { shown };
        View::from(label(shown).font(Font::SMALL))
            .styled(menu_dim_opacity)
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
            crate::row![..check, ..dot, ..leading, text, ..shortcut, ..arrow]
                .spacing(SPACING)
                .into(),
        )
        .enabled(item.enabled)
        .accessible_name(name)
        .key(key),
    );
    let row = match item.toggle {
        Some(Toggle::Checkbox(on)) => row.role(Role::MenuItemCheckBox).toggled(on),
        Some(Toggle::Radio(selected)) => row.role(Role::MenuItemRadio).toggled(selected),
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
pub(super) fn title_row<M: Clone + 'static>(title: String, back: M) -> View<M> {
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
