//! Multi-document tab strip: each open document as a capsule tab with
//! optional icon, subtitle, unsaved indicator, pin state, close button,
//! middle-click close, context menu, new-tab button, horizontal scroll
//! overflow, and drag-to-reorder.

use std::collections::HashMap;
use std::hash::Hash;
use std::rc::Rc;

use meridian_motion::Spring;
use meridian_style::{Color, DIM, Shadows};
use meridian_text::Font;

use crate::{
    IntoView, WidgetAccess, WidgetInput, WidgetLayout, WidgetLook, WidgetMotion,
    access::Role,
    button::icon_button,
    controls,
    i18n::tr,
    menu::MenuItem,
    navigation::{CAPSULE_ROOM, capsule, capsule_height, capsule_radius, pill},
    paint,
    view::{
        Align, Axis, DragData, DragPhase, DropEvent, DropPhase, Insets, Key, Look, Paint, View,
        Widget, empty, icon, label, scroll, widget::material::app_glass_active,
    },
};

pub(crate) const TAB_LEAST: f32 = 120.0;
pub(crate) const TAB_MOST: f32 = 220.0;
pub(crate) const TAB_CLOSE: f32 = 22.0;
pub(crate) const TABS_SPACING: f32 = 6.0;
const TAB_ICON: f32 = 14.0;
const TAB_SIDES: f32 = 12.0;
const MODIFIED_DOT: f32 = 6.0;
const TAB_MIME: &str = "meridian-toolkit-tab";

type MenuAt<M> = Rc<dyn Fn(usize, f32, f32) -> M>;
type TabMenuBuilder<M> = Rc<dyn Fn(usize) -> Vec<Vec<MenuItem<M>>>>;

/// A rich tab item for [`tab_bar_items`].
#[must_use]
#[non_exhaustive]
pub struct TabItem<M> {
    pub title: String,
    pub subtitle: Option<String>,
    pub leading: Option<View<M>>,
    pub tooltip: Option<String>,
    pub accent: Option<Color>,
    pub modified: bool,
    pub pinned: bool,
    pub closable: bool,
    pub key: Option<Key>,
}

impl<M> TabItem<M> {
    /// Creates a closable tab titled `title`.
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            subtitle: None,
            leading: None,
            tooltip: None,
            accent: None,
            modified: false,
            pinned: false,
            closable: true,
            key: None,
        }
    }

    /// Sets secondary disambiguation text (such as a parent folder name) shown
    /// softly beside the title; empty strings clear the subtitle.
    pub fn subtitle(mut self, subtitle: impl Into<String>) -> Self {
        let subtitle = subtitle.into();
        self.subtitle = (!subtitle.is_empty()).then_some(subtitle);
        self
    }

    /// Places a symbolic icon named `icon_name` before the title.
    pub fn icon(mut self, icon_name: impl Into<String>) -> Self {
        self.leading = Some(
            icon(icon_name.into(), TAB_ICON)
                .align(Align::Center, Align::Center)
                .into(),
        );
        self
    }

    /// Places a leading widget (such as an icon or spinner) before the title.
    pub fn leading(mut self, view: impl IntoView<M>) -> Self {
        self.leading = Some(view.into());
        self
    }

    /// Sets the hover tooltip text shown over this tab.
    pub fn tooltip(mut self, tooltip: impl Into<String>) -> Self {
        self.tooltip = Some(tooltip.into());
        self
    }

    /// Displays a leading color dot identifying this tab.
    pub fn accent(mut self, color: Color) -> Self {
        self.accent = Some(color);
        self
    }

    /// Displays a subtle theme-reactive unsaved-changes dot before the title
    /// when `modified` is true.
    pub fn modified(mut self, modified: bool) -> Self {
        self.modified = modified;
        self
    }

    /// Pins this tab, hiding its close button, disabling middle-click close,
    /// and preventing drag detachment while pinned.
    pub fn pinned(mut self, pinned: bool) -> Self {
        self.pinned = pinned;
        self
    }

    /// Controls whether this tab displays a close button and closes on middle click.
    pub fn closable(mut self, closable: bool) -> Self {
        self.closable = closable;
        self
    }

    /// Stable key matching this tab across reorders, insertions, and closes so
    /// neighboring tabs glide on [`Spring::SWIFT`] instead of swapping labels
    /// in place. Defaults to the tab's positional index when unset.
    pub fn key(mut self, key: impl Hash) -> Self {
        self.key = Some(Key::of(key));
        self
    }
}

/// Documents open side by side as tabs along the top, each on a capsule
/// of its own, as wide as its title up to a limit and scrolled across
/// when they do not fit: the `shown` one of `titles` filled, a press on
/// one telling what `show` makes of its index, and its close button or
/// the pointer's middle button what `close` does. [`TabBar`]'s methods
/// give it a menu, a button for a new tab and tabs moved by dragging.
#[track_caller]
pub fn tab_bar<M: Clone + 'static>(
    titles: impl IntoIterator<Item = impl Into<String>>,
    shown: usize,
    show: impl Fn(usize) -> M,
    close: impl Fn(usize) -> M,
) -> TabBar<M> {
    tab_bar_items(titles.into_iter().map(TabItem::new), shown, show, close)
}

/// Documents open side by side as rich [`TabItem`]s along the top.
#[track_caller]
pub fn tab_bar_items<M: Clone + 'static>(
    items: impl IntoIterator<Item = TabItem<M>>,
    shown: usize,
    show: impl Fn(usize) -> M,
    close: impl Fn(usize) -> M,
) -> TabBar<M> {
    TabBar {
        bar: crate::row(Vec::<View<M>>::new())
            .align(Align::Fill, Align::Start)
            .into(),
        tabs: items
            .into_iter()
            .enumerate()
            .map(|(at, entry)| (entry, show(at), close(at)))
            .collect(),
        shown,
        menu: None,
        tab_menu: None,
        new_tab: None,
        new_tab_menu: None,
        wheel: None,
        focusable: true,
        auto_hide: false,
        moving: None,
        detach: None,
    }
}

/// A [`tab_bar`], made into a view as it is shown.
#[must_use]
pub struct TabBar<M> {
    bar: View<M>,
    tabs: Vec<(TabItem<M>, M, M)>,
    shown: usize,
    menu: Option<MenuAt<M>>,
    tab_menu: Option<TabMenuBuilder<M>>,
    new_tab: Option<M>,
    new_tab_menu: Option<Rc<dyn Fn(f32, f32) -> M>>,
    wheel: Option<Rc<dyn Fn(f32, f32) -> M>>,
    focusable: bool,
    auto_hide: bool,
    moving: Option<Moving<M>>,
    detach: Option<Rc<dyn Fn(usize) -> M>>,
}

struct Moving<M> {
    dragged: Rc<dyn Fn(usize, DragPhase) -> M>,
    over: Rc<dyn Fn(usize) -> M>,
}

struct TabFaceSpec<'a, M> {
    title: &'a str,
    subtitle: Option<&'a str>,
    leading: Option<View<M>>,
    accent: Option<Color>,
    modified: bool,
    closable: bool,
    close: Option<M>,
    chosen: bool,
    focusable: bool,
    allow_glass: bool,
}

impl<M: Clone + 'static> TabBar<M> {
    /// Has a secondary press on a tab tell what `menu` makes of its index
    /// and the place pressed, for the menu to open there.
    pub fn on_context_menu(mut self, menu: impl Fn(usize, f32, f32) -> M + 'static) -> Self {
        self.menu = Some(Rc::new(menu));
        self
    }

    /// Attaches a lazily built popover context menu to each tab, returning
    /// menu sections for that tab's index (such as "Move Tab to New Window",
    /// "Close Others", and "Close").
    pub fn tab_menu(mut self, build: impl Fn(usize) -> Vec<Vec<MenuItem<M>>> + 'static) -> Self {
        self.tab_menu = Some(Rc::new(build));
        self
    }

    /// Shows a button for a new tab on a capsule of its own at the bar's
    /// end, telling `new_tab`.
    pub fn on_new_tab(mut self, new_tab: M) -> Self {
        self.new_tab = Some(new_tab);
        self
    }

    /// Attaches a secondary-click menu handler to the new-tab button.
    pub fn on_new_tab_menu(mut self, menu: impl Fn(f32, f32) -> M + 'static) -> Self {
        self.new_tab_menu = Some(Rc::new(menu));
        self
    }

    /// Attaches a scroll-wheel handler on the tab bar, receiving discrete wheel notches.
    pub fn on_wheel(mut self, wheel: impl Fn(f32, f32) -> M + 'static) -> Self {
        self.wheel = Some(Rc::new(wheel));
        self
    }

    /// Controls whether tabs, close buttons, and the new-tab button take
    /// keyboard focus on press or Tab navigation (default `true`).
    pub fn focusable(mut self, focusable: bool) -> Self {
        self.focusable = focusable;
        self
    }

    /// Collapses the tab bar to an empty view when fewer than two tabs are
    /// present (default `false`).
    pub fn auto_hide(mut self, auto_hide: bool) -> Self {
        self.auto_hide = auto_hide;
        self
    }

    /// Has its tabs dragged: `dragged` tells where the drag of the tab at
    /// an index is on its way, [`DragPhase::Refused`] when it went nowhere
    /// and what it moved goes back; and `over` where among this bar's tabs
    /// a tab of any of the program's bars is carried, before the tab at an
    /// index or, at the count of tabs, after the last. The index `dragged`
    /// tells is the tab's as its drag began.
    pub fn on_move(
        mut self,
        dragged: impl Fn(usize, DragPhase) -> M + 'static,
        over: impl Fn(usize) -> M + 'static,
    ) -> Self {
        self.moving = Some(Moving {
            dragged: Rc::new(dragged),
            over: Rc::new(over),
        });
        self
    }

    /// Notes which tab index the caller considers dragged. In-bar drags keep
    /// the actual tab visible and translated under the pointer while siblings
    /// glide around it on [`Spring::SWIFT`].
    pub fn dragged(self, _at: Option<usize>) -> Self {
        self
    }

    /// Has a movable tab carried off every window of the program tell what
    /// `detach` makes of its index, for the component to show it in a
    /// window of its own ([`WidgetInput::detaches`]).
    pub fn on_detach(mut self, detach: impl Fn(usize) -> M + 'static) -> Self {
        self.detach = Some(Rc::new(detach));
        self
    }

    fn tab(
        &self,
        at: usize,
        mut entry: TabItem<M>,
        show: M,
        close: M,
        fallback_key: Key,
        pinned_end: usize,
    ) -> View<M> {
        let chosen = at == self.shown;
        let tab_key = entry.key.unwrap_or(fallback_key);
        let closable = entry.closable && !entry.pinned;
        let leading = entry.leading.take();
        let tab = self.build_tab_surface(at, &entry, leading, closable, show, close, chosen);
        // Room on either side takes carried drops too so no dead gap sits between tabs.
        let room = Insets::new(0.0, TABS_SPACING / 2.0, 0.0, TABS_SPACING / 2.0);
        let Some(moving) = &self.moving else {
            let mut view = pill(tab, Insets::all(CAPSULE_ROOM))
                .margin(room)
                .animate(Spring::SWIFT);
            view.key = Some(tab_key);
            return view;
        };
        self.wrap_movable_tab(
            at, tab, &entry, closable, chosen, tab_key, room, moving, pinned_end,
        )
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "internal tab builder forwarding decomposed item state"
    )]
    fn build_tab_surface(
        &self,
        at: usize,
        entry: &TabItem<M>,
        leading: Option<View<M>>,
        closable: bool,
        show: M,
        close: M,
        chosen: bool,
    ) -> View<M> {
        let mut tab = tab_face(TabFaceSpec {
            title: &entry.title,
            subtitle: entry.subtitle.as_deref(),
            leading,
            accent: entry.accent,
            modified: entry.modified,
            closable,
            close: closable.then_some(close.clone()),
            chosen,
            focusable: self.focusable,
            allow_glass: true,
        })
        .color_transition(Spring::QUICK)
        .on_press(show)
        .role(Role::Tab)
        .selected(chosen)
        .accessible_name(entry.title.clone());
        if let Some(description) = tab_description(entry.modified, entry.pinned) {
            tab = tab.accessible_description(description);
        }
        if !self.focusable {
            tab = tab.focusable(false);
        }
        if !chosen {
            tab = tab.hover_scope();
        }
        if closable {
            tab = tab.on_middle_press(close);
        }
        if let Some(tip) = &entry.tooltip {
            tab = tab.tooltip(tip.clone());
        }
        if let Some(menu) = &self.menu {
            let menu = Rc::clone(menu);
            tab = tab.on_secondary_press(move |x, y| menu(at, x, y));
        }
        if let Some(build) = &self.tab_menu {
            let build = Rc::clone(build);
            tab = tab.context_menu(move || crate::menu(build(at)));
        }
        tab
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "internal drag-and-drop wrapper for a single tab"
    )]
    fn wrap_movable_tab(
        &self,
        at: usize,
        mut tab: View<M>,
        entry: &TabItem<M>,
        closable: bool,
        chosen: bool,
        tab_key: Key,
        room: Insets,
        moving: &Moving<M>,
        pinned_end: usize,
    ) -> View<M> {
        if !entry.pinned {
            let title = entry.title.clone();
            let subtitle = entry.subtitle.clone();
            let accent = entry.accent;
            let modified = entry.modified;
            let dragged = Rc::clone(&moving.dragged);
            tab = tab
                .draggable_internal(TAB_MIME, move |_| {
                    solid_tab_pill(
                        tab_face::<M>(TabFaceSpec {
                            title: &title,
                            subtitle: subtitle.as_deref(),
                            leading: None,
                            accent,
                            modified,
                            closable,
                            close: None,
                            chosen,
                            focusable: false,
                            allow_glass: false,
                        }),
                        Insets::all(CAPSULE_ROOM),
                    )
                })
                .tear_off_threshold(crate::lens::TAB_TEAR_OFF_Y)
                .on_drag(move |drag| dragged(at, drag.phase));
            if let Some(detach) = &self.detach {
                tab = tab.detaches(detach(at));
            }
        }
        let capsule = pill(tab, Insets::all(CAPSULE_ROOM)).margin(room);
        let over = Rc::clone(&moving.over);
        let mut view: View<M> = crate::overlay![capsule]
            .on_drop(move |drop| {
                if !carried_tab(&drop) {
                    return None;
                }
                let after = drop.x - drop.place.x > drop.place.width / 2.0;
                let before = at + usize::from(after);
                (before >= pinned_end).then(|| over(before))
            })
            .animate(Spring::SWIFT)
            .into();
        view.look_mut().held_instant = true;
        view.key = Some(tab_key);
        view
    }
}

impl<M: Clone + 'static> IntoView<M> for TabBar<M> {}

impl<M: Clone + 'static> Widget for TabBar<M> {
    type Message = M;

    fn with_view(self, change: impl FnOnce(View<M>) -> View<M>) -> Self {
        Self {
            bar: change(self.bar),
            ..self
        }
    }
}

impl<M: Clone + 'static> From<TabBar<M>> for View<M> {
    fn from(mut bar: TabBar<M>) -> Self {
        if bar.auto_hide && bar.tabs.len() <= 1 {
            let mut view = bar.bar;
            view.kind = empty().kind;
            return view.hidden_from_access();
        }
        let tabs = std::mem::take(&mut bar.tabs);
        let count = tabs.len();
        let pinned_end = tabs
            .iter()
            .rposition(|(entry, _, _)| entry.pinned)
            .map_or(0, |idx| idx + 1);
        let mut title_counts: HashMap<String, usize> = HashMap::new();
        let tabs: Vec<View<M>> = tabs
            .into_iter()
            .enumerate()
            .map(|(at, (entry, show, close))| {
                let seen = title_counts.entry(entry.title.clone()).or_insert(0);
                let fallback_key = Key::of(("tab", entry.title.as_str(), *seen));
                *seen += 1;
                bar.tab(at, entry, show, close, fallback_key, pinned_end)
            })
            .collect();
        let room = bar_shadow_room();
        let half = TABS_SPACING / 2.0;
        let tabs_row =
            crate::row(tabs).margin(Insets::new(0.0, room.right - half, 0.0, room.left - half));
        let indicator = (bar.shown < count)
            .then(|| {
                u16::try_from(bar.shown + 1)
                    .ok()
                    .and_then(std::num::NonZeroU16::new)
            })
            .flatten()
            .map(|target| {
                let side_inset = half + CAPSULE_ROOM + TAB_SIDES;
                let mut active_pill = empty()
                    .min_size(0.0, 2.5)
                    .max_height(2.5)
                    .radius(1.25)
                    .margin(Insets::new(0.0, side_inset, CAPSULE_ROOM + 2.0, side_inset))
                    .align(Align::Fill, Align::End)
                    .background(Paint::Foreground(0.55))
                    .styled(|look, style| {
                        look.fill = Some(style.accent.background.into());
                    })
                    .animate(Spring::QUICK)
                    .hidden_from_access()
                    .key("tab-active-indicator");
                active_pill.look_mut().follow_sibling = Some(target);
                active_pill.look_mut().held_instant = true;
                active_pill
            });
        let mut tabs_scroll = scroll(Axis::Across, crate::overlay![tabs_row, ..indicator])
            .max_content_size(f32::INFINITY)
            .hide_scrollbar()
            .cross_bleed(room.top, room.bottom)
            .role(Role::TabList)
            .expand_width();
        if let Some(wheel) = &bar.wheel {
            let wheel = Rc::clone(wheel);
            tabs_scroll = tabs_scroll.on_wheel(move |dx, dy| wheel(dx, dy));
        }
        if let Some(moving) = &bar.moving {
            let over = Rc::clone(&moving.over);
            tabs_scroll = tabs_scroll.on_drop(move |drop| carried_tab(&drop).then(|| over(count)));
        }
        let add = bar
            .new_tab
            .take()
            .map(|add| new_tab_button(add, bar.focusable, bar.new_tab_menu.take()));
        let mut view = bar.bar;
        view.kind = View::from(crate::row![tabs_scroll, ..add]).kind;
        if let Some(wheel) = bar.wheel.take() {
            view = view.on_wheel(move |dx, dy| wheel(dx, dy));
        }
        view
    }
}

fn solid_tab_pill<M>(content: impl IntoView<M>, room: impl Into<Insets>) -> View<M> {
    let size = capsule_height();
    View::from(
        crate::overlay![content.into().margin(room)]
            .min_size(size, size)
            .max_height(size)
            .visible_height(size)
            .radius(capsule_radius()),
    )
    .styled(|look, style| {
        look.glass = None;
        look.fill = Some(style.sidebar.background.into());
        look.foreground = Some(style.sidebar.foreground.into());
        look.border = Some((1.0, style.sidebar.rim.into()));
        look.box_shadow = None;
    })
}

fn new_tab_button<M: Clone + 'static>(
    add: M,
    focusable: bool,
    menu: Option<Rc<dyn Fn(f32, f32) -> M>>,
) -> View<M> {
    let mut btn = icon_button("list-add-symbolic", tr!("new-tab")).on_press(add);
    if !focusable {
        btn = btn.focusable(false);
    }
    if let Some(menu) = menu {
        btn = btn.on_secondary_press(move |x, y| menu(x, y));
    }
    capsule([btn]).margin(Insets {
        left: TABS_SPACING,
        ..Insets::default()
    })
}

fn carried_tab(drop: &DropEvent) -> bool {
    matches!(&drop.carried, DragData::Internal(carried) if carried == TAB_MIME)
        && matches!(drop.phase, DropPhase::Over | DropPhase::Dropped(_))
}

fn tab_description(modified: bool, pinned: bool) -> Option<String> {
    match (modified, pinned) {
        (true, true) => Some(format!("{}, {}", tr!("unsaved-changes"), tr!("pinned"))),
        (true, false) => Some(tr!("unsaved-changes")),
        (false, true) => Some(tr!("pinned")),
        (false, false) => None,
    }
}

fn tab_face<M: Clone + 'static>(spec: TabFaceSpec<'_, M>) -> View<M> {
    let accent = spec.accent.map(|color| {
        controls::swatch(color)
            .min_size(8.0, 8.0)
            .max_width(8.0)
            .max_height(8.0)
            .radius(4.0)
            .align(Align::Center, Align::Center)
    });
    let leading = spec
        .leading
        .map(|view| view.align(Align::Center, Align::Center));
    let allow_glass = spec.allow_glass;
    let modified_dot = spec.modified.then(|| {
        let dot_color = if allow_glass {
            paint::GLASS_ACCENT_TEXT
        } else {
            paint::ACCENT_TEXT
        };
        empty()
            .min_size(MODIFIED_DOT, MODIFIED_DOT)
            .max_width(MODIFIED_DOT)
            .max_height(MODIFIED_DOT)
            .radius(MODIFIED_DOT / 2.0)
            .background(dot_color)
            .align(Align::Center, Align::Center)
            .key("modified-dot")
    });
    let text_view = tab_text_view(spec.title, spec.subtitle);
    let closing = spec
        .closable
        .then(|| tab_close_button(spec.close, spec.chosen, spec.focusable));
    let tab_height = crate::density::density_metrics().small_button;
    let right_margin = if spec.closable {
        ((tab_height - TAB_CLOSE) / 2.0).max(0.0)
    } else {
        TAB_SIDES
    };
    let tab = crate::row![..accent, ..leading, ..modified_dot, text_view, ..closing,]
        .spacing(4.0)
        .margin(Insets {
            left: TAB_SIDES,
            right: right_margin,
            ..Insets::default()
        });
    let tab = crate::overlay![tab]
        .min_size(TAB_LEAST, tab_height)
        .max_width(TAB_MOST)
        .radius_within(capsule_radius(), CAPSULE_ROOM);
    let chosen = spec.chosen;
    View::from(tab).styled(move |look, style| style_tab_face(look, style, chosen, allow_glass))
}

fn style_tab_face(look: &mut Look, style: &meridian_style::Style, chosen: bool, allow_glass: bool) {
    let on_glass = allow_glass && app_glass_active(style);
    if chosen {
        let (fill, hover, pressed) = if on_glass {
            if style.glass_dark_ink() {
                (0.12, 0.16, 0.20)
            } else {
                (0.14, 0.18, 0.22)
            }
        } else {
            (0.10, 0.14, 0.18)
        };
        look.fill = Some(Paint::Foreground(fill).into());
        look.hovered = Some(Paint::Foreground(hover).into());
        look.pressed = Some(Paint::Foreground(pressed).into());
        look.border = on_glass.then(|| (1.0, style.inset().rim.into()));
    } else {
        let (hover, pressed) = if on_glass { (0.08, 0.14) } else { (0.06, 0.12) };
        look.fill = None;
        look.hovered = Some(Paint::Foreground(hover).into());
        look.pressed = Some(Paint::Foreground(pressed).into());
        look.border = None;
    }
}

fn tab_text_view<M>(title: &str, subtitle: Option<&str>) -> View<M> {
    match subtitle {
        Some(subtitle) => crate::row![
            label(title.to_owned())
                .ellipsize()
                .align(Align::Start, Align::Center),
            label(subtitle.to_owned())
                .font(Font::SMALL)
                .opacity(DIM)
                .ellipsize()
                .align(Align::Start, Align::Center),
        ]
        .spacing(6.0)
        .align(Align::Start, Align::Center)
        .expand_width()
        .into(),
        None => label(title.to_owned())
            .ellipsize()
            .align(Align::Start, Align::Center)
            .expand_width()
            .into(),
    }
}

fn tab_close_button<M: Clone + 'static>(
    close: Option<M>,
    chosen: bool,
    focusable: bool,
) -> View<M> {
    match close {
        Some(close) => {
            let btn = crate::window_buttons::close_button_sink(crate::view::Sink::Tell(close))
                .align(Align::End, Align::Center);
            let btn = if focusable { btn } else { btn.focusable(false) };
            if chosen { btn } else { btn.reveal_on_hover() }
        }
        None => crate::overlay![icon("window-close-symbolic", 12.0)]
            .min_size(TAB_CLOSE, TAB_CLOSE)
            .align(Align::End, Align::Center)
            .into(),
    }
}

fn bar_shadow_room() -> Insets {
    let shadow = Shadows::BAR;
    let reach = shadow.blur + shadow.spread;
    let side = |toward: f32| (reach + toward).max(0.0);
    Insets::new(
        side(-shadow.y),
        side(shadow.x),
        side(shadow.y),
        side(-shadow.x),
    )
}

#[cfg(test)]
mod tests;
