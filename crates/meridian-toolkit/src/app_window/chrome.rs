use std::{cell::RefCell, rc::Rc};

use meridian_motion::Spring;
use meridian_style::Tier;

use crate::{
    WidgetAccess, WidgetInput, WidgetLayout, WidgetLook, WidgetMotion, controls,
    dialog::scrim_sink,
    menu::MenuItem,
    navigation, paint,
    view::{Align, Axis, Finger, Insets, Keysym, Sink, View, Widget, empty, scroll},
};

use super::{
    AppWindow, Dispatch, INFO_KEY, PANEL_TOP, Page, SIDEBAR_KEY, SLIDE, SWIPE_EDGE, SWIPE_FAR,
};

type ClearSearch<M> = Rc<dyn Fn(&str) -> M>;

pub(super) struct Chrome<'a, M> {
    pub(super) window: &'a AppWindow,
    pub(super) told: Dispatch<M>,
    pub(super) close: Sink<M>,
    pub(super) sidebar_toggle: Sink<M>,
    pub(super) sidebar_away: Sink<M>,
    pub(super) info_toggle: Sink<M>,
    pub(super) menu: RefCell<Vec<Vec<MenuItem<M>>>>,
    pub(super) menu_footer: RefCell<Vec<MenuItem<M>>>,
    pub(super) leading: RefCell<Vec<View<M>>>,
    pub(super) panel_title: RefCell<Option<String>>,
    pub(super) sidebar_search: RefCell<Option<View<M>>>,
    pub(super) actions: RefCell<Vec<View<M>>>,
    pub(super) end_on_info: bool,
    pub(super) sidebars: (Option<bool>, Option<bool>),
    pub(super) info_label: Option<String>,
    pub(super) show_window_menu: bool,
}

pub(super) fn crossfade_keyed_page<M>(
    view: View<M>,
    page_key: Option<crate::view::Key>,
    stack_key: &'static str,
) -> View<M> {
    match page_key {
        Some(key) => crate::stack(key, [view.key(key)])
            .crossfade(Spring::QUICK)
            .key(stack_key)
            .into(),
        None => view,
    }
}

#[derive(Clone, Copy)]
enum PageMode {
    Primary,
    StackedTop,
    StackedBuried,
}

impl PageMode {
    fn binds_back_shortcuts(self) -> bool {
        matches!(self, Self::Primary)
    }

    fn is_active(self) -> bool {
        !matches!(self, Self::StackedBuried)
    }
}

impl<M: Clone + 'static> Chrome<'_, M> {
    #[track_caller]
    pub(super) fn page(
        &self,
        page: Page<M>,
        start: bool,
        back: Option<M>,
        menu: bool,
        shows_sidebar: bool,
    ) -> View<M> {
        self.page_in_mode(page, start, back, PageMode::Primary, menu, shows_sidebar)
    }

    #[track_caller]
    fn resolve_bottom_overlay(
        &self,
        page: &mut Page<M>,
        stacked_bottom: bool,
        active: bool,
    ) -> (Option<View<M>>, f32, bool) {
        let bottom_inset = self.window.bottom_bar_inset();
        if let Some(pill) = page.pill.take() {
            let below = navigation::PILL + navigation::PILL_BOTTOM;
            if active {
                let toast_clearance = below + bottom_inset;
                self.window
                    .bottom_clearance
                    .set(self.window.bottom_clearance.get().max(toast_clearance));
            }
            return (Some(pill), below, false);
        }
        let Some(bottom_bar) = page.bottom_bar.take() else {
            return (None, 0.0, false);
        };
        let bar_height = if stacked_bottom {
            2.0 * navigation::capsule_height() + super::toolbar::STACKED_BOTTOM_SPACING
        } else {
            navigation::capsule_height()
        };
        let clearance = bar_height + 2.0 * bottom_inset;
        if active {
            self.window
                .bottom_clearance
                .set(self.window.bottom_clearance.get().max(clearance));
        }
        (
            Some(floating_bottom_bar(bottom_bar, bottom_inset)),
            clearance,
            true,
        )
    }

    #[track_caller]
    fn page_in_mode(
        &self,
        mut page: Page<M>,
        start: bool,
        back: Option<M>,
        mode: PageMode,
        menu: bool,
        shows_sidebar: bool,
    ) -> View<M> {
        let back = page.back.take().or(back);
        let toolbar = self.page_toolbar(&mut page, start, back.clone(), menu, shows_sidebar);
        let (bottom_overlay, below, bottom_fade) =
            self.resolve_bottom_overlay(&mut page, toolbar.stacked_bottom, mode.is_active());
        let background = page
            .background
            .map_or(paint::WINDOW, crate::view::Paint::Color);
        let shown = if !page.scrolled && !page.under_toolbar && page.toolbar_hidden.is_none() {
            let bar = toolbar.bar.expect("static visible toolbar");
            Self::static_page_body(page, bar, bottom_overlay, below, background)
        } else {
            self.overlay_page_body(
                page,
                toolbar.bar,
                toolbar.clearance,
                toolbar.key,
                bottom_overlay,
                below,
                bottom_fade,
                background,
            )
        };
        match back.filter(|_| mode.binds_back_shortcuts()) {
            Some(back) => shown
                .shortcut("Escape", back.clone())
                .shortcut("<Alt>Left", back),
            None => shown,
        }
    }

    #[track_caller]
    fn static_page_body(
        page: Page<M>,
        bar: View<M>,
        bottom_overlay: Option<View<M>>,
        below: f32,
        background: crate::view::Paint,
    ) -> View<M> {
        let content = match page.placed {
            Some(placed) => page.content.on_placed(move |at| placed(at)),
            None => page.content,
        };
        let stacked =
            add_vertical_margin(Self::stack_with_pinned(page.pinned, content), 0.0, below);
        let below_bar: View<M> = match page.sticky_overlay {
            Some(sticky) => {
                crate::overlay![stacked.expand(), sticky.align(Align::Fill, Align::Start)].into()
            }
            None => stacked,
        };
        crate::overlay![
            crate::column![bar, below_bar.expand()].expand(),
            ..bottom_overlay
        ]
        .expand()
        .clip()
        .background(background)
        .into()
    }

    #[track_caller]
    #[expect(
        clippy::too_many_arguments,
        reason = "internal page composition helper passing resolved chrome parts"
    )]
    fn overlay_page_body(
        &self,
        page: Page<M>,
        bar: Option<View<M>>,
        bar_clearance: f32,
        toolbar_key: String,
        bottom_overlay: Option<View<M>>,
        below: f32,
        bottom_bar_end: bool,
        background: crate::view::Paint,
    ) -> View<M> {
        let bottom_corner = if self.end_on_info {
            crate::view::CornerClearance::None
        } else {
            crate::view::CornerClearance::Scaled(meridian_style::WINDOW_RADIUS)
        };
        let placed = |view: View<M>| match page.placed {
            Some(placed) => view.on_placed(move |at| placed(at)),
            None => view,
        };
        let top_clearance = if page.toolbar_hidden == Some(true) {
            0.0
        } else {
            bar_clearance
        };
        let sticky_over = page.sticky_overlay.map(|sticky| {
            add_vertical_margin(sticky.align(Align::Fill, Align::Start), top_clearance, 0.0)
        });
        let (body, pinned_over) = if page.scrolled {
            let content = placed(self.scrolled(
                page.content,
                page.title,
                toolbar_key,
                bar_clearance,
                below,
                bottom_bar_end,
                bottom_corner,
                page.pinned,
            ));
            (content, sticky_over)
        } else if page.under_toolbar {
            let pinned_view = page
                .pinned
                .map(|pinned| add_vertical_margin(align_pinned(pinned), top_clearance, 0.0));
            let pinned = match (pinned_view, sticky_over) {
                (Some(p), Some(s)) => Some(crate::overlay![p, s].into()),
                (p, s) => p.or(s),
            };
            let body = self.told.attach_scrolled_past_top(
                crate::overlay![placed(page.content)]
                    .expand()
                    .key("under-toolbar-body")
                    .into(),
                toolbar_key,
            );
            (body, pinned)
        } else {
            let stacked = Self::stack_with_pinned(page.pinned, placed(page.content));
            (
                add_vertical_margin(stacked, top_clearance, below),
                sticky_over,
            )
        };
        crate::overlay![body.expand(), ..pinned_over, ..bar, ..bottom_overlay]
            .expand()
            .clip()
            .background(background)
            .into()
    }

    #[track_caller]
    fn compose_sidebar_search(
        &self,
        mut content: View<M>,
        search: View<M>,
        top_inset: f32,
        on_sidebar: bool,
    ) -> View<M> {
        let side_inset = self.window.inset().max(crate::preferences::SIDEBAR_SIDES);
        let fade_height = top_inset + navigation::capsule_height();
        let clearance = fade_height + super::TOOLBAR_SPACING;
        self.window.note_toolbar_key(SIDEBAR_SEARCH_SCROLL_KEY);
        content = apply_sidebar_search_clearance(content, clearance);
        let body = self.told.attach_scrolled_past_top(
            crate::overlay![content.expand()]
                .expand()
                .key("sidebar-search-body")
                .into(),
            SIDEBAR_SEARCH_SCROLL_KEY.to_owned(),
        );
        let fade = self
            .window
            .page_scrolled(SIDEBAR_SEARCH_SCROLL_KEY)
            .then(|| sidebar_search_fade(top_inset, fade_height, on_sidebar));
        let pill = sidebar_search_pill(search)
            .align(Align::Fill, Align::Start)
            .margin(Insets {
                top: top_inset,
                right: side_inset,
                bottom: 0.0,
                left: side_inset,
            });
        crate::overlay![body, ..fade, pill]
            .expand()
            .key("sidebar-search-area")
            .into()
    }

    #[track_caller]
    fn panel_of(
        &self,
        top: Option<View<M>>,
        mut content: View<M>,
        search: Option<View<M>>,
        floating: bool,
        start: bool,
    ) -> View<M> {
        let window_inset = self.window.inset();
        let scroll_corner = if start {
            crate::view::CornerClearance::None
        } else {
            crate::view::CornerClearance::Scaled(meridian_style::WINDOW_RADIUS)
        };
        clear_panel_scroll_corners(
            &mut content,
            top.is_none() && search.is_none(),
            true,
            scroll_corner,
        );
        let content = if let Some(search) = search {
            let top_inset = if top.is_some() {
                super::TOOLBAR_SPACING
            } else {
                window_inset
            };
            self.compose_sidebar_search(content, search, top_inset, true)
        } else if top.is_some() {
            content
        } else {
            apply_panel_top_pad(content, PANEL_TOP + window_inset)
        };
        build_panel_box(top, content, floating, start)
            .styled(move |look, style| style_panel(look, style, floating, start))
            .input_region()
            .align(Align::Fill, Align::Fill)
    }

    fn attach_floating_sidebar_controls(
        &self,
        panel: View<M>,
        away: &Sink<M>,
        clear_search: Option<ClearSearch<M>>,
    ) -> View<M> {
        let panel = match clear_search {
            Some(clear_input) => panel.on_key(move |keystroke| {
                let plain = !keystroke.modifiers.control
                    && !keystroke.modifiers.alt
                    && !keystroke.modifiers.logo
                    && !keystroke.modifiers.shift;
                (keystroke.pressed && keystroke.keysym == Keysym::Escape && plain)
                    .then(|| clear_input(""))
            }),
            None => panel,
        };
        let panel = away.clone().attach_shortcut(panel, "Escape");
        let panel = away.clone().attach_shortcut(panel, SIDEBAR_KEY);
        let panel = if self.sidebars.1.is_some() {
            self.info_toggle.clone().attach_shortcut(panel, INFO_KEY)
        } else {
            panel
        };
        away.clone()
            .attach_swipe(panel, None, |drag| {
                drag.finger != Finger::Pointer && drag.dx <= -SWIPE_FAR
            })
            .modal()
    }

    #[track_caller]
    pub(super) fn with_sidebar(
        &self,
        sidebar: View<M>,
        page: Page<M>,
        width: f32,
        left_room: f32,
        narrow: bool,
        out: bool,
    ) -> View<M> {
        let docked = left_room > 0.0;
        let away = self.sidebar_away.clone();
        let top = self.panel_top();
        let search = self.sidebar_search.take();
        let clear_search = out
            .then(|| search.as_ref().and_then(sidebar_search_clear))
            .flatten();
        let rows = if narrow {
            away.clone().attach_picked(sidebar)
        } else {
            sidebar
        };
        let panel = self.panel_of(top, rows, search, narrow, true);
        let panel = slid(panel, docked || out, -width);
        let panel = if out {
            self.attach_floating_sidebar_controls(panel, &away, clear_search)
        } else {
            panel
        };
        let page_key = page.key;
        let page = self.page(page, !docked, None, true, narrow);
        let page = crossfade_keyed_page(page, page_key, "sidebar-page-stack");
        let page = if narrow && !out {
            self.sidebar_toggle
                .clone()
                .attach_swipe(page, Some(SWIPE_EDGE), |drag| {
                    drag.finger != Finger::Pointer && drag.dx >= SWIPE_FAR
                })
        } else {
            page
        };
        let (sb_min, sb_max) = self.window.sidebar_bounds_resolved();
        crate::view::side_panel(
            crate::tree::SidePanel {
                share: super::SIDEBAR_SHARE,
                min_width: sb_min,
                max_width: sb_max,
                floating_gap: super::state::MIN_SCRIM_GAP,
                start: true,
                docked,
                shown: docked || out,
            },
            vec![
                crate::overlay![page].key("page").into(),
                faded_shade(out, away).key("shade"),
                panel.key("sidebar"),
            ],
        )
    }

    #[track_caller]
    fn narrow_list_page(
        &self,
        list: View<M>,
        search: Option<View<M>>,
        has_detail: bool,
        detail: Option<View<M>>,
        back: M,
    ) -> View<M> {
        let overflow_key = format!(
            "\0list:{}",
            self.panel_title.borrow().as_deref().unwrap_or_default()
        );
        let first: View<M> = if let Some(search) = search {
            let top_bar = self.narrow_list_top(false, true, overflow_key);
            let body = self.compose_sidebar_search(list, search, super::TOOLBAR_SPACING, false);
            crate::column![top_bar, body]
                .background(paint::WINDOW)
                .key("list")
                .into()
        } else {
            let mut list = list;
            let scrolled = apply_narrow_list_scroll(
                &mut list,
                self.window.toolbar_height(),
                &self.told,
                overflow_key.clone(),
            );
            let top_bar = self.narrow_list_top(scrolled, scrolled, overflow_key);
            if scrolled {
                crate::overlay![list.expand(), top_bar]
                    .background(paint::WINDOW)
                    .key("list")
                    .into()
            } else {
                crate::column![top_bar, list.expand()]
                    .background(paint::WINDOW)
                    .key("list")
                    .into()
            }
        };
        let first = if has_detail {
            first.enabled(false).hidden_from_access()
        } else {
            first
        };
        let mut pages = vec![first];
        if let Some(detail) = detail {
            pages.push(detail);
        }
        let shown = usize::from(has_detail);
        crate::carousel(Axis::Across, pages)
            .page(shown)
            .on_page_changed(move |_| back.clone())
            .into()
    }

    #[track_caller]
    pub(super) fn with_list(
        &self,
        list: View<M>,
        page: Option<Page<M>>,
        back: M,
        narrow: bool,
        width: f32,
        left_room: f32,
    ) -> View<M> {
        let docked = !narrow && left_room > 0.0;
        let search = self.sidebar_search.take();
        let (base, panel_content, panel_search, top) = if narrow {
            let has_detail = page.is_some();
            // Build the visible detail page before the off-screen list header
            // so the visible page receives `menu` and `menu_footer`.
            let detail = page.map(|page| {
                self.page(page, true, Some(back.clone()), true, false)
                    .key("detail")
            });
            let carousel = self.narrow_list_page(list, search, has_detail, detail, back);
            (carousel, empty(), None, None)
        } else {
            let top = self.panel_top();
            let detail = page.unwrap_or_else(|| Page::new(empty()));
            let page_key = detail.key;
            let detail = self.page(detail, !docked, None, true, false);
            let detail = crossfade_keyed_page(detail, page_key, "detail-stack");
            (detail, list, search, top)
        };
        let panel = self.panel_of(top, panel_content, panel_search, false, true);
        let panel = slid(panel, docked, -width);
        let (list_min, list_max) = self.window.list_bounds_resolved();
        crate::view::side_panel(
            crate::tree::SidePanel {
                share: super::LIST_SHARE,
                min_width: list_min,
                max_width: list_max,
                floating_gap: super::state::MIN_SCRIM_GAP,
                start: true,
                docked,
                shown: docked,
            },
            vec![
                crate::overlay![base].key("page").into(),
                panel.key("list-panel"),
            ],
        )
    }

    #[track_caller]
    pub(super) fn with_pages(&self, pages: Vec<Page<M>>, back: &Rc<dyn Fn(usize) -> M>) -> View<M> {
        if pages.is_empty() {
            return self.page(Page::new(empty()), true, None, true, false);
        }
        let top = pages.len().saturating_sub(1);
        // Build from top down so the visible page claims `menu` and `menu_footer`.
        let mut views: Vec<View<M>> = pages
            .into_iter()
            .enumerate()
            .rev()
            .map(|(at, page)| {
                let mode = if at == top {
                    PageMode::StackedTop
                } else {
                    PageMode::StackedBuried
                };
                let view = self
                    .page_in_mode(page, true, (at > 0).then(|| back(at)), mode, true, false)
                    .key(("page", at));
                if at < top {
                    view.enabled(false).hidden_from_access()
                } else {
                    view
                }
            })
            .collect();
        views.reverse();
        let turned = Rc::clone(back);
        let shown = crate::carousel(Axis::Across, views)
            .page(top)
            .on_page_changed(move |at| turned(at + 1));
        if top == 0 {
            return shown.into();
        }
        shown
            .shortcut("Escape", back(top))
            .shortcut("<Alt>Left", back(top))
            .into()
    }

    #[track_caller]
    pub(super) fn info_sidebar(
        &self,
        info: View<M>,
        width: f32,
        docked: bool,
        shown: bool,
        out: bool,
        away: Sink<M>,
    ) -> [View<M>; 2] {
        let panel = self.panel_of(self.info_top(!docked, &away), info, None, !docked, false);
        let panel = slid(panel, shown, width);
        let panel = if shown {
            panel.slide_fade_transition(SLIDE, width, 0.0)
        } else {
            panel
        };
        let panel = if out {
            let panel = away.clone().attach_shortcut(panel, "Escape");
            let panel = away.clone().attach_shortcut(panel, INFO_KEY);
            let panel = if self.sidebars.0.is_some() {
                self.sidebar_toggle
                    .clone()
                    .attach_shortcut(panel, SIDEBAR_KEY)
            } else {
                panel
            };
            panel.modal()
        } else {
            panel
        };
        [faded_shade(out, away).key("info shade"), panel.key("info")]
    }

    #[track_caller]
    fn stack_with_pinned(pinned: Option<View<M>>, content: View<M>) -> View<M> {
        let pinned = pinned.map(|view| {
            let view = align_pinned(view);
            if view.key.is_some() {
                view
            } else {
                view.key("page-pinned")
            }
        });
        // Keep the column wrapper when pinned is absent so toggling a pinned bar does not remount content.
        crate::column![..pinned, content.expand()].into()
    }

    #[track_caller]
    #[expect(
        clippy::too_many_arguments,
        reason = "internal page scroll composition helper"
    )]
    fn scrolled(
        &self,
        content: View<M>,
        title: Option<String>,
        toolbar_key: String,
        toolbar: f32,
        below: f32,
        bottom_bar_end: bool,
        bottom_corner: crate::view::CornerClearance,
        pinned: Option<View<M>>,
    ) -> View<M> {
        let column = crate::column![content]
            .margin(Insets {
                top: toolbar,
                bottom: below,
                ..Insets::default()
            })
            .key("scroll-content");
        let end_clearance = if bottom_bar_end {
            (below, crate::view::CornerClearance::None)
        } else {
            (0.0, bottom_corner)
        };
        // Its bar, and what is sticky in it, keep clear of the toolbar; its
        // bar keeps clear of the window's corner too.
        let mut view = View::from(scroll(Axis::Down, column).key(("page", title)))
            .bar_ends_with_corners((toolbar, crate::view::CornerClearance::None), end_clearance)
            .covered(toolbar)
            .under_glass_header();
        if below > 0.0 {
            view = view.covered_bottom(below);
        }
        let view = self.told.attach_scrolled_past_top(view, toolbar_key);
        match pinned {
            Some(header) => view.pinned_header(align_pinned(header)),
            None => view,
        }
    }
}

pub(super) fn expands_across<M>(view: &View<M>) -> bool {
    if view.layout.fixed_width || view.layout.most[0].is_some() || view.layout.clamp.is_some() {
        return false;
    }
    match view.layout.expand[0] {
        Some(expands) => expands,
        None => match &view.kind {
            crate::view::Kind::Scroll(scroll) => expands_across(&scroll.content),
            kind => kind
                .children()
                .is_some_and(|children| children.iter().any(expands_across)),
        },
    }
}

fn floating_bottom_bar<M>(mut view: View<M>, bottom_inset: f32) -> View<M> {
    if view.key.is_none() {
        view = view.key("bottom-bar");
    }
    let horizontal = if expands_across(&view) {
        Align::Fill
    } else {
        Align::Center
    };
    view.layout.align = [horizontal, Align::End];
    if let Some(alt) = &mut view.alternate {
        alt.layout.align = [horizontal, Align::End];
    }
    view.margin(Insets {
        top: 0.0,
        right: super::TOOLBAR_SPACING,
        bottom: bottom_inset,
        left: super::TOOLBAR_SPACING,
    })
    .slide_fade_transition(meridian_motion::Spring::SWIFT, 0.0, 16.0)
}

fn align_pinned<M>(mut view: View<M>) -> View<M> {
    view.layout.align[1] = Align::Start;
    if let Some(alt) = &mut view.alternate {
        alt.layout.align[1] = Align::Start;
    }
    view
}

fn apply_narrow_list_scroll<M: 'static>(
    view: &mut View<M>,
    clearance: f32,
    told: &Dispatch<M>,
    overflow_key: String,
) -> bool {
    let crate::view::Kind::Scroll(scroll) = &mut view.kind else {
        return false;
    };
    if scroll.axis != Axis::Down {
        return false;
    }
    scroll.covered = scroll.covered.max(clearance);
    scroll.glass_header = true;
    scroll.bar_ends.start = scroll.bar_ends.start.max(clearance);
    scroll.bar_ends.start_corner = crate::view::CornerClearance::None;
    scroll.content.layout.margin.top += clearance;
    if let Some(alt) = &mut scroll.content.alternate {
        alt.layout.margin.top += clearance;
    }
    let taken = std::mem::replace(view, empty());
    *view = told.attach_scrolled_past_top(taken, overflow_key);
    true
}

fn is_flush_panel_wrapper<M>(view: &View<M>) -> bool {
    view.layout.margin.top == 0.0
        && view.look.fill.is_none()
        && view.look.border.is_none()
        && view.look.glass.is_none()
        && view.look.box_shadow.is_none()
        && view.styling.is_empty()
}

fn pad_top_scroll<M: 'static>(view: &mut View<M>, top_pad: f32) -> bool {
    if view.layout.margin.top != 0.0 {
        return false;
    }
    if let crate::view::Kind::Scroll(scroll) = &mut view.kind {
        if scroll.axis != Axis::Down {
            return false;
        }
        scroll.content.layout.margin.top += top_pad;
        if let Some(alt) = &mut scroll.content.alternate {
            alt.layout.margin.top += top_pad;
        }
        return true;
    }
    if !is_flush_panel_wrapper(view) {
        return false;
    }
    if view.wrap_kept(top_pad.to_bits(), |made, &bits| {
        apply_panel_top_pad(made, f32::from_bits(bits))
    }) || view.wrap_styled(top_pad, |made, &pad| apply_panel_top_pad(made, pad))
    {
        return true;
    }
    match &mut view.kind {
        crate::view::Kind::Overlay(children) => {
            let mut padded = false;
            for child in children {
                padded |= pad_top_scroll(child, top_pad);
            }
            padded
        }
        crate::view::Kind::Boxed(boxed) if boxed.axis == Axis::Down => boxed
            .children
            .first_mut()
            .is_some_and(|first| pad_top_scroll(first, top_pad)),
        _ => false,
    }
}

fn apply_panel_top_pad<M: 'static>(mut content: View<M>, top_pad: f32) -> View<M> {
    if pad_top_scroll(&mut content, top_pad) {
        content
    } else {
        add_vertical_margin(content, top_pad, 0.0)
    }
}

fn add_vertical_margin<M>(mut view: View<M>, top: f32, bottom: f32) -> View<M> {
    view.layout.margin.top += top;
    view.layout.margin.bottom += bottom;
    if let Some(alt) = &mut view.alternate {
        alt.layout.margin.top += top;
        alt.layout.margin.bottom += bottom;
    }
    view
}

#[derive(Clone, Copy, PartialEq)]
struct PanelCornerClearance {
    at_top: bool,
    at_bottom: bool,
    corner: crate::view::CornerClearance,
}

fn clear_panel_scroll_corners<M: 'static>(
    view: &mut View<M>,
    at_top: bool,
    at_bottom: bool,
    corner: crate::view::CornerClearance,
) {
    let spec = PanelCornerClearance {
        at_top,
        at_bottom,
        corner,
    };
    if view.wrap_kept(spec, |mut made, spec| {
        clear_panel_scroll_corners(&mut made, spec.at_top, spec.at_bottom, spec.corner);
        made
    }) || view.wrap_styled(spec, |mut made, spec| {
        clear_panel_scroll_corners(&mut made, spec.at_top, spec.at_bottom, spec.corner);
        made
    }) {
        return;
    }
    let is_panel_managed = |corner| {
        matches!(corner, crate::view::CornerClearance::Panel)
            || matches!(
                corner,
                crate::view::CornerClearance::Scaled(base)
                    if (base - crate::tree::BAR_ENDS).abs() < 1e-4
            )
    };
    match &mut view.kind {
        crate::view::Kind::Scroll(scroll) if scroll.axis == Axis::Down => {
            if is_panel_managed(scroll.bar_ends.start_corner) {
                scroll.bar_ends.start_corner = if at_top {
                    corner
                } else {
                    crate::view::CornerClearance::None
                };
            }
            if at_bottom && is_panel_managed(scroll.bar_ends.end_corner) {
                scroll.bar_ends.end_corner = corner;
            }
        }
        crate::view::Kind::Overlay(children) => {
            for child in children {
                clear_panel_scroll_corners(child, at_top, at_bottom, corner);
            }
        }
        crate::view::Kind::Boxed(boxed) if boxed.axis == Axis::Down => {
            let len = boxed.children.len();
            if let Some(first) = boxed.children.first_mut() {
                clear_panel_scroll_corners(first, at_top, at_bottom && len == 1, corner);
            }
            if len > 1
                && let Some(last) = boxed.children.last_mut()
            {
                clear_panel_scroll_corners(last, false, at_bottom, corner);
            }
        }
        _ => {}
    }
}

const SIDEBAR_SEARCH_SCROLL_KEY: &str = "\0sidebar-search";
// Top alpha of the soft scroll fade behind the sidebar search pill with app
// glass enabled: stays translucent so the gradient remains a backdrop-band
// slice coalescing with the search pill while hiding text slivers above it.
const SIDEBAR_SEARCH_FADE_GLASS_ALPHA: f32 = 0.94;

fn sidebar_search_clear<M>(view: &View<M>) -> Option<crate::view::Edited<M>> {
    if let crate::view::Kind::Entry(field) = &view.kind {
        return (!field.text.as_str().is_empty())
            .then(|| view.handlers.get()?.input.as_ref().map(Rc::clone))
            .flatten();
    }
    if let Some(children) = view.kind.children() {
        return children.iter().find_map(sidebar_search_clear);
    }
    match &view.kind {
        crate::view::Kind::Scroll(scroll) => sidebar_search_clear(&scroll.content),
        crate::view::Kind::Marquee(child, _) => sidebar_search_clear(child),
        _ => None,
    }
}

fn strip_search_surface<M>(view: &mut View<M>) {
    if let Some(look) = view.look.get_mut() {
        controls::strip_glass_surface(look);
    }
    view.styling
        .push(Box::new(|_, look, _| controls::strip_glass_surface(look)));
    view.layout.least[1] = 0.0;
}

#[track_caller]
fn sidebar_search_pill<M>(mut search: View<M>) -> View<M> {
    let room = if matches!(search.kind, crate::view::Kind::Entry(_)) {
        Insets::x(super::TITLE_SIDES)
    } else {
        Insets::default()
    };
    strip_search_surface(&mut search);
    navigation::pill(
        search.expand_width().align(Align::Fill, Align::Center),
        room,
    )
    .expand_width()
    .focus_within()
    .input_region()
    .key("sidebar-search")
}

fn apply_sidebar_search_clearance<M: 'static>(mut view: View<M>, clearance: f32) -> View<M> {
    if prepare_sidebar_search_scroll(&mut view, clearance) {
        view
    } else {
        add_vertical_margin(view, clearance, 0.0)
    }
}

fn prepare_sidebar_search_scroll<M: 'static>(view: &mut View<M>, clearance: f32) -> bool {
    if view.wrap_kept(clearance.to_bits(), |made, &bits| {
        apply_sidebar_search_clearance(made, f32::from_bits(bits))
    }) || view.wrap_styled(clearance, |made, &pad| {
        apply_sidebar_search_clearance(made, pad)
    }) {
        return true;
    }
    match &mut view.kind {
        crate::view::Kind::Scroll(scroll) if scroll.axis == Axis::Down => {
            scroll.covered = scroll.covered.max(clearance);
            scroll.full_bleed_top = true;
            scroll.bar_ends.start = scroll.bar_ends.start.max(clearance);
            scroll.bar_ends.start_corner = crate::view::CornerClearance::None;
            scroll.content.layout.margin.top += clearance;
            if let Some(alt) = &mut scroll.content.alternate {
                alt.layout.margin.top += clearance;
            }
            true
        }
        crate::view::Kind::Overlay(children) => {
            let mut found = false;
            for child in children {
                found |= prepare_sidebar_search_scroll(child, clearance);
            }
            found
        }
        crate::view::Kind::Boxed(boxed) if boxed.axis == Axis::Down => boxed
            .children
            .first_mut()
            .is_some_and(|first| prepare_sidebar_search_scroll(first, clearance)),
        _ => false,
    }
}

#[track_caller]
fn sidebar_search_fade<M: 'static>(top_inset: f32, fade_height: f32, on_sidebar: bool) -> View<M> {
    let cap_height = top_inset.max(0.0);
    let grad_height = (fade_height - cap_height).max(0.0);
    crate::view::with_style(move |style| -> View<M> {
        let ground = if on_sidebar {
            style.sidebar.background
        } else {
            style.dialog.background
        };
        let bottom = meridian_style::alpha(ground, 0.0);
        if crate::view::widget::material::app_glass_active(style) {
            let frost = style.glass(Tier::Bar).frost;
            let top_alpha = if on_sidebar && style.app_glass() {
                SIDEBAR_SEARCH_FADE_GLASS_ALPHA.min(style.app_sidebar_glass().fill[3])
            } else {
                SIDEBAR_SEARCH_FADE_GLASS_ALPHA
            };
            let top = meridian_style::alpha(ground, top_alpha);
            empty()
                .min_size(0.0, fade_height)
                .align(Align::Fill, Align::Start)
                .glass(
                    crate::view::Glass::frosted(frost, meridian_canvas::Contrast::None)
                        .fade(fade_height)
                        .at_edge([true; 4]),
                )
                .background(crate::view::Fill::Gradient { top, bottom })
                .input_region()
                .hidden_from_access()
                .key("sidebar-search-fade")
        } else {
            let cap = (cap_height > 0.0).then(|| {
                empty()
                    .min_size(0.0, cap_height)
                    .align(Align::Fill, Align::Start)
                    .background(ground)
            });
            let grad = empty()
                .min_size(0.0, grad_height)
                .align(Align::Fill, Align::Start)
                .background(crate::view::Fill::Gradient {
                    top: ground,
                    bottom,
                });
            crate::column![..cap, grad]
                .min_size(0.0, fade_height)
                .align(Align::Fill, Align::Start)
                .input_region()
                .hidden_from_access()
                .key("sidebar-search-fade")
                .into()
        }
    })
    .min_size(0.0, fade_height)
    .align(Align::Fill, Align::Start)
    .fade_transition(Spring::QUICK)
    .hidden_from_access()
    .key("sidebar-search-fade-wrap")
}

#[track_caller]
fn build_panel_box<M>(
    top: Option<View<M>>,
    content: View<M>,
    floating: bool,
    start: bool,
) -> View<M> {
    let divider = empty()
        .min_size(1.0, 0.0)
        .styled(move |look, style| {
            if !(floating && crate::view::widget::material::app_glass_active(style)) {
                look.fill = Some(style.sidebar.rim.into());
            }
        })
        .align(if start { Align::End } else { Align::Start }, Align::Fill)
        .hidden_from_access()
        .key("sidebar-divider");
    crate::overlay![crate::column![..top, content.expand()].expand(), divider]
        .expand()
        .clip()
        .into()
}

fn style_panel(
    look: &mut crate::view::Look,
    style: &meridian_style::Style,
    floating: bool,
    start: bool,
) {
    if floating {
        if crate::view::widget::material::app_glass_active(style) {
            let at_edge = [true, !start, true, start];
            let glass = crate::view::widget::material::surface_glass(style, Tier::Card);
            look.glass = Some(crate::view::Glass::for_tier(style, Tier::Card).at_edge(at_edge));
            look.fill = Some(glass.fill.into());
            look.foreground = Some(glass.foreground.into());
        } else {
            look.glass = None;
            look.fill = Some(style.sidebar.background.into());
            look.foreground = Some(style.sidebar.foreground.into());
        }
        look.border = None;
        look.box_shadow = style
            .shadows_enabled
            .then(|| controls::cast(style.shadows.card));
        return;
    }

    if crate::view::widget::material::app_glass_active(style) {
        let glass = style.app_sidebar_glass();
        look.glass = Some(crate::view::Glass::for_sidebar(style));
        look.fill = Some(glass.fill.into());
        look.foreground = Some(glass.foreground.into());
    } else {
        look.glass = None;
        look.fill = Some(style.sidebar.background.into());
        look.foreground = Some(style.sidebar.foreground.into());
    }
    look.border = None;
    look.box_shadow = None;
}

#[track_caller]
fn slid<M>(panel: View<M>, shown: bool, away: f32) -> View<M> {
    if shown {
        return panel;
    }
    panel
        .offset(away, 0.0)
        .opacity(0.0)
        .enabled(false)
        .hidden_from_access()
}

#[track_caller]
fn faded_shade<M: Clone>(shown: bool, away: Sink<M>) -> View<M> {
    scrim_sink(Some(away))
        .opacity(if shown { 1.0 } else { 0.0 })
        .enabled(shown)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        About, Body, app_window::AppWindowMessage, draw::drawn, navigation::PillAction,
        surface::WindowOptions, tree::Node, view::Key,
    };

    fn noop_run() -> Rc<dyn Fn(AppWindowMessage)> {
        Rc::new(|_| {})
    }

    fn find_key<M>(node: &Node<M>, target: Key) -> Option<(&Node<M>, f32, f32)> {
        if node.key == Some(target) {
            return Some((node, node.place.x, node.place.y));
        }
        for child in &node.children {
            if let Some((found, x, y)) = find_key(child, target) {
                return Some((found, node.place.x + x, node.place.y + y));
            }
        }
        None
    }

    fn layout_page(page: Page<()>) -> Node<()> {
        let _loop = meridian_loop::Loop::new().expect("loop");
        let win = AppWindow::on_run(None, About::default(), &noop_run());
        let surface = win.managed_window(
            Key::of("main"),
            WindowOptions::default(),
            Body::page(page),
            noop_run(),
            Rc::new(|| {}),
            1.0,
        );
        drawn(surface.into_root(), 800.0, 600.0)
    }

    fn assert_margins(root: &Node<()>, expected_bottom_clearance: f32) {
        let (toolbar, _, _) = find_key(root, Key::of("toolbar")).expect("toolbar node");
        let (content, x, y) = find_key(root, Key::of("content")).expect("content node");
        let right = 800.0 - (x + content.place.width);
        let top = y - toolbar.place.height;
        let bottom = 600.0 - (y + content.place.height);
        assert!((x - 16.0).abs() < 0.5, "left margin lost: {x}");
        assert!((right - 16.0).abs() < 0.5, "right margin lost: {right}");
        assert!((top - 16.0).abs() < 0.5, "top margin lost: {top}");
        assert!(
            (bottom - (16.0 + expected_bottom_clearance)).abs() < 0.5,
            "bottom margin mismatch: {bottom} vs {}",
            16.0 + expected_bottom_clearance
        );
    }

    #[test]
    fn static_page_body_preserves_content_margins() {
        let plain = layout_page(
            Page::new(empty().expand().margin(Insets::all(16.0)).key("content")).title("Logs"),
        );
        assert_margins(&plain, 0.0);

        let with_pill = layout_page(
            Page::new(empty().expand().margin(Insets::all(16.0)).key("content"))
                .title("Logs")
                .action_pill([PillAction::new("user-trash-symbolic", "Delete", Some(()))]),
        );
        assert_margins(&with_pill, navigation::PILL + navigation::PILL_BOTTOM);
    }

    #[test]
    fn overlay_page_body_preserves_content_margins() {
        let root = layout_page(
            Page::new(empty().expand().margin(Insets::all(16.0)).key("content"))
                .title("Logs")
                .toolbar_hidden(false)
                .action_pill([PillAction::new("user-trash-symbolic", "Delete", Some(()))]),
        );
        assert_margins(&root, navigation::PILL + navigation::PILL_BOTTOM);
    }
}
