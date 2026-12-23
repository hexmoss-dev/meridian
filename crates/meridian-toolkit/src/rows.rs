//! The rows a card list is made of: a field under its title, a switch,
//! a choice among a few.

use crate::i18n::tr;
use std::rc::Rc;

use meridian_canvas::Point;
use meridian_motion::Spring;
use meridian_style::{DIM, Scheme, Tier};
use meridian_text::Font;

use crate::paint;

use crate::{
    IntoView, Widget, WidgetAccess, WidgetInput, WidgetLayout, WidgetLook, WidgetMotion,
    access::Role,
    controls::{LIST_RADIUS, switch},
    entry::WIDTH as FIELD_WIDTH,
    haptics::Haptic,
    view::{
        Align, Axis, BoxShadow, Insets, Kind, Length, Paint, Side, View, column, desktop_icon,
        empty, entry, form_row, icon, label, row, scroll,
    },
};

pub(crate) fn row_ends() -> f32 {
    crate::density::density_metrics().row_ends
}

/// How tall a row is at least, and how far what is in it is from the row's
/// top and bottom, and from its sides.
#[cfg(all(feature = "testing", feature = "own-drawing"))]
pub(crate) const ROW: f32 = meridian_style::Density::Default.metrics().row_height;
pub(crate) const ROW_SIDES: f32 = 14.0;
pub(crate) const ROW_SPACING: f32 = 12.0;
const INLINE_INSET: f32 = 3.0;
const INLINE_SPACING: f32 = 2.0;
const ENTRY_ROW_SPACING: f32 = 6.0;
/// A toggle group: how wide and tall a toggle is at least, how round the
/// group, and how far its toggles are inside it.
#[cfg(any(test, all(feature = "testing", feature = "own-drawing")))]
pub(crate) const TOGGLE: f32 = 34.0;
#[cfg(all(feature = "testing", feature = "own-drawing"))]
pub(crate) const TOGGLE_RADIUS: f32 = crate::button::REGULAR_RADIUS;
pub(crate) const TOGGLE_PADDING: f32 = 3.0;
/// Either side of what a toggle shows: a 16 px icon fills the least
/// width, and text gets as much room.
pub(crate) const TOGGLE_SIDES: f32 = 9.0;
pub(crate) const MENU_WIDTH: f32 = 120.0;
pub(crate) const SEARCHED_MENU_WIDTH: f32 = 280.0;
pub(crate) const MENU_PADDING: f32 = crate::menu::PADDING;
pub(crate) const MENU_ROW_SIDES: f32 = crate::menu::ITEM_SIDES;

pub(crate) fn fill_line<M>(mut line: View<M>, content: View<M>) -> View<M> {
    let ends = row_ends();
    line.kind = Kind::Overlay(vec![
        content
            .min_size(0.0, row_height() - 2.0 * ends)
            .margin(Insets {
                top: ends,
                right: ROW_SIDES,
                bottom: ends,
                left: ROW_SIDES,
            }),
    ]);
    if !line.handlers.pressable() {
        return line;
    }
    line.hover_background(paint::LIST_ROW_HOVER)
        .pressed_background(paint::LIST_ROW_PRESSED)
        .color_transition(Spring::QUICK)
}

/// Minimum height of a list, settings, or action row at the active density tier.
#[must_use]
pub fn row_height() -> f32 {
    crate::density::density_metrics().row_height
}

/// A row of a list, from [`list_row`]: its title, a subtitle under it, and
/// views before and after them. Told what to tell as it is pressed, the
/// whole row is a button; else it holds what is pressed in it under its
/// title.
#[must_use]
pub struct ListRow<M> {
    line: View<M>,
    title: String,
    subtitle: String,
    prefixes: Vec<View<M>>,
    suffixes: Vec<View<M>>,
    in_form: bool,
    ellipsize: bool,
}

/// A row titled `title`. Its title and subtitle are what they say, never
/// markup.
#[track_caller]
pub fn list_row<M>(title: impl Into<String>) -> ListRow<M> {
    ListRow {
        line: crate::overlay(Vec::<View<M>>::new()).into(),
        title: title.into(),
        subtitle: String::new(),
        prefixes: Vec::new(),
        suffixes: Vec::new(),
        in_form: false,
        ellipsize: false,
    }
}

impl<M> ListRow<M> {
    /// Its subtitle, under its title; none while empty.
    pub fn subtitle(mut self, subtitle: impl Into<String>) -> Self {
        self.subtitle = subtitle.into();
        self
    }

    /// A view before its title, after the ones given before.
    pub fn prefix(mut self, prefix: impl IntoView<M>) -> Self {
        self.prefixes.push(prefix.into());
        self
    }

    /// Views before its title, after the ones given before.
    pub fn prefixes(mut self, prefixes: impl IntoIterator<Item = impl IntoView<M>>) -> Self {
        self.prefixes.extend(prefixes.into_iter().map(Into::into));
        self
    }

    /// A view after its title, after the ones given before.
    pub fn suffix(mut self, suffix: impl IntoView<M>) -> Self {
        self.suffixes.push(suffix.into());
        self
    }

    /// Views after its title, after the ones given before.
    pub fn suffixes(mut self, suffixes: impl IntoIterator<Item = impl IntoView<M>>) -> Self {
        self.suffixes.extend(suffixes.into_iter().map(Into::into));
        self
    }

    /// Laid out as a setting in a form, its one view after its title the
    /// row's control: at the row's end, as wide as every slider and field
    /// when it stretches as they do. A row with views before its title, or
    /// more than one after it, stays a row of a list.
    pub fn in_form(mut self) -> Self {
        self.in_form = true;
        self
    }

    /// Cuts title and subtitle short with an ellipsis on one line instead of
    /// wrapping across lines.
    pub fn ellipsize(mut self) -> Self {
        self.ellipsize = true;
        self
    }
}

impl<M> From<ListRow<M>> for View<M> {
    fn from(list_row: ListRow<M>) -> Self {
        let ListRow {
            mut line,
            title,
            subtitle,
            prefixes,
            mut suffixes,
            in_form,
            ellipsize,
        } = list_row;
        // A row pressed is a button; one that is not holds what is pressed
        // in it under its title. What the row was told of itself stands.
        let handlers = line.handlers_mut();
        let pressed = handlers.pressable();
        let access = handlers.access.get_or_insert_with(Box::default);
        if access.role.is_none() && !pressed {
            access.role = Some(Role::Group);
        }
        access.name.get_or_insert(title.clone());
        access.description.get_or_insert(subtitle.clone());
        if in_form && prefixes.is_empty() && suffixes.len() == 1 {
            let control = suffixes.remove(0).align(Align::Fill, Align::Center);
            return fill_line(line, form_line(title, subtitle, control));
        }
        let mut parts: Vec<View<M>> = prefixes
            .into_iter()
            .map(|prefix| prefix.align(Align::Center, Align::Center))
            .collect();
        parts.push(if ellipsize {
            ellipsized_titles(title, subtitle)
        } else {
            titles(title, subtitle)
        });
        // One that expands, as a slider does, fills the room it is given.
        parts.extend(
            suffixes
                .into_iter()
                .map(|suffix| suffix.align(Align::Fill, Align::Center)),
        );
        fill_line(line, row(parts).spacing(ROW_SPACING).into())
    }
}

impl<M> IntoView<M> for ListRow<M> {}

impl<M> Widget for ListRow<M> {
    type Message = M;

    fn with_view(self, change: impl FnOnce(View<M>) -> View<M>) -> Self {
        Self {
            line: change(self.line),
            ..self
        }
    }
}

#[track_caller]
fn titles<M>(title: String, subtitle: String) -> View<M> {
    // Broken only between words, the title takes the room of its longest
    // word before what follows it does.
    let mut titles = vec![label(title).wrap_words().align(Align::Start, Align::Center)];
    if !subtitle.is_empty() {
        titles.push(
            label(subtitle)
                .font(Font::SMALL)
                .wrap()
                .color(Paint::Foreground(DIM))
                .align(Align::Start, Align::Center),
        );
    }
    column(titles)
        .align(Align::Fill, Align::Center)
        .expand_width()
        .key("titles")
        .into()
}

#[track_caller]
fn ellipsized_titles<M>(title: String, subtitle: String) -> View<M> {
    let mut titles = vec![label(title).ellipsize().align(Align::Start, Align::Center)];
    if !subtitle.is_empty() {
        titles.push(
            label(subtitle)
                .font(Font::SMALL)
                .ellipsize()
                .color(Paint::Foreground(DIM))
                .align(Align::Start, Align::Center),
        );
    }
    column(titles)
        .align(Align::Fill, Align::Center)
        .expand_width()
        .key("titles")
        .into()
}

pub(crate) fn form_line<M>(title: String, subtitle: String, control: impl IntoView<M>) -> View<M> {
    // Broken only between words, the title takes the room of its longest
    // word before the control does.
    let title = label(title).wrap_words().align(Align::Start, Align::Center);
    let subtitle = (!subtitle.is_empty()).then(|| {
        label(subtitle)
            .font(Font::SMALL)
            .wrap()
            .color(Paint::Foreground(DIM))
            .align(Align::Start, Align::Start)
            .into()
    });
    form_row(title, control, subtitle)
}

/// A box for what goes after an entry row's field, `content` in its
/// middle.
#[track_caller]
pub fn suffix<M>(content: impl IntoView<M>) -> View<M> {
    let metrics = crate::density::density_metrics();
    let content = content.into();
    crate::overlay![content.align(Align::Center, Align::Center)]
        .min_size(metrics.small_button, metrics.small_button)
        .radius(metrics.small_button_radius)
        .align(Align::Center, Align::Center)
        .into()
}

pub(crate) fn error_label<M>(message: String) -> View<M> {
    label(message)
        .font(Font::SMALL)
        .color(paint::ERROR_TEXT)
        .wrap()
        .align(Align::Start, Align::Center)
        .margin(Insets {
            left: SPIN_BUTTON_TEXT,
            ..Insets::default()
        })
        .clip()
        .animate(Spring::QUICK)
        .collapse_transition()
        .key("error")
        .into()
}

/// A row with a field, from [`entry_row`]: its title, optional subtitle, the
/// field beside it as a pill, inline action icons inside the pill's right end,
/// optional external row-level suffixes, and optional validation error text.
#[must_use]
pub struct EntryRow<M> {
    line: View<M>,
    title: String,
    subtitle: String,
    field: View<M>,
    suffixes: Vec<View<M>>,
    row_suffixes: Vec<View<M>>,
    error: Option<String>,
}

/// A row titled `title` with `field` beside the title.
#[track_caller]
pub fn entry_row<M>(title: impl Into<String>, field: impl IntoView<M>) -> EntryRow<M> {
    EntryRow {
        line: crate::overlay(Vec::<View<M>>::new()).into(),
        title: title.into(),
        subtitle: String::new(),
        field: field.into(),
        suffixes: Vec::new(),
        row_suffixes: Vec::new(),
        error: None,
    }
}

impl<M> EntryRow<M> {
    /// Its subtitle, under its title; none while empty.
    pub fn subtitle(mut self, subtitle: impl Into<String>) -> Self {
        self.subtitle = subtitle.into();
        self
    }

    /// An inline action icon inside the right end of the entry pill.
    pub fn suffix(mut self, suffix: impl IntoView<M>) -> Self {
        self.suffixes.push(suffix.into());
        self
    }

    /// Inline action icons inside the right end of the entry pill.
    pub fn suffixes(mut self, suffixes: impl IntoIterator<Item = impl IntoView<M>>) -> Self {
        self.suffixes.extend(suffixes.into_iter().map(Into::into));
        self
    }

    /// A row-level control placed outside the right edge of the entry pill
    /// (for example a row delete button).
    pub fn row_suffix(mut self, suffix: impl IntoView<M>) -> Self {
        self.row_suffixes.push(suffix.into());
        self
    }

    /// Row-level controls placed outside the right edge of the entry pill.
    pub fn row_suffixes(mut self, suffixes: impl IntoIterator<Item = impl IntoView<M>>) -> Self {
        self.row_suffixes
            .extend(suffixes.into_iter().map(Into::into));
        self
    }

    /// Shows an inline validation error under the field and rims the pill in
    /// the error color while `message` is non-empty.
    pub fn error(mut self, message: impl Into<String>) -> Self {
        let message = message.into();
        self.error = (!message.is_empty()).then_some(message);
        self
    }
}

/// Compacts icon-sized controls to fit concentrically inside the entry pill
/// without distorting text buttons.
fn compact_inline<M>(mut view: View<M>) -> View<M> {
    let metrics = crate::density::density_metrics();
    let [w, h] = view.layout.least;
    if (metrics.small_button..=metrics.large_button).contains(&w)
        && (metrics.small_button..=metrics.large_button).contains(&h)
        && (w - h).abs() <= 4.0
    {
        view.layout.least = [metrics.small_button, metrics.small_button];
        if let Some(look) = view.look.get_mut() {
            look.radii = look.radii.map(|r| r.min(metrics.small_button_radius));
        }
    }
    view.align(Align::Center, Align::Center)
}

impl<M> From<EntryRow<M>> for View<M> {
    fn from(row: EntryRow<M>) -> Self {
        let EntryRow {
            line,
            title,
            subtitle,
            mut field,
            suffixes,
            row_suffixes,
            error,
        } = row;
        let has_inline = !suffixes.is_empty() || !matches!(field.kind, Kind::Entry(_));
        if !name_entry(&mut field, title.clone()) {
            field = field.accessible_name(title.clone());
        }
        if field.key.is_none() {
            field = field.key("entry");
        }
        let inline = suffixes.into_iter().map(compact_inline);
        let inner: View<M> = crate::row![
            field.align(Align::Fill, Align::Center).expand_width(),
            ..inline,
        ]
        .spacing(INLINE_SPACING)
        .align(Align::Fill, Align::Center)
        .expand_width()
        .into();
        let metrics = crate::density::density_metrics();
        let mut pill = crate::overlay![
            inner
                .align(Align::Fill, Align::Center)
                .margin(Insets {
                    left: SPIN_BUTTON_TEXT,
                    right: if has_inline {
                        INLINE_INSET
                    } else {
                        SPIN_BUTTON_TEXT
                    },
                    ..Insets::default()
                })
                .key("field")
        ]
        .min_size(0.0, metrics.regular_button)
        .radius(metrics.regular_button_radius)
        .clip()
        .background(Paint::Foreground(0.1))
        .color_transition(Spring::QUICK)
        .focus_within()
        .expand_width();
        if error.is_some() {
            pill = pill.border(1.0, paint::ERROR);
        }
        let field_row: View<M> = crate::row![pill.key("pill"), ..row_suffixes]
            .spacing(ENTRY_ROW_SPACING)
            .align(Align::Fill, Align::Center)
            .expand_width()
            .key("field-row")
            .into();
        let error_view = error.map(error_label);
        let control: View<M> = crate::column![field_row, ..error_view]
            .spacing(4.0)
            .align(Align::Fill, Align::Center)
            .expand_width()
            .into();
        fill_line(line, form_line(title, subtitle, control))
    }
}

impl<M> IntoView<M> for EntryRow<M> {}

fn name_entry<M>(view: &mut View<M>, name: String) -> bool {
    if matches!(view.kind, Kind::Entry(_)) {
        view.handlers.access_mut().name.get_or_insert(name);
        return true;
    }
    match &mut view.kind {
        Kind::Boxed(boxed) => boxed
            .children
            .iter_mut()
            .any(|child| name_entry(child, name.clone())),
        Kind::Overlay(children) => children
            .iter_mut()
            .any(|child| name_entry(child, name.clone())),
        _ => false,
    }
}

impl<M> Widget for EntryRow<M> {
    type Message = M;

    fn with_view(self, change: impl FnOnce(View<M>) -> View<M>) -> Self {
        Self {
            line: change(self.line),
            ..self
        }
    }
}

/// A row with a switch, from [`switch_row`]: its title, a subtitle under
/// it, and the switch at its end, which a press anywhere on the row flips.
#[must_use]
pub struct SwitchRow<M> {
    line: View<M>,
    title: String,
    subtitle: String,
    on: bool,
}

/// A row titled `title` with a switch, `on` or off, that tells `flipped`
/// as the row is pressed.
#[track_caller]
pub fn switch_row<M>(title: impl Into<String>, on: bool, flipped: M) -> SwitchRow<M> {
    SwitchRow {
        line: crate::overlay(Vec::<View<M>>::new())
            .on_press(flipped)
            .haptic(Haptic::Control)
            .into(),
        title: title.into(),
        subtitle: String::new(),
        on,
    }
}

impl<M> SwitchRow<M> {
    /// Its subtitle, under its title; none while empty.
    pub fn subtitle(mut self, subtitle: impl Into<String>) -> Self {
        self.subtitle = subtitle.into();
        self
    }
}

impl<M> From<SwitchRow<M>> for View<M> {
    fn from(switch_row: SwitchRow<M>) -> Self {
        let SwitchRow {
            mut line,
            title,
            subtitle,
            on,
        } = switch_row;
        let access = line.handlers_mut().access.get_or_insert_with(Box::default);
        access.name.get_or_insert(title.clone());
        access.description.get_or_insert(subtitle.clone());
        fill_line(line, form_line(title, subtitle, switch(on)))
    }
}

impl<M> IntoView<M> for SwitchRow<M> {}

impl<M> Widget for SwitchRow<M> {
    type Message = M;

    fn with_view(self, change: impl FnOnce(View<M>) -> View<M>) -> Self {
        Self {
            line: change(self.line),
            ..self
        }
    }
}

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
fn choice_menu<M: 'static>(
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

const UNSET_RADIUS: f32 = -1.0;

fn control_pill_unset<M>(mut view: View<M>) -> View<M> {
    view.look_mut().radii = [UNSET_RADIUS; 4];
    view
}

fn size_control_pill<M>(mut view: View<M>, small: bool, on_toolbar: bool) -> View<M> {
    let metrics = crate::density::density_metrics();
    let height = if small {
        metrics.small_button
    } else {
        metrics.regular_button
    };
    view.layout.least[1] = view.layout.least[1].max(height);
    if view.look.radii.iter().any(|&r| r >= 0.0) {
        return view;
    }
    view.look_mut().radii = [0.0; 4];
    if on_toolbar {
        let mut themed = crate::empty::<M>().radius_within(
            crate::navigation::capsule_radius(),
            crate::navigation::CAPSULE_ROOM,
        );
        if let Some(styling) = themed.styling.pop() {
            view.styling.insert(0, styling);
        }
        view
    } else {
        let radius = if small {
            metrics.small_button_radius
        } else {
            metrics.regular_button_radius
        };
        view.radius(radius)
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
            icon("pan-down-symbolic", 16.0).align(Align::Center, Align::Center),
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

/// How tall the list of a combo row with a search is at most.
pub(crate) const SEARCHED_LIST: f32 = 300.0;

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

pub(crate) const CHOICE_ICON: f32 = 24.0;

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
    value: Vec<View<M>>,
    menu: Option<View<M>>,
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
    let mut value: Vec<View<M>> = Vec::new();
    if let Some(shown) = shown {
        value.extend(
            shown
                .icon
                .as_ref()
                .map(|icon| desktop_icon(icon, CHOICE_ICON)),
        );
        value.push(label(shown.name.clone()).ellipsize().into());
    }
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
        value,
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
}

impl<M: 'static> From<SearchComboRow<M>> for View<M> {
    fn from(search_combo_row: SearchComboRow<M>) -> Self {
        let SearchComboRow {
            mut line,
            title,
            subtitle,
            shown,
            mut value,
            menu,
            closed,
            error,
        } = search_combo_row;
        let several = menu.is_some();
        if let Some(menu) = menu {
            value.push(View::from(icon("pan-down-symbolic", 16.0)).owned_popover(
                Side::Bottom,
                menu,
                closed,
            ));
        }
        let value: View<M> = row(value
            .into_iter()
            .map(|part| part.align(Align::Center, Align::Center)))
        .spacing(8.0)
        .align(Align::End, Align::Center)
        .into();
        let control: View<M> = match error {
            Some(message) => crate::column![value, error_label(message)]
                .spacing(4.0)
                .align(Align::End, Align::Center)
                .into(),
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

pub(crate) const SPIN_FIELD: f32 = 48.0;
#[cfg(any(test, all(feature = "testing", feature = "own-drawing")))]
pub(crate) const SPIN_BUTTON: f32 = crate::button::SMALL;
pub(crate) const SPIN_SPACING: f32 = 8.0;
const NESTED_INDENT: f32 = 24.0;

/// The steps a spin row's value is kept within and moved by; past one
/// end, a value that wraps comes round to the other.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Steps {
    pub lower: f64,
    pub upper: f64,
    pub step: f64,
    pub wraps: bool,
}

impl Steps {
    /// Creates a non-wrapping numeric range from `lower` to `upper` advancing by `step`.
    #[must_use]
    pub const fn new(lower: f64, upper: f64, step: f64) -> Self {
        Self {
            lower,
            upper,
            step,
            wraps: false,
        }
    }

    /// Wraps values stepping past `upper` back to `lower` and vice versa.
    #[must_use]
    pub const fn wrapping(self) -> Self {
        Self {
            wraps: true,
            ..self
        }
    }

    fn within(self, value: f64) -> f64 {
        let lower = if self.lower.is_nan() { 0.0 } else { self.lower };
        let upper = if self.upper.is_nan() {
            lower
        } else {
            self.upper
        };
        let (lower, upper) = if lower <= upper {
            (lower, upper)
        } else {
            (upper, lower)
        };
        if value.is_nan() {
            return lower;
        }
        if self.wraps && value > upper {
            lower
        } else if self.wraps && value < lower {
            upper
        } else {
            value.clamp(lower, upper)
        }
    }

    fn can_lower(self, value: f64) -> bool {
        self.wraps || value > self.lower
    }

    fn can_raise(self, value: f64) -> bool {
        self.wraps || value < self.upper
    }
}

/// A row with a number, from [`spin_row`]: its title, a subtitle under
/// it, the number in a field, then a button down and a button up a step.
/// What is typed stays in the field until Enter is pressed or the field is
/// left, when it is read within its steps.
#[must_use]
pub struct SpinRow<M> {
    line: View<M>,
    title: String,
    subtitle: String,
    number: Number<M>,
    error: Option<String>,
}

struct Number<M> {
    text: String,
    value: f64,
    steps: Steps,
    set: Rc<dyn Fn(f64) -> M>,
}

impl<M: 'static> Number<M> {
    fn new(value: f64, steps: Steps, set: impl Fn(f64) -> M + 'static) -> Self {
        let text = if value.fract() == 0.0 {
            format!("{value:.0}")
        } else {
            value.to_string()
        };
        Self {
            text,
            value,
            steps,
            set: Rc::new(set),
        }
    }

    fn field(&self, field: crate::widgets::Entry<M>) -> View<M> {
        let (value, steps, set) = (self.value, self.steps, Rc::clone(&self.set));
        View::from(field.numeric()).on_read(move |typed| {
            let parsed = typed.trim().parse::<f64>().ok().filter(|n| n.is_finite())?;
            let typed = steps.within(parsed);
            #[expect(
                clippy::float_cmp,
                reason = "the number shown, read back unchanged, is the same number"
            )]
            let changed = typed != value;
            changed.then(|| set(typed))
        })
    }

    fn step(&self, name: &str, by: f64) -> View<M> {
        let can = if by < 0.0 {
            self.steps.can_lower(self.value)
        } else {
            self.steps.can_raise(self.value)
        };
        let (value, steps, set) = (self.value, self.steps, Rc::clone(&self.set));
        let mut button: View<M> = View::from(
            crate::overlay![icon(name, 16.0).align(Align::Center, Align::Center)]
                .accessible_name(step_name(name))
                .on_press(set(steps.within(value + by * steps.step)))
                .enabled(can)
                .key(name.to_owned()),
        )
        .on_read(move |typed| {
            let base = typed
                .trim()
                .parse::<f64>()
                .ok()
                .filter(|n| n.is_finite())
                .map_or(value, |parsed| steps.within(parsed));
            Some(set(steps.within(base + by * steps.step)))
        });
        button.handlers_mut().keeps_popover = true;
        button
    }
}

/// A row titled `title` with `value` kept within `steps`, telling `set`
/// with each number it is set to.
#[track_caller]
pub fn spin_row<M: 'static>(
    title: impl Into<String>,
    value: f64,
    steps: Steps,
    set: impl Fn(f64) -> M + 'static,
) -> SpinRow<M> {
    SpinRow {
        line: crate::overlay(Vec::<View<M>>::new()).into(),
        title: title.into(),
        subtitle: String::new(),
        number: Number::new(value, steps, set),
        error: None,
    }
}

impl<M> SpinRow<M> {
    /// Its subtitle, under its title; none while empty.
    pub fn subtitle(mut self, subtitle: impl Into<String>) -> Self {
        self.subtitle = subtitle.into();
        self
    }

    /// Its number written as `text`, in place of in plain digits.
    pub fn shown_as(mut self, text: impl Into<String>) -> Self {
        self.number.text = text.into();
        self
    }

    /// Shows an inline validation error under the field and rims the field in
    /// the error color while `message` is non-empty.
    pub fn error(mut self, message: impl Into<String>) -> Self {
        let message = message.into();
        self.error = (!message.is_empty()).then_some(message);
        self
    }
}

impl<M: 'static> From<SpinRow<M>> for View<M> {
    fn from(spin_row: SpinRow<M>) -> Self {
        let SpinRow {
            mut line,
            title,
            subtitle,
            number,
            error,
        } = spin_row;
        let access = line.handlers_mut().access.get_or_insert_with(Box::default);
        access.role.get_or_insert(Role::Group);
        access.name.get_or_insert(title.clone());
        access.description.get_or_insert(subtitle.clone());
        let metrics = crate::density::density_metrics();
        let button_size = metrics.small_button;
        let button_radius = metrics.small_button_radius;
        let mut field = crate::overlay![
            number
                .field(
                    entry(&number.text)
                        .accessible_name(title.clone())
                        .accessible_description(subtitle.clone())
                        .centered()
                        .max_width(SPIN_FIELD),
                )
                .align(Align::Fill, Align::Center)
                .margin(Insets::x(8.0))
        ]
        .min_size(SPIN_FIELD, button_size)
        .radius(button_radius)
        .clip()
        .background(Paint::Foreground(0.1))
        .focus_within()
        .align(Align::End, Align::Center)
        .key("field");
        if error.is_some() {
            field = field.border(1.0, paint::ERROR);
        }
        let step = |name: &str, by: f64| {
            number
                .step(name, by)
                .min_size(button_size, button_size)
                .radius(button_radius)
                .align(Align::Center, Align::Center)
                .background(Paint::Foreground(0.1))
                .hover_background(Paint::Foreground(0.15))
                .pressed_background(Paint::Foreground(0.3))
                .color_transition(Spring::QUICK)
                .press_scale()
        };
        let row_controls = crate::row![
            field,
            step("list-remove-symbolic", -1.0),
            step("list-add-symbolic", 1.0),
        ]
        .spacing(SPIN_SPACING);
        let control: View<M> = match error {
            Some(message) => crate::column![row_controls, error_label(message)]
                .spacing(4.0)
                .align(Align::End, Align::Center)
                .into(),
            None => row_controls.into(),
        };
        fill_line(line, form_line(title, subtitle, control)).focus_within()
    }
}

impl<M: 'static> IntoView<M> for SpinRow<M> {}

impl<M: 'static> Widget for SpinRow<M> {
    type Message = M;

    fn with_view(self, change: impl FnOnce(View<M>) -> View<M>) -> Self {
        Self {
            line: change(self.line),
            ..self
        }
    }
}

fn step_name(icon: &str) -> String {
    if icon == "list-remove-symbolic" {
        tr!("decrease")
    } else {
        tr!("increase")
    }
}

#[cfg(all(feature = "testing", feature = "own-drawing"))]
pub(crate) const SPIN_BUTTON_RADIUS: f32 = crate::button::REGULAR_RADIUS;
pub(crate) const SPIN_BUTTON_TEXT: f32 = 14.0;

/// A number in a field with a button down and a button up a step after
/// it, all on one pill, from [`spin_button`]. What is typed stays in the
/// field until Enter is pressed or the field is left, when it is read
/// within its steps.
#[must_use]
pub struct SpinButton<M> {
    pill: View<M>,
    number: Number<M>,
    small: bool,
    on_toolbar: bool,
}

/// A spin button with `value` kept within `steps`, telling `set` with each
/// number it is set to.
#[track_caller]
pub fn spin_button<M: 'static>(
    value: f64,
    steps: Steps,
    set: impl Fn(f64) -> M + 'static,
) -> SpinButton<M> {
    SpinButton {
        pill: control_pill_unset(
            View::from(crate::row(Vec::<View<M>>::new()).clip())
                .styled(|_, _| {})
                .focus_within(),
        ),
        number: Number::new(value, steps, set),
        small: false,
        on_toolbar: false,
    }
}

impl<M> SpinButton<M> {
    /// Its number written as `text`, in place of in plain digits.
    pub fn shown_as(mut self, text: impl Into<String>) -> Self {
        self.number.text = text.into();
        self
    }

    /// Uses small-button height and radius for compact bars.
    pub fn small(mut self) -> Self {
        self.small = true;
        self
    }

    /// Sizes the spin button for a toolbar capsule with concentric corners.
    pub fn on_toolbar(mut self) -> Self {
        self.small = true;
        self.on_toolbar = true;
        self
    }
}

impl<M: 'static> From<SpinButton<M>> for View<M> {
    fn from(spin_button: SpinButton<M>) -> Self {
        let SpinButton {
            pill,
            number,
            small,
            on_toolbar,
        } = spin_button;
        let metrics = crate::density::density_metrics();
        let step_width = if small {
            metrics.small_button
        } else {
            metrics.regular_button
        };
        let mut pill = pill;
        pill.styling[0] = Box::new(move |_, look, style| {
            if !on_toolbar && style.app_glass() {
                crate::controls::app_glass_plate(look, style);
            } else {
                look.fill = Some(Paint::Foreground(0.1).into());
            }
        });
        let mut pill = size_control_pill(pill, small, on_toolbar);
        // Named, it holds its field and buttons as one, the field called
        // as it is.
        let mut field = entry(&number.text).max_width(FIELD_WIDTH.0);
        if let Some(access) = pill.handlers.get_mut().and_then(|h| h.access.as_mut())
            && let Some(name) = access.name.clone()
        {
            access.role.get_or_insert(Role::Group);
            field = field.accessible_name(name);
        }
        let field = number
            .field(field)
            .align(Align::Start, Align::Center)
            .margin(Insets {
                left: if small { 10.0 } else { SPIN_BUTTON_TEXT },
                ..Insets::default()
            })
            .key("field");
        let line = |at: &str| {
            empty()
                .min_size(1.0, 0.0)
                .background(Paint::Foreground(0.1))
                .key(("line", at.to_owned()))
        };
        let step = |name: &str, by: f64| {
            number
                .step(name, by)
                .min_size(step_width, 0.0)
                .hover_background(Paint::Foreground(0.05))
                .pressed_background(Paint::Foreground(0.15))
                .color_transition(Spring::QUICK)
        };
        if let Kind::Boxed(boxed) = &mut pill.kind {
            boxed.children = vec![
                field,
                line("down"),
                step("list-remove-symbolic", -1.0),
                line("up"),
                step("list-add-symbolic", 1.0),
            ];
        }
        pill
    }
}

impl<M: 'static> IntoView<M> for SpinButton<M> {}

impl<M: 'static> Widget for SpinButton<M> {
    type Message = M;

    fn with_view(self, change: impl FnOnce(View<M>) -> View<M>) -> Self {
        Self {
            pill: change(self.pill),
            ..self
        }
    }
}

/// A row over rows of its own, from [`expander_row`]: its title, a
/// subtitle under it and views before them, over the rows it shows while
/// expanded. It can carry a switch saying whether it may expand at all.
#[must_use]
pub struct ExpanderRow<M> {
    column: View<M>,
    title: String,
    subtitle: String,
    prefixes: Vec<View<M>>,
    controlled: Option<(bool, M)>,
    default_expanded: bool,
    enable: Option<(bool, M)>,
    rows: Vec<View<M>>,
}

/// A row titled `title` over `rows`; clicking its header expands or collapses
/// `rows` without component state unless [`ExpanderRow::on_expand`] is set.
#[doc(alias = "accordion")]
#[doc(alias = "collapsible")]
#[doc(alias = "disclosure")]
#[track_caller]
pub fn expander_row<M>(
    title: impl Into<String>,
    rows: impl IntoIterator<Item = impl IntoView<M>>,
) -> ExpanderRow<M> {
    ExpanderRow {
        column: column(Vec::<View<M>>::new()).into(),
        title: title.into(),
        subtitle: String::new(),
        prefixes: Vec::new(),
        controlled: None,
        default_expanded: false,
        enable: None,
        rows: rows.into_iter().map(Into::into).collect(),
    }
}

impl<M> ExpanderRow<M> {
    /// Its subtitle, under its title; none while empty.
    pub fn subtitle(mut self, subtitle: impl Into<String>) -> Self {
        self.subtitle = subtitle.into();
        self
    }

    /// A view before its title, after the ones given before.
    pub fn prefix(mut self, prefix: impl IntoView<M>) -> Self {
        self.prefixes.push(prefix.into());
        self
    }

    /// Views before its title, after the ones given before.
    pub fn prefixes(mut self, prefixes: impl IntoIterator<Item = impl IntoView<M>>) -> Self {
        self.prefixes.extend(prefixes.into_iter().map(Into::into));
        self
    }

    /// Starts an uncontrolled expander row expanded or collapsed.
    pub fn default_expanded(mut self, expanded: bool) -> Self {
        self.default_expanded = expanded;
        self
    }

    /// Controls expansion from component state, telling `toggled` when the
    /// header is pressed.
    pub fn on_expand(mut self, expanded: bool, toggled: M) -> Self {
        self.controlled = Some((expanded, toggled));
        self
    }

    /// A switch on it, `on` or off, showing whether it may expand at all
    /// and telling `flipped` as it is pressed; it does not expand while
    /// off.
    pub fn enable_switch(mut self, on: bool, flipped: M) -> Self {
        self.enable = Some((on, flipped));
        self
    }
}

fn disclosure_chevron<M>(expanded: bool) -> View<M> {
    icon("go-next-symbolic", 16.0)
        .opacity(DIM)
        .align(Align::Center, Align::Center)
        .turn(if expanded { 90.0 } else { 0.0 })
        .animate(Spring::QUICK)
        .key("chevron")
        .into()
}

fn expander_rows_body<M>(rows: Vec<View<M>>) -> Vec<View<M>> {
    let mut body = Vec::with_capacity(rows.len() * 2);
    for (at, row) in rows.into_iter().enumerate() {
        body.push(
            empty()
                .min_size(0.0, 1.0)
                .background(paint::LIST_SEPARATOR)
                .hidden_from_access()
                .key(("sep", at)),
        );
        body.push(
            row.margin(Insets {
                left: NESTED_INDENT,
                ..Insets::default()
            })
            .key(("row", at)),
        );
    }
    body
}

fn enable_suffix<M>(title: &str, enable: Option<(bool, M)>) -> Vec<View<M>> {
    let mut suffixes = Vec::new();
    if let Some((on, flipped)) = enable {
        suffixes.push(
            switch(on)
                .on_press(flipped)
                .accessible_name(title.to_owned())
                .key("enable"),
        );
    }
    suffixes
}

impl<M> From<ExpanderRow<M>> for View<M> {
    fn from(expander_row: ExpanderRow<M>) -> Self {
        let ExpanderRow {
            mut column,
            title,
            subtitle,
            prefixes,
            controlled,
            default_expanded,
            enable,
            rows,
        } = expander_row;
        let enabled = enable.as_ref().is_none_or(|(on, _)| *on);
        let mut suffixes = enable_suffix(&title, enable);
        if let Some((expanded, toggled)) = controlled {
            let expanded = expanded && enabled;
            if enabled {
                suffixes.push(disclosure_chevron(expanded));
            }
            let mut header = list_row(title)
                .subtitle(subtitle)
                .prefixes(prefixes)
                .suffixes(suffixes)
                .in_form()
                .on_press_maybe(enabled.then_some(toggled))
                .key("header");
            if enabled {
                header = header.expanded(expanded);
            }
            let mut parts: Vec<View<M>> = vec![header.into()];
            if expanded {
                parts.push(
                    crate::column(expander_rows_body(rows))
                        .clip()
                        .animate(Spring::SWIFT)
                        .collapse_transition()
                        .key("rows")
                        .into(),
                );
            }
            column.kind = View::from(crate::column(parts)).kind;
            return column;
        }
        let initial = default_expanded && enabled;
        if enabled {
            let mut chevron = disclosure_chevron(initial);
            chevron.look_mut().owned_turn = Some((initial, 90.0));
            suffixes.push(chevron);
        }
        let mut header: View<M> = list_row(title)
            .subtitle(subtitle)
            .prefixes(prefixes)
            .suffixes(suffixes)
            .in_form()
            .key("header")
            .into();
        if !enabled {
            column.kind = View::from(crate::column([header])).kind;
            return column;
        }
        header.handlers_mut().toggle_expand = true;
        header = header
            .hover_background(paint::LIST_ROW_HOVER)
            .pressed_background(paint::LIST_ROW_PRESSED)
            .color_transition(Spring::QUICK);
        let body_stack: View<M> = crate::view::owned_stack(
            initial,
            [
                empty().key(false),
                crate::column(expander_rows_body(rows))
                    .clip()
                    .animate(Spring::SWIFT)
                    .collapse_transition()
                    .key(true)
                    .into(),
            ],
        )
        .key("rows")
        .into();
        column.kind = View::from(crate::column([header, body_stack])).kind;
        column
    }
}

impl<M> IntoView<M> for ExpanderRow<M> {}

impl<M> Widget for ExpanderRow<M> {
    type Message = M;

    fn with_view(self, change: impl FnOnce(View<M>) -> View<M>) -> Self {
        Self {
            column: change(self.column),
            ..self
        }
    }
}

/// A styled multiline text area, from [`text_area`]: wraps an editable or
/// read-only multiline [`crate::Entry`] inside a rounded field container with
/// consistent padding, surface fill, and focus ring.
#[must_use]
pub struct TextArea<M> {
    box_view: View<M>,
    field: crate::widgets::Entry<M>,
    min_height: f32,
    max_height: Option<f32>,
    error: Option<String>,
}

const TEXT_AREA_MIN_HEIGHT: f32 = 88.0;
/// Inner padding around a [`TextArea`]'s text.
const TEXT_AREA_PADDING: f32 = 12.0;

/// A styled multiline text area holding `text`.
///
/// Borrows `text` as `&str` to match [`crate::entry`], since callers usually
/// pass a field from component state on every rebuild.
#[doc(alias = "multiline")]
#[doc(alias = "editor")]
#[track_caller]
pub fn text_area<M>(text: &str) -> TextArea<M> {
    TextArea {
        box_view: crate::overlay(Vec::<View<M>>::new())
            .radius(LIST_RADIUS)
            .clip()
            .background(Paint::Foreground(0.08))
            .focus_within()
            .into(),
        field: entry(text).multiline(),
        min_height: TEXT_AREA_MIN_HEIGHT,
        max_height: None,
        error: None,
    }
}

/// A read-only monospace multiline text view suited to streaming logs and
/// transcripts, backed by paragraph-incremental layout and viewport-sliced
/// rendering with full cross-line selection, find highlights, and copy.
///
/// Borrows `text` as `&str` to match [`crate::entry`], since callers usually
/// pass a buffer from component state on every rebuild.
#[doc(alias = "console")]
#[doc(alias = "transcript")]
#[track_caller]
pub fn log_view<M>(text: &str) -> TextArea<M> {
    text_area(text).font(Font::MONOSPACE).read_only()
}

impl<M> TextArea<M> {
    /// Dimmed placeholder text shown while empty.
    pub fn placeholder(mut self, text: impl Into<String>) -> Self {
        self.field = self.field.placeholder(text);
        self
    }

    /// Sets the text font (`Font::BODY` by default).
    pub fn font(mut self, font: Font) -> Self {
        self.field = self.field.font(font);
        self
    }

    /// Disallows editing while keeping text selection and copy active.
    pub fn read_only(mut self) -> Self {
        self.field = self.field.read_only();
        self
    }

    /// Shows a left gutter with logical line numbers.
    pub fn line_numbers(mut self) -> Self {
        self.field = self.field.line_numbers();
        self
    }

    /// Highlights every case-insensitive occurrence of `query`, emphasizing
    /// match `active`.
    pub fn find(mut self, query: &str, active: Option<usize>) -> Self {
        self.field = self.field.find(query, active);
        self
    }

    /// Highlights byte `ranges`, emphasizing `active`.
    pub fn highlights(
        mut self,
        ranges: impl IntoIterator<Item = std::ops::Range<usize>>,
        active: Option<usize>,
    ) -> Self {
        self.field = self.field.highlights(ranges, active);
        self
    }

    /// Styles byte ranges of the text with colors, weights, italics,
    /// monospace, or underlines.
    pub fn spans(mut self, spans: impl IntoIterator<Item = crate::view::TextSpan>) -> Self {
        self.field = self.field.spans(spans);
        self
    }

    /// Sets minimum height in logical pixels (default 88 px).
    pub fn min_height(mut self, height: impl Into<Length>) -> Self {
        self.min_height = height.into().0;
        self
    }

    /// Caps height in logical pixels; lines past this scroll inside the field.
    pub fn max_height(mut self, height: impl Into<Length>) -> Self {
        self.max_height = Some(height.into().0);
        self
    }

    /// Shows an inline validation error under the text area and rims its box
    /// in the error color while `message` is non-empty.
    pub fn error(mut self, message: impl Into<String>) -> Self {
        let message = message.into();
        self.error = (!message.is_empty()).then_some(message);
        self
    }

    /// Tells what `edited` makes of the text after each edit.
    pub fn on_input(mut self, edited: impl Fn(String) -> M + 'static) -> Self {
        self.field = self.field.on_input(edited);
        self
    }

    /// Tells `message` on Ctrl+Enter (or plain Enter when [`Self::submit_on_enter`] is set).
    pub fn on_submit(mut self, message: M) -> Self {
        self.field = self.field.on_submit(message);
        self
    }

    /// Submits on plain Enter and inserts a newline on Shift+Enter.
    pub fn submit_on_enter(mut self) -> Self {
        self.field = self.field.submit_on_enter();
        self
    }
}

impl<M> From<TextArea<M>> for View<M> {
    fn from(area: TextArea<M>) -> Self {
        let TextArea {
            mut box_view,
            field,
            min_height,
            max_height,
            error,
        } = area;
        box_view.kind = Kind::Overlay(vec![
            crate::overlay![field.margin(Insets::all(TEXT_AREA_PADDING))]
                .radius(LIST_RADIUS)
                .clip()
                .into(),
        ]);
        box_view = box_view.min_size(0.0, min_height);
        if let Some(most) = max_height {
            box_view = box_view.max_height(most);
        }
        match error {
            Some(message) => {
                crate::column![box_view.border(1.0, paint::ERROR), error_label(message),]
                    .spacing(4.0)
                    .into()
            }
            None => box_view,
        }
    }
}

impl<M> IntoView<M> for TextArea<M> {}

impl<M> Widget for TextArea<M> {
    type Message = M;

    fn with_view(self, change: impl FnOnce(View<M>) -> View<M>) -> Self {
        Self {
            box_view: change(self.box_view),
            ..self
        }
    }
}

/// A search field pill, from [`search_entry`]: leading search icon, text entry,
/// optional trailing clear button while non-empty, and optional trailing controls
/// (such as match counters or next/previous/close buttons).
///
/// Autofocus is opt-in via [`Self::autofocus`] so pages and settings dialogs do
/// not steal focus on open.
#[must_use]
pub struct SearchEntry<M> {
    pill: View<M>,
    text: String,
    placeholder: String,
    edited: Rc<dyn Fn(String) -> M>,
    autofocus: bool,
    focus_on_show: bool,
    enabled: bool,
    small: bool,
    on_toolbar: bool,
    on_glass: bool,
    on_focus: Option<Rc<dyn Fn(bool) -> M>>,
    on_submit: Option<M>,
    suffixes: Vec<View<M>>,
}

/// A field `text` is searched for in, `placeholder` (or "Search" when that
/// is empty) dimmed in it while it is empty, a magnifier before it; typed in,
/// it tells `edited`. Shows a clear button at its trailing end while non-empty.
///
/// Borrows `text` as `&str` to match [`crate::entry`], since callers usually
/// pass a query string from component state on every rebuild.
#[track_caller]
pub fn search_entry<M: 'static>(
    text: &str,
    placeholder: impl Into<String>,
    edited: impl Fn(String) -> M + 'static,
) -> SearchEntry<M> {
    let placeholder = placeholder.into();
    let placeholder = if placeholder.is_empty() {
        tr!("search")
    } else {
        placeholder
    };
    SearchEntry {
        pill: control_pill_unset(
            View::from(crate::overlay(Vec::<View<M>>::new()).clip())
                .styled(|_, _| {})
                .focus_within(),
        ),
        text: text.to_owned(),
        placeholder,
        edited: Rc::new(edited),
        autofocus: false,
        focus_on_show: false,
        enabled: true,
        small: false,
        on_toolbar: false,
        on_glass: false,
        on_focus: None,
        on_submit: None,
        suffixes: Vec::new(),
    }
}

impl<M: 'static> SearchEntry<M> {
    /// Uses small-button height and radius for compact bars.
    pub fn small(mut self) -> Self {
        self.small = true;
        self
    }

    /// Sizes the search entry for a toolbar capsule with concentric corners.
    pub fn on_toolbar(mut self) -> Self {
        self.small = true;
        self.on_toolbar = true;
        self
    }

    pub(crate) fn on_glass(mut self) -> Self {
        self.on_glass = true;
        self
    }
    /// Gives the inner search field keyboard focus when it first shows.
    pub fn autofocus(mut self) -> Self {
        self.autofocus = true;
        self
    }

    /// Gives the inner search field keyboard focus when shown if nothing else
    /// took focus.
    pub fn focus_on_show(mut self) -> Self {
        self.focus_on_show = true;
        self
    }

    /// Enables or disables the search field and its trailing controls.
    pub fn enabled(mut self, on: bool) -> Self {
        self.enabled = on;
        self
    }

    /// Tells what `focused` makes of whether the inner search field has focus.
    pub fn on_focus(mut self, focused: impl Fn(bool) -> M + 'static) -> Self {
        self.on_focus = Some(Rc::new(focused));
        self
    }

    /// Tells `message` when Enter is pressed inside the search field.
    pub fn on_submit(mut self, message: M) -> Self {
        self.on_submit = Some(message);
        self
    }

    /// Appends a trailing control inside the right end of the search pill.
    pub fn suffix(mut self, view: impl IntoView<M>) -> Self {
        self.suffixes.push(view.into());
        self
    }

    /// Appends trailing controls inside the right end of the search pill.
    pub fn suffixes(mut self, views: impl IntoIterator<Item = impl IntoView<M>>) -> Self {
        self.suffixes.extend(views.into_iter().map(Into::into));
        self
    }
}

impl<M: 'static> From<SearchEntry<M>> for View<M> {
    fn from(search: SearchEntry<M>) -> Self {
        let SearchEntry {
            pill,
            text,
            placeholder,
            edited,
            autofocus,
            focus_on_show,
            enabled,
            small,
            on_toolbar,
            on_glass,
            on_focus,
            on_submit,
            suffixes,
        } = search;
        let metrics = crate::density::density_metrics();
        let mut pill = pill;
        pill.styling[0] = Box::new(move |_, look, style| {
            if !on_toolbar && !on_glass && style.app_glass() {
                crate::controls::app_glass_plate(look, style);
            } else {
                look.fill = Some(Paint::Foreground(0.1).into());
            }
        });
        let mut pill = size_control_pill(pill, small, on_toolbar);
        let inline_cap = (metrics.small_button - 4.0).max(16.0);
        let clear_size = if small {
            inline_cap
        } else {
            metrics.small_button
        };
        let side_margin = if small { 10.0 } else { SPIN_BUTTON_TEXT };
        let trailing_margin = if small { 2.0 } else { 3.0 };
        let clear = (enabled && !text.is_empty()).then(|| {
            let mut button =
                crate::widgets::inline_icon_button("edit-clear-symbolic", tr!("clear"))
                    .on_press(edited(String::new()))
                    .fade_scaled(Spring::QUICK, 0.75)
                    .align(Align::End, Align::Center)
                    .key("clear");
            if small {
                button.layout.least = [clear_size, clear_size];
            }
            button
        });
        let mut field = entry(&text)
            .placeholder(placeholder)
            .role(Role::SearchInput)
            .on_input(move |typed| edited(typed))
            .expand_width()
            .align(Align::Fill, Align::Center)
            .key("field");
        if autofocus {
            field = field.autofocus();
        }
        if focus_on_show {
            field = field.focus_on_show();
        }
        if !enabled {
            field = field.enabled(false);
            pill = pill.enabled(false);
        }
        if let Some(focused) = on_focus {
            field = field.on_focus(move |has_focus| focused(has_focus));
        }
        if let Some(submitted) = on_submit {
            field = field.on_submit(submitted);
        }
        let empty_right = if suffixes.is_empty() {
            side_margin - trailing_margin
        } else {
            0.0
        };
        let field_slot = search_field_slot(field.into(), clear, clear_size, empty_right);
        let trailing: Vec<View<M>> = suffixes
            .into_iter()
            .map(|view| compact_search_suffix(view, small, inline_cap))
            .collect();
        let inner = crate::row![
            icon("system-search-symbolic", 16.0)
                .opacity(DIM)
                .align(Align::Center, Align::Center),
            field_slot,
            ..trailing,
        ]
        .spacing(6.0)
        .margin(Insets {
            top: 0.0,
            right: trailing_margin,
            bottom: 0.0,
            left: side_margin,
        });
        pill.kind = Kind::Overlay(vec![inner.into()]);
        pill
    }
}

#[track_caller]
fn search_field_slot<M>(
    field: View<M>,
    clear: Option<View<M>>,
    clear_size: f32,
    empty_right: f32,
) -> View<M> {
    let clear_clearance = clear_size + 6.0;
    let field_right = if clear.is_some() {
        clear_clearance
    } else {
        empty_right
    };
    let field = field.margin(Insets {
        right: field_right,
        ..Insets::default()
    });
    let (field_least, field_natural) = crate::entry::WIDTH;
    // Keeps the overlay's minimum and natural width constant across empty and
    // non-empty states while letting empty placeholders span the trailing room.
    let field_sizer = crate::first_fitting([
        empty().min_size(field_natural + clear_clearance, clear_size),
        empty().min_size(field_least + clear_clearance, clear_size),
    ])
    .key("field-sizer");
    crate::overlay![field_sizer, field, ..clear]
        .expand_width()
        .align(Align::Fill, Align::Center)
        .key("clear-slot")
        .into()
}

fn compact_search_suffix<M>(view: View<M>, small: bool, inline_cap: f32) -> View<M> {
    let mut view = compact_inline(view);
    if small {
        let [w, h] = view.layout.least;
        if (w - h).abs() <= 1.0 {
            let side = w.min(h).min(inline_cap);
            view.layout.least = [side, side];
        } else {
            view.layout.least[1] = h.min(inline_cap);
        }
    }
    view.styled(|look, _| crate::controls::strip_nested_glass(look))
}

impl<M: 'static> IntoView<M> for SearchEntry<M> {}

impl<M: 'static> Widget for SearchEntry<M> {
    type Message = M;

    fn with_view(self, change: impl FnOnce(View<M>) -> View<M>) -> Self {
        Self {
            pill: change(self.pill),
            ..self
        }
    }
}

/// Reveals `content` smoothly on [`Spring::SWIFT`] while `revealed` is true
/// and collapses its height to zero when false.
#[doc(alias = "accordion")]
#[doc(alias = "collapsible")]
#[doc(alias = "disclosure")]
#[track_caller]
pub fn revealer<M>(revealed: bool, content: impl IntoView<M>) -> View<M> {
    let inner = revealed.then(|| {
        crate::overlay![content.into()]
            .clip()
            .animate(Spring::SWIFT)
            .collapse_transition()
            .key("revealer")
    });
    crate::column![..inner].into()
}

/// A collapsible bar holding `entry`, sliding and fading open on
/// [`Spring::SWIFT`] while `revealed` is true and folding shut when false.
#[track_caller]
pub fn search_bar<M>(revealed: bool, entry: impl IntoView<M>) -> View<M> {
    use crate::preferences::{NARROW_PAGE, NARROW_PAGE_SIDES, PAGE_MOST, PAGE_SIDES};
    let content_most = PAGE_MOST - 2.0 * PAGE_SIDES;
    let radius = crate::density::density_metrics().regular_button_radius;
    let glass_surface = |look: &mut crate::view::Look, style: &meridian_style::Style| {
        if crate::view::widget::material::app_glass_active(style) {
            let glass = crate::view::widget::material::surface_glass(style, Tier::Bar);
            look.glass = Some(crate::view::Glass::for_tier(style, Tier::Bar));
            look.fill = Some(glass.fill.into());
            look.foreground = Some(glass.foreground.into());
            if let Some(depth) = glass.depth {
                look.box_shadow = Some(crate::controls::cast(depth));
            }
        }
    };
    let inner = entry.into().styled(|look, style| {
        if crate::view::widget::material::app_glass_active(style) {
            crate::controls::strip_glass_surface(look);
        }
    });
    revealer(
        revealed,
        View::from(crate::overlay![inner].radius(radius))
            .styled(glass_surface)
            .focus_within()
            .input_region()
            .clamp(content_most, content_most)
            .align(Align::Fill, Align::Center)
            .margin(Insets::xy(PAGE_SIDES, 6.0))
            .below_width(
                NARROW_PAGE,
                empty()
                    .radius(radius)
                    .styled(glass_surface)
                    .focus_within()
                    .clamp(content_most, content_most)
                    .align(Align::Fill, Align::Center)
                    .margin(Insets::xy(NARROW_PAGE_SIDES, 6.0)),
            ),
    )
}

/// A list row showing a title, optional subtitle, optional trailing value text
/// or accessories, and an inline progress or threshold level bar.
#[must_use]
pub struct ProgressRow<M> {
    line: View<M>,
    title: String,
    subtitle: String,
    value_text: String,
    fraction: f32,
    warn_at: Option<f32>,
    danger_at: Option<f32>,
    prefixes: Vec<View<M>>,
    suffixes: Vec<View<M>>,
}

/// A list row displaying `title` and a progress bar at `fraction` (`0.0..=1.0`).
#[track_caller]
pub fn progress_row<M>(title: impl Into<String>, fraction: f32) -> ProgressRow<M> {
    ProgressRow {
        line: crate::overlay(Vec::<View<M>>::new()).into(),
        title: title.into(),
        subtitle: String::new(),
        value_text: String::new(),
        fraction: if fraction.is_finite() {
            fraction.clamp(0.0, 1.0)
        } else {
            0.0
        },
        warn_at: None,
        danger_at: None,
        prefixes: Vec::new(),
        suffixes: Vec::new(),
    }
}

impl<M> ProgressRow<M> {
    /// Sets secondary text shown under the title; omitted while empty.
    pub fn subtitle(mut self, subtitle: impl Into<String>) -> Self {
        self.subtitle = subtitle.into();
        self
    }

    /// Trailing tabular status label beside the title (for example `"42%"` or
    /// `"1.2 / 3.0 GB"`).
    pub fn value_text(mut self, text: impl Into<String>) -> Self {
        self.value_text = text.into();
        self
    }

    /// Switches the bar to a warning tint at or above `threshold` (`0.0..=1.0`).
    pub fn warn_at(mut self, threshold: f32) -> Self {
        self.warn_at = Some(threshold);
        self
    }

    /// Switches the bar to an error/destructive tint at or above `threshold` (`0.0..=1.0`).
    pub fn danger_at(mut self, threshold: f32) -> Self {
        self.danger_at = Some(threshold);
        self
    }

    /// Appends a leading widget before the title.
    pub fn prefix(mut self, view: impl IntoView<M>) -> Self {
        self.prefixes.push(view.into());
        self
    }

    /// Appends a trailing widget after the title and value text.
    pub fn suffix(mut self, view: impl IntoView<M>) -> Self {
        self.suffixes.push(view.into());
        self
    }
}

impl<M> From<ProgressRow<M>> for View<M> {
    fn from(row: ProgressRow<M>) -> Self {
        let ProgressRow {
            line,
            title,
            subtitle,
            value_text,
            fraction,
            warn_at,
            danger_at,
            prefixes,
            suffixes,
        } = row;
        let value = (!value_text.is_empty()).then(|| {
            label(value_text)
                .font(Font::SMALL.tabular())
                .color(Paint::Foreground(meridian_style::DIM))
                .align(Align::End, Align::Center)
        });
        let header = crate::row![
            ..prefixes
                .into_iter()
                .map(|view| view.align(Align::Start, Align::Center)),
            titles(title, subtitle).expand_width(),
            ..value,
            ..suffixes
                .into_iter()
                .map(|view| view.align(Align::End, Align::Center)),
        ]
        .spacing(ROW_SPACING);
        let bar: View<M> = if warn_at.is_some() || danger_at.is_some() {
            let clamped = if fraction.is_finite() {
                fraction.clamp(0.0, 1.0)
            } else {
                0.0
            };
            let mut bar = crate::controls::level_bar(fraction, 1.0)
                .accessible_progress(f64::from(clamped) * 100.0, (0.0, 100.0));
            if let Some(threshold) = warn_at {
                bar = bar.warn_at(threshold);
            }
            if let Some(threshold) = danger_at {
                bar = bar.danger_at(threshold);
            }
            bar.into()
        } else {
            crate::controls::progress(paint::ACCENT, fraction)
        };
        let body = crate::column![header, bar]
            .spacing(6.0)
            .align(Align::Fill, Align::Center)
            .into();
        fill_line(line, body)
    }
}

impl<M> Widget for ProgressRow<M> {
    type Message = M;

    fn with_view(mut self, change: impl FnOnce(View<M>) -> View<M>) -> Self {
        self.line = change(self.line);
        self
    }
}

impl<M> IntoView<M> for ProgressRow<M> {}

/// One item of a [`toggle_group`]: text, a symbolic icon with tooltip, or a
/// custom view, telling its message when pressed.
#[must_use]
pub struct Toggle<M> {
    content: View<M>,
    accessible_name: String,
    tooltip: String,
    pressed: M,
}

impl<M> Toggle<M> {
    /// A text option in a [`toggle_group`].
    #[track_caller]
    pub fn text(text: impl Into<String>, pressed: M) -> Self {
        let text = text.into();
        Self {
            content: label(text.clone()).ellipsize().into(),
            accessible_name: text,
            tooltip: String::new(),
            pressed,
        }
    }

    /// A symbolic icon option in a [`toggle_group`], with `tooltip` as its
    /// accessible label and hover tooltip.
    #[track_caller]
    pub fn icon(icon_name: impl Into<String>, tooltip: impl Into<String>, pressed: M) -> Self {
        let tooltip = tooltip.into();
        Self {
            content: icon(icon_name, 16.0).into(),
            accessible_name: tooltip.clone(),
            tooltip,
            pressed,
        }
    }

    /// A custom view option in a [`toggle_group`].
    pub fn custom(view: impl IntoView<M>, pressed: M) -> Self {
        Self {
            content: view.into(),
            accessible_name: String::new(),
            tooltip: String::new(),
            pressed,
        }
    }

    /// Sets a hover tooltip (and accessible label when none is set) on this option.
    pub fn tooltip(mut self, tooltip: impl Into<String>) -> Self {
        let tooltip = tooltip.into();
        if self.accessible_name.is_empty() {
            self.accessible_name.clone_from(&tooltip);
        }
        self.tooltip = tooltip;
        self
    }

    /// Sets the accessible label on this option without adding a hover tooltip.
    pub fn accessible_name(mut self, name: impl Into<String>) -> Self {
        self.accessible_name = name.into();
        self
    }
}

fn toggle_track<M>(count: usize, chosen: Option<usize>, raised: Paint, radius: f32) -> View<M> {
    let slots = (0..count).map(|slot| {
        if chosen == Some(slot) {
            let mut thumb = empty()
                .radius_within(radius, TOGGLE_PADDING)
                .background(raised)
                .animate(Spring::QUICK)
                .fade_transition(Spring::QUICK)
                .key("thumb")
                .styled(move |look, style| {
                    look.held_lens = crate::lens::HeldLens::toggle_pill(style, slot);
                    if style.shadows_enabled {
                        look.box_shadow = Some(BoxShadow {
                            offset: Point { x: 0.0, y: 1.0 },
                            blur: 3.0,
                            spread: 1.0,
                            color: [0.0, 0.0, 0.024, 0.07],
                            inset: false,
                        });
                    }
                });
            thumb.look_mut().held_instant = true;
            thumb
        } else {
            empty().key(("gap", slot))
        }
    });
    row(slots)
        .homogeneous()
        .spacing(TOGGLE_PADDING)
        .key("track")
        .into()
}

/// A toggle group: a few `toggles` side by side in a faint pill, the
/// one `chosen` raised on a card that glides between segments; each tells
/// its message as it is pressed.
#[track_caller]
pub fn toggle_group<M>(
    toggles: impl IntoIterator<Item = Toggle<M>>,
    chosen: Option<usize>,
) -> View<M> {
    let metrics = crate::density::density_metrics();
    let height = metrics.regular_button;
    let radius = metrics.regular_button_radius;
    let items: Vec<Toggle<M>> = toggles.into_iter().collect();
    let count = items.len();
    let raised = Paint::styled(|style| {
        Paint::Color(match style.scheme {
            Scheme::Light => [1.0, 1.0, 1.0, 1.0],
            Scheme::Dark => [1.0, 1.0, 1.0, 0.2],
        })
    });
    let track = toggle_track(count, chosen, raised, radius);
    let buttons = row(items.into_iter().enumerate().map(
        |(
            at,
            Toggle {
                content,
                accessible_name,
                tooltip,
                pressed,
            },
        )| {
            let content = content.margin(Insets {
                left: TOGGLE_SIDES,
                right: TOGGLE_SIDES,
                ..Insets::default()
            });
            let toggle = crate::overlay![content.align(Align::Center, Align::Center)]
                .min_size(height, height - 2.0 * TOGGLE_PADDING)
                .radius_within(radius, TOGGLE_PADDING)
                .clip()
                .color_transition(Spring::QUICK)
                .on_press(pressed)
                .role(Role::RadioButton)
                .toggled(chosen == Some(at))
                .key(("toggle", at));
            let toggle = if accessible_name.is_empty() {
                toggle
            } else {
                toggle.accessible_name(accessible_name)
            };
            let toggle = if tooltip.is_empty() {
                toggle
            } else {
                toggle.tooltip(tooltip)
            };
            if chosen == Some(at) {
                View::from(toggle)
            } else {
                View::from(
                    toggle
                        .hover_background(Paint::Foreground(0.07))
                        .pressed_background(Paint::Foreground(0.16)),
                )
            }
        },
    ))
    .homogeneous()
    .spacing(TOGGLE_PADDING)
    .key("buttons");
    View::from(
        crate::overlay![track, buttons]
            .padding(Insets::all(TOGGLE_PADDING))
            .radius(radius)
            .background(Paint::Foreground(0.1))
            .align(Align::Center, Align::Center)
            .role(Role::RadioGroup),
    )
    .segmented_scrub()
}

#[cfg(test)]
mod tests;
