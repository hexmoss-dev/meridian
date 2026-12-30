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
    view::{Align, Insets, Side, Sink, View, Widget, empty, label},
    window_buttons::{Backdrop, window_buttons_sink},
};

use super::{
    AppWindowMessage, MIDDLE_LEAST, PANEL_SIDES, Page, SLIDE, TITLE_SIDES, TOOLBAR_SPACING,
    chrome::Chrome,
    page::Submenu,
    relocation::{RelocatedControls, ToolbarCapabilities, item_of, merge_relocated_bottom},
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

pub(super) const STACKED_BOTTOM_SPACING: f32 = 6.0;
const TOP_PILL_ENTER_SCALE: f32 = 0.85;

pub(super) struct PageToolbar<M> {
    pub(super) bar: Option<View<M>>,
    pub(super) clearance: f32,
    pub(super) stacked_bottom: bool,
    pub(super) key: String,
    pub(super) bottom_relocation_key: (bool, bool, bool),
    pub(super) table_header_backdrop: crate::table::HeaderBackdropMode,
}

struct PartitionedToolbar<M> {
    top_actions: Vec<View<M>>,
    top_leading: Vec<View<M>>,
    top_up: Option<View<M>>,
    caps: ToolbarCapabilities,
    stacked_bottom: bool,
    reloc_mask: (bool, bool, bool),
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
        let flush_inset = self.window.inset();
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
        if !self.global_menu_active
            && self.window.default_shortcuts.get()
            && !self.window.app_overrides_shortcut("F10")
        {
            handlers.opened_by = Some("F10".to_owned());
        }
        let about = tr!("about-name", name = &self.window.about.name);
        let mut sections: Vec<Vec<MenuItem<M>>> =
            (!page.is_empty()).then_some(page).into_iter().collect();
        sections.extend(self.menu.take());
        let folded = self.folded_menu_bar.take();
        if !folded.is_empty() {
            sections.push(folded);
        }
        let folded_app_section = self.folded_app_section.take();
        if !folded_app_section.is_empty() {
            sections.push(folded_app_section);
        }
        let folded_preferences = self.folded_preferences.take();
        if self.show_window_menu || folded_preferences.is_some() {
            let (sidebar, info) = self.sidebars;
            let sidebar = self
                .show_window_menu
                .then_some(sidebar)
                .flatten()
                .map(|shown| {
                    let name = if shown {
                        tr!("hide-sidebar")
                    } else {
                        tr!("show-sidebar")
                    };
                    MenuItem::with_sink(name, self.sidebar_toggle.clone())
                });
            let info = self
                .show_window_menu
                .then_some(info)
                .flatten()
                .map(|shown| {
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
            let built_ins = self.show_window_menu.then(|| {
                [
                    MenuItem::with_sink(
                        tr!("keyboard-shortcuts"),
                        told.sink(AppWindowMessage::Shortcuts),
                    ),
                    MenuItem::with_sink(about, told.sink(AppWindowMessage::About)),
                ]
            });
            let section: Vec<MenuItem<M>> = sidebar
                .into_iter()
                .chain(info)
                .chain(folded_preferences)
                .chain(built_ins.into_iter().flatten())
                .collect();
            if !section.is_empty() {
                sections.push(section);
            }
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
        self.has_menu_bar
            || self.menu.borrow().iter().any(|section| !section.is_empty())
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
        let flush_inset = self.window.inset();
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
    pub(super) fn narrow_list_top(
        &self,
        scrolled: bool,
        tight_bottom: bool,
        overflow_key: String,
    ) -> View<M> {
        let inset = self.window.inset();
        self.window.note_toolbar_key(&overflow_key);
        let scrolled_header = scrolled && self.window.page_scrolled(&overflow_key);
        let backdrop = Backdrop::Page(None);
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
        let (actions, actions_key, menu) =
            self.trailing(overflow_key, self.actions.take(), (Vec::new(), None), true);
        let leading_lane = Self::lane(vec![(start, "start"), (leading, "leading")], Align::Start);
        let trailing_lane = Self::lane(
            vec![(actions, actions_key), (menu, "trailing"), (end, "end")],
            Align::End,
        );
        let middle = Self::title(title, None)
            .align(Align::Center, Align::Center)
            .margin(Insets::x(TOOLBAR_SPACING))
            .shrink_limit(MIDDLE_LEAST)
            .key("list-title");
        if !scrolled {
            return self
                .as_window_handle(
                    crate::centered_row(leading_lane, middle, trailing_lane)
                        .margin(Insets {
                            top: inset,
                            right,
                            bottom: if tight_bottom { 0.0 } else { inset },
                            left,
                        })
                        .min_size(0.0, navigation::capsule_height())
                        .align(Align::Fill, Align::Start),
                )
                .key("narrow-list-top");
        }
        let content = crate::centered_row(leading_lane, middle, trailing_lane)
            .margin(Insets {
                top: inset,
                right,
                bottom: inset,
                left,
            })
            .min_size(0.0, navigation::capsule_height());
        let mut top = self
            .as_window_handle(
                crate::overlay![
                    ..scrolled_header.then(|| scrolled_header_band(None)),
                    content
                ]
                .min_size(0.0, self.window.toolbar_height()),
            )
            .align(Align::Fill, Align::Start)
            .key("narrow-list-top");
        if scrolled_header {
            top = top.input_region();
        }
        top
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
    ) -> (Option<View<M>>, &'static str, Option<View<M>>) {
        let left_out = self
            .window
            .left_out
            .borrow()
            .get(&title)
            .cloned()
            .unwrap_or_default();
        let mut moved = Vec::new();
        let mut visible_count = 0usize;
        let count = actions.len();
        let actions: Vec<View<M>> = (actions.into_iter().enumerate())
            .map(|(at, action)| {
                if let Some(item) = menu.then(|| item_of(&action)).flatten() {
                    if left_out.contains(&at) {
                        moved.push(item);
                    } else {
                        visible_count += 1;
                    }
                    action.overflow_priority(u32::try_from(count - 1 - at).unwrap_or(u32::MAX))
                } else {
                    visible_count += 1;
                    action
                }
            })
            .collect();
        let items: Vec<MenuItem<M>> = moved.into_iter().chain(items).collect();
        let all_left_out = !actions.is_empty() && visible_count == 0;
        // Distinct empty key unmounts the drawn capsule so it cannot keep a
        // stale group across collapse, while keeping the overflow row in layout
        // so widening still detects room returning.
        let actions_key = if all_left_out {
            "actions-empty"
        } else {
            "actions"
        };
        let actions = (!actions.is_empty()).then(|| {
            let row = self.told.attach_overflow(
                crate::row(actions).spacing(navigation::CAPSULE_ROOM).into(),
                title,
            );
            let pill =
                navigation::pill(row, Insets::all(navigation::CAPSULE_ROOM)).collapse_when_empty();
            if all_left_out {
                pill
            } else {
                pill.fade_scaled(Spring::QUICK, TOP_PILL_ENTER_SCALE)
            }
        });
        let show_menu = menu
            && (self.show_window_menu
                || self.has_app_menu()
                || !items.is_empty()
                || submenu.is_some());
        let window_menu =
            show_menu.then(|| navigation::capsule([self.menu_button(items, submenu)]));
        (actions, actions_key, window_menu)
    }

    #[track_caller]
    fn title(title: Option<String>, subtitle: Option<String>) -> View<M> {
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
        navigation::pill(content, Insets::x(TITLE_SIDES))
    }

    #[track_caller]
    fn page_middle(
        middle: Option<View<M>>,
        title: Option<String>,
        subtitle: Option<String>,
        has_switcher: bool,
    ) -> View<M> {
        let is_switcher = middle.as_ref().is_some_and(|view| view.layout.is_switcher);
        let has_content = middle.is_some() || title.is_some();
        if !has_content {
            return empty()
                .min_size(TOOLBAR_SPACING, 0.0)
                .align(Align::Center, Align::Center)
                .key("title");
        }
        let title = Self::title(title, subtitle);
        let middle = middle.unwrap_or(title);
        // One the page keyed keeps its key, which it may focus it by; give an
        // unkeyed view switcher a distinct key from the fallback title so top
        // relocation crossfades instead of updating in place.
        let middle = match middle.key {
            Some(_) => middle,
            None if is_switcher => middle.key("switcher"),
            None => middle.key("title"),
        };
        let middle = if is_switcher || has_switcher {
            middle.fade_scaled(Spring::QUICK, TOP_PILL_ENTER_SCALE)
        } else {
            middle
        };
        // Overflowable actions always leave for the window menu before a view
        // switcher relocates to the bottom bar.
        let shrink_limit = if is_switcher {
            f32::INFINITY
        } else {
            MIDDLE_LEAST
        };
        // The middle keeps the lanes' spacing from them, however short of
        // room the toolbar is.
        (middle.align(Align::Center, Align::Center))
            .margin(Insets {
                left: TOOLBAR_SPACING,
                right: TOOLBAR_SPACING,
                ..Insets::default()
            })
            .shrink_limit(shrink_limit)
    }

    #[track_caller]
    fn partition_relocated(
        &self,
        page: &mut Page<M>,
        toolbar_key: &str,
        has_back: bool,
        menu: bool,
    ) -> PartitionedToolbar<M> {
        let hidden = page.toolbar_hidden == Some(true);
        let has_switcher = !hidden && page.middle.as_ref().is_some_and(|v| v.layout.is_switcher);
        let has_middle_content =
            page.title.is_some() || page.middle.as_ref().is_some_and(|v| !v.layout.is_switcher);
        let raw_actions = std::mem::take(&mut page.actions);
        let overflowable: Vec<bool> = raw_actions
            .iter()
            .map(|action| menu && item_of(action).is_some())
            .collect();
        let has_popovers = !hidden && overflowable.iter().any(|&fits_menu| !fits_menu);
        let raw_leading = std::mem::take(&mut page.leading);
        let raw_up = page.up.take();
        let has_sec_leading = !hidden && (!raw_leading.is_empty() || raw_up.is_some());
        let caps = ToolbarCapabilities {
            has_switcher,
            has_popovers,
            has_sec_leading,
            has_back,
            has_middle_content,
        };
        self.window.record_toolbar_caps(toolbar_key, caps);

        let reloc = self.window.relocation_for(toolbar_key);
        let mut relocated = RelocatedControls {
            leading: Vec::new(),
            switcher: None,
            popovers: Vec::new(),
        };
        if has_switcher && reloc.switcher_needed.is_some() {
            relocated.switcher = page.middle.take();
        }
        let top_actions = if has_popovers && reloc.popovers_dropped {
            let mut kept = Vec::with_capacity(raw_actions.len());
            for (action, fits_menu) in raw_actions.into_iter().zip(overflowable) {
                if fits_menu {
                    kept.push(action);
                } else {
                    relocated.popovers.push(action);
                }
            }
            kept
        } else {
            raw_actions
        };
        let (top_leading, top_up) = if has_sec_leading && reloc.leading_dropped {
            relocated.leading.extend(raw_leading);
            if let Some(up) = raw_up {
                relocated.leading.push(up);
            }
            (Vec::new(), None)
        } else {
            (raw_leading, raw_up)
        };
        let stacked_bottom = merge_relocated_bottom(page, relocated, &self.told, toolbar_key);
        PartitionedToolbar {
            top_actions,
            top_leading,
            top_up,
            caps,
            stacked_bottom,
            reloc_mask: reloc.mask(),
        }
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

        let part = self.partition_relocated(page, &toolbar_key, back.is_some(), menu);

        let subtitle = page.subtitle.take();
        let bar_clearance = self.window.toolbar_height_for(&toolbar_key);
        let docked_start = !start;
        let (scrolled_header, table_header_backdrop) = self.resolve_header_band(page, &toolbar_key);
        let backdrop = if page.under_toolbar {
            Backdrop::Floating
        } else {
            Backdrop::Page(page.background)
        };
        let start = start.then(|| self.start(backdrop)).flatten();
        let left = Self::edge_margin(start.is_some(), docked_start, inset);
        let end = self.end(backdrop);
        let right = Self::edge_margin(end.is_some(), self.end_on_info, inset);
        let leading = Self::leading_buttons(back, part.top_leading);
        let (actions, actions_key, window_menu) = self.trailing(
            toolbar_key.clone(),
            part.top_actions,
            (std::mem::take(&mut page.menu), page.submenu.take()),
            menu,
        );
        let leading_capsule = (!leading.is_empty())
            .then(|| navigation::capsule(leading).fade_scaled(Spring::QUICK, TOP_PILL_ENTER_SCALE));
        let up = part
            .top_up
            .map(|up| navigation::capsule([up]).fade_scaled(Spring::QUICK, TOP_PILL_ENTER_SCALE));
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
                (actions, actions_key),
                (window_menu, "trailing"),
                (end, "end"),
            ],
            Align::End,
        );
        let middle = Self::page_middle(
            page.middle.take(),
            page.title.clone(),
            subtitle,
            part.caps.has_switcher,
        );
        let mut content = crate::centered_row(leading_lane, middle, trailing_lane).margin(Insets {
            top: inset,
            right,
            bottom: inset,
            left,
        });
        if part.caps.has_switcher || part.caps.has_popovers || part.caps.has_sec_leading {
            content = self.told.attach_middle_fit(content, toolbar_key.clone());
        }
        let bar = self.build_toolbar_bar(
            content,
            page.background,
            toolbar,
            scrolled_header,
            &toolbar_key,
            page.toolbar_hidden,
        );
        PageToolbar {
            bar,
            clearance: bar_clearance,
            stacked_bottom: part.stacked_bottom,
            key: toolbar_key,
            bottom_relocation_key: part.reloc_mask,
            table_header_backdrop,
        }
    }

    fn resolve_header_band(
        &self,
        page: &Page<M>,
        toolbar_key: &str,
    ) -> (bool, crate::table::HeaderBackdropMode) {
        use crate::table::HeaderBackdropMode;
        let state = self.window.page_scroll_state(toolbar_key);
        if let Some(past_top) = page.scrolled_past_top {
            let table_owns = page.under_toolbar
                && (state.has_table_band || crate::table::has_table_header_band(&page.content));
            return (
                past_top && !table_owns,
                if past_top && table_owns {
                    HeaderBackdropMode::Full
                } else {
                    HeaderBackdropMode::Hidden
                },
            );
        }
        if !page.scrolled && !page.under_toolbar {
            return (false, HeaderBackdropMode::Hidden);
        }
        let table_band = page.under_toolbar && state.table_band;
        let mode = match (state.plain, table_band) {
            (_, false) => HeaderBackdropMode::Hidden,
            (false, true) => HeaderBackdropMode::Full,
            (true, true) => HeaderBackdropMode::BelowToolbar,
        };
        (state.plain, mode)
    }

    #[track_caller]
    fn build_toolbar_bar(
        &self,
        content: View<M>,
        page_background: Option<meridian_style::Color>,
        toolbar: f32,
        scrolled_header: bool,
        toolbar_key: &str,
        toolbar_hidden: Option<bool>,
    ) -> Option<View<M>> {
        let mut bar = self
            .as_window_handle(
                crate::overlay![
                    ..scrolled_header.then(|| scrolled_header_band(page_background)),
                    content
                ]
                .min_size(0.0, toolbar),
            )
            .align(Align::Fill, Align::Start)
            .key("toolbar");
        if scrolled_header {
            bar = bar.input_region();
        }
        let bar = self.told.attach_toolbar_size(bar, toolbar_key.to_owned());
        match toolbar_hidden {
            None => Some(bar),
            Some(false) => Some(bar.animate(SLIDE)),
            Some(true) => None,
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

pub(crate) const HEADER_BAND_FADE: Spring = Spring::SWIFT;

#[track_caller]
fn scrolled_header_band<M>(background: Option<meridian_style::Color>) -> View<M> {
    header_band_backdrop(background, "scrolled-header-band", "header-hairline", false)
}

#[track_caller]
pub(crate) fn header_band_backdrop<M>(
    background: Option<meridian_style::Color>,
    band_key: &'static str,
    hairline_key: &'static str,
    across_remount: bool,
) -> View<M> {
    let hairline = empty()
        .min_size(0.0, 1.0)
        .align(Align::Fill, Align::End)
        .styled(move |look, style| {
            let rim = background
                .and_then(|bg| crate::window_buttons::contrast_ink_on(bg, style))
                .map_or(style.sidebar.rim, |ink| {
                    meridian_style::alpha(ink, meridian_style::LINE)
                });
            look.fill = Some(rim.into());
        })
        .hidden_from_access()
        .key(hairline_key);
    let mut band = View::from(crate::overlay![hairline].expand())
        .styled(move |look, style| {
            if crate::view::widget::material::app_glass_active(style) {
                let glass = if style.app_glass() && !style.glass {
                    style.app_header_glass()
                } else {
                    style.glass(Tier::Bar)
                };
                look.glass = Some(
                    crate::view::Glass::frosted(glass.frost, meridian_canvas::Contrast::None)
                        .at_edge([true; 4]),
                );
                let fill =
                    background.map_or(glass.fill, |bg| meridian_style::alpha(bg, glass.fill[3]));
                look.fill = Some(fill.into());
            } else {
                look.glass = None;
                look.fill = Some(background.unwrap_or(style.dialog.background).into());
            }
        })
        .fade_transition(HEADER_BAND_FADE)
        .hidden_from_access()
        .key(band_key);
    band.look_mut().fade_reversible = true;
    band.look_mut().fade_across_remount = across_remount;
    band
}
