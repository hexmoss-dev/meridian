//! Going between an app's pages: pages pushed one over another and taken
//! back, a list beside what is open in it on a wide window, and what a
//! page shows when it has nothing to show.

use meridian_text::{Font, Weight};
use std::rc::Rc;

use meridian_motion::{MotionStyle, Spring};
use meridian_style::Tier;

use crate::{
    IntoView, WidgetAccess, WidgetInput, WidgetLayout, WidgetLook, WidgetMotion,
    access::Role,
    button::{button, icon_button},
    i18n::tr,
    menu::MenuItem,
    paint,
    view::{Align, Axis, Insets, Length, Paint, View, Widget, carousel, icon, label},
};

pub(crate) const CORNER_ROOM: f32 = crate::app_window::INSET;
/// How large an empty state's icon is, the room between its parts, and
/// how wide its description runs at most.
pub(crate) const EMPTY_STATE_ICON: f32 = 64.0;
pub(crate) const EMPTY_STATE_SPACING: f32 = 12.0;
pub(crate) const EMPTY_STATE_SIDES: f32 = 24.0;
pub(crate) const EMPTY_STATE_WIDTH: f32 = 360.0;
pub(crate) const EMPTY_STATE_MARKER: &str = "\0empty-state-icon";
pub(crate) const CAPSULE_ROOM: f32 = 3.0;
pub(crate) const CAPSULE: f32 = crate::button::SMALL + 2.0 * CAPSULE_ROOM;
#[cfg(all(feature = "testing", feature = "own-drawing"))]
pub(crate) const CAPSULE_RADIUS: f32 = crate::button::REGULAR_RADIUS;

pub(crate) fn capsule_height() -> f32 {
    crate::density::density_metrics().capsule_height
}

pub(crate) fn capsule_radius() -> f32 {
    crate::density::density_metrics().capsule_radius
}
/// A mark of an index bar: how wide, and how tall at least.
pub(crate) const INDEX_WIDTH: f32 = 20.0;
pub(crate) const INDEX_MARK: f32 = 16.0;
pub(crate) const CRUMB_ARROW: f32 = 12.0;
/// The pill of actions on what is chosen: how tall, how far from a
/// window's sides and bottom, how wide at most, how far its actions are
/// inside its ends, and how large their symbols are.
pub(crate) const PILL: f32 = 60.0;
pub(crate) const PILL_SIDES: f32 = 14.0;
pub(crate) const PILL_BOTTOM: f32 = 12.0;
pub(crate) const PILL_MOST: f32 = 420.0;
pub(crate) const PILL_ROOM: f32 = CAPSULE_ROOM;
pub(crate) const PILL_SYMBOL: f32 = 18.0;
const PILL_FONT: Font = Font::SMALL.weight(Weight::SEMI_BOLD);

pub(crate) fn action_pill_clearance_for(bottom_safe_area: f32) -> f32 {
    let safe = if bottom_safe_area.is_finite() {
        bottom_safe_area.max(0.0)
    } else {
        0.0
    };
    PILL + PILL_BOTTOM + crate::app_window::BOTTOM_BAR_INSET + safe
}

pub(crate) fn action_pill_clearance_at(corner_scale: f32) -> f32 {
    let scale = if corner_scale.is_finite() {
        corner_scale.max(0.0)
    } else {
        1.0
    };
    let gap = crate::app_window::window_inset(scale).max(crate::app_window::BOTTOM_BAR_INSET);
    PILL + PILL_BOTTOM + gap
}

/// `stacked` pages shown one over another, the last on top. Each one
/// pushed has a back button at its top left; it, a finger or the pointer
/// dragging the page right, Escape and Alt+Left take it back, telling what
/// `back` makes of how many pages are left.
#[track_caller]
pub fn navigation<M: 'static>(
    stacked: impl IntoIterator<Item = impl IntoView<M>>,
    back: impl Fn(usize) -> M + 'static,
) -> View<M> {
    let back: Rc<dyn Fn(usize) -> M> = Rc::new(back);
    let raw: Vec<View<M>> = stacked.into_iter().map(Into::into).collect();
    let top = raw.len().saturating_sub(1);
    let stacked: Vec<View<M>> = raw
        .into_iter()
        .enumerate()
        .map(|(at, page)| {
            let page_key = page.key;
            let page = if at == 0 {
                page
            } else {
                let button = View::from(
                    icon_button("go-previous-symbolic", tr!("back"))
                        .floating()
                        .on_press(back(at))
                        .align(Align::Start, Align::Start)
                        .margin(Insets::all(CORNER_ROOM)),
                )
                .styled_layout(|layout, _, style| {
                    layout.margin =
                        Insets::all(crate::app_window::window_inset(style.corner_scale));
                });
                crate::overlay![page, button].into()
            };
            style_stacked_page_keyed(page, at, page_key, at < top)
        })
        .collect();
    let turned = Rc::clone(&back);
    let shown = carousel(Axis::Across, stacked)
        .page(top)
        .on_page_settled(move |at| turned(at + 1));
    if top == 0 {
        return shown.into();
    }
    shown
        .shortcut("Escape", back(top))
        .shortcut("<Alt>Left", back(top))
        .into()
}

pub(crate) fn style_stacked_page<M>(page: View<M>, depth: usize, buried: bool) -> View<M> {
    let page_key = page.key;
    style_stacked_page_keyed(page, depth, page_key, buried)
}

pub(crate) fn style_stacked_page_keyed<M>(
    page: View<M>,
    depth: usize,
    page_key: Option<crate::view::Key>,
    buried: bool,
) -> View<M> {
    let page = page.animate(Spring::SMOOTH).styled(move |look, style| {
        if buried {
            style_buried_page(look, style.motion_style);
        } else if depth > 0 {
            style_pushed_page(look, style, depth, page_key);
        }
    });
    if buried {
        page.enabled(false).hidden_from_access()
    } else {
        page
    }
}

fn style_buried_page(look: &mut crate::view::Look, motion_style: MotionStyle) {
    look.keep_opacity_when_disabled = true;
    look.spatial_pose = Some(match motion_style {
        MotionStyle::DepthPeel => (0.94, meridian_canvas::Point::default()),
        MotionStyle::MagneticFan => (1.0, meridian_canvas::Point { x: 24.0, y: 0.0 }),
        MotionStyle::StackLift => (1.0, meridian_canvas::Point { x: 12.0, y: 0.0 }),
    });
}

fn style_pushed_page(
    look: &mut crate::view::Look,
    style: &meridian_style::Style,
    depth: usize,
    page_key: Option<crate::view::Key>,
) {
    let key = crate::view::Key::of(("nav-push", depth, page_key));
    match style.motion_style {
        MotionStyle::DepthPeel => {}
        MotionStyle::MagneticFan => {
            look.arrival = Some(crate::view::Arrival {
                from: meridian_canvas::Point { x: 18.0, y: 0.0 },
                scale: 1.0,
                opacity: Some(0.92),
                turn: None,
                lift: 0.0,
                key,
            });
        }
        MotionStyle::StackLift => {
            look.arrival = Some(crate::view::Arrival {
                from: meridian_canvas::Point { x: 0.0, y: 10.0 },
                scale: 1.0,
                opacity: Some(0.94),
                turn: None,
                lift: 0.0,
                key,
            });
        }
    }
}

/// What a page shows in place of what it has none of, from
/// [`empty_state`]: an icon large and dim, a title, and what to do about
/// it.
#[must_use]
pub struct EmptyState<M> {
    column: View<M>,
    icon_name: String,
    title: String,
    description: String,
    action: Option<(String, M)>,
}

/// `icon_name` large and dim over `title`, in place of what a page has
/// none of.
#[doc(alias = "placeholder")]
#[track_caller]
pub fn empty_state<M>(icon_name: impl Into<String>, title: impl Into<String>) -> EmptyState<M> {
    EmptyState {
        column: crate::column(Vec::<View<M>>::new())
            .padding(Insets::x(EMPTY_STATE_SIDES))
            .align(Align::Center, Align::Center)
            .expand()
            .into(),
        icon_name: icon_name.into(),
        title: title.into(),
        description: String::new(),
        action: None,
    }
}

impl<M> EmptyState<M> {
    /// What to do about it, under its title; none while empty.
    pub fn description(mut self, description: impl Into<String>) -> Self {
        self.description = description.into();
        self
    }

    /// A suggested button under the description that fills or resolves the empty state.
    pub fn action(mut self, label: impl Into<String>, pressed: M) -> Self {
        self.action = Some((label.into(), pressed));
        self
    }
}

impl<M> From<EmptyState<M>> for View<M> {
    fn from(empty_state: EmptyState<M>) -> Self {
        let EmptyState {
            mut column,
            icon_name,
            title,
            description,
            action,
        } = empty_state;
        let parts = crate::column![
            icon(&icon_name, EMPTY_STATE_ICON)
                .opacity(0.5)
                .align(Align::Center, Align::Start)
                .key(EMPTY_STATE_MARKER),
            label(title)
                .font(Font::TITLE)
                .wrap()
                .centered()
                .max_text_width(EMPTY_STATE_WIDTH)
                .align(Align::Center, Align::Start),
            ..(!description.is_empty()).then(|| label(description)
                .wrap()
                .centered()
                .opacity(0.7)
                .max_text_width(EMPTY_STATE_WIDTH)
                .align(Align::Center, Align::Start)),
            ..action.map(|(text, pressed)| button(text)
                .suggested()
                .on_press(pressed)
                .align(Align::Center, Align::Start)
                .margin(Insets {
                    top: 6.0,
                    ..Insets::default()
                })),
        ]
        .spacing(EMPTY_STATE_SPACING);
        column.kind = View::from(parts).kind;
        column
    }
}

impl<M> IntoView<M> for EmptyState<M> {}

impl<M> Widget for EmptyState<M> {
    type Message = M;

    fn with_view(self, change: impl FnOnce(View<M>) -> View<M>) -> Self {
        Self {
            column: change(self.column),
            ..self
        }
    }
}

/// Short marks down the side of a long list, as the first letters of its
/// sections: each tells what `pick` makes of its index as the pointer
/// presses it, and as a finger lands on the marks and slides along them.
#[track_caller]
pub fn index_bar<M: 'static>(
    marks: impl IntoIterator<Item = impl Into<String>>,
    pick: impl Fn(usize) -> M + 'static,
) -> View<M> {
    let marks: Vec<String> = marks.into_iter().map(Into::into).collect();
    let count = marks.len();
    let pick = Rc::new(pick);
    let shown: Vec<View<M>> = marks
        .into_iter()
        .enumerate()
        .map(|(at, mark)| {
            label(mark.clone())
                .font(Font::SMALL)
                .align(Align::Center, Align::Center)
                .min_size(INDEX_WIDTH, INDEX_MARK)
                .on_press(pick(at))
                .accessible_name(mark)
                .key(at)
                .into()
        })
        .collect();
    crate::column(shown)
        .align(Align::End, Align::Center)
        .on_touch(move |touch| {
            if !matches!(
                touch.phase,
                crate::view::Phase::Down | crate::view::Phase::Moved
            ) || count == 0
                || touch.height <= 0.0
            {
                return None;
            }
            let along = (touch.y / touch.height).clamp(0.0, 1.0);
            let at = ((along * count as f32) as usize).min(count - 1);
            Some(pick(at))
        })
        .into()
}

/// A section of a long list, as the contacts under one letter: `title`
/// over `rows` in a card list. Its heading stays at the top of the list
/// as the list scrolls, on the window's own color so the rows going by
/// under it are hidden, until the section's last row goes past it.
#[track_caller]
pub fn list_section<M: 'static>(
    title: impl Into<String>,
    rows: impl IntoIterator<Item = impl IntoView<M>>,
) -> View<M> {
    let title: String = title.into();
    let heading = crate::overlay![
        label(title.clone())
            .font(Font::HEADING)
            .ellipsize()
            .align(Align::Start, Align::Center)
            .margin(Insets {
                left: crate::rows::ROW_SIDES,
                right: crate::rows::ROW_SIDES,
                bottom: crate::preferences::SECTION_SPACING,
                ..Insets::default()
            })
    ]
    .min_size(
        0.0,
        crate::preferences::SINGLE_LINE_HEADER + crate::preferences::SECTION_SPACING,
    )
    .background(paint::WINDOW)
    .sticky();
    crate::column![heading, crate::card_list(rows)]
        .role(Role::Group)
        .accessible_name(title)
        .into()
}

/// Small buttons together on a capsule floating over a page, as on a
/// window's toolbar: as tall as a button at the regular size, its room
/// round them between them too, so one lit under the pointer stays clear
/// of one chosen beside it. Each [`Button`](crate::Button) is styled for the
/// toolbar through [`ToolbarItem`](crate::ToolbarItem).
#[track_caller]
pub fn capsule<M>(buttons: impl IntoIterator<Item = impl crate::ToolbarItem<M>>) -> View<M> {
    let buttons = buttons
        .into_iter()
        .map(crate::ToolbarItem::into_toolbar_item);
    pill(
        crate::row(buttons).spacing(CAPSULE_ROOM),
        Insets::all(CAPSULE_ROOM),
    )
}

/// `content` on a floating surface over a page with the bar fill, rim, shadow,
/// and capsule rounding, `room` in from its edges, without clamping its height.
/// Use [`pill`] for toolbar-height controls.
#[track_caller]
pub fn floating_surface<M>(content: impl IntoView<M>, room: impl Into<Insets>) -> View<M> {
    over_page(crate::overlay![content.into().margin(room)]).radius(capsule_radius())
}

/// `content` centered inside a circular floating surface of `diameter`
/// logical pixels over a page (such as a camera shutter or media OSD control),
/// sharing `Tier::Bar` App Glass, the bar shadow when shadows are enabled, and
/// a solid fallback with a 1 px hairline rim when glass is off.
#[track_caller]
pub fn floating_circle<M>(content: impl IntoView<M>, diameter: impl Into<Length>) -> View<M> {
    let size = diameter.into().0.max(0.0);
    over_page(crate::overlay![
        content.into().align(Align::Center, Align::Center)
    ])
    .min_size(size, size)
    .max_width(size)
    .max_height(size)
    .radius(size / 2.0)
    .clip()
}

/// Circular floating icon button over a page (such as a camera or media OSD
/// control) sized to the toolbar capsule height, sharing `Tier::Bar` App Glass,
/// hover and press fills, the bar shadow when shadows are enabled, and a solid
/// fallback with a 1 px hairline rim when glass is off.
#[track_caller]
pub fn floating_icon_button<M>(name: impl Into<String>, called: impl Into<String>) -> View<M> {
    let name = name.into();
    let called = called.into();
    floating_circle(icon(name, crate::button::SYMBOL), capsule_height())
        .styled(|look, style| {
            if crate::view::widget::material::app_glass_active(style) {
                let glass = crate::view::widget::material::surface_glass(style, Tier::Bar);
                let (hover, pressed) =
                    crate::controls::app_glass_interaction_shares(style.glass_dark_ink());
                look.hovered = Some(
                    crate::controls::over_glass_fill(glass.fill, glass.foreground, hover).into(),
                );
                look.pressed = Some(
                    crate::controls::over_glass_fill(glass.fill, glass.foreground, pressed).into(),
                );
            } else {
                let shades = style.controls(false);
                let base = style.sidebar.background;
                let ink = style.sidebar.foreground;
                look.hovered =
                    Some(crate::controls::over_glass_fill(base, ink, shades.hover).into());
                look.pressed =
                    Some(crate::controls::over_glass_fill(base, ink, shades.pressed).into());
            }
        })
        .color_transition(Spring::QUICK)
        .press_scale()
        .role(Role::Button)
        .accessible_name(called.clone())
        .tooltip(called)
}

/// `content` on a toolbar-height pill floating over a page as a capsule does,
/// `room` in from its edges: constrained to the toolbar capsule height and
/// never narrower than a circle. Use [`floating_surface`] when content needs
/// to grow taller than a toolbar row.
#[track_caller]
pub fn pill<M>(content: impl IntoView<M>, room: impl Into<Insets>) -> View<M> {
    let size = capsule_height();
    floating_surface(content, room)
        .min_size(size, size)
        .max_height(size)
        .visible_height(size)
        .clip()
}

/// An action on what is chosen in a list, on its [`action_pill`].
#[must_use]
pub struct PillAction<M> {
    symbol: String,
    name: String,
    pressed: Option<M>,
    destructive: bool,
}

impl<M> PillAction<M> {
    /// `name` under the symbolic icon `symbol`, telling `pressed`; with
    /// none it cannot be pressed, as merging one contact.
    pub fn new(symbol: impl Into<String>, name: impl Into<String>, pressed: Option<M>) -> Self {
        Self {
            symbol: symbol.into(),
            name: name.into(),
            pressed,
            destructive: false,
        }
    }

    /// One that loses what is chosen, in red.
    pub fn destructive(self) -> Self {
        Self {
            destructive: true,
            ..self
        }
    }
}

/// What can be done with what is chosen in a list while it is being
/// chosen: each of `actions` a symbol over its name, spread along a pill
/// floating at the bottom of the page.
#[track_caller]
pub fn action_pill<M>(actions: impl IntoIterator<Item = PillAction<M>>) -> View<M> {
    let actions = actions.into_iter().enumerate().map(|(at, action)| {
        let shown = crate::column![
            icon(action.symbol, PILL_SYMBOL).align(Align::Center, Align::Center),
            label(action.name.clone())
                .font(PILL_FONT)
                .ellipsize()
                .align(Align::Center, Align::Center),
        ]
        .spacing(3.0)
        .align(Align::Fill, Align::Center);
        let pill_radius = meridian_style::control_radius(PILL);
        let item = crate::overlay![shown]
            .min_size(0.0, PILL - 2.0 * PILL_ROOM)
            .radius_within(pill_radius, PILL_ROOM)
            .expand_width()
            .role(Role::Button)
            .accessible_name(action.name)
            .key(("action", at));
        let item = if action.destructive {
            item.foreground(paint::GLASS_DESTRUCTIVE_TEXT)
        } else {
            item
        };
        match action.pressed {
            Some(pressed) => item
                .hover_background(Paint::Foreground(0.1))
                .pressed_background(Paint::Foreground(0.2))
                .color_transition(Spring::QUICK)
                .on_press(pressed),
            None => item.enabled(false),
        }
    });
    over_page(crate::overlay![
        crate::row(actions)
            .homogeneous()
            .align(Align::Fill, Align::Center)
            .margin(Insets {
                left: PILL_ROOM,
                right: PILL_ROOM,
                ..Insets::default()
            })
    ])
    .min_size(0.0, PILL)
    .radius(meridian_style::control_radius(PILL))
    .role(Role::Group)
    .clamp(PILL_MOST, PILL_MOST)
    .align(Align::Fill, Align::End)
    .margin(Insets {
        top: PILL_SIDES,
        right: PILL_SIDES,
        bottom: PILL_BOTTOM,
        left: PILL_SIDES,
    })
    .slide_fade_transition(Spring::SWIFT, 0.0, 16.0)
}

/// `bar` floating over a page in a window, on the bars' tier: frosted glass
/// when glass or app glass is on, else in the shade of a sidebar with a 1 px
/// rim, casting the bars' shadow when surface shadows are enabled.
#[track_caller]
fn over_page<M>(bar: impl IntoView<M>) -> View<M> {
    bar.into().styled(|look, style| {
        crate::view::widget::material::app_part(look, style, Tier::Bar, style.sidebar);
    })
}

/// A page's views as tabs on a capsule floating over it, `chosen` of
/// `names` marked; pressing one tells what `choose` makes of its index.
#[track_caller]
pub fn view_switcher<M: 'static>(
    names: impl IntoIterator<Item = impl Into<String>>,
    chosen: usize,
    choose: impl Fn(usize) -> M,
) -> View<M> {
    let tabs: Vec<View<M>> = names
        .into_iter()
        .enumerate()
        .map(|(at, name)| {
            let name: String = name.into();
            let tab = button(name.clone())
                .small()
                .radius_within(capsule_radius(), CAPSULE_ROOM)
                .on_press(choose(at));
            let tab = if at == chosen {
                tab.on_glass()
            } else {
                tab.flat()
            };
            tab.role(Role::Tab)
                .accessible_name(name)
                .selected(at == chosen)
                .key(at)
                .into()
        })
        .collect();
    switcher_capsule(tabs)
}

pub(crate) fn switcher_capsule<M: 'static>(tabs: Vec<View<M>>) -> View<M> {
    let mut view = pill(
        crate::row(tabs).spacing(CAPSULE_ROOM),
        Insets::all(CAPSULE_ROOM),
    )
    .role(Role::TabList);
    view.layout.is_switcher = true;
    view
}

type MenuAt<M> = Rc<dyn Fn(usize, f32, f32) -> M>;

/// A step of a path bar: its name, shown with its icon when it has one,
/// and what a press on it tells.
#[must_use]
#[non_exhaustive]
pub struct Crumb<M> {
    pub icon: Option<String>,
    pub name: String,
    pub open: M,
}

impl<M> Crumb<M> {
    /// A path bar step labeled `name`, sending `open` when pressed.
    pub fn new(name: impl Into<String>, open: M) -> Self {
        Self {
            icon: None,
            name: name.into(),
            open,
        }
    }

    /// Shows the symbolic icon `icon` for this step when it is not the last.
    pub fn icon(mut self, icon: impl Into<String>) -> Self {
        self.icon = Some(icon.into());
        self
    }
}

/// Where a page is, as the steps leading to it on a capsule, the last
/// the page itself; short of room its middle steps fold into a menu, and
/// shorter still it scrolls across to its end.
#[doc(alias = "breadcrumbs")]
#[track_caller]
pub fn path_bar<M: Clone + 'static>(crumbs: impl IntoIterator<Item = Crumb<M>>) -> View<M> {
    steps(crumbs.into_iter().collect(), None, None)
}

/// A [`path_bar`] whose steps have a menu: a secondary press on one tells
/// what `menu` makes of its index and the place pressed, for the menu to
/// open there.
#[track_caller]
pub fn path_bar_with_menu<M: Clone + 'static>(
    crumbs: impl IntoIterator<Item = Crumb<M>>,
    menu: impl Fn(usize, f32, f32) -> M + 'static,
) -> View<M> {
    let menu: MenuAt<M> = Rc::new(menu);
    steps(crumbs.into_iter().collect(), Some(&menu), None)
}

type StepWith<M> = Rc<dyn Fn(usize, View<M>) -> View<M>>;

/// A [`path_bar_with_menu`] whose steps are each passed through `step`
/// with their index once made, for what they do besides opening: take
/// files dropped on them, or open under a drag resting on them.
#[track_caller]
pub fn path_bar_with<M: Clone + 'static>(
    crumbs: impl IntoIterator<Item = Crumb<M>>,
    menu: impl Fn(usize, f32, f32) -> M + 'static,
    step: impl Fn(usize, View<M>) -> View<M> + 'static,
) -> View<M> {
    let menu: MenuAt<M> = Rc::new(menu);
    let step: StepWith<M> = Rc::new(step);
    steps(crumbs.into_iter().collect(), Some(&menu), Some(&step))
}

const KEPT_AT_END: usize = 2;
const STEP_CUT: usize = 7;
const LAST_STEP_CUT: usize = 28;

fn cut_name(name: &str, most: usize) -> Option<String> {
    let chars: Vec<char> = name.chars().collect();
    if chars.len() * 2 <= most * 3 {
        return None;
    }
    let before = most / 2;
    let after = most - 1 - before;
    let start: String = chars[..before].iter().collect();
    let end: String = chars[chars.len() - after..].iter().collect();
    Some(format!("{start}…{end}"))
}

#[track_caller]
fn steps<M: Clone + 'static>(
    crumbs: Vec<Crumb<M>>,
    menu: Option<&MenuAt<M>>,
    with: Option<&StepWith<M>>,
) -> View<M> {
    let crumbs: Rc<[Crumb<M>]> = crumbs.into();
    let last = crumbs.len().saturating_sub(1);
    let arrow = || -> View<M> {
        icon("go-next-symbolic", CRUMB_ARROW)
            .opacity(meridian_style::DIM)
            .align(Align::Center, Align::Center)
            .into()
    };
    let cut_to = |at: usize| if at == last { LAST_STEP_CUT } else { STEP_CUT };
    let step = |at: usize, cut: bool| -> View<M> {
        let crumb = &crumbs[at];
        let step = match &crumb.icon {
            Some(name) if at < last => icon_button(name, crumb.name.clone()),
            _ => match cut.then(|| cut_name(&crumb.name, cut_to(at))).flatten() {
                Some(shorter) => button(shorter).accessible_name(crumb.name.clone()),
                None => button(crumb.name.clone()),
            },
        }
        .small()
        .radius_within(capsule_radius(), CAPSULE_ROOM);
        let step = if at == last {
            step.on_glass()
        } else {
            step.flat()
        };
        let step = step.on_press(crumb.open.clone()).key(at);
        let step: View<M> = match menu {
            Some(menu) => {
                let menu = Rc::clone(menu);
                step.on_secondary_press(move |x, y| menu(at, x, y)).into()
            }
            None => step.into(),
        };
        match with {
            Some(with) => with(at, step),
            None => step,
        }
    };
    // The middle folds into "…", a menu of the folders it holds, keeping
    // the first step and the last two.
    let fold_to = crumbs.len().saturating_sub(KEPT_AT_END);
    let folds = fold_to > 1;
    let more = || -> View<M> {
        let hidden: Vec<MenuItem<M>> = (1..fold_to)
            .map(|at| MenuItem::new(crumbs[at].name.clone(), crumbs[at].open.clone()))
            .collect();
        button("…")
            .flat()
            .small()
            .radius_within(capsule_radius(), CAPSULE_ROOM)
            .accessible_name(tr!("folded-steps"))
            .popover_on_press(crate::Side::Bottom, crate::menu([hidden]), None)
            .key("folded")
            .into()
    };
    let line = |folded: bool, cut: bool| -> View<M> {
        let shown: Vec<usize> = if folded {
            std::iter::once(0).chain(fold_to..crumbs.len()).collect()
        } else {
            (0..crumbs.len()).collect()
        };
        let mut views = Vec::new();
        for (place, &at) in shown.iter().enumerate() {
            if place > 0 {
                views.push(arrow());
            }
            views.push(step(at, cut));
            if place == 0 && folded {
                views.push(arrow());
                views.push(more());
            }
        }
        crate::row(views).spacing(2.0).into()
    };
    // Shorter still, long names are cut short, and then the last step
    // stands alone, its name ending in an ellipsis.
    let long = (0..crumbs.len()).any(|at| cut_name(&crumbs[at].name, cut_to(at)).is_some());
    let shown = crate::view::first_fitting(
        std::iter::once(line(false, false))
            .chain(folds.then(|| line(true, false)))
            .chain(long.then(|| line(folds, true)))
            .chain((last > 0).then(|| step(last, true))),
    );
    pill(shown, Insets::all(CAPSULE_ROOM)).accessible_name(tr!("location"))
}

#[cfg(test)]
pub(crate) fn tab_and_activate<M: Clone>(root: &mut crate::tree::Node<M>, steps: usize) -> Vec<M> {
    let mut focus = crate::focus::Focus::default();
    let mut typesetter = meridian_text::Typesetter::default();
    let mut told = Vec::new();
    focus.keyboard(true);
    for _ in 0..steps {
        for keysym in [crate::view::Keysym::Tab, crate::view::Keysym::Return] {
            focus.key(
                root,
                &crate::view::Keystroke {
                    keysym,
                    plain: keysym,
                    text: String::new(),
                    modifiers: crate::view::Modifiers::default(),
                    pressed: true,
                    repeat: false,
                    keycode: 0,
                    latin_keysym: None,
                },
                &mut typesetter,
                &mut told,
            );
        }
    }
    told
}

#[cfg(test)]
mod tests;
