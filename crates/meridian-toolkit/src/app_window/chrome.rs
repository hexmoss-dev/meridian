use std::{cell::RefCell, rc::Rc};

use meridian_motion::Spring;
use meridian_style::Tier;

use crate::{
    WidgetAccess, WidgetInput, WidgetLayout, WidgetLook, WidgetMotion, controls,
    dialog::scrim_sink,
    menu::MenuItem,
    navigation, paint,
    view::{Align, Axis, Finger, Insets, Sink, View, Widget, empty, scroll},
};

use super::{
    AppWindow, Dispatch, INFO_KEY, PANEL_TOP, Page, SIDEBAR_KEY, SLIDE, SWIPE_EDGE, SWIPE_FAR,
};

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
                toolbar.top_veil,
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
        top_veil: Option<View<M>>,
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
        let sticky_over = page.sticky_overlay.map(|sticky| {
            add_vertical_margin(sticky.align(Align::Fill, Align::Start), bar_clearance, 0.0)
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
                .map(|pinned| add_vertical_margin(align_pinned(pinned), bar_clearance, 0.0));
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
            let top = if page.toolbar_hidden == Some(true) {
                0.0
            } else {
                bar_clearance
            };
            (add_vertical_margin(stacked, top, below), sticky_over)
        };
        crate::overlay![
            body.expand(),
            ..top_veil,
            ..pinned_over,
            ..bar,
            ..bottom_overlay
        ]
        .expand()
        .clip()
        .background(background)
        .into()
    }

    #[track_caller]
    fn panel_of(
        &self,
        top: Option<View<M>>,
        mut content: View<M>,
        width: f32,
        floating: bool,
        start: bool,
    ) -> View<M> {
        let window_inset = self.window.inset();
        let floating_sidebar = self.window.floating_sidebar();
        let scroll_corner = if floating_sidebar {
            crate::view::CornerClearance::Panel
        } else if start {
            crate::view::CornerClearance::None
        } else {
            crate::view::CornerClearance::Scaled(meridian_style::WINDOW_RADIUS)
        };
        clear_panel_scroll_corners(&mut content, top.is_none(), true, scroll_corner);
        let content = if top.is_some() {
            content
        } else {
            let top_pad = if floating_sidebar {
                PANEL_TOP
            } else {
                PANEL_TOP + window_inset
            };
            apply_panel_top_pad(content, top_pad)
        };
        let panel = build_panel_box(top, content, width, start, window_inset, floating_sidebar);
        let margin = panel_margin(start, window_inset, floating_sidebar);
        panel
            .styled(move |look, style| style_panel(look, style, floating, floating_sidebar, start))
            .input_region()
            .margin(margin)
            .align(if start { Align::Start } else { Align::End }, Align::Fill)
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
        let rows = if narrow {
            away.clone().attach_picked(sidebar)
        } else {
            sidebar
        };
        let panel_inset = self.window.panel_inset();
        let panel = self.panel_of(top, rows, width, narrow, true);
        let panel = slid(panel, docked || out, -(width + panel_inset));
        let panel = if out {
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
        crate::overlay![
            crate::overlay![page]
                .margin(Insets {
                    left: left_room,
                    ..Insets::default()
                })
                .key("page"),
            faded_shade(out, away).key("shade"),
            panel.key("sidebar"),
        ]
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
        let panel_inset = self.window.panel_inset();
        let (base, panel_content, top) = if narrow {
            let has_detail = page.is_some();
            // Build the visible detail page before the off-screen list header
            // so the visible page receives `menu` and `menu_footer`.
            let detail = page.map(|page| {
                self.page(page, true, Some(back.clone()), true, false)
                    .key("detail")
            });
            let mut list = list;
            let overflow_key = format!(
                "\0list:{}",
                self.panel_title.borrow().as_deref().unwrap_or_default()
            );
            let scrolled = apply_narrow_list_scroll(
                &mut list,
                self.window.toolbar_height(),
                &self.told,
                overflow_key.clone(),
            );
            let top_veil = (scrolled
                && self.window.floating_sidebar()
                && self.window.page_scrolled(&overflow_key))
            .then(|| super::toolbar::top_scroll_veil(self.window.toolbar_height(), None));
            let top_bar = self.narrow_list_top(scrolled, overflow_key);
            let first: View<M> = if scrolled {
                crate::overlay![list.expand(), ..top_veil, top_bar]
                    .background(paint::WINDOW)
                    .key("list")
                    .into()
            } else {
                crate::column![top_bar, list.expand()]
                    .background(paint::WINDOW)
                    .key("list")
                    .into()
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
            let turned = back;
            let carousel: View<M> = crate::carousel(Axis::Across, pages)
                .page(shown)
                .on_page_changed(move |_| turned.clone())
                .into();
            (carousel, empty(), None)
        } else {
            let top = self.panel_top();
            let detail = page.unwrap_or_else(|| Page::new(empty()));
            let page_key = detail.key;
            let detail = self.page(detail, !docked, None, true, false);
            let detail = crossfade_keyed_page(detail, page_key, "detail-stack");
            (detail, list, top)
        };
        let panel = self.panel_of(top, panel_content, width, false, true);
        let panel = slid(panel, docked, -(width + panel_inset));
        crate::overlay![
            crate::overlay![base]
                .margin(Insets {
                    left: left_room,
                    ..Insets::default()
                })
                .key("page"),
            panel.key("list-panel"),
        ]
        .into()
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
        let panel_inset = self.window.panel_inset();
        let panel = self.panel_of(self.info_top(!docked, &away), info, width, !docked, false);
        let panel = slid(panel, shown, width + panel_inset);
        let panel = if shown {
            panel.slide_fade_transition(SLIDE, width + panel_inset, 0.0)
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

fn apply_panel_top_pad<M>(mut content: View<M>, top_pad: f32) -> View<M> {
    if content.layout.margin.top == 0.0
        && let crate::view::Kind::Scroll(scroll) = &mut content.kind
        && scroll.axis == Axis::Down
    {
        scroll.content.layout.margin.top += top_pad;
        if let Some(alt) = &mut scroll.content.alternate {
            alt.layout.margin.top += top_pad;
        }
        return content;
    }
    add_vertical_margin(content, top_pad, 0.0)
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

fn clear_panel_scroll_corners<M>(
    view: &mut View<M>,
    at_top: bool,
    at_bottom: bool,
    corner: crate::view::CornerClearance,
) {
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

#[track_caller]
fn build_panel_box<M>(
    top: Option<View<M>>,
    content: View<M>,
    width: f32,
    start: bool,
    window_inset: f32,
    floating_sidebar: bool,
) -> View<M> {
    if floating_sidebar {
        return crate::column![..top, content.expand()]
            .fixed_width(width)
            .expand_height()
            .radius_within(meridian_style::WINDOW_RADIUS, window_inset)
            .clip()
            .into();
    }
    let divider = empty()
        .min_size(1.0, 0.0)
        .styled(|look, style| {
            look.fill = Some(style.sidebar.rim.into());
        })
        .align(if start { Align::End } else { Align::Start }, Align::Fill)
        .hidden_from_access()
        .key("sidebar-divider");
    crate::overlay![crate::column![..top, content.expand()].expand(), divider]
        .fixed_width(width)
        .expand_height()
        .clip()
        .into()
}

fn panel_margin(start: bool, window_inset: f32, floating_sidebar: bool) -> Insets {
    if !floating_sidebar {
        return Insets::default();
    }
    Insets {
        top: window_inset,
        right: if start { 0.0 } else { window_inset },
        bottom: window_inset,
        left: if start { window_inset } else { 0.0 },
    }
}

fn style_panel(
    look: &mut crate::view::Look,
    style: &meridian_style::Style,
    floating: bool,
    floating_sidebar: bool,
    start: bool,
) {
    if floating {
        if crate::view::widget::material::app_glass_active(style) {
            let at_edge = if floating_sidebar {
                [false; 4]
            } else {
                [true, !start, true, start]
            };
            let glass = crate::view::widget::material::surface_glass(style, Tier::Card);
            look.glass = Some(crate::view::Glass::for_tier(style, Tier::Card).at_edge(at_edge));
            look.fill = Some(glass.fill.into());
            look.foreground = Some(glass.foreground.into());
            look.border = None;
        } else {
            look.glass = None;
            look.fill = Some(style.sidebar.background.into());
            look.foreground = Some(style.sidebar.foreground.into());
            look.border = floating_sidebar.then(|| (1.0, style.sidebar.rim.into()));
        }
        look.box_shadow = style
            .shadows_enabled
            .then(|| controls::cast(style.shadows.card));
        return;
    }

    if style.sidebar_glass() {
        let at_edge = if floating_sidebar {
            [false; 4]
        } else {
            [true; 4]
        };
        let glass = style.glass(Tier::Bar);
        look.glass = Some(crate::view::Glass::for_sidebar(style, Tier::Bar, at_edge));
        look.fill = Some(glass.fill.into());
        look.foreground = Some(glass.foreground.into());
        look.border = None;
        look.box_shadow =
            (floating_sidebar && style.shadows_enabled).then(|| controls::cast(style.shadows.bar));
        return;
    }

    look.glass = None;
    look.fill = Some(style.sidebar.background.into());
    look.foreground = Some(style.sidebar.foreground.into());
    look.border = floating_sidebar.then(|| (1.0, style.sidebar.rim.into()));
    look.box_shadow =
        (floating_sidebar && style.shadows_enabled).then(|| controls::cast(style.shadows.bar));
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
