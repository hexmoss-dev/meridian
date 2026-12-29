use std::{cell::RefCell, rc::Rc};

use meridian_motion::{MotionStyle, Spring};
use meridian_style::Tier;

use crate::{
    WidgetAccess, WidgetInput, WidgetLayout, WidgetLook, WidgetMotion, controls,
    dialog::scrim_sink,
    menu::MenuItem,
    paint,
    view::{Align, Axis, Finger, Insets, Keysym, Sink, View, Widget, empty, scroll},
};

use super::{
    AppWindow, Dispatch, INFO_KEY, PANEL_TOP, Page, SIDEBAR_KEY, SLIDE, SWIPE_EDGE, SWIPE_FAR,
    sidebar_search::sidebar_search_clear,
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
    pub(super) folded_menu_bar: RefCell<Vec<MenuItem<M>>>,
    pub(super) folded_preferences: RefCell<Option<MenuItem<M>>>,
    pub(super) folded_app_section: RefCell<Vec<MenuItem<M>>>,
    pub(super) has_menu_bar: bool,
    pub(super) global_menu_active: bool,
    pub(super) leading: RefCell<Vec<View<M>>>,
    pub(super) panel_title: RefCell<Option<String>>,
    pub(super) sidebar_search: RefCell<Option<View<M>>>,
    pub(super) actions: RefCell<Vec<View<M>>>,
    pub(super) end_on_info: bool,
    pub(super) sidebars: (Option<bool>, Option<bool>),
    pub(super) info_label: Option<String>,
    pub(super) show_window_menu: bool,
}

pub(super) fn page_glass_scope(
    background: Option<meridian_style::Color>,
) -> crate::view::GlassScope {
    let Some(color) = background else {
        return crate::view::GlassScope::Scheme;
    };
    if color[3].clamp(0.0, 1.0) < 0.5 {
        return crate::view::GlassScope::Scheme;
    }
    let light_ink = meridian_style::contrast_ratio(meridian_style::LIGHT_GLASS_INK, color);
    let dark_ink = meridian_style::contrast_ratio(meridian_style::DARK_GLASS_INK, color);
    if light_ink > dark_ink {
        crate::view::GlassScope::Light
    } else {
        crate::view::GlassScope::Dark
    }
}

pub(super) fn crossfade_keyed_page<M>(
    view: View<M>,
    page_key: Option<crate::view::Key>,
    stack_key: &'static str,
) -> View<M> {
    match page_key {
        Some(key) => {
            let posed = view.key(key).styled(|look, style| {
                let (scale, dy) = match style.motion_style {
                    MotionStyle::DepthPeel => (Some(0.985), 0.0),
                    MotionStyle::MagneticFan => (None, 8.0),
                    MotionStyle::StackLift => (None, 6.0),
                };
                look.fade = Some(crate::view::FadeTransition {
                    spring: Spring::QUICK,
                    scale,
                    offset: meridian_canvas::Point { x: 0.0, y: dy },
                    turn: 0.0,
                    lift: 0.0,
                    children_only: false,
                });
            });
            crate::stack(key, [posed])
                .crossfade(Spring::QUICK)
                .key(stack_key)
                .into()
        }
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
        let (bottom_overlay, below, bottom_fade) = self.resolve_bottom_overlay(
            &mut page,
            &toolbar.key,
            toolbar.stacked_bottom,
            mode.is_active(),
        );
        let bottom_relocation_key = (toolbar.bottom_relocation_key, bottom_overlay.is_some());
        let scope = page_glass_scope(page.background);
        let background = page
            .background
            .map_or(paint::WINDOW, crate::view::Paint::Color);
        let mut shown = if !page.scrolled && !page.under_toolbar && page.toolbar_hidden.is_none() {
            let bar = toolbar.bar.expect("static visible toolbar");
            Self::static_page_body(
                page,
                bar,
                bottom_overlay,
                below,
                background,
                bottom_relocation_key,
            )
        } else {
            self.overlay_page_body(
                page,
                toolbar,
                (bottom_overlay, below, bottom_fade),
                background,
                bottom_relocation_key,
            )
        };
        shown.look_mut().glass_scope = Some(scope);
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
        bottom_relocation_key: ((bool, bool, bool), bool),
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
        let body_area = crate::overlay![below_bar.expand(), ..bottom_overlay]
            .expand()
            .transition_on_resize(Spring::SWIFT, bottom_relocation_key);
        crate::column![bar, body_area]
            .expand()
            .clip()
            .background(background)
            .into()
    }

    #[track_caller]
    fn overlay_page_body(
        &self,
        mut page: Page<M>,
        toolbar: super::toolbar::PageToolbar<M>,
        (bottom_overlay, below, bottom_bar_end): (Option<View<M>>, f32, bool),
        background: crate::view::Paint,
        bottom_relocation_key: ((bool, bool, bool), bool),
    ) -> View<M> {
        let super::toolbar::PageToolbar {
            bar,
            clearance: bar_clearance,
            key: toolbar_key,
            table_header_backdrop,
            ..
        } = toolbar;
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
            let scroll_key = match page.key {
                Some(key) => crate::view::Key::of(("page", key)),
                None => crate::view::Key::of(("page", page.title)),
            };
            let content = placed(self.scrolled(
                page.content,
                scroll_key,
                toolbar_key,
                bar_clearance,
                below,
                bottom_bar_end,
                bottom_corner,
                page.pinned,
            ));
            (content, sticky_over)
        } else if page.under_toolbar {
            crate::table::sync_table_header_backdrop(
                &mut page.content,
                table_header_backdrop,
                page.background,
            );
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
        let body_area = crate::overlay![body.expand(), ..pinned_over, ..bottom_overlay]
            .expand()
            .transition_on_resize(Spring::SWIFT, bottom_relocation_key);
        crate::overlay![body_area, ..bar]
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
            let has_top = top.is_some();
            let top_inset = if has_top {
                super::TOOLBAR_SPACING
            } else {
                window_inset
            };
            self.compose_sidebar_search(content, search, top_inset, true, has_top)
        } else if top.is_some() {
            content
        } else {
            apply_panel_top_pad(content, PANEL_TOP + window_inset)
        };
        let mut panel = build_panel_box(top, content, start)
            .styled(move |look, style| style_panel(look, style, floating))
            .input_region()
            .align(Align::Fill, Align::Fill);
        panel.look_mut().glass_scope = Some(crate::view::GlassScope::Scheme);
        panel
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
        left_room: f32,
        narrow: bool,
        out: bool,
        proportional: bool,
    ) -> View<M> {
        let docked_shown = left_room > 0.0;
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
        let panel = slid(panel, docked_shown || out, narrow);
        let panel = if out {
            self.attach_floating_sidebar_controls(panel, &away, clear_search)
        } else {
            panel
        };
        let page_key = page.key;
        let page = self.page(page, !docked_shown, None, true, narrow);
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
        let bounds = self.window.sidebar_bounds_resolved();
        crate::view::side_panel(
            crate::tree::SidePanel::new(
                super::SIDEBAR_SHARE,
                bounds,
                super::state::MIN_SCRIM_GAP,
                true,
                !narrow,
                docked_shown || out,
            )
            .fit_content(!proportional),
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
            let body =
                self.compose_sidebar_search(list, search, super::TOOLBAR_SPACING, false, true);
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
        let mut first = crate::navigation::style_stacked_page(first, 0, has_detail);
        first.look_mut().glass_scope = Some(crate::view::GlassScope::Scheme);
        let mut pages = vec![first];
        if let Some(detail) = detail {
            pages.push(crate::navigation::style_stacked_page(detail, 1, false));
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
        let panel = slid(panel, docked, false);
        let bounds = self.window.list_bounds_resolved();
        crate::view::side_panel(
            crate::tree::SidePanel::new(
                super::LIST_SHARE,
                bounds,
                super::state::MIN_SCRIM_GAP,
                true,
                !narrow,
                docked,
            ),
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
                let page_key = page.key;
                let view = self
                    .page_in_mode(page, true, (at > 0).then(|| back(at)), mode, true, false)
                    .key(("page", at));
                crate::navigation::style_stacked_page_keyed(view, at, page_key, at < top)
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
        let floating = !docked;
        let panel = slid(panel, shown, floating)
            .slide_fade_transition(SLIDE, width, 0.0)
            .styled(move |look, style| {
                if let Some(fade) = &mut look.fade
                    && !fade.children_only
                {
                    let (scale, dy) = match style.motion_style {
                        MotionStyle::DepthPeel => (None, 0.0),
                        MotionStyle::MagneticFan => (Some(0.96), 0.0),
                        MotionStyle::StackLift => (None, if floating { -6.0 } else { -4.0 }),
                    };
                    fade.scale = scale;
                    fade.offset = meridian_canvas::Point { x: width, y: dy };
                    fade.lift = 0.0;
                }
            });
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
        scroll_key: crate::view::Key,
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
        let mut scroll_view = View::from(scroll(Axis::Down, column));
        scroll_view.key = Some(scroll_key);
        let mut view = scroll_view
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

pub(super) fn add_vertical_margin<M>(mut view: View<M>, top: f32, bottom: f32) -> View<M> {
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

#[track_caller]
fn build_panel_box<M>(top: Option<View<M>>, content: View<M>, start: bool) -> View<M> {
    let divider = empty()
        .min_size(1.0, 0.0)
        .styled(move |look, style| {
            look.fill = Some(style.sidebar.rim.into());
        })
        .align(if start { Align::End } else { Align::Start }, Align::Fill)
        .hidden_from_access()
        .key("sidebar-divider");
    crate::overlay![crate::column![..top, content.expand()].expand(), divider]
        .expand()
        .clip()
        .into()
}

fn style_panel(look: &mut crate::view::Look, style: &meridian_style::Style, floating: bool) {
    if floating {
        if crate::view::widget::material::app_glass_active(style) {
            let glass = crate::view::widget::material::surface_glass(style, Tier::Card);
            look.glass = Some(crate::view::Glass::for_tier(style, Tier::Card));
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
fn slid<M>(panel: View<M>, shown: bool, floating: bool) -> View<M> {
    if shown {
        return panel;
    }
    panel
        .styled(move |look, style| {
            look.spatial_pose = match style.motion_style {
                MotionStyle::DepthPeel => None,
                MotionStyle::MagneticFan => Some((0.96, meridian_canvas::Point::default())),
                MotionStyle::StackLift => Some((
                    1.0,
                    meridian_canvas::Point {
                        x: 0.0,
                        y: if floating { -6.0 } else { -4.0 },
                    },
                )),
            };
        })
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
mod tests;
