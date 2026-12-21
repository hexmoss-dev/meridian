//! Multi-document tab strip: each open document as a capsule tab with
//! optional icon, subtitle, unsaved indicator, pin state, close button,
//! middle-click close, context menu, new-tab button, horizontal scroll
//! overflow, and drag-to-reorder.

use std::collections::HashMap;
use std::hash::Hash;
use std::rc::Rc;

use meridian_motion::Spring;
use meridian_style::{Color, DIM, Scheme, Shadows};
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
    ) -> View<M> {
        let chosen = at == self.shown;
        let tab_key = entry.key.unwrap_or(fallback_key);
        let closable = entry.closable && !entry.pinned;
        let leading = entry.leading.take();
        let tab = self.build_tab_surface(at, &entry, leading, closable, show, close, chosen);
        // Room on either side takes carried drops too so no dead gap sits between tabs.
        let room = Insets::new(0.0, TABS_SPACING / 2.0, 0.0, TABS_SPACING / 2.0);
        let Some(moving) = &self.moving else {
            let mut view = interactive_tab_pill(tab, Insets::all(CAPSULE_ROOM))
                .margin(room)
                .animate(Spring::SWIFT);
            view.key = Some(tab_key);
            return view;
        };
        self.wrap_movable_tab(at, tab, &entry, closable, chosen, tab_key, room, moving)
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
        let capsule = interactive_tab_pill(tab, Insets::all(CAPSULE_ROOM)).margin(room);
        let over = Rc::clone(&moving.over);
        let mut view: View<M> = crate::overlay![capsule]
            .on_drop(move |drop| {
                let after = drop.x - drop.place.x > drop.place.width / 2.0;
                carried_tab(&drop).then(|| over(at + usize::from(after)))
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
        let mut title_counts: HashMap<String, usize> = HashMap::new();
        let tabs: Vec<View<M>> = tabs
            .into_iter()
            .enumerate()
            .map(|(at, (entry, show, close))| {
                let seen = title_counts.entry(entry.title.clone()).or_insert(0);
                let fallback_key = Key::of(("tab", entry.title.as_str(), *seen));
                *seen += 1;
                bar.tab(at, entry, show, close, fallback_key)
            })
            .collect();
        let room = bar_shadow_room();
        let half = TABS_SPACING / 2.0;
        let mut tabs_scroll = scroll(
            Axis::Across,
            crate::overlay![crate::row(tabs).margin(Insets::new(
                0.0,
                room.right - half,
                0.0,
                room.left - half,
            ))],
        )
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
        if style.shadows_enabled {
            look.box_shadow = Some(controls::cast(style.shadows.bar));
        }
    })
}

fn interactive_tab_pill<M>(content: impl IntoView<M>, room: impl Into<Insets>) -> View<M> {
    pill(content, room).styled(|look, style| {
        look.held_lens = crate::lens::HeldLens::tab_capsule(style);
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
    let modified_dot = spec.modified.then(|| {
        empty()
            .min_size(MODIFIED_DOT, MODIFIED_DOT)
            .max_width(MODIFIED_DOT)
            .max_height(MODIFIED_DOT)
            .radius(MODIFIED_DOT / 2.0)
            .background(paint::ACCENT_TEXT)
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
    let allow_glass = spec.allow_glass;
    View::from(tab).styled(move |look, style| style_tab_face(look, style, chosen, allow_glass))
}

fn style_tab_face(look: &mut Look, style: &meridian_style::Style, chosen: bool, allow_glass: bool) {
    let on_glass = allow_glass && app_glass_active(style);
    if chosen {
        let (fill, hover, pressed) = if on_glass {
            match style.scheme {
                Scheme::Light => (0.12, 0.16, 0.20),
                Scheme::Dark => (0.14, 0.18, 0.22),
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
mod tests {
    use meridian_canvas::{Channel, Curve, Edit};
    use meridian_motion::Spring;
    use meridian_text::Typesetter;

    use super::{TabItem, tab_bar, tab_bar_items};
    use crate::{
        Context, MenuItem, Role, Widget, WidgetLayout, access,
        app_window::{AppWindow, Body, Page, TOOLBAR},
        draw::{Ids, drawn, drawn_with, find_scroll},
        input::{Fingers, Frame, Secondary, middle, secondary},
        navigation::CAPSULE,
        seat::Input,
        surface::{Component, LayerOptions, Surface, layer},
        testing::Driver,
        tree::{Node, Place},
        view::{Align, Axis, Finger, Key, Modifiers, ScrollSource, View, empty},
    };

    fn find_y<M>(
        node: &Node<M>,
        parent_y: f32,
        matches: &impl Fn(&crate::access::Access<M>) -> bool,
    ) -> Option<(f32, f32)> {
        let y = parent_y + node.place.y;
        if node
            .handlers
            .get()
            .and_then(|h| h.access.as_deref())
            .is_some_and(matches)
        {
            return Some((y, node.place.height));
        }
        node.children
            .iter()
            .find_map(|child| find_y(child, y, matches))
    }

    fn find_tabs<'a, M>(node: &'a Node<M>, parent: Frame, out: &mut Vec<(Frame, &'a Node<M>)>) {
        let frame = parent.of(node);
        if node
            .handlers
            .get()
            .and_then(|h| h.access.as_deref())
            .is_some_and(|a| a.role == Some(Role::Tab))
        {
            out.push((frame, node));
            return;
        }
        for (idx, child) in node.children.iter().enumerate() {
            find_tabs(child, frame.within_child(node, idx), out);
        }
    }

    fn find_close<M>(node: &Node<M>, parent: Frame) -> Option<(Frame, &Node<M>)> {
        let frame = parent.of(node);
        if node
            .handlers
            .get()
            .and_then(|h| h.access.as_deref())
            .and_then(|a| a.name.as_deref())
            == Some("Close")
        {
            return Some((frame, node));
        }
        node.children
            .iter()
            .enumerate()
            .find_map(|(idx, child)| find_close(child, frame.within_child(node, idx)))
    }

    fn find_key<M>(node: &Node<M>, target: Key) -> bool {
        node.key == Some(target) || node.children.iter().any(|child| find_key(child, target))
    }

    fn sent_opacity<M>(node: &Node<M>) -> f32 {
        match node.sent.group.as_ref() {
            Some((_, meridian_canvas::NodeData::Group(group))) => group.opacity,
            _ => panic!("missing sent group"),
        }
    }

    fn send_tap(
        fingers: &mut Fingers,
        root: &mut Node<usize>,
        by: Finger,
        (x, y): (f32, f32),
        now: std::time::Instant,
    ) -> Vec<usize> {
        let (mut told, mut lifts) = (Vec::new(), Vec::new());
        fingers.take(
            root,
            &Input::Down {
                by,
                x,
                y,
                keys: Modifiers::default(),
            },
            now,
            now,
            &mut told,
            &mut lifts,
        );
        fingers.take(root, &Input::Up { by }, now, now, &mut told, &mut lifts);
        told
    }

    fn send_move(
        fingers: &mut Fingers,
        root: &mut Node<usize>,
        (x, y): (f32, f32),
        now: std::time::Instant,
    ) {
        let (mut told, mut lifts) = (Vec::new(), Vec::new());
        fingers.take(
            root,
            &Input::Moved {
                by: Finger::Pointer,
                x,
                y,
            },
            now,
            now,
            &mut told,
            &mut lifts,
        );
        fingers.mark(root);
    }

    #[test]
    fn tab_bar_items_supports_leading_accent_tooltip_non_closable_and_hooks() {
        let items = [
            TabItem::new("Pinned")
                .closable(false)
                .accent([0.2, 0.6, 0.9, 1.0])
                .tooltip("Pinned tab")
                .leading(empty().min_size(10.0, 10.0).key("spin")),
            TabItem::new("Scratch"),
        ];
        let bar: View<i32> = tab_bar_items(
            items,
            0,
            |i| i32::try_from(i).unwrap_or(0),
            |i| 10 + i32::try_from(i).unwrap_or(0),
        )
        .on_new_tab(99)
        .on_new_tab_menu(|_, _| 100)
        .on_wheel(|dx, dy| (dx + dy) as i32)
        .into();
        let node = Node::new(bar);
        assert!(node.handlers.get().is_some_and(|h| h.wheel.is_some()));
    }

    #[test]
    fn tab_bar_measures_natural_width_fires_wheel_over_tabs_and_respects_focusable_false() {
        fn any_focusable<M>(node: &Node<M>) -> bool {
            node.focusable() || node.children.iter().any(any_focusable)
        }

        let make_bar = || -> View<i32> {
            tab_bar_items(
                [TabItem::new("One"), TabItem::new("Two")],
                0,
                |i| i32::try_from(i).unwrap_or(0),
                |i| 10 + i32::try_from(i).unwrap_or(0),
            )
            .on_new_tab(99)
            .on_wheel(|_, dy| if dy > 0.0 { 1 } else { -1 })
            .focusable(false)
            .into()
        };

        let mut measured = Node::new(make_bar());
        let mut typesetter = Typesetter::default();
        let (_, natural_w) = measured.measure(Axis::Across, None, &mut typesetter);
        assert!(
            natural_w > 200.0,
            "TabBar must measure wide enough for its tabs in Page::middle, got {natural_w}"
        );

        let mut node = drawn(make_bar(), 600.0, 60.0);
        let mut fingers = Fingers::default();
        let mut told = Vec::new();
        let mut lifts = Vec::new();
        let now = std::time::Instant::now();
        fingers.take(
            &mut node,
            &Input::Moved {
                by: Finger::Pointer,
                x: 60.0,
                y: 25.0,
            },
            now,
            now,
            &mut told,
            &mut lifts,
        );
        fingers.take(
            &mut node,
            &Input::Scroll {
                dx: 0.0,
                dy: 1.0,
                notches: true,
                keys: Modifiers::default(),
                source: ScrollSource::Wheel,
            },
            now,
            now,
            &mut told,
            &mut lifts,
        );
        assert_eq!(told, [1], "wheel over tabs should reach TabBar::on_wheel");

        assert!(
            !any_focusable(&node),
            "TabBar::focusable(false) must exclude tabs, close buttons, and new-tab button"
        );
    }

    #[test]
    fn tab_bar_hides_scrollbar_and_aligns_symmetrically_with_toolbar_capsules() {
        let overflowing: View<usize> = tab_bar_items(
            (0..6).map(|i| TabItem::new(format!("Document {i}"))),
            0,
            |i| i,
            |i| 100 + i,
        )
        .on_new_tab(99)
        .into();
        let node = drawn(overflowing, 260.0, 60.0);
        let scrolled = find_scroll(&node).expect("tab list scroll");
        assert!(scrolled.most > 0.0, "tabs should overflow at 260 px");
        assert!(
            !scrolled.has_bar(),
            "TabBar must hide horizontal scrollbar even when overflowing"
        );
        assert!(
            (node.place.height - CAPSULE).abs() < 0.01,
            "TabBar height must equal CAPSULE ({CAPSULE}), got {}",
            node.place.height
        );

        let fractional: View<()> = crate::centered_row(
            empty().min_size(60.0, CAPSULE),
            crate::scroll(
                Axis::Across,
                empty()
                    .min_size(120.4, CAPSULE)
                    .align(Align::Start, Align::Center),
            )
            .max_content_size(f32::INFINITY),
            empty().min_size(60.0, CAPSULE),
        );
        let centered_node = drawn(fractional, 500.0, CAPSULE);
        let centered_scroll = find_scroll(&centered_node).expect("centered scroll");
        assert!(
            centered_scroll.most.abs() < f32::EPSILON,
            "fractional natural width must not leave spurious scroll overflow, got {}",
            centered_scroll.most
        );

        let _loop = meridian_loop::Loop::new().expect("loop");
        let noop: std::rc::Rc<dyn Fn(crate::app_window::AppWindowMessage)> =
            std::rc::Rc::new(|_| {});
        let window = AppWindow::on_run(None, crate::About::default(), &noop);
        let bar = tab_bar_items([TabItem::new("First")], 0, |_| 1_u8, |_| 2_u8).on_new_tab(3);
        let body = Body::page(Page::new(empty::<u8>().expand()).middle(bar));
        let surface = window.managed_window(
            Key::of("main"),
            crate::surface::WindowOptions::default(),
            body,
            noop,
            std::rc::Rc::new(|| {}),
            1.0,
        );
        let root = drawn(surface.into_root(), 700.0, 400.0);
        let (tab_y, tab_h) = find_y(&root, 0.0, &|a| a.role == Some(Role::Tab)).expect("tab");
        let (menu_y, menu_h) =
            find_y(&root, 0.0, &|a| a.name.as_deref() == Some("Window Menu")).expect("window menu");
        assert!(
            (tab_y - menu_y).abs() < 0.01 && (tab_h - menu_h).abs() < 0.01,
            "tab ({tab_y}, {tab_h}) must align with Window Menu ({menu_y}, {menu_h})"
        );
        let (list_y, list_h) =
            find_y(&root, 0.0, &|a| a.role == Some(Role::TabList)).expect("tab list");
        assert!(
            list_y + list_h <= TOOLBAR + 0.01,
            "tab list ({list_y}..{}) must stay within TOOLBAR ({TOOLBAR})",
            list_y + list_h
        );
    }

    #[test]
    fn inactive_tab_close_button_is_hidden_until_hovered_and_ignores_unhovered_presses() {
        let bar: View<usize> = tab_bar_items(
            [TabItem::new("Active"), TabItem::new("Inactive")],
            0,
            |i| i,
            |i| 10 + i,
        )
        .into();
        let mut root = drawn(bar, 500.0, 50.0);

        let mut tabs = Vec::new();
        find_tabs(&root, Frame::SURFACE, &mut tabs);
        assert_eq!(tabs.len(), 2);
        let (_, active_close) = find_close(tabs[0].1, tabs[0].0).expect("active close");
        let (inactive_close_frame, inactive_close) =
            find_close(tabs[1].1, tabs[1].0).expect("inactive close");
        assert!((sent_opacity(active_close) - 1.0).abs() < f32::EPSILON);
        assert!(sent_opacity(inactive_close).abs() < f32::EPSILON);
        let close_pt = (
            inactive_close_frame.x + inactive_close.place.width / 2.0,
            inactive_close_frame.y + inactive_close.place.height / 2.0,
        );
        let label_pt = (
            tabs[1].0.x + 12.0,
            tabs[1].0.y + tabs[1].1.place.height / 2.0,
        );

        let mut fingers = Fingers::default();
        let now = std::time::Instant::now();
        assert_eq!(
            send_tap(&mut fingers, &mut root, Finger::Touch(1), close_pt, now),
            [1],
            "unhovered tap over inactive close button must activate tab instead of closing"
        );

        send_move(&mut fingers, &mut root, label_pt, now);
        let mut typesetter = Typesetter::default();
        let mut ids = Ids::default();
        let mut edits = Vec::new();
        drawn_with(&mut root, &mut typesetter, &mut ids, &mut edits);
        let mut tabs = Vec::new();
        find_tabs(&root, Frame::SURFACE, &mut tabs);
        let (_, hovered_close) = find_close(tabs[1].1, tabs[1].0).expect("hovered close");
        assert!((sent_opacity(hovered_close) - 1.0).abs() < f32::EPSILON);
        assert!(
            edits.iter().any(|edit| matches!(
                edit,
                Edit::Animate(a)
                    if a.channel == Channel::Opacity && (a.target[0] - 1.0).abs() < f32::EPSILON
            )),
            "revealing close button should fade smoothly"
        );

        send_move(&mut fingers, &mut root, close_pt, now);
        assert_eq!(
            send_tap(&mut fingers, &mut root, Finger::Pointer, close_pt, now),
            [11],
            "clicking revealed close button on hovered inactive tab must close it"
        );
    }

    #[test]
    fn keyed_tabs_spring_shuffle_and_recess_dragged_slot_preserving_width() {
        fn tab_row(node: &Node<usize>) -> &[Node<usize>] {
            &node.children[0].children[0].children[0].children
        }

        let make = |order: &[(&str, u64)], dragged: Option<usize>| -> View<usize> {
            let items = order.iter().map(|&(title, id)| TabItem::new(title).key(id));
            tab_bar_items(items, 0, |i| i, |i| 100 + i)
                .on_move(|i, _| 200 + i, |i| 300 + i)
                .dragged(dragged)
                .into()
        };

        let area = Place {
            x: 0.0,
            y: 0.0,
            width: 600.0,
            height: 50.0,
        };
        let mut typesetter = Typesetter::default();
        let mut ids = Ids::default();
        let mut root = Node::new(make(&[("Alpha", 10), ("Beta", 20), ("Gamma", 30)], None));
        let mut edits = Vec::new();
        root.allocate(area, &mut typesetter);
        drawn_with(&mut root, &mut typesetter, &mut ids, &mut edits);

        let initial_groups: Vec<_> = tab_row(&root)
            .iter()
            .map(|n| {
                (
                    n.key,
                    n.sent.group.as_ref().map(|(id, _)| *id),
                    n.place.width,
                )
            })
            .collect();
        assert_eq!(initial_groups.len(), 3);

        let mut gone = Vec::new();
        root.update(
            make(&[("Beta", 20), ("Alpha", 10), ("Gamma", 30)], Some(1)),
            &mut gone,
        );
        edits.clear();
        root.allocate(area, &mut typesetter);
        drawn_with(&mut root, &mut typesetter, &mut ids, &mut edits);

        let moved_row = tab_row(&root);
        assert_eq!(
            moved_row[0].sent.group.as_ref().map(|(id, _)| *id),
            initial_groups[1].1,
            "Beta must keep its node and canvas group across reorder"
        );
        assert_eq!(
            moved_row[1].sent.group.as_ref().map(|(id, _)| *id),
            initial_groups[0].1,
            "Alpha must keep its node and canvas group across reorder"
        );
        assert!(
            (moved_row[1].place.width - initial_groups[1].2).abs() < 1e-3,
            "recessed dragged tab slot must preserve exact slot width: got {}, expected {}",
            moved_row[1].place.width,
            initial_groups[1].2
        );

        let beta_group = initial_groups[1].1.expect("beta group");
        let alpha_group = initial_groups[0].1.expect("alpha group");
        let swift = Spring::SWIFT.response as f32;
        for (name, group) in [("Beta", beta_group), ("Alpha", alpha_group)] {
            assert!(
                edits.iter().any(|edit| matches!(
                    edit,
                    Edit::Animate(anim)
                        if anim.node == group
                            && anim.channel == Channel::Translation
                            && matches!(anim.curve, Curve::Spring { response } if (response - swift).abs() < 1e-4)
                )),
                "{name} must glide on Spring::SWIFT Translation after keyed reorder"
            );
        }

        let slot_capsule = &moved_row[1].children[0];
        let slot_face = &slot_capsule.children[0];
        assert!(
            (slot_face.look.opacity - 1.0).abs() < f32::EPSILON,
            "in-bar dragged tab stays visible inside its slot with no phantom placeholder"
        );
    }

    #[test]
    fn modified_pinned_subtitle_icon_and_middle_click_behavior() {
        let bar: View<usize> = tab_bar_items(
            [
                TabItem::new("main.rs")
                    .subtitle("src/")
                    .icon("text-x-generic-symbolic")
                    .modified(true)
                    .tooltip("/workspace/src/main.rs"),
                TabItem::new("README.md").pinned(true),
            ],
            0,
            |i| i,
            |i| 10 + i,
        )
        .on_context_menu(|i, _, _| 20 + i)
        .into();
        let root = drawn(bar, 500.0, 50.0);
        assert!(
            (root.place.height - CAPSULE).abs() < 0.01,
            "subtitle must not grow TabBar beyond CAPSULE ({CAPSULE}), got {}",
            root.place.height
        );

        let mut tabs = Vec::new();
        find_tabs(&root, Frame::SURFACE, &mut tabs);
        assert_eq!(tabs.len(), 2);
        assert!(find_key(tabs[0].1, Key::of("modified-dot")));
        assert!(!find_key(tabs[1].1, Key::of("modified-dot")));
        assert!(find_close(tabs[0].1, tabs[0].0).is_some());
        assert!(
            find_close(tabs[1].1, tabs[1].0).is_none(),
            "pinned tab must not render a close button"
        );

        let tree = access::tree(&root, (Role::Window, ""), None, &[]);
        let tab_list = tree
            .nodes
            .iter()
            .find(|(_, n)| n.role() == accesskit::Role::TabList);
        assert!(tab_list.is_some(), "TabBar must expose Role::TabList");
        let main_node = tree
            .nodes
            .iter()
            .find(|(_, n)| n.role() == accesskit::Role::Tab && n.label() == Some("main.rs"))
            .map(|(_, n)| n)
            .expect("main.rs tab");
        assert_eq!(main_node.is_selected(), Some(true));
        assert_eq!(main_node.description(), Some("Unsaved changes"));
        let readme_node = tree
            .nodes
            .iter()
            .find(|(_, n)| n.role() == accesskit::Role::Tab && n.label() == Some("README.md"))
            .map(|(_, n)| n)
            .expect("README.md tab");
        assert_eq!(readme_node.is_selected(), Some(false));
        assert_eq!(readme_node.description(), Some("Pinned"));

        let main_pt = (tabs[0].0.x + 20.0, tabs[0].0.y + 15.0);
        let pinned_pt = (tabs[1].0.x + 20.0, tabs[1].0.y + 15.0);
        assert_eq!(
            middle(&root, main_pt),
            Some(10),
            "middle-click on closable tab must emit close"
        );
        assert_eq!(
            middle(&root, pinned_pt),
            None,
            "middle-click on pinned tab must not emit close"
        );
        assert!(
            matches!(
                secondary(&root, main_pt.0, main_pt.1),
                Some(Secondary::Tell(20))
            ),
            "secondary click on tab must reach on_context_menu"
        );
    }

    #[test]
    fn auto_hide_collapses_single_tab_bar_and_shows_multiple_tabs() {
        let single: View<usize> = tab_bar(["Only"], 0, |i| i, |i| 10 + i)
            .auto_hide(true)
            .on_new_tab(99)
            .into();
        let single_root = drawn(single, 400.0, 50.0);
        assert!(
            single_root.place.height.abs() < f32::EPSILON,
            "auto_hide with 1 tab must collapse height to 0, got {}",
            single_root.place.height
        );
        let single_tree = access::tree(&single_root, (Role::Window, ""), None, &[]);
        assert!(
            !single_tree
                .nodes
                .iter()
                .any(|(_, n)| n.role() == accesskit::Role::TabList),
            "auto-hidden tab bar must be hidden from accessibility"
        );

        let multi: View<usize> = tab_bar(["First", "Second"], 0, |i| i, |i| 10 + i)
            .auto_hide(true)
            .into();
        let multi_root = drawn(multi, 400.0, 50.0);
        assert!(
            (multi_root.place.height - CAPSULE).abs() < 0.01,
            "auto_hide with 2 tabs must show at CAPSULE height"
        );
    }

    #[derive(Clone, Debug, PartialEq, Eq)]
    enum DocAction {
        Select(usize),
        Close(usize),
        CloseOthers(usize),
        MoveToNewWindow(usize),
        NewTab,
    }

    struct DocTabs {
        docs: Vec<(String, bool, bool)>,
        active: usize,
        auto_hide: bool,
        events: Vec<DocAction>,
    }

    impl Component for DocTabs {
        type Message = DocAction;

        fn update(&mut self, msg: DocAction) {
            self.events.push(msg.clone());
            match msg {
                DocAction::Select(at) => {
                    if at < self.docs.len() {
                        self.active = at;
                    }
                }
                DocAction::Close(at) => {
                    if at < self.docs.len() {
                        self.docs.remove(at);
                        if self.active >= self.docs.len() {
                            self.active = self.docs.len().saturating_sub(1);
                        }
                    }
                }
                DocAction::CloseOthers(keep) => {
                    if keep < self.docs.len() {
                        let kept = self.docs.remove(keep);
                        self.docs = vec![kept];
                        self.active = 0;
                    }
                }
                DocAction::MoveToNewWindow(_) => {}
                DocAction::NewTab => {
                    let next = self.docs.len() + 1;
                    self.docs.push((format!("Untitled {next}"), false, false));
                    self.active = self.docs.len() - 1;
                }
            }
        }

        fn view(&self, _: &Context) -> Vec<Surface<DocAction>> {
            let items = self
                .docs
                .iter()
                .enumerate()
                .map(|(at, (title, modified, pinned))| {
                    TabItem::new(title.clone())
                        .key(at)
                        .modified(*modified)
                        .pinned(*pinned)
                });
            let bar = tab_bar_items(items, self.active, DocAction::Select, DocAction::Close)
                .on_new_tab(DocAction::NewTab)
                .auto_hide(self.auto_hide)
                .tab_menu(|at| {
                    vec![
                        vec![MenuItem::new(
                            "Move Tab to New Window",
                            DocAction::MoveToNewWindow(at),
                        )],
                        vec![
                            MenuItem::new("Close Others", DocAction::CloseOthers(at)),
                            MenuItem::new("Close", DocAction::Close(at)),
                        ],
                    ]
                });
            vec![layer("tabs", LayerOptions::default(), bar)]
        }
    }

    #[test]
    fn driver_selects_closes_creates_and_runs_tab_context_menu_actions() {
        let mut driver = Driver::new(|_| DocTabs {
            docs: vec![
                ("lib.rs".to_owned(), true, false),
                ("main.rs".to_owned(), false, false),
                ("Cargo.toml".to_owned(), false, true),
            ],
            active: 0,
            auto_hide: false,
            events: Vec::new(),
        });

        driver.press_as(Role::Tab, "main.rs");
        assert_eq!(driver.with(|s| s.active), 1);

        driver.press("New Tab");
        assert_eq!(driver.with(|s| s.docs.len()), 4);
        assert_eq!(driver.with(|s| s.active), 3);
        assert!(driver.shows("Untitled 4"));

        // 4 tabs exist (Cargo.toml is pinned so only 3 Close buttons exist); close Untitled 4.
        driver.press_nth("Close", 2);
        assert_eq!(driver.with(|s| s.docs.len()), 3);
        assert!(!driver.shows("Untitled 4"));

        // Open native tab context menu and trigger Move Tab to New Window.
        driver.open_context_menu("lib.rs");
        assert!(driver.shows("Move Tab to New Window"));
        driver.press("Move Tab to New Window");
        assert_eq!(
            driver.with(|s| s.events.last().cloned()),
            Some(DocAction::MoveToNewWindow(0))
        );

        // Open context menu again and trigger Close Others.
        driver.open_context_menu("lib.rs");
        driver.press("Close Others");
        assert_eq!(driver.with(|s| s.docs.len()), 1);
        assert_eq!(driver.with(|s| s.docs[0].0.clone()), "lib.rs");
    }

    fn collect_tab_glass<M>(node: &Node<M>, out: &mut Vec<meridian_canvas::Glass>) {
        if let Some((_, meridian_canvas::NodeData::Glass(glass))) = &node.sent.glass {
            out.push(*glass);
        }
        for child in &node.children {
            collect_tab_glass(child, out);
        }
    }

    fn group_x<M>(node: &Node<M>) -> f32 {
        match node.sent.group.as_ref() {
            Some((_, meridian_canvas::NodeData::Group(group))) => group.translation.x,
            _ => panic!("missing sent group"),
        }
    }

    fn assert_tab_bar_glass_count<M>(
        root: &Node<M>,
        styled: &meridian_style::Style,
        expected: usize,
        context: &str,
    ) {
        let mut sent_glass = Vec::new();
        collect_tab_glass(root, &mut sent_glass);
        assert_eq!(sent_glass.len(), expected, "{context}");
        if expected > 0 {
            let expected_frost = styled.glass(meridian_style::Tier::Bar).frost;
            for glass in &sent_glass {
                assert_eq!(glass.frost, expected_frost);
                assert!(glass.frost > 0);
                assert!(!glass.behind_window);
            }
        }
    }

    fn assert_dragged_tab_lens<M>(dragged_pill: &Node<M>, styled: &meridian_style::Style) {
        let expected_shadow = crate::controls::cast(styled.lens().depth);
        assert!(
            matches!(
                &dragged_pill.sent.shadow,
                Some((_, meridian_canvas::NodeData::Shadow(shadow)))
                    if (shadow.blur - expected_shadow.blur).abs() < 1e-4
                        && shadow
                            .color
                            .iter()
                            .zip(expected_shadow.color)
                            .all(|(a, b)| (a - b).abs() < 1e-4)
            ),
            "in-bar dragged tab must lift into the drag lens shadow"
        );
        assert!(
            matches!(
                &dragged_pill.sent.group,
                Some((_, meridian_canvas::NodeData::Group(group)))
                    if group.scale.x > 1.0 && group.scale.y > 1.0
            ),
            "in-bar dragged tab must keep drag lens lift scale"
        );
    }

    fn assert_in_bar_tab_drag(app_glass: bool) {
        use std::time::{Duration, Instant};

        let area = Place {
            x: 0.0,
            y: 0.0,
            width: 600.0,
            height: 50.0,
        };
        let styled = meridian_style::Style::new(meridian_style::Choices {
            app: true,
            glass: true,
            glass_apps: app_glass,
            ..meridian_style::Choices::default()
        });
        let make = |dragged: Option<usize>| -> View<usize> {
            let items = [
                TabItem::new("Alpha").key(10_u64),
                TabItem::new("Beta").key(20_u64),
                TabItem::new("Gamma").key(30_u64),
            ];
            let bar: View<usize> = tab_bar_items(items, 0, |i| i, |i| 100 + i)
                .on_move(|i, _| 200 + i, |i| 300 + i)
                .dragged(dragged)
                .on_detach(|i| 400 + i)
                .into();
            bar.styled_in(&styled)
        };
        let mut root = Node::new(make(None));
        let mut typesetter = Typesetter::default();
        let mut ids = Ids::default();
        let mut edits = Vec::new();
        root.allocate(area, &mut typesetter);
        drawn_with(&mut root, &mut typesetter, &mut ids, &mut edits);

        let expected_glass = if app_glass { 3 } else { 0 };
        assert_tab_bar_glass_count(
            &root,
            &styled,
            expected_glass,
            "tab_bar at rest must emit Tier::Bar glass per tab iff app_glass is on",
        );

        let mut tabs = Vec::new();
        find_tabs(&root, Frame::SURFACE, &mut tabs);
        let start = (tabs[0].0.x + 24.0, tabs[0].0.y + 14.0);
        let initial_x = group_x(&root.children[0].children[0].children[0].children[0]);

        let mut fingers = Fingers::default();
        let t0 = Instant::now();
        let (mut told, mut lifts) = (Vec::new(), Vec::new());
        fingers.take(
            &mut root,
            &Input::Down {
                by: Finger::Pointer,
                x: start.0,
                y: start.1,
                keys: Modifiers::default(),
            },
            t0,
            t0,
            &mut told,
            &mut lifts,
        );
        fingers.take(
            &mut root,
            &Input::Moved {
                by: Finger::Pointer,
                x: start.0 + 70.0,
                y: start.1,
            },
            t0 + Duration::from_millis(16),
            t0 + Duration::from_millis(16),
            &mut told,
            &mut lifts,
        );
        assert_eq!(lifts.len(), 0, "in-bar drag must not detach early");
        edits.clear();
        drawn_with(&mut root, &mut typesetter, &mut ids, &mut edits);

        root.update(make(Some(0)), &mut Vec::new());
        root.allocate(area, &mut typesetter);
        fingers.mark(&mut root);
        edits.clear();
        drawn_with(&mut root, &mut typesetter, &mut ids, &mut edits);

        let tab_row = &root.children[0].children[0].children[0];
        let dragged_slot = &tab_row.children[0];
        let dragged_pill = &dragged_slot.children[0];
        let dragged_face = &dragged_pill.children[0];
        let dragged_group = dragged_slot.sent.group.as_ref().map(|(id, _)| *id);
        assert_eq!(tab_row.sent.children.last().copied(), dragged_group);
        assert!((sent_opacity(dragged_slot) - 1.0).abs() < f32::EPSILON);
        assert!((sent_opacity(dragged_face) - 1.0).abs() < f32::EPSILON);
        assert!(group_x(dragged_slot) > initial_x + 40.0);

        assert_tab_bar_glass_count(&root, &styled, expected_glass, "in-bar drag glass count");
        if app_glass {
            assert_dragged_tab_lens(dragged_pill, &styled);
        }

        assert_tab_tear_off_is_solid(&mut fingers, &mut root, &styled, start, t0);
    }

    fn assert_tab_tear_off_is_solid(
        fingers: &mut Fingers,
        root: &mut Node<usize>,
        styled: &meridian_style::Style,
        start: (f32, f32),
        t0: std::time::Instant,
    ) {
        let (mut told, mut lifts) = (Vec::new(), Vec::new());
        let when = t0 + std::time::Duration::from_millis(32);
        let moved = Input::Moved {
            by: Finger::Pointer,
            x: start.0 + 70.0,
            y: start.1 + 72.0,
        };
        fingers.take(root, &moved, when, when, &mut told, &mut lifts);
        assert_eq!(lifts.len(), 1, "crossing tear-off threshold must lift");
        let preview = (lifts[0].icon)(&lifts[0].lifting).styled_in(styled);
        let preview_root = drawn(preview, 220.0, 50.0);
        let mut preview_glass = Vec::new();
        collect_tab_glass(&preview_root, &mut preview_glass);
        assert_eq!(preview_glass.len(), 0, "tear-off preview must stay solid");
    }

    #[test]
    fn in_bar_tab_drag_translates_actual_tab_with_frosted_glass_and_solid_tear_off() {
        assert_in_bar_tab_drag(true);
        assert_in_bar_tab_drag(false);
    }

    fn assert_glass_tab_face(
        face: &Node<usize>,
        style: &meridian_style::Style,
        scheme: meridian_style::Scheme,
        chosen: bool,
    ) {
        use crate::view::Paint;
        use meridian_style::Scheme;

        if chosen {
            let (fill, hover, pressed) = match scheme {
                Scheme::Light => (0.12, 0.16, 0.20),
                Scheme::Dark => (0.14, 0.18, 0.22),
            };
            assert_eq!(face.look.fill, Some(Paint::Foreground(fill).into()));
            assert_eq!(face.look.hovered, Some(Paint::Foreground(hover).into()));
            assert_eq!(face.look.pressed, Some(Paint::Foreground(pressed).into()));
            assert_eq!(face.look.border, Some((1.0, style.inset().rim.into())));
        } else {
            assert_eq!(face.look.fill, None);
            assert_eq!(face.look.hovered, Some(Paint::Foreground(0.08).into()));
            assert_eq!(face.look.pressed, Some(Paint::Foreground(0.14).into()));
            assert_eq!(face.look.border, None);
        }
    }

    fn assert_glass_tab_bar(scheme: meridian_style::Scheme, shadows: bool) {
        use crate::view::Glass;
        use crate::view::widget::material::surface_glass;
        use meridian_style::{Choices, Style, Tier};

        let style = Style::new(Choices {
            app: true,
            scheme,
            glass: true,
            glass_apps: true,
            shadows,
            ..Choices::default()
        });
        let bar = View::from(
            tab_bar(
                ["Alpha", "Beta", "Gamma", "Delta", "Epsilon"],
                1,
                |i| i,
                |i| 10 + i,
            )
            .on_new_tab(99),
        )
        .styled_in(&style);
        let root = drawn(bar, 1100.0, 50.0);

        let expected_glass = Glass::for_tier(&style, Tier::Bar);
        let expected_tokens = surface_glass(&style, Tier::Bar);
        let expected_shadow = shadows.then(|| crate::controls::cast(style.shadows.bar));

        let tab_pills = &root.children[0].children[0].children[0].children;
        assert_eq!(tab_pills.len(), 5);
        for (index, pill) in tab_pills.iter().enumerate() {
            assert_eq!(pill.look.glass, Some(expected_glass));
            assert_eq!(pill.look.fill, Some(expected_tokens.fill.into()));
            assert_eq!(
                pill.look.foreground,
                Some(expected_tokens.foreground.into())
            );
            assert_eq!(pill.look.border, None);
            assert_eq!(pill.look.box_shadow, expected_shadow);
            assert_eq!(
                pill.look.held_lens,
                crate::lens::HeldLens::tab_capsule(&style)
            );
            assert_glass_tab_face(&pill.children[0], &style, scheme, index == 1);
        }

        let new_tab = &root.children[1];
        assert_eq!(new_tab.look.glass, Some(expected_glass));
        assert_eq!(new_tab.look.fill, Some(expected_tokens.fill.into()));
        assert_eq!(
            new_tab.look.foreground,
            Some(expected_tokens.foreground.into())
        );
        assert_eq!(new_tab.look.border, None);
        assert_eq!(new_tab.look.box_shadow, expected_shadow);

        assert_tab_bar_glass_count(&root, &style, 6, "5 tabs + new-tab button glass");
    }

    #[test]
    fn floating_tabs_use_tier_bar_app_glass_in_dark_and_light_schemes_with_crisp_states() {
        for scheme in [meridian_style::Scheme::Dark, meridian_style::Scheme::Light] {
            for shadows in [true, false] {
                assert_glass_tab_bar(scheme, shadows);
            }
        }
    }

    fn assert_solid_tab_bar(
        scheme: meridian_style::Scheme,
        glass: bool,
        glass_apps: bool,
        shadows: bool,
    ) {
        use crate::view::Paint;
        use meridian_style::{Choices, Style};

        let style = Style::new(Choices {
            app: true,
            scheme,
            glass,
            glass_apps,
            shadows,
            ..Choices::default()
        });
        let bar = View::from(tab_bar(["Alpha", "Beta"], 0, |i| i, |i| 10 + i).on_new_tab(99))
            .styled_in(&style);
        let root = drawn(bar, 600.0, 50.0);

        let expected_shadow = shadows.then(|| crate::controls::cast(style.shadows.bar));
        let tab_pills = &root.children[0].children[0].children[0].children;
        assert_eq!(tab_pills.len(), 2);
        for (index, pill) in tab_pills.iter().enumerate() {
            assert_eq!(pill.look.glass, None);
            assert_eq!(pill.look.fill, Some(style.sidebar.background.into()));
            assert_eq!(pill.look.foreground, Some(style.sidebar.foreground.into()));
            assert_eq!(pill.look.border, Some((1.0, style.sidebar.rim.into())));
            assert_eq!(pill.look.box_shadow, expected_shadow);
            assert_eq!(pill.look.held_lens, None);

            let face = &pill.children[0];
            let (fill, hover, pressed) = if index == 0 {
                (Some(Paint::Foreground(0.10).into()), 0.14, 0.18)
            } else {
                (None, 0.06, 0.12)
            };
            assert_eq!(face.look.fill, fill);
            assert_eq!(face.look.hovered, Some(Paint::Foreground(hover).into()));
            assert_eq!(face.look.pressed, Some(Paint::Foreground(pressed).into()));
            assert_eq!(face.look.border, None);
        }

        assert_tab_bar_glass_count(&root, &style, 0, "solid fallback emits zero glass");
    }

    #[test]
    fn floating_tabs_fall_back_to_solid_surface_and_rim_when_app_glass_off() {
        for scheme in [meridian_style::Scheme::Dark, meridian_style::Scheme::Light] {
            for (glass, glass_apps) in [(true, false), (false, true)] {
                for shadows in [true, false] {
                    assert_solid_tab_bar(scheme, glass, glass_apps, shadows);
                }
            }
        }
    }
}
