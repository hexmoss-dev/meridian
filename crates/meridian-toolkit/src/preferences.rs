//! What an app's window of settings is made of: the window's buttons, a
//! sidebar of pages, and pages of groups of rows, measured as apps' own
//! windows of settings are.

mod button_layout;
mod dialog;

pub use button_layout::{ButtonLayout, Following, WindowButton};
#[cfg(all(feature = "testing", feature = "own-drawing"))]
pub(crate) use dialog::SETTINGS_DIALOG_WIDTH;
pub use dialog::{SettingsDialog, settings_dialog};

use crate::{IntoView, Scroll, Widget};
use meridian_motion::Spring;
use meridian_style::DIM;
use meridian_text::Font;

use crate::paint;

use crate::access::Role;
use crate::rows::ROW_SIDES;
use crate::view::{
    Align, Axis, Insets, Paint, View, WidgetAccess, WidgetInput, WidgetLayout, WidgetLook,
    WidgetMotion, column, empty, icon, label, scroll,
};

/// A page in the sidebar: this tall, this round, this far apart and from
/// the sidebar's sides; its icon this far in and its title after it.
#[cfg(all(feature = "testing", feature = "own-drawing"))]
pub(crate) const SIDEBAR_ITEM: f32 = meridian_style::Density::Default.metrics().sidebar_row;
#[cfg(all(feature = "testing", feature = "own-drawing"))]
pub(crate) const SIDEBAR_ITEM_RADIUS: f32 = 8.0;
pub(crate) const SIDEBAR_SPACING: f32 = 4.0;

pub(crate) fn sidebar_item_radius() -> f32 {
    crate::density::density_metrics().small_button_radius + 1.0
}
pub(crate) const SIDEBAR_SIDES: f32 = 6.0;
pub(crate) const SIDEBAR_ITEM_SIDES: f32 = 14.0;
pub(crate) const SIDEBAR_ICON: f32 = 16.0;
pub(crate) const SIDEBAR_ICON_SPACING: f32 = 12.0;
pub(crate) const SIDEBAR_TITLE: f32 = 33.0;
pub(crate) const SIDEBAR_SECTIONS: f32 = 11.0;

pub(crate) const PAGE_SPACING: f32 = 24.0;
pub(crate) const PAGE_ENDS: f32 = 24.0;
pub(crate) const PAGE_SIDES: f32 = 24.0;
pub(crate) const NARROW_PAGE_SIDES: f32 = 16.0;
pub(crate) const NARROW_PAGE: f32 = 600.0;
pub(crate) const PAGE_MOST: f32 = 700.0;
pub(crate) const SECTION_SPACING: f32 = 6.0;
pub(crate) const SINGLE_LINE_HEADER: f32 = 34.0;

/// A section's `title` among a sidebar's pages.
#[track_caller]
pub fn sidebar_title<M>(title: impl Into<String>) -> View<M> {
    crate::overlay![
        label(title)
            .font(Font::HEADING)
            .ellipsize()
            .align(Align::Start, Align::Center)
            .margin(Insets::x(SIDEBAR_ITEM_SIDES))
    ]
    .min_size(0.0, SIDEBAR_TITLE)
    .into()
}

const SIDEBAR_BADGE_DOT: f32 = 7.0;

/// A sidebar navigation item from [`SidebarItem::new`] supporting an optional
/// trailing suffix widget ([`SidebarItem::suffix`]) or badge
/// ([`SidebarItem::badge`], [`SidebarItem::badge_dot`]) while keeping canonical
/// sidebar height, corner radius, and selection states.
#[must_use]
pub struct SidebarItem<M> {
    view: View<M>,
    icon_name: String,
    title: String,
    chosen: bool,
}

impl<M> SidebarItem<M> {
    /// Creates a sidebar item showing `icon_name` and `title`, highlighted when
    /// `chosen` is true and sending `pressed` when activated.
    #[track_caller]
    pub fn new(
        icon_name: impl Into<String>,
        title: impl Into<String>,
        chosen: bool,
        pressed: M,
    ) -> Self {
        let icon_name = icon_name.into();
        let title = title.into();
        let shown = sidebar_row_content(&icon_name, &title, chosen, None);
        let item = crate::overlay![shown]
            .min_size(0.0, crate::density::density_metrics().sidebar_row)
            .radius(sidebar_item_radius())
            .hover_background(paint::LIST_ROW_HOVER)
            .pressed_background(paint::LIST_ROW_PRESSED)
            .color_transition(Spring::QUICK)
            .on_press(pressed)
            .role(Role::Tab)
            .accessible_name(title.clone())
            .selected(chosen);
        let view = if chosen {
            item.background(Paint::Foreground(0.1)).into()
        } else {
            item.into()
        };
        Self {
            view,
            icon_name,
            title,
            chosen,
        }
    }

    /// Places `suffix` at the trailing end of the sidebar row (for example a
    /// status icon, spinner, or custom badge).
    pub fn suffix(mut self, suffix: impl IntoView<M>) -> Self {
        self.set_suffix(Some(suffix.into()));
        self
    }

    /// Shows a trailing numeric count badge (`1..=99`, capped at `"99+"`) when
    /// `count > 0`, clearing the trailing slot at `0`.
    pub fn badge(mut self, count: u32) -> Self {
        self.set_suffix(crate::controls::count_badge(count));
        self
    }

    /// Shows a trailing circular accent dot while `shown` is true, clearing the
    /// trailing slot when `false`.
    pub fn badge_dot(mut self, shown: bool) -> Self {
        let dot = shown.then(|| {
            empty()
                .min_size(SIDEBAR_BADGE_DOT, SIDEBAR_BADGE_DOT)
                .radius(SIDEBAR_BADGE_DOT / 2.0)
                .background(paint::ACCENT)
                .hidden_from_access()
        });
        self.set_suffix(dot);
        self
    }

    fn set_suffix(&mut self, suffix: Option<View<M>>) {
        let content = sidebar_row_content(&self.icon_name, &self.title, self.chosen, suffix);
        if let crate::view::Kind::Overlay(children) = &mut self.view.kind {
            children.clear();
            children.push(content);
        }
    }
}

impl<M> IntoView<M> for SidebarItem<M> {}

impl<M> From<SidebarItem<M>> for View<M> {
    fn from(item: SidebarItem<M>) -> Self {
        item.view
    }
}

impl<M> Widget for SidebarItem<M> {
    type Message = M;

    fn with_view(self, change: impl FnOnce(View<M>) -> View<M>) -> Self {
        Self {
            view: change(self.view),
            ..self
        }
    }
}

fn sidebar_row_content<M>(
    icon_name: &str,
    title: &str,
    chosen: bool,
    suffix: Option<View<M>>,
) -> View<M> {
    let shown = crate::row![
        icon(icon_name, SIDEBAR_ICON).align(Align::Center, Align::Center),
        label(title)
            .ellipsize()
            .align(Align::Start, Align::Center)
            .expand_width(),
        ..suffix.map(|view| view.align(Align::End, Align::Center)),
    ]
    .spacing(SIDEBAR_ICON_SPACING)
    .margin(Insets {
        top: 0.0,
        right: SIDEBAR_ITEM_SIDES,
        bottom: 0.0,
        left: SIDEBAR_ITEM_SIDES,
    });
    if chosen {
        shown.foreground(paint::ACCENT_TEXT).into()
    } else {
        shown.into()
    }
}

/// A page in a sidebar, by its `icon` and `title`, telling `pressed` when
/// pressed. The one `chosen` is filled, its icon and title in the accent.
/// Use [`SidebarItem::new`] when the row also needs a trailing suffix or badge.
#[track_caller]
pub fn sidebar_item<M>(
    icon_name: impl Into<String>,
    title: impl Into<String>,
    chosen: bool,
    pressed: M,
) -> View<M> {
    SidebarItem::new(icon_name, title, chosen, pressed).into()
}

/// A sidebar's `sections`, each a title and its items, scrolled when
/// they do not fit.
#[track_caller]
pub fn sidebar<M>(sections: impl IntoIterator<Item = (View<M>, Vec<View<M>>)>) -> Scroll<M> {
    let sections = sections.into_iter().map(|(title, items)| {
        let section_key = title.key;
        let items = items.into_iter().map(|mut item| {
            if item.key.is_some() && item.look.spring.is_none() {
                item = item.animate(Spring::SWIFT);
            }
            item
        });
        let mut section: View<M> = column([title].into_iter().chain(items))
            .spacing(SIDEBAR_SPACING)
            .animate(Spring::SWIFT)
            .into();
        if let Some(key) = section_key {
            section.key = Some(key);
        }
        section
    });
    scroll(
        Axis::Down,
        column(sections).spacing(SIDEBAR_SECTIONS).margin(Insets {
            top: 0.0,
            right: SIDEBAR_SIDES,
            bottom: SIDEBAR_SIDES,
            left: SIDEBAR_SIDES,
        }),
    )
    .bar_ends_with_corners(
        (0.0, crate::view::CornerClearance::Panel),
        (0.0, crate::view::CornerClearance::Panel),
    )
    .role(Role::TabList)
}

/// A page's sections one under another, from [`sections`], in a column a
/// wide window does not stretch, in the middle of the page.
#[must_use]
pub struct Sections<M>(View<M>);

/// `sections` one under another, in a column a wide window does not
/// stretch, in the middle of the page, laid out alike at every width but
/// for a narrow one, for a [`crate::Page::scrolled`] to scroll under its
/// toolbar or to scroll themselves with [`Sections::scrolled`].
#[track_caller]
pub fn sections<M>(sections: impl IntoIterator<Item = impl IntoView<M>>) -> Sections<M> {
    let groups: Vec<View<M>> = sections.into_iter().map(Into::into).collect();
    let sides = |sides: f32| Insets {
        top: 0.0,
        right: sides,
        bottom: PAGE_ENDS,
        left: sides,
    };
    Sections(
        crate::overlay![
            crate::view::form(
                PAGE_MOST - 2.0 * PAGE_SIDES,
                column(groups).spacing(PAGE_SPACING),
            )
            .margin(sides(PAGE_SIDES))
            .below_width(NARROW_PAGE, empty().margin(sides(NARROW_PAGE_SIDES)))
        ]
        .align(Align::Center, Align::Fill)
        .into(),
    )
}

impl<M> Sections<M> {
    /// Them as a page of their own, scrolled when they do not fit.
    #[track_caller]
    pub fn scrolled(self) -> crate::Scroll<M> {
        scroll(
            Axis::Down,
            self.0.margin(Insets {
                top: PAGE_ENDS,
                ..Insets::default()
            }),
        )
    }
}

impl<M> From<Sections<M>> for View<M> {
    fn from(sections: Sections<M>) -> Self {
        sections.0
    }
}

impl<M> IntoView<M> for Sections<M> {}

impl<M> Widget for Sections<M> {
    type Message = M;

    fn with_view(self, change: impl FnOnce(View<M>) -> View<M>) -> Self {
        Self(change(self.0))
    }
}

pub(super) enum SectionItem<M> {
    Rows(Vec<View<M>>),
    View(Box<View<M>>),
}

/// A section of a page, from [`section`]: its title and a description
/// under it, a view at the end of its title, and what it holds under
/// them, rows on a card most often.
#[must_use]
pub struct Section<M> {
    column: View<M>,
    pub(super) title: String,
    pub(super) description: String,
    suffix: Option<View<M>>,
    pub(super) items: Vec<SectionItem<M>>,
    unboxed: bool,
}

/// A section titled `title`, with nothing in it yet; none shows while
/// the title is empty.
#[track_caller]
pub fn section<M>(title: impl Into<String>) -> Section<M> {
    Section {
        column: column(Vec::<View<M>>::new()).into(),
        title: title.into(),
        description: String::new(),
        suffix: None,
        items: Vec::new(),
        unboxed: false,
    }
}

impl<M> Section<M> {
    /// Its description, under its title; none while empty.
    pub fn description(mut self, description: impl Into<String>) -> Self {
        self.description = description.into();
        self
    }

    /// A view at the end of its title, such as a button that adds to it.
    pub fn suffix(mut self, suffix: impl IntoView<M>) -> Self {
        self.suffix = Some(suffix.into());
        self
    }

    /// Leaves row groups in this section directly on the surface without a
    /// card box or rim. Boxed groups are the default, including inside
    /// dialogs; use `unboxed` only for specific surfaces such as a sidebar
    /// panel where a second box would compete with the panel itself.
    pub fn unboxed(mut self) -> Self {
        self.unboxed = true;
        self
    }

    /// `rows` on a card (or unboxed when [`Self::unboxed`] is set), under what
    /// it holds already.
    #[track_caller]
    pub fn rows(mut self, rows: impl IntoIterator<Item = impl IntoView<M>>) -> Self {
        self.items.push(SectionItem::Rows(
            rows.into_iter().map(Into::into).collect(),
        ));
        self
    }

    /// A view under what it holds already.
    pub fn content(mut self, content: impl IntoView<M>) -> Self {
        self.items.push(SectionItem::View(Box::new(content.into())));
        self
    }

    /// Views under what it holds already.
    pub fn contents(mut self, contents: impl IntoIterator<Item = impl IntoView<M>>) -> Self {
        self.items.extend(
            contents
                .into_iter()
                .map(|c| SectionItem::View(Box::new(c.into()))),
        );
        self
    }
}

impl<M> From<Section<M>> for View<M> {
    fn from(section: Section<M>) -> Self {
        let Section {
            mut column,
            title,
            description,
            suffix,
            items,
            unboxed,
        } = section;
        let access = column.handlers.access_mut();
        access.role.get_or_insert(Role::Group);
        access.name.get_or_insert(title.clone());
        access.description.get_or_insert(description.clone());
        let mut parts: Vec<View<M>> = Vec::new();
        if !title.is_empty() || !description.is_empty() || suffix.is_some() {
            // The suffix on the title's line, the description under both.
            let title = (!title.is_empty()).then(|| {
                label(title)
                    .font(Font::HEADING)
                    .wrap()
                    .align(Align::Start, Align::Center)
            });
            let line = crate::row![
                crate::overlay(title)
                    .align(Align::Fill, Align::Center)
                    .expand_width(),
                ..suffix.map(|suffix| suffix.align(Align::End, Align::Center)),
            ]
            .spacing(SECTION_SPACING);
            let sides = Insets {
                left: ROW_SIDES,
                right: ROW_SIDES,
                ..Insets::default()
            };
            parts.push(if description.is_empty() {
                line.min_size(0.0, SINGLE_LINE_HEADER).margin(sides).into()
            } else {
                let description = label(description)
                    .wrap()
                    .opacity(DIM)
                    .align(Align::Start, Align::Center);
                crate::column![line, description]
                    .spacing(SECTION_SPACING)
                    .margin(Insets {
                        bottom: SECTION_SPACING,
                        ..sides
                    })
                    .into()
            });
        }
        parts.extend(items.into_iter().map(|item| {
            let mut content: View<M> = match item {
                SectionItem::Rows(rows) => {
                    let list = crate::card_list(rows);
                    if unboxed {
                        list.unboxed().into()
                    } else {
                        list.into()
                    }
                }
                SectionItem::View(view) => *view,
            };
            // Pictures, buttons and the like line up with the titles; rows
            // keep that room inside their hover fill already.
            if !keeps_row_sides(&content) {
                content.layout.margin.left += ROW_SIDES;
                content.layout.margin.right += ROW_SIDES;
            }
            content
        }));
        column.kind = View::from(crate::column(parts).spacing(SECTION_SPACING)).kind;
        column
    }
}

fn keeps_row_sides<M>(view: &View<M>) -> bool {
    use crate::view::Kind;
    if view.layout.margin.left >= ROW_SIDES || view.layout.padding.left >= ROW_SIDES {
        return true;
    }
    match &view.kind {
        Kind::Boxed(boxed) => boxed.children.first().is_some_and(keeps_row_sides),
        Kind::Overlay(children) | Kind::Form(_, children) => {
            children.first().is_some_and(keeps_row_sides)
        }
        _ => false,
    }
}

impl<M> IntoView<M> for Section<M> {}

impl<M> Widget for Section<M> {
    type Message = M;

    fn with_view(self, change: impl FnOnce(View<M>) -> View<M>) -> Self {
        Self {
            column: change(self.column),
            ..self
        }
    }
}

#[cfg(test)]
mod tests;
