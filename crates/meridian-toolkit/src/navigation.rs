//! Going between an app's pages: pages pushed one over another and taken
//! back, a list beside what is open in it on a wide window, and what a
//! page shows when it has nothing to show.

use meridian_text::{Font, Weight};
use std::rc::Rc;

use meridian_motion::Spring;
use meridian_style::Tier;

use crate::{
    IntoView, WidgetAccess, WidgetInput, WidgetLayout, WidgetLook, WidgetMotion,
    access::Role,
    button::{button, icon_button},
    i18n::tr,
    menu::MenuItem,
    paint,
    view::{Align, Axis, Insets, Paint, View, Widget, carousel, icon, label},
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
pub(crate) const PILL_BOTTOM: f32 = 30.0;
pub(crate) const PILL_MOST: f32 = 420.0;
pub(crate) const PILL_ROOM: f32 = CAPSULE_ROOM;
pub(crate) const PILL_SYMBOL: f32 = 18.0;
const PILL_FONT: Font = Font::SMALL.weight(Weight::SEMI_BOLD);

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
            let page = if at == 0 {
                page
            } else {
                let button = View::from(
                    icon_button("go-previous-symbolic", tr!("back"))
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
            if at < top {
                page.enabled(false).hidden_from_access()
            } else {
                page
            }
        })
        .collect();
    let turned = Rc::clone(&back);
    let shown = carousel(Axis::Across, stacked)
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
            item.foreground(paint::DESTRUCTIVE_TEXT)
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
        let step = if at == last { step } else { step.flat() };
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
mod tests {
    use meridian_style::{Choices, Style};
    use meridian_text::Typesetter;

    use super::{CAPSULE, Crumb, capsule, path_bar, path_bar_with};
    use crate::surface::{Component, LayerOptions, Surface, layer};
    use crate::testing::Driver;
    use crate::tree::Node;
    use crate::view::{Axis, View, WidgetInput, empty};
    use crate::{Context, DropPhase};

    #[derive(Default)]
    struct Dropping {
        dropped: Vec<usize>,
    }

    impl Component for Dropping {
        type Message = Option<usize>;

        fn update(&mut self, dropped: Option<usize>) {
            self.dropped.extend(dropped);
        }

        fn view(&self, _: &Context) -> Vec<Surface<Option<usize>>> {
            let crumbs: Vec<Crumb<Option<usize>>> = ["Home", "Documents", "Notes"]
                .into_iter()
                .map(|name| Crumb {
                    icon: None,
                    name: name.to_owned(),
                    open: None,
                })
                .collect();
            let bar = path_bar_with(
                crumbs,
                |_, _, _| None,
                |at, step| {
                    step.on_drop(move |dropping| match dropping.phase {
                        DropPhase::Over => Some(None),
                        DropPhase::Dropped(_) => Some(Some(at)),
                        DropPhase::Left => None,
                    })
                },
            );
            vec![layer("path", LayerOptions::default(), bar)]
        }
    }

    #[test]
    fn files_dropped_on_a_step_are_told_with_its_index() {
        let mut driver = Driver::new(|_| Dropping::default());
        driver.drop_files("Documents", &["file:///tmp/a"]);
        driver.drop_files("Notes", &["file:///tmp/a"]);
        assert_eq!(driver.with(|dropping| dropping.dropped.clone()), [1, 2]);
    }

    #[test]
    fn bars_over_a_page_are_glass_casting_the_bars_shadow() {
        let style = Style::new(Choices {
            glass: true,
            shadows: true,
            ..Choices::default()
        });
        let crumb = Crumb {
            icon: None,
            name: "Home".to_owned(),
            open: (),
        };
        let bars: [View<()>; 2] = [capsule([empty::<()>()]), path_bar(vec![crumb])];
        for bar in bars {
            let look = bar.styled_in(&style).look;
            assert!(look.glass.is_some());
            assert_eq!(
                look.box_shadow,
                Some(crate::controls::cast(style.shadows.bar))
            );
        }
    }

    #[test]
    fn bars_over_a_page_without_glass_are_in_a_sidebar_s_shade() {
        let style = Style::new(Choices {
            glass: false,
            shadows: true,
            ..Choices::default()
        });
        let crumb = Crumb {
            icon: None,
            name: "Home".to_owned(),
            open: (),
        };
        let bars: [View<()>; 2] = [capsule([empty::<()>()]), path_bar(vec![crumb])];
        for bar in bars {
            let look = bar.styled_in(&style).look;
            assert_eq!(look.fill, Some(style.sidebar.background.into()));
            assert_eq!(
                look.box_shadow,
                Some(crate::controls::cast(style.shadows.bar))
            );
        }
    }

    #[test]
    fn a_path_shrinks_below_its_crumbs_down_to_a_circle() {
        let crumb = |name: &str| Crumb {
            icon: None,
            name: name.to_owned(),
            open: (),
        };
        let mut typesetter = Typesetter::default();
        let mut node = Node::new(path_bar(vec![crumb("Home"), crumb("Documents")]));
        let (least, natural) = node.measure(Axis::Across, None, &mut typesetter);
        assert!(natural > 100.0, "{natural}");
        assert!((CAPSULE..natural).contains(&least), "{least}");
    }

    #[test]
    fn a_path_without_room_folds_its_middle_keeping_its_first_step_and_last_two() {
        fn shown_keys(node: &Node<()>, keys: &mut Vec<crate::view::Key>) {
            for child in node.children.iter().filter(|child| node.shown.shows(child)) {
                keys.extend(child.key);
                shown_keys(child, keys);
            }
        }
        let folded_at = |width: f32| {
            let crumbs: Vec<_> = ["Home", "Projects", "Spiral", "Source", "Views", "Grid"]
                .into_iter()
                .map(|name| Crumb {
                    icon: None,
                    name: name.to_owned(),
                    open: (),
                })
                .collect();
            let mut node = Node::new(path_bar(crumbs));
            node.allocate(
                crate::tree::Place {
                    x: 0.0,
                    y: 0.0,
                    width,
                    height: 40.0,
                },
                &mut Typesetter::default(),
            );
            let mut keys = Vec::new();
            shown_keys(&node, &mut keys);
            let has = |key: crate::view::Key| keys.contains(&key);
            (
                has(crate::view::Key::of("folded")),
                has(crate::view::Key::of(2_usize)),
                has(crate::view::Key::of(4_usize)),
            )
        };
        assert_eq!(folded_at(2000.0), (false, true, true), "whole with room");
        assert_eq!(folded_at(330.0), (true, false, true), "Spiral folded away");
    }

    #[test]
    fn a_path_shorter_of_room_still_cuts_its_long_names_in_their_middle() {
        const LAST: &str = "Its last folder, whose name runs on at great length";
        fn shown_texts(node: &Node<()>, texts: &mut Vec<String>) {
            if let crate::tree::Shown::Label(text) = &node.shown {
                texts.push(text.label.text.clone());
            }
            for child in node.children.iter().filter(|child| node.shown.shows(child)) {
                shown_texts(child, texts);
            }
        }
        let shown_at = |width: f32| {
            let crumbs: Vec<_> = ["Home", "A folder whose name goes on", LAST]
                .into_iter()
                .map(|name| Crumb {
                    icon: None,
                    name: name.to_owned(),
                    open: (),
                })
                .collect();
            let mut node = Node::new(path_bar(crumbs));
            node.allocate(
                crate::tree::Place {
                    x: 0.0,
                    y: 0.0,
                    width,
                    height: 40.0,
                },
                &mut Typesetter::default(),
            );
            let mut texts = Vec::new();
            shown_texts(&node, &mut texts);
            texts
        };
        assert_eq!(
            shown_at(2000.0),
            ["Home", "A folder whose name goes on", LAST]
        );
        assert_eq!(
            shown_at(420.0),
            ["Home", "A f… on", "Its last folde… great length"]
        );
        assert_eq!(shown_at(200.0), ["Its last folde… great length"]);
    }

    #[test]
    fn view_switcher_keeps_concentric_outer_corners_across_corner_sizes() {
        use crate::view::{Align, WidgetLayout};
        use meridian_style::{CONTINUOUS, Choices, Style};

        let radii = |corner_scale, simple_corners| {
            let style = Style::new(Choices {
                corner_scale,
                simple_corners,
                ..Choices::default()
            });
            let view = super::view_switcher(["One", "Two"], 0, |i| i)
                .align(Align::Center, Align::Center)
                .styled_in(&style);
            let node = crate::draw::drawn(view, 300.0, 60.0);
            let outer = node.look.drawn_radii(node.place.width, node.place.height)[0];
            let tab = &node.children[0].children[0];
            let inner = tab.look.drawn_radii(tab.place.width, tab.place.height)[0];
            (outer, inner)
        };

        let outer_half = super::CAPSULE / 2.0;
        let expected_gap = super::CAPSULE_ROOM / CONTINUOUS;
        assert!(radii(0.0, false).0.abs() < 1e-6);
        assert!((radii(0.5, false).0 - crate::button::REGULAR_RADIUS * 0.5).abs() < 1e-4);
        let (outer, inner) = radii(1.0, false);
        assert!((outer - crate::button::REGULAR_RADIUS).abs() < 1e-4);
        assert!(((outer - inner) - expected_gap).abs() < 1e-4);
        let (simple_outer, simple_inner) = radii(1.0, true);
        assert!((simple_outer - crate::button::REGULAR_RADIUS).abs() < 1e-4);
        assert!(((simple_outer - simple_inner) - super::CAPSULE_ROOM).abs() < 1e-4);
        assert!((radii(2.0, false).0 - outer_half / CONTINUOUS).abs() < 1e-4);
        assert!((radii(2.0, true).0 - outer_half).abs() < 1e-4);
    }

    #[test]
    fn action_pill_insets_outer_actions_evenly_for_concentric_corners() {
        use meridian_style::{CONTINUOUS, Choices, Style};

        fn collect<'a, M>(
            node: &'a crate::tree::Node<M>,
            ox: f32,
            oy: f32,
            out: &mut Vec<(f32, f32, &'a crate::tree::Node<M>)>,
        ) {
            if node.handlers.pressable() {
                out.push((ox, oy, node));
            }
            for child in &node.children {
                collect(child, ox + child.place.x, oy + child.place.y, out);
            }
        }

        let style = Style::new(Choices {
            corner_scale: 1.0,
            simple_corners: false,
            ..Choices::default()
        });
        let pill = super::action_pill([
            super::PillAction::new("document-send-symbolic", "Share", Some(0)),
            super::PillAction::new("user-trash-symbolic", "Delete", Some(1)),
        ])
        .styled_in(&style);
        let root = crate::draw::drawn(pill, 460.0, 200.0);

        let mut actions = Vec::new();
        collect(&root, 0.0, 0.0, &mut actions);
        assert_eq!(actions.len(), 2);

        let (first_x, first_y, first_node) = actions[0];
        let (last_x, last_y, last_node) = actions[1];
        let left = first_x;
        let top = first_y;
        let right = root.place.width - (last_x + last_node.place.width);
        let bottom = root.place.height - (last_y + last_node.place.height);
        assert!((left - top).abs() < 0.01, "left={left} top={top}");
        assert!(
            (right - bottom).abs() < 0.01,
            "right={right} bottom={bottom}"
        );
        assert!((top - super::CAPSULE_ROOM).abs() < 0.01);

        let outer_r = root.look.drawn_radii(root.place.width, root.place.height)[0];
        let inner_r = first_node
            .look
            .drawn_radii(first_node.place.width, first_node.place.height)[0];
        assert!(
            ((outer_r - inner_r) - top / CONTINUOUS).abs() < 1e-4,
            "outer_r={outer_r} inner_r={inner_r} gap={top}"
        );
    }

    #[test]
    fn navigation_back_button_and_capsule_buttons_follow_corner_presets() {
        use crate::{
            button::icon_button,
            view::{Align, WidgetInput, WidgetLayout, label},
        };
        use meridian_style::{CONTINUOUS, Choices, Style};

        fn find_pressable<M>(node: &crate::tree::Node<M>, ox: f32, oy: f32) -> Option<(f32, f32)> {
            if node.handlers.pressable() {
                return Some((ox, oy));
            }
            node.children
                .iter()
                .find_map(|c| find_pressable(c, ox + c.place.x, oy + c.place.y))
        }

        for (scale, expected_inset) in [(0.0, 3.0), (0.5, 3.0), (1.0, 5.0), (1.5, 8.0), (2.0, 10.0)]
        {
            let style = Style::new(Choices {
                corner_scale: scale,
                ..Choices::default()
            });
            let nav =
                super::navigation([label("One"), label("Two")], |left| left).styled_in(&style);
            let root = crate::draw::drawn(nav, 400.0, 300.0);
            let (bx, by) = find_pressable(&root, 0.0, 0.0).expect("back button");
            // Second page sits at x = 400 in the carousel, scrolled to offset 400 -> screen x = bx.
            assert!(
                (bx - expected_inset).abs() < 0.5 && (by - expected_inset).abs() < 0.5,
                "scale={scale}: back button at ({bx}, {by}), expected ({expected_inset}, {expected_inset})"
            );
        }

        for simple in [false, true] {
            let divisor = if simple { 1.0 } else { CONTINUOUS };
            for scale in [0.5, 1.0, 1.5, 2.0] {
                let style = Style::new(Choices {
                    corner_scale: scale,
                    simple_corners: simple,
                    ..Choices::default()
                });
                let pill_view = super::capsule([icon_button("go-previous-symbolic", "Back")
                    .on_toolbar()
                    .on_press(())])
                .align(Align::Start, Align::Start)
                .styled_in(&style);
                let pill_node = crate::draw::drawn(pill_view, 200.0, 60.0);
                let btn = &pill_node.children[0].children[0];
                let outer_r = pill_node
                    .look
                    .drawn_radii(pill_node.place.width, pill_node.place.height)[0];
                let inner_r = btn.look.drawn_radii(btn.place.width, btn.place.height)[0];
                assert!(
                    ((outer_r - inner_r) - super::CAPSULE_ROOM / divisor).abs() < 1e-4,
                    "scale={scale} simple={simple}: outer={outer_r} inner={inner_r}"
                );

                let bar_view = super::path_bar(vec![
                    Crumb {
                        icon: None,
                        name: "Home".to_owned(),
                        open: (),
                    },
                    Crumb {
                        icon: None,
                        name: "Docs".to_owned(),
                        open: (),
                    },
                ])
                .align(Align::Start, Align::Start)
                .styled_in(&style);
                let bar_node = crate::draw::drawn(bar_view, 300.0, 60.0);
                let bar_outer = bar_node
                    .look
                    .drawn_radii(bar_node.place.width, bar_node.place.height)[0];
                let step = &bar_node.children[0].children[0].children[0];
                let step_inner = step.look.drawn_radii(step.place.width, step.place.height)[0];
                assert!(
                    ((bar_outer - step_inner) - super::CAPSULE_ROOM / divisor).abs() < 1e-4,
                    "path_bar scale={scale} simple={simple}: outer={bar_outer} inner={step_inner}"
                );
            }
        }
    }

    #[test]
    fn path_bar_tab_bar_and_view_switcher_scale_and_stay_concentric_across_density_tiers() {
        use crate::{WidgetLayout, view::Align};

        let divisor = meridian_style::CONTINUOUS;
        for tier in meridian_style::Density::ALL {
            let expected = tier.metrics();
            let style = Style::new(Choices {
                density: tier,
                ..Choices::default()
            });
            crate::density::with_density(tier, || {
                let bar_view = super::path_bar(vec![
                    Crumb {
                        icon: None,
                        name: "Home".to_owned(),
                        open: (),
                    },
                    Crumb {
                        icon: None,
                        name: "Docs".to_owned(),
                        open: (),
                    },
                ])
                .align(Align::Start, Align::Start)
                .styled_in(&style);
                let bar_node = crate::draw::drawn(bar_view, 300.0, 60.0);
                assert!(
                    (bar_node.place.height - expected.capsule_height).abs() < 0.01,
                    "{tier:?} path_bar height must equal capsule_height ({}), got {}",
                    expected.capsule_height,
                    bar_node.place.height
                );
                let bar_outer = bar_node
                    .look
                    .drawn_radii(bar_node.place.width, bar_node.place.height)[0];
                let step = &bar_node.children[0].children[0].children[0];
                let step_inner = step.look.drawn_radii(step.place.width, step.place.height)[0];
                assert!(
                    ((bar_outer - step_inner) - super::CAPSULE_ROOM / divisor).abs() < 1e-4,
                    "{tier:?} path_bar: outer={bar_outer} inner={step_inner}"
                );

                let tab_view = crate::View::from(
                    crate::tabs::tab_bar(["One"], 0, |_| (), |_| ())
                        .align(Align::Start, Align::Start),
                )
                .styled_in(&style);
                let tab_node = crate::draw::drawn(tab_view, 300.0, 60.0);
                let tab_pill = &tab_node.children[0].children[0].children[0].children[0];
                assert!(
                    (tab_pill.place.height - expected.capsule_height).abs() < 0.01,
                    "{tier:?} tab_bar pill height must equal capsule_height ({}), got {}",
                    expected.capsule_height,
                    tab_pill.place.height
                );
                let tab_outer = tab_pill
                    .look
                    .drawn_radii(tab_pill.place.width, tab_pill.place.height)[0];
                let tab_face = &tab_pill.children[0];
                let tab_inner = tab_face
                    .look
                    .drawn_radii(tab_face.place.width, tab_face.place.height)[0];
                assert!(
                    ((tab_outer - tab_inner) - super::CAPSULE_ROOM / divisor).abs() < 1e-4,
                    "{tier:?} tab_bar: outer={tab_outer} inner={tab_inner}"
                );

                let switcher = crate::draw::drawn(
                    super::view_switcher(["One", "Two"], 0, |i| i)
                        .align(Align::Start, Align::Start)
                        .styled_in(&style),
                    300.0,
                    60.0,
                );
                assert!(
                    (switcher.place.height - expected.capsule_height).abs() < 0.01,
                    "{tier:?} view_switcher height {} must equal capsule_height ({})",
                    switcher.place.height,
                    expected.capsule_height
                );
                let switcher_outer = switcher
                    .look
                    .drawn_radii(switcher.place.width, switcher.place.height)[0];
                let tab_btn = &switcher.children[0].children[0];
                let tab_btn_inner = tab_btn
                    .look
                    .drawn_radii(tab_btn.place.width, tab_btn.place.height)[0];
                assert!(
                    ((switcher_outer - tab_btn_inner) - super::CAPSULE_ROOM / divisor).abs() < 1e-4,
                    "{tier:?} view_switcher: outer={switcher_outer} inner={tab_btn_inner}"
                );
            });
        }
    }

    #[test]
    fn navigation_hides_offscreen_lower_pages_from_focus_and_access() {
        use crate::{
            access::{self, Role},
            button,
        };

        let nav = super::navigation(
            [
                button("Lower Action").on_press(1),
                button("Top Action").on_press(2),
            ],
            |left| left + 100,
        );
        let mut root = crate::draw::drawn(nav, 400.0, 300.0);
        let update = access::tree(&root, (Role::Window, ""), None, &[]);
        let labels: Vec<&str> = update.nodes.iter().filter_map(|(_, n)| n.label()).collect();
        assert!(labels.contains(&"Top Action"));
        assert!(
            !labels.contains(&"Lower Action"),
            "off-screen lower navigation page must be hidden from AccessKit: {labels:?}"
        );

        let told = super::tab_and_activate(&mut root, 6);
        assert!(told.contains(&2), "top page action must remain focusable");
        assert!(
            !told.contains(&1),
            "off-screen lower navigation page must not be Tab-focusable: {told:?}"
        );
    }

    #[test]
    fn empty_state_pads_horizontally_and_wraps_long_title_at_360px() {
        fn find_label<M>(
            node: &crate::tree::Node<M>,
            left: f32,
            target: &str,
        ) -> Option<(f32, f32, f32)> {
            let x = left + node.place.x;
            if let crate::tree::Shown::Label(text) = &node.shown
                && text.label.text == target
            {
                return Some((x, x + node.place.width, node.place.height));
            }
            node.children
                .iter()
                .find_map(|child| find_label(child, x, target))
        }

        let title = "No Matching Items Found in This Workspace Directory";
        let view = super::empty_state::<()>("folder-symbolic", title)
            .description("Try a shorter search term or switch to another folder.");
        let root = crate::draw::drawn(view, 360.0, 400.0);
        let (left, right, height) = find_label(&root, 0.0, title).expect("empty state title");
        assert!(
            left >= 16.0 - 0.5 && right <= 344.0 + 0.5,
            "EmptyState title must keep >= 16 px horizontal padding inside 360 px: left={left} right={right}"
        );
        assert!(
            height > 32.0,
            "long EmptyState title must wrap to multiple lines at 360 px: height={height}"
        );
    }

    #[test]
    fn floating_surface_applies_floating_look_without_toolbar_height_clamp() {
        use crate::WidgetLayout;

        let tall = crate::view::empty::<()>().min_size(120.0, 96.0);
        let surface = super::floating_surface(tall, super::Insets::all(8.0))
            .align(super::Align::Start, super::Align::Start);
        let surface_root = crate::draw::drawn(crate::overlay![surface], 300.0, 300.0);
        let surface_node = &surface_root.children[0];
        assert!(
            (surface_node.place.height - 112.0).abs() < 0.5,
            "floating_surface must not clamp height to capsule_height: {}",
            surface_node.place.height
        );

        let clamped = super::pill(
            crate::view::empty::<()>().min_size(120.0, 96.0),
            super::Insets::all(8.0),
        )
        .align(super::Align::Start, super::Align::Start);
        let pill_root = crate::draw::drawn(crate::overlay![clamped], 300.0, 300.0);
        let pill_node = &pill_root.children[0];
        assert!(
            (pill_node.place.height - super::capsule_height()).abs() < 0.5,
            "pill must remain constrained to capsule_height: {}",
            pill_node.place.height
        );
        assert_eq!(surface_node.look.fill, pill_node.look.fill);
        assert_eq!(surface_node.look.radii, pill_node.look.radii);
        assert!(surface_node.look.fill.is_some());
        assert!(surface_node.look.radii[0] > 0.0);
    }

    fn assert_capsule_button_geometry(
        make: impl Fn() -> crate::button::Button<()>,
        tier: meridian_style::Density,
        expected_btn: f32,
        expected_capsule: f32,
        expected_radius: f32,
        expected_fill: impl Fn(&Style) -> Option<crate::view::Fill>,
    ) {
        use crate::{WidgetLayout, view::Align};
        use meridian_style::{CONTINUOUS, Choices};

        for (simple, scale) in [
            (false, 0.5),
            (false, 1.0),
            (false, 1.5),
            (false, 2.0),
            (true, 1.0),
            (true, 2.0),
        ] {
            let divisor = if simple { 1.0 } else { CONTINUOUS };
            let style = Style::new(Choices {
                density: tier,
                corner_scale: scale,
                simple_corners: simple,
                ..Choices::default()
            });
            let pill_view = super::capsule([make()])
                .align(Align::Start, Align::Start)
                .styled_in(&style);
            let pill_node = crate::draw::drawn(pill_view, 200.0, 60.0);
            assert!((pill_node.place.height - expected_capsule).abs() < 0.01);
            if (scale - 1.0).abs() < 1e-6 {
                assert!((pill_node.look.radii[0] - expected_radius).abs() < 0.01);
            }
            let btn = &pill_node.children[0].children[0];
            assert!(
                (btn.place.width - expected_btn).abs() < 0.01
                    && (btn.place.height - expected_btn).abs() < 0.01,
                "{tier:?} button placed {}x{}, expected {expected_btn}",
                btn.place.width,
                btn.place.height
            );
            assert_eq!(btn.look.fill, expected_fill(&style));
            let outer_r = pill_node
                .look
                .drawn_radii(pill_node.place.width, pill_node.place.height)[0];
            let inner_r = btn.look.drawn_radii(btn.place.width, btn.place.height)[0];
            assert!(
                ((outer_r - inner_r) - super::CAPSULE_ROOM / divisor).abs() < 1e-4,
                "{tier:?} scale={scale} simple={simple}: outer={outer_r} inner={inner_r}"
            );
        }
    }

    #[test]
    fn capsule_styles_buttons_across_density_tiers_with_concentric_radii() {
        use crate::{
            button::{Button, icon_button},
            view::{icon, label},
        };
        use meridian_style::Density;

        type CapsuleButtonCase = (fn() -> Button<()>, fn(&Style) -> Option<crate::view::Fill>);
        let variants: [CapsuleButtonCase; 3] = [
            (
                || icon_button("document-edit-symbolic", "Edit").on_press(()),
                |_| None,
            ),
            (
                || {
                    icon_button("document-edit-symbolic", "Edit")
                        .suggested()
                        .on_press(())
                },
                |style| Some(style.accent.button.into()),
            ),
            (
                || {
                    icon_button("user-trash-symbolic", "Delete")
                        .destructive()
                        .on_press(())
                },
                |style| Some(style.destructive.button.into()),
            ),
        ];
        for (tier, btn, cap, rad) in [
            (Density::Compact, 24.0, 30.0, 8.0),
            (Density::Default, 28.0, 34.0, 9.0),
            (Density::Comfortable, 32.0, 38.0, 10.0),
        ] {
            crate::density::with_density(tier, || {
                for (make, fill) in variants {
                    assert_capsule_button_geometry(make, tier, btn, cap, rad, fill);
                }
                let _view = super::capsule([empty::<()>()]);
                let _label = super::capsule([label::<()>("1/3")]);
                let _icon = super::capsule([icon::<()>("emblem-ok-symbolic", 16.0)]);
                let _row = super::capsule([crate::row![label::<()>("A")]]);
                let _dropdown = super::capsule([crate::dropdown(["A", "B"], 0, |_| ())]);
            });
        }
    }

    type ViewBuilder = fn() -> View<()>;

    fn view_emits_glass(view: View<()>, style: &Style) -> bool {
        use meridian_canvas::{Edit, NodeData};
        let edits = crate::draw::drawn_edits(view.styled_in(style), 480.0, 320.0);
        edits.iter().any(|edit| {
            matches!(
                edit,
                Edit::Node {
                    node: NodeData::Glass(_),
                    ..
                }
            )
        })
    }

    fn take_popover<M>(view: View<M>) -> Option<View<M>> {
        if let Some(popover) = view.popover {
            return Some(*popover.root);
        }
        if let crate::view::Kind::Overlay(children)
        | crate::view::Kind::Boxed(crate::view::Boxed { children, .. })
        | crate::view::Kind::Form(_, children) = view.kind
        {
            return children.into_iter().find_map(take_popover);
        }
        None
    }

    fn floating_app_glass_cases() -> [(&'static str, ViewBuilder); 11] {
        use crate::{Insets, label};
        [
            ("capsule", || super::capsule([empty::<()>()])),
            ("pill", || super::pill(label("Title"), Insets::x(10.0))),
            ("floating_surface", || {
                super::floating_surface(label("Filter"), Insets::all(6.0))
            }),
            ("action_pill", || {
                super::action_pill([super::PillAction::new(
                    "user-trash-symbolic",
                    "Delete",
                    Some(()),
                )])
            }),
            ("menu", || {
                crate::menu([vec![crate::MenuItem::new("Copy", ())]])
            }),
            ("popover_card", || crate::popover_card(label("Choice"))),
            ("search_bar", || {
                crate::search_bar(true, crate::search_entry("", "Find", |_| ()))
            }),
            ("toast", || crate::toast("Saved", ()).into()),
            ("banner", || crate::banner("Offline").into()),
            ("touch_bar", || {
                crate::focus::build_touch_bar_view(&[
                    crate::focus::TextAction::Copy,
                    crate::focus::TextAction::Paste,
                ])
            }),
            ("combo_popup", || {
                let row: View<()> = crate::combo_row("Choice", ["One", "Two"], 0, |_| ()).into();
                take_popover(row).expect("combo_row popup")
            }),
        ]
    }

    #[test]
    fn app_glass_wires_floating_chrome_and_overlays_while_keeping_cards_and_dialogs_solid() {
        use crate::label;
        use meridian_style::Scheme;

        let floating_cases = floating_app_glass_cases();
        let solid_surfaces: [(&str, ViewBuilder); 3] = [
            ("card_list", || {
                crate::card_list([crate::list_row("Item")]).into()
            }),
            ("dialog", || {
                crate::dialog("Settings", (), label("Body"))
                    .no_scrim()
                    .into()
            }),
            ("alert", || {
                crate::alert("Delete?")
                    .body("Cannot undo")
                    .answer("Cancel", crate::Answer::Plain, ())
                    .no_scrim()
                    .into()
            }),
        ];

        for scheme in [Scheme::Light, Scheme::Dark] {
            let app_on = Style::new(Choices {
                scheme,
                app: true,
                glass: true,
                glass_apps: true,
                ..Choices::default()
            });
            let app_off = Style::new(Choices {
                scheme,
                app: true,
                glass: true,
                glass_apps: false,
                ..Choices::default()
            });

            for (name, build) in floating_cases {
                assert!(
                    view_emits_glass(build(), &app_on),
                    "{name} must emit glass when app_glass() is ON ({scheme:?})"
                );
                assert!(
                    !view_emits_glass(build(), &app_off),
                    "{name} must emit zero glass when app_glass() is OFF ({scheme:?})"
                );
            }
            for (name, build) in solid_surfaces {
                let root = build().styled_in(&app_on);
                assert!(
                    root.look.glass.is_none(),
                    "{name} sheet itself must stay solid even when app_glass() is ON ({scheme:?})"
                );
            }
            assert!(
                !view_emits_glass(crate::card_list([crate::list_row("Item")]).into(), &app_on),
                "card_list rows stay solid ({scheme:?})"
            );
        }
    }

    #[test]
    fn view_switcher_active_tab_does_not_nest_glass_inside_capsule() {
        fn find_keyed<M>(
            node: &crate::tree::Node<M>,
            target: crate::view::Key,
        ) -> Option<&crate::tree::Node<M>> {
            if node.key == Some(target) {
                return Some(node);
            }
            node.children
                .iter()
                .find_map(|child| find_keyed(child, target))
        }

        let app_on = Style::new(Choices {
            app: true,
            glass: true,
            glass_apps: true,
            shadows: true,
            ..Choices::default()
        });
        let switcher = super::view_switcher(["All", "Recent", "Starred"], 1, |idx| idx);
        let root = crate::draw::drawn_in_style(switcher, &app_on, 400.0, 60.0);
        assert!(root.look.glass.is_some(), "switcher capsule uses app glass");
        for idx in 0_usize..3 {
            let tab = find_keyed(&root, crate::view::Key::of(idx)).expect("tab");
            assert!(
                tab.look.glass.is_none(),
                "tab {idx} inside switcher_capsule must not nest glass"
            );
            assert!(tab.look.box_shadow.is_none());
        }
    }

    #[test]
    fn disabled_action_pill_item_uses_single_insensitive_dimming() {
        let pill = super::action_pill([
            super::PillAction::new("edit-copy-symbolic", "Copy", None::<()>),
            super::PillAction::new("user-trash-symbolic", "Delete", Some(())),
        ]);
        let root = crate::draw::drawn(pill, 300.0, 60.0);
        let row = &root.children[0];
        let disabled = &row.children[0];
        let enabled = &row.children[1];
        assert!(disabled.handlers.insensitive());
        assert_eq!(disabled.look.opacity, 1.0);
        assert!(!enabled.handlers.insensitive());
        assert_eq!(enabled.look.opacity, 1.0);
    }
}
