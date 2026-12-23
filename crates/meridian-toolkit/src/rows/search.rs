//! Search field pill (`SearchEntry`) and collapsible `search_bar`.

use std::rc::Rc;

use meridian_motion::Spring;
use meridian_style::{DIM, Tier};

use super::{SPIN_BUTTON_TEXT, compact_inline, control_pill_unset, revealer, size_control_pill};
use crate::{
    IntoView, Widget, WidgetAccess, WidgetInput, WidgetLayout, WidgetLook, WidgetMotion,
    access::Role,
    i18n::tr,
    view::{Align, Insets, Kind, Paint, View, empty, entry, icon},
};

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
