use std::rc::Rc;

use meridian_motion::Spring;
use meridian_style::Tier;
use meridian_text::Font;

use crate::{
    WidgetAccess, WidgetInput, WidgetLayout, WidgetLook, WidgetMotion,
    button::{Button, icon_button},
    i18n::tr,
    menu::{MenuItem, menu, submenu},
    navigation,
    preferences::WindowButton,
    view::{Align, Boxed, Insets, Kind, Side, Sink, View, Widget, empty, label},
    window_buttons::{Backdrop, window_buttons_sink},
};

use super::{
    AppWindowMessage, MIDDLE_LEAST, PANEL_SIDES, Page, SLIDE, TITLE_SIDES, TOOLBAR_SPACING,
    chrome::Chrome, page::Submenu,
};

/// A widget that can sit in a page's toolbar ([`Page::leading`],
/// [`Page::action`], [`Body::action`](super::Body::action), or
/// [`capsule`](crate::capsule)). [`Button`] is styled for the toolbar
/// automatically; other widgets such as segmented toggles or fields are placed
/// as given.
pub trait ToolbarItem<M> {
    /// Converts this widget into a toolbar-ready [`View`].
    fn into_toolbar_item(self) -> View<M>;
}

impl<M> ToolbarItem<M> for Button<M> {
    fn into_toolbar_item(self) -> View<M> {
        self.on_toolbar().into()
    }
}

impl<M> ToolbarItem<M> for View<M> {
    fn into_toolbar_item(self) -> View<M> {
        self
    }
}

impl<M> ToolbarItem<M> for crate::widgets::Row<M> {
    fn into_toolbar_item(self) -> View<M> {
        self.into()
    }
}

impl<M> ToolbarItem<M> for crate::widgets::Column<M> {
    fn into_toolbar_item(self) -> View<M> {
        self.into()
    }
}

impl<M: 'static> ToolbarItem<M> for crate::rows::SearchEntry<M> {
    fn into_toolbar_item(self) -> View<M> {
        self.on_toolbar().into()
    }
}

impl<M: 'static> ToolbarItem<M> for crate::rows::Dropdown<M> {
    fn into_toolbar_item(self) -> View<M> {
        self.on_toolbar().into()
    }
}

impl<M> ToolbarItem<M> for crate::widgets::Entry<M> {
    fn into_toolbar_item(self) -> View<M> {
        self.into()
    }
}

impl<M> ToolbarItem<M> for crate::widgets::Label<M> {
    fn into_toolbar_item(self) -> View<M> {
        self.into()
    }
}

impl<M> ToolbarItem<M> for crate::widgets::Icon<M> {
    fn into_toolbar_item(self) -> View<M> {
        self.into()
    }
}

impl<M> ToolbarItem<M> for crate::widgets::Stack<M> {
    fn into_toolbar_item(self) -> View<M> {
        self.into()
    }
}

impl<M> ToolbarItem<M> for crate::widgets::Overlay<M> {
    fn into_toolbar_item(self) -> View<M> {
        self.into()
    }
}

impl<M> ToolbarItem<M> for crate::Avatar<M> {
    fn into_toolbar_item(self) -> View<M> {
        self.into()
    }
}

impl<M> ToolbarItem<M> for crate::widgets::Path<M> {
    fn into_toolbar_item(self) -> View<M> {
        self.into()
    }
}

impl<M: 'static> ToolbarItem<M> for crate::rows::SpinButton<M> {
    fn into_toolbar_item(self) -> View<M> {
        self.on_toolbar().into()
    }
}

fn item_of<M: Clone>(button: &View<M>) -> Option<MenuItem<M>> {
    let handlers = button.handlers.get()?;
    if handlers.opens_popover {
        return None;
    }
    let pressed = handlers.press.clone()?;
    let name = handlers
        .access
        .as_ref()
        .and_then(|access| access.name.clone())
        .or_else(|| first_label(button))?;
    Some(MenuItem::new(name, pressed).enabled(!handlers.insensitive))
}

fn first_label<M>(view: &View<M>) -> Option<String> {
    match &view.kind {
        Kind::Label(text) if !text.text.is_empty() => Some(text.text.clone()),
        Kind::Boxed(Boxed { children, .. })
        | Kind::Overlay(children)
        | Kind::Centred(children)
        | Kind::Form(_, children) => children.iter().find_map(first_label),
        Kind::Stack(stack) => stack.children.iter().find_map(first_label),
        Kind::Grid(grid) => grid.children.iter().find_map(first_label),
        Kind::Columns(columns) => columns.children.iter().find_map(first_label),
        _ => None,
    }
}

pub(super) const STACKED_BOTTOM_SPACING: f32 = 6.0;

pub(super) struct PageToolbar<M> {
    pub(super) bar: Option<View<M>>,
    pub(super) top_veil: Option<View<M>>,
    pub(super) clearance: f32,
    pub(super) stacked_bottom: bool,
    pub(super) key: String,
}

impl<M: Clone + 'static> Chrome<'_, M> {
    #[track_caller]
    fn circles(&self, buttons: &[WindowButton], backdrop: Backdrop) -> Option<View<M>> {
        let state = self.window.effective_state();
        self.window
            .shown_of(buttons)
            .next()
            .is_some()
            .then(|| window_buttons_sink(buttons, state, &self.close, backdrop))
    }

    fn as_window_handle(&self, view: impl Into<View<M>>) -> View<M> {
        let mut view = view.into().window_handle();
        view.handlers_mut().no_maximize = self.window.effective_state().no_maximize;
        view
    }

    #[track_caller]
    fn start(&self, backdrop: Backdrop) -> Option<View<M>> {
        self.circles(&self.window.layout.start, backdrop)
    }

    #[track_caller]
    fn end(&self, backdrop: Backdrop) -> Option<View<M>> {
        (!self.end_on_info)
            .then(|| self.circles(&self.window.layout.end, backdrop))
            .flatten()
    }

    #[track_caller]
    pub(super) fn info_top(&self, floating: bool, away: &Sink<M>) -> Option<View<M>> {
        let flush_inset = if self.window.floating_sidebar() {
            0.0
        } else {
            self.window.inset()
        };
        let margins = Insets {
            top: flush_inset,
            right: PANEL_SIDES + flush_inset,
            ..Insets::default()
        };
        if let Some(end) = self
            .end_on_info
            .then(|| self.circles(&self.window.layout.end, Backdrop::Flat(None)))
            .flatten()
        {
            return Some(
                self.as_window_handle(
                    crate::row![empty().expand_width(), end]
                        .margin(margins)
                        .min_size(0.0, navigation::capsule_height()),
                ),
            );
        }
        floating.then(|| {
            let close = crate::window_buttons::close_button_sink(away.clone())
                .align(Align::End, Align::Center)
                .key("info-close");
            self.as_window_handle(
                crate::row![empty().expand_width(), close]
                    .margin(margins)
                    .min_size(0.0, navigation::capsule_height()),
            )
        })
    }

    #[track_caller]
    fn menu_button(&self, page: Vec<MenuItem<M>>, shown: Option<Submenu<M>>) -> View<M> {
        let told = &self.told;
        let mut button: View<M> = icon_button("view-more-horizontal-symbolic", tr!("window-menu"))
            .on_toolbar()
            .key("menu")
            .into();
        let handlers = button.handlers_mut();
        handlers.opens_popover = true;
        if self.window.default_shortcuts.get() && !self.window.app_overrides_shortcut("F10") {
            handlers.opened_by = Some("F10".to_owned());
        }
        let about = tr!("about-name", name = &self.window.about.name);
        let mut sections: Vec<Vec<MenuItem<M>>> =
            (!page.is_empty()).then_some(page).into_iter().collect();
        sections.extend(self.menu.take());
        if self.show_window_menu {
            let (sidebar, info) = self.sidebars;
            let sidebar = sidebar.map(|shown| {
                let name = if shown {
                    tr!("hide-sidebar")
                } else {
                    tr!("show-sidebar")
                };
                MenuItem::with_sink(name, self.sidebar_toggle.clone())
            });
            let info = info.map(|shown| {
                let name = if let Some(custom) =
                    self.info_label.as_deref().filter(|text| !text.is_empty())
                {
                    custom.to_owned()
                } else if shown {
                    tr!("hide-details")
                } else {
                    tr!("show-details")
                };
                MenuItem::with_sink(name, self.info_toggle.clone())
            });
            let shortcuts = MenuItem::with_sink(
                tr!("keyboard-shortcuts"),
                told.sink(AppWindowMessage::Shortcuts),
            );
            sections.push(
                sidebar
                    .into_iter()
                    .chain(info)
                    .chain([shortcuts])
                    .chain([MenuItem::with_sink(
                        about,
                        told.sink(AppWindowMessage::About),
                    )])
                    .collect(),
            );
        }
        let footer = self.menu_footer.take();
        if !footer.is_empty() {
            sections.push(footer);
        } else if self.show_window_menu
            && let Some(quit) = &self.window.quit
        {
            sections.push(vec![MenuItem::with_sink(
                tr!("quit"),
                Sink::Run(Rc::clone(quit)),
            )]);
        }
        match shown {
            Some(shown) => button.owned_popover(
                Side::Bottom,
                submenu(shown.title, shown.back.clone(), shown.sections),
                Some(shown.back),
            ),
            None => button.owned_popover(Side::Bottom, menu(sections), None),
        }
    }

    fn has_app_menu(&self) -> bool {
        self.menu.borrow().iter().any(|section| !section.is_empty())
            || !self.menu_footer.borrow().is_empty()
    }

    #[track_caller]
    pub(super) fn panel_top(&self) -> Option<View<M>> {
        let start = self.start(Backdrop::Flat(None));
        let leading = self.leading.take();
        let title = self.panel_title.take();
        let actions = self.actions.take();
        if start.is_none() && leading.is_empty() && title.is_none() && actions.is_empty() {
            return None;
        }
        let leading = (!leading.is_empty())
            .then(|| View::from(crate::row(leading).spacing(navigation::CAPSULE_ROOM)));
        let actions = (!actions.is_empty())
            .then(|| View::from(crate::row(actions).spacing(navigation::CAPSULE_ROOM)));
        let centered = |part: View<M>| part.align(Align::Start, Align::Center);
        let top: View<M> = match title {
            Some(title) => {
                let start_lane =
                    Self::lane(vec![(start, "start"), (leading, "leading")], Align::Start);
                let middle = label(title)
                    .font(Font::HEADING)
                    .ellipsize()
                    .align(Align::Center, Align::Center)
                    .margin(Insets::x(TOOLBAR_SPACING))
                    .key("panel-title");
                let end_lane = Self::lane(vec![(actions, "actions")], Align::End);
                crate::centered_row(start_lane, middle, end_lane)
            }
            None => crate::row![
                ..start.into_iter().map(centered),
                ..leading.into_iter().map(centered),
                empty().expand_width(),
                ..actions.into_iter().map(centered),
            ]
            .spacing(TOOLBAR_SPACING)
            .into(),
        };
        let flush_inset = if self.window.floating_sidebar() {
            0.0
        } else {
            self.window.inset()
        };
        Some(
            self.as_window_handle(
                top.margin(Insets {
                    top: flush_inset,
                    right: PANEL_SIDES,
                    bottom: 0.0,
                    left: PANEL_SIDES + flush_inset,
                })
                .min_size(0.0, navigation::capsule_height()),
            )
            .key("panel-top"),
        )
    }

    #[track_caller]
    pub(super) fn narrow_list_top(&self, scrolled: bool, overflow_key: String) -> View<M> {
        let inset = self.window.inset();
        self.window.note_toolbar_key(&overflow_key);
        let scrolled_header =
            scrolled && !self.window.floating_sidebar() && self.window.page_scrolled(&overflow_key);
        let backdrop = if scrolled_header {
            Backdrop::Flat(None)
        } else {
            Backdrop::Page(None)
        };
        let start = self.start(backdrop);
        let left = if start.is_some() {
            inset + PANEL_SIDES
        } else {
            inset
        };
        let end = self.end(backdrop);
        let right = if end.is_some() {
            inset + PANEL_SIDES
        } else {
            inset
        };
        let leading = self.leading.take();
        let leading = (!leading.is_empty()).then(|| navigation::capsule(leading));
        let title = self.panel_title.take();
        let [actions, menu] =
            self.trailing(overflow_key, self.actions.take(), (Vec::new(), None), true);
        let leading_lane = Self::lane(vec![(start, "start"), (leading, "leading")], Align::Start);
        let trailing_lane = Self::lane(
            vec![(actions, "actions"), (menu, "trailing"), (end, "end")],
            Align::End,
        );
        let middle = Self::title(title, None, self.window.floating_sidebar(), None)
            .align(Align::Center, Align::Center)
            .margin(Insets::x(TOOLBAR_SPACING))
            .shrink_limit(MIDDLE_LEAST)
            .key("list-title");
        if !scrolled_header {
            return self
                .as_window_handle(
                    crate::centered_row(leading_lane, middle, trailing_lane)
                        .margin(Insets {
                            top: inset,
                            right,
                            bottom: if scrolled { 0.0 } else { inset },
                            left,
                        })
                        .min_size(0.0, navigation::capsule_height())
                        .align(Align::Fill, Align::Start),
                )
                .key("narrow-list-top");
        }
        let mut content = crate::centered_row(leading_lane, middle, trailing_lane)
            .margin(Insets {
                top: inset,
                right,
                bottom: inset,
                left,
            })
            .min_size(0.0, navigation::capsule_height());
        flatten_toolbar_glass(&mut content);
        self.as_window_handle(
            crate::overlay![scrolled_header_band(), content]
                .min_size(0.0, self.window.toolbar_height()),
        )
        .input_region()
        .align(Align::Fill, Align::Start)
        .key("narrow-list-top")
    }

    #[track_caller]
    fn lane(parts: Vec<(Option<View<M>>, &'static str)>, align: Align) -> View<M> {
        let parts = parts
            .into_iter()
            .filter_map(|(part, key)| Some(part?.key(key)));
        View::from(crate::row(parts).spacing(TOOLBAR_SPACING)).align(align, Align::Center)
    }

    fn sidebar_button(&self) -> View<M> {
        let button: View<M> = self.sidebar_toggle.clone().attach_press(
            icon_button("sidebar-show-symbolic", tr!("show-sidebar"))
                .on_toolbar()
                .into(),
        );
        navigation::capsule([button])
    }

    fn leading_buttons(back: Option<M>, extra: Vec<View<M>>) -> Vec<View<M>> {
        let mut buttons = Vec::with_capacity(extra.len() + usize::from(back.is_some()));
        if let Some(back) = back {
            buttons.push(
                icon_button("go-previous-symbolic", tr!("back"))
                    .on_toolbar()
                    .on_press(back)
                    .key("back")
                    .into(),
            );
        }
        buttons.extend(extra);
        buttons
    }

    #[track_caller]
    fn trailing(
        &self,
        title: String,
        actions: Vec<View<M>>,
        (items, submenu): (Vec<MenuItem<M>>, Option<Submenu<M>>),
        menu: bool,
    ) -> [Option<View<M>>; 2] {
        let left_out = self
            .window
            .left_out
            .borrow()
            .get(&title)
            .cloned()
            .unwrap_or_default();
        let mut moved = Vec::new();
        let count = actions.len();
        let actions: Vec<View<M>> = (actions.into_iter().enumerate())
            .map(
                |(at, action)| match menu.then(|| item_of(&action)).flatten() {
                    Some(item) => {
                        if left_out.contains(&at) {
                            moved.push(item);
                        }
                        action.overflow_priority(u32::try_from(count - 1 - at).unwrap_or(u32::MAX))
                    }
                    None => action,
                },
            )
            .collect();
        let items: Vec<MenuItem<M>> = moved.into_iter().chain(items).collect();
        let actions = (!actions.is_empty()).then(|| {
            let row = self.told.attach_overflow(
                crate::row(actions).spacing(navigation::CAPSULE_ROOM).into(),
                title,
            );
            navigation::pill(row, Insets::all(navigation::CAPSULE_ROOM)).collapse_when_empty()
        });
        let show_menu = menu
            && (self.show_window_menu
                || self.has_app_menu()
                || !items.is_empty()
                || submenu.is_some());
        let window_menu =
            show_menu.then(|| navigation::capsule([self.menu_button(items, submenu)]));
        [actions, window_menu]
    }

    #[track_caller]
    fn title(
        title: Option<String>,
        subtitle: Option<String>,
        floating: bool,
        page_bg: Option<meridian_style::Color>,
    ) -> View<M> {
        // Reserve enough room for short badges ("3 tracks", "1 of 3") beside a
        // long title while still ellipsizing long paths before the title.
        const SUBTITLE_PROTECTED: f32 = 56.0;

        let Some(title) = title else {
            return empty();
        };
        let content: View<M> = match subtitle.filter(|sub| !sub.is_empty()) {
            Some(sub) => crate::row![
                label(title)
                    .font(Font::HEADING)
                    .ellipsize()
                    .shrink_limit(f32::INFINITY)
                    .align(Align::Center, Align::Baseline),
                label("·")
                    .font(Font::SMALL)
                    .opacity(meridian_style::DIM)
                    .align(Align::Center, Align::Baseline),
                label(sub)
                    .font(Font::SMALL)
                    .opacity(meridian_style::DIM)
                    .ellipsize()
                    .shrink_limit(SUBTITLE_PROTECTED)
                    .align(Align::Center, Align::Baseline),
            ]
            .spacing(6.0)
            .align(Align::Center, Align::Center)
            .into(),
            None => label(title)
                .font(Font::HEADING)
                .ellipsize()
                .align(Align::Center, Align::Center)
                .into(),
        };
        if floating {
            return navigation::pill(content, Insets::x(TITLE_SIDES));
        }
        let size = navigation::capsule_height();
        let heading: View<M> = crate::overlay![content.margin(Insets::x(TITLE_SIDES))]
            .min_size(0.0, size)
            .max_height(size)
            .visible_height(size)
            .into();
        match page_bg {
            Some(bg) => heading.styled(move |look, style| {
                look.foreground = crate::window_buttons::contrast_ink_on(bg, style)
                    .map(crate::view::Paint::Color);
            }),
            None => heading,
        }
    }

    #[track_caller]
    fn page_middle(
        middle: Option<View<M>>,
        title: Option<String>,
        subtitle: Option<String>,
        floating: bool,
        page_bg: Option<meridian_style::Color>,
    ) -> View<M> {
        let title = Self::title(title, subtitle, floating, page_bg);
        let middle = middle.unwrap_or(title);
        // One the page keyed keeps its key, which it may focus it by.
        let middle = match middle.key {
            Some(_) => middle,
            None => middle.key("title"),
        };
        // The middle keeps the lanes' spacing from them, however short of
        // room the toolbar is.
        (middle.align(Align::Center, Align::Center))
            .margin(Insets {
                left: TOOLBAR_SPACING,
                right: TOOLBAR_SPACING,
                ..Insets::default()
            })
            .shrink_limit(MIDDLE_LEAST)
    }

    #[track_caller]
    fn drop_cramped_switcher(&self, page: &mut Page<M>, toolbar_key: &str) -> (bool, bool) {
        let has_switcher = page.toolbar_hidden != Some(true)
            && page.middle.as_ref().is_some_and(|v| v.layout.is_switcher);
        let relocate = self.window.narrow()
            || self
                .window
                .switcher_dropped
                .borrow()
                .contains_key(toolbar_key);
        let mut stacked_bottom = false;
        if has_switcher && relocate {
            let switcher = page.middle.take().expect("checked above");
            let switcher = switcher.align(Align::Center, Align::End);
            page.bottom_bar = Some(match page.bottom_bar.take() {
                Some(existing) => {
                    stacked_bottom = true;
                    let fills = super::chrome::expands_across(&existing);
                    let (existing, align_across) = if fills {
                        (existing, Align::Fill)
                    } else {
                        (existing.align(Align::Center, Align::End), Align::Center)
                    };
                    let column = crate::column![switcher, existing]
                        .spacing(STACKED_BOTTOM_SPACING)
                        .align(align_across, Align::End)
                        .key("bottom-switcher");
                    if fills {
                        column.expand_width().into()
                    } else {
                        column.into()
                    }
                }
                None => switcher.key("bottom-switcher"),
            });
        }
        (has_switcher, stacked_bottom)
    }

    #[track_caller]
    pub(super) fn page_toolbar(
        &self,
        page: &mut Page<M>,
        start: bool,
        back: Option<M>,
        menu: bool,
        shows_sidebar: bool,
    ) -> PageToolbar<M> {
        // The window's buttons are three small circles off any pill, as far
        // in as on the panel's top row.
        let inset = self.window.inset();
        let toolbar = self.window.toolbar_height();
        let toolbar_key = page_toolbar_key(page);
        self.window.note_toolbar_key(&toolbar_key);
        let (has_switcher, stacked_bottom) = self.drop_cramped_switcher(page, &toolbar_key);
        let subtitle = page.subtitle.take();
        let bar_clearance = self.window.toolbar_height_for(&toolbar_key);
        let docked_start = !start;
        let scrolled_header = (page.scrolled || page.under_toolbar)
            && !self.window.floating_sidebar()
            && self.window.page_scrolled(&toolbar_key);
        let backdrop = if scrolled_header {
            Backdrop::Flat(page.background)
        } else if page.under_toolbar {
            Backdrop::Floating
        } else {
            Backdrop::Page(page.background)
        };
        let start = start.then(|| self.start(backdrop)).flatten();
        let left = Self::edge_margin(start.is_some(), docked_start, inset);
        let end = self.end(backdrop);
        let right = Self::edge_margin(end.is_some(), self.end_on_info, inset);
        let leading = Self::leading_buttons(back, std::mem::take(&mut page.leading));
        let [actions, window_menu] = self.trailing(
            toolbar_key.clone(),
            std::mem::take(&mut page.actions),
            (std::mem::take(&mut page.menu), page.submenu.take()),
            menu,
        );
        let leading_capsule = (!leading.is_empty()).then(|| navigation::capsule(leading));
        let up = page.up.take().map(|up| navigation::capsule([up]));
        let sidebar = shows_sidebar.then(|| self.sidebar_button());
        let leading_lane = Self::lane(
            vec![
                (start, "start"),
                (sidebar, "sidebar"),
                (leading_capsule, "leading"),
                (up, "up"),
            ],
            Align::Start,
        );
        let trailing_lane = Self::lane(
            vec![
                (actions, "actions"),
                (window_menu, "trailing"),
                (end, "end"),
            ],
            Align::End,
        );
        let floating = self.window.floating_sidebar();
        let title_bg = (!floating && !scrolled_header)
            .then_some(page.background)
            .flatten();
        let middle = Self::page_middle(
            page.middle.take(),
            page.title.clone(),
            subtitle,
            floating,
            title_bg,
        );
        let mut content = crate::centered_row(leading_lane, middle, trailing_lane).margin(Insets {
            top: inset,
            right,
            bottom: inset,
            left,
        });
        if scrolled_header {
            flatten_toolbar_glass(&mut content);
        }
        if has_switcher && !self.window.narrow() {
            content = self.told.attach_middle_fit(content, toolbar_key.clone());
        }
        let mut bar = self
            .as_window_handle(
                crate::overlay![..scrolled_header.then(scrolled_header_band), content]
                    .min_size(0.0, toolbar),
            )
            .align(Align::Fill, Align::Start)
            .key("toolbar");
        if scrolled_header {
            bar = bar.input_region();
        }
        let bar = self.told.attach_toolbar_size(bar, toolbar_key.clone());
        let bar = match page.toolbar_hidden {
            None => Some(bar),
            Some(false) => Some(bar.animate(SLIDE)),
            Some(true) => None,
        };
        let floating_veil = (page.scrolled || page.under_toolbar)
            && page.toolbar_hidden != Some(true)
            && self.window.floating_sidebar()
            && self.window.page_scrolled(&toolbar_key);
        let top_veil = floating_veil.then(|| top_scroll_veil(bar_clearance));
        PageToolbar {
            bar,
            top_veil,
            clearance: bar_clearance,
            stacked_bottom,
            key: toolbar_key,
        }
    }

    fn edge_margin(has_window_buttons: bool, adjoins_docked_panel: bool, inset: f32) -> f32 {
        if has_window_buttons {
            inset + PANEL_SIDES
        } else if adjoins_docked_panel {
            inset.max(TOOLBAR_SPACING)
        } else {
            inset
        }
    }
}

pub(super) fn page_toolbar_key<M>(page: &Page<M>) -> String {
    match page.key {
        Some(key) => format!("\0key:{:016x}", key.raw()),
        None => page.title.clone().unwrap_or_default(),
    }
}

#[track_caller]
pub(super) fn top_scroll_veil<M>(height: f32) -> View<M> {
    empty()
        .min_size(0.0, height)
        .align(Align::Fill, Align::Start)
        .styled(move |look, style| {
            if crate::view::widget::material::app_glass_active(style) {
                let frost = style.glass(Tier::Bar).frost;
                look.glass = Some(
                    crate::view::Glass::frosted(frost, meridian_canvas::Contrast::None)
                        .fade(height)
                        .at_edge([true; 4]),
                );
            }
        })
        .fade_transition(Spring::QUICK)
        .hidden_from_access()
        .key("top-scroll-veil")
}

#[track_caller]
fn scrolled_header_band<M>() -> View<M> {
    let hairline = empty()
        .min_size(0.0, 1.0)
        .align(Align::Fill, Align::End)
        .styled(|look, style| {
            look.fill = Some(style.sidebar.rim.into());
        })
        .hidden_from_access()
        .key("header-hairline");
    View::from(crate::overlay![hairline].expand())
        .styled(|look, style| {
            if crate::view::widget::material::app_glass_active(style) {
                let glass = if style.app_glass() && !style.glass {
                    style.app_header_glass()
                } else {
                    style.glass(Tier::Bar)
                };
                look.glass = Some(
                    crate::view::Glass::for_tier(style, Tier::Bar)
                        .at_edge([true, true, false, true]),
                );
                look.fill = Some(glass.fill.into());
            } else {
                look.glass = None;
                look.fill = Some(style.dialog.background.into());
            }
        })
        .fade_transition(Spring::QUICK)
        .hidden_from_access()
        .key("scrolled-header-band")
}

fn flatten_toolbar_glass<M>(view: &mut View<M>) {
    if !view.styling.is_empty() {
        view.styling.push(Box::new(|_, look, style| {
            if crate::view::widget::material::app_glass_active(style)
                && look.glass.is_some_and(|glass| glass.frost > 0)
            {
                look.glass = None;
                let light = style.scheme == meridian_style::Scheme::Light;
                look.fill = Some(
                    if light {
                        [0.0, 0.0, 0.0, 0.055]
                    } else {
                        [1.0, 1.0, 1.0, 0.09]
                    }
                    .into(),
                );
                let foreground = if style.app_glass() && !style.glass {
                    style.app_header_glass().foreground
                } else {
                    style.glass(Tier::Bar).foreground
                };
                look.foreground = Some(foreground.into());
                look.border = None;
                look.box_shadow = None;
            }
        }));
    }
    if let Some(children) = view.kind.children_mut() {
        for child in children {
            flatten_toolbar_glass(child);
        }
    } else if let Kind::Scroll(scroll) = &mut view.kind {
        flatten_toolbar_glass(&mut scroll.content);
    }
}
