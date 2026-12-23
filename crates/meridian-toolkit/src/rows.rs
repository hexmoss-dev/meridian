//! The rows a card list is made of: a field under its title, a switch,
//! a choice among a few.

mod combo;
mod expander;
mod search;
mod spin;
mod text_area;
mod toggle;

#[cfg(all(feature = "testing", feature = "own-drawing"))]
pub(crate) use combo::MENU_WIDTH;
#[cfg(test)]
use combo::choice_menu;
pub use combo::{
    Choice, ComboRow, Dropdown, SearchComboRow, combo_row, dropdown, popover_card, search_combo_row,
};
pub(crate) use combo::{
    MENU_PADDING, MENU_ROW_SIDES, SEARCHED_LIST, SEARCHED_MENU_WIDTH, opening_line,
};
pub use expander::{ExpanderRow, expander_row, revealer};
pub use search::{SearchEntry, search_bar, search_entry};
#[cfg(any(test, all(feature = "testing", feature = "own-drawing")))]
pub(crate) use spin::SPIN_BUTTON;
#[cfg(all(feature = "testing", feature = "own-drawing"))]
pub(crate) use spin::SPIN_BUTTON_RADIUS;
pub(crate) use spin::SPIN_BUTTON_TEXT;
#[cfg(all(feature = "testing", feature = "own-drawing"))]
pub(crate) use spin::{SPIN_FIELD, SPIN_SPACING};
pub use spin::{SpinButton, SpinRow, Steps, spin_button, spin_row};
pub use text_area::{TextArea, log_view, text_area};
#[cfg(any(test, all(feature = "testing", feature = "own-drawing")))]
pub(crate) use toggle::TOGGLE;
#[cfg(any(all(feature = "testing", feature = "own-drawing"), test))]
pub(crate) use toggle::TOGGLE_PADDING;
#[cfg(all(feature = "testing", feature = "own-drawing"))]
pub(crate) use toggle::TOGGLE_RADIUS;
pub use toggle::{Toggle, toggle_group};

use meridian_motion::Spring;
use meridian_style::DIM;
use meridian_text::Font;

use crate::paint;

use crate::{
    IntoView, Widget, WidgetAccess, WidgetInput, WidgetLayout, WidgetLook, WidgetMotion,
    access::Role,
    controls::switch,
    haptics::Haptic,
    view::{Align, Insets, Kind, Paint, View, column, form_row, label, row},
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
pub(super) fn compact_inline<M>(mut view: View<M>) -> View<M> {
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

const UNSET_RADIUS: f32 = -1.0;

pub(super) fn control_pill_unset<M>(mut view: View<M>) -> View<M> {
    view.look_mut().radii = [UNSET_RADIUS; 4];
    view
}

pub(super) fn size_control_pill<M>(mut view: View<M>, small: bool, on_toolbar: bool) -> View<M> {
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

#[cfg(test)]
mod tests;
