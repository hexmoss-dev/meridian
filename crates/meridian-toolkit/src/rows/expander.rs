//! Collapsible disclosure containers: `ExpanderRow` and `revealer`.

use meridian_motion::Spring;
use meridian_style::DIM;

use super::list_row;
use crate::{
    IntoView, Widget, WidgetAccess, WidgetInput, WidgetLayout, WidgetLook, WidgetMotion,
    controls::switch,
    paint,
    view::{Align, Insets, View, column, empty, icon},
};

const NESTED_INDENT: f32 = 24.0;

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
