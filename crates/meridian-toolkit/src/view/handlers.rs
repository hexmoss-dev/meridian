use std::{rc::Rc, time::Duration};

use xkbcommon::xkb::Keysym;

use super::{
    Align, Axis, Band, Cursor, CursorHandle, Drag, DragData, DragPhase, DragPreview, DropAction,
    DropData, DropEvent, ImeEvent, ImeHandle, Insets, Key, Keystroke, Modifiers, Pinch,
    PointerEvent, RelativePointerEvent, ScrollBounds, ScrollDelta, TextPurpose, Touch, View,
    WindowControl,
};
use crate::{access::Access, haptics::Haptic};

pub(crate) type MakesIcon<M> = Rc<dyn Fn(&DragPreview) -> View<M>>;

pub(crate) type Steps<M> = (Option<usize>, Rc<dyn Fn(usize, Modifiers) -> M>);

pub(crate) enum CarriedData {
    Ready(DropData),
    LazyFiles(Rc<dyn Fn() -> Vec<String>>),
}

impl CarriedData {
    pub(crate) fn resolve(&self) -> DropData {
        match self {
            Self::Ready(data) => data.clone(),
            Self::LazyFiles(uris) => DropData::Files(uris()),
        }
    }
}

pub(crate) struct Carries<M> {
    pub(crate) carried: CarriedData,
    pub(crate) icon: MakesIcon<M>,
    pub(crate) thrown_away: bool,
    pub(crate) detach: Option<M>,
    pub(crate) tear_off_y: Option<f32>,
}

/// Which side of a view its popover goes on, as there is room for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Side {
    #[default]
    Top,
    Bottom,
    Left,
    Right,
}

pub(crate) struct Popover<M> {
    pub(crate) side: Side,
    pub(crate) root: Box<View<M>>,
    pub(crate) styled: bool,
}

/// Where a popover went, its top left from its view's, or where a view is
/// laid out on its surface; and its size, in logical pixels.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Placed {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

pub(crate) struct PopoverOptions<M> {
    pub(crate) offset: (f32, f32),
    pub(crate) gap: f32,
    pub(crate) align: Align,
    pub(crate) passive: bool,
    pub(crate) placed: Option<Rc<dyn Fn(Placed) -> M>>,
    pub(crate) dismissed: Option<M>,
    pub(crate) owned: bool,
    pub(crate) submenu: bool,
    pub(crate) pointer: bool,
}

impl<M> Default for PopoverOptions<M> {
    fn default() -> Self {
        Self {
            offset: (0.0, 0.0),
            gap: 0.0,
            align: Align::Center,
            passive: false,
            placed: None,
            dismissed: None,
            owned: false,
            submenu: false,
            pointer: false,
        }
    }
}

pub(crate) type KeyReader<M> = Rc<dyn Fn(&Keystroke) -> Option<M>>;

pub(crate) type Edited<M> = Rc<dyn Fn(&str) -> M>;

pub(crate) type Read<M> = Rc<dyn Fn(&str) -> Option<M>>;

pub(crate) type Pasted<M> = Rc<dyn Fn() -> Option<M>>;

pub(crate) type Focused<M> = Rc<dyn Fn(bool) -> M>;

pub(crate) type Pointed<M> = Rc<dyn Fn(Option<(f32, f32)>) -> M>;

pub(crate) type Rested<M> = Rc<dyn Fn(&DragData) -> Option<M>>;
pub(crate) type FeltTouch = Rc<dyn Fn(&Touch) -> Option<Haptic>>;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct ScrollPastTop {
    pub(crate) plain: bool,
    pub(crate) table_band: bool,
    pub(crate) has_table_band: bool,
}

impl ScrollPastTop {
    pub(crate) const fn plain(past_top: bool) -> Self {
        Self {
            plain: past_top,
            table_band: false,
            has_table_band: false,
        }
    }

    pub(crate) const fn any_scrolled(self) -> bool {
        self.plain || self.table_band
    }

    pub(crate) const fn any(self) -> bool {
        self.plain || self.table_band || self.has_table_band
    }
}

#[derive(Default)]
pub(crate) struct RunHandlers {
    pub(crate) press: Option<Rc<dyn Fn()>>,
    pub(crate) picked: Option<Rc<dyn Fn()>>,
    pub(crate) drag: Option<Rc<dyn Fn(Drag)>>,
    pub(crate) link: Option<Rc<dyn Fn(usize)>>,
    pub(crate) shortcuts: Vec<(String, Rc<dyn Fn()>)>,
    pub(crate) sized: Option<Rc<dyn Fn(f32, f32)>>,
    pub(crate) placed: Option<Rc<dyn Fn(Placed)>>,
    pub(crate) left_out: Option<Rc<dyn Fn(Vec<usize>)>>,
    pub(crate) middle_fit: Option<Rc<dyn Fn(f32, f32)>>,
    pub(crate) scrolled_past_top: Option<Rc<dyn Fn(ScrollPastTop)>>,
    pub(crate) expires: Option<(Duration, Rc<dyn Fn()>)>,
    pub(crate) focus: Option<Rc<dyn Fn(bool)>>,
    pub(crate) touch_activity: Option<Rc<dyn Fn()>>,
}

pub(crate) type LazyViewBuilder<M> = Rc<dyn Fn(Option<&meridian_style::Style>) -> View<M>>;

pub(crate) struct LazyPopover<M> {
    pub(crate) side: Side,
    pub(crate) build: LazyViewBuilder<M>,
    pub(crate) dismissed: Option<M>,
}

pub(crate) enum Sink<M> {
    Tell(M),
    Run(Rc<dyn Fn()>),
}

impl<M: Clone> Clone for Sink<M> {
    fn clone(&self) -> Self {
        match self {
            Self::Tell(message) => Self::Tell(message.clone()),
            Self::Run(run) => Self::Run(Rc::clone(run)),
        }
    }
}

impl<M> Sink<M> {
    pub(crate) fn attach_press(self, mut view: View<M>) -> View<M> {
        match self {
            Self::Tell(message) => view.handlers_mut().press = Some(message),
            Self::Run(run) => view.run_mut().press = Some(run),
        }
        view
    }

    pub(crate) fn attach_shortcut(self, mut view: View<M>, accelerator: &str) -> View<M> {
        let key = accelerator.to_owned();
        match self {
            Self::Tell(message) => view.handlers_mut().shortcuts.push((key, message)),
            Self::Run(run) => view.run_mut().shortcuts.push((key, run)),
        }
        view
    }

    pub(crate) fn attach_picked(self, mut view: View<M>) -> View<M> {
        match self {
            Self::Tell(message) => view.handlers_mut().picked = Some(message),
            Self::Run(run) => view.run_mut().picked = Some(run),
        }
        view
    }

    pub(crate) fn attach_expires(self, mut view: View<M>, after: Duration) -> View<M> {
        match self {
            Self::Tell(message) => view.handlers_mut().expires = Some((after, message)),
            Self::Run(run) => view.run_mut().expires = Some((after, run)),
        }
        view
    }

    pub(crate) fn attach_swipe(
        self,
        mut view: View<M>,
        edge: Option<f32>,
        matches: impl Fn(Drag) -> bool + 'static,
    ) -> View<M>
    where
        M: Clone + 'static,
    {
        if let Some(edge) = edge {
            view.handlers_mut().drag_edge = Some(edge);
        }
        view.handlers_mut().drag_along = Some(Axis::Across);
        let fired = std::cell::Cell::new(false);
        let trigger = move |drag: Drag| {
            if drag.phase == DragPhase::Began {
                fired.set(false);
            }
            let hit = !fired.get() && matches(drag);
            if hit {
                fired.set(true);
            }
            if matches!(drag.phase, DragPhase::Ended | DragPhase::Refused) {
                fired.set(false);
            }
            hit
        };
        match self {
            Self::Tell(message) => {
                view.handlers_mut().drag =
                    Some(Rc::new(move |drag| trigger(drag).then(|| message.clone())));
            }
            Self::Run(run) => {
                view.run_mut().drag = Some(Rc::new(move |drag| {
                    if trigger(drag) {
                        run();
                    }
                }));
            }
        }
        view
    }
}

#[derive(Clone)]
pub(crate) struct DirectIme {
    pub(crate) purpose: TextPurpose,
    pub(crate) handle: ImeHandle,
    pub(crate) on_ime: Rc<dyn Fn(ImeEvent)>,
}

pub(crate) type DirectKey = Rc<dyn Fn(&Keystroke) -> bool>;

#[derive(Default)]
pub(crate) struct DirectHandlers {
    pub(crate) key: Option<DirectKey>,
    pub(crate) pointer: Option<Rc<dyn Fn(PointerEvent) -> bool>>,
    pub(crate) relative_pointer: Option<Rc<dyn Fn(RelativePointerEvent) -> bool>>,
    pub(crate) scroll: Option<Rc<dyn Fn(ScrollDelta) -> bool>>,
    pub(crate) scroll_end: Option<Rc<dyn Fn()>>,
    pub(crate) ime: Option<DirectIme>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum MenuSwitch {
    #[default]
    None,
    OnClick,
    OnHover,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MenuTrigger {
    Hover,
    Click,
}

impl MenuSwitch {
    pub(crate) const fn matches(self, trigger: MenuTrigger) -> bool {
        match (self, trigger) {
            (Self::None, _) | (Self::OnClick, MenuTrigger::Hover) => false,
            (Self::OnClick, MenuTrigger::Click) | (Self::OnHover, _) => true,
        }
    }
}

pub(crate) struct Handlers<M> {
    pub(crate) press: Option<M>,
    pub(crate) finger_press: Option<M>,
    pub(crate) tap: Option<M>,
    pub(crate) double_tap: Option<M>,
    pub(crate) double_tap_at: Option<Rc<dyn Fn(f32, f32) -> M>>,
    pub(crate) double_click: Option<M>,
    pub(crate) link: Option<Rc<dyn Fn(usize) -> M>>,
    pub(crate) holds_presses: bool,
    pub(crate) press_within: Option<Rc<dyn Fn(f32, f32) -> M>>,
    pub(crate) picked: Option<M>,
    pub(crate) solid: bool,
    pub(crate) long_press: Option<M>,
    pub(crate) held_by_fingers: bool,
    pub(crate) secondary: Option<Rc<dyn Fn(f32, f32) -> M>>,
    pub(crate) finger_menu: Option<Rc<dyn Fn(f32, f32) -> M>>,
    pub(crate) middle: Option<M>,
    pub(crate) press_with: Option<Rc<dyn Fn(Modifiers) -> M>>,
    pub(crate) wheel: Option<Rc<dyn Fn(f32, f32) -> M>>,
    pub(crate) zoom: Option<Rc<dyn Fn(f32) -> M>>,
    pub(crate) scroll: Option<Rc<dyn Fn(ScrollDelta) -> M>>,
    pub(crate) scroll_end: Option<M>,
    pub(crate) pinch: Option<Rc<dyn Fn(Pinch) -> M>>,
    pub(crate) drag: Option<Rc<dyn Fn(Drag) -> Option<M>>>,
    pub(crate) band: Option<Rc<dyn Fn(Band) -> M>>,
    pub(crate) step: Option<Steps<M>>,
    pub(crate) drag_along: Option<Axis>,
    pub(crate) drag_edge: Option<f32>,
    pub(crate) dragged_by_handle: bool,
    pub(crate) drag_handle: bool,
    pub(crate) segmented_scrub: bool,
    pub(crate) carries: Option<Carries<M>>,
    pub(crate) carried: Option<Rc<dyn Fn(DropEvent) -> Option<M>>>,
    pub(crate) spring_loaded: Option<Rested<M>>,
    pub(crate) drop_action: Option<DropAction>,
    pub(crate) touch: Option<Rc<dyn Fn(Touch) -> Option<M>>>,
    pub(crate) feel: Option<Haptic>,
    pub(crate) touch_feel: Option<FeltTouch>,
    pub(crate) pointer: Option<Pointed<M>>,
    pub(crate) relative_pointer: Option<Rc<dyn Fn(RelativePointerEvent) -> M>>,
    pub(crate) pointer_lock: Option<Rc<dyn Fn(bool) -> M>>,
    pub(crate) hover: Option<Rc<dyn Fn(bool) -> M>>,
    pub(crate) context_menu: Option<LazyViewBuilder<M>>,
    pub(crate) lazy_popover: Option<LazyPopover<M>>,
    pub(crate) switch_page: Option<Key>,
    pub(crate) key_switch: Vec<(Keysym, Key)>,
    pub(crate) toggle_reveal: bool,
    pub(crate) toggle_expand: bool,
    pub(crate) key: Option<KeyReader<M>>,
    pub(crate) shortcuts: Vec<(String, M)>,
    pub(crate) input: Option<Edited<M>>,
    pub(crate) submit: Option<M>,
    pub(crate) read: Option<Read<M>>,
    pub(crate) paste: Option<Pasted<M>>,
    pub(crate) focusable: Option<bool>,
    pub(crate) autofocus: bool,
    pub(crate) modal: bool,
    pub(crate) arrows: bool,
    pub(crate) take_focus: bool,
    pub(crate) focus: Option<Focused<M>>,
    pub(crate) scrolled: Option<Rc<dyn Fn(f32) -> M>>,
    pub(crate) scrolled_bounds: Option<Rc<dyn Fn(ScrollBounds) -> M>>,
    pub(crate) scrolled_past_top: Option<Rc<dyn Fn(ScrollPastTop) -> M>>,
    pub(crate) pulled: Option<Box<(f32, M)>>,
    pub(crate) turned: Option<Rc<dyn Fn(usize) -> M>>,
    pub(crate) turned_on_settle: bool,
    pub(crate) sized: Option<Rc<dyn Fn(f32, f32) -> M>>,
    pub(crate) placed: Option<Rc<dyn Fn(Placed) -> M>>,
    pub(crate) left_out: Option<Rc<dyn Fn(Vec<usize>) -> M>>,
    pub(crate) middle_fit: Option<Rc<dyn Fn(f32, f32) -> M>>,
    pub(crate) insensitive: bool,
    pub(crate) spills: bool,
    pub(crate) whole_window: bool,
    pub(crate) inert: bool,
    pub(crate) tooltip: Option<String>,
    pub(crate) opens_menu: MenuSwitch,
    pub(crate) menu_open: Option<M>,
    pub(crate) opens_popover: bool,
    pub(crate) keeps_popover: bool,
    pub(crate) opened_by: Option<String>,
    pub(crate) expires: Option<(Duration, M)>,
    pub(crate) cursor: Option<Cursor>,
    pub(crate) dynamic_cursor: Option<CursorHandle>,
    pub(crate) direct: Option<Box<DirectHandlers>>,
    pub(crate) moves_window: bool,
    pub(crate) no_maximize: bool,
    pub(crate) backdrop: bool,
    pub(crate) reach: Insets,
    pub(crate) touch_reach: Insets,
    pub(crate) touch_min_target: bool,
    pub(crate) window: Option<WindowControl>,
    pub(crate) access: Option<Box<Access<M>>>,
    pub(crate) settled: Option<M>,
    pub(crate) run: Option<Box<RunHandlers>>,
}

impl<M> Default for Handlers<M> {
    fn default() -> Self {
        Self {
            press: None,
            finger_press: None,
            tap: None,
            double_tap: None,
            double_tap_at: None,
            double_click: None,
            link: None,
            holds_presses: false,
            press_within: None,
            picked: None,
            solid: false,
            long_press: None,
            held_by_fingers: false,
            secondary: None,
            finger_menu: None,
            middle: None,
            press_with: None,
            wheel: None,
            zoom: None,
            scroll: None,
            scroll_end: None,
            pinch: None,
            drag: None,
            band: None,
            step: None,
            drag_along: None,
            drag_edge: None,
            dragged_by_handle: false,
            drag_handle: false,
            segmented_scrub: false,
            carries: None,
            carried: None,
            spring_loaded: None,
            drop_action: None,
            touch: None,
            feel: None,
            touch_feel: None,
            pointer: None,
            relative_pointer: None,
            pointer_lock: None,
            hover: None,
            context_menu: None,
            lazy_popover: None,
            switch_page: None,
            key_switch: Vec::new(),
            toggle_reveal: false,
            toggle_expand: false,
            key: None,
            shortcuts: Vec::new(),
            input: None,
            read: None,
            paste: None,
            submit: None,
            focusable: None,
            autofocus: false,
            modal: false,
            arrows: false,
            take_focus: false,
            focus: None,
            scrolled: None,
            scrolled_bounds: None,
            scrolled_past_top: None,
            pulled: None,
            turned: None,
            turned_on_settle: false,
            sized: None,
            placed: None,
            left_out: None,
            middle_fit: None,
            insensitive: false,
            spills: false,
            whole_window: false,
            inert: false,
            tooltip: None,
            opens_menu: MenuSwitch::None,
            menu_open: None,
            opens_popover: false,
            keeps_popover: false,
            opened_by: None,
            expires: None,
            cursor: None,
            dynamic_cursor: None,
            direct: None,
            moves_window: false,
            no_maximize: false,
            backdrop: false,
            reach: Insets::default(),
            touch_reach: Insets::default(),
            touch_min_target: false,
            window: None,
            access: None,
            settled: None,
            run: None,
        }
    }
}

impl<M> Handlers<M> {
    pub(crate) fn has_touch_slop(&self) -> bool {
        self.touch_min_target || self.touch_reach != Insets::default()
    }

    pub(crate) fn pressable(&self) -> bool {
        self.press.is_some()
            || self.opens_popover
            || self.switch_page.is_some()
            || self.toggle_reveal
            || self.toggle_expand
            || self.run.as_deref().is_some_and(|r| r.press.is_some())
    }

    pub(crate) fn gestures(&self) -> bool {
        self.pressable()
            || self.tap.is_some()
            || self.double_tap.is_some()
            || self.double_tap_at.is_some()
            || self.double_click.is_some()
            || self.holds_presses
            || self.long_press.is_some()
            || ((self.drag.is_some() || self.run.as_deref().is_some_and(|r| r.drag.is_some()))
                && self.drag_edge.is_none())
            || self.carries.is_some()
            || self.moves_window
            || self.window.is_some()
    }
}

pub(crate) struct HandlerBox<M>(Option<Box<Handlers<M>>>);

impl<M> Default for HandlerBox<M> {
    fn default() -> Self {
        Self(None)
    }
}

impl<M> HandlerBox<M> {
    pub(crate) fn get(&self) -> Option<&Handlers<M>> {
        self.0.as_deref()
    }

    pub(crate) fn get_mut(&mut self) -> Option<&mut Handlers<M>> {
        self.0.as_deref_mut()
    }

    pub(crate) fn get_or_insert(&mut self) -> &mut Handlers<M> {
        self.0.get_or_insert_with(Box::default)
    }

    pub(crate) fn map<N>(self, map: impl FnOnce(Handlers<M>) -> Handlers<N>) -> HandlerBox<N> {
        HandlerBox(self.0.map(|handlers| Box::new(map(*handlers))))
    }

    pub(crate) fn pressable(&self) -> bool {
        self.get().is_some_and(Handlers::pressable)
    }

    pub(crate) fn gestures(&self) -> bool {
        self.get().is_some_and(Handlers::gestures)
    }

    pub(crate) fn insensitive(&self) -> bool {
        self.get().is_some_and(|h| h.insensitive)
    }

    pub(crate) fn inert(&self) -> bool {
        self.get().is_some_and(|h| h.inert)
    }

    pub(crate) fn spills(&self) -> bool {
        self.get().is_some_and(|h| h.spills)
    }

    pub(crate) fn solid(&self) -> bool {
        self.get().is_some_and(|h| h.solid)
    }

    pub(crate) fn backdrop(&self) -> bool {
        self.get().is_some_and(|h| h.backdrop)
    }

    pub(crate) fn opens_popover(&self) -> bool {
        self.get().is_some_and(|h| h.opens_popover)
    }

    pub(crate) fn keeps_popover(&self) -> bool {
        self.get().is_some_and(|h| h.keeps_popover)
    }

    pub(crate) fn modal(&self) -> bool {
        self.get().is_some_and(|h| h.modal)
    }

    pub(crate) fn arrows(&self) -> bool {
        self.get().is_some_and(|h| h.arrows)
    }

    pub(crate) fn autofocus(&self) -> bool {
        self.get().is_some_and(|h| h.autofocus)
    }

    pub(crate) fn take_focus(&self) -> bool {
        self.get().is_some_and(|h| h.take_focus)
    }

    pub(crate) fn whole_window(&self) -> bool {
        self.get().is_some_and(|h| h.whole_window)
    }

    #[cfg(any(test, feature = "testing"))]
    pub(crate) fn drop_action(&self) -> Option<DropAction> {
        self.get().and_then(|h| h.drop_action)
    }

    pub(crate) fn focusable(&self) -> Option<bool> {
        self.get().and_then(|h| h.focusable)
    }

    pub(crate) fn access_mut(&mut self) -> &mut Access<M> {
        self.get_or_insert().access.get_or_insert_with(Box::default)
    }

    pub(crate) fn tooltip(&self) -> Option<&str> {
        self.get().and_then(|h| h.tooltip.as_deref())
    }

    pub(crate) fn expires_after(&self) -> Option<Duration> {
        let handlers = self.get()?;
        handlers
            .expires
            .as_ref()
            .map(|(after, _)| *after)
            .or_else(|| {
                handlers
                    .run
                    .as_deref()?
                    .expires
                    .as_ref()
                    .map(|(after, _)| *after)
            })
    }
}
