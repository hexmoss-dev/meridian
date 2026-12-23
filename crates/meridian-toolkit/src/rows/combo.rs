//! Combo rows, searchable combo rows, dropdown buttons, and popover cards.

use meridian_motion::Spring;
use meridian_style::{DIM, Tier};

use super::{
    control_pill_unset, error_label, fill_line, form_line, search_entry, size_control_pill,
};
use crate::{
    IntoView, Widget, WidgetAccess, WidgetInput, WidgetLayout, WidgetLook, WidgetMotion,
    access::Role,
    paint,
    view::{
        Align, Axis, Insets, Kind, Paint, Side, View, column, desktop_icon, icon, label, row,
        scroll,
    },
};

pub(crate) const MENU_WIDTH: f32 = 120.0;
pub(crate) const SEARCHED_MENU_WIDTH: f32 = 280.0;
pub(crate) const MENU_PADDING: f32 = crate::menu::PADDING;
pub(crate) const MENU_ROW_SIDES: f32 = crate::menu::ITEM_SIDES;
/// How tall the list of a combo row with a search is at most.
pub(crate) const SEARCHED_LIST: f32 = 300.0;
pub(crate) const CHOICE_ICON: f32 = 24.0;
const CHEVRON_SIZE: f32 = 16.0;
const VALUE_SPACING: f32 = 8.0;

/// A row choosing one of its choices, from [`combo_row`]: its title, a
/// subtitle under it, and the choice made at its end. Pressed, it opens a
/// menu of the choices beside it, on the one chosen, Up and Down moving on
/// from there and Home and End to the ends; the menu closes as a choice in
/// it is pressed, by Escape, or pressed outside.
#[must_use]
pub struct ComboRow<M> {
    line: View<M>,
    title: String,
    subtitle: String,
    shown: String,
    menu: View<M>,
    closed: Option<M>,
    error: Option<String>,
}

#[track_caller]
pub(super) fn choice_menu<M: 'static>(
    choices: &[String],
    chosen: usize,
    picked: impl Fn(usize) -> M,
) -> View<M> {
    let menu = column(choices.iter().enumerate().map(|(at, choice)| {
        let item = View::from(
            crate::overlay![
                crate::row![
                    label(choice.clone()).align(Align::Start, Align::Center),
                    icon("object-select-symbolic", 16.0)
                        .align(Align::Center, Align::Center)
                        .opacity(if at == chosen { 1.0 } else { 0.0 }),
                ]
                .spacing(6.0)
                .align(Align::Start, Align::Center)
                .margin(Insets {
                    top: 0.0,
                    right: MENU_ROW_SIDES,
                    bottom: 0.0,
                    left: MENU_ROW_SIDES,
                })
            ]
            .min_size(0.0, crate::menu::item_height()),
        )
        .styled(crate::menu::item_corners)
        .hover_background(paint::ROW_HOVER)
        .pressed_background(paint::LIST_ROW_PRESSED)
        .color_transition(Spring::QUICK)
        .on_press(picked(at))
        .accessible_name(choice.clone())
        .role(Role::MenuItemRadio)
        .toggled(at == chosen);
        // The keys go on from the one chosen, as the menu opens.
        if at == chosen { item.autofocus() } else { item }
    }))
    .arrow_navigation()
    .role(Role::Menu);
    popover_card(menu)
}

/// A row titled `title` showing which of `choices` is `chosen`, telling
/// `picked` with the one pressed in its menu.
#[doc(alias = "select")]
#[doc(alias = "picker")]
#[doc(alias = "combobox")]
#[track_caller]
pub fn combo_row<M: 'static>(
    title: impl Into<String>,
    choices: impl IntoIterator<Item = impl AsRef<str>>,
    chosen: usize,
    picked: impl Fn(usize) -> M,
) -> ComboRow<M> {
    let choices: Vec<String> = choices.into_iter().map(|s| s.as_ref().to_owned()).collect();
    ComboRow {
        line: opening_line(),
        title: title.into(),
        subtitle: String::new(),
        shown: choices.get(chosen).cloned().unwrap_or_default(),
        menu: choice_menu(&choices, chosen, picked),
        closed: None,
        error: None,
    }
}

/// A compact inline selector button, from [`dropdown`]: shows the chosen
/// choice beside a trailing chevron and opens a popover menu on press.
/// Fits directly inside a toolbar or compact filter bar.
#[must_use]
pub struct Dropdown<M> {
    button: View<M>,
    shown: String,
    menu: View<M>,
    closed: Option<M>,
    flat: bool,
    small: bool,
    on_toolbar: bool,
    leading: Option<View<M>>,
}

/// A compact selector button showing `choices[chosen]` with a popover menu
/// of `choices` telling `picked` with the index pressed.
#[doc(alias = "select")]
#[doc(alias = "picker")]
#[doc(alias = "combobox")]
#[track_caller]
pub fn dropdown<M: 'static>(
    choices: impl IntoIterator<Item = impl AsRef<str>>,
    chosen: usize,
    picked: impl Fn(usize) -> M,
) -> Dropdown<M> {
    let choices: Vec<String> = choices.into_iter().map(|s| s.as_ref().to_owned()).collect();
    Dropdown {
        button: control_pill_unset(opening_line().styled(|_, _| {})),
        shown: choices.get(chosen).cloned().unwrap_or_default(),
        menu: choice_menu(&choices, chosen, picked),
        closed: None,
        flat: false,
        small: false,
        on_toolbar: false,
        leading: None,
    }
}

impl<M> Dropdown<M> {
    /// Filled only under the pointer and while pressed, as toolbar buttons are.
    pub fn flat(mut self) -> Self {
        self.flat = true;
        self
    }

    /// Uses small-button height and radius for compact bars and inline groups.
    pub fn small(mut self) -> Self {
        self.small = true;
        self
    }

    /// Styles the dropdown for a toolbar capsule: flat, small-button height,
    /// and corners concentric with the enclosing capsule.
    pub fn on_toolbar(mut self) -> Self {
        self.flat = true;
        self.small = true;
        self.on_toolbar = true;
        self
    }

    /// A leading icon or indicator placed before the selected label.
    pub fn leading(mut self, view: impl IntoView<M>) -> Self {
        self.leading = Some(view.into());
        self
    }

    /// Tells `opened` when its menu opens.
    pub fn on_open(mut self, opened: M) -> Self {
        self.button.handlers_mut().press = Some(opened);
        self
    }

    /// Tells `closed` when its menu closes.
    pub fn on_close(mut self, closed: M) -> Self {
        self.closed = Some(closed);
        self
    }
}

impl<M: 'static> From<Dropdown<M>> for View<M> {
    fn from(dropdown: Dropdown<M>) -> Self {
        let Dropdown {
            mut button,
            shown,
            menu,
            closed,
            flat,
            small,
            on_toolbar,
            leading,
        } = dropdown;
        let mut parts: Vec<View<M>> = Vec::with_capacity(3);
        if let Some(lead) = leading {
            parts.push(lead.align(Align::Center, Align::Center));
        }
        parts.push(
            label(shown.clone())
                .ellipsize()
                .align(Align::Start, Align::Center)
                .into(),
        );
        parts.push(
            icon("pan-down-symbolic", 16.0)
                .opacity(DIM)
                .align(Align::Center, Align::Center)
                .into(),
        );
        let content = row(parts)
            .spacing(6.0)
            .align(Align::Center, Align::Center)
            .margin(Insets {
                top: 0.0,
                right: crate::button::SIDES,
                bottom: 0.0,
                left: crate::button::SIDES,
            });
        button.kind = Kind::Overlay(vec![content.into()]);
        let access = button
            .handlers_mut()
            .access
            .get_or_insert_with(Box::default);
        access.role.get_or_insert(Role::ComboBox);
        access.name.get_or_insert(shown.clone());
        access.shows.get_or_insert(shown);
        button.styling[0] = Box::new(move |_, look, style| {
            if !flat && !on_toolbar && style.app_glass() {
                crate::controls::app_glass_interactive(look, style);
            } else {
                if !flat {
                    look.fill = Some(Paint::Foreground(0.08).into());
                }
                look.hovered = Some(paint::ROW_HOVER.into());
                look.pressed = Some(paint::LIST_ROW_PRESSED.into());
            }
        });
        size_control_pill(button, small, on_toolbar)
            .color_transition(Spring::QUICK)
            .press_scale()
            .owned_popover(Side::Bottom, menu, closed)
    }
}

impl<M: 'static> IntoView<M> for Dropdown<M> {}

impl<M: 'static> Widget for Dropdown<M> {
    type Message = M;

    fn with_view(self, change: impl FnOnce(View<M>) -> View<M>) -> Self {
        Self {
            button: change(self.button),
            ..self
        }
    }
}

#[track_caller]
pub(crate) fn opening_line<M>() -> View<M> {
    let mut line: View<M> = crate::overlay(Vec::<View<M>>::new()).into();
    line.handlers_mut().opens_popover = true;
    line
}

impl<M> ComboRow<M> {
    /// Its subtitle, under its title; none while empty.
    pub fn subtitle(mut self, subtitle: impl Into<String>) -> Self {
        self.subtitle = subtitle.into();
        self
    }

    /// Tells `opened` as its menu opens.
    pub fn on_open(mut self, opened: M) -> Self {
        self.line.handlers_mut().press = Some(opened);
        self
    }

    /// Tells `closed` as its menu closes, whatever closed it.
    pub fn on_close(mut self, closed: M) -> Self {
        self.closed = Some(closed);
        self
    }

    /// Shows an inline validation error under the choice while `message` is
    /// non-empty.
    pub fn error(mut self, message: impl Into<String>) -> Self {
        let message = message.into();
        self.error = (!message.is_empty()).then_some(message);
        self
    }
}

impl<M: 'static> From<ComboRow<M>> for View<M> {
    fn from(combo_row: ComboRow<M>) -> Self {
        let ComboRow {
            mut line,
            title,
            subtitle,
            shown,
            menu,
            closed,
            error,
        } = combo_row;
        let value = crate::row![
            label(shown.clone())
                .ellipsize()
                .align(Align::End, Align::Center),
            icon("pan-down-symbolic", CHEVRON_SIZE).align(Align::Center, Align::Center),
        ]
        .spacing(6.0)
        .align(Align::End, Align::Center);
        let value = View::from(value).owned_popover(Side::Bottom, menu, closed);
        let control: View<M> = match error {
            Some(message) => crate::column![value, error_label(message)]
                .spacing(4.0)
                .align(Align::End, Align::Center)
                .into(),
            None => value,
        };
        let access = line.handlers_mut().access.get_or_insert_with(Box::default);
        access.role.get_or_insert(Role::ComboBox);
        access.name.get_or_insert(title.clone());
        access.description.get_or_insert(subtitle.clone());
        access.shows.get_or_insert(shown);
        fill_line(line, form_line(title, subtitle, control))
    }
}

impl<M: 'static> IntoView<M> for ComboRow<M> {}

impl<M: 'static> Widget for ComboRow<M> {
    type Message = M;

    fn with_view(self, change: impl FnOnce(View<M>) -> View<M>) -> Self {
        Self {
            line: change(self.line),
            ..self
        }
    }
}

/// `list` on the card of a menu popped over what opened it.
#[track_caller]
pub fn popover_card<M>(list: impl IntoView<M>) -> View<M> {
    let list = list.into();
    View::from(
        crate::overlay![list.margin(Insets::all(MENU_PADDING))]
            .min_size(MENU_WIDTH, 0.0)
            .clip(),
    )
    .styled(|look, style| {
        crate::view::widget::material::app_part(look, style, Tier::Menu, style.floating);
        crate::menu::card_corners(look, style);
    })
}

/// A choice in a combo row with a search: its icon, if it has one, and
/// its name, which the search finds it by.
#[must_use]
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    pub icon: Option<meridian_desktop::Icon>,
    pub name: String,
}

impl Choice {
    /// A choice named `name` with no icon.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            icon: None,
            name: name.into(),
        }
    }

    /// Sets the desktop icon displayed beside this choice.
    pub fn icon(mut self, icon: meridian_desktop::Icon) -> Self {
        self.icon = Some(icon);
        self
    }
}

/// A combo row as [`combo_row`] is, from [`search_combo_row`], each choice
/// with an icon, and a field over the menu's list that keeps only those
/// named with its search in it. With one choice or none, it shows that one
/// and opens nothing.
#[must_use]
pub struct SearchComboRow<M> {
    line: View<M>,
    title: String,
    subtitle: String,
    shown: String,
    shown_icon: Option<View<M>>,
    has_shown: bool,
    value_width: Option<f32>,
    pub(super) menu: Option<View<M>>,
    closed: Option<M>,
    error: Option<String>,
}

/// A row titled `title` showing which of `choices` is `chosen`, telling
/// `picked` with the one pressed in its menu, and `searched` with what is
/// typed in its field, which shows `search`.
#[track_caller]
pub fn search_combo_row<M: 'static>(
    title: impl Into<String>,
    choices: &[Choice],
    chosen: Option<usize>,
    search: &str,
    searched: impl Fn(String) -> M + 'static,
    picked: impl Fn(usize) -> M,
) -> SearchComboRow<M> {
    let several = choices.len() > 1;
    let shown = chosen.and_then(|at| choices.get(at));
    let shown_icon = shown
        .and_then(|choice| choice.icon.as_ref())
        .map(|icon| desktop_icon(icon, CHOICE_ICON));
    let menu = several.then(|| search_combo_menu(choices, chosen, search, searched, picked));
    SearchComboRow {
        line: if several {
            opening_line()
        } else {
            crate::overlay(Vec::<View<M>>::new()).into()
        },
        title: title.into(),
        subtitle: String::new(),
        shown: shown.map(|shown| shown.name.clone()).unwrap_or_default(),
        shown_icon,
        has_shown: shown.is_some(),
        value_width: None,
        menu,
        closed: None,
        error: None,
    }
}

fn search_combo_menu<M: 'static>(
    choices: &[Choice],
    chosen: Option<usize>,
    search: &str,
    searched: impl Fn(String) -> M + 'static,
    picked: impl Fn(usize) -> M,
) -> View<M> {
    let wanted = search.trim().to_lowercase();
    let mut first_match = None;
    let items: Vec<View<M>> = choices
        .iter()
        .enumerate()
        .filter_map(|(at, choice)| {
            if !wanted.is_empty() && !choice.name.to_lowercase().contains(&wanted) {
                return None;
            }
            first_match.get_or_insert(at);
            let mut parts: Vec<View<M>> = choice
                .icon
                .iter()
                .map(|icon| desktop_icon(icon, CHOICE_ICON))
                .collect();
            parts.push(
                label(choice.name.clone())
                    .ellipsize()
                    .align(Align::Start, Align::Center)
                    .expand_width()
                    .into(),
            );
            parts.push(
                icon("object-select-symbolic", 16.0)
                    .opacity(if Some(at) == chosen { 1.0 } else { 0.0 })
                    .into(),
            );
            Some(
                View::from(
                    crate::overlay![row(parts).spacing(8.0).margin(Insets {
                        top: 0.0,
                        right: MENU_ROW_SIDES,
                        bottom: 0.0,
                        left: MENU_ROW_SIDES,
                    })]
                    .min_size(0.0, crate::menu::item_height()),
                )
                .styled(crate::menu::item_corners)
                .hover_background(paint::ROW_HOVER)
                .pressed_background(paint::LIST_ROW_PRESSED)
                .color_transition(Spring::QUICK)
                .on_press(picked(at))
                .accessible_name(choice.name.clone())
                .role(Role::MenuItemRadio)
                .toggled(Some(at) == chosen)
                .key(("choice", at)),
            )
        })
        .collect();
    let list = scroll(
        Axis::Down,
        column(items).arrow_navigation().role(Role::Menu),
    )
    .max_content_size(SEARCHED_LIST);
    let mut filter = search_entry(search, "", searched)
        .on_glass()
        .autofocus()
        .key("search");
    if let Some(at) = first_match {
        filter = filter.on_submit(picked(at));
    }
    let menu = crate::column![filter, list.key("list")]
        .spacing(MENU_PADDING)
        .margin(Insets::all(MENU_PADDING));
    View::from(
        crate::overlay![menu]
            .min_size(SEARCHED_MENU_WIDTH, 0.0)
            .clip(),
    )
    .styled(|look, style| {
        crate::view::widget::material::app_part(look, style, Tier::Menu, style.floating);
        crate::menu::card_corners(look, style);
    })
}

impl<M> SearchComboRow<M> {
    /// Its subtitle, under its title; none while empty.
    pub fn subtitle(mut self, subtitle: impl Into<String>) -> Self {
        self.subtitle = subtitle.into();
        self
    }

    /// Tells `opened` as its menu opens.
    pub fn on_open(mut self, opened: M) -> Self {
        if self.menu.is_some() {
            self.line.handlers_mut().press = Some(opened);
        }
        self
    }

    /// Tells `closed` as its menu closes, whatever closed it.
    pub fn on_close(mut self, closed: M) -> Self {
        self.closed = Some(closed);
        self
    }

    /// Shows an inline validation error under the choice while `message` is
    /// non-empty.
    pub fn error(mut self, message: impl Into<String>) -> Self {
        let message = message.into();
        self.error = (!message.is_empty()).then_some(message);
        self
    }

    /// Aligns the chosen icon and label inside a left-aligned column of
    /// `width` logical pixels before the trailing chevron slot, shrinking
    /// when the row has less room.
    pub fn value_width(mut self, width: f32) -> Self {
        self.value_width = (width.is_finite() && width > 0.0).then_some(width);
        self
    }
}

fn build_search_value<M: 'static>(
    shown_icon: Option<View<M>>,
    shown_name: Option<&str>,
    chevron: View<M>,
    value_width: Option<f32>,
) -> View<M> {
    let mut parts: Vec<View<M>> = Vec::with_capacity(3);
    if let Some(icon) = shown_icon {
        parts.push(icon.align(Align::Center, Align::Center));
    }
    if let Some(name) = shown_name {
        let name = label(name).ellipsize().align(Align::Start, Align::Center);
        parts.push(if value_width.is_some() {
            name.expand_width().into()
        } else {
            name.into()
        });
    }
    let chevron = chevron.align(Align::Center, Align::Center);
    if let Some(column_width) = value_width {
        let choice: View<M> = row(parts)
            .spacing(VALUE_SPACING)
            .align(Align::Fill, Align::Center)
            .expand_width()
            .into();
        let total_width = column_width + VALUE_SPACING + CHEVRON_SIZE;
        return crate::row![choice, chevron]
            .spacing(VALUE_SPACING)
            .align(Align::Fill, Align::Center)
            .expand_width()
            .max_width(total_width)
            .into();
    }
    parts.push(chevron);
    row(parts)
        .spacing(VALUE_SPACING)
        .align(Align::End, Align::Center)
        .into()
}

impl<M: 'static> From<SearchComboRow<M>> for View<M> {
    fn from(search_combo_row: SearchComboRow<M>) -> Self {
        let SearchComboRow {
            mut line,
            title,
            subtitle,
            shown,
            shown_icon,
            has_shown,
            value_width,
            menu,
            closed,
            error,
        } = search_combo_row;
        let several = menu.is_some();
        let chevron: View<M> = match menu {
            Some(menu) => View::from(icon("pan-down-symbolic", CHEVRON_SIZE)).owned_popover(
                Side::Bottom,
                menu,
                closed,
            ),
            // Reserve the chevron slot so single-choice rows align with multi-choice rows.
            None => crate::empty().min_size(CHEVRON_SIZE, CHEVRON_SIZE),
        };
        let value = build_search_value(
            shown_icon,
            has_shown.then_some(shown.as_str()),
            chevron,
            value_width,
        );
        let control: View<M> = match error {
            Some(message) => {
                let mut column = crate::column![value, error_label(message)]
                    .spacing(4.0)
                    .align(
                        if value_width.is_some() {
                            Align::Fill
                        } else {
                            Align::End
                        },
                        Align::Center,
                    );
                if let Some(column_width) = value_width {
                    column = column.max_width(column_width + VALUE_SPACING + CHEVRON_SIZE);
                }
                column.into()
            }
            None => value,
        };
        let access = line.handlers_mut().access.get_or_insert_with(Box::default);
        access
            .role
            .get_or_insert(if several { Role::ComboBox } else { Role::Group });
        access.name.get_or_insert(title.clone());
        access.description.get_or_insert(subtitle.clone());
        access.shows.get_or_insert(shown);
        fill_line(line, form_line(title, subtitle, control))
    }
}

impl<M: 'static> IntoView<M> for SearchComboRow<M> {}

impl<M: 'static> Widget for SearchComboRow<M> {
    type Message = M;

    fn with_view(self, change: impl FnOnce(View<M>) -> View<M>) -> Self {
        Self {
            line: change(self.line),
            ..self
        }
    }
}
