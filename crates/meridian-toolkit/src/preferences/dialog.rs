//! Tabbed settings dialog with built-in search and subpage navigation.

use std::{hash::Hash, rc::Rc};

use meridian_motion::Spring;
use meridian_style::Style;
use meridian_text::Font;

use super::{PAGE_SIDES, Section, SectionItem, sections};
use crate::{
    IntoView, Widget,
    access::Role,
    view::{
        Align, Axis, Insets, Length, View, WidgetAccess, WidgetInput, WidgetLayout, WidgetLook,
        label, scroll,
    },
};

/// How wide a dialog of settings is, and how tall it grows before its
/// page scrolls.
pub(crate) const SETTINGS_DIALOG_WIDTH: f32 = 640.0;
pub(crate) const SETTINGS_DIALOG_MOST: f32 = 560.0;

enum SettingsPage<M> {
    Sections {
        name: String,
        sections: Vec<Section<M>>,
    },
    Scroll {
        name: String,
        scroll: Box<crate::Scroll<M>>,
    },
}

type OnShow<M> = Rc<dyn Fn(usize) -> M>;
type OnSearch<M> = Rc<dyn Fn(String) -> M>;

impl<M> SettingsPage<M> {
    fn name(&self) -> &str {
        match self {
            Self::Sections { name, .. } | Self::Scroll { name, .. } => name,
        }
    }
}

/// A tabbed settings dialog, from [`settings_dialog`]. Switches pages
/// internally by default (no app tab-index state required), or can be
/// controlled via [`Self::shown`], with optional built-in search via
/// [`Self::search`].
#[must_use]
pub struct SettingsDialog<M> {
    sheet: View<M>,
    title: String,
    close: M,
    pages: Vec<SettingsPage<M>>,
    controlled: Option<(usize, OnShow<M>)>,
    search: Option<(String, OnSearch<M>)>,
    subpage: Option<(String, M, View<M>)>,
    width: f32,
    max_height: f32,
    scrim: bool,
}

/// A settings dialog titled `title`, closed by its header button, Escape, or
/// scrim telling `close`. Add pages with [`SettingsDialog::page`] or
/// [`SettingsDialog::page_scroll`].
#[track_caller]
pub fn settings_dialog<M: Clone + 'static>(
    title: impl Into<String>,
    close: M,
) -> SettingsDialog<M> {
    SettingsDialog {
        sheet: crate::dialog::modal_sheet(SETTINGS_DIALOG_WIDTH),
        title: title.into(),
        close,
        pages: Vec::new(),
        controlled: None,
        search: None,
        subpage: None,
        width: SETTINGS_DIALOG_WIDTH,
        max_height: SETTINGS_DIALOG_MOST,
        scrim: true,
    }
}

impl<M: Clone + 'static> SettingsDialog<M> {
    /// Adds a named page made of preference [`Section`]s (searchable when
    /// [`Self::search`] is enabled).
    pub fn page(
        mut self,
        name: impl Into<String>,
        sections: impl IntoIterator<Item = Section<M>>,
    ) -> Self {
        self.pages.push(SettingsPage::Sections {
            name: name.into(),
            sections: sections.into_iter().collect(),
        });
        self
    }

    /// Adds a named page with custom scrolled content.
    pub fn page_scroll(mut self, name: impl Into<String>, scroll: crate::Scroll<M>) -> Self {
        self.pages.push(SettingsPage::Scroll {
            name: name.into(),
            scroll: Box::new(scroll),
        });
        self
    }

    /// Controls which page index is shown from component state, telling
    /// `on_show` when another tab is chosen. Omit for uncontrolled tab
    /// switching inside the retained tree.
    pub fn shown(mut self, index: usize, on_show: impl Fn(usize) -> M + 'static) -> Self {
        self.controlled = Some((index, Rc::new(on_show)));
        self
    }

    /// Adds a search bar at the top of the settings dialog that filters
    /// sections across all pages by title, description, or row text.
    pub fn search(
        mut self,
        query: impl Into<String>,
        on_search: impl Fn(String) -> M + 'static,
    ) -> Self {
        self.search = Some((query.into(), Rc::new(on_search)));
        self
    }

    /// Overrides the dialog width (default 640 px).
    pub fn width(mut self, width: impl Into<Length>) -> Self {
        self.width = width.into().0;
        self
    }

    /// Overrides the maximum scrolled page height (default 560 px).
    pub fn max_height(mut self, max_height: impl Into<Length>) -> Self {
        self.max_height = max_height.into().0;
        self
    }

    /// Pushes a subpage over the settings tabs, sliding horizontally on
    /// [`Spring::SMOOTH`]. Clicking its back button, swiping back, or pressing
    /// Escape / Alt+Left tells `on_back`.
    pub fn subpage(
        mut self,
        title: impl Into<String>,
        on_back: M,
        content: impl IntoView<M>,
    ) -> Self {
        self.subpage = Some((title.into(), on_back, content.into()));
        self
    }

    /// Omits the backdrop scrim behind the dialog sheet.
    pub fn no_scrim(mut self) -> Self {
        self.scrim = false;
        self
    }

    /// Presents this settings dialog as a standalone window [`Body`](crate::Body)
    /// with native window title, close handling, Escape precedence (subpage
    /// back, then clearing search, then closing), and no built-in window menu.
    ///
    /// Use this inside [`ExtraWindow::new`](crate::ExtraWindow::new) when the
    /// dialog needs the secondary window's [`Context`](crate::Context), or call
    /// [`Self::into_extra_window`] directly from [`App::windows`](crate::App::windows).
    pub fn into_body(self) -> crate::Body<M> {
        let Self {
            title,
            close,
            pages,
            controlled,
            search,
            subpage,
            max_height,
            ..
        } = self;
        let built = build_settings_content(
            pages,
            controlled,
            search,
            subpage,
            max_height,
            meridian_style::WINDOW_RADIUS,
        );
        let escape = built.escape.unwrap_or_else(|| close.clone());
        crate::Body::page(crate::Page::new(built.content).title(title.clone()))
            .window_title(title)
            .window_menu(false)
            .on_close(close)
            .shortcut("Escape", escape)
    }

    /// Presents this settings dialog as a transient [`ExtraWindow`](crate::ExtraWindow)
    /// keyed by `key` for [`App::windows`](crate::App::windows), sized from
    /// [`Self::width`] and [`Self::max_height`] without clamping to a compact
    /// main window's bounds.
    ///
    /// Chain [`ExtraWindow`](crate::ExtraWindow) modifiers such as
    /// [`.modal(true)`](crate::ExtraWindow::modal) or
    /// [`.size(...)`](crate::ExtraWindow::size) on the returned window when
    /// needed.
    pub fn into_extra_window(self, key: impl Hash) -> crate::ExtraWindow<M> {
        let title = self.title.clone();
        let width = window_extent(self.width, SETTINGS_DIALOG_WIDTH);
        let content_height = window_extent(self.max_height, SETTINGS_DIALOG_MOST);
        let height = content_height.saturating_add(crate::app_window::TOOLBAR.round() as u32);
        let body = self.into_body();
        crate::ExtraWindow::new(key, title, move |_| body)
            .size(width, height)
            .window_menu(false)
    }
}

fn window_extent(value: f32, fallback: f32) -> u32 {
    let resolved = if value.is_finite() && value > 0.0 {
        value
    } else {
        fallback
    };
    resolved.round() as u32
}

fn view_matches<M>(view: &mut View<M>, needle: &str, style: &Style) -> bool {
    use crate::view::{Boxed, Kind};
    if view
        .handlers
        .get()
        .and_then(|h| h.access.as_deref())
        .is_some_and(|a| {
            a.name
                .as_deref()
                .is_some_and(|s| s.to_lowercase().contains(needle))
                || a.description
                    .as_deref()
                    .is_some_and(|s| s.to_lowercase().contains(needle))
        })
    {
        return true;
    }
    if matches!(view.kind, Kind::Styled(_))
        && let Kind::Styled(make) = std::mem::replace(&mut view.kind, Kind::Empty)
    {
        view.kind = Kind::Overlay(vec![crate::density::with_style(style, || make(style))]);
    }
    let any =
        |children: &mut [View<M>]| children.iter_mut().any(|c| view_matches(c, needle, style));
    match &mut view.kind {
        Kind::Label(text) => text.text.to_lowercase().contains(needle),
        Kind::Boxed(Boxed { children, .. })
        | Kind::Overlay(children)
        | Kind::Centred(children)
        | Kind::Form(_, children) => any(children),
        Kind::SidePanel(side) => any(&mut side.1),
        Kind::Grid(grid) => any(&mut grid.children),
        Kind::Columns(columns) => any(&mut columns.children),
        Kind::Wrap(wrap) => any(&mut wrap.children),
        Kind::Stack(stack) => any(&mut stack.children),
        Kind::Scroll(scroll) => {
            view_matches(&mut scroll.content, needle, style)
                || scroll
                    .pinned
                    .as_deref_mut()
                    .is_some_and(|header| view_matches(header, needle, style))
        }
        Kind::Marquee(child, _) => view_matches(child, needle, style),
        Kind::Styled(_) => unreachable!("styled views are materialized above"),
        Kind::Entry(entry) => {
            entry.placeholder.to_lowercase().contains(needle)
                || (!entry.secret && entry.text.as_str().to_lowercase().contains(needle))
        }
        Kind::LazyGrid(_)
        | Kind::LazyList(_)
        | Kind::Icon(_)
        | Kind::Picture(_)
        | Kind::Spinner
        | Kind::Path(_)
        | Kind::Levels(_)
        | Kind::CodeEditor(_)
        | Kind::RichText(_)
        | Kind::Empty
        | Kind::Kept(_) => false,
    }
}

fn section_matches<M>(sec: &mut Section<M>, needle: &str, style: &Style) -> bool {
    sec.title.to_lowercase().contains(needle)
        || sec.description.to_lowercase().contains(needle)
        || sec.items.iter_mut().any(|item| match item {
            SectionItem::Rows(rows) => rows
                .iter_mut()
                .any(|view| view_matches(view, needle, style)),
            SectionItem::View(view) => view_matches(view, needle, style),
        })
}

fn owned_tab_switcher<M: 'static>(names: &[String], active: usize) -> View<M> {
    let tabs: Vec<View<M>> = names
        .iter()
        .enumerate()
        .map(|(at, name)| {
            let tab = crate::button::button(name.clone()).small().radius_within(
                crate::navigation::capsule_radius(),
                crate::navigation::CAPSULE_ROOM,
            );
            let tab = if at == active {
                tab.on_glass()
            } else {
                tab.flat()
            };
            let mut view: View<M> = tab
                .role(Role::Tab)
                .accessible_name(name.clone())
                .selected(at == active)
                .key(at)
                .into();
            view.handlers_mut().switch_page = Some(crate::view::Key::of(at));
            view
        })
        .collect();
    crate::navigation::switcher_capsule(tabs)
}

struct SettingsContent<M> {
    content: View<M>,
    escape: Option<M>,
}

fn settings_subpage<M: Clone + 'static>(
    main_view: View<M>,
    sub_title: String,
    on_back: M,
    sub_content: View<M>,
    max_height: f32,
    bottom_radius: f32,
) -> View<M> {
    let back_btn = crate::button::icon_button("go-previous-symbolic", crate::i18n::tr!("back"))
        .flat()
        .small()
        .on_press(on_back.clone());
    let sub_header = crate::row![
        back_btn,
        label(sub_title)
            .font(Font::HEADING)
            .ellipsize()
            .align(Align::Start, Align::Center)
            .expand_width(),
    ]
    .spacing(8.0)
    .margin(Insets {
        top: 6.0,
        right: PAGE_SIDES,
        bottom: 6.0,
        left: PAGE_SIDES,
    });
    let sub_body = settings_scroll(scroll(Axis::Down, sub_content), bottom_radius)
        .max_content_size(max_height)
        .expand();
    let sub_view: View<M> = crate::column![sub_header, sub_body].key("subpage").into();
    let turned_back = on_back.clone();
    crate::carousel(
        Axis::Across,
        [main_view.enabled(false).hidden_from_access(), sub_view],
    )
    .page(1)
    .on_page_settled(move |_| turned_back.clone())
    .shortcut("Escape", on_back.clone())
    .shortcut("<Alt>Left", on_back)
    .into()
}

fn build_settings_content<M: Clone + 'static>(
    pages: Vec<SettingsPage<M>>,
    controlled: Option<(usize, OnShow<M>)>,
    search: Option<(String, OnSearch<M>)>,
    subpage: Option<(String, M, View<M>)>,
    max_height: f32,
    bottom_radius: f32,
) -> SettingsContent<M> {
    let query = search
        .as_ref()
        .map(|(q, _)| q.trim().to_lowercase())
        .unwrap_or_default();
    let clear_search = search
        .as_ref()
        .and_then(|(text, on_search)| (!text.is_empty()).then(|| on_search(String::new())));
    let search_bar = search.map(|(text, on_search)| {
        crate::rows::search_entry(&text, crate::i18n::tr!("search"), move |typed| {
            on_search(typed)
        })
        .margin(Insets {
            top: 8.0,
            right: PAGE_SIDES,
            bottom: 4.0,
            left: PAGE_SIDES,
        })
        .key("search")
    });
    let body = if query.is_empty() {
        settings_tabs(pages, controlled, max_height, bottom_radius)
    } else {
        settings_search(pages, query, max_height, bottom_radius)
    };
    let main_view: View<M> = crate::column![..search_bar, body].key("main").into();
    let subpage_back = subpage.as_ref().map(|(_, back, _)| back.clone());
    let content = match subpage {
        Some((sub_title, on_back, sub_content)) => settings_subpage(
            main_view,
            sub_title,
            on_back,
            sub_content,
            max_height,
            bottom_radius,
        ),
        None => crate::carousel(Axis::Across, [main_view]).page(0).into(),
    };
    SettingsContent {
        content,
        escape: subpage_back.or(clear_search),
    }
}

impl<M: Clone + 'static> From<SettingsDialog<M>> for View<M> {
    fn from(settings: SettingsDialog<M>) -> Self {
        let SettingsDialog {
            sheet,
            title,
            close,
            pages,
            controlled,
            search,
            subpage,
            width,
            max_height,
            scrim,
        } = settings;
        let built = build_settings_content(
            pages,
            controlled,
            search,
            subpage,
            max_height,
            crate::dialog::SHEET_RADIUS,
        );
        let mut dlg =
            crate::dialog::dialog_on_sheet(sheet, title, close, built.content).width(width);
        if let Some(back) = built.escape {
            dlg = dlg.on_escape(back);
        }
        if !scrim {
            dlg = dlg.no_scrim();
        }
        dlg.into()
    }
}

const SETTINGS_SCROLL_FADE: f32 = 16.0;

fn settings_scroll<M>(view: crate::Scroll<M>, bottom_radius: f32) -> crate::Scroll<M> {
    view.bar_ends_with_corners(
        (0.0, crate::view::CornerClearance::None),
        (0.0, crate::view::CornerClearance::Scaled(bottom_radius)),
    )
    .edge_fade(SETTINGS_SCROLL_FADE)
}

fn settings_search<M: 'static>(
    pages: Vec<SettingsPage<M>>,
    query: String,
    max_height: f32,
    bottom_radius: f32,
) -> View<M> {
    crate::view::with_style(move |style| -> View<M> {
        let mut matched: Vec<Section<M>> = Vec::new();
        for page in pages {
            if let SettingsPage::Sections { sections: secs, .. } = page {
                matched.extend(
                    secs.into_iter().filter_map(|mut sec| {
                        section_matches(&mut sec, &query, style).then_some(sec)
                    }),
                );
            }
        }
        if matched.is_empty() {
            crate::empty_state("edit-find-symbolic", crate::i18n::tr!("no-results"))
                .min_size(0.0, 220.0)
                .into()
        } else {
            settings_scroll(sections(matched).scrolled(), bottom_radius)
                .max_content_size(max_height)
                .expand()
                .into()
        }
    })
}

fn settings_tabs<M: 'static>(
    pages: Vec<SettingsPage<M>>,
    controlled: Option<(usize, OnShow<M>)>,
    max_height: f32,
    bottom_radius: f32,
) -> View<M> {
    let several = pages.len() > 1;
    let names: Vec<String> = pages.iter().map(|p| p.name().to_owned()).collect();
    let page_views: Vec<(String, crate::Scroll<M>)> = pages
        .into_iter()
        .map(|page| match page {
            SettingsPage::Sections { name, sections: s } => {
                (name, settings_scroll(sections(s).scrolled(), bottom_radius))
            }
            SettingsPage::Scroll { name, scroll } => {
                (name, settings_scroll(*scroll, bottom_radius))
            }
        })
        .collect();
    if let Some((shown, on_show)) = controlled {
        let shown_name = names.get(shown).cloned().unwrap_or_default();
        let stack = crate::stack(
            shown_name,
            page_views
                .into_iter()
                .map(|(name, page)| page.max_content_size(max_height).key(name)),
        )
        .crossfade(Spring::QUICK)
        .expand();
        crate::column![
            ..several.then(|| crate::view_switcher(names, shown, move |i| on_show(i))
                .align(Align::Center, Align::Start)
                .margin(Insets {
                    top: 8.0,
                    bottom: 8.0,
                    ..Insets::default()
                })),
            stack,
        ]
        .into()
    } else if several {
        let tabbed = page_views.into_iter().enumerate().map(|(at, (_, page))| {
            crate::column![
                owned_tab_switcher(&names, at)
                    .align(Align::Center, Align::Start)
                    .margin(Insets {
                        top: 8.0,
                        bottom: 8.0,
                        ..Insets::default()
                    }),
                page.max_content_size(max_height).expand(),
            ]
            .key(at)
        });
        crate::view::owned_tabs_stack(0_usize, tabbed)
            .crossfade(Spring::QUICK)
            .expand()
            .into()
    } else {
        page_views
            .into_iter()
            .next()
            .map_or_else(crate::empty, |(_, page)| {
                View::from(page.max_content_size(max_height).expand())
            })
    }
}

impl<M: Clone + 'static> IntoView<M> for SettingsDialog<M> {}

impl<M: Clone + 'static> Widget for SettingsDialog<M> {
    type Message = M;

    fn with_view(self, change: impl FnOnce(View<M>) -> View<M>) -> Self {
        Self {
            sheet: change(self.sheet),
            ..self
        }
    }
}
